//! The player on the session bus (MPRIS), for media keys and widgets of a Linux desktop.
//! What is asked for is read from the player at that moment; what has changed is told
//! whenever the player was looked at, so nothing runs while nothing plays.
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Instant;

use llm_core::{PlaybackSnapshot, PlaybackStatus, RepeatMode, Track};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::{ObjectPath, Value};

use crate::{on_ui, App, Back};

const PATH: &str = "/org/mpris/MediaPlayer2";
/// How far playback may be from where it was expected before that counts as a seek.
const JUMP_SECS: f64 = 1.5;

struct Player(Arc<Back>);
struct Root;

fn track_path(id: &str) -> String {
    let clean: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!(
        "{PATH}/track/{}",
        if clean.is_empty() { "_" } else { &clean }
    )
}

impl Player {
    fn snap(&self) -> PlaybackSnapshot {
        self.0
            .engine
            .as_ref()
            .map(|e| e.snapshot())
            .unwrap_or_default()
    }
}

#[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
impl Player {
    fn play(&self) {
        on_ui(|a| a.set_playing(true));
    }
    fn pause(&self) {
        on_ui(|a| a.set_playing(false));
    }
    fn play_pause(&self) {
        on_ui(|a| a.toggle());
    }
    fn stop(&self) {
        on_ui(|a| {
            a.set_playing(false);
            a.seek_to(0.);
        });
    }
    fn next(&self) {
        on_ui(|a| a.step_queue(true));
    }
    fn previous(&self) {
        on_ui(|a| a.s().invoke_prev());
    }
    fn seek(&self, by: i64) {
        let to = self.snap().position_secs + by as f64 / 1e6;
        on_ui(move |a| a.seek_to(to));
    }
    fn set_position(&self, track: ObjectPath<'_>, at: i64) {
        if at >= 0
            && self
                .snap()
                .current_track
                .is_some_and(|t| track_path(&t.id) == track.as_str())
        {
            on_ui(move |a| a.seek_to(at as f64 / 1e6));
        }
    }

    #[zbus(signal)]
    async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

    #[zbus(property)]
    fn playback_status(&self) -> &'static str {
        let waits = self.0.engine.as_ref().is_some_and(|e| e.is_paused_intent());
        match self.snap().status {
            PlaybackStatus::Playing => "Playing",
            PlaybackStatus::Loading if !waits => "Playing",
            PlaybackStatus::Paused | PlaybackStatus::Loading => "Paused",
            _ => "Stopped",
        }
    }
    #[zbus(property)]
    fn metadata(&self) -> HashMap<&'static str, Value<'static>> {
        let snap = self.snap();
        let mut map = HashMap::new();
        let Some(t) = snap.current_track else {
            return map;
        };
        if let Ok(p) = ObjectPath::try_from(track_path(&t.id)) {
            map.insert("mpris:trackid", Value::ObjectPath(p));
        }
        if snap.duration_secs > 0. {
            map.insert(
                "mpris:length",
                Value::I64((snap.duration_secs * 1e6) as i64),
            );
        }
        map.insert("xesam:title", Value::from(t.title));
        if !t.artists.is_empty() {
            map.insert("xesam:artist", Value::from(t.artists));
        }
        if let Some(a) = t.album.filter(|a| !a.is_empty()) {
            map.insert("xesam:album", Value::from(a));
        }
        if let Some(u) = t.thumbnail_url.filter(|u| !u.is_empty()) {
            map.insert("mpris:artUrl", Value::from(u));
        }
        map
    }
    #[zbus(property(emits_changed_signal = "false"))]
    fn position(&self) -> i64 {
        (self.snap().position_secs * 1e6) as i64
    }
    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.snap().volume as f64
    }
    #[zbus(property)]
    fn set_volume(&self, v: f64) {
        if v.is_finite() {
            on_ui(move |a| a.set_volume(v.clamp(0., 1.) as f32));
        }
    }
    #[zbus(property)]
    fn loop_status(&self) -> &'static str {
        match self.0.say.read().unwrap().repeat {
            RepeatMode::Off => "None",
            RepeatMode::All => "Playlist",
            RepeatMode::One => "Track",
        }
    }
    #[zbus(property)]
    fn shuffle(&self) -> bool {
        self.0.say.read().unwrap().shuffle
    }
    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.
    }
    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.
    }
    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.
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

#[zbus::interface(name = "org.mpris.MediaPlayer2")]
impl Root {
    fn raise(&self) {
        on_ui(App::show_window);
    }
    /// Does nothing on purpose: a stray media key must not end the music.
    fn quit(&self) {}
    #[zbus(property)]
    fn can_quit(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }
    #[zbus(property)]
    fn identity(&self) -> &'static str {
        "Lunar Light Music"
    }
    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<&'static str> {
        vec![]
    }
    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<&'static str> {
        vec![]
    }
}

struct Told {
    status: &'static str,
    track: Option<Track>,
    length: i64,
    volume: f32,
    repeat: &'static str,
    shuffle: bool,
}

/// Serves until the task is stopped.
pub async fn serve(back: Arc<Back>) {
    if let Err(e) = run(back).await {
        eprintln!("mpris: {e}");
    }
}

async fn run(back: Arc<Back>) -> zbus::Result<()> {
    let conn = zbus::connection::Builder::session()?
        .name("org.mpris.MediaPlayer2.lunarlightmusic")?
        .serve_at(PATH, Player(back.clone()))?
        .serve_at(PATH, Root)?
        .build()
        .await?;
    let iface = conn.object_server().interface::<_, Player>(PATH).await?;
    let emitter = iface.signal_emitter();
    let mut last: Option<Told> = None;
    let mut place = (0., Instant::now());
    loop {
        back.changed.notified().await;
        let player = iface.get().await;
        let snap = player.snap();
        let now = Told {
            status: player.playback_status(),
            track: snap.current_track,
            length: snap.duration_secs.round() as i64,
            volume: snap.volume,
            repeat: player.loop_status(),
            shuffle: player.shuffle(),
        };
        let ran = last.as_ref().is_some_and(|b| b.status == "Playing");
        let expected = place.0
            + if ran {
                place.1.elapsed().as_secs_f64() * f64::from(back.speed())
            } else {
                0.
            };
        place = (snap.position_secs, Instant::now());
        let before = last.replace(now);
        let (Some(before), Some(now)) = (before, &last) else {
            continue;
        };
        if before.status != now.status {
            player.playback_status_changed(emitter).await?;
        }
        if before.track != now.track || before.length != now.length {
            player.metadata_changed(emitter).await?;
        }
        if before.volume != now.volume {
            player.volume_changed(emitter).await?;
        }
        if before.repeat != now.repeat {
            player.loop_status_changed(emitter).await?;
        }
        if before.shuffle != now.shuffle {
            player.shuffle_changed(emitter).await?;
        }
        let same = before.track.as_ref().map(|t| &t.id) == now.track.as_ref().map(|t| &t.id);
        if same && (snap.position_secs - expected).abs() > JUMP_SECS {
            Player::seeked(emitter, (snap.position_secs * 1e6) as i64).await?;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_song_has_a_path_the_bus_takes() {
        for id in ["YK7MEcvpHnA", "-a_b", "", "月"] {
            assert!(
                zbus::zvariant::ObjectPath::try_from(super::track_path(id)).is_ok(),
                "{id}"
            );
        }
    }
}
