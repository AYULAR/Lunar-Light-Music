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
        let pos = if position_secs.is_finite() {
            position_secs.clamp(0.0, duration_secs)
        } else {
            0.0
        };
        let start = ((now_ms as f64 - pos * 1000.0) / 1000.0).floor() as i64;
        let end = ((now_ms as f64 + (duration_secs - pos) * 1000.0) / 1000.0).floor() as i64;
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

fn pipe_candidates(override_dir: Option<&PathBuf>) -> Vec<PathBuf> {
    let base = override_dir
        .cloned()
        .or_else(|| std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    (0..=9)
        .map(|i| base.join(format!("discord-ipc-{}", i)))
        .collect()
}

fn set_status(status: &Arc<Mutex<String>>, text: impl Into<String>) {
    let next = text.into();
    let mut g = status.lock().unwrap();
    if *g != next {
        eprintln!("[discord] {}", next);
        *g = next;
    }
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
        Self::new_with_ipc_dir(rt, None)
    }

    pub fn new_with_ipc_dir(rt: &Handle, ipc_dir: Option<PathBuf>) -> Self {
        let (tx, rx) = watch::channel(DesiredPresence::default());
        let status = Arc::new(Mutex::new("停止中".to_string()));
        let status_clone = Arc::clone(&status);

        rt.spawn(async move {
            discord_worker_loop(rx, status_clone, ipc_dir).await;
        });

        Self {
            tx,
            status,
            last_push_check: Instant::now() - Duration::from_secs(5),
        }
    }

    pub fn status_handle(&self) -> Arc<Mutex<String>> {
        Arc::clone(&self.status)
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

/// Waits before another try. The player tells its state twice a second, which is no reason
/// to try sooner; only being switched off or given another id is. False when the player is
/// gone.
#[cfg(unix)]
async fn wait_to_retry(
    rx: &mut watch::Receiver<DesiredPresence>,
    secs: u64,
    client_id: &str,
) -> bool {
    let end = tokio::time::sleep(Duration::from_secs(secs));
    tokio::pin!(end);
    loop {
        tokio::select! {
            _ = &mut end => return true,
            res = rx.changed() => {
                if res.is_err() {
                    return false;
                }
                let now = rx.borrow_and_update();
                if !now.enabled || now.client_id != client_id {
                    return true;
                }
            }
        }
    }
}

#[cfg(unix)]
async fn discord_worker_loop(
    mut rx: watch::Receiver<DesiredPresence>,
    status: Arc<Mutex<String>>,
    ipc_dir: Option<PathBuf>,
) {
    loop {
        let desired = rx.borrow_and_update().clone();
        if !desired.enabled {
            set_status(&status, "無効");
            if rx.changed().await.is_err() {
                break;
            }
            continue;
        }

        let mut connected: Option<UnixStream> = None;
        for path in pipe_candidates(ipc_dir.as_ref()) {
            if let Ok(stream) = UnixStream::connect(&path).await {
                connected = Some(stream);
                break;
            }
        }

        let Some(mut stream) = connected else {
            set_status(&status, "Discord 未検出 (待機中)");
            if !wait_to_retry(&mut rx, 10, &desired.client_id).await {
                break;
            }
            continue;
        };

        let handshake = encode_discord_frame(0, &json!({ "v": 1, "client_id": desired.client_id }));
        if stream.write_all(&handshake).await.is_err() {
            set_status(&status, "ハンドシェイク失敗");
            if !wait_to_retry(&mut rx, 5, &desired.client_id).await {
                break;
            }
            continue;
        }

        // Read handshake response frame
        let mut head = [0u8; 8];
        // An answer that breaks off is no connection either.
        if !matches!(
            tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut head)).await,
            Ok(Ok(_))
        ) {
            set_status(&status, "応答タイムアウト");
            if !wait_to_retry(&mut rx, 5, &desired.client_id).await {
                break;
            }
            continue;
        }
        let raw_len = i32::from_le_bytes([head[4], head[5], head[6], head[7]]);
        if !(0..=1_048_576).contains(&raw_len) {
            set_status(&status, "プロトコルエラー");
            if !wait_to_retry(&mut rx, 5, &desired.client_id).await {
                break;
            }
            continue;
        }
        let len = raw_len as usize;
        let mut payload = vec![0u8; len];
        if len > 0
            && !matches!(
                tokio::time::timeout(Duration::from_secs(5), stream.read_exact(&mut payload)).await,
                Ok(Ok(_))
            )
        {
            set_status(&status, "応答タイムアウト");
            if !wait_to_retry(&mut rx, 5, &desired.client_id).await {
                break;
            }
            continue;
        }

        set_status(&status, "接続済み");

        let (mut reader, mut writer) = stream.into_split();
        let (disc_tx, mut disc_rx) = tokio::sync::oneshot::channel::<()>();
        let status_for_reader = Arc::clone(&status);
        let reader_task = tokio::spawn(async move {
            let mut h = [0u8; 8];
            loop {
                if reader.read_exact(&mut h).await.is_err() {
                    break;
                }
                let raw_frame_len = i32::from_le_bytes([h[4], h[5], h[6], h[7]]);
                if !(0..=1_048_576).contains(&raw_frame_len) {
                    break;
                }
                let frame_len = raw_frame_len as usize;
                let mut body = vec![0u8; frame_len];
                if frame_len > 0 && reader.read_exact(&mut body).await.is_err() {
                    break;
                }
                if let Ok(v) = serde_json::from_slice::<Value>(&body) {
                    if v.get("evt").and_then(|e| e.as_str()) == Some("ERROR") {
                        let msg = v
                            .get("data")
                            .and_then(|d| d.get("message"))
                            .and_then(|m| m.as_str())
                            .unwrap_or("unknown error");
                        set_status(&status_for_reader, format!("エラー: {}", msg));
                    }
                }
            }
            let _ = disc_tx.send(());
        });

        let mut prev_key = String::new();
        let mut prev_start: Option<i64> = None;
        let active_client_id = desired.client_id.clone();

        loop {
            let cur = rx.borrow_and_update().clone();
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
                if writer.write_all(&frame).await.is_err() {
                    set_status(&status, "切断 (再接続待機)");
                    break;
                }
            }

            tokio::select! {
                res = rx.changed() => {
                    if res.is_err() {
                        reader_task.abort();
                        return;
                    }
                }
                _ = &mut disc_rx => {
                    set_status(&status, "切断 (再接続待機)");
                    break;
                }
            }
        }

        reader_task.abort();
        let on = rx.borrow().enabled;
        if on && !wait_to_retry(&mut rx, 5, &desired.client_id).await {
            break;
        }
    }
}

#[cfg(not(unix))]
async fn discord_worker_loop(
    mut rx: watch::Receiver<DesiredPresence>,
    status: Arc<Mutex<String>>,
    _ipc_dir: Option<PathBuf>,
) {
    set_status(&status, "未対応 OS");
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
        let act = build_discord_activity(
            Some(&track),
            false,
            10.0,
            200.0,
            1_700_000_000_000,
            &settings,
        )
        .unwrap();
        assert_eq!(act["details"], "Song Title");
        assert_eq!(act["state"], "Artist");
        assert!(act["timestamps"]["start"].is_i64());

        assert!(should_push_activity("a", "b", None, None));
        assert!(!should_push_activity("a", "a", Some(100), Some(101)));
        assert!(should_push_activity("a", "a", Some(100), Some(104)));
    }

    #[cfg(unix)]
    #[test]
    fn discord_worker_handshakes_and_sends_set_activity() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();

        let dir = std::env::temp_dir().join(format!("llm-discord-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let sock_path = dir.join("discord-ipc-0");

        let (seen_tx, seen_rx) = std::sync::mpsc::channel::<(i32, Value)>();
        let listener = {
            let _guard = rt.enter();
            tokio::net::UnixListener::bind(&sock_path).unwrap()
        };
        rt.spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();

            // 1. Read handshake frame
            let mut h = [0u8; 8];
            stream.read_exact(&mut h).await.unwrap();
            let op = i32::from_le_bytes(h[0..4].try_into().unwrap());
            let len = i32::from_le_bytes(h[4..8].try_into().unwrap()) as usize;
            let mut buf = vec![0u8; len];
            stream.read_exact(&mut buf).await.unwrap();
            let hs: Value = serde_json::from_slice(&buf).unwrap();
            let _ = seen_tx.send((op, hs));

            // Send READY response
            let ready = encode_discord_frame(1, &json!({ "cmd": "DISPATCH", "evt": "READY" }));
            stream.write_all(&ready).await.unwrap();

            // 2. Read SET_ACTIVITY frame
            stream.read_exact(&mut h).await.unwrap();
            let op2 = i32::from_le_bytes(h[0..4].try_into().unwrap());
            let len2 = i32::from_le_bytes(h[4..8].try_into().unwrap()) as usize;
            let mut buf2 = vec![0u8; len2];
            stream.read_exact(&mut buf2).await.unwrap();
            let act_cmd: Value = serde_json::from_slice(&buf2).unwrap();
            let _ = seen_tx.send((op2, act_cmd));

            // Hold the connection open: dropping the stream here would EOF
            // the worker's reader and flip its status to "切断" before the
            // test asserts "接続済み" (a scheduling race on slow runners).
            std::future::pending::<()>().await;
        });

        let mut client = DiscordRpcClient::new_with_ipc_dir(rt.handle(), Some(dir.clone()));
        let settings = AppSettings {
            discord_presence: true,
            discord_client_id: "123456789012".to_string(),
            ..AppSettings::default()
        };
        let track = Track {
            id: "abc123def45".to_string(),
            title: "Mock Song Title".to_string(),
            artists: vec!["Mock Artist".to_string()],
            artist_id: None,
            album: Some("Mock Album".to_string()),
            album_id: None,
            duration_secs: Some(180),
            thumbnail_url: None,
        };

        // Ensure LLM_DISABLE_DISCORD_IPC doesn't suppress this isolated temp-dir test
        let prev = std::env::var("LLM_DISABLE_DISCORD_IPC").ok();
        std::env::remove_var("LLM_DISABLE_DISCORD_IPC");
        client.maybe_update(&settings, Some(&track), false, 12.0, 180.0);
        if let Some(v) = prev {
            std::env::set_var("LLM_DISABLE_DISCORD_IPC", v);
        }

        let (op1, hs) = seen_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(op1, 0);
        assert_eq!(hs["client_id"], "123456789012");

        let (op2, cmd) = seen_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(op2, 1);
        assert_eq!(cmd["cmd"], "SET_ACTIVITY");
        assert_eq!(cmd["args"]["activity"]["details"], "Mock Song Title");
        assert_eq!(client.status_text(), "接続済み");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
