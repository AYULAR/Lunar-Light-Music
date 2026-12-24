use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use llm_core::{
    effective_key_bindings, is_valid_video_id, AudioCodecPreference, SearchFilter,
    SearchResultItem, StatsRange, ThemeMode, Track, VizColorMode, VizStyle, KEY_ACTION_DEFS,
};
use llm_storage::AuthProvider;
use llm_ytm::cookies::{
    bare_playlist_id, fetch_up_next_public, import_cookies_from_browser, AuthenticatedYtmClient,
    CookieJar, NetscapeCookie,
};
use llm_ytm::download::{default_download_dir, resolve_download_dir};
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};

use crate::state::{
    album_to_js_item, artist_to_js_item, fmt_duration, js_item_to_track, playlist_to_js_item,
    search_item_to_js, track_to_js_item, AuthStatusResponse, TauriAppState,
};

fn save_settings_and_apply(state: &TauriAppState) {
    static SAVE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    {
        let g = state.inner.lock().unwrap();
        let s = &g.settings;
        state.engine.set_volume(s.volume);
        state.engine.apply_dsp_settings(s.dsp_settings());
        state.engine.set_preferred_codec(s.preferred_codec);
    }
    if let Some(ref store) = state.settings_store {
        let _save_guard = SAVE_LOCK.lock().unwrap();
        let latest = {
            let g = state.inner.lock().unwrap();
            g.settings.clone()
        };
        if let Err(e) = store.save(&latest, &state.auth_store) {
            eprintln!("Failed to save settings: {}", e);
        }
    }
}

fn parse_hex_rgb(hex: &str) -> Option<[u8; 3]> {
    let h = hex.trim().strip_prefix('#')?;
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()?;
    let g = u8::from_str_radix(&h[2..4], 16).ok()?;
    let b = u8::from_str_radix(&h[4..6], 16).ok()?;
    Some([r, g, b])
}

fn settings_to_js(s: &llm_core::AppSettings) -> Value {
    let theme = match s.theme {
        ThemeMode::Dark => "dark",
        ThemeMode::Light => "light",
        ThemeMode::System => "system",
    };
    let preferred_codec = match s.preferred_codec {
        AudioCodecPreference::Auto => "auto",
        AudioCodecPreference::Opus => "opus",
        AudioCodecPreference::Aac => "aac",
    };
    let viz_style = if s.viz_style == VizStyle::Wave {
        "wave"
    } else {
        "bars"
    };
    let viz_color_mode = match s.viz_color_mode {
        VizColorMode::Accent => "accent",
        VizColorMode::Gaming => "gaming",
        VizColorMode::Custom => "custom",
    };
    let viz_custom_color = format!(
        "#{:02x}{:02x}{:02x}",
        s.viz_custom_color[0], s.viz_custom_color[1], s.viz_custom_color[2]
    );
    let mut kb = serde_json::Map::new();
    for def in KEY_ACTION_DEFS {
        kb.insert(
            def.id.to_string(),
            json!(effective_key_bindings(&s.key_bindings, def.id)),
        );
    }
    let mut map = serde_json::Map::new();
    map.insert("theme".into(), json!(theme));
    map.insert("preferredCodec".into(), json!(preferred_codec));
    map.insert("startView".into(), json!(s.start_view));
    map.insert("showSplash".into(), json!(s.show_splash));
    map.insert("toastEnabled".into(), json!(s.toast_enabled));
    map.insert("reduceMotion".into(), json!(s.reduce_motion));
    map.insert("lowPowerMode".into(), json!(s.lightweight_mode));
    map.insert("volume".into(), json!((s.volume * 100.0).round()));
    map.insert("eqEnabled".into(), json!(s.eq_enabled));
    map.insert("eqGains".into(), json!(s.eq_gains_db));
    map.insert("preampDb".into(), json!(s.preamp_db));
    map.insert("limiter".into(), json!(s.limiter_enabled));
    map.insert("loudnessNormalize".into(), json!(s.loudness_normalize));
    map.insert("skipSilence".into(), json!(s.skip_silence));
    map.insert("fadeInSec".into(), json!(s.fade_in_sec));
    map.insert("playbackRate".into(), json!(s.playback_speed));
    map.insert("pitchSemitones".into(), json!(s.pitch_semitones));
    map.insert(
        "pitchPreserveFormant".into(),
        json!(s.pitch_preserve_formant),
    );
    map.insert("crossfadeSec".into(), json!(s.crossfade_secs));
    map.insert("visualizer".into(), json!(s.visualizer_enabled));
    map.insert("vizPreset".into(), json!(s.viz_preset));
    map.insert("vizColorMode".into(), json!(viz_color_mode));
    map.insert("vizCustomColor".into(), json!(viz_custom_color));
    map.insert("vizStyle".into(), json!(viz_style));
    map.insert("vizMode".into(), json!(viz_style));
    map.insert("vizIntensity".into(), json!(s.viz_intensity));
    map.insert("vizSensitivity".into(), json!(s.viz_sensitivity));
    map.insert("vizResponse".into(), json!(s.viz_response));
    map.insert("vizContrast".into(), json!(s.viz_contrast));
    map.insert("vizCeiling".into(), json!(s.viz_ceiling));
    map.insert("vizBarHeight".into(), json!(s.viz_bar_height));
    map.insert("vizBarWidth".into(), json!(s.viz_bar_width));
    map.insert("vizBarCount".into(), json!(s.viz_bar_count));
    map.insert("audioCacheMaxMb".into(), json!(s.audio_cache_max_mb));
    map.insert(
        "notifyOnTrackChange".into(),
        json!(s.notify_on_track_change),
    );
    map.insert("notifyNextUp".into(), json!(s.notify_next_up));
    map.insert("mediaKeys".into(), json!(s.media_keys));
    map.insert("showUnofficialNote".into(), json!(s.show_unofficial_note));
    map.insert("showAmbientClock".into(), json!(s.show_ambient_clock));
    map.insert("showMoonPhase".into(), json!(s.show_moon_phase));
    map.insert("expandPlayerActions".into(), json!(s.expand_player_actions));
    map.insert("windowOpacity".into(), json!(s.window_opacity));
    map.insert(
        "sidebarPlaylistsCollapsed".into(),
        json!(s.sidebar_playlists_collapsed),
    );
    map.insert("apiEnabled".into(), json!(s.api_enabled));
    map.insert("apiPort".into(), json!(s.api_port));
    map.insert("apiToken".into(), json!(s.api_token));
    map.insert("lyricsAutoScroll".into(), json!(s.lyrics_auto_scroll));
    map.insert("lyricsFontSize".into(), json!(s.lyrics_font_size));
    map.insert("accentColor".into(), json!(s.accent_color));
    map.insert("recordYtmHistory".into(), json!(s.ytm_history_sync));
    map.insert("ytmHistorySync".into(), json!(s.ytm_history_sync));
    map.insert("resumePlayback".into(), json!(s.resume_playback));
    map.insert("recordSearchHistory".into(), json!(s.record_search_history));
    map.insert("showRecentPlays".into(), json!(s.show_recent_plays));
    map.insert("discordPresence".into(), json!(s.discord_presence));
    map.insert("discordRpc".into(), json!(s.discord_presence));
    map.insert("discordClientId".into(), json!(s.discord_client_id));
    map.insert(
        "discordStatusDisplay".into(),
        json!(s.discord_status_display),
    );
    map.insert(
        "discordHideWhenPaused".into(),
        json!(s.discord_hide_when_paused),
    );
    map.insert("discordShowButtons".into(), json!(s.discord_show_buttons));
    map.insert("sponsorBlockEnabled".into(), json!(s.sponsor_block_enabled));
    map.insert("sponsorBlock".into(), json!(s.sponsor_block_enabled));
    map.insert(
        "sponsorBlockCategories".into(),
        json!(s.sponsor_block_categories),
    );
    map.insert("lastfmEnabled".into(), json!(s.lastfm_enabled));
    map.insert("lastfmApiKey".into(), json!(s.lastfm_api_key));
    map.insert("lastfmApiSecret".into(), json!(s.lastfm_api_secret));
    map.insert("lastfmUsername".into(), json!(s.lastfm_username));
    map.insert(
        "lastfmSessionKey".into(),
        json!(if s.lastfm_session_key.is_empty() {
            ""
        } else {
            "connected"
        }),
    );
    map.insert("downloadDir".into(), json!(s.download_dir));
    map.insert("autoCheckUpdates".into(), json!(s.auto_check_updates));
    map.insert("keyBindings".into(), json!(kb));
    Value::Object(map)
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
    let account = state
        .rt
        .block_on(async { client.verify_account().await })
        .ok();
    let account_name = account
        .as_ref()
        .filter(|a| a.signed_in)
        .and_then(|a| a.account_name.clone());

    let netscape = jar.to_netscape();
    let backend = state.auth_store.save_netscape_cookies(
        &netscape,
        provider,
        browser.clone(),
        account_name.clone(),
    )?;
    let meta = state.auth_store.load_meta();
    let cookie_file = state
        .auth_store
        .materialize_temp_cookie_file()
        .ok()
        .flatten();
    state.resolver.set_cookie_path(cookie_file);

    {
        let mut g = state.inner.lock().unwrap();
        g.auth_jar = Some(jar);
        g.auth_ytm = Some(client);
        g.auth_meta = meta;
    }
    if let Some(ref cache) = state.home_cache_store {
        cache.clear();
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

#[tauri::command(async)]
pub fn player_toggle(state: State<'_, Arc<TauriAppState>>) {
    let snap = state.engine.snapshot();
    if matches!(
        snap.status,
        llm_core::PlaybackStatus::Error(_) | llm_core::PlaybackStatus::Ended
    ) {
        if let Some(track) = snap.current_track {
            state.play_track(track);
            return;
        }
    }
    state.engine.play_or_pause();
}

/// Explicit pause/resume, used by the seek-drag UX: playback pauses while
/// the user scrubs and resumes on release (only if it was playing before).
#[tauri::command(async)]
pub fn player_set_paused(state: State<'_, Arc<TauriAppState>>, paused: bool) {
    state.engine.set_paused(paused);
}

#[tauri::command(async)]
pub fn player_next(state: State<'_, Arc<TauriAppState>>) {
    let next_t = {
        let mut g = state.inner.lock().unwrap();
        g.queue.advance_next().cloned()
    };
    if let Some(t) = next_t {
        state.play_track(t);
    }
}

#[tauri::command(async)]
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

#[tauri::command(async)]
pub fn player_shuffle(state: State<'_, Arc<TauriAppState>>) {
    let mut g = state.inner.lock().unwrap();
    g.queue.shuffle = !g.queue.shuffle;
}

#[tauri::command(async)]
pub fn player_repeat(state: State<'_, Arc<TauriAppState>>) {
    let mut g = state.inner.lock().unwrap();
    g.queue.repeat = g.queue.repeat.next();
}

#[tauri::command(async)]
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

#[tauri::command(async)]
pub fn player_pitch(state: State<'_, Arc<TauriAppState>>, semis: i32) {
    {
        let mut g = state.inner.lock().unwrap();
        g.settings.pitch_semitones = semis.clamp(-12, 12);
    }
    save_settings_and_apply(&state);
}

#[tauri::command(async)]
pub fn player_speed(state: State<'_, Arc<TauriAppState>>, rate: f32) {
    {
        let mut g = state.inner.lock().unwrap();
        g.settings.playback_speed = rate.clamp(0.5, 2.0);
    }
    save_settings_and_apply(&state);
}

#[tauri::command(async)]
pub fn player_mute(state: State<'_, Arc<TauriAppState>>) {
    state.engine.toggle_mute();
}

#[tauri::command(async)]
pub fn player_seek(state: State<'_, Arc<TauriAppState>>, sec: f64) {
    state.engine.seek(sec.max(0.0));
}

#[tauri::command(async)]
pub fn player_volume(state: State<'_, Arc<TauriAppState>>, vol: f32) {
    let v = if vol > 1.0 {
        (vol / 100.0).clamp(0.0, 1.0)
    } else {
        vol.clamp(0.0, 1.0)
    };
    // Update atomic gain immediately (lock-free); debounce disk persistence in coordinator loop.
    state.engine.set_volume(v);
    state.engine.set_muted(v <= 0.001);
    let mut g = state.inner.lock().unwrap();
    g.settings.volume = v;
    g.settings_dirty_at = Some(Instant::now());
}

#[tauri::command(async)]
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

#[tauri::command(async)]
pub fn player_play_video(
    app: AppHandle,
    state: State<'_, Arc<TauriAppState>>,
    id: String,
    playlist_id: Option<String>,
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
                title: id.clone(),
                artists: vec!["YouTube Music".to_string()],
                artist_id: None,
                album: None,
                album_id: None,
                duration_secs: None,
                thumbnail_url: None,
            })
    };
    let pl = playlist_id.filter(|s| !s.is_empty());
    let vid = id.clone();

    // Check if this is an in-queue jump (same playlist or no explicit playlistId)
    let (is_queue_jump, seq_opt, prefetch_next) = {
        let mut g = state.inner.lock().unwrap();
        let same_pl = pl.is_none() || pl == g.queue_playlist_id;
        if same_pl && g.queue.items.len() > 1 {
            if let Some(idx) = g.queue.items.iter().position(|t| t.id == vid) {
                g.queue.current_index = Some(idx);
                g.ab_loop = None;
                (true, None, g.queue.peek_next().cloned())
            } else {
                g.radio_seq = g.radio_seq.wrapping_add(1);
                g.queue.items = vec![track.clone()];
                g.queue.current_index = Some(0);
                g.queue_playlist_id = pl.clone();
                g.ab_loop = None;
                (false, Some(g.radio_seq), None)
            }
        } else {
            g.radio_seq = g.radio_seq.wrapping_add(1);
            g.queue.items = vec![track.clone()];
            g.queue.current_index = Some(0);
            g.queue_playlist_id = pl.clone();
            g.ab_loop = None;
            (false, Some(g.radio_seq), None)
        }
    };

    state.engine.set_ab_loop(None);
    state.engine.play_track(track.clone());
    if let Some(next_t) = prefetch_next {
        state.engine.prefetch_track(next_t.id);
    }
    let _ = app.emit_to("main", "queue-updated", true);

    if is_queue_jump {
        if track.artist_id.is_none() {
            state.resolve_artist_id_later(vid.clone());
        }
        return;
    }
    let Some(seq) = seq_opt else {
        return;
    };

    // Seed Up Next / radio tracks in background matching LunarMusic's automix behavior
    let st_arc = Arc::clone(&*state);
    state.rt.spawn(async move {
        let auth_client = {
            let g = st_arc.inner.lock().unwrap();
            g.auth_ytm.clone()
        };
        let up_next = match auth_client {
            Some(c) => match c.fetch_up_next(&vid, pl.as_deref()).await {
                Ok(v) if v.len() > 1 => Ok(v),
                Ok(v) => match fetch_up_next_public(&vid, pl.as_deref()).await {
                    Ok(pub_v) if pub_v.len() > v.len() => Ok(pub_v),
                    _ => Ok(v),
                },
                Err(_) => fetch_up_next_public(&vid, pl.as_deref()).await,
            },
            None => fetch_up_next_public(&vid, pl.as_deref()).await,
        };
        let Ok(tracks) = up_next else {
            return;
        };
        // Late artist-id resolution: the panel's byline runs carry the
        // artist browse id; patch the live track so the frontend can open
        // the exact artist channel instead of name-searching.
        if track.artist_id.is_none() {
            if let Some(aid) = tracks
                .iter()
                .find(|t| t.id == vid)
                .and_then(|t| t.artist_id.as_deref())
            {
                st_arc.engine.patch_track_artist_id(&vid, aid);
            }
        }
        if tracks.is_empty() {
            return;
        }
        let prefetch_next = {
            let mut g = st_arc.inner.lock().unwrap();
            if g.radio_seq != seq {
                return;
            }
            let cur_matches = g.queue.current().is_some_and(|t| t.id == vid);
            if !cur_matches || g.queue.items.len() > 1 {
                None
            } else {
                if let Some(pos) = tracks.iter().position(|t| t.id == vid) {
                    let mut list = tracks;
                    // Preserve any richer metadata from the clicked track item.
                    if let Some(existing) = list.get_mut(pos) {
                        if existing.thumbnail_url.is_none() {
                            existing.thumbnail_url = track.thumbnail_url.clone();
                        }
                        if existing.artists.is_empty() && !track.artists.is_empty() {
                            existing.artists = track.artists.clone();
                        }
                    }
                    g.queue.items = list;
                    g.queue.current_index = Some(pos);
                } else {
                    let mut seen: std::collections::HashSet<String> =
                        g.queue.items.iter().map(|t| t.id.clone()).collect();
                    for t in tracks {
                        if seen.insert(t.id.clone()) {
                            g.queue.items.push(t);
                        }
                    }
                }
                g.queue.peek_next().cloned()
            }
        };
        if let Some(next_t) = prefetch_next {
            st_arc.engine.prefetch_track(next_t.id);
        }
        let _ = app.emit_to("main", "queue-updated", true);
    });
}

#[tauri::command]
pub async fn search_all(
    state: State<'_, Arc<TauriAppState>>,
    q: String,
    filter: Option<String>,
) -> Result<Value, String> {
    let q = q.trim().to_string();
    let filter_str = filter.unwrap_or_else(|| "all".to_string());
    let (f, canonical_filter) = match filter_str.as_str() {
        "song" | "songs" => (SearchFilter::Tracks, "songs"),
        "video" | "videos" => (SearchFilter::Videos, "videos"),
        "album" | "albums" => (SearchFilter::Albums, "albums"),
        "artist" | "artists" => (SearchFilter::Artists, "artists"),
        "playlist" | "playlists" => (SearchFilter::Playlists, "playlists"),
        _ => (SearchFilter::All, "all"),
    };

    // 5-minute in-memory cache, mirroring the predecessor's search cache.
    let cache_key = format!("{}:{}", canonical_filter, q.to_lowercase());
    if let Some(cached) = state.search_cache_get(&cache_key) {
        return Ok(cached);
    }

    let result = if f == SearchFilter::All {
        search_all_groups_response(Arc::clone(state.inner()), &q).await
    } else {
        search_filtered_response(Arc::clone(state.inner()), &q, f).await
    }?;
    if result.get("ok").and_then(|v| v.as_bool()) == Some(true) {
        state.search_cache_put(cache_key, result.clone());
    }
    Ok(result)
}

/// "All" view: composed full result sets per category.
async fn search_all_groups_response(state: Arc<TauriAppState>, q: &str) -> Result<Value, String> {
    let g = state.ytm.search_all_groups(q).await?;
    let videos = g
        .videos
        .iter()
        .map(|t| {
            let mut v = track_to_js_item(t);
            if let Some(obj) = v.as_object_mut() {
                obj.insert("kind".to_string(), json!("video"));
            }
            v
        })
        .collect::<Vec<_>>();
    Ok(json!({
        "ok": true,
        "data": {
            "groups": {
                "songs": g.songs.iter().map(track_to_js_item).collect::<Vec<_>>(),
                "videos": videos,
                "albums": g.albums.iter().map(album_to_js_item).collect::<Vec<_>>(),
                "artists": g.artists.iter().map(artist_to_js_item).collect::<Vec<_>>(),
                "playlists": g.playlists.iter().map(playlist_to_js_item).collect::<Vec<_>>(),
            }
        }
    }))
}

/// Filtered view: one category, first page + continuations.
async fn search_filtered_response(
    state: Arc<TauriAppState>,
    q: &str,
    f: SearchFilter,
) -> Result<Value, String> {
    match state.ytm.search_filtered(q, f).await {
        Ok(res) => {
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
    state: State<'_, Arc<TauriAppState>>,
    q: String,
) -> Result<Value, String> {
    let (terms, rich) = state.ytm.search_suggestions(&q).await?;
    Ok(json!({
        "ok": true,
        "suggestions": terms,
        "rich": rich.iter().map(search_item_to_js).collect::<Vec<_>>(),
    }))
}

#[tauri::command(async)]
pub fn get_home_cached(state: State<'_, Arc<TauriAppState>>) -> Value {
    let Some(ref cache) = state.home_cache_store else {
        return json!({ "ok": false });
    };
    let Some(entry) = cache.load() else {
        return json!({ "ok": false });
    };
    json!({
        "ok": true,
        "cached": true,
        "savedAt": entry.saved_at_ms,
        "authenticated": entry.authenticated,
        "page": entry.page
    })
}

#[tauri::command]
pub async fn get_home(state: State<'_, Arc<TauriAppState>>) -> Result<Value, String> {
    state.wait_for_auth_ready().await;
    let auth_client = {
        let g = state.inner.lock().unwrap();
        g.auth_ytm.clone()
    };

    if let Some(client) = auth_client {
        let (feed_res, hist_res) =
            tokio::join!(client.fetch_home_feed(None), client.fetch_history_tracks());
        if let Ok((sections, cont)) = feed_res {
            if !sections.is_empty() {
                {
                    let mut g = state.inner.lock().unwrap();
                    g.home_continuation = cont.clone();
                }
                let mut quick_picks: Vec<Value> = hist_res
                    .unwrap_or_default()
                    .iter()
                    .take(8)
                    .map(track_to_js_item)
                    .collect();
                if quick_picks.is_empty() {
                    for sec in &sections {
                        if let Some(items) = sec.get("items").and_then(|x| x.as_array()) {
                            for it in items {
                                let k = it.get("kind").and_then(|x| x.as_str()).unwrap_or("");
                                if k == "song" || k == "video" {
                                    quick_picks.push(it.clone());
                                    if quick_picks.len() >= 8 {
                                        break;
                                    }
                                }
                            }
                        }
                        if quick_picks.len() >= 8 {
                            break;
                        }
                    }
                }
                let page = json!({
                    "title": "ホーム",
                    "subtitle": "",
                    "thumbnail": "",
                    "kind": "home",
                    "quickPicks": quick_picks,
                    "hasMore": cont.is_some(),
                    "sections": sections
                });
                if let Some(ref cache) = state.home_cache_store {
                    let _ = cache.save(&page, true);
                }
                return Ok(json!({
                    "ok": true,
                    "page": page
                }));
            }
        }
    }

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
            let quick_picks_js: Vec<Value> = feed
                .quick_picks
                .iter()
                .take(8)
                .map(track_to_js_item)
                .collect();
            let page = json!({
                "title": "ホーム",
                "subtitle": "",
                "thumbnail": "",
                "kind": "home",
                "quickPicks": quick_picks_js,
                "hasMore": false,
                "sections": sections
            });
            if let Some(ref cache) = state.home_cache_store {
                let _ = cache.save(&page, false);
            }
            Ok(json!({
                "ok": true,
                "page": page
            }))
        }
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn get_home_more(state: State<'_, Arc<TauriAppState>>) -> Result<Value, String> {
    let (auth_client, token) = {
        let mut g = state.inner.lock().unwrap();
        (g.auth_ytm.clone(), g.home_continuation.take())
    };
    let (Some(client), Some(tok)) = (auth_client, token) else {
        return Ok(json!({ "ok": true, "sections": [], "hasMore": false }));
    };
    match client.fetch_home_feed(Some(&tok)).await {
        Ok((sections, next_cont)) => {
            let has_more = next_cont.is_some();
            state.inner.lock().unwrap().home_continuation = next_cont;
            Ok(json!({ "ok": true, "sections": sections, "hasMore": has_more }))
        }
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn open_artist(
    state: State<'_, Arc<TauriAppState>>,
    id: String,
) -> Result<Value, String> {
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
            let play_all = a.tracks.first().map(track_to_js_item);
            Ok(json!({
                "ok": true,
                "page": {
                    "title": a.name,
                    "subtitle": a.description.unwrap_or_default(),
                    "thumbnail": a.header_image_url.unwrap_or_default(),
                    "kind": "artist",
                    "playAll": play_all,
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
            let mut items: Vec<Value> = a
                .tracks
                .iter()
                .map(|t| {
                    let mut v = track_to_js_item(t);
                    if let Some(obj) = v.as_object_mut() {
                        obj.insert("playlistId".into(), json!(id));
                    }
                    v
                })
                .collect();
            let play_all = items.first().cloned();
            Ok(json!({
                "ok": true,
                "page": {
                    "title": a.name,
                    "subtitle": sub_parts.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" • "),
                    "thumbnail": a.cover_url.unwrap_or_default(),
                    "kind": "album",
                    "playAll": play_all,
                    "sections": [{
                        "title": "収録曲",
                        "items": std::mem::take(&mut items)
                    }]
                }
            }))
        }
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn open_playlist(
    state: State<'_, Arc<TauriAppState>>,
    id: String,
) -> Result<Value, String> {
    state.wait_for_auth_ready().await;
    let auth_client = state.inner.lock().unwrap().auth_ytm.clone();
    let bare = bare_playlist_id(&id).to_string();

    if let Some(client) = auth_client {
        if let Ok(p) = client.fetch_playlist_page(&id).await {
            let items: Vec<Value> = p
                .tracks
                .iter()
                .map(|pt| {
                    let mut v = track_to_js_item(&pt.track);
                    if let Some(obj) = v.as_object_mut() {
                        obj.insert("playlistId".into(), json!(bare));
                    }
                    v
                })
                .collect();
            let total_secs: u64 = p
                .tracks
                .iter()
                .filter_map(|pt| pt.track.duration_secs)
                .sum();
            let mut sub_parts = Vec::new();
            if !p.subtitle.is_empty() {
                sub_parts.push(p.subtitle);
            }
            sub_parts.push(format!("{}曲", items.len()));
            if total_secs > 0 {
                sub_parts.push(fmt_duration(Some(total_secs)));
            }
            let play_all = items.first().cloned();
            return Ok(json!({
                "ok": true,
                "page": {
                    "title": p.title,
                    "subtitle": sub_parts.join(" • "),
                    "description": p.description,
                    "thumbnail": p.thumbnail,
                    "kind": "playlist",
                    "owned": p.owned,
                    "playAll": play_all,
                    "sections": [{
                        "title": "収録曲",
                        "items": items
                    }]
                }
            }));
        }
    }

    match state.ytm.fetch_playlist_detail(&id).await {
        Ok(p) => {
            let items: Vec<Value> = p
                .tracks
                .iter()
                .map(|t| {
                    let mut v = track_to_js_item(t);
                    if let Some(obj) = v.as_object_mut() {
                        obj.insert("playlistId".into(), json!(bare));
                    }
                    v
                })
                .collect();
            let total_secs: u64 = p.tracks.iter().filter_map(|t| t.duration_secs).sum();
            let mut sub_parts = Vec::new();
            if let Some(author) = p.author.filter(|s| !s.is_empty()) {
                sub_parts.push(author);
            }
            sub_parts.push(format!("{}曲", items.len()));
            if total_secs > 0 {
                sub_parts.push(fmt_duration(Some(total_secs)));
            }
            let play_all = items.first().cloned();
            Ok(json!({
                "ok": true,
                "page": {
                    "title": p.name,
                    "subtitle": sub_parts.join(" • "),
                    "description": "",
                    "thumbnail": p.thumbnail_url.unwrap_or_default(),
                    "kind": "playlist",
                    "owned": Value::Null,
                    "playAll": play_all,
                    "sections": [{
                        "title": "収録曲",
                        "items": items
                    }]
                }
            }))
        }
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
    state.wait_for_auth_ready().await;
    let client = {
        let g = state.inner.lock().unwrap();
        g.auth_ytm.clone()
    };
    let Some(client) = client else {
        return Ok(json!({
            "ok": false,
            "needsLogin": true,
            "error": "設定画面の「YouTube Music 認証」からログインしてください"
        }));
    };
    match client.fetch_library_landing().await {
        Ok((items, account_name)) => Ok(json!({
            "ok": true,
            "page": {
                "title": "ライブラリ",
                "subtitle": account_name.unwrap_or_else(|| "認証済み".to_string()),
                "thumbnail": "",
                "kind": "library",
                "sections": [{
                    "title": "",
                    "items": items
                }]
            }
        })),
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn get_history(state: State<'_, Arc<TauriAppState>>) -> Result<Value, String> {
    state.wait_for_auth_ready().await;
    let client = {
        let g = state.inner.lock().unwrap();
        g.auth_ytm.clone()
    };
    let Some(client) = client else {
        return Ok(json!({
            "ok": true,
            "page": {
                "title": "履歴",
                "subtitle": "ログインが必要です",
                "thumbnail": "",
                "kind": "history",
                "sections": []
            }
        }));
    };
    match client.fetch_history_items(6).await {
        Ok(items) => {
            let js_items: Vec<Value> = items.iter().map(|i| track_to_js_item(&i.track)).collect();
            let subtitle = if js_items.is_empty() {
                "再生履歴がありません"
            } else {
                ""
            };
            let sections = if js_items.is_empty() {
                vec![]
            } else {
                vec![json!({
                    "title": "最近再生した曲",
                    "items": js_items
                })]
            };
            Ok(json!({
                "ok": true,
                "page": {
                    "title": "履歴",
                    "subtitle": subtitle,
                    "thumbnail": "",
                    "kind": "history",
                    "sections": sections
                }
            }))
        }
        Err(e) => Ok(json!({
            "ok": false,
            "error": e,
            "page": {
                "title": "履歴",
                "subtitle": "履歴を取得できませんでした",
                "thumbnail": "",
                "kind": "history",
                "sections": []
            }
        })),
    }
}

#[tauri::command]
pub async fn stats_get(
    state: State<'_, Arc<TauriAppState>>,
    range: Option<String>,
) -> Result<Value, String> {
    let range_str = range.unwrap_or_else(|| "30d".to_string());
    let rng = match range_str.as_str() {
        "7d" => StatsRange::Days7,
        "365d" => StatsRange::Days365,
        "all" => StatsRange::All,
        _ => StatsRange::Days30,
    };
    let Some(ref db) = state.sqlite_store else {
        return Ok(json!({
            "ok": true,
            "stats": {
                "range": range_str,
                "totalPlays": 0,
                "totalSec": 0,
                "uniqueTracks": 0,
                "uniqueArtists": 0,
                "streakDays": 0,
                "peakHour": null,
                "topTracks": [],
                "topArtists": [],
                "hourly": vec![0u64; 24],
                "weekdays": vec![0u64; 7],
            }
        }));
    };
    let mut summary = db.query_stats(rng).unwrap_or_default();

    // Concurrently resolve missing artist avatars (cached in SQLite; negative cache 10 min)
    let miss_ttl = std::time::Duration::from_secs(600);
    let to_resolve: Vec<(usize, String, Option<String>)> = {
        let mut g = state.inner.lock().unwrap();
        g.artist_avatar_misses
            .retain(|_, ts| ts.elapsed() < miss_ttl);
        summary
            .top_artists
            .iter()
            .enumerate()
            .filter(|(_, a)| {
                a.avatar_url.as_deref().is_none_or(|s| s.is_empty())
                    && !g.artist_avatar_misses.contains_key(&a.artist_name)
            })
            .map(|(idx, a)| (idx, a.artist_name.clone(), a.artist_id.clone()))
            .collect()
    };

    if !to_resolve.is_empty() {
        let mut set = tokio::task::JoinSet::new();
        for (idx, name, artist_id) in to_resolve {
            let ytm = state.ytm.clone();
            set.spawn(async move {
                let res = tokio::time::timeout(
                    std::time::Duration::from_secs(4),
                    ytm.resolve_artist_avatar(&name, artist_id.as_deref()),
                )
                .await
                .ok()
                .flatten();
                (idx, name, artist_id, res)
            });
        }
        while let Some(joined) = set.join_next().await {
            if let Ok((idx, name, fallback_id, res)) = joined {
                if let Some((resolved_id, url)) = res {
                    let final_id = resolved_id.or(fallback_id);
                    let _ = db.put_artist_avatar(&name, final_id.as_deref(), &url);
                    if let Some(a) = summary.top_artists.get_mut(idx) {
                        a.avatar_url = Some(url);
                        if a.artist_id.is_none() {
                            a.artist_id = final_id;
                        }
                    }
                } else {
                    let mut g = state.inner.lock().unwrap();
                    g.artist_avatar_misses
                        .insert(name, std::time::Instant::now());
                }
            }
        }
    }

    let top_tracks: Vec<Value> = summary
        .top_tracks
        .iter()
        .map(|t| {
            json!({
                "id": t.video_id,
                "title": t.title,
                "artist": t.artist,
                "album": "",
                "thumbnail": t.thumbnail_url.clone().unwrap_or_default(),
                "plays": t.plays,
                "sec": t.total_secs,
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
                "artistId": a.artist_id.clone().unwrap_or_default(),
                "plays": a.plays,
                "sec": a.total_secs,
                "thumbnail": a.avatar_url.clone().unwrap_or_default(),
                "trackCount": a.track_count,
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

    Ok(json!({
        "ok": true,
        "stats": {
            "range": range_str,
            "totalPlays": summary.total_plays,
            "totalSec": summary.total_secs,
            "uniqueTracks": summary.unique_tracks,
            "uniqueArtists": summary.unique_artists,
            "streakDays": summary.streak_days,
            "peakHour": peak_hour,
            "topTracks": top_tracks,
            "topArtists": top_artists,
            "hourly": summary.hourly_secs,
            "weekdays": summary.weekday_secs,
        }
    }))
}

#[tauri::command(async)]
pub fn stats_clear(state: State<'_, Arc<TauriAppState>>) -> Value {
    if let Some(ref db) = state.sqlite_store {
        let _ = db.clear_stats();
    }
    json!({ "ok": true })
}

#[tauri::command]
pub async fn history_delete_item(
    state: State<'_, Arc<TauriAppState>>,
    id: String,
) -> Result<Value, String> {
    state.wait_for_auth_ready().await;
    let client = state.inner.lock().unwrap().auth_ytm.clone();
    let Some(c) = client else {
        return Ok(json!({ "ok": false, "error": "ログインが必要です" }));
    };
    match c.delete_history_item(&id).await {
        Ok(done) => Ok(json!({ "ok": done })),
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn library_save_track(
    state: State<'_, Arc<TauriAppState>>,
    id: String,
) -> Result<Value, String> {
    state.wait_for_auth_ready().await;
    if !is_valid_video_id(&id) {
        return Ok(json!({ "ok": false, "error": "不正な曲IDです" }));
    }
    let client = state.inner.lock().unwrap().auth_ytm.clone();
    let Some(c) = client else {
        return Ok(json!({ "ok": false, "error": "ログインが必要です" }));
    };
    match c.rate_track(&id, true).await {
        Ok(()) => Ok(json!({ "ok": true })),
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn playlists_mine(state: State<'_, Arc<TauriAppState>>) -> Result<Value, String> {
    state.wait_for_auth_ready().await;
    let client = state.inner.lock().unwrap().auth_ytm.clone();
    let Some(c) = client else {
        return Ok(json!({ "ok": false, "error": "ログインが必要です", "items": [] }));
    };
    match c.fetch_my_playlists().await {
        Ok(items) => Ok(json!({ "ok": true, "items": items })),
        Err(e) => Ok(json!({ "ok": false, "error": e, "items": [] })),
    }
}

#[tauri::command]
pub async fn playlist_create(
    state: State<'_, Arc<TauriAppState>>,
    payload: Value,
) -> Result<Value, String> {
    state.wait_for_auth_ready().await;
    let title = payload
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if title.is_empty() {
        return Ok(json!({ "ok": false, "error": "タイトルを入力してください" }));
    }
    let video_ids: Vec<String> = payload
        .get("videoIds")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|x| x.as_str())
                .filter(|s| is_valid_video_id(s))
                .map(|s| s.to_string())
                .collect()
        })
        .unwrap_or_default();
    let privacy = match payload
        .get("privacy")
        .and_then(|v| v.as_str())
        .unwrap_or("PRIVATE")
    {
        "PUBLIC" => "PUBLIC",
        "UNLISTED" => "UNLISTED",
        _ => "PRIVATE",
    };
    let description = payload
        .get("description")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string());

    let client = state.inner.lock().unwrap().auth_ytm.clone();
    let Some(c) = client else {
        return Ok(json!({ "ok": false, "error": "ログインが必要です" }));
    };
    match c
        .create_playlist(&title, &video_ids, privacy, description.as_deref())
        .await
    {
        Ok(id) => Ok(json!({ "ok": true, "id": id })),
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn playlist_add_videos(
    state: State<'_, Arc<TauriAppState>>,
    playlist_id: String,
    video_ids: Vec<String>,
) -> Result<Value, String> {
    state.wait_for_auth_ready().await;
    let valid_ids: Vec<String> = video_ids
        .into_iter()
        .filter(|v| is_valid_video_id(v))
        .collect();
    if playlist_id.trim().is_empty() || valid_ids.is_empty() {
        return Ok(json!({ "ok": false, "error": "対象が不正です" }));
    }
    let client = state.inner.lock().unwrap().auth_ytm.clone();
    let Some(c) = client else {
        return Ok(json!({ "ok": false, "error": "ログインが必要です" }));
    };
    match c.add_videos_to_playlist(&playlist_id, &valid_ids).await {
        Ok(()) => Ok(json!({ "ok": true })),
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn playlist_remove_videos(
    state: State<'_, Arc<TauriAppState>>,
    playlist_id: String,
    video_ids: Vec<String>,
) -> Result<Value, String> {
    state.wait_for_auth_ready().await;
    let valid_ids: Vec<String> = video_ids
        .into_iter()
        .filter(|v| is_valid_video_id(v))
        .collect();
    if playlist_id.trim().is_empty() || valid_ids.is_empty() {
        return Ok(json!({ "ok": false, "error": "対象が不正です" }));
    }
    let client = state.inner.lock().unwrap().auth_ytm.clone();
    let Some(c) = client else {
        return Ok(json!({ "ok": false, "error": "ログインが必要です" }));
    };
    match c
        .remove_videos_from_playlist(&playlist_id, &valid_ids)
        .await
    {
        Ok(()) => Ok(json!({ "ok": true })),
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn playlist_add_to_library(
    state: State<'_, Arc<TauriAppState>>,
    playlist_id: String,
) -> Result<Value, String> {
    state.wait_for_auth_ready().await;
    if playlist_id.trim().is_empty() {
        return Ok(json!({ "ok": false, "error": "対象が不正です" }));
    }
    let client = state.inner.lock().unwrap().auth_ytm.clone();
    let Some(c) = client else {
        return Ok(json!({ "ok": false, "error": "ログインが必要です" }));
    };
    match c.set_playlist_library_saved(&playlist_id, true).await {
        Ok(()) => Ok(json!({ "ok": true })),
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn playlist_remove_from_library(
    state: State<'_, Arc<TauriAppState>>,
    playlist_id: String,
) -> Result<Value, String> {
    state.wait_for_auth_ready().await;
    if playlist_id.trim().is_empty() {
        return Ok(json!({ "ok": false, "error": "対象が不正です" }));
    }
    let client = state.inner.lock().unwrap().auth_ytm.clone();
    let Some(c) = client else {
        return Ok(json!({ "ok": false, "error": "ログインが必要です" }));
    };
    match c.set_playlist_library_saved(&playlist_id, false).await {
        Ok(()) => Ok(json!({ "ok": true })),
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn playlist_rename(
    state: State<'_, Arc<TauriAppState>>,
    playlist_id: String,
    name: String,
) -> Result<Value, String> {
    state.wait_for_auth_ready().await;
    let title = name.trim();
    if playlist_id.trim().is_empty() || title.is_empty() {
        return Ok(json!({ "ok": false, "error": "対象が不正です" }));
    }
    let client = state.inner.lock().unwrap().auth_ytm.clone();
    let Some(c) = client else {
        return Ok(json!({ "ok": false, "error": "ログインが必要です" }));
    };
    match c.rename_playlist(&playlist_id, title).await {
        Ok(()) => Ok(json!({ "ok": true })),
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn playlist_set_description(
    state: State<'_, Arc<TauriAppState>>,
    playlist_id: String,
    description: String,
) -> Result<Value, String> {
    state.wait_for_auth_ready().await;
    if playlist_id.trim().is_empty() {
        return Ok(json!({ "ok": false, "error": "対象が不正です" }));
    }
    let client = state.inner.lock().unwrap().auth_ytm.clone();
    let Some(c) = client else {
        return Ok(json!({ "ok": false, "error": "ログインが必要です" }));
    };
    match c.set_playlist_description(&playlist_id, &description).await {
        Ok(()) => Ok(json!({ "ok": true })),
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn playlist_delete(
    state: State<'_, Arc<TauriAppState>>,
    playlist_id: String,
) -> Result<Value, String> {
    state.wait_for_auth_ready().await;
    if playlist_id.trim().is_empty() {
        return Ok(json!({ "ok": false, "error": "対象が不正です" }));
    }
    let client = state.inner.lock().unwrap().auth_ytm.clone();
    let Some(c) = client else {
        return Ok(json!({ "ok": false, "error": "ログインが必要です" }));
    };
    match c.delete_playlist(&playlist_id).await {
        Ok(()) => Ok(json!({ "ok": true })),
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command]
pub async fn get_queue(
    state: State<'_, Arc<TauriAppState>>,
    id: Option<String>,
) -> Result<Value, String> {
    let vid = id.unwrap_or_default();
    let (existing_items, has_multiple, auth_client, current_pl) = {
        let g = state.inner.lock().unwrap();
        let items: Vec<Value> = g.queue.items.iter().map(track_to_js_item).collect();
        let has_multi = g.queue.items.len() > 1
            && (vid.is_empty() || g.queue.items.iter().any(|t| t.id == vid));
        (
            items,
            has_multi,
            g.auth_ytm.clone(),
            g.queue_playlist_id.clone(),
        )
    };
    if has_multiple || vid.is_empty() {
        return Ok(json!({
            "ok": true,
            "page": {
                "title": "Up next",
                "subtitle": "",
                "thumbnail": "",
                "kind": "queue",
                "sections": [{ "title": "", "items": existing_items }]
            }
        }));
    }

    let up_next = match auth_client {
        Some(c) => match c.fetch_up_next(&vid, current_pl.as_deref()).await {
            Ok(v) if v.len() > 1 => Ok(v),
            Ok(v) => match fetch_up_next_public(&vid, current_pl.as_deref()).await {
                Ok(pub_v) if pub_v.len() > v.len() => Ok(pub_v),
                _ => Ok(v),
            },
            Err(_) => fetch_up_next_public(&vid, current_pl.as_deref()).await,
        },
        None => fetch_up_next_public(&vid, current_pl.as_deref()).await,
    };

    let items = match up_next {
        Ok(tracks) if !tracks.is_empty() => {
            let mut g = state.inner.lock().unwrap();
            let cur_matches = g.queue.current().is_some_and(|t| t.id == vid);
            if cur_matches && g.queue.items.len() <= 1 {
                if let Some(pos) = tracks.iter().position(|t| t.id == vid) {
                    g.queue.items = tracks.clone();
                    g.queue.current_index = Some(pos);
                } else {
                    let mut seen: std::collections::HashSet<String> =
                        g.queue.items.iter().map(|t| t.id.clone()).collect();
                    for t in &tracks {
                        if seen.insert(t.id.clone()) {
                            g.queue.items.push(t.clone());
                        }
                    }
                }
                g.queue.items.iter().map(track_to_js_item).collect()
            } else {
                tracks.iter().map(track_to_js_item).collect()
            }
        }
        _ => existing_items,
    };

    Ok(json!({
        "ok": true,
        "page": {
            "title": "Up next",
            "subtitle": "",
            "thumbnail": "",
            "kind": "queue",
            "sections": [{ "title": "", "items": items }]
        }
    }))
}

#[tauri::command(async)]
pub fn queue_get(state: State<'_, Arc<TauriAppState>>) -> Value {
    let g = state.inner.lock().unwrap();
    let items: Vec<Value> = g.queue.items.iter().map(track_to_js_item).collect();
    json!({
        "ok": true,
        "items": items,
        "index": g.queue.current_index.map(|i| i as i64).unwrap_or(-1)
    })
}

#[tauri::command(async)]
pub fn queue_set(state: State<'_, Arc<TauriAppState>>, items: Value) -> Value {
    let (raw_items, explicit_index) = if let Some(arr) = items.as_array() {
        (arr.clone(), None)
    } else if let Some(obj) = items.as_object() {
        let arr = obj
            .get("items")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        let idx = obj.get("index").and_then(|v| v.as_i64());
        (arr, idx)
    } else {
        (Vec::new(), None)
    };
    {
        let mut g = state.inner.lock().unwrap();
        g.queue.items = raw_items.iter().map(|v| js_item_to_track(v, "")).collect();
        if g.queue.items.is_empty() {
            g.queue.current_index = None;
        } else if let Some(idx) = explicit_index {
            if idx >= 0 && (idx as usize) < g.queue.items.len() {
                g.queue.current_index = Some(idx as usize);
            } else {
                g.queue.current_index = Some(0);
            }
        } else {
            g.queue.current_index = Some(
                g.queue
                    .current_index
                    .unwrap_or(0)
                    .min(g.queue.items.len() - 1),
            );
        }
    }
    queue_get(state)
}

#[tauri::command(async)]
pub fn queue_enqueue(state: State<'_, Arc<TauriAppState>>, item: Value) -> Value {
    {
        let mut g = state.inner.lock().unwrap();
        let t = js_item_to_track(&item, "");
        g.queue.enqueue_end(t);
    }
    queue_get(state)
}

#[tauri::command(async)]
pub fn queue_play_next(state: State<'_, Arc<TauriAppState>>, item: Value) -> Value {
    {
        let mut g = state.inner.lock().unwrap();
        let t = js_item_to_track(&item, "");
        g.queue.play_next(t);
    }
    queue_get(state)
}

#[tauri::command(async)]
pub fn queue_remove_video(state: State<'_, Arc<TauriAppState>>, video_id: String) -> Value {
    {
        let mut g = state.inner.lock().unwrap();
        if let Some(pos) = g.queue.items.iter().position(|t| t.id == video_id) {
            g.queue.remove(pos);
        }
    }
    queue_get(state)
}

#[tauri::command(async)]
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

#[tauri::command(async)]
pub fn queue_clear(state: State<'_, Arc<TauriAppState>>) -> Value {
    {
        let mut g = state.inner.lock().unwrap();
        g.queue.clear_upcoming();
    }
    queue_get(state)
}

#[tauri::command(async)]
pub fn get_settings(state: State<'_, Arc<TauriAppState>>) -> Value {
    let g = state.inner.lock().unwrap();
    settings_to_js(&g.settings)
}

/// OS media keys handled when the `mediaKeys` setting is enabled
/// (global-shortcut platforms; Linux uses MPRIS instead).
#[cfg(not(target_os = "linux"))]
const MEDIA_KEYS: [&str; 4] = [
    "MediaPlayPause",
    "MediaTrackNext",
    "MediaTrackPrevious",
    "MediaStop",
];

/// Registers/unregisters OS media keys according to the setting.
///
/// Linux uses MPRIS on the session D-Bus (Wayland routes media keys to the
/// MPRIS player; the global-hotkey backend is X11-only and would silently
/// do nothing there). Windows/macOS use global shortcut grabs.
pub fn sync_media_key_registration(app: &AppHandle, enabled: bool) {
    #[cfg(target_os = "linux")]
    {
        sync_mpris_registration(app, enabled);
    }
    #[cfg(not(target_os = "linux"))]
    {
        use tauri_plugin_global_shortcut::GlobalShortcutExt;

        let gs = app.global_shortcut();
        if enabled {
            for key in MEDIA_KEYS {
                if !gs.is_registered(key) {
                    if let Err(e) = gs.register(key) {
                        eprintln!("[llm] media key {} registration failed: {}", key, e);
                    }
                }
            }
        } else {
            for key in MEDIA_KEYS {
                if gs.is_registered(key) {
                    let _ = gs.unregister(key);
                }
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn sync_mpris_registration(app: &AppHandle, enabled: bool) {
    use tauri::Manager;

    let state: Arc<TauriAppState> = app.state::<Arc<TauriAppState>>().inner().clone();
    let mut slot = state.mpris_task.lock().unwrap();
    let alive = slot.as_ref().is_some_and(|h| !h.is_finished());
    if enabled && !alive {
        let handle = state.rt.spawn(crate::mpris::serve(state.clone()));
        *slot = Some(handle.abort_handle());
    } else if !enabled {
        if let Some(h) = slot.take() {
            h.abort();
        }
    }
}

pub fn apply_window_background(app: &AppHandle, theme: ThemeMode, window_opacity: f32) {
    use tauri::Manager;

    if let Some(win) = app.get_webview_window("main") {
        let bg = if window_opacity < 0.995 {
            tauri::window::Color(0, 0, 0, 0)
        } else {
            match theme {
                ThemeMode::Light => tauri::window::Color(239, 237, 246, 255),
                _ => tauri::window::Color(13, 12, 19, 255),
            }
        };
        let _ = win.set_background_color(Some(bg));
    }
}

#[tauri::command(async)]
pub fn set_settings(app: AppHandle, state: State<'_, Arc<TauriAppState>>, patch: Value) -> Value {
    let mut bg_changed = false;
    {
        let mut g = state.inner.lock().unwrap();
        if let Some(obj) = patch.as_object() {
            if let Some(t) = obj.get("theme").and_then(|v| v.as_str()) {
                g.settings.theme = match t {
                    "light" => ThemeMode::Light,
                    "system" => ThemeMode::System,
                    _ => ThemeMode::Dark,
                };
                bg_changed = true;
            }
            if let Some(c) = obj.get("preferredCodec").and_then(|v| v.as_str()) {
                g.settings.preferred_codec = match c {
                    "opus" => AudioCodecPreference::Opus,
                    "aac" => AudioCodecPreference::Aac,
                    _ => AudioCodecPreference::Auto,
                };
            }
            if let Some(s) = obj.get("startView").and_then(|v| v.as_str()) {
                g.settings.start_view = if s == "player" {
                    "player".to_string()
                } else {
                    "home".to_string()
                };
            }
            if let Some(b) = obj.get("showSplash").and_then(|v| v.as_bool()) {
                g.settings.show_splash = b;
            }
            if let Some(b) = obj.get("toastEnabled").and_then(|v| v.as_bool()) {
                g.settings.toast_enabled = b;
            }
            if let Some(b) = obj.get("reduceMotion").and_then(|v| v.as_bool()) {
                g.settings.reduce_motion = b;
            }
            if let Some(b) = obj.get("lowPowerMode").and_then(|v| v.as_bool()) {
                g.settings.lightweight_mode = b;
            }
            if let Some(v) = obj.get("volume").and_then(|v| v.as_f64()) {
                let vol = if v > 1.0 {
                    (v / 100.0) as f32
                } else {
                    v as f32
                };
                g.settings.volume = vol.clamp(0.0, 1.0);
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
            if let Some(v) = obj.get("fadeInSec").and_then(|v| v.as_f64()) {
                g.settings.fade_in_sec = (v as f32).clamp(0.0, 10.0);
            }
            if let Some(v) = obj.get("playbackRate").and_then(|v| v.as_f64()) {
                g.settings.playback_speed = (v as f32).clamp(0.5, 2.0);
            }
            if let Some(v) = obj.get("pitchSemitones").and_then(|v| v.as_i64()) {
                g.settings.pitch_semitones = (v as i32).clamp(-12, 12);
            }
            if let Some(b) = obj.get("pitchPreserveFormant").and_then(|v| v.as_bool()) {
                g.settings.pitch_preserve_formant = b;
            }
            if let Some(v) = obj.get("crossfadeSec").and_then(|v| v.as_u64()) {
                g.settings.crossfade_secs = (v as u32).min(12);
            }
            // Applied on next startup (disk cache is sized at launch).
            if let Some(v) = obj.get("audioCacheMaxMb").and_then(|v| v.as_u64()) {
                g.settings.audio_cache_max_mb = v.clamp(16, 8192);
            }
            if let Some(b) = obj.get("visualizer").and_then(|v| v.as_bool()) {
                g.settings.visualizer_enabled = b;
            }
            if let Some(s) = obj.get("vizPreset").and_then(|v| v.as_str()) {
                g.settings.viz_preset = s.to_string();
            }
            if let Some(s) = obj.get("vizColorMode").and_then(|v| v.as_str()) {
                g.settings.viz_color_mode = match s {
                    "gaming" => VizColorMode::Gaming,
                    "custom" => VizColorMode::Custom,
                    _ => VizColorMode::Accent,
                };
            }
            if let Some(s) = obj.get("vizCustomColor").and_then(|v| v.as_str()) {
                if let Some(rgb) = parse_hex_rgb(s) {
                    g.settings.viz_custom_color = rgb;
                }
            }
            if let Some(m) = obj
                .get("vizStyle")
                .or_else(|| obj.get("vizMode"))
                .and_then(|v| v.as_str())
            {
                g.settings.viz_style = if m == "wave" {
                    VizStyle::Wave
                } else {
                    VizStyle::Bars
                };
            }
            if let Some(v) = obj.get("vizIntensity").and_then(|v| v.as_f64()) {
                g.settings.viz_intensity = (v as f32).clamp(0.1, 3.0);
            }
            if let Some(v) = obj.get("vizSensitivity").and_then(|v| v.as_f64()) {
                g.settings.viz_sensitivity = (v as f32).clamp(0.1, 5.0);
            }
            if let Some(v) = obj.get("vizResponse").and_then(|v| v.as_f64()) {
                g.settings.viz_response = (v as f32).clamp(0.0, 100.0);
            }
            if let Some(v) = obj.get("vizContrast").and_then(|v| v.as_f64()) {
                g.settings.viz_contrast = (v as f32).clamp(0.5, 3.0);
            }
            if let Some(v) = obj.get("vizCeiling").and_then(|v| v.as_f64()) {
                g.settings.viz_ceiling = (v as f32).clamp(0.2, 5.0);
            }
            if let Some(v) = obj.get("vizBarHeight").and_then(|v| v.as_f64()) {
                g.settings.viz_bar_height = (v as f32).clamp(0.05, 1.0);
            }
            if let Some(v) = obj.get("vizBarWidth").and_then(|v| v.as_f64()) {
                g.settings.viz_bar_width = (v as f32).clamp(0.1, 1.0);
            }
            if let Some(v) = obj.get("vizBarCount").and_then(|v| v.as_u64()) {
                g.settings.viz_bar_count = (v as usize).clamp(8, 128);
            }
            if let Some(b) = obj.get("notifyOnTrackChange").and_then(|v| v.as_bool()) {
                g.settings.notify_on_track_change = b;
            }
            if let Some(b) = obj.get("notifyNextUp").and_then(|v| v.as_bool()) {
                g.settings.notify_next_up = b;
            }
            if let Some(b) = obj.get("mediaKeys").and_then(|v| v.as_bool()) {
                g.settings.media_keys = b;
            }
            if let Some(b) = obj.get("showUnofficialNote").and_then(|v| v.as_bool()) {
                g.settings.show_unofficial_note = b;
            }
            if let Some(b) = obj.get("showAmbientClock").and_then(|v| v.as_bool()) {
                g.settings.show_ambient_clock = b;
            }
            if let Some(b) = obj.get("showMoonPhase").and_then(|v| v.as_bool()) {
                g.settings.show_moon_phase = b;
            }
            if let Some(b) = obj.get("expandPlayerActions").and_then(|v| v.as_bool()) {
                g.settings.expand_player_actions = b;
            }
            if let Some(v) = obj.get("windowOpacity").and_then(|v| v.as_f64()) {
                let op = (v as f32).clamp(0.25, 1.0);
                g.settings.window_opacity = if op.is_finite() { op } else { 1.0 };
                bg_changed = true;
            }
            if let Some(b) = obj
                .get("sidebarPlaylistsCollapsed")
                .and_then(|v| v.as_bool())
            {
                g.settings.sidebar_playlists_collapsed = b;
            }
            if let Some(b) = obj.get("apiEnabled").and_then(|v| v.as_bool()) {
                g.settings.api_enabled = b;
            }
            if let Some(v) = obj.get("apiPort").and_then(|v| v.as_u64()) {
                if let Ok(port) = u16::try_from(v) {
                    if port > 0 {
                        g.settings.api_port = port;
                    }
                }
            }
            if let Some(s) = obj.get("apiToken").and_then(|v| v.as_str()) {
                g.settings.api_token = s.to_string();
            }
            if let Some(b) = obj.get("lyricsAutoScroll").and_then(|v| v.as_bool()) {
                g.settings.lyrics_auto_scroll = b;
            }
            if let Some(v) = obj.get("lyricsFontSize").and_then(|v| v.as_u64()) {
                g.settings.lyrics_font_size = (v as u32).clamp(12, 24);
            }
            if let Some(s) = obj.get("accentColor").and_then(|v| v.as_str()) {
                g.settings.accent_color = s.to_string();
            }
            if let Some(s) = obj.get("downloadDir").and_then(|v| v.as_str()) {
                g.settings.download_dir = s.to_string();
            }
            if let Some(b) = obj.get("autoCheckUpdates").and_then(|v| v.as_bool()) {
                g.settings.auto_check_updates = b;
            }
            if let Some(b) = obj
                .get("recordYtmHistory")
                .or_else(|| obj.get("ytmHistorySync"))
                .and_then(|v| v.as_bool())
            {
                g.settings.ytm_history_sync = b;
            }
            if let Some(b) = obj.get("resumePlayback").and_then(|v| v.as_bool()) {
                g.settings.resume_playback = b;
                if !b {
                    if let Some(ref store) = state.playback_state_store {
                        store.clear();
                    }
                }
            }
            if let Some(b) = obj.get("recordSearchHistory").and_then(|v| v.as_bool()) {
                g.settings.record_search_history = b;
            }
            if let Some(b) = obj.get("showRecentPlays").and_then(|v| v.as_bool()) {
                g.settings.show_recent_plays = b;
            }
            if let Some(b) = obj
                .get("discordPresence")
                .or_else(|| obj.get("discordRpc"))
                .and_then(|v| v.as_bool())
            {
                g.settings.discord_presence = b;
            }
            if let Some(s) = obj.get("discordClientId").and_then(|v| v.as_str()) {
                g.settings.discord_client_id = s.to_string();
            }
            if let Some(s) = obj.get("discordStatusDisplay").and_then(|v| v.as_str()) {
                g.settings.discord_status_display = s.to_string();
            }
            if let Some(b) = obj.get("discordHideWhenPaused").and_then(|v| v.as_bool()) {
                g.settings.discord_hide_when_paused = b;
            }
            if let Some(b) = obj.get("discordShowButtons").and_then(|v| v.as_bool()) {
                g.settings.discord_show_buttons = b;
            }
            if let Some(b) = obj
                .get("sponsorBlockEnabled")
                .or_else(|| obj.get("sponsorBlock"))
                .and_then(|v| v.as_bool())
            {
                g.settings.sponsor_block_enabled = b;
            }
            if let Some(arr) = obj.get("sponsorBlockCategories").and_then(|v| v.as_array()) {
                g.settings.sponsor_block_categories = arr
                    .iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect();
            }
            if let Some(b) = obj.get("lastfmEnabled").and_then(|v| v.as_bool()) {
                g.settings.lastfm_enabled = b;
            }
            if let Some(s) = obj.get("lastfmApiKey").and_then(|v| v.as_str()) {
                g.settings.lastfm_api_key = s.to_string();
            }
            if let Some(s) = obj.get("lastfmApiSecret").and_then(|v| v.as_str()) {
                g.settings.lastfm_api_secret = s.to_string();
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
    let (media_keys_enabled, theme, window_opacity) = {
        let g = state.inner.lock().unwrap();
        (g.settings.media_keys, g.settings.theme, g.settings.window_opacity)
    };
    if bg_changed {
        apply_window_background(&app, theme, window_opacity);
    }
    sync_media_key_registration(&app, media_keys_enabled);
    get_settings(state)
}

#[tauri::command(async)]
pub async fn pick_download_dir(
    app: AppHandle,
    state: State<'_, Arc<TauriAppState>>,
) -> Result<Value, String> {
    use tauri_plugin_dialog::DialogExt;

    let current = state.inner.lock().unwrap().settings.download_dir.clone();
    let start_dir = if current.trim().is_empty() {
        default_download_dir()
    } else {
        PathBuf::from(&current)
    };
    let app_for_dialog = app.clone();
    let picked = tokio::task::spawn_blocking(move || {
        app_for_dialog
            .dialog()
            .file()
            .set_title("ダウンロード先フォルダを選択")
            .set_directory(start_dir)
            .blocking_pick_folder()
    })
    .await
    .map_err(|e| format!("フォルダ選択ダイアログエラー: {}", e))?;
    match picked {
        None => Ok(json!({ "ok": true, "dir": current, "cancelled": true })),
        Some(fp) => match fp.into_path() {
            Ok(p) => {
                let dir = p.to_string_lossy().to_string();
                {
                    let mut g = state.inner.lock().unwrap();
                    g.settings.download_dir = dir.clone();
                }
                save_settings_and_apply(&state);
                Ok(json!({ "ok": true, "dir": dir }))
            }
            Err(e) => Err(e.to_string()),
        },
    }
}

#[tauri::command]
pub async fn download_current(
    app: AppHandle,
    state: State<'_, Arc<TauriAppState>>,
) -> Result<Value, String> {
    let cur = state.engine.snapshot().current_track;
    let Some(t) = cur else {
        return Ok(json!({ "ok": false, "error": "再生中の曲がありません" }));
    };
    download_track(app, state, t.id).await
}

#[tauri::command]
pub async fn download_track(
    app: AppHandle,
    state: State<'_, Arc<TauriAppState>>,
    id: String,
) -> Result<Value, String> {
    let (dir, title) = {
        let g = state.inner.lock().unwrap();
        let title = state
            .engine
            .snapshot()
            .current_track
            .filter(|t| t.id == id)
            .map(|t| t.title)
            .unwrap_or_else(|| id.clone());
        let resolved = resolve_download_dir(&g.settings.download_dir)
            .to_string_lossy()
            .to_string();
        (resolved, title)
    };
    let cookie_file = state
        .auth_store
        .materialize_temp_cookie_file()
        .ok()
        .flatten();
    let st_arc = Arc::clone(&*state);
    let app_prog = app.clone();
    let dir_clone = dir.clone();
    let res = state
        .rt
        .spawn_blocking(move || {
            st_arc
                .download_mgr
                .download_blocking(id, title, &dir_clone, cookie_file, move |pct| {
                    let _ = app_prog.emit_to("main", "download-progress", pct);
                })
        })
        .await
        .map_err(|e| format!("download task join error: {}", e))?;

    match res {
        Ok(dr) => {
            let _ = app.emit_to("main", "download-progress", 100.0);
            let dir_str = dr.dir.to_string_lossy().to_string();
            let path_str = dr
                .file_path
                .as_ref()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| dir_str.clone());
            Ok(json!({ "ok": true, "dir": dir_str, "path": path_str }))
        }
        Err(e) => Ok(json!({ "ok": false, "error": e })),
    }
}

#[tauri::command(async)]
pub fn viz_active(state: State<'_, Arc<TauriAppState>>, on: bool) {
    state.inner.lock().unwrap().viz_active = on;
}

#[tauri::command(async)]
pub fn ui_hidden(state: State<'_, Arc<TauriAppState>>, hidden: bool) {
    state.inner.lock().unwrap().ui_hidden = hidden;
}

#[tauri::command]
pub fn window_show(app: AppHandle) {
    crate::startup_trace("frontend showWindow (page painted)");
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.show();
    }
}

/// Frontend startup diagnostics: forwards a perf mark to the startup trace.
#[tauri::command]
pub fn startup_mark(label: String) {
    crate::startup_trace(&format!("frontend: {label}"));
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

#[tauri::command(async)]
/// Current sleep-timer state in the shape the frontend tracks:
/// `null` when inactive, `{mode:"minutes", deadline:<epoch ms>}`, or
/// `{mode:"trackEnd"}`.
pub fn sleep_timer_state_json(state: &TauriAppState) -> Value {
    let g = state.inner.lock().unwrap();
    if g.sleep_track_end {
        json!({ "ok": true, "mode": "trackEnd" })
    } else if let Some(deadline) = g.sleep_deadline {
        let remaining = deadline.saturating_duration_since(Instant::now());
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        json!({
            "ok": true,
            "mode": "minutes",
            "deadline": now_ms + remaining.as_millis() as u64,
        })
    } else {
        Value::Null
    }
}

fn emit_sleep_timer_state(app: &AppHandle, state: &TauriAppState) -> Value {
    let payload = sleep_timer_state_json(state);
    let _ = app.emit_to("main", "sleep-timer-state", payload.clone());
    payload
}

#[tauri::command(async)]
pub fn sleep_timer_set_minutes(
    app: AppHandle,
    state: State<'_, Arc<TauriAppState>>,
    minutes: u64,
) -> Value {
    {
        let mut g = state.inner.lock().unwrap();
        g.sleep_track_end = false;
        let clamped = minutes.clamp(1, 24 * 60);
        g.sleep_deadline = Some(Instant::now() + Duration::from_secs(clamped.saturating_mul(60)));
    }
    emit_sleep_timer_state(&app, &state)
}

#[tauri::command(async)]
pub fn sleep_timer_set_track_end(app: AppHandle, state: State<'_, Arc<TauriAppState>>) -> Value {
    {
        let mut g = state.inner.lock().unwrap();
        g.sleep_deadline = None;
        g.sleep_track_end = true;
    }
    emit_sleep_timer_state(&app, &state)
}

#[tauri::command(async)]
pub fn sleep_timer_clear(app: AppHandle, state: State<'_, Arc<TauriAppState>>) -> Value {
    {
        let mut g = state.inner.lock().unwrap();
        g.sleep_deadline = None;
        g.sleep_track_end = false;
    }
    emit_sleep_timer_state(&app, &state)
}

pub fn updater_state_json(u: &llm_api::UpdateState) -> Value {
    use llm_api::UpdateStatus;
    let status = match u.status {
        UpdateStatus::Idle => "idle",
        UpdateStatus::Checking => "checking",
        UpdateStatus::Available => "available",
        UpdateStatus::Downloading => "downloading",
        UpdateStatus::Downloaded => "downloaded",
        UpdateStatus::NotAvailable => "not-available",
        UpdateStatus::Error => "error",
    };
    json!({
        "status": status,
        "currentVersion": u.current_version,
        "availableVersion": u.available_version,
        "releaseUrl": u.release_url,
        "message": u.message,
        "progress": u.progress,
        "canInstall": matches!(u.status, UpdateStatus::Available | UpdateStatus::Downloaded),
        "fallbackToManual": matches!(u.status, UpdateStatus::Error),
    })
}

#[tauri::command(async)]
pub fn updater_get_state(state: State<'_, Arc<TauriAppState>>) -> Value {
    updater_state_json(&state.updater.state())
}

#[tauri::command(async)]
pub fn updater_check(state: State<'_, Arc<TauriAppState>>) -> Value {
    state.updater.check_now(&state.rt);
    updater_get_state(state)
}

#[tauri::command(async)]
pub fn updater_open_release(app: AppHandle, state: State<'_, Arc<TauriAppState>>) -> Value {
    // Actually open the sanitized release page with the system handler
    // (tauri-plugin-opener), not just hand the URL back to the frontend.
    use tauri_plugin_opener::OpenerExt;
    let url = state.updater.release_page_url();
    let opened = app.opener().open_url(&url, None::<&str>).is_ok();
    json!({ "ok": opened, "url": url })
}

pub(crate) fn emit_updater_state(app: &AppHandle, state: &TauriAppState) {
    let u = state.updater.state();
    let sig = (
        format!("{:?}", u.status),
        u.available_version.clone(),
        u.progress,
        u.message.clone(),
    );
    {
        let mut last = state.last_updater_sig.lock().unwrap();
        if last.as_ref() == Some(&sig) {
            return;
        }
        *last = Some(sig);
    }
    let _ = app.emit_to("main", "updater-state", updater_state_json(&u));
}

/// Native in-app update: check the updater endpoint, download with progress
/// reporting and stage/install the update (tauri-plugin-updater). Runs in
/// the background; progress is pushed to the frontend via `updater-state`
/// events. Windows: the NSIS installer exits the app when done. Linux/macOS:
/// call `updater_install` (app restart) once the state reaches `downloaded`.
#[tauri::command(async)]
pub fn updater_download_and_install(app: AppHandle, state: State<'_, Arc<TauriAppState>>) -> Value {
    use tauri_plugin_updater::UpdaterExt;

    let st = Arc::clone(state.inner());
    let emitter = app.clone();
    state.rt.spawn(async move {
        let updater = match emitter.updater() {
            Ok(u) => u,
            Err(e) => {
                st.updater
                    .fail_download(&format!("アップデーターの初期化に失敗: {}", e));
                emit_updater_state(&emitter, &st);
                return;
            }
        };

        if !st.updater.begin_download() {
            return;
        }
        emit_updater_state(&emitter, &st);

        let update = match updater.check().await {
            Ok(Some(u)) => u,
            Ok(None) => {
                st.updater.fail_download(
                    "この環境向けの自動更新パッケージが見つかりません。リリースページから手動で更新してください。",
                );
                emit_updater_state(&emitter, &st);
                return;
            }
            Err(e) => {
                st.updater
                    .fail_download(&format!("更新の確認に失敗: {}", e));
                emit_updater_state(&emitter, &st);
                return;
            }
        };

        let version = update.version.clone();
        let st_progress = Arc::clone(&st);
        let st_before_exit = Arc::clone(&st);
        let emitter_progress = emitter.clone();
        let mut received: u64 = 0;
        let mut last_reported: u8 = 0;
        let result = update
            .download_and_install(
                move |chunk, total| {
                    received += chunk as u64;
                    if let Some(total) = total.filter(|t| *t > 0) {
                        let pct = ((received * 100 / total) as u8).min(99);
                        if pct != last_reported {
                            last_reported = pct;
                            st_progress.updater.download_progress(pct);
                            emit_updater_state(&emitter_progress, &st_progress);
                        }
                    }
                },
                move || {
                    st_before_exit.save_playback_state_now();
                },
            )
            .await;

        match result {
            Ok(()) => {
                st.updater.finish_download(&version);
            }
            Err(e) => {
                st.updater
                    .fail_download(&format!("ダウンロード/インストールに失敗: {}", e));
            }
        }
        emit_updater_state(&emitter, &st);
    });
    json!({ "ok": true })
}

/// Restart the app to run the downloaded update (Linux/macOS). On Windows
/// the installer launched by `updater_download_and_install` already exits
/// the app, so this is a no-op there in practice.
#[tauri::command(async)]
pub fn updater_install(app: AppHandle, state: State<'_, Arc<TauriAppState>>) -> Value {
    use llm_api::updater::UpdateStatus;
    if state.updater.state().status != UpdateStatus::Downloaded {
        return json!({ "ok": false, "error": "ダウンロード済みの更新がありません" });
    }
    state.save_playback_state_now();
    tauri_plugin_single_instance::destroy(&app);
    app.request_restart();
    json!({ "ok": true })
}

#[tauri::command(async)]
pub fn lastfm_status(state: State<'_, Arc<TauriAppState>>) -> Value {
    let (connected, username) = {
        let g = state.inner.lock().unwrap();
        (
            !g.settings.lastfm_session_key.is_empty(),
            g.settings.lastfm_username.clone(),
        )
    };
    let ctrl = state.lastfm.lock().unwrap().status();
    json!({
        "connected": connected,
        "username": username,
        "pendingAuth": ctrl.pending_auth,
        "lastError": ctrl.last_error,
        "lastScrobbled": ctrl.last_scrobbled,
    })
}

/// Polls a Last.fm auth result slot until the spawned task fills it or the
/// deadline passes. The underlying HTTP client times out at 8s, so 10s is ample.
fn wait_lastfm_slot<T: Clone>(
    slot: &std::sync::Arc<std::sync::Mutex<Option<Result<T, String>>>>,
) -> Option<Result<T, String>> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(res) = slot.lock().unwrap().clone() {
            return Some(res);
        }
        if Instant::now() >= deadline {
            return None;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

#[tauri::command(async)]
pub fn lastfm_auth_start(state: State<'_, Arc<TauriAppState>>) -> Value {
    let (api_key, secret) = {
        let g = state.inner.lock().unwrap();
        (
            g.settings.lastfm_api_key.clone(),
            g.settings.lastfm_api_secret.clone(),
        )
    };
    let slot = Arc::new(std::sync::Mutex::new(None));
    state
        .lastfm
        .lock()
        .unwrap()
        .start_auth(&state.rt, api_key, secret, Arc::clone(&slot));
    match wait_lastfm_slot(&slot) {
        Some(Ok(url)) => json!({ "ok": true, "pendingAuth": true, "url": url }),
        Some(Err(e)) => json!({ "ok": false, "error": e }),
        None => json!({ "ok": false, "error": "認証トークンの取得がタイムアウトしました" }),
    }
}

#[tauri::command(async)]
pub fn lastfm_auth_complete(state: State<'_, Arc<TauriAppState>>) -> Value {
    let (api_key, secret) = {
        let g = state.inner.lock().unwrap();
        (
            g.settings.lastfm_api_key.clone(),
            g.settings.lastfm_api_secret.clone(),
        )
    };
    let slot = Arc::new(std::sync::Mutex::new(None));
    state
        .lastfm
        .lock()
        .unwrap()
        .complete_auth(&state.rt, api_key, secret, Arc::clone(&slot));
    match wait_lastfm_slot(&slot) {
        Some(Ok((session_key, username))) => {
            {
                let mut g = state.inner.lock().unwrap();
                g.settings.lastfm_session_key = session_key;
                g.settings.lastfm_username = username.clone();
                g.settings.lastfm_enabled = true;
            }
            save_settings_and_apply(&state);
            json!({ "ok": true, "username": username })
        }
        Some(Err(e)) => json!({ "ok": false, "error": e }),
        None => json!({ "ok": false, "error": "セッション取得がタイムアウトしました" }),
    }
}

#[tauri::command(async)]
pub fn lastfm_disconnect(state: State<'_, Arc<TauriAppState>>) -> Value {
    {
        let mut g = state.inner.lock().unwrap();
        g.settings.lastfm_session_key.clear();
        g.settings.lastfm_username.clear();
        g.settings.lastfm_enabled = false;
    }
    state.lastfm.lock().unwrap().disconnect();
    save_settings_and_apply(&state);
    json!({ "ok": true })
}

// ---------------- 3-Tier Hybrid Auth Commands ----------------

#[tauri::command(async)]
pub fn discord_status(state: State<'_, Arc<TauriAppState>>) -> Value {
    let status = state.discord_status.lock().unwrap().clone();
    json!({ "status": status })
}

#[tauri::command]
pub async fn auth_get_status(
    state: State<'_, Arc<TauriAppState>>,
) -> Result<AuthStatusResponse, String> {
    state.wait_for_auth_ready().await;
    Ok(state.auth_status())
}

#[tauri::command(async)]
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

#[tauri::command(async)]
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

#[tauri::command(async)]
pub fn auth_import_header(state: State<'_, Arc<TauriAppState>>, header: String) -> Value {
    let jar = CookieJar::parse_header(&header);
    match apply_auth_jar(&state, jar, AuthProvider::HeaderPaste, None) {
        Ok(status) => json!({ "ok": true, "status": status }),
        Err(e) => json!({ "ok": false, "error": e }),
    }
}

/// Opens the YouTube Music login window. This MUST stay an `async` command:
/// on Windows, creating a webview from a synchronous command deadlocks the
/// main thread (WebView2 needs the message loop during initialization), which
/// shows up as a white window and a frozen app.
#[tauri::command(async)]
pub fn auth_open_login_window(app: AppHandle, state: State<'_, Arc<TauriAppState>>) -> Value {
    let spawned = match app.get_webview_window("ytm-login") {
        Some(existing) => {
            let _ = existing.show();
            let _ = existing.set_focus();
            true
        }
        None => {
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
                Ok(_) => true,
                Err(e) => {
                    return json!({ "ok": false, "error": format!("ログインウィンドウ作成失敗: {}", e) })
                }
            }
        }
    };
    if spawned {
        spawn_login_watcher(app, Arc::clone(state.inner()));
    }
    json!({ "ok": true })
}

/// Extracts login cookies from the login window. Threading requirements
/// differ per webview backend, so the command stays `async` and dispatches
/// per platform:
/// - Linux (WebKitGTK): wry pumps `gtk::main_iteration()` from the calling
///   thread, so the read must run on the MAIN thread.
/// - Windows (WebView2) / macOS: the read waits for an async cookie-manager
///   callback that needs the message loop, so it must NOT block the main
///   thread (running it there deadlocks). The async worker is correct.
#[tauri::command(async)]
pub fn auth_sync_login_window(app: AppHandle, state: State<'_, Arc<TauriAppState>>) -> Value {
    let state_arc = Arc::clone(state.inner());
    match sync_login_window_cookies(&app, &state_arc) {
        Ok(status) => {
            let _ = app.emit_to("main", "auth-ready", true);
            json!({ "ok": true, "status": status })
        }
        Err((e, diag)) => json!({ "ok": false, "error": e, "diagnostic": diag }),
    }
}

/// Reads cookies from the `ytm-login` webview window. On Linux (WebKitGTK),
/// wry pumps `gtk::main_iteration()` from the calling thread, so ONLY the
/// cookie read is dispatched to the main thread; network verification stays
/// on the caller's background thread so the UI never freezes.
fn read_login_cookies_cross_thread(app: &AppHandle) -> Result<CookieJar, (String, Value)> {
    #[cfg(target_os = "linux")]
    {
        let app2 = app.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let dispatched = app.run_on_main_thread(move || {
            let res = match app2.get_webview_window("ytm-login") {
                Some(win) => Ok(collect_login_cookies(&win)),
                None => Err((
                    "ログインウィンドウが開いていません".to_string(),
                    Value::Null,
                )),
            };
            let _ = tx.send(res);
        });
        match dispatched {
            Ok(()) => rx
                .recv_timeout(std::time::Duration::from_secs(15))
                .unwrap_or_else(|e| Err((format!("Cookie 読み取りタイムアウト: {}", e), Value::Null))),
            Err(e) => Err((
                format!("メインスレッドへのディスパッチ失敗: {}", e),
                Value::Null,
            )),
        }
    }
    #[cfg(not(target_os = "linux"))]
    {
        match app.get_webview_window("ytm-login") {
            Some(win) => Ok(collect_login_cookies(&win)),
            None => Err((
                "ログインウィンドウが開いていません".to_string(),
                Value::Null,
            )),
        }
    }
}

fn sync_login_window_cookies(
    app: &AppHandle,
    state: &TauriAppState,
) -> Result<AuthStatusResponse, (String, Value)> {
    let _apply_guard = state.login_apply_lock.lock().unwrap();
    collect_and_apply_login_cookies(app, state)
}

/// Reads the login window's cookies: the per-URI lookup first, then (for
/// WebView2 quirks) the whole store filtered to YouTube/Google domains.
fn collect_login_cookies(win: &tauri::WebviewWindow) -> CookieJar {
    let mut cookies = Vec::new();
    let mut seen: std::collections::HashSet<(String, String, String)> =
        std::collections::HashSet::new();
    let push_cookie =
        |c: tauri::webview::cookie::Cookie<'static>,
         cookies: &mut Vec<NetscapeCookie>,
         seen: &mut std::collections::HashSet<(String, String, String)>| {
            let key = (
                c.name().to_string(),
                c.domain().unwrap_or_default().to_string(),
                c.path().unwrap_or_default().to_string(),
            );
            if !seen.insert(key) {
                return;
            }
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
                domain: c.domain().unwrap_or(".youtube.com").to_string(),
                http_only: c.http_only().unwrap_or(false),
                path: c.path().unwrap_or("/").to_string(),
                secure: c.secure().unwrap_or(false),
                expires,
                name: c.name().to_string(),
                value: c.value().to_string(),
            });
        };
    for target in ["https://music.youtube.com/", "https://www.youtube.com/"] {
        if let Ok(url) = target.parse::<url::Url>() {
            if let Ok(list) = win.cookies_for_url(url) {
                for c in list {
                    push_cookie(c, &mut cookies, &mut seen);
                }
            }
        }
    }
    let has_sapisid = |cookies: &[NetscapeCookie]| {
        cookies.iter().any(|c| {
            c.name == "SAPISID" || c.name == "__Secure-1PAPISID" || c.name == "__Secure-3PAPISID"
        })
    };
    if !has_sapisid(&cookies) {
        if let Ok(list) = win.cookies() {
            for c in list {
                let domain = c.domain().unwrap_or_default().trim_start_matches('.').to_ascii_lowercase();
                if domain == "youtube.com" || domain.ends_with(".youtube.com") {
                    push_cookie(c, &mut cookies, &mut seen);
                }
            }
        }
    }
    CookieJar { cookies }
}

/// Applies the login window's cookies when they carry a YouTube login.
/// Errors carry a cookie-name diagnostic so a failing platform can be
/// diagnosed from the message alone.
fn collect_and_apply_login_cookies(
    app: &AppHandle,
    state: &TauriAppState,
) -> Result<AuthStatusResponse, (String, Value)> {
    let jar = read_login_cookies_cross_thread(app)?;
    let diag = jar.diagnostic();
    if !jar.is_authenticated() {
        let mut names: Vec<String> = jar.cookies.iter().map(|c| c.name.clone()).collect();
        names.sort();
        names.dedup();
        names.truncate(10);
        return Err((
            format!(
                "ログイン Cookie (SAPISID) が未検出です (検出: {}件, HttpOnly: {}件, cookies: [{}])",
                diag.total_youtube_cookies,
                diag.http_only_count,
                names.join(", ")
            ),
            json!(diag),
        ));
    }
    match apply_auth_jar(
        state,
        jar,
        AuthProvider::WebViewLogin,
        Some("WebViewLogin".to_string()),
    ) {
        Ok(status) => {
            if let Some(win) = app.get_webview_window("ytm-login") {
                let _ = win.close();
            }
            Ok(status)
        }
        Err(e) => Err((e, json!(diag))),
    }
}

/// Polls the login window every 2 s (up to 10 min) until YouTube login
/// cookies appear — i.e. the user finished signing in — then applies them
/// and closes the window automatically. Uses a generation counter so a fast
/// close/reopen always gets a fresh watcher, and only reads cookies on the
/// main thread (Linux) so network verification never blocks the UI.
fn spawn_login_watcher(app: AppHandle, state: Arc<TauriAppState>) {
    use std::sync::atomic::Ordering;
    let gen = state.login_watcher_gen.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        for _ in 0..300 {
            std::thread::sleep(std::time::Duration::from_secs(2));
            if state.login_watcher_gen.load(Ordering::SeqCst) != gen {
                break; // superseded by a newer login window
            }
            if app.get_webview_window("ytm-login").is_none() {
                break; // user closed the window
            }
            let Ok(jar) = read_login_cookies_cross_thread(&app) else {
                continue;
            };
            if !jar.is_authenticated() {
                continue;
            }
            if state.login_watcher_gen.load(Ordering::SeqCst) != gen
                || app.get_webview_window("ytm-login").is_none()
            {
                break;
            }
            let _apply_guard = state.login_apply_lock.lock().unwrap();
            if app.get_webview_window("ytm-login").is_none() {
                break;
            }
            match apply_auth_jar(
                &state,
                jar,
                AuthProvider::WebViewLogin,
                Some("WebViewLogin".to_string()),
            ) {
                Ok(_) => {
                    if let Some(w) = app.get_webview_window("ytm-login") {
                        let _ = w.close();
                    }
                    let _ = app.emit_to("main", "auth-ready", true);
                }
                Err(e) => {
                    eprintln!("[auth] login watcher apply failed: {}", e);
                }
            }
            break;
        }
    });
}

#[tauri::command(async)]
pub fn auth_logout(state: State<'_, Arc<TauriAppState>>) -> AuthStatusResponse {
    let _apply_guard = state
        .login_apply_lock
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    let _ = state.auth_store.clear();
    state.resolver.set_cookie_path(None);
    {
        let mut g = state.inner.lock().unwrap();
        g.auth_jar = None;
        g.auth_ytm = None;
        g.auth_meta = None;
    }
    if let Some(ref cache) = state.home_cache_store {
        cache.clear();
    }
    state.auth_status()
}
