use std::future::Future;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use axum::body::{Body, Bytes};
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{header, HeaderMap, HeaderName, HeaderValue, Method, Request, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use llm_core::{format_duration, is_valid_video_id, RepeatMode, Track};
use serde_json::{json, Value};
use tokio::net::TcpListener;
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};

const MAX_BODY_BYTES: usize = 1_048_576;

pub type ApiSearchFn = Arc<
    dyn Fn(String) -> Pin<Box<dyn Future<Output = Result<Vec<Track>, String>> + Send>>
        + Send
        + Sync,
>;

/// Current player & queue state exposed to the HTTP API.
#[derive(Debug, Clone, Default)]
pub struct ApiSnapshot {
    pub current_track: Option<Track>,
    pub is_paused: bool,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub volume: f32,
    pub muted: bool,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub liked: bool,
    pub fullscreen: bool,
    pub queue_items: Vec<Track>,
    pub queue_index: Option<usize>,
    pub underrun_count: u64,
}

/// Commands emitted by HTTP API handlers to the main app loop.
#[derive(Debug, Clone)]
pub enum ApiCommand {
    Play,
    Pause,
    TogglePlay,
    Next,
    Previous,
    Like,
    Dislike,
    SeekTo(f64),
    GoBack(f64),
    GoForward(f64),
    ToggleShuffle,
    SwitchRepeat(u32),
    SetVolume(f32),
    ToggleMute,
    SetFullscreen(bool),
    Focus,
    PlaySong {
        video_id: String,
        playlist_id: String,
        title: String,
        artist: String,
        thumbnail: String,
    },
    QueueAdd {
        track: Track,
        insert_after_current: bool,
    },
    QueueJump(usize),
    QueueClear,
    QueueMove {
        rel_from: usize,
        rel_to: usize,
    },
    QueueRemove(usize),
}

#[derive(Clone)]
struct ApiState {
    expected_port: Arc<AtomicU16>,
    token: Arc<String>,
    snapshot: Arc<RwLock<ApiSnapshot>>,
    cmd_tx: mpsc::UnboundedSender<ApiCommand>,
    search_fn: ApiSearchFn,
    wake_fn: Arc<dyn Fn() + Send + Sync>,
}

impl ApiState {
    fn send_cmd(&self, cmd: ApiCommand) {
        let _ = self.cmd_tx.send(cmd);
        (self.wake_fn)();
    }
}

/// Validates that `Host` matches `127.0.0.1:<port>`, `localhost:<port>`, or `[::1]:<port>`.
pub fn is_allowed_host_header(host: Option<&str>, expected_port: u16) -> bool {
    let Some(raw) = host else {
        return false;
    };
    let h = raw.trim().to_ascii_lowercase();
    if h.is_empty() {
        return false;
    }
    if expected_port > 0 {
        return h == format!("127.0.0.1:{}", expected_port)
            || h == format!("localhost:{}", expected_port)
            || h == format!("[::1]:{}", expected_port);
    }
    false
}

/// Constant-time comparison of `Authorization: Bearer <token>` against `expected_token`.
pub fn is_authorized_request(auth_header: Option<&str>, expected_token: &str) -> bool {
    let expected = expected_token.trim();
    if expected.is_empty() {
        return true;
    }
    let Some(raw) = auth_header else {
        return false;
    };
    let mut parts = raw.splitn(2, char::is_whitespace);
    let scheme = parts.next().unwrap_or("");
    let token = parts.next().unwrap_or("").trim();
    if !scheme.eq_ignore_ascii_case("bearer") {
        return false;
    }
    constant_time_eq(token.as_bytes(), expected.as_bytes())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

fn is_allowed_loopback_origin(origin: &str) -> bool {
    let lower = origin.trim().to_ascii_lowercase();
    let rest = if let Some(r) = lower.strip_prefix("http://") {
        r
    } else if let Some(r) = lower.strip_prefix("https://") {
        r
    } else {
        return false;
    };
    let host_part = rest.split('/').next().unwrap_or("");
    if host_part == "127.0.0.1" || host_part == "localhost" || host_part == "[::1]" {
        return true;
    }
    if let Some(port) = host_part
        .strip_prefix("127.0.0.1:")
        .or_else(|| host_part.strip_prefix("localhost:"))
        .or_else(|| host_part.strip_prefix("[::1]:"))
    {
        return !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit());
    }
    false
}

fn apply_cors_headers(headers: &mut HeaderMap, origin: Option<&str>) {
    if let Some(orig) = origin {
        if is_allowed_loopback_origin(orig) {
            if let Ok(val) = HeaderValue::from_str(orig) {
                headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, val);
                headers.insert(header::VARY, HeaderValue::from_static("Origin"));
            }
        }
    }
}

fn repeat_mode_str(mode: RepeatMode) -> &'static str {
    match mode {
        RepeatMode::Off => "NONE",
        RepeatMode::All => "ALL",
        RepeatMode::One => "ONE",
    }
}

fn volume_to_01(v: f64) -> f32 {
    if !v.is_finite() {
        return 0.0;
    }
    if v > 0.0 && v < 1.0 {
        return v as f32;
    }
    (v / 100.0).clamp(0.0, 1.0) as f32
}

fn api_queue_item(t: &Track) -> Value {
    json!({
        "videoId": t.id,
        "title": t.title,
        "artist": t.artists_display(),
        "duration": t.duration_secs.map(format_duration).unwrap_or_default(),
        "thumbnail": t.thumbnail_url.clone().unwrap_or_default(),
        "kind": "song"
    })
}

fn parse_json_body(bytes: &Bytes) -> Result<Value, (StatusCode, Json<Value>)> {
    if bytes.len() > MAX_BODY_BYTES {
        return Err((
            StatusCode::PAYLOAD_TOO_LARGE,
            Json(json!({ "error": "payload too large" })),
        ));
    }
    if bytes.is_empty() {
        return Ok(json!({}));
    }
    let val = serde_json::from_slice::<Value>(bytes).map_err(|_| {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid json" })),
        )
    })?;
    if val.is_object() {
        Ok(val)
    } else {
        Err((
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "expected json object" })),
        ))
    }
}

async fn security_middleware(
    State(state): State<ApiState>,
    req: Request<Body>,
    next: Next,
) -> Response {
    let origin = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string());
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|v| v.to_str().ok());
    let expected_port = state.expected_port.load(Ordering::Relaxed);

    if !is_allowed_host_header(host, expected_port) {
        let mut resp = (
            StatusCode::FORBIDDEN,
            Json(json!({ "error": "forbidden host" })),
        )
            .into_response();
        apply_cors_headers(resp.headers_mut(), origin.as_deref());
        return resp;
    }

    if req.method() == Method::OPTIONS {
        let mut resp = StatusCode::NO_CONTENT.into_response();
        let headers = resp.headers_mut();
        apply_cors_headers(headers, origin.as_deref());
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET,POST,PATCH,DELETE,OPTIONS"),
        );
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("Content-Type, Authorization"),
        );
        return resp;
    }

    let auth = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok());
    if !is_authorized_request(auth, &state.token) {
        let mut resp = (
            StatusCode::UNAUTHORIZED,
            Json(json!({ "error": "unauthorized" })),
        )
            .into_response();
        resp.headers_mut().insert(
            HeaderName::from_static("www-authenticate"),
            HeaderValue::from_static("Bearer"),
        );
        apply_cors_headers(resp.headers_mut(), origin.as_deref());
        return resp;
    }

    let mut resp = next.run(req).await;
    apply_cors_headers(resp.headers_mut(), origin.as_deref());
    resp
}

async fn handle_root() -> impl IntoResponse {
    Json(json!({
        "name": "Lunar Light Music API",
        "version": "v1",
        "compat": "Pear Desktop API Server",
        "endpoints": [
            "/api/v1/song", "/api/v1/state", "/api/v1/play", "/api/v1/pause",
            "/api/v1/toggle-play", "/api/v1/next", "/api/v1/previous",
            "/api/v1/seek-to", "/api/v1/volume", "/api/v1/shuffle",
            "/api/v1/repeat-mode", "/api/v1/switch-repeat", "/api/v1/like",
            "/api/v1/dislike", "/api/v1/like-state", "/api/v1/toggle-mute",
            "/api/v1/queue", "/api/v1/queue/next", "/api/v1/search",
            "/api/v1/play-song", "/api/v1/focus"
        ]
    }))
}

async fn handle_song(State(state): State<ApiState>) -> Response {
    let snap = state.snapshot.read().unwrap().clone();
    let Some(t) = snap.current_track else {
        return StatusCode::NO_CONTENT.into_response();
    };
    Json(json!({
        "title": t.title,
        "artist": t.artists_display(),
        "views": 0,
        "imageSrc": t.thumbnail_url,
        "isPaused": snap.is_paused,
        "songDuration": snap.duration_secs.round() as u64,
        "elapsedSeconds": snap.position_secs.round() as u64,
        "url": format!("https://music.youtube.com/watch?v={}", t.id),
        "album": t.album,
        "videoId": t.id,
        "playlistId": "",
        "mediaType": "AUDIO"
    }))
    .into_response()
}

async fn handle_state(State(state): State<ApiState>) -> impl IntoResponse {
    let snap = state.snapshot.read().unwrap().clone();
    let track = snap.current_track.as_ref();
    Json(json!({
        "videoId": track.map(|t| t.id.as_str()).unwrap_or(""),
        "title": track.map(|t| t.title.as_str()).unwrap_or(""),
        "artist": track.map(|t| t.artists_display()).unwrap_or_default(),
        "album": track.and_then(|t| t.album.clone()).unwrap_or_default(),
        "artwork": track.and_then(|t| t.thumbnail_url.clone()),
        "paused": snap.is_paused,
        "currentTime": snap.position_secs,
        "duration": snap.duration_secs,
        "volume": snap.volume,
        "muted": snap.muted,
        "shuffleActive": snap.shuffle,
        "repeatLabel": repeat_mode_str(snap.repeat),
        "liked": snap.liked,
        "underrunCount": snap.underrun_count
    }))
}

async fn handle_play(State(state): State<ApiState>) -> StatusCode {
    state.send_cmd(ApiCommand::Play);
    StatusCode::NO_CONTENT
}

async fn handle_pause(State(state): State<ApiState>) -> StatusCode {
    state.send_cmd(ApiCommand::Pause);
    StatusCode::NO_CONTENT
}

async fn handle_toggle_play(State(state): State<ApiState>) -> StatusCode {
    state.send_cmd(ApiCommand::TogglePlay);
    StatusCode::NO_CONTENT
}

async fn handle_next(State(state): State<ApiState>) -> StatusCode {
    state.send_cmd(ApiCommand::Next);
    StatusCode::NO_CONTENT
}

async fn handle_previous(State(state): State<ApiState>) -> StatusCode {
    state.send_cmd(ApiCommand::Previous);
    StatusCode::NO_CONTENT
}

async fn handle_like(State(state): State<ApiState>) -> StatusCode {
    state.send_cmd(ApiCommand::Like);
    StatusCode::NO_CONTENT
}

async fn handle_dislike(State(state): State<ApiState>) -> StatusCode {
    state.send_cmd(ApiCommand::Dislike);
    StatusCode::NO_CONTENT
}

async fn handle_like_state(State(state): State<ApiState>) -> impl IntoResponse {
    let snap = state.snapshot.read().unwrap().clone();
    let val = if snap.current_track.is_some() {
        Value::String(if snap.liked { "LIKE" } else { "INDIFFERENT" }.to_string())
    } else {
        Value::Null
    };
    Json(json!({ "state": val }))
}

async fn handle_seek_to(State(state): State<ApiState>, bytes: Bytes) -> Response {
    let body = match parse_json_body(&bytes) {
        Ok(b) => b,
        Err(err) => return err.into_response(),
    };
    let sec = body.get("seconds").and_then(|v| v.as_f64()).unwrap_or(0.0);
    state.send_cmd(ApiCommand::SeekTo(sec.max(0.0)));
    StatusCode::NO_CONTENT.into_response()
}

async fn handle_go_back(State(state): State<ApiState>, bytes: Bytes) -> Response {
    let body = match parse_json_body(&bytes) {
        Ok(b) => b,
        Err(err) => return err.into_response(),
    };
    let sec = body
        .get("seconds")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0)
        .abs();
    state.send_cmd(ApiCommand::GoBack(sec));
    StatusCode::NO_CONTENT.into_response()
}

async fn handle_go_forward(State(state): State<ApiState>, bytes: Bytes) -> Response {
    let body = match parse_json_body(&bytes) {
        Ok(b) => b,
        Err(err) => return err.into_response(),
    };
    let sec = body
        .get("seconds")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0)
        .abs();
    state.send_cmd(ApiCommand::GoForward(sec));
    StatusCode::NO_CONTENT.into_response()
}

async fn handle_get_shuffle(State(state): State<ApiState>) -> impl IntoResponse {
    let snap = state.snapshot.read().unwrap().clone();
    Json(json!({ "state": snap.shuffle }))
}

async fn handle_post_shuffle(State(state): State<ApiState>) -> StatusCode {
    state.send_cmd(ApiCommand::ToggleShuffle);
    StatusCode::NO_CONTENT
}

async fn handle_repeat_mode(State(state): State<ApiState>) -> impl IntoResponse {
    let snap = state.snapshot.read().unwrap().clone();
    let mode = if snap.current_track.is_some() {
        Value::String(repeat_mode_str(snap.repeat).to_string())
    } else {
        Value::Null
    };
    Json(json!({ "mode": mode }))
}

async fn handle_switch_repeat(State(state): State<ApiState>, bytes: Bytes) -> Response {
    let body = match parse_json_body(&bytes) {
        Ok(b) => b,
        Err(err) => return err.into_response(),
    };
    let raw = body.get("iteration").and_then(|v| v.as_i64()).unwrap_or(1);
    let clicks = raw.rem_euclid(3) as u32;
    state.send_cmd(ApiCommand::SwitchRepeat(clicks));
    StatusCode::NO_CONTENT.into_response()
}

async fn handle_get_volume(State(state): State<ApiState>) -> impl IntoResponse {
    let snap = state.snapshot.read().unwrap().clone();
    let pct = (snap.volume.clamp(0.0, 1.0) * 100.0).round() as u32;
    Json(json!({ "state": pct, "isMuted": snap.muted }))
}

async fn handle_post_volume(State(state): State<ApiState>, bytes: Bytes) -> Response {
    let body = match parse_json_body(&bytes) {
        Ok(b) => b,
        Err(err) => return err.into_response(),
    };
    let v = body.get("volume").and_then(|v| v.as_f64()).unwrap_or(0.0);
    state.send_cmd(ApiCommand::SetVolume(volume_to_01(v)));
    StatusCode::NO_CONTENT.into_response()
}

async fn handle_toggle_mute(State(state): State<ApiState>) -> StatusCode {
    state.send_cmd(ApiCommand::ToggleMute);
    StatusCode::NO_CONTENT
}

async fn handle_get_fullscreen(State(state): State<ApiState>) -> impl IntoResponse {
    let snap = state.snapshot.read().unwrap().clone();
    Json(json!({ "state": snap.fullscreen }))
}

async fn handle_post_fullscreen(State(state): State<ApiState>, bytes: Bytes) -> Response {
    let body = match parse_json_body(&bytes) {
        Ok(b) => b,
        Err(err) => return err.into_response(),
    };
    let fs = body.get("state").and_then(|v| v.as_bool()).unwrap_or(false);
    state.send_cmd(ApiCommand::SetFullscreen(fs));
    StatusCode::NO_CONTENT.into_response()
}

async fn handle_focus(State(state): State<ApiState>) -> StatusCode {
    state.send_cmd(ApiCommand::Focus);
    StatusCode::NO_CONTENT
}

async fn handle_search(State(state): State<ApiState>, bytes: Bytes) -> Response {
    let body = match parse_json_body(&bytes) {
        Ok(b) => b,
        Err(err) => return err.into_response(),
    };
    let q = body
        .get("query")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if q.is_empty() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "query required" })),
        )
            .into_response();
    }
    match (state.search_fn)(q.clone()).await {
        Ok(tracks) => {
            let results: Vec<Value> = tracks
                .into_iter()
                .take(10)
                .map(|t| {
                    json!({
                        "videoId": t.id,
                        "title": t.title,
                        "artist": t.artists_display(),
                        "duration": t.duration_secs.map(format_duration).unwrap_or_default(),
                        "thumbnail": t.thumbnail_url.unwrap_or_default(),
                        "kind": "song",
                        "playlistId": ""
                    })
                })
                .collect();
            Json(json!({ "query": q, "results": results })).into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": err })),
        )
            .into_response(),
    }
}

async fn handle_play_song(State(state): State<ApiState>, bytes: Bytes) -> Response {
    let body = match parse_json_body(&bytes) {
        Ok(b) => b,
        Err(err) => return err.into_response(),
    };
    let video_id = body
        .get("videoId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if !is_valid_video_id(&video_id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid videoId" })),
        )
            .into_response();
    }
    let playlist_id = body
        .get("playlistId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let meta = body.get("meta");
    let title = meta
        .and_then(|m| m.get("title"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let artist = meta
        .and_then(|m| m.get("subtitle").or_else(|| m.get("artist")))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let thumbnail = meta
        .and_then(|m| m.get("thumbnail"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();

    state.send_cmd(ApiCommand::PlaySong {
        video_id,
        playlist_id,
        title,
        artist,
        thumbnail,
    });
    StatusCode::NO_CONTENT.into_response()
}

async fn handle_get_queue(State(state): State<ApiState>) -> impl IntoResponse {
    let snap = state.snapshot.read().unwrap().clone();
    let items: Vec<Value> = snap.queue_items.iter().map(api_queue_item).collect();
    let current_index: i64 = snap.queue_index.map(|i| i as i64).unwrap_or(-1);
    let custom_items: Vec<Value> = match snap.queue_index {
        Some(idx) if idx + 1 < snap.queue_items.len() => snap.queue_items[idx + 1..]
            .iter()
            .map(api_queue_item)
            .collect(),
        _ => Vec::new(),
    };
    Json(json!({
        "items": items,
        "customItems": custom_items,
        "currentIndex": current_index,
        "seededIndex": current_index
    }))
}

async fn handle_queue_next(State(state): State<ApiState>) -> Response {
    let snap = state.snapshot.read().unwrap().clone();
    let next_track = match snap.queue_index {
        Some(idx) => snap.queue_items.get(idx + 1),
        None => snap.queue_items.first(),
    };
    let Some(t) = next_track else {
        return StatusCode::NO_CONTENT.into_response();
    };
    Json(json!({
        "title": t.title,
        "videoId": t.id,
        "lengthText": t.duration_secs.map(format_duration).unwrap_or_default(),
        "shortBylineText": t.artists_display(),
        "thumbnail": t.thumbnail_url.clone().unwrap_or_default()
    }))
    .into_response()
}

async fn handle_post_queue(State(state): State<ApiState>, bytes: Bytes) -> Response {
    let body = match parse_json_body(&bytes) {
        Ok(b) => b,
        Err(err) => return err.into_response(),
    };
    let video_id = body
        .get("videoId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if !is_valid_video_id(&video_id) {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": "invalid videoId" })),
        )
            .into_response();
    }
    let title = body
        .get("title")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&video_id)
        .to_string();
    let artist = body
        .get("artist")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let thumbnail = body
        .get("thumbnail")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());
    let insert_after =
        body.get("insertPosition").and_then(|v| v.as_str()) == Some("INSERT_AFTER_CURRENT_VIDEO");

    let track = Track {
        id: video_id,
        title,
        artists: if artist.is_empty() {
            Vec::new()
        } else {
            vec![artist]
        },
        artist_id: None,
        album: None,
        album_id: None,
        duration_secs: None,
        thumbnail_url: thumbnail,
    };
    state.send_cmd(ApiCommand::QueueAdd {
        track,
        insert_after_current: insert_after,
    });
    StatusCode::NO_CONTENT.into_response()
}

async fn handle_patch_queue(State(state): State<ApiState>, bytes: Bytes) -> Response {
    let body = match parse_json_body(&bytes) {
        Ok(b) => b,
        Err(err) => return err.into_response(),
    };
    let idx = body
        .get("index")
        .and_then(|v| v.as_i64())
        .unwrap_or(0)
        .max(0) as usize;
    let len = state.snapshot.read().unwrap().queue_items.len();
    if idx >= len {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "error": "queue index out of range" })),
        )
            .into_response();
    }
    state.send_cmd(ApiCommand::QueueJump(idx));
    StatusCode::NO_CONTENT.into_response()
}

async fn handle_delete_queue(State(state): State<ApiState>) -> StatusCode {
    state.send_cmd(ApiCommand::QueueClear);
    StatusCode::NO_CONTENT
}

async fn handle_delete_queue_index(
    State(state): State<ApiState>,
    Path(index): Path<usize>,
) -> StatusCode {
    state.send_cmd(ApiCommand::QueueRemove(index));
    StatusCode::NO_CONTENT
}

async fn handle_patch_queue_index(
    State(state): State<ApiState>,
    Path(index): Path<usize>,
    bytes: Bytes,
) -> Response {
    let body = match parse_json_body(&bytes) {
        Ok(b) => b,
        Err(err) => return err.into_response(),
    };
    if let Some(to_idx) = body.get("toIndex").and_then(|v| v.as_i64()) {
        if to_idx >= 0 {
            state.send_cmd(ApiCommand::QueueMove {
                rel_from: index,
                rel_to: to_idx as usize,
            });
        }
    }
    StatusCode::NO_CONTENT.into_response()
}

async fn handle_not_found(uri: axum::http::Uri) -> impl IntoResponse {
    (
        StatusCode::NOT_FOUND,
        Json(json!({ "error": "not found", "path": uri.path() })),
    )
}

fn build_router(state: ApiState) -> Router {
    let api = Router::new()
        .route("/song", get(handle_song))
        .route("/song-info", get(handle_song))
        .route("/state", get(handle_state))
        .route("/play", post(handle_play))
        .route("/pause", post(handle_pause))
        .route("/toggle-play", post(handle_toggle_play))
        .route("/next", post(handle_next))
        .route("/previous", post(handle_previous))
        .route("/like", post(handle_like))
        .route("/dislike", post(handle_dislike))
        .route("/like-state", get(handle_like_state))
        .route("/seek-to", post(handle_seek_to))
        .route("/go-back", post(handle_go_back))
        .route("/go-forward", post(handle_go_forward))
        .route(
            "/shuffle",
            get(handle_get_shuffle).post(handle_post_shuffle),
        )
        .route("/repeat-mode", get(handle_repeat_mode))
        .route("/switch-repeat", post(handle_switch_repeat))
        .route("/volume", get(handle_get_volume).post(handle_post_volume))
        .route("/toggle-mute", post(handle_toggle_mute))
        .route(
            "/fullscreen",
            get(handle_get_fullscreen).post(handle_post_fullscreen),
        )
        .route("/focus", post(handle_focus))
        .route("/search", post(handle_search))
        .route("/play-song", post(handle_play_song))
        .route(
            "/queue",
            get(handle_get_queue)
                .post(handle_post_queue)
                .patch(handle_patch_queue)
                .delete(handle_delete_queue),
        )
        .route("/queue-info", get(handle_get_queue))
        .route("/queue/next", get(handle_queue_next))
        .route(
            "/queue/:index",
            axum::routing::patch(handle_patch_queue_index).delete(handle_delete_queue_index),
        );

    Router::new()
        .route("/", get(handle_root))
        .nest("/api/v1", api)
        .fallback(handle_not_found)
        .layer(DefaultBodyLimit::max(MAX_BODY_BYTES + 4096))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            security_middleware,
        ))
        .with_state(state)
}

/// Manages the lifecycle of the local loopback HTTP API server.
pub struct ApiServerController {
    bound_port: Arc<AtomicU16>,
    last_error: Arc<Mutex<Option<String>>>,
    running_sig: Option<(u16, String)>,
    shutdown_tx: Option<oneshot::Sender<()>>,
    server_task: Option<tokio::task::JoinHandle<()>>,
    generation: Arc<std::sync::atomic::AtomicU64>,
}

impl Default for ApiServerController {
    fn default() -> Self {
        Self::new()
    }
}

impl ApiServerController {
    pub fn new() -> Self {
        Self {
            bound_port: Arc::new(AtomicU16::new(0)),
            last_error: Arc::new(Mutex::new(None)),
            running_sig: None,
            shutdown_tx: None,
            server_task: None,
            generation: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }

    pub fn bound_port(&self) -> u16 {
        self.bound_port.load(Ordering::Relaxed)
    }

    pub fn last_error(&self) -> Option<String> {
        self.last_error.lock().unwrap().clone()
    }

    pub fn stop(&mut self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        self.running_sig = None;
        self.bound_port.store(0, Ordering::Relaxed);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sync(
        &mut self,
        rt: &Handle,
        enabled: bool,
        port: u16,
        token: &str,
        snapshot: Arc<RwLock<ApiSnapshot>>,
        cmd_tx: mpsc::UnboundedSender<ApiCommand>,
        search_fn: ApiSearchFn,
        wake_fn: Arc<dyn Fn() + Send + Sync>,
    ) {
        if !enabled {
            self.stop();
            self.server_task = None;
            *self.last_error.lock().unwrap() = None;
            return;
        }

        let clamped_port = port.clamp(1024, 65535);
        let eff_token = if !token.trim().is_empty() {
            token.trim().to_string()
        } else {
            std::env::var("LUNAR_API_TOKEN")
                .ok()
                .map(|s| s.trim().to_string())
                .unwrap_or_default()
        };

        if self.running_sig.as_ref() == Some(&(clamped_port, eff_token.clone())) {
            return;
        }

        self.stop();
        let prev_task = self.server_task.take();
        *self.last_error.lock().unwrap() = None;

        let expected_port = Arc::new(AtomicU16::new(clamped_port));
        let state = ApiState {
            expected_port: Arc::clone(&expected_port),
            token: Arc::new(eff_token.clone()),
            snapshot,
            cmd_tx,
            search_fn,
            wake_fn,
        };
        let router = build_router(state);

        let (tx, rx) = oneshot::channel::<()>();
        let my_gen = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        let gen_ref = Arc::clone(&self.generation);
        let bound_port_ref = Arc::clone(&self.bound_port);
        let last_err_ref = Arc::clone(&self.last_error);

        let task = rt.spawn(async move {
            // Wait for any previous server instance to drop its TcpListener before rebinding.
            if let Some(prev) = prev_task {
                let _ = tokio::time::timeout(std::time::Duration::from_secs(2), prev).await;
            }
            if gen_ref.load(Ordering::Acquire) != my_gen {
                return;
            }
            let addr = SocketAddr::from(([127, 0, 0, 1], clamped_port));
            match TcpListener::bind(addr).await {
                Ok(listener) => {
                    let actual = listener
                        .local_addr()
                        .map(|a| a.port())
                        .unwrap_or(clamped_port);
                    expected_port.store(actual, Ordering::Relaxed);
                    if gen_ref.load(Ordering::Acquire) == my_gen {
                        bound_port_ref.store(actual, Ordering::Relaxed);
                    }
                    let _ = axum::serve(listener, router)
                        .with_graceful_shutdown(async move {
                            let _ = rx.await;
                        })
                        .await;
                    if gen_ref.load(Ordering::Acquire) == my_gen {
                        bound_port_ref.store(0, Ordering::Relaxed);
                    }
                }
                Err(e) => {
                    if gen_ref.load(Ordering::Acquire) == my_gen {
                        *last_err_ref.lock().unwrap() = Some(format!("API bind error: {}", e));
                        bound_port_ref.store(0, Ordering::Relaxed);
                    }
                }
            }
        });

        self.shutdown_tx = Some(tx);
        self.server_task = Some(task);
        self.running_sig = Some((clamped_port, eff_token));
    }
}

impl Drop for ApiServerController {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_track(id: &str, title: &str) -> Track {
        Track {
            id: id.to_string(),
            title: title.to_string(),
            artists: vec!["Artist".to_string()],
            artist_id: None,
            album: Some("Album".to_string()),
            album_id: None,
            duration_secs: Some(180),
            thumbnail_url: Some("https://example.com/thumb.jpg".to_string()),
        }
    }

    async fn spawn_test_server(
        token: &str,
        snap: ApiSnapshot,
    ) -> (
        u16,
        mpsc::UnboundedReceiver<ApiCommand>,
        oneshot::Sender<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel();
        let (tx, rx) = oneshot::channel();
        let search_fn: ApiSearchFn = Arc::new(|q| {
            Box::pin(async move { Ok(vec![dummy_track("dQw4w9WgXcQ", &format!("Hit {}", q))]) })
        });
        let state = ApiState {
            expected_port: Arc::new(AtomicU16::new(port)),
            token: Arc::new(token.to_string()),
            snapshot: Arc::new(RwLock::new(snap)),
            cmd_tx,
            search_fn,
            wake_fn: Arc::new(|| {}),
        };
        let app = build_router(state);
        tokio::spawn(async move {
            let _ = axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    let _ = rx.await;
                })
                .await;
        });
        (port, cmd_rx, tx)
    }

    #[test]
    fn host_and_token_validation_helpers() {
        assert!(is_allowed_host_header(Some("127.0.0.1:26538"), 26538));
        assert!(is_allowed_host_header(Some("localhost:26538"), 26538));
        assert!(is_allowed_host_header(Some("[::1]:26538"), 26538));
        assert!(!is_allowed_host_header(Some("evil.com:26538"), 26538));
        assert!(!is_allowed_host_header(Some("127.0.0.1:9999"), 26538));

        assert!(is_authorized_request(None, ""));
        assert!(!is_authorized_request(None, "secret"));
        assert!(!is_authorized_request(Some("Bearer wrong"), "secret"));
        assert!(is_authorized_request(Some("Bearer secret"), "secret"));
    }

    #[tokio::test]
    async fn api_server_security_and_endpoints() {
        let snap = ApiSnapshot {
            current_track: Some(dummy_track("dQw4w9WgXcQ", "Test Song")),
            is_paused: false,
            position_secs: 42.0,
            duration_secs: 180.0,
            volume: 0.75,
            muted: false,
            shuffle: true,
            repeat: RepeatMode::All,
            liked: true,
            fullscreen: false,
            queue_items: vec![
                dummy_track("dQw4w9WgXcQ", "Test Song"),
                dummy_track("a_B-1234567", "Next Song"),
            ],
            queue_index: Some(0),
            underrun_count: 0,
        };
        let (port, mut cmd_rx, shutdown) = spawn_test_server("tok123", snap).await;
        let client = reqwest::Client::new();
        let base = format!("http://127.0.0.1:{}", port);

        // Unauthorized without Bearer token
        let r = client
            .get(format!("{}/api/v1/song", base))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401);
        assert_eq!(
            r.headers()
                .get("www-authenticate")
                .and_then(|v| v.to_str().ok()),
            Some("Bearer")
        );

        // Host header spoofing -> 403
        let r = client
            .get(format!("{}/api/v1/song", base))
            .header("Host", format!("evil.example:{}", port))
            .header("Authorization", "Bearer tok123")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 403);

        // Authorized GET /api/v1/song + loopback CORS
        let r = client
            .get(format!("{}/api/v1/song", base))
            .header("Authorization", "Bearer tok123")
            .header("Origin", "http://localhost:3000")
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(
            r.headers()
                .get("access-control-allow-origin")
                .and_then(|v| v.to_str().ok()),
            Some("http://localhost:3000")
        );
        let bytes = r.bytes().await.unwrap();
        let song_json: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(song_json["videoId"], "dQw4w9WgXcQ");
        assert_eq!(song_json["title"], "Test Song");

        // GET /api/v1/volume & POST /api/v1/volume
        let r = client
            .get(format!("{}/api/v1/volume", base))
            .header("Authorization", "Bearer tok123")
            .send()
            .await
            .unwrap();
        let bytes = r.bytes().await.unwrap();
        let vol_json: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(vol_json["state"], 75);

        let r = client
            .post(format!("{}/api/v1/volume", base))
            .header("Authorization", "Bearer tok123")
            .header("Content-Type", "application/json")
            .body(json!({ "volume": 50 }).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 204);
        assert!(
            matches!(cmd_rx.try_recv(), Ok(ApiCommand::SetVolume(v)) if (v - 0.5).abs() < 0.01)
        );

        // POST /api/v1/play-song validation
        let r = client
            .post(format!("{}/api/v1/play-song", base))
            .header("Authorization", "Bearer tok123")
            .header("Content-Type", "application/json")
            .body(json!({ "videoId": "bad" }).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 400);

        // POST /api/v1/search
        let r = client
            .post(format!("{}/api/v1/search", base))
            .header("Authorization", "Bearer tok123")
            .header("Content-Type", "application/json")
            .body(json!({ "query": "yoasobi" }).to_string())
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        let bytes = r.bytes().await.unwrap();
        let search_json: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(search_json["results"][0]["videoId"], "dQw4w9WgXcQ");

        // Payload > 1MB -> 413
        let big = vec![b'a'; MAX_BODY_BYTES + 100];
        let r = client
            .post(format!("{}/api/v1/search", base))
            .header("Authorization", "Bearer tok123")
            .body(big)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 413);

        let _ = shutdown.send(());
    }
}
