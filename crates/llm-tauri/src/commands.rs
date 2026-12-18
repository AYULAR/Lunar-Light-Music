use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use llm_core::{
    effective_key_bindings, SearchFilter, SearchResultItem, StatsRange, ThemeMode, Track,
    VizStyle, KEY_ACTION_DEFS,
};
use llm_storage::{AuthProvider, AuthStorageBackend};
use llm_ytm::cookies::{
    import_cookies_from_browser, AuthenticatedYtmClient, CookieJar, NetscapeCookie,
};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

use crate::state::{
    album_to_js_item, artist_to_js_item, fmt_duration, js_item_to_track, playlist_to_js_item,
    search_item_to_js, track_to_js_item, AuthStatusResponse, TauriAppState,
};

fn save_settings_and_apply(state: &TauriAppState) {
    let settings = {
        let g = state.inner.lock().unwrap();
        g.settings.clone()
    };
    state.engine.set_volume(settings.volume);
    state.engine.apply_dsp_settings(settings.dsp_settings());
    if let Some(ref store) = state.settings_store {
        let _ = store.save(&settings);
    }
}

fn settings_to_js(s: &llm_core::AppSettings) -> Value {
    let theme = match s.theme {
        ThemeMode::Dark => "dark",
        ThemeMode::Light => "light",
    };
    let mut kb = serde_json::Map::new();
    for def in KEY_ACTION_DEFS {
        kb.insert(
            def.id.to_string(),
            json!(effective_key_bindings(&s.key_bindings, def.id)),
        );
    }
    json!({
        "theme": theme,
        "lowPowerMode": s.lightweight_mode,
        "volume": (s.volume * 100.0).round(),
        "eqEnabled": s.eq_enabled,
        "eqGains": s.eq_gains_db,
        "preampDb": s.preamp_db,
        "limiter": s.limiter_enabled,
        "loudnessNormalize": s.loudness_normalize,
        "skipSilence": s.skip_silence,
        "playbackRate": s.playback_speed,
        "pitchSemitones": s.pitch_semitones,
        "crossfadeSec": s.crossfade_secs,
        "visualizer": s.visualizer_enabled,
        "vizMode": if s.viz_style == VizStyle::Wave { "wave" } else { "bars" },
        "vizIntensity": s.viz_sensitivity,
        "vizBars": s.viz_bar_count,
        "audioCacheMaxMb": s.audio_cache_max_mb,
        "ytmHistorySync": s.ytm_history_sync,
        "discordRpc": s.discord_presence,
        "sponsorBlock": s.sponsor_block_enabled,
        "lastfmEnabled": s.lastfm_enabled,
        "lastfmUsername": s.lastfm_username,
        "lastfmSessionKey": if s.lastfm_session_key.is_empty() { "" } else { "connected" },
        "downloadDir": s.download_dir,
        "autoCheckUpdates": s.auto_check_updates,
        "keyBindings": kb,
    })
}

fn apply_auth_jar(
    state: &TauriAppState,
    jar: CookieJar,
    provider: AuthProvider,
    browser: Option<String>,
) -> Result<AuthStatusResponse, String> {
    if !jar.is_authenticated() {
        return Err("必須 Cookie (SAPISID) が見つかりませんでした".to_string());
    }
    let client = AuthenticatedYtmClient::new(jar.clone());
    let account = state.rt.block_on(async { client.verify_account().await }).ok();
    let account_name = account
        .as_ref()
        .filter(|a| a.signed_in)
        .and_then(|a| a.account_name.clone());

    let netscape = jar.to_netscape();
    let backend = state
        .auth_store
        .save_netscape_cookies(&netscape, provider, browser.clone(), account_name.clone())?;
    let meta = state.auth_store.load_meta();

    {
        let mut g = state.inner.lock().unwrap();
        g.auth_jar = Some(jar);
        g.auth_ytm = Some(client);
        g.auth_meta = meta;
    }

    Ok(AuthStatusResponse {
        authenticated: true,
        account_name,
        provider: Some(provider),
        browser,
        backend: Some(backend),
        diagnostic: state
            .inner
            .lock()
            .unwrap()
            .auth_jar
            .as_ref()
            .map(|j| j.diagnostic()),
    })
}

#[tauri::command]
pub fn player_toggle(state: State<'_, Arc<TauriAppState>>) {
    state.engine.play_or_pause();
}

#[tauri::command]
pub fn player_next(state: State<'_, Arc<TauriAppState>>) {
    let next_t = {
        let mut g = state.inner.lock().unwrap();
        g.queue.advance_next().cloned()
    };
    if let Some(t) = next_t {
        state.play_track(t);
    }
}

#[tauri::command]
pub fn player_prev(state: State<'_, Arc<TauriAppState>>) {
    let pos = state.engine.snapshot().position_secs;
    if pos > 3.0 {
        state.engine.seek(0.0);
        return;
    }
    let prev_t = {
        let mut g = state.inner.lock().unwrap();
        g.queue.go_prev().cloned()
    };
    if let Some(t) = prev_t {
        state.play_track(t);
    }
}

#[tauri::command]
pub fn player_shuffle(state: State<'_, Arc<TauriAppState>>) {
    let mut g = state.inner.lock().unwrap();
    g.queue.shuffle = !g.queue.shuffle;
}

#[tauri::command]
pub fn player_repeat(state: State<'_, Arc<TauriAppState>>) {
    let mut g = state.inner.lock().unwrap();
    g.queue.repeat = g.queue.repeat.next();
}

#[tauri::command]
pub fn player_ab_loop(state: State<'_, Arc<TauriAppState>>, range: Option<Value>) {
    let ab = range.and_then(|v| {
        let a = v.get("a")?.as_f64()?;
        let b = v.get("b")?.as_f64()?;
        if b > a {
            Some((a, b))
        } else {
            None
        }
    });
    state.engine.set_ab_loop(ab);
    let mut g = state.inner.lock().unwrap();
    g.ab_loop = ab;
}

#[tauri::command]
pub fn player_pitch(state: State<'_, Arc<TauriAppState>>, semis: i32) {
    {
        let mut g = state.inner.lock().unwrap();
        g.settings.pitch_semitones = semis.clamp(-12, 12);
    }
    save_settings_and_apply(&state);
}

#[tauri::command]
pub fn player_speed(state: State<'_, Arc<TauriAppState>>, rate: f32) {
    {
        let mut g = state.inner.lock().unwrap();
        g.settings.playback_speed = rate.clamp(0.5, 2.0);
    }
    save_settings_and_apply(&state);
}

#[tauri::command]
pub fn player_mute(state: State<'_, Arc<TauriAppState>>) {
    state.engine.toggle_mute();
    let mut g = state.inner.lock().unwrap();
    g.muted = !g.muted;
}

#[tauri::command]
pub fn player_seek(state: State<'_, Arc<TauriAppState>>, sec: f64) {
    state.engine.seek(sec.max(0.0));
}

#[tauri::command]
pub fn player_volume(state: State<'_, Arc<TauriAppState>>, vol: f32) {
    let v = (vol / 100.0).clamp(0.0, 1.0);
    state.engine.set_volume(v);
    {
        let mut g = state.inner.lock().unwrap();
        g.settings.volume = v;
        g.muted = v <= 0.001;
    }
    save_settings_and_apply(&state);
}

#[tauri::command]
pub fn player_like(state: State<'_, Arc<TauriAppState>>) -> Value {
    let (vid, auth_client, now_liked) = {
        let mut g = state.inner.lock().unwrap();
        let vid = state
            .engine
            .snapshot()
            .current_track
            .map(|t| t.id)
            .or_else(|| g.queue.current().map(|t| t.id.clone()))
            .unwrap_or_default();
        if vid.is_empty() {
            return json!({ "ok": false, "error": "再生中の曲がありません" });
        }
        let next = if g.liked_ids.contains(&vid) {
            g.liked_ids.remove(&vid);
            false
        } else {
            g.liked_ids.insert(vid.clone());
            true
        };
        (vid, g.auth_ytm.clone(), next)
    };
    if let Some(client) = auth_client {
        let rt = state.rt.clone();
        rt.spawn(async move {
            let _ = client.rate_track(&vid, now_liked).await;
        });
    }
    json!({ "ok": true, "liked": now_liked })
}

#[tauri::command]
pub fn player_play_video(
    state: State<'_, Arc<TauriAppState>>,
    id: String,
    _playlist_id: Option<String>,
    meta: Option<Value>,
) {
    let track = if let Some(ref m) = meta {
        js_item_to_track(m, &id)
    } else {
        let ytm = state.ytm.clone();
        let vid = id.clone();
        state
            .rt
            .block_on(async move { ytm.search_tracks(&vid).await })
            .ok()
            .and_then(|v| v.into_iter().find(|t| t.id == id))
            .unwrap_or_else(|| Track {
                id: id.clone(),
                title: id,
                artists: vec!["YouTube Music".to_string()],
                artist_id: None,
                album: None,
                album_id: None,
                duration_secs: None,
                thumbnail_url: None,
            })
    };
    state.play_track(track);
}

#[tauri::command]
pub async fn search_all(
    state: State<'_, Arc<TauriAppState>>,
    q: String,
    filter: Option<String>,
) -> Result<Value, String> {
    let f = match filter.as_deref().unwrap_or("all") {
        "songs" => SearchFilter::Tracks,
        "videos" => SearchFilter::Videos,
        "albums" => SearchFilter::Albums,
        "artists" => SearchFilter::Artists,
        "playlists" => SearchFilter::Playlists,
        _ => SearchFilter::All,
    };
    match state.ytm.search_filtered(&q, f).await {
        Ok(res) => {
            let top = res.top_result.as_ref().map(search_item_to_js);
            let mut songs = Vec::new();
            let mut videos = Vec::new();
            let mut albums = Vec::new();
            let mut artists = Vec::new();
            let mut playlists = Vec::new();
            for item in &res.items {
                match item {
                    SearchResultItem::Track(t) => {
                        if f == SearchFilter::Videos {
                            let mut v = track_to_js_item(t);
                            if let Some(obj) = v.as_object_mut() {
                                obj.insert("kind".to_string(), json!("video"));
                            }
                            videos.push(v);
                        } else {
                            songs.push(track_to_js_item(t));
                        }
                    }
                    SearchResultItem::Album(a) => albums.push(album_to_js_item(a)),
                    SearchResultItem::Artist(a) => artists.push(artist_to_js_item(a)),
                    SearchResultItem::Playlist(p) => playlists.push(playlist_to_js_item(p)),
                }
            }
            Ok(json!({
                "ok": true,
                "data": {
                    "top": top,
                    "groups": {
                        "songs": songs,
                        "videos": videos,
                        "albums": albums,
                        "artists": artists,
                        "playlists": playlists,
                    }
                }
            }))
        }
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn search_suggestions(
    _state: State<'_, Arc<TauriAppState>>,
    _q: String,
) -> Result<Value, String> {
    Ok(json!({ "ok": true, "items": [] }))
}

#[tauri::command]
pub async fn get_home(state: State<'_, Arc<TauriAppState>>) -> Result<Value, String> {
    match state.ytm.fetch_home_feed().await {
        Ok(feed) => {
            let mut sections = Vec::new();
            if !feed.quick_picks.is_empty() {
                sections.push(json!({
                    "title": "クイックピック",
                    "items": feed.quick_picks.iter().map(track_to_js_item).collect::<Vec<_>>()
                }));
            }
            if !feed.trending_tracks.is_empty() {
                sections.push(json!({
                    "title": "急上昇",
                    "items": feed.trending_tracks.iter().map(track_to_js_item).collect::<Vec<_>>()
                }));
            }
            if !feed.new_albums.is_empty() {
                sections.push(json!({
                    "title": "おすすめアルバム",
                    "items": feed.new_albums.iter().map(album_to_js_item).collect::<Vec<_>>()
                }));
            }
            if !feed.top_artists.is_empty() {
                sections.push(json!({
                    "title": "注目アーティスト",
                    "items": feed.top_artists.iter().map(artist_to_js_item).collect::<Vec<_>>()
                }));
            }
            if !feed.chart_playlists.is_empty() {
                sections.push(json!({
                    "title": "おすすめプレイリスト",
                    "items": feed.chart_playlists.iter().map(playlist_to_js_item).collect::<Vec<_>>()
                }));
            }
            Ok(json!({
                "ok": true,
                "page": {
                    "title": "ホーム",
                    "subtitle": "",
                    "thumbnail": "",
                    "kind": "home",
                    "sections": sections
                }
            }))
        }
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn get_home_more() -> Result<Value, String> {
    Ok(json!({ "ok": true, "sections": [], "hasMore": false }))
}

#[tauri::command]
pub async fn open_artist(state: State<'_, Arc<TauriAppState>>, id: String) -> Result<Value, String> {
    match state.ytm.fetch_artist_detail(&id).await {
        Ok(a) => {
            let mut sections = Vec::new();
            if !a.tracks.is_empty() {
                sections.push(json!({
                    "title": "人気の曲",
                    "items": a.tracks.iter().map(track_to_js_item).collect::<Vec<_>>()
                }));
            }
            if !a.albums.is_empty() {
                sections.push(json!({
                    "title": "アルバム",
                    "items": a.albums.iter().map(album_to_js_item).collect::<Vec<_>>()
                }));
            }
            if !a.playlists.is_empty() {
                sections.push(json!({
                    "title": "プレイリスト",
                    "items": a.playlists.iter().map(playlist_to_js_item).collect::<Vec<_>>()
                }));
            }
            Ok(json!({
                "ok": true,
                "page": {
                    "title": a.name,
                    "subtitle": a.description.unwrap_or_default(),
                    "thumbnail": a.header_image_url.unwrap_or_default(),
                    "kind": "artist",
                    "sections": sections
                }
            }))
        }
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn open_album(state: State<'_, Arc<TauriAppState>>, id: String) -> Result<Value, String> {
    match state.ytm.fetch_album_detail(&id).await {
        Ok(a) => {
            let mut sub_parts = vec![a.artists.join(", ")];
            if let Some(y) = a.year {
                sub_parts.push(y.to_string());
            }
            Ok(json!({
                "ok": true,
                "page": {
                    "title": a.name,
                    "subtitle": sub_parts.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" • "),
                    "thumbnail": a.cover_url.unwrap_or_default(),
                    "kind": "album",
                    "sections": [{
                        "title": "収録曲",
                        "items": a.tracks.iter().map(track_to_js_item).collect::<Vec<_>>()
                    }]
                }
            }))
        }
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn open_playlist(state: State<'_, Arc<TauriAppState>>, id: String) -> Result<Value, String> {
    match state.ytm.fetch_playlist_detail(&id).await {
        Ok(p) => Ok(json!({
            "ok": true,
            "page": {
                "title": p.name,
                "subtitle": p.author.unwrap_or_default(),
                "thumbnail": p.thumbnail_url.unwrap_or_default(),
                "kind": "playlist",
                "sections": [{
                    "title": "トラック",
                    "items": p.tracks.iter().map(track_to_js_item).collect::<Vec<_>>()
                }]
            }
        })),
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn get_lyrics(
    state: State<'_, Arc<TauriAppState>>,
    id: String,
    title: String,
    artist: String,
    duration: f64,
) -> Result<Value, String> {
    let dur = if duration > 0.0 {
        Some(duration.round() as u64)
    } else {
        None
    };
    match state.ytm.fetch_lyrics(&id, &title, &artist, dur).await {
        Ok(data) if !data.synced.is_empty() => {
            let synced: Vec<Value> = data
                .synced
                .iter()
                .map(|l| json!({ "t": l.time_secs, "text": l.text }))
                .collect();
            Ok(json!({
                "ok": true,
                "synced": synced,
                "lines": data.synced.iter().map(|l| l.text.clone()).collect::<Vec<_>>(),
                "source": data.source,
            }))
        }
        Ok(data) if !data.plain.is_empty() => Ok(json!({
            "ok": true,
            "lines": data.plain,
            "source": data.source,
        })),
        Ok(_) => Ok(json!({ "ok": false, "error": "歌詞が見つかりませんでした" })),
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn get_library(state: State<'_, Arc<TauriAppState>>) -> Result<Value, String> {
    let client = {
        let g = state.inner.lock().unwrap();
        g.auth_ytm.clone()
    };
    let Some(client) = client else {
        return Ok(json!({
            "ok": false,
            "needsLogin": false,
            "error": "設定画面の「YouTube Music 認証」からログインしてください"
        }));
    };
    match client.fetch_library().await {
        Ok(lib) => {
            let mut sections = Vec::new();
            if !lib.liked_songs.is_empty() {
                sections.push(json!({
                    "title": "高く評価した曲",
                    "items": lib.liked_songs.iter().map(track_to_js_item).collect::<Vec<_>>()
                }));
            }
            if !lib.playlists.is_empty() {
                sections.push(json!({
                    "title": "プレイリスト",
                    "items": lib.playlists.iter().map(playlist_to_js_item).collect::<Vec<_>>()
                }));
            }
            Ok(json!({
                "ok": true,
                "page": {
                    "title": "ライブラリ",
                    "subtitle": lib.account_name.unwrap_or_else(|| "認証済み".to_string()),
                    "thumbnail": "",
                    "kind": "library",
                    "sections": sections
                }
            }))
        }
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn get_history(state: State<'_, Arc<TauriAppState>>) -> Result<Value, String> {
    let client = {
        let g = state.inner.lock().unwrap();
        g.auth_ytm.clone()
    };
    if let Some(client) = client {
        if let Ok(lib) = client.fetch_library().await {
            if !lib.history.is_empty() {
                return Ok(json!({
                    "ok": true,
                    "page": {
                        "title": "履歴",
                        "subtitle": "YouTube Music 再生履歴",
                        "thumbnail": "",
                        "kind": "history",
                        "sections": [{
                            "title": "最近再生した曲",
                            "items": lib.history.iter().map(track_to_js_item).collect::<Vec<_>>()
                        }]
                    }
                }));
            }
        }
    }
    Ok(json!({
        "ok": true,
        "page": {
            "title": "履歴",
            "subtitle": "ローカル再生履歴",
            "thumbnail": "",
            "kind": "history",
            "sections": []
        }
    }))
}

#[tauri::command]
pub fn stats_get(state: State<'_, Arc<TauriAppState>>, range: Option<String>) -> Value {
    let rng = match range.as_deref().unwrap_or("30d") {
        "7d" => StatsRange::Days7,
        "365d" => StatsRange::Days365,
        "all" => StatsRange::All,
        _ => StatsRange::Days30,
    };
    let Some(ref db) = state.sqlite_store else {
        return json!({ "ok": true, "stats": { "range": range.unwrap_or_else(|| "30d".to_string()), "totalPlays": 0 } });
    };
    let summary = db.query_stats(rng).unwrap_or_default();
    let top_tracks: Vec<Value> = summary
        .top_tracks
        .iter()
        .map(|t| {
            json!({
                "id": t.video_id,
                "title": t.title,
                "artist": t.artist,
                "thumbnail": t.thumbnail_url.clone().unwrap_or_default(),
                "plays": t.plays,
                "totalSec": t.total_secs,
                "duration": fmt_duration(None),
            })
        })
        .collect();
    let top_artists: Vec<Value> = summary
        .top_artists
        .iter()
        .map(|a| {
            json!({
                "name": a.artist_name,
                "plays": a.plays,
                "totalSec": a.total_secs,
                "avatar": a.avatar_url.clone().unwrap_or_default(),
            })
        })
        .collect();
    let peak_hour = summary
        .hourly_secs
        .iter()
        .enumerate()
        .max_by_key(|(_, v)| *v)
        .filter(|(_, v)| **v > 0)
        .map(|(h, _)| h);

    json!({
        "ok": true,
        "stats": {
            "range": range.unwrap_or_else(|| "30d".to_string()),
            "totalPlays": summary.total_plays,
            "totalSec": summary.total_secs,
            "uniqueTracks": summary.unique_tracks,
            "uniqueArtists": summary.unique_artists,
            "streakDays": summary.streak_days,
            "peakHour": peak_hour,
            "topTracks": top_tracks,
            "topArtists": top_artists,
            "hourlySec": summary.hourly_secs,
            "weekdaySec": summary.weekday_secs,
        }
    })
}

#[tauri::command]
pub fn stats_clear(state: State<'_, Arc<TauriAppState>>) -> Value {
    if let Some(ref db) = state.sqlite_store {
        let _ = db.clear_stats();
    }
    json!({ "ok": true })
}

#[tauri::command]
pub fn history_delete_item(_id: String) -> Value {
    json!({ "ok": false, "error": "Not implemented in lightweight mode" })
}

#[tauri::command]
pub fn library_save_track(state: State<'_, Arc<TauriAppState>>, id: String) -> Value {
    let client = state.inner.lock().unwrap().auth_ytm.clone();
    let Some(c) = client else {
        return json!({ "ok": false, "error": "ログインが必要です" });
    };
    match state.rt.block_on(async move { c.rate_track(&id, true).await }) {
        Ok(()) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

#[tauri::command]
pub fn playlists_mine(state: State<'_, Arc<TauriAppState>>) -> Value {
    let client = state.inner.lock().unwrap().auth_ytm.clone();
    let Some(c) = client else {
        return json!({ "ok": true, "items": [] });
    };
    match state.rt.block_on(async move { c.fetch_library().await }) {
        Ok(lib) => json!({
            "ok": true,
            "items": lib.playlists.iter().map(playlist_to_js_item).collect::<Vec<_>>()
        }),
        Err(_) => json!({ "ok": true, "items": [] }),
    }
}

#[tauri::command]
pub fn playlist_create(_payload: Value) -> Value {
    json!({ "ok": false, "error": "ブラウザ版 YouTube Music から作成してください" })
}

#[tauri::command]
pub fn playlist_add_videos(
    state: State<'_, Arc<TauriAppState>>,
    playlist_id: String,
    video_ids: Vec<String>,
) -> Value {
    let client = state.inner.lock().unwrap().auth_ytm.clone();
    let Some(c) = client else {
        return json!({ "ok": false, "error": "ログインが必要です" });
    };
    for vid in video_ids {
        if let Err(e) = state
            .rt
            .block_on(async { c.add_track_to_playlist(&playlist_id, &vid).await })
        {
            return json!({ "ok": false, "error": e });
        }
    }
    json!({ "ok": true })
}

#[tauri::command]
pub fn playlist_remove_videos(_playlist_id: String, _video_ids: Vec<String>) -> Value {
    json!({ "ok": false, "error": "未対応" })
}

#[tauri::command]
pub fn playlist_add_to_library(_playlist_id: String) -> Value {
    json!({ "ok": false, "error": "未対応" })
}

#[tauri::command]
pub fn playlist_remove_from_library(_playlist_id: String) -> Value {
    json!({ "ok": false, "error": "未対応" })
}

#[tauri::command]
pub fn playlist_rename(_playlist_id: String, _name: String) -> Value {
    json!({ "ok": false, "error": "未対応" })
}

#[tauri::command]
pub fn playlist_set_description(_playlist_id: String, _description: String) -> Value {
    json!({ "ok": false, "error": "未対応" })
}

#[tauri::command]
pub fn playlist_delete(_playlist_id: String) -> Value {
    json!({ "ok": false, "error": "未対応" })
}

#[tauri::command]
pub fn get_queue(state: State<'_, Arc<TauriAppState>>, _id: Option<String>) -> Value {
    queue_get(state)
}

#[tauri::command]
pub fn queue_get(state: State<'_, Arc<TauriAppState>>) -> Value {
    let g = state.inner.lock().unwrap();
    let items: Vec<Value> = g.queue.items.iter().map(track_to_js_item).collect();
    json!({
        "ok": true,
        "items": items,
        "currentIndex": g.queue.current_index.unwrap_or(0)
    })
}

#[tauri::command]
pub fn queue_set(state: State<'_, Arc<TauriAppState>>, items: Vec<Value>) -> Value {
    {
        let mut g = state.inner.lock().unwrap();
        g.queue.items = items.iter().map(|v| js_item_to_track(v, "")).collect();
        if g.queue.items.is_empty() {
            g.queue.current_index = None;
        }
    }
    queue_get(state)
}

#[tauri::command]
pub fn queue_enqueue(state: State<'_, Arc<TauriAppState>>, item: Value) -> Value {
    {
        let mut g = state.inner.lock().unwrap();
        let t = js_item_to_track(&item, "");
        g.queue.enqueue_end(t);
    }
    queue_get(state)
}

#[tauri::command]
pub fn queue_play_next(state: State<'_, Arc<TauriAppState>>, item: Value) -> Value {
    {
        let mut g = state.inner.lock().unwrap();
        let t = js_item_to_track(&item, "");
        g.queue.play_next(t);
    }
    queue_get(state)
}

#[tauri::command]
pub fn queue_remove_video(state: State<'_, Arc<TauriAppState>>, video_id: String) -> Value {
    {
        let mut g = state.inner.lock().unwrap();
        if let Some(pos) = g.queue.items.iter().position(|t| t.id == video_id) {
            g.queue.remove(pos);
        }
    }
    queue_get(state)
}

#[tauri::command]
pub fn queue_move_front(state: State<'_, Arc<TauriAppState>>, video_id: String) -> Value {
    {
        let mut g = state.inner.lock().unwrap();
        if let Some(pos) = g.queue.items.iter().position(|t| t.id == video_id) {
            let target = g
                .queue
                .current_index
                .map(|c| (c + 1).min(g.queue.items.len().saturating_sub(1)))
                .unwrap_or(0);
            if pos != target {
                g.queue.move_item(pos, target);
            }
        }
    }
    queue_get(state)
}

#[tauri::command]
pub fn queue_clear(state: State<'_, Arc<TauriAppState>>) -> Value {
    {
        let mut g = state.inner.lock().unwrap();
        g.queue.clear_upcoming();
    }
    queue_get(state)
}

#[tauri::command]
pub fn get_settings(state: State<'_, Arc<TauriAppState>>) -> Value {
    let g = state.inner.lock().unwrap();
    settings_to_js(&g.settings)
}

#[tauri::command]
pub fn set_settings(state: State<'_, Arc<TauriAppState>>, patch: Value) -> Value {
    {
        let mut g = state.inner.lock().unwrap();
        if let Some(obj) = patch.as_object() {
            if let Some(t) = obj.get("theme").and_then(|v| v.as_str()) {
                g.settings.theme = match t {
                    "light" => ThemeMode::Light,
                    _ => ThemeMode::Dark,
                };
            }
            if let Some(b) = obj.get("lowPowerMode").and_then(|v| v.as_bool()) {
                g.settings.lightweight_mode = b;
            }
            if let Some(b) = obj.get("eqEnabled").and_then(|v| v.as_bool()) {
                g.settings.eq_enabled = b;
            }
            if let Some(arr) = obj.get("eqGains").and_then(|v| v.as_array()) {
                for (i, val) in arr.iter().take(5).enumerate() {
                    if let Some(n) = val.as_f64() {
                        g.settings.eq_gains_db[i] = (n as f32).clamp(-12.0, 12.0);
                    }
                }
            }
            if let Some(v) = obj.get("preampDb").and_then(|v| v.as_f64()) {
                g.settings.preamp_db = (v as f32).clamp(-12.0, 12.0);
            }
            if let Some(b) = obj.get("limiter").and_then(|v| v.as_bool()) {
                g.settings.limiter_enabled = b;
            }
            if let Some(b) = obj.get("loudnessNormalize").and_then(|v| v.as_bool()) {
                g.settings.loudness_normalize = b;
            }
            if let Some(b) = obj.get("skipSilence").and_then(|v| v.as_bool()) {
                g.settings.skip_silence = b;
            }
            if let Some(v) = obj.get("playbackRate").and_then(|v| v.as_f64()) {
                g.settings.playback_speed = (v as f32).clamp(0.5, 2.0);
            }
            if let Some(v) = obj.get("pitchSemitones").and_then(|v| v.as_i64()) {
                g.settings.pitch_semitones = (v as i32).clamp(-12, 12);
            }
            if let Some(v) = obj.get("crossfadeSec").and_then(|v| v.as_u64()) {
                g.settings.crossfade_secs = (v as u32).min(12);
            }
            if let Some(b) = obj.get("visualizer").and_then(|v| v.as_bool()) {
                g.settings.visualizer_enabled = b;
            }
            if let Some(m) = obj.get("vizMode").and_then(|v| v.as_str()) {
                g.settings.viz_style = if m == "wave" {
                    VizStyle::Wave
                } else {
                    VizStyle::Bars
                };
            }
            if let Some(v) = obj.get("vizIntensity").and_then(|v| v.as_f64()) {
                g.settings.viz_sensitivity = v as f32;
            }
            if let Some(b) = obj.get("autoCheckUpdates").and_then(|v| v.as_bool()) {
                g.settings.auto_check_updates = b;
            }
            if let Some(b) = obj.get("ytmHistorySync").and_then(|v| v.as_bool()) {
                g.settings.ytm_history_sync = b;
            }
            if let Some(b) = obj.get("sponsorBlock").and_then(|v| v.as_bool()) {
                g.settings.sponsor_block_enabled = b;
            }
            if let Some(b) = obj.get("lastfmEnabled").and_then(|v| v.as_bool()) {
                g.settings.lastfm_enabled = b;
            }
            if let Some(kb) = obj.get("keyBindings").and_then(|v| v.as_object()) {
                g.settings.key_bindings.clear();
                for (k, v) in kb {
                    if let Some(arr) = v.as_array() {
                        let keys: Vec<String> = arr
                            .iter()
                            .filter_map(|x| x.as_str().map(|s| s.to_string()))
                            .collect();
                        g.settings.key_bindings.insert(k.clone(), keys);
                    }
                }
            }
        }
    }
    save_settings_and_apply(&state);
    get_settings(state)
}

#[tauri::command]
pub fn list_audio_outputs() -> Value {
    json!({ "ok": true, "devices": [] })
}

#[tauri::command]
pub fn pick_download_dir(state: State<'_, Arc<TauriAppState>>) -> Value {
    let dir = state.inner.lock().unwrap().settings.download_dir.clone();
    json!({ "ok": true, "dir": dir })
}

#[tauri::command]
pub fn download_current(state: State<'_, Arc<TauriAppState>>) -> Value {
    let cur = state.engine.snapshot().current_track;
    let Some(t) = cur else {
        return json!({ "ok": false, "error": "再生中の曲がありません" });
    };
    download_track(state, t.id)
}

#[tauri::command]
pub fn download_track(state: State<'_, Arc<TauriAppState>>, id: String) -> Value {
    let (dir, title) = {
        let g = state.inner.lock().unwrap();
        let title = state
            .engine
            .snapshot()
            .current_track
            .filter(|t| t.id == id)
            .map(|t| t.title)
            .unwrap_or_else(|| id.clone());
        (g.settings.download_dir.clone(), title)
    };
    let cookie_file = state.auth_store.materialize_temp_cookie_file().ok().flatten();
    match state
        .download_mgr
        .start_download(&state.rt, id, title, &dir, cookie_file)
    {
        Ok(()) => json!({ "ok": true, "dir": dir }),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

#[tauri::command]
pub fn viz_active(state: State<'_, Arc<TauriAppState>>, on: bool) {
    state.inner.lock().unwrap().viz_active = on;
}

#[tauri::command]
pub fn window_mini_mode(app: AppHandle, state: State<'_, Arc<TauriAppState>>) -> Value {
    let next = {
        let mut g = state.inner.lock().unwrap();
        g.mini_mode = !g.mini_mode;
        g.mini_mode
    };
    let _ = app.emit("mini-mode-changed", next);
    json!({ "ok": true, "mini": next })
}

#[tauri::command]
pub fn sleep_timer_set_minutes(state: State<'_, Arc<TauriAppState>>, minutes: u64) -> Value {
    let mut g = state.inner.lock().unwrap();
    g.sleep_track_end = false;
    g.sleep_deadline = Some(Instant::now() + Duration::from_secs(minutes.max(1) * 60));
    json!({ "ok": true })
}

#[tauri::command]
pub fn sleep_timer_set_track_end(state: State<'_, Arc<TauriAppState>>) -> Value {
    let mut g = state.inner.lock().unwrap();
    g.sleep_deadline = None;
    g.sleep_track_end = true;
    json!({ "ok": true })
}

#[tauri::command]
pub fn sleep_timer_clear(state: State<'_, Arc<TauriAppState>>) -> Value {
    let mut g = state.inner.lock().unwrap();
    g.sleep_deadline = None;
    g.sleep_track_end = false;
    json!({ "ok": true })
}

#[tauri::command]
pub fn updater_get_state(state: State<'_, Arc<TauriAppState>>) -> Value {
    let u = state.updater.state();
    let status = match u.status {
        llm_api::UpdateStatus::Idle => "idle",
        llm_api::UpdateStatus::Checking => "checking",
        llm_api::UpdateStatus::Available => "available",
        llm_api::UpdateStatus::NotAvailable => "not-available",
        llm_api::UpdateStatus::Error => "error",
    };
    json!({
        "status": status,
        "currentVersion": u.current_version,
        "availableVersion": u.available_version,
        "releaseUrl": u.release_url,
        "message": u.message,
        "canInstall": false,
        "fallbackToManual": true,
    })
}

#[tauri::command]
pub fn updater_check(state: State<'_, Arc<TauriAppState>>) -> Value {
    state.updater.check_now(&state.rt);
    updater_get_state(state)
}

#[tauri::command]
pub fn updater_open_release(state: State<'_, Arc<TauriAppState>>) -> Value {
    let snap = state.updater.state();
    json!({ "ok": true, "url": snap.release_url })
}

#[tauri::command]
pub fn lastfm_status(state: State<'_, Arc<TauriAppState>>) -> Value {
    let g = state.inner.lock().unwrap();
    json!({
        "connected": !g.settings.lastfm_session_key.is_empty(),
        "username": g.settings.lastfm_username,
        "pendingAuth": false
    })
}

#[tauri::command]
pub fn lastfm_auth_start() -> Value {
    json!({ "ok": false, "error": "Last.fm API キー未設定" })
}

#[tauri::command]
pub fn lastfm_auth_complete() -> Value {
    json!({ "ok": false, "error": "Last.fm API キー未設定" })
}

#[tauri::command]
pub fn lastfm_disconnect(state: State<'_, Arc<TauriAppState>>) -> Value {
    {
        let mut g = state.inner.lock().unwrap();
        g.settings.lastfm_session_key.clear();
        g.settings.lastfm_username.clear();
        g.settings.lastfm_enabled = false;
    }
    save_settings_and_apply(&state);
    json!({ "ok": true })
}

// ---------------- 3-Tier Hybrid Auth Commands ----------------

#[tauri::command]
pub fn auth_get_status(state: State<'_, Arc<TauriAppState>>) -> AuthStatusResponse {
    state.auth_status()
}

#[tauri::command]
pub fn auth_import_browser(state: State<'_, Arc<TauriAppState>>, browser: String) -> Value {
    let tmp = state.auth_store.ytdlp_runtime_cookie_path();
    match import_cookies_from_browser(&browser, &tmp) {
        Ok(jar) => match apply_auth_jar(&state, jar, AuthProvider::BrowserImport, Some(browser)) {
            Ok(status) => json!({ "ok": true, "status": status }),
            Err(e) => json!({ "ok": false, "error": e }),
        },
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

#[tauri::command]
pub fn auth_import_file(state: State<'_, Arc<TauriAppState>>, path: String) -> Value {
    let p = PathBuf::from(path.trim());
    match CookieJar::load_from_file(&p) {
        Ok(jar) => match apply_auth_jar(&state, jar, AuthProvider::CookiesFile, None) {
            Ok(status) => json!({ "ok": true, "status": status }),
            Err(e) => json!({ "ok": false, "error": e }),
        },
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

#[tauri::command]
pub fn auth_import_header(state: State<'_, Arc<TauriAppState>>, header: String) -> Value {
    let jar = CookieJar::parse_header(&header);
    match apply_auth_jar(&state, jar, AuthProvider::HeaderPaste, None) {
        Ok(status) => json!({ "ok": true, "status": status }),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

#[tauri::command]
pub fn auth_open_login_window(app: AppHandle) -> Value {
    if let Some(existing) = app.get_webview_window("ytm-login") {
        let _ = existing.show();
        let _ = existing.set_focus();
        return json!({ "ok": true });
    }
    let profile_dir = TauriAppState::webview_profile_dir();
    let _ = std::fs::create_dir_all(&profile_dir);
    let url: url::Url = match "https://music.youtube.com/".parse() {
        Ok(u) => u,
        Err(e) => return json!({ "ok": false, "error": format!("URL エラー: {}", e) }),
    };
    match WebviewWindowBuilder::new(&app, "ytm-login", WebviewUrl::External(url))
        .title("YouTube Music ログイン")
        .inner_size(520.0, 720.0)
        .data_directory(profile_dir)
        .build()
    {
        Ok(_) => json!({ "ok": true }),
        Err(e) => json!({ "ok": false, "error": format!("ログインウィンドウ作成失敗: {}", e) }),
    }
}

#[tauri::command]
pub fn auth_sync_login_window(app: AppHandle, state: State<'_, Arc<TauriAppState>>) -> Value {
    let Some(win) = app.get_webview_window("ytm-login") else {
        return json!({ "ok": false, "error": "ログインウィンドウが開いていません" });
    };
    let mut cookies = Vec::new();
    for target in ["https://music.youtube.com/", "https://www.youtube.com/"] {
        if let Ok(url) = target.parse::<url::Url>() {
            if let Ok(list) = win.cookies_for_url(url) {
                for c in list {
                    let domain = c.domain().unwrap_or(".youtube.com").to_string();
                    let path = c.path().unwrap_or("/").to_string();
                    let secure = c.secure().unwrap_or(false);
                    let http_only = c.http_only().unwrap_or(false);
                    let expires = c
                        .expires()
                        .and_then(|exp| match exp {
                            tauri::webview::cookie::Expiration::DateTime(dt) => {
                                u64::try_from(dt.unix_timestamp()).ok()
                            }
                            tauri::webview::cookie::Expiration::Session => Some(0),
                        })
                        .unwrap_or(0);
                    cookies.push(NetscapeCookie {
                        domain,
                        http_only,
                        path,
                        secure,
                        expires,
                        name: c.name().to_string(),
                        value: c.value().to_string(),
                    });
                }
            }
        }
    }
    let jar = CookieJar { cookies };
    let diag = jar.diagnostic();
    if !jar.is_authenticated() {
        return json!({
            "ok": false,
            "error": format!(
                "ログイン Cookie (SAPISID) が未検出です (検出: {}件, HttpOnly: {}件)",
                diag.total_youtube_cookies, diag.http_only_count
            ),
            "diagnostic": diag
        });
    }
    match apply_auth_jar(&state, jar, AuthProvider::WebViewLogin, Some("WebKitGTK".to_string())) {
        Ok(status) => {
            let _ = win.close();
            json!({ "ok": true, "status": status })
        }
        Err(e) => json!({ "ok": false, "error": e, "diagnostic": diag }),
    }
}

#[tauri::command]
pub fn auth_logout(state: State<'_, Arc<TauriAppState>>) -> AuthStatusResponse {
    let _ = state.auth_store.clear();
    {
        let mut g = state.inner.lock().unwrap();
        g.auth_jar = None;
        g.auth_ytm = None;
        g.auth_meta = None;
    }
    state.auth_status()
}

pub fn _unused_backend_import(_b: AuthStorageBackend) {}
