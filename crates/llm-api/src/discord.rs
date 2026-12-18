use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use llm_core::{AppSettings, Track};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::runtime::Handle;
use tokio::sync::watch;

#[cfg(unix)]
use tokio::net::UnixStream;

/// Encodes a Discord RPC IPC frame (`op: i32`, `len: i32`, JSON payload).
pub fn encode_discord_frame(op: i32, payload: &Value) -> Vec<u8> {
    let body = serde_json::to_vec(payload).unwrap_or_default();
    let mut out = Vec::with_capacity(8 + body.len());
    out.extend_from_slice(&op.to_le_bytes());
    out.extend_from_slice(&(body.len() as i32).to_le_bytes());
    out.extend_from_slice(&body);
    out
}

fn discord_str(s: &str, fallback: &str) -> String {
    let raw = if s.trim().is_empty() { fallback } else { s };
    let mut txt: String = raw.chars().take(128).collect();
    if txt.chars().count() == 1 {
        txt.push(' ');
    }
    txt
}

pub fn status_display_type(mode: &str) -> u8 {
    match mode {
        "artist" => 1,
        "track" => 2,
        _ => 0,
    }
}

/// Builds a Discord Rich Presence `activity` JSON object matching `LunarMusic/src/main/discord.js`.
pub fn build_discord_activity(
    track: Option<&Track>,
    paused: bool,
    position_secs: f64,
    duration_secs: f64,
    now_ms: u64,
    settings: &AppSettings,
) -> Option<Value> {
    let t = track?;
    if t.id.is_empty() || t.title.is_empty() {
        return None;
    }
    if settings.discord_hide_when_paused && paused {
        return None;
    }
    let watch_url = format!("https://music.youtube.com/watch?v={}", t.id);
    let mut activity = json!({
        "type": 2,
        "status_display_type": status_display_type(&settings.discord_status_display),
        "details": discord_str(&t.title, "Lunar Light Music"),
        "details_url": watch_url,
        "instance": false
    });
    let artist = t.artists_display();
    if !artist.is_empty() {
        activity["state"] = Value::String(discord_str(&artist, ""));
    }
    if settings.discord_show_buttons {
        activity["buttons"] = json!([
            { "label": "Listen on YouTube Music", "url": watch_url },
            { "label": "Lunar Light Music", "url": "https://github.com/AYULAR/Lunar-Light-Music" }
        ]);
    }
    if let Some(ref art) = t.thumbnail_url {
        if !art.is_empty() {
            let album = t.album.as_deref().unwrap_or("").trim();
            let title = t.title.trim();
            let has_distinct_album = !album.is_empty() && album != title;
            let mut assets = json!({
                "large_image": art,
                "large_url": watch_url
            });
            if has_distinct_album {
                let text = if paused {
                    discord_str(&format!("{} (Paused)", album), "Paused")
                } else {
                    discord_str(album, "")
                };
                assets["large_text"] = Value::String(text);
            } else if paused {
                assets["large_text"] = Value::String("Paused".to_string());
            }
            activity["assets"] = assets;
        }
    }
    if !paused && duration_secs > 0.0 {
        let start = ((now_ms as f64 - position_secs * 1000.0) / 1000.0).floor() as i64;
        let end = ((now_ms as f64 + (duration_secs - position_secs) * 1000.0) / 1000.0).floor() as i64;
        activity["timestamps"] = json!({
            "start": start,
            "end": end
        });
    }
    Some(activity)
}

pub fn should_push_activity(
    prev_key: &str,
    next_key: &str,
    prev_start_sec: Option<i64>,
    next_start_sec: Option<i64>,
) -> bool {
    if prev_key != next_key {
        return true;
    }
    if let (Some(p), Some(n)) = (prev_start_sec, next_start_sec) {
        if (n - p).abs() >= 3 {
            return true;
        }
    }
    false
}

fn pipe_candidates() -> Vec<PathBuf> {
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    (0..=9)
        .map(|i| base.join(format!("discord-ipc-{}", i)))
        .collect()
}

fn is_valid_client_id(id: &str) -> bool {
    let s = id.trim();
    s.len() >= 5 && s.bytes().all(|b| b.is_ascii_digit())
}

#[derive(Clone, Default)]
struct DesiredPresence {
    enabled: bool,
    client_id: String,
    activity: Option<Value>,
    identity: String,
    start_sec: Option<i64>,
}

/// Non-blocking Discord Rich Presence client over local IPC.
pub struct DiscordRpcClient {
    tx: watch::Sender<DesiredPresence>,
    status: Arc<Mutex<String>>,
    last_push_check: Instant,
}

impl DiscordRpcClient {
    pub fn new(rt: &Handle) -> Self {
        let (tx, rx) = watch::channel(DesiredPresence::default());
        let status = Arc::new(Mutex::new("停止中".to_string()));
        let status_clone = Arc::clone(&status);

        rt.spawn(async move {
            discord_worker_loop(rx, status_clone).await;
        });

        Self {
            tx,
            status,
            last_push_check: Instant::now() - Duration::from_secs(5),
        }
    }

    pub fn status_text(&self) -> String {
        self.status.lock().unwrap().clone()
    }

    pub fn maybe_update(
        &mut self,
        settings: &AppSettings,
        track: Option<&Track>,
        paused: bool,
        position_secs: f64,
        duration_secs: f64,
    ) {
        if self.last_push_check.elapsed() < Duration::from_millis(500) {
            return;
        }
        self.last_push_check = Instant::now();

        let ipc_disabled = std::env::var("LLM_DISABLE_DISCORD_IPC").ok().as_deref() == Some("1");
        let enabled = !ipc_disabled
            && settings.discord_presence
            && is_valid_client_id(&settings.discord_client_id);

        if !enabled {
            let _ = self.tx.send(DesiredPresence::default());
            return;
        }

        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let activity = build_discord_activity(
            track,
            paused,
            position_secs,
            duration_secs,
            now_ms,
            settings,
        );
        let identity = match (&activity, track) {
            (Some(_), Some(t)) => format!(
                "{}|{}|{}|{}",
                t.id,
                paused,
                settings.discord_status_display,
                if settings.discord_show_buttons { 1 } else { 0 }
            ),
            _ => String::new(),
        };
        let start_sec = activity
            .as_ref()
            .and_then(|a| a.get("timestamps"))
            .and_then(|ts| ts.get("start"))
            .and_then(|v| v.as_i64());

        let _ = self.tx.send(DesiredPresence {
            enabled: true,
            client_id: settings.discord_client_id.trim().to_string(),
            activity,
            identity,
            start_sec,
        });
    }
}

#[cfg(unix)]
async fn discord_worker_loop(
    mut rx: watch::Receiver<DesiredPresence>,
    status: Arc<Mutex<String>>,
) {
    loop {
        let desired = rx.borrow().clone();
        if !desired.enabled {
            *status.lock().unwrap() = "無効".to_string();
            if rx.changed().await.is_err() {
                break;
            }
            continue;
        }

        let mut connected: Option<UnixStream> = None;
        for path in pipe_candidates() {
            if let Ok(stream) = UnixStream::connect(&path).await {
                connected = Some(stream);
                break;
            }
        }

        let Some(mut stream) = connected else {
            *status.lock().unwrap() = "Discord 未検出 (待機中)".to_string();
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(10)) => {}
                res = rx.changed() => {
                    if res.is_err() { break; }
                }
            }
            continue;
        };

        let handshake = encode_discord_frame(
            0,
            &json!({ "v": 1, "client_id": desired.client_id }),
        );
        if stream.write_all(&handshake).await.is_err() {
            *status.lock().unwrap() = "ハンドシェイク失敗".to_string();
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        }

        // Read handshake response frame
        let mut head = [0u8; 8];
        if tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut head))
            .await
            .is_err()
        {
            *status.lock().unwrap() = "応答タイムアウト".to_string();
            tokio::time::sleep(Duration::from_secs(5)).await;
            continue;
        }
        let len = i32::from_le_bytes([head[4], head[5], head[6], head[7]]).clamp(0, 1_048_576) as usize;
        let mut payload = vec![0u8; len];
        if len > 0
            && tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut payload))
                .await
                .is_err()
        {
            continue;
        }

        *status.lock().unwrap() = "接続済み".to_string();
        let mut prev_key = String::new();
        let mut prev_start: Option<i64> = None;
        let mut active_client_id = desired.client_id.clone();

        loop {
            let cur = rx.borrow().clone();
            if !cur.enabled || cur.client_id != active_client_id {
                break;
            }
            if should_push_activity(&prev_key, &cur.identity, prev_start, cur.start_sec) {
                prev_key = cur.identity.clone();
                prev_start = cur.start_sec;
                let nonce = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .map(|d| d.as_millis().to_string())
                    .unwrap_or_else(|_| "0".to_string());
                let cmd = json!({
                    "cmd": "SET_ACTIVITY",
                    "args": {
                        "pid": std::process::id(),
                        "activity": cur.activity
                    },
                    "nonce": nonce
                });
                let frame = encode_discord_frame(1, &cmd);
                if stream.write_all(&frame).await.is_err() {
                    *status.lock().unwrap() = "切断 (再接続待機)".to_string();
                    break;
                }
            }

            if rx.changed().await.is_err() {
                return;
            }
            active_client_id = cur.client_id;
        }

        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

#[cfg(not(unix))]
async fn discord_worker_loop(
    mut rx: watch::Receiver<DesiredPresence>,
    status: Arc<Mutex<String>>,
) {
    *status.lock().unwrap() = "未対応 OS".to_string();
    while rx.changed().await.is_ok() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discord_frame_and_activity_building() {
        let payload = json!({ "v": 1, "client_id": "123456" });
        let frame = encode_discord_frame(0, &payload);
        assert_eq!(i32::from_le_bytes(frame[0..4].try_into().unwrap()), 0);
        let len = i32::from_le_bytes(frame[4..8].try_into().unwrap()) as usize;
        assert_eq!(frame.len(), 8 + len);

        let track = Track {
            id: "dQw4w9WgXcQ".to_string(),
            title: "Song Title".to_string(),
            artists: vec!["Artist".to_string()],
            artist_id: None,
            album: Some("Album".to_string()),
            album_id: None,
            duration_secs: Some(200),
            thumbnail_url: Some("https://img.example/a.jpg".to_string()),
        };
        let settings = AppSettings::default();
        let act = build_discord_activity(Some(&track), false, 10.0, 200.0, 1_700_000_000_000, &settings)
            .unwrap();
        assert_eq!(act["details"], "Song Title");
        assert_eq!(act["state"], "Artist");
        assert!(act["timestamps"]["start"].is_i64());

        assert!(should_push_activity("a", "b", None, None));
        assert!(!should_push_activity("a", "a", Some(100), Some(101)));
        assert!(should_push_activity("a", "a", Some(100), Some(104)));
    }
}
