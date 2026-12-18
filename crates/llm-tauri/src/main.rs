#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;
mod state;

use std::collections::HashSet;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use llm_api::{ApiCommand, ApiSearchFn, ApiServerController, ApiSnapshot, LastfmController, UpdateController};
use llm_audio::AudioEngine;
use llm_core::{PlaybackStatus, QueueState, Track};
use llm_storage::{AuthStore, DiskLruCache, SettingsStore, SqliteStore};
use llm_ytm::cookies::{AuthenticatedYtmClient, CookieJar};
use llm_ytm::download::DownloadManager;
use llm_ytm::sponsorblock::SponsorBlockClient;
use llm_ytm::{YtDlpResolver, YtmClient};
use state::{InnerState, TauriAppState};
use tauri::{Emitter, WebviewUrl, WebviewWindowBuilder};
use tokio::sync::mpsc;

fn main() {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Failed to create tokio runtime");
    let rt_handle = rt.handle().clone();

    let settings_store = SettingsStore::new_default().ok();
    let sqlite_store = SqliteStore::new_default().ok().map(Arc::new);
    let mut initial_settings = settings_store
        .as_ref()
        .map(|s| s.load())
        .unwrap_or_default();

    if std::env::var_os("LLM_VERIFY_LIGHTWEIGHT").is_some() {
        initial_settings.lightweight_mode = true;
    }

    let auth_store = AuthStore::new_default().unwrap_or_else(|_| {
        AuthStore::with_dir(std::env::temp_dir().join("lunar-light-music-auth"))
    });
    let auth_meta = auth_store.load_meta();
    let auth_jar = auth_store
        .load_netscape_cookies()
        .map(|raw| CookieJar::parse_netscape(&raw))
        .filter(|j| j.is_authenticated());
    let auth_ytm = auth_jar.clone().map(AuthenticatedYtmClient::new);
    let cookie_file_for_ytdlp = auth_store.materialize_temp_cookie_file().ok().flatten();

    let max_cache_bytes = initial_settings.audio_cache_max_mb.saturating_mul(1024 * 1024);
    let audio_cache = DiskLruCache::new_default(max_cache_bytes).ok().map(Arc::new);
    let ytm = YtmClient::new().expect("Failed to initialize RustyPipe client");
    let resolver = Arc::new(YtDlpResolver::with_cookies(cookie_file_for_ytdlp));
    let engine = match audio_cache {
        Some(ref cache) => AudioEngine::with_cache(rt_handle.clone(), resolver, Arc::clone(cache)),
        None => AudioEngine::new(rt_handle.clone(), resolver),
    };
    engine.set_volume(initial_settings.volume);
    engine.apply_dsp_settings(initial_settings.dsp_settings());

    let updater = UpdateController::new(env!("CARGO_PKG_VERSION").to_string());
    if initial_settings.auto_check_updates && std::env::var_os("LLM_DISABLE_UPDATE_CHECK").is_none()
    {
        updater.check_now(&rt_handle);
    }

    let app_state = Arc::new(TauriAppState {
        rt: rt_handle.clone(),
        ytm,
        engine,
        auth_store,
        settings_store,
        sqlite_store,
        audio_cache,
        updater,
        download_mgr: DownloadManager::new(),
        sponsorblock: SponsorBlockClient::new(),
        lastfm: LastfmController::new(),
        inner: Mutex::new(InnerState {
            settings: initial_settings.clone(),
            queue: QueueState::new(),
            auth_jar,
            auth_ytm,
            auth_meta,
            muted: false,
            pre_mute_vol: 0.8,
            viz_active: false,
            ab_loop: None,
            liked_ids: HashSet::new(),
            sleep_deadline: None,
            sleep_track_end: false,
            mini_mode: false,
        }),
    });

    // Local Pear-compatible HTTP API (`127.0.0.1:26538`)
    let api_port = std::env::var("LLM_API_PORT")
        .ok()
        .and_then(|s| s.parse::<u16>().ok())
        .unwrap_or(initial_settings.api_port);
    let api_enabled = initial_settings.api_enabled || std::env::var_os("LLM_API_PORT").is_some();
    let api_snapshot = Arc::new(RwLock::new(ApiSnapshot::default()));
    let (api_cmd_tx, mut api_cmd_rx) = mpsc::unbounded_channel::<ApiCommand>();
    let ytm_for_api = app_state.ytm.clone();
    let search_fn: ApiSearchFn = Arc::new(move |q: String| {
        let client = ytm_for_api.clone();
        Box::pin(async move { client.search_tracks(&q).await })
    });
    let mut api_ctrl = ApiServerController::new();
    api_ctrl.sync(
        &rt_handle,
        api_enabled,
        api_port,
        &initial_settings.api_token,
        Arc::clone(&api_snapshot),
        api_cmd_tx,
        search_fn,
        Arc::new(|| {}),
    );

    let bg_state = Arc::clone(&app_state);
    let verify_login_url = std::env::var("LLM_VERIFY_LOGIN_WINDOW").ok();

    tauri::Builder::default()
        .manage(Arc::clone(&app_state))
        .invoke_handler(tauri::generate_handler![
            commands::player_toggle,
            commands::player_next,
            commands::player_prev,
            commands::player_shuffle,
            commands::player_repeat,
            commands::player_ab_loop,
            commands::player_pitch,
            commands::player_speed,
            commands::player_mute,
            commands::player_seek,
            commands::player_volume,
            commands::player_like,
            commands::player_play_video,
            commands::search_all,
            commands::search_suggestions,
            commands::get_home,
            commands::get_home_more,
            commands::open_artist,
            commands::open_album,
            commands::open_playlist,
            commands::get_lyrics,
            commands::get_library,
            commands::get_history,
            commands::stats_get,
            commands::stats_clear,
            commands::history_delete_item,
            commands::library_save_track,
            commands::playlists_mine,
            commands::playlist_create,
            commands::playlist_add_videos,
            commands::playlist_remove_videos,
            commands::playlist_add_to_library,
            commands::playlist_remove_from_library,
            commands::playlist_rename,
            commands::playlist_set_description,
            commands::playlist_delete,
            commands::get_queue,
            commands::queue_get,
            commands::queue_set,
            commands::queue_enqueue,
            commands::queue_play_next,
            commands::queue_remove_video,
            commands::queue_move_front,
            commands::queue_clear,
            commands::get_settings,
            commands::set_settings,
            commands::list_audio_outputs,
            commands::pick_download_dir,
            commands::download_current,
            commands::download_track,
            commands::viz_active,
            commands::window_mini_mode,
            commands::sleep_timer_set_minutes,
            commands::sleep_timer_set_track_end,
            commands::sleep_timer_clear,
            commands::updater_get_state,
            commands::updater_check,
            commands::updater_open_release,
            commands::lastfm_status,
            commands::lastfm_auth_start,
            commands::lastfm_auth_complete,
            commands::lastfm_disconnect,
            commands::auth_get_status,
            commands::auth_import_browser,
            commands::auth_import_file,
            commands::auth_import_header,
            commands::auth_open_login_window,
            commands::auth_sync_login_window,
            commands::auth_logout,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();

            if let Some(target) = verify_login_url {
                let url_str = if target.starts_with("http") {
                    target
                } else {
                    "https://accounts.google.com/ServiceLogin?service=youtube&continue=https://music.youtube.com/".to_string()
                };
                if let Ok(url) = url_str.parse::<url::Url>() {
                    let profile_dir = TauriAppState::webview_profile_dir();
                    let _ = std::fs::create_dir_all(&profile_dir);
                    let _ = WebviewWindowBuilder::new(&handle, "ytm-login", WebviewUrl::External(url))
                        .title("YouTube Music ログイン")
                        .inner_size(520.0, 720.0)
                        .data_directory(profile_dir)
                        .build();
                }
            }

            // Background coordinator loop: API commands, state emission, visualizer, A-B loop, stats
            let state_arc = Arc::clone(&bg_state);
            let app_handle = handle.clone();
            let api_snap = Arc::clone(&api_snapshot);
            std::thread::spawn(move || {
                let _keep_api_ctrl = api_ctrl;
                let mut last_state_emit = Instant::now() - Duration::from_secs(1);
                let mut last_viz_emit = Instant::now() - Duration::from_secs(1);
                let mut active_track: Option<Track> = None;
                let mut accumulated_play_secs = 0.0_f64;
                let mut last_tick = Instant::now();
                let mut recorded_current = false;

                loop {
                    let now = Instant::now();
                    let dt = now.duration_since(last_tick).as_secs_f64().min(1.0);
                    last_tick = now;

                    // Drain HTTP API commands
                    while let Ok(cmd) = api_cmd_rx.try_recv() {
                        state_arc.handle_api_command(cmd);
                    }
                    if let Ok(mut w) = api_snap.write() {
                        *w = state_arc.build_api_snapshot();
                    }

                    let snap = state_arc.engine.snapshot();
                    let is_playing = snap.status == PlaybackStatus::Playing;

                    // Local SQLite listening stats (>10s threshold)
                    if let Some(ref cur) = snap.current_track {
                        if active_track.as_ref().map(|t| &t.id) != Some(&cur.id) {
                            active_track = Some(cur.clone());
                            accumulated_play_secs = 0.0;
                            recorded_current = false;
                        }
                        if is_playing {
                            accumulated_play_secs += dt;
                            if !recorded_current && accumulated_play_secs >= 10.0 {
                                recorded_current = true;
                                if let Some(ref db) = state_arc.sqlite_store {
                                    let _ = db.record_play(cur, 10);
                                }
                            } else if recorded_current && accumulated_play_secs >= 15.0 {
                                accumulated_play_secs -= 5.0;
                                if let Some(ref db) = state_arc.sqlite_store {
                                    let _ = db.record_play(cur, 5);
                                }
                            }
                        }
                    }

                    // A-B loop + Sleep timer + Ended auto-advance
                    let (ab_loop, sleep_hit, sleep_track_end, viz_want) = {
                        let mut g = state_arc.inner.lock().unwrap();
                        let sleep_hit = g.sleep_deadline.is_some_and(|d| now >= d);
                        if sleep_hit {
                            g.sleep_deadline = None;
                        }
                        let viz_want =
                            g.viz_active && g.settings.visualizer_enabled && !g.settings.lightweight_mode;
                        (g.ab_loop, sleep_hit, g.sleep_track_end, viz_want)
                    };

                    if sleep_hit {
                        state_arc.engine.set_paused(true);
                    }
                    if is_playing {
                        if let Some((a, b)) = ab_loop {
                            if snap.position_secs >= b {
                                state_arc.engine.seek(a);
                            }
                        }
                    }
                    if snap.status == PlaybackStatus::Ended {
                        if sleep_track_end {
                            let mut g = state_arc.inner.lock().unwrap();
                            g.sleep_track_end = false;
                        } else {
                            let next_t = {
                                let mut g = state_arc.inner.lock().unwrap();
                                g.queue.advance_next().cloned()
                            };
                            if let Some(t) = next_t {
                                state_arc.play_track(t);
                            }
                        }
                    }

                    // Emit player-state (100ms playing / 250ms idle)
                    let state_interval = if is_playing {
                        Duration::from_millis(100)
                    } else {
                        Duration::from_millis(250)
                    };
                    if last_state_emit.elapsed() >= state_interval {
                        last_state_emit = Instant::now();
                        let payload = state_arc.build_player_state_json();
                        let _ = app_handle.emit_to("main", "player-state", payload);
                    }

                    // Emit visualizer-levels (~15fps when active)
                    if is_playing && viz_want && last_viz_emit.elapsed() >= Duration::from_millis(66) {
                        last_viz_emit = Instant::now();
                        if let Some((bands, _peak)) = state_arc.engine.poll_viz_bands() {
                            let _ = app_handle.emit_to("main", "visualizer-levels", bands.to_vec());
                        }
                    }

                    std::thread::sleep(Duration::from_millis(33));
                }
            });

            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
