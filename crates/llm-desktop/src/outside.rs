//! Everything that tells others what is playing or lets them steer it: the system's media
//! controls and tray, notifications, Discord, Last.fm, the history of the account and the
//! local API. Whatever is switched off is not even made.
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use llm_api::{
    ApiCommand, ApiSearchFn, ApiServerController, DiscordRpcClient, LastfmController,
    UpdateController, UpdateStatus,
};
use llm_core::{AppSettings, PlaybackSnapshot, PlaybackStatus, Track};
use llm_ytm::cookies::YtmHistorySyncer;
use serde_json::{json, Value};
use slint::winit_030::WinitWindowAccessor;
use slint::{ComponentHandle, TimerMode};

#[cfg(target_os = "linux")]
use crate::Back;
use crate::{on_ui, App};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const EXPORT_FORMAT: &str = "lunar-light-music-settings";
const IMPORT_MAX: u64 = 1024 * 1024;

#[derive(Default)]
pub struct Outside {
    discord: Option<DiscordRpcClient>,
    lastfm: Option<LastfmController>,
    history: Option<YtmHistorySyncer>,
    api: Option<ApiServerController>,
    pub updates: Option<UpdateController>,
    /// What was last switched on or off.
    set: Option<(bool, bool, bool, u16, String)>,
    #[cfg(target_os = "linux")]
    keys: Option<tokio::task::JoinHandle<()>>,
    #[cfg(target_os = "linux")]
    tray: Option<tokio::task::JoinHandle<()>>,
    #[cfg(not(target_os = "linux"))]
    keys: Option<global_hotkey::GlobalHotKeyManager>,
    #[cfg(not(target_os = "linux"))]
    tray: Option<tray_icon::TrayIcon>,
    #[cfg(windows)]
    smtc: Option<crate::smtc::Smtc>,
}

#[cfg(target_os = "linux")]
impl Back {
    pub fn speed(&self) -> f32 {
        f32::from_bits(self.speed_bits.load(Ordering::Relaxed))
    }
}

/// What a picture for a notification is in: width, height, row length, alpha, bits, channels, points.
#[cfg(target_os = "linux")]
type Picture = (i32, i32, i32, bool, i32, i32, Vec<u8>);

#[cfg(target_os = "linux")]
async fn notify(back: Arc<Back>, t: Track) -> zbus::Result<()> {
    use std::collections::HashMap;
    use zbus::zvariant::Value as V;
    static BUS: tokio::sync::OnceCell<zbus::Connection> = tokio::sync::OnceCell::const_new();
    static LAST: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let url = t.thumbnail_url.clone().unwrap_or_default();
    let pic = if url.is_empty() {
        None
    } else {
        back.art
            .thumb(
                url,
                crate::Shape::Tile {
                    side: 96.,
                    radius: 0.,
                },
                1.,
            )
            .await
    };
    let bus = BUS.get_or_try_init(zbus::Connection::session).await?;
    let mut hints: HashMap<&str, V> = HashMap::from([
        ("desktop-entry", V::from("lunar-light-music")),
        ("transient", V::from(true)),
    ]);
    if let Some(p) = pic {
        let (w, h) = (p.width() as i32, p.height() as i32);
        let data: Picture = (w, h, w * 4, true, 8, 4, p.as_bytes().to_vec());
        hints.insert("image-data", V::from(data));
    }
    let what = (
        "Lunar Light Music",
        LAST.load(Ordering::Relaxed),
        "",
        t.title.as_str(),
        t.artists.join(", "),
        Vec::<&str>::new(),
        hints,
        5000i32,
    );
    let answer = bus
        .call_method(
            Some("org.freedesktop.Notifications"),
            "/org/freedesktop/Notifications",
            Some("org.freedesktop.Notifications"),
            "Notify",
            &what,
        )
        .await?;
    LAST.store(answer.body().deserialize::<u32>()?, Ordering::Relaxed);
    Ok(())
}

/// The settings without anything secret or personal.
fn without_secrets(st: &AppSettings) -> AppSettings {
    let mut s = st.clone();
    for t in [
        &mut s.api_token,
        &mut s.lastfm_api_key,
        &mut s.lastfm_api_secret,
        &mut s.lastfm_session_key,
        &mut s.lastfm_username,
        &mut s.cookie_browser,
        &mut s.cookie_file_path,
    ] {
        t.clear();
    }
    s
}

/// Settings from a file, with what is secret kept as it is here.
fn merged(now: &AppSettings, raw: &str) -> Result<AppSettings, String> {
    let v: Value =
        serde_json::from_str(raw).map_err(|e| format!("JSONの読み込みに失敗しました: {e}"))?;
    if !v.is_object() {
        return Err("設定ファイルの形式が正しくありません".into());
    }
    let inner = v.get("settings").cloned().unwrap_or(v);
    let mut s: AppSettings = serde_json::from_value(inner)
        .map_err(|e| format!("設定データの形式が正しくありません: {e}"))?;
    let n = now.clone();
    (s.api_token, s.lastfm_api_key, s.lastfm_api_secret) =
        (n.api_token, n.lastfm_api_key, n.lastfm_api_secret);
    (
        s.lastfm_session_key,
        s.lastfm_username,
        s.cookie_browser,
        s.cookie_file_path,
    ) = (
        n.lastfm_session_key,
        n.lastfm_username,
        n.cookie_browser,
        n.cookie_file_path,
    );
    s.volume = s.volume.clamp(0., 1.);
    s.audio_cache_max_mb = s.audio_cache_max_mb.clamp(16, 8192);
    s.crossfade_secs = s.crossfade_secs.min(12);
    s.playback_speed = s.playback_speed.clamp(0.5, 2.);
    s.pitch_semitones = s.pitch_semitones.clamp(-12, 12);
    s.window_opacity = if s.window_opacity.is_finite() {
        s.window_opacity.clamp(0.25, 1.)
    } else {
        1.
    };
    s.preamp_db = s.preamp_db.clamp(-12., 12.);
    s.lyrics_font_size = s.lyrics_font_size.clamp(11, 28);
    if s.api_port < 1024 {
        s.api_port = 26538;
    }
    Ok(s)
}

impl App {
    // ---- the window ----

    pub fn show_window(self: &Rc<Self>) {
        let w = self.ui.window();
        let _ = self.ui.show();
        w.set_minimized(false);
        w.with_winit_window(|w| w.focus_window());
        if self.hidden.replace(false) {
            self.redo_art();
            self.watch(1);
            self.animate();
            self.picture_due();
        }
    }

    pub fn show_if_hidden(self: &Rc<Self>) {
        if self.hidden.get() {
            self.show_window();
        }
    }

    pub fn flip_window(self: &Rc<Self>) {
        if self.hidden.get() || self.ui.window().is_minimized() {
            self.show_window();
        } else {
            self.hide_window();
        }
    }

    fn hide_window(self: &Rc<Self>) {
        self.keep_playback();
        self.hidden.set(true);
        self.frames.stop();
        self.picture_due();
        let _ = self.ui.hide();
    }

    /// Into the tray, if that is wanted and there is an icon to come back with.
    pub fn close_window(self: &Rc<Self>) {
        let into = {
            let st = self.set.borrow();
            st.close_to_tray && st.show_tray_icon && self.back.tray_there.load(Ordering::Acquire)
        };
        if into {
            self.hide_window();
        } else {
            let _ = slint::quit_event_loop();
        }
    }

    // ---- being steered ----

    pub fn set_playing(self: &Rc<Self>, on: bool) {
        if self.s().get_playing() != on {
            self.toggle();
        } else if !on {
            // It may be about to go on by itself.
            self.hold();
        }
    }

    pub fn seek_to(self: &Rc<Self>, to: f64) {
        let Some(e) = &self.back.engine else { return };
        let len = e.snapshot().duration_secs;
        if len > 0. && to.is_finite() {
            let to = to.clamp(0., len);
            self.leave_ab(to);
            self.go_to(to);
            self.watch(30);
        }
    }

    pub fn command(self: &Rc<Self>, c: ApiCommand) {
        let s = self.s();
        match c {
            ApiCommand::Play => self.set_playing(true),
            ApiCommand::Pause => self.set_playing(false),
            ApiCommand::TogglePlay => self.toggle(),
            ApiCommand::Next => self.step_queue(true),
            ApiCommand::Previous => self.step_queue(false),
            ApiCommand::Like | ApiCommand::Dislike => {
                if s.get_liked() != matches!(c, ApiCommand::Like) {
                    self.toggle_like();
                }
            }
            ApiCommand::SeekTo(at) => self.seek_to(at),
            ApiCommand::GoBack(by) => self.seek_by(-by),
            ApiCommand::GoForward(by) => self.seek_by(by),
            ApiCommand::ToggleShuffle => s.invoke_toggle_shuffle(),
            ApiCommand::SwitchRepeat(n) => (0..n.clamp(1, 3)).for_each(|_| s.invoke_cycle_repeat()),
            ApiCommand::SetVolume(v) if v.is_finite() => self.set_volume(v.clamp(0., 1.)),
            ApiCommand::SetVolume(_) => {}
            ApiCommand::ToggleMute => self.toggle_mute(),
            ApiCommand::PlaySong {
                video_id,
                title,
                artist,
                thumbnail,
                ..
            } => {
                let some = |t: String| (!t.is_empty()).then_some(t);
                let track = Track {
                    id: video_id.clone(),
                    title: some(title.clone()).unwrap_or(video_id.clone()),
                    artists: vec![some(artist).unwrap_or("YouTube Music".into())],
                    artist_id: None,
                    album: None,
                    album_id: None,
                    duration_secs: None,
                    thumbnail_url: some(thumbnail),
                };
                let Some(ytm) = self.back.ytm.clone().filter(|_| title.is_empty()) else {
                    return self.start(track, None, None);
                };
                self.back.rt.spawn(async move {
                    let found = ytm
                        .search_tracks(&video_id)
                        .await
                        .ok()
                        .and_then(|v| v.into_iter().find(|t| t.id == video_id))
                        .unwrap_or(track);
                    on_ui(move |app| app.start(found, None, None));
                });
            }
            ApiCommand::QueueAdd {
                track,
                insert_after_current,
            } => {
                if self.lounge_adds(vec![track.clone()], insert_after_current) {
                    return;
                }
                if insert_after_current {
                    self.queue.borrow_mut().play_next(track)
                } else {
                    self.queue.borrow_mut().enqueue_end(track)
                };
                self.sync_queue();
            }
            ApiCommand::QueueJump(i) => self.play_at(i),
            ApiCommand::QueueClear => self.queue_clear(),
            ApiCommand::QueueMove { from, to } => self.queue_move(from, to),
            ApiCommand::QueueRemove(i) => self.queue_remove(i),
            ApiCommand::SetFullscreen(_) | ApiCommand::Focus => {}
        }
        self.publish();
    }

    // ---- telling ----

    /// Brings what others read up to date.
    pub fn publish(&self) {
        let Some(e) = &self.back.engine else { return };
        let snap = e.snapshot();
        self.tell_phone(&snap);
        self.tell_lounge(&snap);
        {
            let q = self.queue.borrow();
            let mut w = self.back.say.write().unwrap();
            w.current_track = snap.current_track.or_else(|| q.current().cloned());
            w.is_paused = snap.status != PlaybackStatus::Playing;
            (w.position_secs, w.duration_secs, w.volume, w.muted) = (
                snap.position_secs,
                snap.duration_secs,
                snap.volume,
                snap.muted,
            );
            (w.shuffle, w.repeat, w.queue_index, w.underrun_count) =
                (q.shuffle, q.repeat, q.current_index, snap.underrun_count);
            w.liked = self.s().get_liked();
            // The list itself is only kept twice while someone may ask for it.
            if self.outside.borrow().api.is_some() && w.queue_items != q.items {
                w.queue_items = q.items.clone();
            }
        }
        self.back.changed.notify_one();
    }

    /// Called whenever the player was looked at.
    pub fn tell(self: &Rc<Self>, snap: &PlaybackSnapshot) {
        self.publish();
        let st = self.set.borrow();
        let mut o = self.outside.borrow_mut();
        let rt = &self.back.rt;
        let playing = snap.status == PlaybackStatus::Playing;
        let track = snap.current_track.as_ref();
        let mut wants = false;
        if st.discord_presence || o.discord.is_some() {
            let shown = track.filter(|_| {
                !matches!(snap.status, PlaybackStatus::Idle | PlaybackStatus::Error(_))
            });
            o.discord
                .get_or_insert_with(|| DiscordRpcClient::new(rt))
                .maybe_update(
                    &st,
                    shown,
                    snap.status == PlaybackStatus::Paused,
                    snap.position_secs,
                    snap.duration_secs,
                );
            wants = true;
        }
        if st.lastfm_enabled && !st.lastfm_session_key.is_empty() {
            o.lastfm.get_or_insert_with(LastfmController::new).on_tick(
                rt,
                &st,
                track,
                playing,
                snap.position_secs,
                snap.duration_secs,
            );
            wants = true;
        }
        let client = if st.ytm_history_sync || o.history.is_some() {
            self.back.client()
        } else {
            None
        };
        if client.is_some() || o.history.is_some() {
            let h = o.history.get_or_insert_with(YtmHistorySyncer::new);
            h.on_tick(
                rt,
                client.as_ref(),
                st.ytm_history_sync,
                track.map(|t| t.id.as_str()),
                !playing,
                snap.position_secs,
                snap.duration_secs,
                snap.volume,
                snap.muted,
            );
            wants = true;
        }
        #[cfg(windows)]
        if let Some(c) = &mut o.smtc {
            c.tell(snap);
        }
        // Discord takes news only every half second, and nothing looks at a player that
        // stands still: the last state is told once more.
        if wants && !playing {
            let me = self.clone();
            self.tell_timer.start(
                TimerMode::SingleShot,
                Duration::from_millis(600),
                move || me.tell_last(),
            );
        } else {
            self.tell_timer.stop();
        }
    }

    fn tell_last(&self) {
        let (Some(e), Some(d)) = (&self.back.engine, &mut self.outside.borrow_mut().discord) else {
            return;
        };
        let snap = e.snapshot();
        let shown = snap
            .current_track
            .as_ref()
            .filter(|_| !matches!(snap.status, PlaybackStatus::Idle | PlaybackStatus::Error(_)));
        d.maybe_update(
            &self.set.borrow(),
            shown,
            snap.status == PlaybackStatus::Paused,
            snap.position_secs,
            snap.duration_secs,
        );
    }

    pub fn notify_song(&self, t: &Track) {
        if self.set.borrow().notify_on_track_change {
            self.notify_as(t.clone());
        }
    }

    /// A message of the system that is not about a song.
    pub fn notify_words(&self, title: &str, words: &str) {
        self.notify_as(Track {
            id: String::new(),
            title: title.into(),
            artists: vec![words.into()],
            artist_id: None,
            album: None,
            album_id: None,
            duration_secs: None,
            thumbnail_url: None,
        });
    }

    fn notify_as(&self, t: Track) {
        if self.back.engine.is_none() {
            return;
        }
        #[cfg(target_os = "linux")]
        {
            let back = self.back.clone();
            self.back.rt.spawn(async move {
                if let Err(e) = notify(back, t).await {
                    eprintln!("notification: {e}");
                }
            });
        }
        #[cfg(windows)]
        self.back.rt.spawn_blocking(move || {
            if let Err(e) = crate::smtc::notify(&t.title, &t.artists.join(", ")) {
                eprintln!("notification: {e}");
            }
        });
        #[cfg(not(any(target_os = "linux", windows)))]
        drop(t);
    }

    // ---- switching on and off ----

    pub fn sync_outside(self: &Rc<Self>) {
        if self.back.engine.is_none() {
            return;
        }
        let st = self.set.borrow().clone();
        self.back
            .speed_bits
            .store(st.playback_speed.to_bits(), Ordering::Relaxed);
        let port = std::env::var("LLM_API_PORT")
            .ok()
            .and_then(|p| p.parse::<u16>().ok());
        let want = (
            st.media_keys,
            st.show_tray_icon,
            st.api_enabled || port.is_some(),
            port.unwrap_or(st.api_port),
            st.api_token.clone(),
        );
        let mut o = self.outside.borrow_mut();
        let was = o.set.replace(want.clone());
        if was.as_ref() == Some(&want) {
            return;
        }
        let was = was.unwrap_or_default();
        if was.0 != want.0 {
            self.switch_keys(&mut o, want.0);
        }
        if was.1 != want.1 {
            self.switch_tray(&mut o, want.1);
        }
        if (was.2, was.3, &was.4) != (want.2, want.3, &want.4) && (was.2 || want.2) {
            self.switch_api(&mut o, want.2, want.3, &want.4);
        }
        drop(o);
        self.publish();
        if !want.1 {
            self.show_if_hidden();
        }
    }

    #[cfg(target_os = "linux")]
    fn switch_keys(&self, o: &mut Outside, on: bool) {
        if let Some(t) = o.keys.take() {
            t.abort();
        }
        if on {
            o.keys = Some(self.back.rt.spawn(crate::mpris::serve(self.back.clone())));
        }
    }

    #[cfg(target_os = "linux")]
    fn switch_tray(&self, o: &mut Outside, on: bool) {
        if let Some(t) = o.tray.take() {
            t.abort();
            self.back.tray_there.store(false, Ordering::Release);
        }
        if on {
            o.tray = Some(
                self.back
                    .rt
                    .spawn(crate::tray::linux::serve(self.back.clone())),
            );
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn switch_keys(&self, o: &mut Outside, on: bool) {
        use global_hotkey::hotkey::{Code, HotKey};
        use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
        // Dropping it gives the keys back.
        o.keys = None;
        if !on {
            return;
        }
        let keys = [
            Code::MediaPlayPause,
            Code::MediaTrackNext,
            Code::MediaTrackPrevious,
            Code::MediaStop,
        ]
        .map(|c| HotKey::new(None, c));
        let ids = keys.map(|k| k.id());
        match GlobalHotKeyManager::new() {
            Ok(m) => {
                for k in keys {
                    if let Err(e) = m.register(k) {
                        eprintln!("media key: {e}");
                    }
                }
                GlobalHotKeyEvent::set_event_handler(Some(move |e: GlobalHotKeyEvent| {
                    if e.state == HotKeyState::Pressed {
                        match ids.iter().position(|i| *i == e.id) {
                            Some(0) => on_ui(|a| a.toggle()),
                            Some(1) => on_ui(|a| a.step_queue(true)),
                            Some(2) => on_ui(|a| a.s().invoke_prev()),
                            Some(3) => on_ui(|a| a.set_playing(false)),
                            _ => {}
                        }
                    }
                }));
                o.keys = Some(m);
            }
            Err(e) => eprintln!("media keys: {e}"),
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn switch_tray(&self, o: &mut Outside, on: bool) {
        o.tray = None;
        if on {
            match crate::tray::other::make() {
                Ok(t) => o.tray = Some(t),
                Err(e) => eprintln!("tray: {e}"),
            }
        }
        self.back
            .tray_there
            .store(o.tray.is_some(), Ordering::Release);
    }

    /// Windows' media controls belong to a window that is already open.
    #[cfg(windows)]
    pub fn start_smtc(&self) {
        self.outside.borrow_mut().smtc = crate::smtc::Smtc::new(self.ui.window());
    }

    fn switch_api(&self, o: &mut Outside, on: bool, port: u16, token: &str) {
        let Some(ytm) = self.back.ytm.clone() else {
            return;
        };
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let search: ApiSearchFn = Arc::new(move |q: String| {
            let ytm = ytm.clone();
            Box::pin(async move { ytm.search_tracks(&q).await })
        });
        let api = o.api.get_or_insert_with(ApiServerController::new);
        api.sync(
            &self.back.rt,
            on,
            port,
            token,
            self.back.say.clone(),
            tx,
            search,
            Arc::new(|| {}),
        );
        if on {
            self.back.rt.spawn(async move {
                while let Some(c) = rx.recv().await {
                    on_ui(move |app| app.command(c));
                }
            });
        } else {
            o.api = None;
            self.back.say.write().unwrap().queue_items.clear();
        }
    }

    // ---- what the settings page says ----

    /// While the page is open the states are looked at again from time to time.
    pub fn watch_states(self: &Rc<Self>) {
        self.read_states();
        let me = self.clone();
        self.states_timer
            .start(TimerMode::Repeated, Duration::from_secs(2), move || {
                if me.settings_open() && !me.hidden.get() {
                    me.read_states();
                } else {
                    me.states_timer.stop();
                }
            });
    }

    fn read_states(&self) {
        {
            let o = self.outside.borrow();
            let mut a = self.around.borrow_mut();
            a.discord = o
                .discord
                .as_ref()
                .map_or("無効".into(), |d| d.status_text());
            a.update = o.updates.as_ref().map(|u| u.state());
        }
        self.sync_settings();
    }

    pub fn check_updates(self: &Rc<Self>) {
        self.outside
            .borrow_mut()
            .updates
            .get_or_insert_with(|| UpdateController::new(VERSION.into()))
            .check_now(&self.back.rt);
        if self.settings_open() {
            self.watch_states();
        }
    }

    /// Some seconds after the start, when nothing else needs the network.
    pub fn check_updates_later(self: &Rc<Self>) {
        if self.set.borrow().auto_check_updates
            && std::env::var_os("LLM_DISABLE_UPDATE_CHECK").is_none()
        {
            let me = self.clone();
            slint::Timer::single_shot(Duration::from_secs(3), move || {
                me.check_updates();
                me.say_update(30);
            });
        }
    }

    pub fn open_release(&self) {
        if let Some(u) = &self.outside.borrow().updates {
            let _ = open::that_detached(u.release_page_url());
        }
    }

    pub fn lastfm_start(self: &Rc<Self>) {
        self.lastfm_ask(
            |l, app, slot| {
                let st = app.set.borrow();
                let own = Arc::new(Mutex::new(None));
                l.start_auth(
                    &app.back.rt,
                    st.lastfm_api_key.clone(),
                    st.lastfm_api_secret.clone(),
                    own.clone(),
                );
                wait(app, own, slot);
            },
            |app, done| match done {
                Ok(url) => {
                    let _ = open::that_detached(url);
                    let mut a = app.around.borrow_mut();
                    (a.lastfm_waits, a.lastfm) = (true, String::new());
                }
                Err(e) => app.around.borrow_mut().lastfm = format!("エラー: {e}"),
            },
        );
    }

    pub fn lastfm_finish(self: &Rc<Self>) {
        self.lastfm_ask(
            |l, app, slot| {
                let st = app.set.borrow();
                let own = Arc::new(Mutex::new(None));
                l.complete_auth(
                    &app.back.rt,
                    st.lastfm_api_key.clone(),
                    st.lastfm_api_secret.clone(),
                    own.clone(),
                );
                wait(app, own, slot);
            },
            |app, done| match done {
                Ok((key, name)) => {
                    {
                        let mut a = app.around.borrow_mut();
                        (a.lastfm_waits, a.lastfm) = (false, String::new());
                    }
                    app.change(|s| {
                        (s.lastfm_session_key, s.lastfm_username, s.lastfm_enabled) =
                            (key, name, true)
                    });
                }
                Err(e) => app.around.borrow_mut().lastfm = format!("エラー: {e}"),
            },
        );
    }

    fn lastfm_ask<T: Send + 'static>(
        self: &Rc<Self>,
        ask: impl FnOnce(&LastfmController, &Rc<App>, Box<dyn FnOnce(Result<T, String>) + Send>),
        then: fn(&Rc<App>, Result<T, String>),
    ) {
        let mut o = self.outside.borrow_mut();
        let l = o.lastfm.get_or_insert_with(LastfmController::new);
        ask(
            l,
            self,
            Box::new(move |done| {
                on_ui(move |app| {
                    then(app, done);
                    app.refresh_if_open();
                })
            }),
        );
    }

    pub fn lastfm_leave(self: &Rc<Self>) {
        if let Some(mut l) = self.outside.borrow_mut().lastfm.take() {
            l.disconnect();
        }
        {
            let mut a = self.around.borrow_mut();
            (a.lastfm_waits, a.lastfm) = (false, String::new());
        }
        self.change(|s| {
            s.lastfm_session_key.clear();
            s.lastfm_username.clear();
            s.lastfm_enabled = false;
        });
    }

    // ---- settings as a file ----

    pub fn export_settings(self: &Rc<Self>) {
        let all = json!({ "format": EXPORT_FORMAT, "version": 1, "settings": without_secrets(&self.set.borrow()) });
        let ask = rfd::AsyncFileDialog::new()
            .set_title("設定をエクスポート")
            .set_file_name("lunar-light-music-settings.json")
            .add_filter("JSON", &["json"]);
        self.back.rt.spawn(async move {
            let Some(f) = ask.save_file().await else {
                return;
            };
            let bytes = serde_json::to_vec_pretty(&all).unwrap_or_default();
            let done = std::fs::write(f.path(), bytes);
            let at = f.path().to_string_lossy().to_string();
            on_ui(move |app| match done {
                Ok(()) => app.toast_with(
                    "設定をエクスポートしました",
                    &at,
                    "",
                    crate::pages::ToastAction::Settings("このアプリについて"),
                    4500,
                ),
                Err(e) => app.toast_with(
                    "エクスポートに失敗しました",
                    &format!("ファイルの書き込みに失敗しました: {e}"),
                    "",
                    crate::pages::ToastAction::Settings("このアプリについて"),
                    4500,
                ),
            });
        });
    }

    pub fn import_settings(self: &Rc<Self>) {
        let ask = rfd::AsyncFileDialog::new()
            .set_title("設定をインポート")
            .add_filter("JSON", &["json"]);
        self.back.rt.spawn(async move {
            let Some(f) = ask.pick_file().await else {
                return;
            };
            let path = f.path().to_path_buf();
            let raw = match std::fs::metadata(&path) {
                Ok(m) if m.len() > IMPORT_MAX => {
                    Err("設定ファイルが大きすぎます（上限 1 MB）".to_string())
                }
                _ => std::fs::read_to_string(&path)
                    .map_err(|e| format!("ファイルの読み込みに失敗しました: {e}")),
            };
            on_ui(move |app| match raw.and_then(|r| app.take_settings(&r)) {
                Ok(()) => app.toast_with(
                    "設定をインポートしました",
                    &path.to_string_lossy(),
                    "",
                    crate::pages::ToastAction::Settings("このアプリについて"),
                    4500,
                ),
                Err(e) => app.toast_with(
                    "インポートに失敗しました",
                    &e,
                    "",
                    crate::pages::ToastAction::Settings("このアプリについて"),
                    4500,
                ),
            });
        });
    }

    pub fn take_settings(self: &Rc<Self>, raw: &str) -> Result<(), String> {
        let next = merged(&self.set.borrow(), raw)?;
        let device = next.audio_output_device.clone();
        if let Some(c) = &self.back.cache {
            c.set_max_bytes(next.audio_cache_max_mb << 20);
        }
        let volume = next.volume;
        self.change(|s| *s = next);
        self.set_volume(volume);
        let back = self.back.clone();
        self.back.rt.spawn_blocking(move || {
            if let Some(e) = &back.engine {
                let _ = e.set_output_device((!device.trim().is_empty()).then_some(device));
            }
        });
        Ok(())
    }
}

/// The library leaves its answer in a place that has to be looked at.
fn wait<T: Send + 'static>(
    app: &App,
    slot: Arc<Mutex<Option<Result<T, String>>>>,
    then: Box<dyn FnOnce(Result<T, String>) + Send>,
) {
    app.back.rt.spawn(async move {
        for _ in 0..400 {
            if let Some(done) = slot.lock().unwrap().take() {
                return then(done);
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        then(Err("応答がありませんでした（タイムアウト）".into()));
    });
}

/// The words of the update line, and whether there is something to fetch.
pub fn update_words(u: &Option<llm_api::UpdateState>) -> (String, bool) {
    let Some(u) = u else {
        return ("未確認".into(), false);
    };
    match u.status {
        UpdateStatus::Checking => ("確認中...".into(), false),
        UpdateStatus::Available => (format!("v{} が利用可能", u.available_version), true),
        UpdateStatus::Downloading => (format!("ダウンロード中 {}%", u.progress), false),
        UpdateStatus::Downloaded => (
            format!("v{} の準備ができました", u.available_version),
            false,
        ),
        UpdateStatus::NotAvailable => ("最新です".into(), false),
        UpdateStatus::Error => (
            if u.message.is_empty() {
                "エラー".into()
            } else {
                format!("エラー: {}", u.message)
            },
            true,
        ),
        _ => ("未確認".into(), false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_stay_out_of_the_file_and_survive_reading_one() {
        let here = AppSettings {
            api_token: "geheim".into(),
            lastfm_session_key: "geheim".into(),
            lyrics_font_size: 20,
            ..Default::default()
        };
        let out = serde_json::to_string(
            &json!({ "format": EXPORT_FORMAT, "settings": without_secrets(&here) }),
        )
        .unwrap();
        assert!(!out.contains("geheim"));
        let back = merged(
            &AppSettings {
                api_token: "eigen".into(),
                ..Default::default()
            },
            &out,
        )
        .unwrap();
        assert_eq!(
            (back.api_token.as_str(), back.lyrics_font_size),
            ("eigen", 20)
        );
    }

    #[test]
    fn odd_files_are_refused_or_put_right() {
        let now = AppSettings::default();
        assert!(merged(&now, "[]").is_err() && merged(&now, "x").is_err());
        let mut v = serde_json::to_value(&now).unwrap();
        v["volume"] = 9.0.into();
        v["api_port"] = 80.into();
        let s = merged(&now, &v.to_string()).unwrap();
        assert_eq!((s.volume, s.api_port), (1., 26538));
    }
}
