//! Minimal MPRIS D-Bus player service (Linux media keys / desktop widgets).
//!
//! Wayland has no X11-style global grabs for media keys; the compositor
//! routes them to the MPRIS player on the session bus, so this is the
//! correct Linux integration (the global-shortcut plugin covers
//! Windows/macOS/X11). Property getters read live engine state on each
//! call, so no signal plumbing is needed for basic widget support.

use std::collections::HashMap;
use std::sync::Arc;

use llm_api::ApiCommand;
use llm_core::{PlaybackStatus, RepeatMode};

use crate::state::TauriAppState;

pub struct MprisPlayer {
    state: Arc<TauriAppState>,
}

fn track_object_path(track_id: &str) -> String {
    let mut object_id: String = track_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if object_id.is_empty() {
        object_id.push('_');
    }
    format!("/org/mpris/MediaPlayer2/track/{object_id}")
}

impl MprisPlayer {
    fn snapshot(&self) -> llm_core::PlaybackSnapshot {
        self.state.engine.snapshot()
    }
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl MprisPlayer {
    fn play(&self) {
        self.state.handle_api_command(ApiCommand::Play);
    }

    fn pause(&self) {
        self.state.handle_api_command(ApiCommand::Pause);
    }

    fn play_pause(&self) {
        self.state.handle_api_command(ApiCommand::TogglePlay);
    }

    fn stop(&self) {
        self.state.engine.set_paused(true);
        self.state.engine.seek(0.0);
    }

    fn next(&self) {
        self.state.handle_api_command(ApiCommand::Next);
    }

    fn previous(&self) {
        if self.snapshot().position_secs > 3.0 {
            self.state.engine.seek(0.0);
        } else {
            self.state.handle_api_command(ApiCommand::Previous);
        }
    }

    fn seek(&self, offset_us: i64) {
        let pos = self.snapshot().position_secs + offset_us as f64 / 1_000_000.0;
        self.state.engine.seek(pos.max(0.0));
    }

    fn set_position(&self, track_id: zbus::zvariant::ObjectPath<'_>, position_us: i64) {
        if position_us < 0 {
            return;
        }
        let snap = self.snapshot();
        let Some(track) = snap.current_track else {
            return;
        };
        let expected = track_object_path(&track.id);
        if track_id.as_str() != expected {
            return;
        }
        self.state
            .engine
            .seek((position_us as f64 / 1_000_000.0).max(0.0));
    }

    #[zbus(property)]
    fn playback_status(&self) -> &'static str {
        let snap = self.snapshot();
        match snap.status {
            PlaybackStatus::Playing => "Playing",
            PlaybackStatus::Paused | PlaybackStatus::Loading => "Paused",
            PlaybackStatus::Ended | PlaybackStatus::Idle | PlaybackStatus::Error(_) => "Stopped",
        }
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<&'static str, zbus::zvariant::Value<'_>> {
        let mut map = HashMap::new();
        let snap = self.snapshot();
        let Some(track) = snap.current_track else {
            return map;
        };
        if let Ok(path) = zbus::zvariant::ObjectPath::try_from(track_object_path(&track.id)) {
            map.insert("mpris:trackid", zbus::zvariant::Value::ObjectPath(path));
        }
        if snap.duration_secs > 0.0 {
            map.insert(
                "mpris:length",
                zbus::zvariant::Value::I64((snap.duration_secs * 1_000_000.0) as i64),
            );
        }
        map.insert(
            "xesam:title",
            zbus::zvariant::Value::Str(zbus::zvariant::Str::from(track.title.clone())),
        );
        if !track.artists.is_empty() {
            map.insert(
                "xesam:artist",
                zbus::zvariant::Value::new(track.artists.clone()),
            );
        }
        if let Some(album) = &track.album {
            if !album.is_empty() {
                map.insert(
                    "xesam:album",
                    zbus::zvariant::Value::Str(zbus::zvariant::Str::from(album.clone())),
                );
            }
        }
        if let Some(thumb) = &track.thumbnail_url {
            if !thumb.is_empty() {
                map.insert(
                    "mpris:artUrl",
                    zbus::zvariant::Value::Str(zbus::zvariant::Str::from(thumb.clone())),
                );
            }
        }
        map
    }

    #[zbus(property)]
    fn position(&self) -> i64 {
        (self.snapshot().position_secs * 1_000_000.0) as i64
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.snapshot().volume as f64
    }

    async fn set_volume(&self, volume: f64) {
        if !volume.is_finite() {
            return;
        }
        let v = volume.clamp(0.0, 1.0) as f32;
        self.state.handle_api_command(ApiCommand::SetVolume(v));
    }

    #[zbus(property)]
    fn loop_status(&self) -> &'static str {
        let g = self.state.inner.lock().unwrap();
        match g.queue.repeat {
            RepeatMode::Off => "None",
            RepeatMode::All => "Playlist",
            RepeatMode::One => "Track",
        }
    }

    #[zbus(property)]
    fn shuffle(&self) -> bool {
        self.state.inner.lock().unwrap().queue.shuffle
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

pub struct MprisRoot {
    app: tauri::AppHandle,
}

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl MprisRoot {
    fn raise(&self) {
        use tauri::Manager;
        if let Some(w) = self.app.get_webview_window("main") {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
        }
    }

    fn quit(&self) {
        // Deliberately a no-op: accidental media-key quits lose playback.
    }

    #[zbus(property)]
    fn can_quit(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn identity(&self) -> &'static str {
        "Lunar Light Music"
    }

    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<&'static str> {
        Vec::new()
    }

    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<&'static str> {
        Vec::new()
    }
}

/// Serves the MPRIS interfaces on the session bus until the task is aborted.
pub async fn serve(app: tauri::AppHandle, state: Arc<TauriAppState>) {
    let player = MprisPlayer { state };
    let root = MprisRoot { app };
    let builder = match zbus::connection::Builder::session() {
        Ok(b) => b,
        Err(e) => {
            eprintln!("[llm] MPRIS session bus unavailable: {}", e);
            return;
        }
    };
    let builder = match builder.name("org.mpris.MediaPlayer2.lunarlightmusic") {
        Ok(b) => b,
        Err(e) => {
            eprintln!("[llm] MPRIS registration failed: {}", e);
            return;
        }
    };
    let builder = match builder.serve_at("/org/mpris/MediaPlayer2", player) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("[llm] MPRIS registration failed: {}", e);
            return;
        }
    };
    let builder = match builder.serve_at("/org/mpris/MediaPlayer2", root) {
        Ok(b) => b,
        Err(e) => {
            eprintln!("[llm] MPRIS registration failed: {}", e);
            return;
        }
    };
    let conn = match builder.build().await {
        Ok(c) => c,
        Err(e) => {
            eprintln!("[llm] MPRIS registration failed: {}", e);
            return;
        }
    };
    eprintln!("[llm] MPRIS player registered");
    let _ = conn;
    std::future::pending::<()>().await;
}
