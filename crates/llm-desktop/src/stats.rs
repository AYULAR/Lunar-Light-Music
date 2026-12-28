//! The page about what was listened to, and keeping count of it.
use std::rc::Rc;
use std::time::{Duration, Instant};

use llm_core::{format_listening_duration as spell, ListeningStats, StatsRange, Track};
use serde_json::json;
use slint::{Model, VecModel};

use crate::art::{self, Shape};
use crate::{on_ui, App, ModelKey, StatBar, StatRank, StatTile};

const DAYS: [(usize, &str); 7] = [
    (1, "月"),
    (2, "火"),
    (3, "水"),
    (4, "木"),
    (5, "金"),
    (6, "土"),
    (0, "日"),
];
/// Less than this is not counted as heard.
const LEAST: f64 = 10.;
const STORE_EVERY: f64 = 5.;
/// After a pause this long the song counts as started anew.
const LONG_PAUSE: Duration = Duration::from_secs(300);

/// How long the song that plays was listened to.
#[derive(Default)]
pub struct Listen {
    row: Option<i64>,
    secs: f64,
    stored: f64,
    seen: Option<Instant>,
}

#[derive(PartialEq, Debug)]
pub enum Store {
    Nothing,
    Insert(u64),
    Update(i64, u64),
}

impl Listen {
    /// Called while it plays; says what is to be written down.
    pub fn tick(&mut self, now: Instant) -> Store {
        let gap = self.seen.replace(now).map_or(Duration::ZERO, |s| now - s);
        if gap > LONG_PAUSE {
            *self = Self {
                seen: Some(now),
                ..Default::default()
            };
        } else if gap < Duration::from_secs(5) {
            // A longer gap was a pause or the computer slept.
            self.secs += gap.as_secs_f64();
        }
        match self.row {
            None if self.secs >= LEAST && self.stored == 0. => {
                self.stored = self.secs;
                Store::Insert(self.secs.round() as u64)
            }
            Some(row) if self.secs - self.stored >= STORE_EVERY => {
                self.stored = self.secs;
                Store::Update(row, self.secs.round() as u64)
            }
            _ => Store::Nothing,
        }
    }

    pub fn paused(&mut self, now: Instant) {
        // The time up to here was counted; the pause itself is not.
        if self.seen.is_some_and(|s| now - s <= LONG_PAUSE) {
            return;
        }
        *self = Self::default();
    }

    fn rest(&self) -> Store {
        match self.row {
            Some(row) if self.secs.round() > self.stored.round() => {
                Store::Update(row, self.secs.round() as u64)
            }
            _ => Store::Nothing,
        }
    }
}

fn range(key: &str) -> StatsRange {
    match key {
        "7d" => StatsRange::Days7,
        "365d" => StatsRange::Days365,
        "all" => StatsRange::All,
        _ => StatsRange::Days30,
    }
}

fn bars(all: &[(String, String, u64, bool)]) -> Vec<StatBar> {
    let most = all.iter().map(|b| b.2).max().unwrap_or(0).max(1) as f32;
    all.iter()
        .map(|b| StatBar {
            label: b.0.as_str().into(),
            tip: format!("{}: {}", b.1, spell(b.2)).into(),
            share: b.2 as f32 / most,
            peak: b.3,
        })
        .collect()
}

fn list<T: Clone + 'static>(v: Vec<T>) -> slint::ModelRc<T> {
    slint::ModelRc::new(VecModel::from(v))
}

impl App {
    pub fn count_listening(&self, track: Option<&Track>) {
        let act = self.listen.borrow_mut().tick(Instant::now());
        self.store_listening(act, track);
    }

    /// Before another song starts, or at the end.
    pub fn finish_listening(&self) {
        let act = self.listen.borrow().rest();
        self.store_listening(act, None);
        *self.listen.borrow_mut() = Listen::default();
    }

    fn store_listening(&self, act: Store, track: Option<&Track>) {
        let Some(db) = &self.back.db else { return };
        match (act, track) {
            (Store::Insert(secs), Some(t)) => {
                self.listen.borrow_mut().row = db.record_play(t, secs).ok()
            }
            (Store::Update(row, secs), _) => {
                let _ = db.update_play_duration(row, secs);
            }
            _ => {}
        }
    }

    pub fn show_stats(self: &Rc<Self>, scroll: f32) {
        self.s().set_page_title("統計".into());
        let turn = self.pages.borrow().turn();
        let back = self.back.clone();
        let key = self.s().get_stat_range();
        let r = range(&key);
        self.back.rt.spawn_blocking(move || {
            let stats = back
                .db
                .as_ref()
                .map(|d| d.query_stats(r))
                .unwrap_or(Ok(Default::default()));
            on_ui(move |app| {
                if app.pages.borrow().turn() != turn || app.s().get_stat_range() != key {
                    return;
                }
                app.s().set_page_loading(false);
                match stats {
                    Ok(st) => {
                        app.render_stats(st);
                        app.jump_soon(scroll);
                    }
                    Err(e) => app.failed("統計を読めませんでした", &e),
                }
            });
        });
    }

    pub fn render_stats(self: &Rc<Self>, st: ListeningStats) {
        let s = self.s();
        let tile = |label: &str, value: String, sub: String| StatTile {
            label: label.into(),
            value: value.into(),
            sub: sub.into(),
        };
        s.set_stat_tiles(list(if st.total_plays == 0 {
            vec![]
        } else {
            vec![
                tile(
                    "合計再生時間",
                    spell(st.total_secs),
                    st.peak_hour.map_or("ローカル計測".into(), |h| {
                        format!("ピーク時間帯 {h}時台")
                    }),
                ),
                tile(
                    "再生回数",
                    format!("{} 回", st.total_plays),
                    format!("{} 曲を再生", st.unique_tracks),
                ),
                tile(
                    "聴いたアーティスト",
                    format!("{} 組", st.unique_artists),
                    st.top_artists
                        .first()
                        .map_or("集計中".into(), |a| format!("1位: {}", a.artist_name)),
                ),
                tile(
                    "連続再生日数",
                    format!("{} 日", st.streak_days),
                    if st.streak_days > 0 {
                        "毎日リスニング継続中"
                    } else {
                        "今日からスタート"
                    }
                    .into(),
                ),
            ]
        }));
        let hours: Vec<_> = st
            .hourly_secs
            .iter()
            .enumerate()
            .map(|(h, n)| {
                (
                    if matches!(h, 0 | 6 | 12 | 18 | 23) {
                        h.to_string()
                    } else {
                        String::new()
                    },
                    format!("{h}時台"),
                    *n,
                    st.peak_hour == Some(h),
                )
            })
            .collect();
        s.set_stat_hours(list(bars(&hours)));
        s.set_stat_hours_note(
            st.peak_hour
                .map(|h| format!("よく聴く時間: {h}時台"))
                .unwrap_or_default()
                .into(),
        );
        let most = st.weekday_secs.iter().copied().max().unwrap_or(0);
        let days: Vec<_> = DAYS
            .iter()
            .map(|(i, d)| {
                (
                    d.to_string(),
                    format!("{d}曜日"),
                    st.weekday_secs[*i],
                    most > 0 && st.weekday_secs[*i] == most,
                )
            })
            .collect();
        s.set_stat_days_note(
            days.iter()
                .find(|d| d.3)
                .map(|d| format!("よく聴く曜日: {}", d.1))
                .unwrap_or_default()
                .into(),
        );
        s.set_stat_days(list(bars(&days)));

        let share = |n: u64, most: u64| (n as f32 / most.max(1) as f32).max(0.08);
        let top = st.top_tracks.iter().map(|t| t.plays).max().unwrap_or(1);
        self.stat_tracks.set_vec(
            st.top_tracks
                .iter()
                .map(|t| StatRank {
                    title: if t.title.is_empty() {
                        &t.video_id
                    } else {
                        &t.title
                    }
                    .as_str()
                    .into(),
                    sub: if t.artist.is_empty() {
                        "不明なアーティスト"
                    } else {
                        &t.artist
                    }
                    .into(),
                    mark: "♪".into(),
                    plays: format!("{}回", t.plays).into(),
                    secs: spell(t.total_secs).into(),
                    share: share(t.plays, top),
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        );
        let top = st.top_artists.iter().map(|a| a.plays).max().unwrap_or(1);
        self.stat_artists.set_vec(
            st.top_artists
                .iter()
                .map(|a| StatRank {
                    title: a.artist_name.as_str().into(),
                    sub: format!("{}曲 · {}", a.track_count, spell(a.total_secs)).into(),
                    mark: a
                        .artist_name
                        .chars()
                        .next()
                        .map(|c| c.to_uppercase().to_string())
                        .unwrap_or("?".into())
                        .into(),
                    plays: format!("{}回", a.plays).into(),
                    share: share(a.plays, top),
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        );
        for (i, t) in st.top_tracks.iter().enumerate() {
            self.rank_art(false, i, &t.title, t.thumbnail_url.as_deref().unwrap_or(""));
        }
        for (i, a) in st.top_artists.iter().enumerate() {
            match a.avatar_url.as_deref().filter(|u| !u.is_empty()) {
                Some(u) => self.rank_art(true, i, &a.artist_name, u),
                None => self.find_avatar(i, a.artist_name.clone(), a.artist_id.clone()),
            }
        }
        *self.stats.borrow_mut() = st;
    }

    fn rank_art(&self, artist: bool, i: usize, title: &str, url: &str) {
        if url.is_empty() {
            return;
        }
        let url = art::resized(url, ((42. * self.scale()) as u32).max(120));
        self.load(
            &url,
            Shape::Tile {
                side: 42.,
                radius: if artist { 21. } else { 10. },
            },
            if artist {
                ModelKey::TopArtists
            } else {
                ModelKey::TopTracks
            },
            i,
            title,
        );
    }

    fn find_avatar(&self, i: usize, name: String, id: Option<String>) {
        let back = self.back.clone();
        self.back.rt.spawn(async move {
            let Some(ytm) = &back.ytm else { return };
            let found = tokio::time::timeout(
                Duration::from_secs(4),
                ytm.resolve_artist_avatar(&name, id.as_deref()),
            )
            .await
            .ok()
            .flatten();
            let Some((found_id, url)) = found else { return };
            if let Some(db) = &back.db {
                let _ = db.put_artist_avatar(&name, found_id.or(id).as_deref(), &url);
            }
            on_ui(move |app| app.rank_art(true, i, &name, &url));
        });
    }

    pub fn put_rank_art(&self, artist: bool, i: usize, title: &str, img: slint::Image) {
        let model = if artist {
            &self.stat_artists
        } else {
            &self.stat_tracks
        };
        if let Some(mut r) = model.row_data(i).filter(|r| r.title == title) {
            (r.img, r.ready) = (img, true);
            model.set_row_data(i, r);
        }
    }

    pub fn set_range(self: &Rc<Self>, key: &str) {
        self.s().set_stat_range(key.into());
        self.show_stats(0.);
    }

    pub fn ask_clear_stats(&self) {
        let s = self.s();
        s.set_modal_title("統計をリセット".into());
        s.set_modal_text(
            "端末内に保存されている再生統計をすべて削除しますか？この操作は取り消せません。".into(),
        );
        s.set_modal_action("完全に削除する".into());
        self.open_modal("ask");
    }

    /// The only question asked so far.
    pub fn modal_yes(self: &Rc<Self>) {
        let done = self.back.db.as_ref().map_or(Ok(()), |d| d.clear_stats());
        *self.listen.borrow_mut() = Listen::default();
        match done {
            Ok(()) => self.toast(
                "再生統計をリセットしました",
                "新しい再生から再び記録されます",
                "",
            ),
            Err(e) => self.toast("リセットに失敗しました", &e, ""),
        }
        self.show_stats(0.);
    }

    pub fn play_top(self: &Rc<Self>, i: usize) {
        let v = self.stats.borrow().top_tracks.get(i).map(|t| json!({ "kind": "song", "id": t.video_id, "title": t.title, "subtitle": t.artist, "artistName": t.artist, "thumbnail": t.thumbnail_url }));
        if let Some(v) = v {
            self.open_value(&v);
        }
    }

    pub fn search_top(self: &Rc<Self>, i: usize) {
        let name = self
            .stats
            .borrow()
            .top_artists
            .get(i)
            .map(|a| a.artist_name.clone());
        if let Some(n) = name {
            self.start_search(&n);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(l: &mut Listen, from: Instant, secs: u64) -> (Instant, Vec<Store>) {
        let mut out = vec![];
        let mut at = from;
        for _ in 0..secs * 4 {
            at += Duration::from_millis(250);
            let act = l.tick(at);
            if let Store::Insert(_) = act {
                l.row = Some(7);
            }
            if act != Store::Nothing {
                out.push(act);
            }
        }
        (at, out)
    }

    #[test]
    fn one_row_for_one_song_and_pauses_do_not_count() {
        let mut l = Listen::default();
        let (at, acts) = run(&mut l, Instant::now(), 21);
        assert_eq!(
            acts,
            [
                Store::Insert(10),
                Store::Update(7, 15),
                Store::Update(7, 20)
            ]
        );
        // Two minutes of pause add nothing.
        let (at, acts) = run(&mut l, at + Duration::from_secs(120), 5);
        assert_eq!(acts, [Store::Update(7, 25)]);
        // After a long one it is a new play.
        let (_, acts) = run(&mut l, at + Duration::from_secs(400), 11);
        assert_eq!(acts, [Store::Insert(10)]);
    }

    #[test]
    fn the_highest_bar_is_full() {
        let b = bars(&[
            ("0".into(), "0時台".into(), 30, false),
            ("".into(), "1時台".into(), 60, true),
        ]);
        assert_eq!(
            (b[0].share, b[1].share, b[1].tip.as_str()),
            (0.5, 1., "1時台: 1分")
        );
    }
}
