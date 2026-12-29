//! The panel at the right: the queue and the lyrics.
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use llm_core::LyricsData;
use lunar_link::Command;
use serde_json::{json, Value};
use slint::{Model, ModelRc, Timer, TimerMode, VecModel};

use crate::{fmt_secs, on_ui, text, track_to_js_item, App, Hit, Item, LyricLine, ModelKey};

#[derive(Default)]
pub struct Lyrics {
    /// The song `data` belongs to.
    id: String,
    pub data: LyricsData,
    /// How much later the lines are shown than they say, in seconds.
    offset: f64,
    /// Counts requests, so that a late answer for another song is dropped.
    turn: u64,
    hits: Vec<LyricsData>,
    /// The song lyrics are looked for by hand; another one may begin meanwhile.
    wanted: Wanted,
    /// Already fetched ahead for this song.
    ahead: String,
}

#[derive(Clone, Default)]
struct Wanted {
    id: String,
    title: String,
    artist: String,
    secs: Option<u64>,
}

pub fn offset_text(secs: f64) -> String {
    let r = (secs * 100.).round() / 100.;
    if r.abs() < 1e-4 {
        "±0.00s".into()
    } else {
        format!("{}{r:.2}s", if r > 0. { "+" } else { "" })
    }
}

/// The line sung at `at`; the first one before it starts.
pub fn line_at(times: &[llm_core::LyricLine], at: f64) -> i32 {
    times
        .partition_point(|l| l.time_secs <= at)
        .saturating_sub(1) as i32
}

impl App {
    pub fn open_panel(self: &Rc<Self>, kind: &str) {
        let s = self.s();
        if s.get_panel() == kind && !s.get_panel_closing() {
            self.close_panel();
            return;
        }
        self.panel_timer.stop();
        s.set_panel_closing(false);
        s.set_panel(kind.into());
        s.set_panel_status("".into());
        s.set_lyrics_search(false);
        if kind == "queue" {
            self.sync_queue();
            self.ui.invoke_queue_to_now();
        } else {
            self.queue_items.set_vec(vec![]);
            self.show_lyrics();
        }
        self.animate();
        self.watch(1);
    }

    pub fn close_panel(self: &Rc<Self>) {
        self.s().set_panel_closing(true);
        self.s().set_panel_pinned(false);
        let me = self.clone();
        self.panel_timer.start(
            TimerMode::SingleShot,
            Duration::from_millis(140),
            move || {
                me.s().set_panel("".into());
                me.s().set_panel_closing(false);
                me.queue_items.set_vec(vec![]);
                me.lyric_lines.set_vec(vec![]);
            },
        );
    }

    // ---- queue ----

    /// Brings the panel up to date; `flash` marks the entry that was just added or moved.
    pub fn queue_changed(self: &Rc<Self>, flash: Option<usize>) {
        self.sync_queue();
        if let Some(i) = flash {
            // Someone put it there.
            let id = self.queue.borrow().items.get(i).map(|t| t.id.clone());
            self.was_chosen(&id.unwrap_or_default());
            self.s().set_queue_flash(i as i32);
            let me = self.clone();
            Timer::single_shot(Duration::from_millis(1500), move || {
                if me.s().get_queue_flash() == i as i32 {
                    me.s().set_queue_flash(-1);
                }
            });
        }
        let next = self.queue.borrow_mut().peek_next().cloned();
        self.ready(next);
    }

    pub fn sync_queue(&self) {
        self.publish();
        let q = self.queue.borrow();
        self.s()
            .set_queue_now(q.current_index.map_or(-1, |i| i as i32));
        if self.s().get_panel() != "queue" {
            return;
        }
        let same = q.items.len() == self.queue_items.row_count()
            && q.items
                .iter()
                .zip(self.queue_items.iter())
                .all(|(t, i)| i.id == t.id.as_str());
        if same {
            return;
        }
        // Pictures that are there already move along with their songs.
        let mut have: std::collections::HashMap<_, _> = self
            .queue_items
            .iter()
            .filter(|i| i.ready)
            .map(|i| (i.id.clone(), i))
            .collect();
        let items: Vec<Item> = q
            .items
            .iter()
            .map(|t| {
                have.remove(t.id.as_str())
                    .unwrap_or_else(|| App::make_item(&track_to_js_item(t)))
            })
            .collect();
        drop(q);
        // The rows in view stay and get new contents, so that nothing is drawn anew.
        let n = self.queue_items.row_count();
        if items.len() == n {
            items
                .into_iter()
                .enumerate()
                .for_each(|(i, v)| self.queue_items.set_row_data(i, v));
            // The panel sees no other length and does not ask for the new pictures itself.
            let (first, count) = self.queue_seen.get();
            self.want(ModelKey::Queue, first, count);
        } else {
            self.queue_items.set_vec(items);
        }
    }

    pub fn play_at(self: &Rc<Self>, i: usize) {
        if self.asks_host(Command::PlayAt {
            index: i,
            edition: self.shown_edition(),
        }) {
            return;
        }
        self.fresh_start();
        let t = self.queue.borrow_mut().jump_to(i).cloned();
        if let Some(t) = t {
            self.play(t);
        }
    }

    pub fn queue_move(self: &Rc<Self>, from: usize, to: usize) {
        if self.asks_host(Command::Move {
            from,
            to,
            edition: self.shown_edition(),
        }) {
            return;
        }
        if self.queue.borrow_mut().move_item(from, to) {
            self.queue_changed(Some(to));
        }
    }

    pub fn queue_remove(self: &Rc<Self>, i: usize) {
        if self.asks_host(Command::Remove {
            index: i,
            edition: self.shown_edition(),
        }) {
            return;
        }
        if self.queue.borrow().current_index != Some(i) {
            self.queue.borrow_mut().remove(i);
            self.queue_changed(None);
        }
    }

    pub fn queue_clear(self: &Rc<Self>) {
        if self.is_guest() {
            return self.toast("すべて削除は、招待した人だけができます", "", "");
        }
        let gone = self.queue.borrow_mut().clear_upcoming();
        self.queue_changed(None);
        if gone.is_empty() {
            return;
        }
        self.finish_drop();
        self.toast("キューの曲を削除しました", &format!("{}曲", gone.len()), "");
        self.offer_undo(gone);
    }

    /// Puts back what was cleared last. False when nothing was.
    pub fn undo_clear(self: &Rc<Self>) -> bool {
        let gone = std::mem::take(&mut *self.cleared.borrow_mut());
        if gone.is_empty() || self.is_guest() {
            return false;
        }
        self.queue.borrow_mut().put_back(gone);
        self.queue_changed(None);
        true
    }

    // ---- lyrics ----

    /// Called when another song starts.
    pub fn lyrics_for_new_song(self: &Rc<Self>) {
        // While other lyrics are being looked for, that stays open.
        if self.s().get_panel() == "lyrics" && !self.s().get_lyrics_search() {
            self.show_lyrics();
        }
    }

    pub fn show_lyrics(self: &Rc<Self>) {
        let s = self.s();
        s.set_lyrics_search(false);
        s.set_lyrics_failed(false);
        s.set_lyrics_loading(false);
        s.set_panel_status("".into());
        let (id, _) = self.heard();
        let turn = {
            let mut l = self.lyrics.borrow_mut();
            l.turn += 1;
            l.turn
        };
        if id.is_empty() {
            self.lyric_lines.set_vec(vec![]);
            s.set_panel_status("曲を再生してください".into());
            return;
        }
        if self.lyrics.borrow().id == id {
            self.render_lyrics();
            return;
        }
        self.lyric_lines.set_vec(vec![]);
        // Usually they are stored already, and nothing else is shown first.
        let me = self.clone();
        Timer::single_shot(Duration::from_millis(120), move || {
            if me.lyrics.borrow().turn == turn && me.lyrics.borrow().id != id {
                me.s().set_lyrics_loading(true);
            }
        });
        self.fetch_lyrics(move |app, got| {
            if app.lyrics.borrow().turn != turn {
                return;
            }
            app.s().set_lyrics_loading(false);
            match got {
                Ok((id, data)) => {
                    app.set_lyrics(id, data);
                    app.render_lyrics();
                }
                Err(e) => {
                    app.lyrics.borrow_mut().id.clear();
                    app.s().set_lyrics_failed(true);
                    app.s()
                        .set_panel_status(format!("歌詞の取得に失敗しました: {e}").into());
                }
            }
        });
    }

    fn fetch_lyrics(
        &self,
        done: impl FnOnce(&Rc<App>, Result<(String, LyricsData), String>) + Send + 'static,
    ) {
        let s = self.s();
        let (id, secs) = self.heard();
        let secs = secs.filter(|d| *d > 0);
        let (title, artist) = (s.get_title().to_string(), s.get_artist().to_string());
        let back = self.back.clone();
        self.back.rt.spawn(async move {
            let picked = back
                .picked_lyrics
                .as_ref()
                .filter(|_| llm_core::is_valid_video_id(&id))
                .and_then(|dir| picked(dir, &id));
            let stored = picked.or_else(|| {
                back.db
                    .as_ref()
                    .and_then(|d| d.get_cached_lyrics(&id))
                    .filter(|l| !l.synced.is_empty() || !l.plain.is_empty())
            });
            // Which recording's lyrics fit is told by its length. A song that has only
            // just begun may not know it yet.
            let mut secs = secs;
            if let Some(e) = back.engine.as_ref().filter(|_| stored.is_none()) {
                for _ in 0..32 {
                    if secs.is_some() {
                        break;
                    }
                    let now = e.snapshot();
                    if now.current_track.as_ref().is_some_and(|t| t.id == id) {
                        secs = Some(now.duration_secs as u64).filter(|d| *d > 0);
                    }
                    if secs.is_none() {
                        tokio::time::sleep(Duration::from_millis(250)).await;
                    }
                }
            }
            let got = match (stored, &back.ytm) {
                (Some(l), _) => Ok(l),
                (None, None) => Err("ネットワークを使えません".into()),
                (None, Some(ytm)) => match ytm.fetch_lyrics(&id, &title, &artist, secs).await {
                    Ok(l) if l.synced.is_empty() && l.plain.is_empty() => {
                        Err("歌詞が見つかりませんでした".into())
                    }
                    Ok(l) => {
                        // Lyrics without times are asked for again: timed ones may exist by then.
                        // Without the length they may be another recording's.
                        let keep = !l.synced.is_empty() && secs.is_some();
                        if let Some(d) = back.db.as_ref().filter(|_| keep) {
                            let _ = d.put_cached_lyrics(&id, &l);
                        }
                        Ok(l)
                    }
                    Err(e) => Err(e),
                },
            };
            on_ui(move |app| done(app, got.map(|l| (id, l))));
        });
    }

    /// Stores the lyrics of a song that has played for a few seconds, for when they are opened.
    pub fn lyrics_ahead(&self, position: f64) {
        let (id, _) = self.heard();
        if position < 5. || self.lyrics.borrow().ahead == id || self.lyrics.borrow().id == id {
            return;
        }
        self.lyrics.borrow_mut().ahead = id;
        self.fetch_lyrics(|_, _| {});
    }

    pub fn set_lyrics(&self, id: String, data: LyricsData) {
        let offset = self
            .back
            .db
            .as_ref()
            .map_or(0, |d| d.get_lyrics_offset_ms(&id)) as f64
            / 1000.;
        let mut l = self.lyrics.borrow_mut();
        l.id = id;
        l.data = data;
        l.offset = offset;
    }

    pub fn render_lyrics(self: &Rc<Self>) {
        let s = self.s();
        let l = self.lyrics.borrow();
        let timed = !l.data.synced.is_empty();
        let lines: Vec<LyricLine> = if timed {
            l.data
                .synced
                .iter()
                .map(|l| LyricLine {
                    text: l.text.as_str().into(),
                })
                .collect()
        } else {
            l.data
                .plain
                .iter()
                .map(|l| LyricLine {
                    text: l.as_str().into(),
                })
                .collect()
        };
        s.set_lyrics_timed(timed);
        s.set_lyrics_offset(offset_text(l.offset).into());
        s.set_lyric_now(-1);
        drop(l);
        self.lyric_lines.set_vec(lines);
        self.mark_line(self.position());
    }

    pub fn position(&self) -> f64 {
        match &self.back.engine {
            Some(e) => e.snapshot().position_secs,
            None => self.demo_position,
        }
    }

    /// Marks the line at `at` and says how long until the next one.
    pub fn mark_line(&self, at: f64) -> Option<f64> {
        if self.s().get_panel() != "lyrics" || self.lyric_lines.row_count() == 0 {
            return None;
        }
        let l = self.lyrics.borrow();
        if l.data.synced.is_empty() || l.id != self.heard().0 {
            return None;
        }
        let at = at - l.offset;
        let now = line_at(&l.data.synced, at);
        if self.s().get_lyric_now() != now {
            self.s().set_lyric_now(now);
        }
        l.data
            .synced
            .get(now as usize + 1)
            .map(|n| n.time_secs - at)
    }

    pub fn lyric_seek(self: &Rc<Self>, i: usize) {
        let l = self.lyrics.borrow();
        let Some(line) = l.data.synced.get(i) else {
            return;
        };
        let to = (line.time_secs + l.offset).max(0.);
        drop(l);
        if let Some(e) = &self.back.engine {
            let d = e.snapshot().duration_secs;
            let to = if d > 0. { to.min(d) } else { to };
            self.leave_ab(to);
            self.go_to(to);
        }
        self.mark_line(to);
        self.watch(60);
    }

    /// So many steps of a quarter second, or back to none with 0. A video may have a long
    /// opening that the song lacks, so it goes up to a minute.
    pub fn lyric_shift(&self, by: i32) {
        let mut l = self.lyrics.borrow_mut();
        if l.id.is_empty() || l.id != self.heard().0 {
            // The lyrics of the song that has just begun are not there yet.
            return;
        }
        l.offset = if by == 0 {
            0.
        } else {
            (l.offset + by as f64 * 0.25).clamp(-60., 60.)
        };
        if let Some(d) = &self.back.db {
            let _ = d.set_lyrics_offset_ms(&l.id, (l.offset * 1000.) as i64);
        }
        self.s().set_lyrics_offset(offset_text(l.offset).into());
        drop(l);
        self.mark_line(self.position());
    }

    pub fn lyric_copy(self: &Rc<Self>) {
        let lines: Vec<String> = self
            .lyric_lines
            .iter()
            .map(|l| l.text.to_string())
            .collect();
        self.ui.invoke_copy_text(lines.join("\n").into());
        let title = self.s().get_title();
        self.toast("歌詞をコピーしました", &title, "");
    }

    pub fn lyric_search(self: &Rc<Self>) {
        let s = self.s();
        s.set_lyrics_search(true);
        s.set_lyrics_loading(false);
        s.set_panel_status("".into());
        s.set_lyrics_query("".into());
        let (id, secs) = self.heard();
        self.lyrics.borrow_mut().wanted = Wanted {
            id,
            title: s.get_title().into(),
            artist: s.get_artist().into(),
            secs,
        };
        self.lyric_find();
    }

    /// Looks for lyrics by hand. Without words the song's own name is used and put into the box.
    pub fn lyric_find(self: &Rc<Self>) {
        let s = self.s();
        let (turn, of) = {
            let mut l = self.lyrics.borrow_mut();
            l.turn += 1;
            (l.turn, l.wanted.clone())
        };
        s.set_lyrics_note("検索しています…".into());
        s.set_lyrics_hits(ModelRc::default());
        let query = s.get_lyrics_query().to_string();
        let back = self.back.clone();
        self.back.rt.spawn(async move {
            let Some(ytm) = &back.ytm else { return };
            let (used, found) = ytm
                .search_lyrics(
                    &query,
                    &llm_ytm::LyricsWanted {
                        id: &of.id,
                        title: &of.title,
                        artist: &of.artist,
                        duration_secs: of.secs.map(|d| d as f64),
                    },
                )
                .await;
            on_ui(move |app| {
                let s = app.s();
                if app.lyrics.borrow().turn != turn || !s.get_lyrics_search() {
                    return;
                }
                if s.get_lyrics_query().is_empty() {
                    s.set_lyrics_query(used.into());
                }
                let found = match found {
                    Ok(f) => f,
                    Err(e) => return s.set_lyrics_note(e.into()),
                };
                s.set_lyrics_note(
                    if found.is_empty() {
                        "見つかりませんでした。言葉を変えて試してください"
                    } else {
                        ""
                    }
                    .into(),
                );
                let hit = |m: &llm_ytm::LyricsMatch| {
                    let time = if m.duration_secs > 0. {
                        fmt_secs(m.duration_secs)
                    } else {
                        String::new()
                    };
                    let facts = [
                        time.as_str(),
                        if m.data.synced.is_empty() {
                            "テキスト歌詞"
                        } else {
                            "同期歌詞"
                        },
                        if m.near {
                            "長さが同じくらい"
                        } else {
                            ""
                        },
                        m.data.source.as_deref().unwrap_or_default(),
                    ];
                    let mut lines = m.data.synced.iter().map(|l| &l.text).chain(&m.data.plain);
                    Hit {
                        title: m.title.as_str().into(),
                        artist: m.artist.as_str().into(),
                        facts: facts
                            .into_iter()
                            .filter(|f| !f.is_empty())
                            .collect::<Vec<_>>()
                            .join(" • ")
                            .into(),
                        near: m.near,
                        first: lines
                            .find(|l| !l.is_empty() && *l != "♪")
                            .cloned()
                            .unwrap_or_default()
                            .into(),
                    }
                };
                s.set_lyrics_hits(ModelRc::new(VecModel::from(
                    found.iter().map(hit).collect::<Vec<_>>(),
                )));
                app.lyrics.borrow_mut().hits = found.into_iter().map(|m| m.data).collect();
            });
        });
    }

    pub fn lyric_pick(self: &Rc<Self>, i: usize) {
        let Some(data) = self.lyrics.borrow().hits.get(i).cloned() else {
            return;
        };
        let Wanted { id, title, .. } = self.lyrics.borrow().wanted.clone();
        let mut kept = true;
        if let Err(e) = self
            .back
            .picked_lyrics
            .as_ref()
            .filter(|_| llm_core::is_valid_video_id(&id))
            .map_or(Ok(()), |dir| keep_picked(dir, &id, &data))
        {
            kept = false;
            self.toast("歌詞を保存できませんでした", &e.to_string(), "");
        }
        if self.heard().0 == id {
            self.set_lyrics(id, data);
        } else if kept {
            // Another song has begun, whose lyrics are shown now.
            self.toast("歌詞を保存しました", &title, "");
        }
        self.show_lyrics();
    }

    /// The picture of a queue entry.
    pub fn queue_thumb(&self, i: usize) -> String {
        self.queue
            .borrow()
            .items
            .get(i)
            .map(|t| text(&track_to_js_item(t), "thumbnail").to_string())
            .unwrap_or_default()
    }
}

/// The lyrics someone chose for a song come before all others and are never dropped. The
/// files are the ones of the versions before 0.3.
fn picked(dir: &Path, id: &str) -> Option<LyricsData> {
    let v: Value =
        serde_json::from_slice(&std::fs::read(dir.join(format!("{id}.json"))).ok()?).ok()?;
    let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
    let synced: Vec<_> = list("synced")
        .iter()
        .map(|l| llm_core::LyricLine {
            time_secs: l["t"].as_f64().unwrap_or(0.),
            text: text(l, "text").into(),
        })
        .collect();
    let plain: Vec<String> = if synced.is_empty() {
        list("lines")
            .iter()
            .filter_map(|l| l.as_str().map(String::from))
            .collect()
    } else {
        vec![]
    };
    (!synced.is_empty() || !plain.is_empty()).then(|| LyricsData {
        synced,
        plain,
        source: v["source"].as_str().map(String::from),
    })
}

fn keep_picked(dir: &Path, id: &str, l: &LyricsData) -> std::io::Result<()> {
    let lines: Vec<&String> = if l.synced.is_empty() {
        l.plain.iter().collect()
    } else {
        l.synced.iter().map(|l| &l.text).collect()
    };
    let mut v = json!({ "ok": true, "lines": lines, "source": l.source });
    if !l.synced.is_empty() {
        v["synced"] = l
            .synced
            .iter()
            .map(|l| json!({ "t": l.time_secs, "text": l.text }))
            .collect();
    }
    std::fs::create_dir_all(dir)?;
    let new = dir.join(format!("{id}.new"));
    std::fs::write(&new, v.to_string())?;
    std::fs::rename(new, dir.join(format!("{id}.json")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chosen_lyrics_come_back() {
        let dir = std::env::temp_dir().join(format!("lunar-picked-test-{}", std::process::id()));
        let timed = LyricsData {
            synced: vec![llm_core::LyricLine {
                time_secs: 1.5,
                text: "あ".into(),
            }],
            plain: vec![],
            source: Some("LRCLIB".into()),
        };
        let plain = LyricsData {
            synced: vec![],
            plain: vec!["い".into()],
            source: None,
        };
        keep_picked(&dir, "a", &timed).unwrap();
        keep_picked(&dir, "b", &plain).unwrap();
        assert_eq!(
            (picked(&dir, "a"), picked(&dir, "b"), picked(&dir, "c")),
            (Some(timed), Some(plain), None)
        );
        // As the versions before 0.3 wrote it.
        std::fs::write(
            dir.join("d.json"),
            r#"{"lines":["x"],"ok":true,"source":"s","synced":[{"t":2,"text":"x"}]}"#,
        )
        .unwrap();
        assert_eq!(picked(&dir, "d").unwrap().synced[0].time_secs, 2.);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lines_follow_the_time() {
        let l: Vec<_> = [0., 4., 8.]
            .iter()
            .map(|t| llm_core::LyricLine {
                time_secs: *t,
                text: String::new(),
            })
            .collect();
        assert_eq!(
            [-1., 0., 3.9, 4., 99.].map(|t| line_at(&l, t)),
            [0, 0, 0, 1, 2]
        );
        assert_eq!(
            [0., 0.25, -1.5].map(offset_text),
            ["±0.00s", "+0.25s", "-1.50s"]
        );
    }
}
