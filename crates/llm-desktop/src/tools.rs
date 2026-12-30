//! What is behind the three dots of the player: pitch, A-B repeat, speed, sleep timer,
//! download and link. Also the window with nothing but the bar.
use std::rc::Rc;
use std::time::{Duration, Instant};

use llm_core::{SearchFilter, Track};
use llm_ytm::download::resolve_download_dir;
use serde_json::{json, Value};
use slint::TimerMode;

use crate::pages::Nav;
use crate::{fmt_secs, on_ui, track_to_js_item, App};

const SPEEDS: [f32; 6] = [1., 1.25, 1.5, 2., 0.5, 0.75];

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Sleep {
    #[default]
    Off,
    At(Instant),
    SongEnd,
}

/// A place in the song, and the end of the part once it is set.
pub type Loop = Option<(f64, Option<f64>)>;

#[derive(Debug, PartialEq)]
enum Press {
    Start,
    Whole,
    Clear,
}

/// What a press on the button means at this place in the song.
fn press(now: f64, l: Loop) -> Press {
    match l {
        None => Press::Start,
        // Pressed again at (nearly) the same place the start is taken back.
        Some((a, None)) if now > a + 2. => Press::Whole,
        _ => Press::Clear,
    }
}

fn next_speed(now: f32) -> f32 {
    let at = SPEEDS.iter().position(|v| (v - now).abs() < 0.001);
    SPEEDS[at.map_or(0, |i| (i + 1) % SPEEDS.len())]
}

pub fn speed_words(v: f32) -> String {
    let v = (v * 100.).round() / 100.;
    if v == 1. {
        "1.0x".into()
    } else {
        format!("{v}x")
    }
}

fn semis(v: i32) -> String {
    if v > 0 {
        format!("+{v}")
    } else {
        v.to_string()
    }
}

impl App {
    pub fn more(self: &Rc<Self>, what: &str) {
        match what {
            "pitch" => {
                self.s().set_form_note("".into());
                self.open_modal("pitch");
            }
            "sleep" => self.open_modal("sleep"),
            "speed" => {
                let now = self
                    .lounge_state_speed()
                    .unwrap_or(self.set.borrow().playback_speed);
                let to = next_speed(now);
                if self.asks_host(lunar_link::Command::Speed { to }) {
                    return;
                }
                self.change(|s| s.playback_speed = to);
            }
            "ab" => self.press_ab(),
            "download" => {
                self.s().set_more_open(false);
                match self.current() {
                    Some(t) => self.download(t.id, t.title, "", false),
                    None => self.notice("曲を選んでください", false),
                }
            }
            "compare" => {
                self.s().set_more_open(false);
                match self.current() {
                    Some(t) => self.go(Nav::compare(&track_to_js_item(&t))),
                    None => self.notice("曲を選んでください", false),
                }
            }
            "card" => {
                self.s().set_more_open(false);
                self.ask_share();
            }
            _ => {
                self.s().set_more_open(false);
                self.share_by("link");
            }
        }
    }

    /// The song that is shown, as the queue has it.
    pub fn current(&self) -> Option<Track> {
        let id = self.s().get_id();
        if id.is_empty() {
            return None;
        }
        if let Some(t) = self
            .back
            .engine
            .as_ref()
            .and_then(|e| e.snapshot().current_track)
            .filter(|t| t.id == id.as_str())
        {
            return Some(t);
        }
        let s = self.s();
        let shown = || Track {
            id: id.to_string(),
            title: s.get_title().into(),
            artists: vec![s.get_artist().into()],
            artist_id: None,
            album: None,
            album_id: None,
            duration_secs: None,
            thumbnail_url: None,
        };
        Some(
            self.queue
                .borrow()
                .items
                .iter()
                .find(|t| t.id == id.as_str())
                .cloned()
                .unwrap_or_else(shown),
        )
    }

    /// The line under the buttons of the player. Passing news goes away by itself.
    pub fn notice(self: &Rc<Self>, words: &str, passing: bool) {
        self.s().set_notice(words.into());
        self.notice_timer.stop();
        if passing {
            let me = self.clone();
            self.notice_timer
                .start(TimerMode::SingleShot, Duration::from_secs(5), move || {
                    me.s().set_notice("".into())
                });
        }
    }

    pub fn add_current(self: &Rc<Self>) {
        if let Some(t) = self.current() {
            self.ask_pick(vec![json!({ "kind": "song", "id": t.id, "title": t.title, "subtitle": t.artists.join(", "), "thumbnail": t.thumbnail_url.unwrap_or_default() })]);
        }
    }

    pub fn open_artist(self: &Rc<Self>) {
        let Some(t) = self.current() else { return };
        let name = t.artists.join(", ");
        if let Some(id) = t.artist_id.filter(|i| !i.is_empty()) {
            return self.go(Nav::Page {
                kind: "artist".into(),
                id,
                title: name,
                thumbnail: String::new(),
            });
        }
        let Some(ytm) = self.back.ytm.clone().filter(|_| !name.is_empty()) else {
            return;
        };
        let turn = self.pages.borrow().turn();
        self.back.rt.spawn(async move {
            let Ok((found, _)) = ytm.search_first(&name, SearchFilter::Artists).await else {
                return;
            };
            let found = crate::pages::groups(&found);
            on_ui(move |app| {
                if app.pages.borrow().turn() == turn {
                    if let Some(v) = found["artists"].get(0) {
                        app.open_value(v);
                    }
                }
            });
        });
    }

    pub fn open_album(self: &Rc<Self>) {
        let Some(t) = self.current() else { return };
        if let Some(id) = t.album_id.filter(|i| !i.is_empty()) {
            self.go(Nav::Page {
                kind: "album".into(),
                id,
                title: t.album.unwrap_or_default(),
                thumbnail: t.thumbnail_url.unwrap_or_default(),
            });
        }
    }

    // ---- A-B repeat ----

    fn place(&self) -> (f64, f64) {
        match &self.back.engine {
            Some(e) => {
                let s = e.snapshot();
                (s.position_secs, s.duration_secs)
            }
            None => (self.s().get_position() as f64 * 95., 95.),
        }
    }

    fn show_ab(&self) {
        let s = self.s();
        let (l, len) = (self.ab.get(), self.place().1);
        let part = |v: f64| {
            if len > 0. {
                (v / len).clamp(0., 1.) as f32
            } else {
                -1.
            }
        };
        s.set_ab_a(l.map_or(-1., |l| part(l.0)));
        s.set_ab_b(l.and_then(|l| l.1).map_or(-1., part));
        s.set_ab_words(
            match l {
                None => String::new(),
                Some((a, None)) => format!("A {}", fmt_secs(a)),
                Some((a, Some(b))) => format!("{}–{}", fmt_secs(a), fmt_secs(b)),
            }
            .into(),
        );
        if let Some(e) = &self.back.engine {
            e.set_ab_loop(l.and_then(|(a, b)| b.map(|b| (a, b))));
        }
    }

    fn press_ab(self: &Rc<Self>) {
        if self.current().is_none() {
            return self.notice("曲を選んでください", false);
        }
        if self.is_guest() {
            return self.notice("Lunar Loungeに参加している間は使えません", true);
        }
        let now = self.place().0;
        match press(now, self.ab.get()) {
            Press::Start => {
                self.ab.set(Some((now, None)));
                self.notice(
                    &format!(
                        "Aを設定しました: {}（もう一度押してBを設定）",
                        fmt_secs(now)
                    ),
                    true,
                );
            }
            Press::Whole => {
                let a = self.ab.get().map_or(0., |l| l.0);
                self.ab.set(Some((a, Some(now))));
                self.notice(
                    &format!("A-Bリピート: {}–{}", fmt_secs(a), fmt_secs(now)),
                    true,
                );
                self.watch(16);
            }
            Press::Clear => return self.clear_ab("A-Bリピートを解除しました"),
        }
        self.show_ab();
    }

    pub fn clear_ab(self: &Rc<Self>, why: &str) {
        if self.ab.take().is_none() {
            return;
        }
        self.show_ab();
        if !why.is_empty() {
            self.notice(why, true);
        }
    }

    /// Someone goes to another place in the song.
    pub fn leave_ab(self: &Rc<Self>, to: f64) {
        if self
            .ab
            .get()
            .is_some_and(|(a, b)| b.is_some_and(|b| to < a || to > b))
        {
            self.clear_ab("シークしたためA-Bリピートを解除しました");
        }
    }

    /// Seconds until the end of the part, while one is repeated.
    pub fn ab_left(&self, now: f64) -> Option<f64> {
        self.ab.get().and_then(|(_, b)| b).map(|b| b - now)
    }

    // ---- pitch and speed ----

    pub fn set_pitch(self: &Rc<Self>, v: i32) {
        let v = v.clamp(-12, 12);
        self.change(|s| s.pitch_semitones = v as _);
        self.s().set_form_note(if v == 0 {
            "原曲に戻しました".into()
        } else {
            format!("音程を {}半音に設定しました", semis(v)).into()
        });
    }

    pub fn set_formant(self: &Rc<Self>, on: bool) {
        self.change(|s| s.pitch_preserve_formant = on);
        self.s().set_form_note(
            if on {
                "フォルマント補正を有効にしました"
            } else {
                "フォルマント補正を無効にしました"
            }
            .into(),
        );
    }

    pub fn show_tools(&self) {
        let st = self.set.borrow();
        let s = self.s();
        let p = st.pitch_semitones;
        s.set_pitch(p);
        s.set_formant(st.pitch_preserve_formant);
        s.set_pitch_words(if p == 0 { "".into() } else { semis(p).into() });
        s.set_speed_words(speed_words(st.playback_speed).into());
        s.set_more_inline(st.expand_player_actions);
        s.set_pinned(st.mini_always_on_top);
    }

    // ---- sleep timer ----

    /// Minutes, 0 for the end of the song, below 0 for never.
    pub fn set_sleep(self: &Rc<Self>, minutes: i32) {
        self.s().set_modal("".into());
        self.sleep_timer.stop();
        self.sleep.set(match minutes {
            0 => Sleep::SongEnd,
            m if m < 0 => Sleep::Off,
            m => {
                let time = Duration::from_secs(m as u64 * 60);
                let me = self.clone();
                self.sleep_timer
                    .start(TimerMode::SingleShot, time, move || me.fall_asleep());
                Sleep::At(Instant::now() + time)
            }
        });
        self.show_sleep();
    }

    pub fn show_sleep(&self) {
        let s = self.s();
        s.set_sleep_counts(matches!(self.sleep.get(), Sleep::At(_)));
        s.set_sleep_words(
            match self.sleep.get() {
                Sleep::Off => String::new(),
                Sleep::SongEnd => "曲の終わりまで".into(),
                Sleep::At(t) => {
                    let left = t
                        .saturating_duration_since(Instant::now())
                        .as_secs_f64()
                        .ceil() as u64;
                    format!("{}:{:02}", left / 60, left % 60)
                }
            }
            .into(),
        );
    }

    fn fall_asleep(self: &Rc<Self>) {
        self.sleep.set(Sleep::Off);
        self.show_sleep();
        if self.is_guest() {
            // The others go on.
            self.end_lounge();
        }
        self.hold();
    }

    /// A song has ended. Says whether that was the end for today.
    pub fn slept(&self) -> bool {
        let now = self.sleep.get() == Sleep::SongEnd;
        if now {
            self.sleep.set(Sleep::Off);
            self.show_sleep();
        }
        now
    }

    // ---- download ----

    /// `told`: asked for in a menu, so that the answer is also shown outside the player.
    pub fn download(self: &Rc<Self>, id: String, title: String, pic: &str, told: bool) {
        self.notice(
            if told {
                "ダウンロード中…"
            } else {
                "ダウンロードを開始しています…"
            },
            false,
        );
        let (back, pic) = (self.back.clone(), pic.to_string());
        let dir = resolve_download_dir(&self.set.borrow().download_dir)
            .to_string_lossy()
            .to_string();
        if !told {
            self.s().set_downloading(true);
        }
        self.back.rt.spawn_blocking(move || {
            let cookies = back
                .auth
                .as_ref()
                .and_then(|a| a.materialize_temp_cookie_file().ok().flatten());
            let mut last = -1;
            let done = if back.auth.is_none() {
                Err("ネットワークを使えません".to_string())
            } else {
                back.downloads
                    .download_blocking(id, title.clone(), &dir, cookies, move |p| {
                        let p = p.round() as i32;
                        if p < 100 && std::mem::replace(&mut last, p) != p {
                            on_ui(move |app| app.notice(&format!("ダウンロード中… {p}%"), false));
                        }
                    })
            };
            on_ui(move |app| {
                if !told {
                    app.s().set_downloading(false);
                }
                match done {
                    Ok(d) => {
                        let at = d.file_path.unwrap_or(d.dir);
                        app.notice(&format!("保存しました: {}", at.display()), true);
                        if told {
                            app.toast_with(
                                "ダウンロード完了",
                                &title,
                                &pic,
                                crate::pages::ToastAction::Settings("ダウンロード・キャッシュ"),
                                4500,
                            );
                        }
                    }
                    Err(e) => {
                        app.notice(&format!("ダウンロード失敗: {e}"), false);
                        if told {
                            app.toast_with(
                                "ダウンロード失敗",
                                &e,
                                &pic,
                                crate::pages::ToastAction::Settings("ダウンロード・キャッシュ"),
                                4500,
                            );
                        }
                    }
                }
            });
        });
    }

    pub fn download_value(self: &Rc<Self>, v: &Value) {
        self.download(
            crate::text(v, "id").into(),
            crate::text(v, "title").into(),
            crate::text(v, "thumbnail"),
            true,
        );
    }

    pub fn pick_download_dir(self: &Rc<Self>) {
        let now = resolve_download_dir(&self.set.borrow().download_dir);
        let start = if now.is_dir() {
            Some(now)
        } else {
            now.parent().filter(|p| p.is_dir()).map(Into::into)
        };
        let mut ask = rfd::AsyncFileDialog::new().set_title("ダウンロード先フォルダを選択");
        if let Some(d) = start {
            ask = ask.set_directory(d);
        }
        self.back.rt.spawn(async move {
            if let Some(d) = ask.pick_folder().await {
                let dir = d.path().to_string_lossy().to_string();
                on_ui(move |app| app.change(|s| s.download_dir = dir));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loop_button_goes_round() {
        assert_eq!(press(10., None), Press::Start);
        assert_eq!(press(11., Some((10., None))), Press::Clear);
        assert_eq!(press(5., Some((10., None))), Press::Clear);
        assert_eq!(press(13., Some((10., None))), Press::Whole);
        assert_eq!(press(13., Some((10., Some(12.)))), Press::Clear);
    }

    #[test]
    fn speeds_go_round() {
        let mut v = 1.;
        let all: Vec<String> = (0..6)
            .map(|_| {
                v = next_speed(v);
                speed_words(v)
            })
            .collect();
        assert_eq!(all, ["1.25x", "1.5x", "2x", "0.5x", "0.75x", "1.0x"]);
        assert_eq!(next_speed(1.1), 1.);
        assert_eq!((semis(2), semis(-3)), ("+2".into(), "-3".into()));
    }
}
