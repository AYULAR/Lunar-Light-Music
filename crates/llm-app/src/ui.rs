use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use egui::{
    Align, Color32, CornerRadius, Frame, Key, Layout, Margin, Pos2, Rect, RichText, ScrollArea,
    Sense, Stroke, StrokeKind, TextEdit, TextureHandle, Vec2,
};
use llm_api::{
    ApiCommand, ApiSearchFn, ApiServerController, ApiSnapshot, DiscordRpcClient, LastfmController,
    UpdateController, UpdateStatus,
};
use llm_audio::{compute_effective_crossfade_sec, should_trigger_crossfade, AudioEngine};
use llm_core::{
    assign_key_binding, display_key_label, effective_key_bindings, format_duration,
    is_valid_video_id, reset_key_binding, AlbumDetail, AppSettings, ArtistDetail, DownloadState,
    ListeningStats, PlaybackSnapshot, PlaybackStatus, PlaylistDetail, QueueState, RepeatMode,
    SearchFilter, StatsRange, ThemeMode, Track, VizColorMode, VizStyle, KEY_ACTION_DEFS,
};
use llm_storage::{DiskLruCache, ImageDiskCache, SettingsStore, SqliteStore};
use llm_ytm::cookies::{
    default_cookie_path, import_cookies_from_browser, import_cookies_from_file,
    AuthenticatedYtmClient, CookieJar, YtmHistorySyncer,
};
use llm_ytm::download::{default_download_dir, DownloadManager};
use llm_ytm::sponsorblock::{SponsorBlockClient, ALL_CATEGORIES};
use llm_ytm::YtmClient;
use tokio::runtime::Handle;
use tokio::sync::mpsc;

use crate::artwork::ArtworkManager;
use crate::icons::{
    glass_pill_button, icon_button, paint_ab_loop_icon, paint_art_placeholder_icon,
    paint_back_icon, paint_close_icon, paint_collapse_icon, paint_download_icon, paint_eq_bars,
    paint_expand_icon, paint_forward_icon, paint_heart_icon, paint_home_icon, paint_library_icon,
    paint_lunar_brand_icon, paint_lyrics_icon, paint_moon_phase_disc, paint_music_note_icon,
    paint_next_icon, paint_pitch_icon, paint_prev_icon, paint_queue_icon, paint_repeat_icon,
    paint_search_icon, paint_settings_icon, paint_shuffle_icon, paint_sleep_icon,
    paint_slim_slider, paint_stats_icon, paint_theater_icon, paint_volume_icon,
    play_circle_button,
};
use crate::theme::{
    apply_egui_visuals, compute_lunar_phase, metrics, paint_ambient_backdrop,
    AmbientBackdropCache, ThemePalette,
};
use crate::views_explore::{
    render_album_detail_view, render_artist_detail_view, render_home_view,
    render_playlist_detail_view, render_search_view, DetailState, ExploreAction, HomeFeedState,
    SearchResultsState,
};
use crate::views_library::{render_library_view, LibraryAction, LibraryState, LibraryTab};
use crate::views_lyrics::{
    render_lyrics_panel_body, LyricsPanelAction, LyricsPanelContext, LyricsState,
};
use crate::views_stats::{render_stats_view, StatsAction};
use crate::visualizer::{VisualizerState, VIZ_PRESETS};

const SPEED_STEPS: [f32; 5] = [1.0, 1.25, 1.5, 2.0, 0.5];

#[derive(Debug, Clone, PartialEq, Eq)]
enum ActiveView {
    Home,
    Search,
    Library,
    Stats,
    Settings,
    ArtistDetail(String),
    AlbumDetail(String),
    PlaylistDetail(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SidePanelTab {
    Queue,
    Lyrics,
}

#[derive(Debug, Clone)]
struct PlaySession {
    track: Track,
    listened_secs: f64,
    last_tick: Instant,
    db_row_id: Option<i64>,
    last_flushed_secs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlayerViewMode {
    Browse,
    Expanded,
    Theater,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum AbLoopState {
    Off,
    SettingA(f64),
    Active(f64, f64),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum SleepTimer {
    Off,
    Deadline(Instant),
    EndOfTrack,
}

pub struct LunarApp {
    rt: Handle,
    ytm: YtmClient,
    engine: AudioEngine,
    audio_cache: Option<Arc<DiskLruCache>>,
    settings_store: Option<SettingsStore>,
    sqlite_store: Option<Arc<SqliteStore>>,
    settings: AppSettings,
    artwork: ArtworkManager,
    bg_cache: AmbientBackdropCache,
    viz_state: VisualizerState,
    active_view: ActiveView,
    nav_back: Vec<ActiveView>,
    nav_forward: Vec<ActiveView>,
    view_mode: PlayerViewMode,
    fullscreen: bool,
    queue: QueueState,
    side_panel: Option<SidePanelTab>,
    drag_queue_idx: Option<usize>,
    last_prefetched_id: Option<String>,
    last_art_track_id: Option<String>,
    ab_loop: AbLoopState,
    sleep_timer: SleepTimer,
    crossfade_triggered: bool,
    show_pitch_modal: bool,
    show_sleep_modal: bool,
    show_shortcuts_modal: bool,
    show_key_settings_modal: bool,
    capturing_key_action: Option<String>,
    key_settings_status: String,
    updater: UpdateController,
    update_banner_dismissed: bool,
    focus_search_next_frame: bool,
    query: String,
    search_filter: SearchFilter,
    search_results: Arc<Mutex<SearchResultsState>>,
    search_seq: Arc<AtomicU64>,
    home_feed: Arc<Mutex<HomeFeedState>>,
    home_loaded: bool,
    artist_detail: Arc<Mutex<DetailState<ArtistDetail>>>,
    album_detail: Arc<Mutex<DetailState<AlbumDetail>>>,
    playlist_detail: Arc<Mutex<DetailState<PlaylistDetail>>>,
    lyrics_state: Arc<Mutex<LyricsState>>,
    lyrics_track_id: Option<String>,
    lyrics_offset_ms: i64,
    lyrics_last_active_idx: Option<usize>,
    lyrics_manual_scroll_at: Option<Instant>,
    lyrics_force_scroll: bool,
    stats_range: StatsRange,
    stats_data: Option<ListeningStats>,
    stats_confirm_clear: bool,
    avatars_resolving: bool,
    stats_dirty: Arc<AtomicBool>,
    play_session: Option<PlaySession>,
    verify_query: Option<String>,
    verify_phase2: bool,
    verify_phase2_triggered: bool,
    verify_phase2_reported: bool,
    verify_phase3: bool,
    verify_theater: bool,
    verify_phase3_triggered: bool,
    verify_phase3_reported: bool,
    verify_phase4_view: Option<String>,
    verify_phase4_triggered: bool,
    verify_api_port: Option<u16>,
    verify_api_token: Option<String>,
    seek_drag_secs: Option<f64>,
    fonts_configured: bool,
    last_visuals_sig: Option<(ThemeMode, bool, Color32)>,
    brand_icon_tex: Option<TextureHandle>,
    api_controller: ApiServerController,
    api_snapshot: Arc<RwLock<ApiSnapshot>>,
    api_cmd_tx: mpsc::UnboundedSender<ApiCommand>,
    api_cmd_rx: mpsc::UnboundedReceiver<ApiCommand>,
    api_port_input: String,
    discord_rpc: DiscordRpcClient,
    lastfm: LastfmController,
    lastfm_start_res: Arc<Mutex<Option<Result<String, String>>>>,
    lastfm_complete_res: Arc<Mutex<Option<Result<(String, String), String>>>>,
    sponsorblock: SponsorBlockClient,
    download_mgr: DownloadManager,
    last_dl_notified: Option<String>,
    cookie_jar: Option<CookieJar>,
    auth_ytm: Option<AuthenticatedYtmClient>,
    ytm_history: YtmHistorySyncer,
    cookie_import_res: Arc<Mutex<Option<Result<CookieJar, String>>>>,
    library_tab: LibraryTab,
    library_state: Arc<Mutex<LibraryState>>,
    library_loaded: bool,
    liked_ids: HashSet<String>,
    toast: Option<(String, Instant)>,
}

impl LunarApp {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        rt: Handle,
        ytm: YtmClient,
        engine: AudioEngine,
        audio_cache: Option<Arc<DiskLruCache>>,
        image_cache: Arc<ImageDiskCache>,
        settings_store: Option<SettingsStore>,
        sqlite_store: Option<Arc<SqliteStore>>,
        settings: AppSettings,
    ) -> Self {
        let verify_query = std::env::var("LLM_VERIFY_QUERY")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let verify_phase2 = std::env::var("LLM_VERIFY_PHASE2").ok().as_deref() == Some("1");
        let verify_phase3 = std::env::var("LLM_VERIFY_PHASE3").ok().as_deref() == Some("1");
        let verify_theater = std::env::var("LLM_VERIFY_THEATER").ok().as_deref() == Some("1");
        let verify_phase4_view = std::env::var("LLM_VERIFY_VIEW")
            .ok()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());
        let verify_api_port = std::env::var("LLM_VERIFY_API_PORT")
            .ok()
            .and_then(|s| s.trim().parse::<u16>().ok())
            .filter(|&p| p >= 1024);
        let verify_api_token = std::env::var("LLM_VERIFY_API_TOKEN")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let artwork = ArtworkManager::new(rt.clone(), image_cache);
        let initial_view = if verify_query.is_some() {
            ActiveView::Search
        } else {
            match verify_phase4_view.as_deref() {
                Some("library") => ActiveView::Library,
                Some("settings") => ActiveView::Settings,
                Some("stats") => ActiveView::Stats,
                _ => ActiveView::Home,
            }
        };
        let (api_cmd_tx, api_cmd_rx) = mpsc::unbounded_channel();
        let discord_rpc = DiscordRpcClient::new(&rt);
        let cookie_jar = CookieJar::load_from_file(&default_cookie_path())
            .ok()
            .filter(|j| j.is_authenticated());
        let auth_ytm = cookie_jar.clone().map(AuthenticatedYtmClient::new);
        let initial_lib_state = if auth_ytm.is_some() {
            LibraryState::Loading
        } else {
            LibraryState::Unauthenticated
        };
        let mut settings = settings;
        if std::env::var("LLM_VERIFY_LIGHTWEIGHT").ok().as_deref() == Some("1") {
            settings.lightweight_mode = true;
        }
        let show_shortcuts_modal = verify_phase4_view.as_deref() == Some("shortcuts");
        let show_key_settings_modal = verify_phase4_view.as_deref() == Some("keysettings");
        let updater = UpdateController::new(env!("CARGO_PKG_VERSION").to_string());
        if settings.auto_check_updates && std::env::var_os("LLM_DISABLE_UPDATE_CHECK").is_none() {
            updater.check_now(&rt);
        }
        let api_port_input = settings.api_port.to_string();
        Self {
            rt,
            ytm,
            engine,
            audio_cache,
            settings_store,
            sqlite_store,
            settings,
            artwork,
            bg_cache: AmbientBackdropCache::default(),
            viz_state: VisualizerState::default(),
            active_view: initial_view,
            nav_back: Vec::new(),
            nav_forward: Vec::new(),
            view_mode: PlayerViewMode::Browse,
            fullscreen: false,
            queue: QueueState::new(),
            side_panel: None,
            drag_queue_idx: None,
            last_prefetched_id: None,
            last_art_track_id: None,
            ab_loop: AbLoopState::Off,
            sleep_timer: SleepTimer::Off,
            crossfade_triggered: false,
            show_pitch_modal: false,
            show_sleep_modal: false,
            show_shortcuts_modal,
            show_key_settings_modal,
            capturing_key_action: None,
            key_settings_status: "「変更」を押してキーを押すと、そのキーに割り当てます。".to_string(),
            updater,
            update_banner_dismissed: false,
            focus_search_next_frame: false,
            query: String::new(),
            search_filter: SearchFilter::All,
            search_results: Arc::new(Mutex::new(SearchResultsState::Idle)),
            search_seq: Arc::new(AtomicU64::new(0)),
            home_feed: Arc::new(Mutex::new(HomeFeedState::Loading)),
            home_loaded: false,
            artist_detail: Arc::new(Mutex::new(DetailState::Loading)),
            album_detail: Arc::new(Mutex::new(DetailState::Loading)),
            playlist_detail: Arc::new(Mutex::new(DetailState::Loading)),
            lyrics_state: Arc::new(Mutex::new(LyricsState::Idle)),
            lyrics_track_id: None,
            lyrics_offset_ms: 0,
            lyrics_last_active_idx: None,
            lyrics_manual_scroll_at: None,
            lyrics_force_scroll: false,
            stats_range: StatsRange::Days30,
            stats_data: None,
            stats_confirm_clear: false,
            avatars_resolving: false,
            stats_dirty: Arc::new(AtomicBool::new(false)),
            play_session: None,
            verify_query,
            verify_phase2,
            verify_phase2_triggered: false,
            verify_phase2_reported: false,
            verify_phase3,
            verify_theater,
            verify_phase3_triggered: false,
            verify_phase3_reported: false,
            verify_phase4_view,
            verify_phase4_triggered: false,
            verify_api_port,
            verify_api_token,
            seek_drag_secs: None,
            fonts_configured: false,
            last_visuals_sig: None,
            brand_icon_tex: None,
            api_controller: ApiServerController::new(),
            api_snapshot: Arc::new(RwLock::new(ApiSnapshot::default())),
            api_cmd_tx,
            api_cmd_rx,
            api_port_input,
            discord_rpc,
            lastfm: LastfmController::new(),
            lastfm_start_res: Arc::new(Mutex::new(None)),
            lastfm_complete_res: Arc::new(Mutex::new(None)),
            sponsorblock: SponsorBlockClient::new(),
            download_mgr: DownloadManager::new(),
            last_dl_notified: None,
            cookie_jar,
            auth_ytm,
            ytm_history: YtmHistorySyncer::new(),
            cookie_import_res: Arc::new(Mutex::new(None)),
            library_tab: LibraryTab::Liked,
            library_state: Arc::new(Mutex::new(initial_lib_state)),
            library_loaded: false,
            liked_ids: HashSet::new(),
            toast: None,
        }
    }

    fn ensure_brand_icon(&mut self, ctx: &egui::Context) -> Option<&TextureHandle> {
        if self.brand_icon_tex.is_none() {
            const ICON_BYTES: &[u8] = include_bytes!("../assets/icon.png");
            if let Ok(img) = image::load_from_memory(ICON_BYTES) {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let color_img = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                self.brand_icon_tex = Some(ctx.load_texture(
                    "lunar_brand_icon",
                    color_img,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        self.brand_icon_tex.as_ref()
    }

    fn save_settings(&self) {
        if let Some(ref store) = self.settings_store {
            let _ = store.save(&self.settings);
        }
    }

    fn apply_dsp(&self) {
        self.engine.apply_dsp_settings(self.settings.dsp_settings());
    }

    fn clear_ab_loop(&mut self) {
        if self.ab_loop != AbLoopState::Off {
            self.ab_loop = AbLoopState::Off;
            self.engine.set_ab_loop(None);
        }
    }

    fn on_ab_loop_clicked(&mut self, pos_secs: f64) {
        match self.ab_loop {
            AbLoopState::Off => {
                self.ab_loop = AbLoopState::SettingA(pos_secs);
            }
            AbLoopState::SettingA(a) => {
                if pos_secs <= a + 2.0 {
                    self.clear_ab_loop();
                } else {
                    self.ab_loop = AbLoopState::Active(a, pos_secs);
                    self.engine.set_ab_loop(Some((a, pos_secs)));
                }
            }
            AbLoopState::Active(_, _) => {
                self.clear_ab_loop();
            }
        }
    }

    fn seek_and_check_ab(&mut self, target_secs: f64) {
        if let AbLoopState::Active(a, b) = self.ab_loop {
            if target_secs < a || target_secs > b {
                self.clear_ab_loop();
            }
        }
        self.crossfade_triggered = false;
        self.engine.seek(target_secs);
    }

    fn cycle_playback_speed(&mut self) {
        let cur = self.settings.playback_speed;
        let idx = SPEED_STEPS
            .iter()
            .position(|&s| (s - cur).abs() < 0.05)
            .unwrap_or(0);
        let next = SPEED_STEPS[(idx + 1) % SPEED_STEPS.len()];
        self.settings.playback_speed = next;
        self.apply_dsp();
        self.save_settings();
    }

    fn navigate_to(&mut self, next: ActiveView) {
        if self.active_view != next {
            let prev = std::mem::replace(&mut self.active_view, next.clone());
            self.nav_back.push(prev);
            self.nav_forward.clear();
        }
        self.view_mode = PlayerViewMode::Browse;
        if self.active_view == ActiveView::Stats {
            self.refresh_stats(None);
        }
    }

    fn go_back(&mut self, ctx: &egui::Context) {
        if let Some(prev) = self.nav_back.pop() {
            let cur = std::mem::replace(&mut self.active_view, prev.clone());
            self.nav_forward.push(cur);
            self.view_mode = PlayerViewMode::Browse;
            self.on_view_activated(ctx);
        }
    }

    fn go_forward(&mut self, ctx: &egui::Context) {
        if let Some(next) = self.nav_forward.pop() {
            let cur = std::mem::replace(&mut self.active_view, next.clone());
            self.nav_back.push(cur);
            self.view_mode = PlayerViewMode::Browse;
            self.on_view_activated(ctx);
        }
    }

    fn on_view_activated(&mut self, ctx: &egui::Context) {
        match self.active_view.clone() {
            ActiveView::Stats => self.refresh_stats(Some(ctx)),
            ActiveView::ArtistDetail(id) => self.load_artist_detail(id, ctx),
            ActiveView::AlbumDetail(id) => self.load_album_detail(id, ctx),
            ActiveView::PlaylistDetail(id) => self.load_playlist_detail(id, ctx),
            ActiveView::Home if !self.home_loaded => self.trigger_home_feed(ctx),
            _ => {}
        }
    }

    fn trigger_home_feed(&mut self, ctx: &egui::Context) {
        self.home_loaded = true;
        *self.home_feed.lock().unwrap() = HomeFeedState::Loading;
        let ytm = self.ytm.clone();
        let state_arc = Arc::clone(&self.home_feed);
        let ctx_clone = ctx.clone();
        let sqlite = self.sqlite_store.clone();
        self.rt.spawn(async move {
            let res = ytm.fetch_home_feed().await;
            if let Ok(ref feed) = res {
                if let Some(ref db) = sqlite {
                    for ar in &feed.top_artists {
                        if let Some(ref url) = ar.avatar_url {
                            let _ = db.put_artist_avatar(&ar.name, Some(&ar.id), url);
                        }
                    }
                }
            }
            *state_arc.lock().unwrap() = match res {
                Ok(feed) => HomeFeedState::Loaded(feed),
                Err(e) => HomeFeedState::Error(e),
            };
            ctx_clone.request_repaint();
        });
    }

    fn load_artist_detail(&mut self, artist_id: String, ctx: &egui::Context) {
        *self.artist_detail.lock().unwrap() = DetailState::Loading;
        let ytm = self.ytm.clone();
        let state_arc = Arc::clone(&self.artist_detail);
        let ctx_clone = ctx.clone();
        let sqlite = self.sqlite_store.clone();
        self.rt.spawn(async move {
            let res = ytm.fetch_artist_detail(&artist_id).await;
            if let Ok(ref detail) = res {
                if let (Some(ref db), Some(ref url)) = (&sqlite, &detail.header_image_url) {
                    let _ = db.put_artist_avatar(&detail.name, Some(&detail.id), url);
                }
            }
            *state_arc.lock().unwrap() = match res {
                Ok(d) => DetailState::Loaded(d),
                Err(e) => DetailState::Error(e),
            };
            ctx_clone.request_repaint();
        });
    }

    fn load_album_detail(&mut self, album_id: String, ctx: &egui::Context) {
        *self.album_detail.lock().unwrap() = DetailState::Loading;
        let ytm = self.ytm.clone();
        let state_arc = Arc::clone(&self.album_detail);
        let ctx_clone = ctx.clone();
        self.rt.spawn(async move {
            let res = ytm.fetch_album_detail(&album_id).await;
            *state_arc.lock().unwrap() = match res {
                Ok(d) => DetailState::Loaded(d),
                Err(e) => DetailState::Error(e),
            };
            ctx_clone.request_repaint();
        });
    }

    fn load_playlist_detail(&mut self, playlist_id: String, ctx: &egui::Context) {
        *self.playlist_detail.lock().unwrap() = DetailState::Loading;
        let ytm = self.ytm.clone();
        let state_arc = Arc::clone(&self.playlist_detail);
        let ctx_clone = ctx.clone();
        self.rt.spawn(async move {
            let res = ytm.fetch_playlist_detail(&playlist_id).await;
            *state_arc.lock().unwrap() = match res {
                Ok(d) => DetailState::Loaded(d),
                Err(e) => DetailState::Error(e),
            };
            ctx_clone.request_repaint();
        });
    }

    fn trigger_search(&mut self, ctx: &egui::Context) {
        let query = self.query.trim().to_string();
        if query.is_empty() {
            return;
        }
        self.navigate_to(ActiveView::Search);
        let filter = self.search_filter;
        let seq = self.search_seq.fetch_add(1, Ordering::SeqCst) + 1;
        *self.search_results.lock().unwrap() = SearchResultsState::Loading;
        let ytm = self.ytm.clone();
        let state_arc = Arc::clone(&self.search_results);
        let seq_arc = Arc::clone(&self.search_seq);
        let ctx_clone = ctx.clone();
        let verify_mode = std::env::var_os("LLM_VERIFY_QUERY").is_some();

        self.rt.spawn(async move {
            let res = ytm.search_filtered(&query, filter).await;
            if verify_mode {
                match &res {
                    Ok(sr) => {
                        let count = sr.items.len() + usize::from(sr.top_result.is_some());
                        eprintln!("[verify] search_ok count={} filter={:?}", count, sr.filter);
                    }
                    Err(e) => {
                        eprintln!("[verify] search_err {}", e);
                    }
                }
            }
            if seq_arc.load(Ordering::SeqCst) == seq {
                let mut st = state_arc.lock().unwrap();
                *st = match res {
                    Ok(sr) => SearchResultsState::Loaded(sr),
                    Err(e) => SearchResultsState::Error(e),
                };
            }
            ctx_clone.request_repaint();
        });
    }

    fn fetch_lyrics_for_track(&mut self, track: &Track, ctx: &egui::Context, force_refresh: bool) {
        let vid = track.id.clone();
        self.lyrics_track_id = Some(vid.clone());
        self.lyrics_last_active_idx = None;
        self.lyrics_manual_scroll_at = None;
        self.lyrics_force_scroll = true;
        self.lyrics_offset_ms = self
            .sqlite_store
            .as_ref()
            .map(|db| db.get_lyrics_offset_ms(&vid))
            .unwrap_or(0);

        if !force_refresh {
            if let Some(ref db) = self.sqlite_store {
                if let Some(cached) = db.get_cached_lyrics(&vid) {
                    *self.lyrics_state.lock().unwrap() = LyricsState::Loaded(cached);
                    return;
                }
            }
        }

        *self.lyrics_state.lock().unwrap() = LyricsState::Loading;
        let title = track.title.clone();
        let artist = track.artists.first().cloned().unwrap_or_default();
        let duration = track.duration_secs;
        let ytm = self.ytm.clone();
        let sqlite = self.sqlite_store.clone();
        let state_arc = Arc::clone(&self.lyrics_state);
        let ctx_clone = ctx.clone();

        self.rt.spawn(async move {
            let res = ytm.fetch_lyrics(&vid, &title, &artist, duration).await;
            if let Ok(ref data) = res {
                if (!data.synced.is_empty() || !data.plain.is_empty()) && sqlite.is_some() {
                    let _ = sqlite.as_ref().unwrap().put_cached_lyrics(&vid, data);
                }
            }
            *state_arc.lock().unwrap() = match res {
                Ok(data) => LyricsState::Loaded(data),
                Err(e) => LyricsState::Error(e),
            };
            ctx_clone.request_repaint();
        });
    }

    fn toggle_side_panel(&mut self, tab: SidePanelTab, snap: &PlaybackSnapshot, ctx: &egui::Context) {
        if self.side_panel == Some(tab) {
            self.side_panel = None;
        } else {
            self.side_panel = Some(tab);
            if tab == SidePanelTab::Lyrics {
                if let Some(ref track) = snap.current_track {
                    if self.lyrics_track_id.as_deref() != Some(track.id.as_str()) {
                        self.fetch_lyrics_for_track(track, ctx, false);
                    }
                }
            }
        }
    }

    fn refresh_stats(&mut self, ctx: Option<&egui::Context>) {
        let Some(ref db) = self.sqlite_store else {
            return;
        };
        if let Ok(stats) = db.query_stats(self.stats_range) {
            let missing: Vec<(String, Option<String>)> = stats
                .top_artists
                .iter()
                .filter(|a| a.avatar_url.is_none())
                .map(|a| (a.artist_name.clone(), a.artist_id.clone()))
                .collect();
            self.stats_data = Some(stats);
            if !missing.is_empty() && !self.avatars_resolving {
                self.avatars_resolving = true;
                let ytm = self.ytm.clone();
                let db_arc = Arc::clone(db);
                let dirty = Arc::clone(&self.stats_dirty);
                let ctx_opt = ctx.cloned();
                self.rt.spawn(async move {
                    let mut updated = false;
                    for (name, aid) in missing {
                        if let Some((resolved_id, url)) =
                            ytm.resolve_artist_avatar(&name, aid.as_deref()).await
                        {
                            if db_arc
                                .put_artist_avatar(
                                    &name,
                                    resolved_id.as_deref().or(aid.as_deref()),
                                    &url,
                                )
                                .is_ok()
                            {
                                updated = true;
                            }
                        }
                    }
                    if updated {
                        dirty.store(true, Ordering::SeqCst);
                        if let Some(c) = ctx_opt {
                            c.request_repaint();
                        }
                    }
                });
            }
        }
    }

    fn tick_play_session(&mut self, snap: &PlaybackSnapshot) {
        let Some(ref db) = self.sqlite_store else {
            return;
        };
        let is_playing = matches!(snap.status, PlaybackStatus::Playing);
        let cur_track = snap.current_track.as_ref();

        // Check if track changed -> flush & reset session
        let track_changed = match (&self.play_session, cur_track) {
            (Some(sess), Some(tr)) => sess.track.id != tr.id,
            (Some(_), None) => true,
            _ => false,
        };
        if track_changed {
            if let Some(sess) = self.play_session.take() {
                if let Some(row_id) = sess.db_row_id {
                    let secs = sess.listened_secs.round() as u64;
                    if secs > sess.last_flushed_secs {
                        let _ = db.update_play_duration(row_id, secs);
                    }
                }
            }
        }

        if let Some(tr) = cur_track {
            let now = Instant::now();
            if self.play_session.is_none() {
                self.play_session = Some(PlaySession {
                    track: tr.clone(),
                    listened_secs: 0.0,
                    last_tick: now,
                    db_row_id: None,
                    last_flushed_secs: 0,
                });
            }
            if let Some(ref mut sess) = self.play_session {
                let dt = now.duration_since(sess.last_tick).as_secs_f64();
                sess.last_tick = now;
                if is_playing && dt < 2.0 {
                    sess.listened_secs += dt;
                }
                let secs_u64 = sess.listened_secs.floor() as u64;
                if sess.db_row_id.is_none() && secs_u64 >= 10 {
                    if let Ok(row_id) = db.record_play(&sess.track, secs_u64) {
                        sess.db_row_id = Some(row_id);
                        sess.last_flushed_secs = secs_u64;
                    }
                } else if let Some(row_id) = sess.db_row_id {
                    if secs_u64 >= sess.last_flushed_secs + 10 {
                        let _ = db.update_play_duration(row_id, secs_u64);
                        sess.last_flushed_secs = secs_u64;
                    }
                }
            }
        }
    }

    fn apply_explore_action(&mut self, action: ExploreAction, ctx: &egui::Context) {
        match action {
            ExploreAction::None => {}
            ExploreAction::PlayTrack(tr) => self.play_track_now(tr),
            ExploreAction::PlayNext(tr) => self.play_next_in_queue(tr),
            ExploreAction::AddToQueue(tr) => self.enqueue_track(tr),
            ExploreAction::PlayTrackList {
                tracks,
                start_idx,
                shuffle,
            } => {
                if let Some(first) = self
                    .queue
                    .replace_with_tracks(tracks, start_idx, shuffle)
                    .cloned()
                {
                    self.seek_drag_secs = None;
                    self.engine.play_track(first);
                    self.sync_prefetch();
                }
            }
            ExploreAction::ChangeSearchFilter(f) => {
                self.search_filter = f;
                self.trigger_search(ctx);
            }
            ExploreAction::OpenArtist(id) => {
                self.navigate_to(ActiveView::ArtistDetail(id.clone()));
                self.load_artist_detail(id, ctx);
            }
            ExploreAction::OpenAlbum(id) => {
                self.navigate_to(ActiveView::AlbumDetail(id.clone()));
                self.load_album_detail(id, ctx);
            }
            ExploreAction::OpenPlaylist(id) => {
                self.navigate_to(ActiveView::PlaylistDetail(id.clone()));
                self.load_playlist_detail(id, ctx);
            }
            ExploreAction::RetryHome => {
                self.trigger_home_feed(ctx);
            }
        }
    }

    fn play_track_now(&mut self, track: Track) {
        self.queue.play_now_preserving_next(track.clone());
        self.seek_drag_secs = None;
        self.engine.play_track(track);
        self.sync_prefetch();
    }

    fn play_next_in_queue(&mut self, track: Track) {
        self.queue.play_next(track);
        self.sync_prefetch();
    }

    fn enqueue_track(&mut self, track: Track) {
        self.queue.enqueue_end(track);
        self.sync_prefetch();
    }

    fn sync_prefetch(&mut self) {
        if let Some(next) = self.queue.peek_next() {
            let id = next.id.clone();
            if self.last_prefetched_id.as_deref() != Some(id.as_str()) {
                self.last_prefetched_id = Some(id.clone());
                self.engine.prefetch_track(id);
            }
        } else {
            self.last_prefetched_id = None;
        }
    }

    fn play_next_track(&mut self) {
        if let Some(next) = self.queue.advance_next().cloned() {
            self.seek_drag_secs = None;
            self.engine.play_track(next);
            self.sync_prefetch();
        }
    }

    fn play_prev_track(&mut self) {
        if let Some(prev) = self.queue.go_prev().cloned() {
            self.seek_drag_secs = None;
            self.engine.play_track(prev);
            self.sync_prefetch();
        }
    }
}

impl eframe::App for LunarApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.fonts_configured {
            crate::fonts::configure_japanese_fonts(ctx);
            self.fonts_configured = true;
            if !self.home_loaded {
                self.trigger_home_feed(ctx);
            }
            if let Some(q) = self.verify_query.take() {
                self.query = q;
                self.trigger_search(ctx);
            }
        }

        // Upload any completed artwork/thumbnail textures
        self.artwork.poll_uploads(ctx);

        let now_secs = ctx.input(|i| i.time);
        let is_playing_now;

        let snap = self.engine.snapshot();
        is_playing_now = matches!(snap.status, PlaybackStatus::Playing);

        // Poll lock-free FFT visualizer bands
        if self.settings.visualizer_enabled && is_playing_now {
            if let Some((bands, _bass)) = self.engine.poll_viz_bands() {
                self.viz_state.push_bands(bands, now_secs);
            }
        } else if matches!(snap.status, PlaybackStatus::Idle) {
            self.viz_state.clear();
        }

        // Sleep timer tick (deadline)
        if let SleepTimer::Deadline(deadline) = self.sleep_timer {
            if Instant::now() >= deadline {
                self.sleep_timer = SleepTimer::Off;
                self.engine.set_paused(true);
            }
        }

        // Auto-advance or sleep-at-end when current track finishes naturally
        if matches!(snap.status, PlaybackStatus::Ended) {
            if self.sleep_timer == SleepTimer::EndOfTrack {
                self.sleep_timer = SleepTimer::Off;
                self.engine.stop();
            } else if let Some(next) = self.queue.advance_next().cloned() {
                self.seek_drag_secs = None;
                self.crossfade_triggered = false;
                self.engine.play_track(next);
                self.sync_prefetch();
            } else {
                self.engine.stop();
            }
        }

        // Dual-deck equal-power crossfade trigger
        if self.sleep_timer != SleepTimer::EndOfTrack && self.queue.peek_next().is_some() {
            let ab_active = !matches!(self.ab_loop, AbLoopState::Off);
            let eff_xf = compute_effective_crossfade_sec(
                self.settings.crossfade_secs,
                snap.duration_secs,
            );
            if eff_xf > 0
                && should_trigger_crossfade(
                    self.settings.crossfade_secs,
                    snap.position_secs,
                    snap.duration_secs,
                    !is_playing_now,
                    ab_active,
                    self.crossfade_triggered,
                )
            {
                if let Some(next) = self.queue.advance_next().cloned() {
                    self.crossfade_triggered = true;
                    self.seek_drag_secs = None;
                    self.engine.crossfade_to_track(next, eff_xf);
                    self.sync_prefetch();
                }
            }
        }

        // Track listening duration for local SQLite stats
        self.tick_play_session(&snap);
        if self.stats_dirty.swap(false, Ordering::SeqCst) {
            self.avatars_resolving = false;
            self.refresh_stats(Some(ctx));
        }

        // Trigger 1-shot artwork download, dominant accent extraction & backdrop blur on track change
        let cur_id = snap.current_track.as_ref().map(|t| t.id.as_str());
        if cur_id != self.last_art_track_id.as_deref() {
            self.last_art_track_id = cur_id.map(|s| s.to_string());
            self.crossfade_triggered = false;
            self.clear_ab_loop();
            if let Some(ref track) = snap.current_track {
                self.artwork
                    .set_current_track(&track.id, track.thumbnail_url.as_deref(), ctx);
                if self.side_panel == Some(SidePanelTab::Lyrics) {
                    self.fetch_lyrics_for_track(track, ctx, false);
                } else {
                    self.lyrics_track_id = None;
                }
            }
            self.sync_prefetch();
        }

        // Phase 2 automated verification hook
        if self.verify_phase2 && !self.verify_phase2_triggered {
            let two_tracks = {
                let st = self.search_results.lock().unwrap();
                if let SearchResultsState::Loaded(ref sr) = *st {
                    let mut tracks: Vec<Track> = Vec::new();
                    if let Some(llm_core::SearchResultItem::Track(ref t)) = sr.top_result {
                        tracks.push(t.clone());
                    }
                    for item in &sr.items {
                        if let llm_core::SearchResultItem::Track(ref t) = item {
                            tracks.push(t.clone());
                        }
                    }
                    if tracks.len() >= 2 {
                        Some((tracks[0].clone(), tracks[1].clone()))
                    } else {
                        tracks.first().cloned().map(|t| (t.clone(), t))
                    }
                } else {
                    None
                }
            };
            if let Some((t1, t2)) = two_tracks {
                self.verify_phase2_triggered = true;
                self.side_panel = Some(SidePanelTab::Queue);
                self.play_track_now(t1);
                self.play_next_in_queue(t2);
                eprintln!(
                    "[verify] queue_len={} prefetch_triggered={}",
                    self.queue.items.len(),
                    self.last_prefetched_id.as_deref().unwrap_or("none")
                );
            }
        }
        if self.verify_phase2 && self.verify_phase2_triggered && !self.verify_phase2_reported {
            if matches!(snap.status, PlaybackStatus::Playing)
                && self.artwork.current_blurred_tex().is_some()
            {
                self.verify_phase2_reported = true;
                let acc = self.artwork.current_accent();
                eprintln!(
                    "[verify] playback_started=true artwork_accent=rgb({},{},{})",
                    acc.r(),
                    acc.g(),
                    acc.b()
                );
            }
        }

        // Phase 3 automated verification hook
        if self.verify_phase3 && !self.verify_phase3_triggered {
            let first_track = {
                let st = self.search_results.lock().unwrap();
                if let SearchResultsState::Loaded(ref sr) = *st {
                    sr.top_result
                        .iter()
                        .chain(sr.items.iter())
                        .find_map(|item| match item {
                            llm_core::SearchResultItem::Track(t) => Some(t.clone()),
                            _ => None,
                        })
                } else {
                    None
                }
            };
            if let Some(t1) = first_track {
                self.verify_phase3_triggered = true;
                self.settings.eq_enabled = true;
                self.settings.eq_gains_db = [4.0, 2.0, 0.0, 1.0, 2.0];
                self.settings.visualizer_enabled = true;
                self.apply_dsp();
                self.view_mode = if self.verify_theater {
                    PlayerViewMode::Theater
                } else {
                    PlayerViewMode::Expanded
                };
                self.play_track_now(t1);
            }
        }
        if self.verify_phase3 && self.verify_phase3_triggered && !self.verify_phase3_reported {
            if is_playing_now && self.viz_state.is_active() {
                self.verify_phase3_reported = true;
                eprintln!(
                    "[verify] phase3_ok mode={:?} bass={:.3} underruns={}",
                    self.view_mode,
                    self.viz_state.bass_level(),
                    snap.underrun_count
                );
            }
        }

        // Phase 4 automated verification hook
        if !self.verify_phase4_triggered {
            if let Some(ref vmode) = self.verify_phase4_view.clone() {
                match vmode.as_str() {
                    "home" => {
                        if let HomeFeedState::Loaded(ref feed) = *self.home_feed.lock().unwrap() {
                            self.verify_phase4_triggered = true;
                            eprintln!(
                                "[verify] phase4_home quick_picks={} albums={} artists={}",
                                feed.quick_picks.len(),
                                feed.new_albums.len(),
                                feed.top_artists.len()
                            );
                        }
                    }
                    "lyrics" => {
                        let first_track = {
                            let st = self.search_results.lock().unwrap();
                            if let SearchResultsState::Loaded(ref sr) = *st {
                                sr.top_result
                                    .iter()
                                    .chain(sr.items.iter())
                                    .find_map(|item| match item {
                                        llm_core::SearchResultItem::Track(t) => Some(t.clone()),
                                        _ => None,
                                    })
                            } else {
                                None
                            }
                        };
                        if let Some(t1) = first_track {
                            self.verify_phase4_triggered = true;
                            self.side_panel = Some(SidePanelTab::Lyrics);
                            self.play_track_now(t1.clone());
                            self.fetch_lyrics_for_track(&t1, ctx, false);
                        }
                    }
                    "stats" => {
                        self.verify_phase4_triggered = true;
                        self.navigate_to(ActiveView::Stats);
                        eprintln!(
                            "[verify] phase4_stats plays={}",
                            self.stats_data.as_ref().map(|s| s.total_plays).unwrap_or(0)
                        );
                    }
                    "library" => {
                        self.verify_phase4_triggered = true;
                        self.navigate_to(ActiveView::Library);
                        eprintln!("[verify] phase5_library auth={}", self.auth_ytm.is_some());
                    }
                    "settings" => {
                        self.verify_phase4_triggered = true;
                        self.navigate_to(ActiveView::Settings);
                        eprintln!("[verify] phase5_settings");
                    }
                    _ => {
                        self.verify_phase4_triggered = true;
                    }
                }
            }
        }

        // Phase 5: sync HTTP API, drain commands, tick Discord/Last.fm/SponsorBlock/YTM History
        self.process_api_commands(ctx);
        let snap = self.engine.snapshot();
        self.sync_api_and_integrations(ctx, &snap);

        // Build theme palette and apply egui visuals when mode/lightweight/accent changes
        let accent = self.artwork.current_accent();
        let palette =
            ThemePalette::from_mode(self.settings.theme, self.settings.lightweight_mode, accent);
        let sig = (self.settings.theme, self.settings.lightweight_mode, accent);
        if self.last_visuals_sig != Some(sig) {
            apply_egui_visuals(ctx, &palette);
            self.last_visuals_sig = Some(sig);
        }

        // Paint moonlit ambient backdrop onto LayerId::background() BEFORE panels render
        paint_ambient_backdrop(
            ctx,
            &palette,
            self.artwork.current_blurred_tex(),
            &mut self.bg_cache,
        );

        // Paint real-time FFT visualizer onto LayerId::background() BEFORE panels render
        if self.settings.visualizer_enabled && !self.settings.lightweight_mode {
            let screen = ctx.screen_rect();
            let viz_rect = match self.view_mode {
                PlayerViewMode::Theater => screen,
                PlayerViewMode::Expanded => Rect::from_min_max(
                    Pos2::new(screen.left() + 228.0, screen.top() + 48.0),
                    screen.max,
                ),
                PlayerViewMode::Browse => Rect::from_min_max(
                    Pos2::new(screen.left() + 228.0, screen.top() + 48.0),
                    Pos2::new(screen.right(), screen.bottom() - 72.0),
                ),
            };
            let opacity_scale = match self.view_mode {
                PlayerViewMode::Theater => 0.62,
                PlayerViewMode::Expanded => 0.48,
                PlayerViewMode::Browse => 0.34,
            };
            let bg_painter = ctx.layer_painter(egui::LayerId::background());
            self.viz_state.step_and_paint(
                &bg_painter,
                viz_rect,
                now_secs,
                is_playing_now,
                palette.mode == ThemeMode::Light,
                accent,
                opacity_scale,
                &self.settings,
            );
        }

        // Adaptive repaint cadence (30fps in Expanded/Theater, 15fps in Browse, 3fps in Lightweight)
        if matches!(
            snap.status,
            PlaybackStatus::Loading | PlaybackStatus::Playing
        ) {
            let interval_ms = if self.settings.lightweight_mode {
                333
            } else if self.settings.visualizer_enabled {
                if matches!(
                    self.view_mode,
                    PlayerViewMode::Expanded | PlayerViewMode::Theater
                ) {
                    33
                } else {
                    66
                }
            } else {
                250
            };
            ctx.request_repaint_after(Duration::from_millis(interval_ms));
        }

        // Global keyboard shortcuts & keybinding capture
        if let Some(action_id) = self.capturing_key_action.clone() {
            if let Some(desc) = capture_pressed_key_descriptors(ctx).into_iter().next() {
                if desc == "Escape" {
                    self.capturing_key_action = None;
                    self.key_settings_status = "キャンセルしました".to_string();
                } else {
                    assign_key_binding(&mut self.settings.key_bindings, &action_id, &desc);
                    self.save_settings();
                    self.capturing_key_action = None;
                    let action_label = KEY_ACTION_DEFS
                        .iter()
                        .find(|a| a.id == action_id)
                        .map(|a| a.label)
                        .unwrap_or(&action_id);
                    self.key_settings_status = format!(
                        "{} に {} を割り当てました",
                        action_label,
                        display_key_label(&desc)
                    );
                }
            }
        } else if !ctx.wants_keyboard_input() {
            let (ctrl_k, f11, esc) = ctx.input(|i| {
                (
                    (i.modifiers.ctrl || i.modifiers.mac_cmd) && i.key_pressed(Key::K),
                    i.key_pressed(Key::F11),
                    i.key_pressed(Key::Escape),
                )
            });
            if ctrl_k {
                self.view_mode = PlayerViewMode::Browse;
                self.focus_search_next_frame = true;
            }
            if f11 {
                self.fullscreen = !self.fullscreen;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
            }
            if esc {
                if self.show_key_settings_modal
                    || self.show_shortcuts_modal
                    || self.show_pitch_modal
                    || self.show_sleep_modal
                {
                    self.show_key_settings_modal = false;
                    self.show_shortcuts_modal = false;
                    self.show_pitch_modal = false;
                    self.show_sleep_modal = false;
                } else if self.fullscreen {
                    self.fullscreen = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                } else if self.view_mode == PlayerViewMode::Theater {
                    self.view_mode = PlayerViewMode::Expanded;
                } else if self.view_mode == PlayerViewMode::Expanded {
                    self.view_mode = PlayerViewMode::Browse;
                }
            }

            let has_mod = ctx.input(|i| i.modifiers.ctrl || i.modifiers.alt || i.modifiers.mac_cmd);
            if !has_mod && !ctrl_k && !f11 && !esc {
                let pressed = capture_pressed_key_descriptors(ctx);
                if !pressed.is_empty() {
                    let mut triggered: Vec<&'static str> = Vec::new();
                    for def in KEY_ACTION_DEFS {
                        let binds = effective_key_bindings(&self.settings.key_bindings, def.id);
                        if binds.iter().any(|b| pressed.iter().any(|p| p == b)) {
                            triggered.push(def.id);
                        }
                    }
                    for id in triggered {
                        match id {
                            "toggle" => self.engine.play_or_pause(),
                            "seekBack" => {
                                self.seek_and_check_ab((snap.position_secs - 5.0).max(0.0));
                            }
                            "seekForward" => {
                                let dur = snap.duration_secs.max(0.0);
                                self.seek_and_check_ab((snap.position_secs + 5.0).min(dur));
                            }
                            "mute" => self.engine.toggle_mute(),
                            "next" => self.play_next_track(),
                            "prev" => self.play_prev_track(),
                            "queue" => self.toggle_side_panel(SidePanelTab::Queue, &snap, ctx),
                            "expanded" => {
                                self.view_mode = if self.view_mode == PlayerViewMode::Expanded {
                                    PlayerViewMode::Browse
                                } else {
                                    PlayerViewMode::Expanded
                                };
                            }
                            "theater" => {
                                self.view_mode = if self.view_mode == PlayerViewMode::Theater {
                                    PlayerViewMode::Expanded
                                } else {
                                    PlayerViewMode::Theater
                                };
                            }
                            "abLoop" => self.on_ab_loop_clicked(snap.position_secs),
                            "share" => {
                                if let Some(ref tr) = snap.current_track {
                                    ctx.copy_text(format!(
                                        "https://music.youtube.com/watch?v={}",
                                        tr.id
                                    ));
                                    self.show_toast("リンクをコピーしました".to_string());
                                }
                            }
                            "search" => {
                                self.view_mode = PlayerViewMode::Browse;
                                self.focus_search_next_frame = true;
                            }
                            "shortcuts" => {
                                self.show_shortcuts_modal = !self.show_shortcuts_modal;
                            }
                            _ => {}
                        }
                    }
                }
            }
        }

        match self.view_mode {
            PlayerViewMode::Theater => {
                if self.side_panel.is_some() {
                    self.render_side_panel(ctx, &palette, &snap);
                }
                self.render_theater_player(ctx, &palette, &snap);
            }
            PlayerViewMode::Expanded => {
                self.render_sidebar(ctx, &palette);
                self.render_top_bar(ctx, &palette, &snap);
                if self.side_panel.is_some() {
                    self.render_side_panel(ctx, &palette, &snap);
                }
                self.render_expanded_player(ctx, &palette, &snap);
            }
            PlayerViewMode::Browse => {
                self.render_sidebar(ctx, &palette);
                self.render_player_bar(ctx, &palette, &snap);
                self.render_top_bar(ctx, &palette, &snap);
                if self.side_panel.is_some() {
                    self.render_side_panel(ctx, &palette, &snap);
                }
                self.render_main_content(ctx, &palette, &snap);
            }
        }

        if self.show_pitch_modal {
            self.render_pitch_modal(ctx, &palette);
        }
        if self.show_sleep_modal {
            self.render_sleep_modal(ctx, &palette);
        }
        if self.show_shortcuts_modal {
            self.render_shortcuts_modal(ctx, &palette);
        }
        if self.show_key_settings_modal {
            self.render_key_settings_modal(ctx, &palette);
        }

        // Non-intrusive update banner when a newer GitHub release is available
        let upd_state = self.updater.state();
        if upd_state.status == UpdateStatus::Available && !self.update_banner_dismissed {
            egui::Area::new(egui::Id::new("llm_update_banner"))
                .anchor(egui::Align2::RIGHT_TOP, egui::vec2(-20.0, 62.0))
                .show(ctx, |ui| {
                    Frame::new()
                        .fill(palette.modal_bg)
                        .stroke(Stroke::new(1.0_f32, palette.accent_with_alpha(160)))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(Margin::symmetric(14, 8))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "新バージョン v{} が利用可能です",
                                        upd_state.available_version
                                    ))
                                    .size(12.5)
                                    .color(palette.text_primary),
                                );
                                if settings_chip(ui, "Releases を開く", true, &palette).clicked() {
                                    self.updater.open_release_page();
                                }
                                if settings_chip(ui, "×", false, &palette).clicked() {
                                    self.update_banner_dismissed = true;
                                }
                            });
                        });
                });
        }

        // Floating toast notification (auto-dismiss after 3s)
        if let Some((msg, at)) = self.toast.clone() {
            if at.elapsed() < Duration::from_secs(3) {
                egui::Area::new(egui::Id::new("llm_toast"))
                    .anchor(egui::Align2::RIGHT_BOTTOM, egui::vec2(-20.0, -88.0))
                    .show(ctx, |ui| {
                        Frame::new()
                            .fill(palette.modal_bg)
                            .stroke(Stroke::new(1.0_f32, palette.accent_with_alpha(150)))
                            .corner_radius(CornerRadius::same(12))
                            .inner_margin(Margin::symmetric(14, 9))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(msg)
                                        .size(12.5)
                                        .color(palette.text_primary),
                                );
                            });
                    });
                ctx.request_repaint_after(Duration::from_millis(250));
            } else {
                self.toast = None;
            }
        }
    }
}

impl LunarApp {
    fn render_sidebar(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let brand_tex = self.ensure_brand_icon(ctx).cloned();
        let resp = egui::SidePanel::left("sidebar")
            .exact_width(metrics::SIDEBAR_WIDTH)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(p.sidebar_bg)
                    .inner_margin(Margin::symmetric(14, 18)),
            )
            .show(ctx, |ui| {
                // Brand row: official 26x26 rounded icon + "Lunar"
                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    if let Some(ref tex) = brand_tex {
                        ui.add(
                            egui::Image::new((tex.id(), Vec2::splat(26.0)))
                                .corner_radius(CornerRadius::same(7)),
                        );
                    } else {
                        let (icon_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(26.0), Sense::hover());
                        paint_lunar_brand_icon(ui.painter(), icon_rect);
                    }
                    ui.add_space(9.0);
                    ui.label(
                        RichText::new("Lunar")
                            .size(17.0)
                            .strong()
                            .color(p.text_primary),
                    );
                });
                ui.add_space(18.0);

                // Nav items (.nav-item: 44px height, 12px radius)
                if nav_item_button(
                    ui,
                    "Home",
                    self.view_mode == PlayerViewMode::Browse && self.active_view == ActiveView::Home,
                    p,
                    paint_home_icon,
                )
                .clicked()
                {
                    self.navigate_to(ActiveView::Home);
                    if !self.home_loaded {
                        self.trigger_home_feed(ctx);
                    }
                }
                ui.add_space(4.0);

                if nav_item_button(
                    ui,
                    "Search",
                    self.view_mode == PlayerViewMode::Browse && self.active_view == ActiveView::Search,
                    p,
                    paint_search_icon,
                )
                .clicked()
                {
                    self.navigate_to(ActiveView::Search);
                }
                ui.add_space(4.0);

                if nav_item_button(
                    ui,
                    "Library",
                    self.view_mode == PlayerViewMode::Browse && self.active_view == ActiveView::Library,
                    p,
                    paint_library_icon,
                )
                .clicked()
                {
                    self.navigate_to(ActiveView::Library);
                    if !self.library_loaded && self.auth_ytm.is_some() {
                        self.trigger_library_load(ctx);
                    }
                }
                ui.add_space(4.0);

                if nav_item_button(
                    ui,
                    "Stats",
                    self.view_mode == PlayerViewMode::Browse && self.active_view == ActiveView::Stats,
                    p,
                    paint_stats_icon,
                )
                .clicked()
                {
                    self.navigate_to(ActiveView::Stats);
                }
                ui.add_space(4.0);

                if nav_item_button(
                    ui,
                    "Settings",
                    self.view_mode == PlayerViewMode::Browse && self.active_view == ActiveView::Settings,
                    p,
                    paint_settings_icon,
                )
                .clicked()
                {
                    self.navigate_to(ActiveView::Settings);
                }

                // Bottom footer: Lunar phase + Unofficial client
                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new("Unofficial client")
                                .size(11.0)
                                .color(p.text_sub),
                        );
                    });
                    ui.add_space(6.0);

                    let (phase_name, illum) = compute_lunar_phase();
                    ui.horizontal(|ui| {
                        ui.add_space(10.0);
                        let (disc_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                        paint_moon_phase_disc(
                            ui.painter(),
                            disc_rect,
                            illum,
                            p.mode == ThemeMode::Light,
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!("{} · {}%", phase_name, illum))
                                .size(11.0)
                                .color(p.text_sub),
                        );
                    });
                });
            });

        // Right-edge 1px hairline border
        let r = resp.response.rect;
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("sidebar_border"),
        ))
        .line_segment(
            [Pos2::new(r.right(), r.top()), Pos2::new(r.right(), r.bottom())],
            Stroke::new(1.0_f32, p.line_hair),
        );
    }

    fn render_top_bar(&mut self, ctx: &egui::Context, p: &ThemePalette, snap: &PlaybackSnapshot) {
        let resp = egui::TopBottomPanel::top("top_bar")
            .exact_height(metrics::TOPBAR_HEIGHT)
            .frame(
                Frame::new()
                    .fill(p.topbar_bg)
                    .inner_margin(Margin::symmetric(14, 8)),
            )
            .show(ctx, |ui| {
                let mut submit_search = false;
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;

                    let can_back = !self.nav_back.is_empty();
                    let can_fwd = !self.nav_forward.is_empty();
                    ui.add_enabled_ui(can_back, |ui| {
                        if icon_button(
                            ui,
                            Vec2::splat(30.0),
                            false,
                            "戻る",
                            p,
                            paint_back_icon,
                        )
                        .clicked()
                        {
                            self.go_back(ctx);
                        }
                    });
                    ui.add_enabled_ui(can_fwd, |ui| {
                        if icon_button(
                            ui,
                            Vec2::splat(30.0),
                            false,
                            "進む",
                            p,
                            paint_forward_icon,
                        )
                        .clicked()
                        {
                            self.go_forward(ctx);
                        }
                    });
                    ui.add_space(4.0);

                    let avail = ui.available_width();
                    let input_w = (avail - 210.0)
                        .min(metrics::SEARCH_PILL_MAX_W)
                        .max(160.0);

                    let search_id = ui.make_persistent_id("top_search_input");
                    if self.focus_search_next_frame {
                        self.focus_search_next_frame = false;
                        ctx.memory_mut(|m| m.request_focus(search_id));
                    }
                    let has_focus = ctx.memory(|m| m.has_focus(search_id));
                    let pill_fill = if has_focus {
                        p.glass_input_focus_bg
                    } else {
                        p.glass_input_bg
                    };
                    let pill_stroke = if has_focus {
                        Stroke::new(1.0_f32, p.accent_with_alpha(166))
                    } else {
                        Stroke::new(1.0_f32, p.line_hair)
                    };

                    // Glass pill search input (.glass-input)
                    let pill_resp = Frame::new()
                        .fill(pill_fill)
                        .stroke(pill_stroke)
                        .corner_radius(CornerRadius::same(16))
                        .inner_margin(Margin::symmetric(12, 4))
                        .show(ui, |ui| {
                            ui.set_height(metrics::SEARCH_PILL_HEIGHT - 8.0);
                            ui.horizontal(|ui| {
                                let (icon_rect, _) =
                                    ui.allocate_exact_size(Vec2::splat(15.0), Sense::hover());
                                paint_search_icon(ui.painter(), icon_rect, p.text_sub);
                                ui.add_space(6.0);

                                let resp = ui.add_sized(
                                    Vec2::new((input_w - 28.0).max(120.0), 22.0),
                                    TextEdit::singleline(&mut self.query)
                                        .id(search_id)
                                        .frame(false)
                                        .hint_text("曲・アーティスト・アルバムを検索"),
                                );
                                if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                    submit_search = true;
                                }
                            });
                        })
                        .response;

                    let pr = pill_resp.rect;
                    ui.painter().line_segment(
                        [Pos2::new(pr.left() + 14.0, pr.top() + 1.0), Pos2::new(pr.right() - 14.0, pr.top() + 1.0)],
                        Stroke::new(1.0_f32, p.inner_highlight),
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let q_count = self.queue.items.len();
                        let q_label = if q_count > 0 {
                            format!("キュー ({})", q_count)
                        } else {
                            "キュー".to_string()
                        };
                        if glass_pill_button(
                            ui,
                            metrics::GLASS_BTN_HEIGHT,
                            self.side_panel == Some(SidePanelTab::Queue),
                            "キューを表示",
                            p,
                            Some(&q_label),
                            Some(&paint_queue_icon),
                        )
                        .clicked()
                        {
                            self.toggle_side_panel(SidePanelTab::Queue, snap, ctx);
                        }

                        if glass_pill_button(
                            ui,
                            metrics::GLASS_BTN_HEIGHT,
                            self.side_panel == Some(SidePanelTab::Lyrics),
                            "歌詞を表示",
                            p,
                            Some("歌詞"),
                            Some(&paint_lyrics_icon),
                        )
                        .clicked()
                        {
                            self.toggle_side_panel(SidePanelTab::Lyrics, snap, ctx);
                        }
                    });
                });

                if submit_search {
                    self.trigger_search(ctx);
                }
            });

        // Bottom-edge 1px hairline border
        let r = resp.response.rect;
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("topbar_border"),
        ))
        .line_segment(
            [Pos2::new(r.left(), r.bottom()), Pos2::new(r.right(), r.bottom())],
            Stroke::new(1.0_f32, p.line_hair),
        );
    }

    fn render_side_panel(&mut self, ctx: &egui::Context, p: &ThemePalette, snap: &PlaybackSnapshot) {
        let Some(active_tab) = self.side_panel else {
            return;
        };
        let panel_w = (ctx.screen_rect().width() * 0.88).min(metrics::SIDEPANEL_WIDTH);
        let snap_playing = matches!(snap.status, PlaybackStatus::Playing);
        let time_secs = ctx.input(|i| i.time);
        let resp = egui::SidePanel::right("side_panel")
            .exact_width(panel_w)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(p.sidepanel_bg)
                    .inner_margin(Margin::symmetric(16, 14)),
            )
            .show(ctx, |ui| {
                if active_tab == SidePanelTab::Lyrics {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Lyrics")
                                .size(16.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if icon_button(
                                ui,
                                Vec2::splat(30.0),
                                false,
                                "閉じる",
                                p,
                                paint_close_icon,
                            )
                            .clicked()
                            {
                                self.side_panel = None;
                            }
                        });
                    });
                    ui.add_space(10.0);

                    let track_id = snap.current_track.as_ref().map(|t| t.id.as_str());
                    let lyrics_action = {
                        let state_guard = self.lyrics_state.lock().unwrap();
                        render_lyrics_panel_body(
                            ui,
                            p,
                            LyricsPanelContext {
                                track_id,
                                pos_secs: snap.position_secs,
                                duration_secs: snap.duration_secs,
                                offset_ms: self.lyrics_offset_ms,
                                state: &state_guard,
                                last_active_idx: &mut self.lyrics_last_active_idx,
                                manual_scroll_at: &mut self.lyrics_manual_scroll_at,
                                force_scroll: &mut self.lyrics_force_scroll,
                            },
                        )
                    };

                    match lyrics_action {
                        LyricsPanelAction::None => {}
                        LyricsPanelAction::SeekTo(target) => {
                            self.seek_and_check_ab(target);
                        }
                        LyricsPanelAction::AdjustOffsetMs(delta) => {
                            self.lyrics_offset_ms =
                                (self.lyrics_offset_ms + delta).clamp(-5000, 5000);
                            if let (Some(ref db), Some(ref tr)) =
                                (&self.sqlite_store, &snap.current_track)
                            {
                                let _ = db.set_lyrics_offset_ms(&tr.id, self.lyrics_offset_ms);
                            }
                            self.lyrics_force_scroll = true;
                        }
                        LyricsPanelAction::ResetOffset => {
                            self.lyrics_offset_ms = 0;
                            if let (Some(ref db), Some(ref tr)) =
                                (&self.sqlite_store, &snap.current_track)
                            {
                                let _ = db.set_lyrics_offset_ms(&tr.id, 0);
                            }
                            self.lyrics_force_scroll = true;
                        }
                        LyricsPanelAction::Retry => {
                            if let Some(ref tr) = snap.current_track {
                                self.fetch_lyrics_for_track(tr, ctx, true);
                            }
                        }
                    }
                    return;
                }

                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("キュー ({})", self.queue.items.len()))
                            .size(16.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if icon_button(
                            ui,
                            Vec2::splat(30.0),
                            false,
                            "閉じる",
                            p,
                            paint_close_icon,
                        )
                        .clicked()
                        {
                            self.side_panel = None;
                        }
                        if glass_pill_button(
                            ui,
                            26.0,
                            false,
                            "再生待ちをクリア",
                            p,
                            Some("クリア"),
                            None,
                        )
                        .clicked()
                        {
                            self.queue.clear_upcoming();
                            self.sync_prefetch();
                        }
                    });
                });

                ui.add_space(6.0);
                ui.label(
                    RichText::new("ドラッグで並べ替え・クリックで再生")
                        .size(11.5)
                        .color(p.text_sub),
                );
                ui.add_space(10.0);

                if self.queue.items.is_empty() {
                    ui.centered_and_justified(|ui| {
                        ui.label(RichText::new("キューは空です").size(13.0).color(p.text_sub));
                    });
                    return;
                }

                let mut jump_idx: Option<usize> = None;
                let mut remove_idx: Option<usize> = None;
                let mut drop_target: Option<usize> = None;
                let pointer_pos = ui.input(|i| i.pointer.interact_pos());
                let pointer_released = ui.input(|i| i.pointer.any_released());

                let cur_idx = self.queue.current_index;
                let items_snapshot = self.queue.items.clone();

                ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    for (idx, track) in items_snapshot.iter().enumerate() {
                        let is_current = cur_idx == Some(idx);
                        let is_played = cur_idx.map(|c| idx < c).unwrap_or(false);
                        let is_being_dragged = self.drag_queue_idx == Some(idx);

                        let fill = if is_current {
                            p.accent_with_alpha(44)
                        } else if is_being_dragged {
                            p.accent_with_alpha(26)
                        } else {
                            Color32::TRANSPARENT
                        };
                        let stroke = if is_current {
                            Stroke::new(1.0_f32, p.accent_with_alpha(102))
                        } else {
                            Stroke::NONE
                        };

                        let thumb = track
                            .thumbnail_url
                            .as_deref()
                            .and_then(|u| self.artwork.thumbnail(u, ctx));

                        let title_color = if is_current {
                            p.accent
                        } else if is_played {
                            p.text_sub
                        } else {
                            p.text_primary
                        };

                        let row_resp = Frame::new()
                            .fill(fill)
                            .stroke(stroke)
                            .corner_radius(CornerRadius::same(metrics::QUEUE_ROW_RADIUS))
                            .inner_margin(Margin::symmetric(12, 9))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    if is_current {
                                        let (eq_rect, _) = ui
                                            .allocate_exact_size(Vec2::new(22.0, 14.0), Sense::hover());
                                        paint_eq_bars(
                                            ui.painter(),
                                            eq_rect,
                                            p.accent,
                                            snap_playing,
                                            time_secs,
                                        );
                                    } else {
                                        ui.allocate_ui_with_layout(
                                            Vec2::new(22.0, 14.0),
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                ui.label(
                                                    RichText::new(format!("{}", idx + 1))
                                                        .size(11.0)
                                                        .color(p.text_sub),
                                                );
                                            },
                                        );
                                    }
                                    ui.add_space(6.0);

                                    paint_thumb_box(ui, thumb.as_ref(), Vec2::splat(44.0), 12.0, p);
                                    ui.add_space(10.0);

                                    ui.vertical(|ui| {
                                        ui.set_max_width((panel_w - 170.0).max(120.0));
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&track.title)
                                                    .size(14.0)
                                                    .strong()
                                                    .color(title_color),
                                            )
                                            .truncate(),
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(track.artists_display())
                                                    .size(12.0)
                                                    .color(p.text_sub),
                                            )
                                            .truncate(),
                                        );
                                    });

                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if icon_button(
                                            ui,
                                            Vec2::splat(26.0),
                                            false,
                                            "削除",
                                            p,
                                            paint_close_icon,
                                        )
                                        .clicked()
                                        {
                                            remove_idx = Some(idx);
                                        }
                                    });
                                });
                            })
                            .response
                            .interact(Sense::click_and_drag());

                        if row_resp.hovered() && !is_current {
                            ui.painter().rect_filled(
                                row_resp.rect,
                                CornerRadius::same(metrics::QUEUE_ROW_RADIUS),
                                p.card_bg,
                            );
                        }

                        if row_resp.drag_started() {
                            self.drag_queue_idx = Some(idx);
                        }
                        if let (Some(_dragging), Some(pos)) = (self.drag_queue_idx, pointer_pos) {
                            if row_resp.rect.contains(pos) {
                                drop_target = Some(idx);
                                ui.painter().line_segment(
                                    [
                                        Pos2::new(row_resp.rect.left() + 8.0, row_resp.rect.top()),
                                        Pos2::new(row_resp.rect.right() - 8.0, row_resp.rect.top()),
                                    ],
                                    Stroke::new(2.0_f32, p.accent),
                                );
                            }
                        }
                        if row_resp.clicked() && self.drag_queue_idx.is_none() {
                            jump_idx = Some(idx);
                        }

                        ui.add_space(4.0);
                    }
                });

                if pointer_released {
                    if let (Some(from), Some(to)) = (self.drag_queue_idx.take(), drop_target) {
                        if from != to && self.queue.move_item(from, to) {
                            self.sync_prefetch();
                        }
                    } else {
                        self.drag_queue_idx = None;
                    }
                }

                if let Some(idx) = jump_idx {
                    if let Some(t) = self.queue.jump_to(idx).cloned() {
                        self.seek_drag_secs = None;
                        self.engine.play_track(t);
                        self.sync_prefetch();
                    }
                }
                if let Some(idx) = remove_idx {
                    let (removed_cur, next_track) = self.queue.remove(idx);
                    if removed_cur {
                        if let Some(t) = next_track {
                            self.seek_drag_secs = None;
                            self.engine.play_track(t);
                        } else {
                            self.engine.stop();
                        }
                    }
                    self.sync_prefetch();
                }
            });

        // Left-edge 1px hairline border
        let r = resp.response.rect;
        ctx.layer_painter(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new("sidepanel_border"),
        ))
        .line_segment(
            [Pos2::new(r.left(), r.top()), Pos2::new(r.left(), r.bottom())],
            Stroke::new(1.0_f32, p.line_hair),
        );
    }

    fn render_main_content(
        &mut self,
        ctx: &egui::Context,
        p: &ThemePalette,
        snap: &PlaybackSnapshot,
    ) {
        let snap_playing = matches!(snap.status, PlaybackStatus::Playing);
        let current_track_id = snap.current_track.as_ref().map(|t| t.id.clone());
        let mut explore_action = ExploreAction::None;
        let mut stats_action = StatsAction::None;
        let mut library_action = LibraryAction::None;

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(Color32::TRANSPARENT)
                    .inner_margin(Margin::symmetric(36, 26)),
            )
            .show(ctx, |ui| match self.active_view {
                ActiveView::Settings => {
                    self.render_settings_view(ui, p);
                }
                ActiveView::Home => {
                    let st = self.home_feed.lock().unwrap();
                    explore_action = render_home_view(
                        ui,
                        ctx,
                        p,
                        &mut self.artwork,
                        &st,
                        current_track_id.as_deref(),
                        snap_playing,
                    );
                }
                ActiveView::Search => {
                    let st = self.search_results.lock().unwrap();
                    explore_action = render_search_view(
                        ui,
                        ctx,
                        p,
                        &mut self.artwork,
                        &self.query,
                        self.search_filter,
                        &st,
                        current_track_id.as_deref(),
                        snap_playing,
                    );
                }
                ActiveView::Library => {
                    let st = self.library_state.lock().unwrap();
                    library_action = render_library_view(
                        ui,
                        ctx,
                        p,
                        &mut self.artwork,
                        &st,
                        &mut self.library_tab,
                        current_track_id.as_deref(),
                    );
                }
                ActiveView::Stats => {
                    stats_action = render_stats_view(
                        ui,
                        ctx,
                        p,
                        &mut self.artwork,
                        self.stats_data.as_ref(),
                        self.stats_range,
                        &mut self.stats_confirm_clear,
                    );
                }
                ActiveView::ArtistDetail(_) => {
                    let st = self.artist_detail.lock().unwrap();
                    explore_action = render_artist_detail_view(
                        ui,
                        ctx,
                        p,
                        &mut self.artwork,
                        &st,
                        current_track_id.as_deref(),
                        snap_playing,
                    );
                }
                ActiveView::AlbumDetail(_) => {
                    let st = self.album_detail.lock().unwrap();
                    explore_action = render_album_detail_view(
                        ui,
                        ctx,
                        p,
                        &mut self.artwork,
                        &st,
                        current_track_id.as_deref(),
                        snap_playing,
                    );
                }
                ActiveView::PlaylistDetail(_) => {
                    let st = self.playlist_detail.lock().unwrap();
                    explore_action = render_playlist_detail_view(
                        ui,
                        ctx,
                        p,
                        &mut self.artwork,
                        &st,
                        current_track_id.as_deref(),
                        snap_playing,
                    );
                }
            });

        self.apply_explore_action(explore_action, ctx);

        match stats_action {
            StatsAction::None => {}
            StatsAction::ChangeRange(range) => {
                self.stats_range = range;
                self.refresh_stats(Some(ctx));
            }
            StatsAction::ClearStats => {
                if let Some(ref db) = self.sqlite_store {
                    let _ = db.clear_stats();
                    self.refresh_stats(Some(ctx));
                }
            }
            StatsAction::PlayTrack(tr) => {
                self.play_track_now(tr);
            }
            StatsAction::OpenArtist { name, artist_id } => {
                if let Some(id) = artist_id {
                    self.navigate_to(ActiveView::ArtistDetail(id.clone()));
                    self.load_artist_detail(id, ctx);
                } else {
                    self.query = name;
                    self.search_filter = SearchFilter::Artists;
                    self.trigger_search(ctx);
                }
            }
        }

        match library_action {
            LibraryAction::None => {}
            LibraryAction::OpenSettings => {
                self.navigate_to(ActiveView::Settings);
            }
            LibraryAction::Reload => {
                self.trigger_library_load(ctx);
            }
            LibraryAction::PlayTrack(tr) => {
                self.play_track_now(tr);
            }
            LibraryAction::PlayNext(tr) => {
                self.queue.play_next(tr.clone());
                self.show_toast(format!("次に再生に追加: {}", tr.title));
            }
            LibraryAction::Enqueue(tr) => {
                self.queue.enqueue_end(tr.clone());
                self.show_toast(format!("キューに追加: {}", tr.title));
            }
            LibraryAction::DownloadTrack(tr) => {
                self.start_download_for_track(&tr);
            }
            LibraryAction::OpenPlaylist(id) => {
                self.navigate_to(ActiveView::PlaylistDetail(id.clone()));
                self.load_playlist_detail(id, ctx);
            }
        }
    }

    fn render_settings_view(&mut self, ui: &mut egui::Ui, p: &ThemePalette) {
        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.label(
                RichText::new("Settings")
                    .size(22.0)
                    .strong()
                    .color(p.text_primary),
            );
            ui.add_space(16.0);

            // Appearance glass card
            Frame::new()
                .fill(p.card_bg)
                .stroke(Stroke::new(1.0_f32, p.line_hair))
                .corner_radius(CornerRadius::same(metrics::SETTINGS_CARD_RADIUS))
                .inner_margin(Margin::symmetric(18, 16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().min(600.0));
                    paint_section_title(ui, "外観 / テーマ", 15.0, p);
                    ui.add_space(10.0);

                    ui.horizontal(|ui| {
                        for (mode, label) in [
                            (ThemeMode::Dark, "ダークテーマ"),
                            (ThemeMode::Light, "ライトテーマ"),
                        ] {
                            let selected = self.settings.theme == mode;
                            if settings_chip(ui, label, selected, p).clicked() && !selected {
                                self.settings.theme = mode;
                                self.save_settings();
                            }
                        }
                    });

                    ui.add_space(12.0);

                    let lw_selected = self.settings.lightweight_mode;
                    let lw_label = if lw_selected {
                        "軽量モード: ON（ブラー・星・高頻度再描画を無効化）"
                    } else {
                        "軽量モード: OFF（月光グラス表現を有効化）"
                    };
                    if settings_chip(ui, lw_label, lw_selected, p).clicked() {
                        self.settings.lightweight_mode = !self.settings.lightweight_mode;
                        self.save_settings();
                    }
                });

            ui.add_space(14.0);

            // Audio / DSP glass card
            Frame::new()
                .fill(p.card_bg)
                .stroke(Stroke::new(1.0_f32, p.line_hair))
                .corner_radius(CornerRadius::same(metrics::SETTINGS_CARD_RADIUS))
                .inner_margin(Margin::symmetric(18, 16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().min(600.0));
                    paint_section_title(ui, "オーディオ（EQ・DSP）", 15.0, p);
                    ui.add_space(10.0);

                    let mut dsp_changed = false;

                    ui.horizontal(|ui| {
                        ui.label(RichText::new("5バンド イコライザー").size(13.0).color(p.text_primary));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let label = if self.settings.eq_enabled { "有効" } else { "無効" };
                            if settings_chip(ui, label, self.settings.eq_enabled, p).clicked() {
                                self.settings.eq_enabled = !self.settings.eq_enabled;
                                dsp_changed = true;
                            }
                        });
                    });
                    ui.add_space(8.0);

                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("プリセット").size(12.5).color(p.text_sub));
                        for (label, gains) in [
                            ("フラット", [0.0, 0.0, 0.0, 0.0, 0.0]),
                            ("低音ブースト", [6.0, 4.0, 1.0, -1.0, -2.0]),
                            ("ボーカル", [-2.0, 1.0, 4.0, 3.0, 1.0]),
                            ("高音ブースト", [-2.0, -1.0, 1.0, 4.0, 6.0]),
                        ] {
                            let active = self.settings.eq_enabled
                                && self.settings.eq_gains_db.iter().zip(gains.iter()).all(|(a, b)| (a - b).abs() < 0.2);
                            if settings_chip(ui, label, active, p).clicked() {
                                self.settings.eq_gains_db = gains;
                                self.settings.eq_enabled = true;
                                dsp_changed = true;
                            }
                        }
                    });
                    ui.add_space(8.0);

                    for (idx, freq_label) in ["60 Hz", "230 Hz", "910 Hz", "3.4 kHz", "10 kHz"].iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.allocate_ui(Vec2::new(86.0, 20.0), |ui| {
                                ui.label(RichText::new(*freq_label).size(12.5).color(p.text_sub));
                            });
                            let r = ui.add(
                                egui::Slider::new(&mut self.settings.eq_gains_db[idx], -12.0..=12.0)
                                    .step_by(1.0)
                                    .suffix(" dB")
                                    .trailing_fill(true),
                            );
                            if r.changed() {
                                dsp_changed = true;
                            }
                            if r.drag_stopped() {
                                self.save_settings();
                            }
                        });
                    }

                    ui.horizontal(|ui| {
                        ui.allocate_ui(Vec2::new(86.0, 20.0), |ui| {
                            ui.label(RichText::new("プリアンプ").size(12.5).color(p.text_sub));
                        });
                        let r = ui.add(
                            egui::Slider::new(&mut self.settings.preamp_db, -12.0..=12.0)
                                .step_by(1.0)
                                .suffix(" dB")
                                .trailing_fill(true),
                        );
                        if r.changed() {
                            dsp_changed = true;
                        }
                        if r.drag_stopped() {
                            self.save_settings();
                        }
                    });

                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        let lim_label = if self.settings.limiter_enabled { "リミッター: ON" } else { "リミッター: OFF" };
                        if settings_chip(ui, lim_label, self.settings.limiter_enabled, p).clicked() {
                            self.settings.limiter_enabled = !self.settings.limiter_enabled;
                            dsp_changed = true;
                        }
                        let norm_label = if self.settings.loudness_normalize { "音量均一化: ON" } else { "音量均一化: OFF" };
                        if settings_chip(ui, norm_label, self.settings.loudness_normalize, p).clicked() {
                            self.settings.loudness_normalize = !self.settings.loudness_normalize;
                            dsp_changed = true;
                        }
                        let sil_label = if self.settings.skip_silence { "無音スキップ: ON" } else { "無音スキップ: OFF" };
                        if settings_chip(ui, sil_label, self.settings.skip_silence, p).clicked() {
                            self.settings.skip_silence = !self.settings.skip_silence;
                            dsp_changed = true;
                        }
                    });

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.allocate_ui(Vec2::new(110.0, 20.0), |ui| {
                            ui.label(RichText::new("クロスフェード").size(12.5).color(p.text_sub));
                        });
                        let mut xf = self.settings.crossfade_secs as i32;
                        let r = ui.add(
                            egui::Slider::new(&mut xf, 0..=12)
                                .suffix(" 秒")
                                .trailing_fill(true),
                        );
                        if r.changed() {
                            self.settings.crossfade_secs = xf.clamp(0, 12) as u32;
                            self.save_settings();
                        }
                    });

                    if dsp_changed {
                        self.apply_dsp();
                        self.save_settings();
                    }
                });

            ui.add_space(14.0);

            // Visualizer glass card
            Frame::new()
                .fill(p.card_bg)
                .stroke(Stroke::new(1.0_f32, p.line_hair))
                .corner_radius(CornerRadius::same(metrics::SETTINGS_CARD_RADIUS))
                .inner_margin(Margin::symmetric(18, 16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().min(600.0));
                    ui.horizontal(|ui| {
                        paint_section_title(ui, "ビジュアライザー", 15.0, p);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let label = if self.settings.visualizer_enabled { "有効" } else { "無効" };
                            if settings_chip(ui, label, self.settings.visualizer_enabled, p).clicked() {
                                self.settings.visualizer_enabled = !self.settings.visualizer_enabled;
                                self.save_settings();
                            }
                        });
                    });
                    ui.add_space(8.0);

                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("プリセット").size(12.5).color(p.text_sub));
                        for preset in VIZ_PRESETS {
                            let active = (self.settings.viz_sensitivity - preset.sensitivity).abs() < 0.02
                                && (self.settings.viz_response - preset.response).abs() < 0.5;
                            if settings_chip(ui, preset.label, active, p).clicked() {
                                self.settings.viz_sensitivity = preset.sensitivity;
                                self.settings.viz_response = preset.response;
                                self.settings.viz_contrast = preset.contrast;
                                self.settings.viz_ceiling = preset.ceiling;
                                self.viz_state.reset_autosens();
                                self.save_settings();
                            }
                        }
                    });
                    ui.add_space(6.0);

                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("表示方式").size(12.5).color(p.text_sub));
                        for (style, label) in [(VizStyle::Bars, "バー"), (VizStyle::Wave, "波")] {
                            if settings_chip(ui, label, self.settings.viz_style == style, p).clicked() {
                                self.settings.viz_style = style;
                                self.save_settings();
                            }
                        }
                        ui.add_space(8.0);
                        ui.label(RichText::new("本数").size(12.5).color(p.text_sub));
                        for count in [64usize, 32, 16] {
                            if settings_chip(ui, &format!("{}本", count), self.settings.viz_bar_count == count, p).clicked() {
                                self.settings.viz_bar_count = count;
                                self.save_settings();
                            }
                        }
                    });
                    ui.add_space(6.0);

                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("カラー").size(12.5).color(p.text_sub));
                        for (mode, label) in [
                            (VizColorMode::Accent, "アクセント"),
                            (VizColorMode::Gaming, "ゲーミング"),
                            (VizColorMode::Custom, "カスタム"),
                        ] {
                            if settings_chip(ui, label, self.settings.viz_color_mode == mode, p).clicked() {
                                self.settings.viz_color_mode = mode;
                                self.save_settings();
                            }
                        }
                        if self.settings.viz_color_mode == VizColorMode::Custom {
                            let mut c = Color32::from_rgb(
                                self.settings.viz_custom_color[0],
                                self.settings.viz_custom_color[1],
                                self.settings.viz_custom_color[2],
                            );
                            if ui.color_edit_button_srgba(&mut c).changed() {
                                self.settings.viz_custom_color = [c.r(), c.g(), c.b()];
                                self.save_settings();
                            }
                        }
                    });
                    ui.add_space(6.0);

                    let mut viz_saved = false;
                    for (label, val, range) in [
                        ("感度", &mut self.settings.viz_sensitivity, 0.5..=2.5),
                        ("応答速度", &mut self.settings.viz_response, 0.0..=100.0),
                        ("バー高さ", &mut self.settings.viz_bar_height, 0.10..=0.45),
                        ("バー太さ", &mut self.settings.viz_bar_width, 0.30..=1.0),
                    ] {
                        ui.horizontal(|ui| {
                            ui.allocate_ui(Vec2::new(86.0, 20.0), |ui| {
                                ui.label(RichText::new(label).size(12.5).color(p.text_sub));
                            });
                            if ui.add(egui::Slider::new(val, range).trailing_fill(true)).drag_stopped() {
                                viz_saved = true;
                            }
                        });
                    }
                    if viz_saved {
                        self.save_settings();
                    }
                });

            ui.add_space(14.0);

            // Storage / Cache glass card
            if let Some(ref dc) = self.audio_cache {
                let st = dc.stats();
                let mb = st.total_bytes as f64 / (1024.0 * 1024.0);
                Frame::new()
                    .fill(p.card_bg)
                    .stroke(Stroke::new(1.0_f32, p.line_hair))
                    .corner_radius(CornerRadius::same(metrics::SETTINGS_CARD_RADIUS))
                    .inner_margin(Margin::symmetric(18, 16))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width().min(600.0));
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                paint_section_title(ui, "オーディオディスクキャッシュ", 15.0, p);
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(format!(
                                        "{} 曲キャッシュ済み / {:.1} MB（上限 {} MB）",
                                        st.entries, mb, self.settings.audio_cache_max_mb
                                    ))
                                    .size(12.5)
                                    .color(p.text_sub),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if settings_chip(ui, "キャッシュを削除", false, p).clicked() {
                                    let _ = dc.clear();
                                }
                            });
                        });
                    });
            }

            ui.add_space(14.0);

            // Phase 5: Local HTTP API (Pear-compatible)
            Frame::new()
                .fill(p.card_bg)
                .stroke(Stroke::new(1.0_f32, p.line_hair))
                .corner_radius(CornerRadius::same(metrics::SETTINGS_CARD_RADIUS))
                .inner_margin(Margin::symmetric(18, 16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().min(600.0));
                    paint_section_title(ui, "ローカル HTTP API（Pear 互換 / 127.0.0.1）", 15.0, p);
                    ui.add_space(6.0);
                    let mut api_on = self.settings.api_enabled;
                    if ui
                        .checkbox(&mut api_on, "API サーバーを有効にする（lunarctl 連携）")
                        .changed()
                    {
                        self.settings.api_enabled = api_on;
                        self.save_settings();
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("ポート").size(12.5).color(p.text_sub));
                        let te = ui.add(
                            TextEdit::singleline(&mut self.api_port_input)
                                .desired_width(84.0),
                        );
                        if te.lost_focus() {
                            if let Ok(port) = self.api_port_input.trim().parse::<u16>() {
                                let clamped = port.clamp(1024, 65535);
                                self.settings.api_port = clamped;
                                self.api_port_input = clamped.to_string();
                                self.save_settings();
                            } else {
                                self.api_port_input = self.settings.api_port.to_string();
                            }
                        }
                        ui.add_space(10.0);
                        ui.label(RichText::new("Bearer トークン").size(12.5).color(p.text_sub));
                        if ui
                            .add(
                                TextEdit::singleline(&mut self.settings.api_token)
                                    .password(true)
                                    .desired_width(180.0)
                                    .hint_text("任意（空で認証なし）"),
                            )
                            .lost_focus()
                        {
                            self.save_settings();
                        }
                    });
                    ui.add_space(4.0);
                    let bound = self.api_controller.bound_port();
                    let status_msg = if let Some(err) = self.api_controller.last_error() {
                        format!("エラー: {}", err)
                    } else if bound > 0 {
                        format!("稼働中: http://127.0.0.1:{}/api/v1", bound)
                    } else {
                        "停止中".to_string()
                    };
                    ui.label(RichText::new(status_msg).size(11.5).color(p.text_sub));
                });

            ui.add_space(14.0);

            // Phase 5: Discord Rich Presence
            Frame::new()
                .fill(p.card_bg)
                .stroke(Stroke::new(1.0_f32, p.line_hair))
                .corner_radius(CornerRadius::same(metrics::SETTINGS_CARD_RADIUS))
                .inner_margin(Margin::symmetric(18, 16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().min(600.0));
                    paint_section_title(ui, "Discord Rich Presence", 15.0, p);
                    ui.add_space(6.0);
                    if ui
                        .checkbox(
                            &mut self.settings.discord_presence,
                            "Discord のステータスに再生中の曲を表示",
                        )
                        .changed()
                    {
                        self.save_settings();
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Client ID").size(12.5).color(p.text_sub));
                        if ui
                            .add(
                                TextEdit::singleline(&mut self.settings.discord_client_id)
                                    .desired_width(190.0)
                                    .hint_text("Discord App ID (数字)"),
                            )
                            .lost_focus()
                        {
                            self.save_settings();
                        }
                        ui.add_space(10.0);
                        ui.label(
                            RichText::new(format!("状態: {}", self.discord_rpc.status_text()))
                                .size(11.5)
                                .color(p.text_sub),
                        );
                    });
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new("表示名").size(12.5).color(p.text_sub));
                        for (mode, label) in [
                            ("app", "アプリ名"),
                            ("artist", "アーティスト"),
                            ("track", "曲名"),
                        ] {
                            if settings_chip(
                                ui,
                                label,
                                self.settings.discord_status_display == mode,
                                p,
                            )
                            .clicked()
                            {
                                self.settings.discord_status_display = mode.to_string();
                                self.save_settings();
                            }
                        }
                    });
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .checkbox(&mut self.settings.discord_hide_when_paused, "停止中は非表示")
                            .changed()
                        {
                            self.save_settings();
                        }
                        if ui
                            .checkbox(&mut self.settings.discord_show_buttons, "リンクボタンを表示")
                            .changed()
                        {
                            self.save_settings();
                        }
                    });
                });

            ui.add_space(14.0);

            // Phase 5: SponsorBlock (opt-in)
            Frame::new()
                .fill(p.card_bg)
                .stroke(Stroke::new(1.0_f32, p.line_hair))
                .corner_radius(CornerRadius::same(metrics::SETTINGS_CARD_RADIUS))
                .inner_margin(Margin::symmetric(18, 16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().min(600.0));
                    paint_section_title(ui, "SponsorBlock（opt-in）", 15.0, p);
                    ui.add_space(6.0);
                    if ui
                        .checkbox(
                            &mut self.settings.sponsor_block_enabled,
                            "非音楽・スポンサー区間を自動スキップ",
                        )
                        .changed()
                    {
                        self.save_settings();
                    }
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        for cat in ALL_CATEGORIES {
                            let label = match cat {
                                "music_offtopic" => "非音楽部分",
                                "sponsor" => "スポンサー",
                                "intro" => "イントロ",
                                "outro" => "アウトロ",
                                "selfpromo" => "自己宣伝",
                                "interaction" => "チャンネル登録等",
                                _ => cat,
                            };
                            let active = self
                                .settings
                                .sponsor_block_categories
                                .iter()
                                .any(|c| c == cat);
                            if settings_chip(ui, label, active, p).clicked() {
                                if active {
                                    self.settings
                                        .sponsor_block_categories
                                        .retain(|c| c != cat);
                                } else {
                                    self.settings
                                        .sponsor_block_categories
                                        .push(cat.to_string());
                                }
                                self.save_settings();
                            }
                        }
                    });
                });

            ui.add_space(14.0);

            // Phase 5: Last.fm Scrobbler (opt-in)
            Frame::new()
                .fill(p.card_bg)
                .stroke(Stroke::new(1.0_f32, p.line_hair))
                .corner_radius(CornerRadius::same(metrics::SETTINGS_CARD_RADIUS))
                .inner_margin(Margin::symmetric(18, 16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().min(600.0));
                    paint_section_title(ui, "Last.fm Scrobbler（opt-in）", 15.0, p);
                    ui.add_space(6.0);
                    if ui
                        .checkbox(
                            &mut self.settings.lastfm_enabled,
                            "再生履歴を Last.fm へ送信（Scrobble）",
                        )
                        .changed()
                    {
                        self.save_settings();
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("API Key").size(12.5).color(p.text_sub));
                        if ui
                            .add(
                                TextEdit::singleline(&mut self.settings.lastfm_api_key)
                                    .desired_width(170.0),
                            )
                            .lost_focus()
                        {
                            self.save_settings();
                        }
                        ui.add_space(8.0);
                        ui.label(RichText::new("Secret").size(12.5).color(p.text_sub));
                        if ui
                            .add(
                                TextEdit::singleline(&mut self.settings.lastfm_api_secret)
                                    .password(true)
                                    .desired_width(170.0),
                            )
                            .lost_focus()
                        {
                            self.save_settings();
                        }
                    });
                    ui.add_space(6.0);
                    let lfm_status = self.lastfm.status();
                    ui.horizontal_wrapped(|ui| {
                        if self.settings.lastfm_session_key.is_empty() {
                            if settings_chip(ui, "認証を開始", false, p).clicked() {
                                self.lastfm.start_auth(
                                    &self.rt,
                                    self.settings.lastfm_api_key.clone(),
                                    self.settings.lastfm_api_secret.clone(),
                                    Arc::clone(&self.lastfm_start_res),
                                );
                            }
                            if settings_chip(ui, "認証を完了", lfm_status.pending_auth, p).clicked() {
                                self.lastfm.complete_auth(
                                    &self.rt,
                                    self.settings.lastfm_api_key.clone(),
                                    self.settings.lastfm_api_secret.clone(),
                                    Arc::clone(&self.lastfm_complete_res),
                                );
                            }
                        } else {
                            ui.label(
                                RichText::new(format!(
                                    "連携済み: {}",
                                    if self.settings.lastfm_username.is_empty() {
                                        "Last.fm"
                                    } else {
                                        &self.settings.lastfm_username
                                    }
                                ))
                                .size(12.5)
                                .color(p.accent),
                            );
                            if settings_chip(ui, "連携解除", false, p).clicked() {
                                self.lastfm.disconnect();
                                self.settings.lastfm_session_key.clear();
                                self.settings.lastfm_username.clear();
                                self.save_settings();
                            }
                        }
                    });
                    if let Some(ref sc) = lfm_status.last_scrobbled {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(format!("最新 Scrobble: {}", sc))
                                .size(11.5)
                                .color(p.text_sub),
                        );
                    }
                    if let Some(ref err) = lfm_status.last_error {
                        ui.add_space(4.0);
                        ui.label(RichText::new(err).size(11.5).color(p.error_text));
                    }
                });

            ui.add_space(14.0);

            // Phase 5: Download Directory
            Frame::new()
                .fill(p.card_bg)
                .stroke(Stroke::new(1.0_f32, p.line_hair))
                .corner_radius(CornerRadius::same(metrics::SETTINGS_CARD_RADIUS))
                .inner_margin(Margin::symmetric(18, 16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().min(600.0));
                    paint_section_title(ui, "楽曲ダウンロード（yt-dlp / MP3）", 15.0, p);
                    ui.add_space(6.0);
                    let default_hint = default_download_dir().to_string_lossy().to_string();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("保存先").size(12.5).color(p.text_sub));
                        if ui
                            .add(
                                TextEdit::singleline(&mut self.settings.download_dir)
                                    .desired_width(420.0)
                                    .hint_text(&default_hint),
                            )
                            .lost_focus()
                        {
                            self.save_settings();
                        }
                    });
                });

            ui.add_space(14.0);

            // Phase 5: Browser Cookie Auth & YTM History Sync
            Frame::new()
                .fill(p.card_bg)
                .stroke(Stroke::new(1.0_f32, p.line_hair))
                .corner_radius(CornerRadius::same(metrics::SETTINGS_CARD_RADIUS))
                .inner_margin(Margin::symmetric(18, 16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().min(600.0));
                    paint_section_title(
                        ui,
                        "YouTube Music アカウント（Cookie インポート）",
                        15.0,
                        p,
                    );
                    ui.add_space(4.0);
                    let auth_text = if self.auth_ytm.is_some() {
                        "状態: Cookie 認証済み（ライブラリ同期可能）"
                    } else {
                        "状態: 未ログイン（未ログインのまま再生可能）"
                    };
                    ui.label(RichText::new(auth_text).size(12.5).color(p.text_sub));
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        for browser in ["firefox", "chromium", "chrome", "brave", "edge", "vivaldi"]
                        {
                            if settings_chip(
                                ui,
                                browser,
                                self.settings.cookie_browser == browser,
                                p,
                            )
                            .clicked()
                            {
                                self.settings.cookie_browser = browser.to_string();
                                self.save_settings();
                            }
                        }
                        if settings_chip(ui, "ブラウザからインポート", false, p).clicked() {
                            let browser = if self.settings.cookie_browser.is_empty() {
                                "firefox".to_string()
                            } else {
                                self.settings.cookie_browser.clone()
                            };
                            let res_ref = Arc::clone(&self.cookie_import_res);
                            self.rt.spawn_blocking(move || {
                                let res = import_cookies_from_browser(&browser, &default_cookie_path());
                                *res_ref.lock().unwrap() = Some(res);
                            });
                            self.show_toast("ブラウザ Cookie をインポート中...".to_string());
                        }
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("cookies.txt").size(12.5).color(p.text_sub));
                        if ui
                            .add(
                                TextEdit::singleline(&mut self.settings.cookie_file_path)
                                    .desired_width(280.0)
                                    .hint_text("/path/to/cookies.txt"),
                            )
                            .lost_focus()
                        {
                            self.save_settings();
                        }
                        if settings_chip(ui, "ファイルからインポート", false, p).clicked() {
                            let src = std::path::PathBuf::from(self.settings.cookie_file_path.trim());
                            let res_ref = Arc::clone(&self.cookie_import_res);
                            self.rt.spawn_blocking(move || {
                                let res = import_cookies_from_file(&src, &default_cookie_path());
                                *res_ref.lock().unwrap() = Some(res);
                            });
                        }
                        if self.auth_ytm.is_some()
                            && settings_chip(ui, "ログアウト", false, p).clicked()
                        {
                            let _ = std::fs::remove_file(default_cookie_path());
                            self.cookie_jar = None;
                            self.auth_ytm = None;
                            self.library_loaded = false;
                            *self.library_state.lock().unwrap() = LibraryState::Unauthenticated;
                            self.show_toast("Cookie を削除しました".to_string());
                        }
                    });
                    ui.add_space(6.0);
                    if ui
                        .checkbox(
                            &mut self.settings.ytm_history_sync,
                            "YouTube Music 再生履歴をアカウントへ同期する（opt-in）",
                        )
                        .changed()
                    {
                        self.save_settings();
                    }
                });

            ui.add_space(14.0);

            // Phase 6: Keyboard Shortcuts
            Frame::new()
                .fill(p.card_bg)
                .stroke(Stroke::new(1.0_f32, p.line_hair))
                .corner_radius(CornerRadius::same(metrics::SETTINGS_CARD_RADIUS))
                .inner_margin(Margin::symmetric(18, 16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().min(600.0));
                    paint_section_title(ui, "キーボードショートカット", 15.0, p);
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| {
                        if settings_chip(ui, "一覧を表示 (?)", false, p).clicked() {
                            self.show_shortcuts_modal = true;
                        }
                        if settings_chip(ui, "キーを変更する", false, p).clicked() {
                            self.show_key_settings_modal = true;
                        }
                    });
                });

            ui.add_space(14.0);

            // Phase 6: Auto-Update Checker (GitHub Releases)
            Frame::new()
                .fill(p.card_bg)
                .stroke(Stroke::new(1.0_f32, p.line_hair))
                .corner_radius(CornerRadius::same(metrics::SETTINGS_CARD_RADIUS))
                .inner_margin(Margin::symmetric(18, 16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().min(600.0));
                    paint_section_title(ui, "アップデート", 15.0, p);
                    ui.add_space(4.0);
                    let upd = self.updater.state();
                    ui.label(
                        RichText::new(format!("現在のバージョン: v{}", upd.current_version))
                            .size(12.5)
                            .color(p.text_sub),
                    );
                    ui.add_space(6.0);
                    if ui
                        .checkbox(&mut self.settings.auto_check_updates, "更新を自動確認")
                        .changed()
                    {
                        self.save_settings();
                    }
                    ui.add_space(6.0);
                    let status_text = match upd.status {
                        UpdateStatus::Idle => "未確認".to_string(),
                        UpdateStatus::Checking => "確認中...".to_string(),
                        UpdateStatus::Available => {
                            format!("v{} が利用可能", upd.available_version)
                        }
                        UpdateStatus::NotAvailable => {
                            if upd.message.is_empty() {
                                "最新です".to_string()
                            } else {
                                upd.message.clone()
                            }
                        }
                        UpdateStatus::Error => {
                            if upd.message.is_empty() {
                                "エラー".to_string()
                            } else {
                                format!("エラー: {}", upd.message)
                            }
                        }
                    };
                    let status_color = match upd.status {
                        UpdateStatus::Available => p.accent,
                        UpdateStatus::Error => p.error_text,
                        _ => p.text_sub,
                    };
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(status_text).size(12.5).color(status_color));
                        if upd.status != UpdateStatus::Checking
                            && settings_chip(ui, "今すぐ確認", false, p).clicked()
                        {
                            self.updater.check_now(&self.rt);
                        }
                        if matches!(upd.status, UpdateStatus::Available | UpdateStatus::Error)
                            && settings_chip(ui, "GitHub Releases を開く", false, p).clicked()
                        {
                            self.updater.open_release_page();
                        }
                    });
                });
        });
    }

    fn render_player_bar(
        &mut self,
        ctx: &egui::Context,
        p: &ThemePalette,
        snap: &PlaybackSnapshot,
    ) {
        let resp = egui::TopBottomPanel::bottom("player_bar")
            .exact_height(metrics::PLAYERBAR_HEIGHT)
            .frame(
                Frame::new()
                    .fill(p.playerbar_bg)
                    .inner_margin(Margin::symmetric(18, 10)),
            )
            .show(ctx, |ui| {
                // 3-column balanced layout matching #miniPlayer
                let dur = snap.duration_secs.max(1.0);
                let display_pos = self
                    .seek_drag_secs
                    .unwrap_or(snap.position_secs)
                    .clamp(0.0, dur);

                ui.horizontal_centered(|ui| {
                    let total_w = ui.available_width();
                    let center_w = 240.0;
                    let side_w = ((total_w - center_w) * 0.5).max(160.0);

                    // Left column: artwork + title/artist + time (click to expand)
                    let left_resp = ui
                        .allocate_ui_with_layout(
                            Vec2::new(side_w, 50.0),
                            Layout::left_to_right(Align::Center),
                            |ui| {
                                let art_tex = self.artwork.current_art_tex().cloned();
                                paint_thumb_box(ui, art_tex.as_ref(), Vec2::splat(46.0), 10.0, p);
                                ui.add_space(12.0);

                                ui.vertical(|ui| {
                                    ui.set_max_width((side_w - 64.0).max(80.0));
                                    if let Some(ref track) = snap.current_track {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&track.title)
                                                    .size(14.0)
                                                    .strong()
                                                    .color(p.text_primary),
                                            )
                                            .truncate(),
                                        );
                                        let sub = match &snap.status {
                                            PlaybackStatus::Loading => "読み込み中...".to_string(),
                                            PlaybackStatus::Error(err) => format!("エラー: {}", err),
                                            _ => format!(
                                                "{}  •  {} / {}",
                                                track.artists_display(),
                                                format_duration(display_pos as u64),
                                                format_duration(snap.duration_secs as u64),
                                            ),
                                        };
                                        let sub_color =
                                            if matches!(snap.status, PlaybackStatus::Error(_)) {
                                                p.error_text
                                            } else {
                                                p.text_sub
                                            };
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(sub).size(12.0).color(sub_color),
                                            )
                                            .truncate(),
                                        );
                                    } else {
                                        ui.label(
                                            RichText::new("—")
                                                .size(14.0)
                                                .strong()
                                                .color(p.text_sub),
                                        );
                                        ui.label(
                                            RichText::new("曲を選んで再生")
                                                .size(12.0)
                                                .color(p.text_sub),
                                        );
                                    }
                                });
                            },
                        )
                        .response
                        .interact(Sense::click());
                    if left_resp.clicked() && snap.current_track.is_some() {
                        self.view_mode = PlayerViewMode::Expanded;
                    }

                    // Center column: Shuffle, Prev, 46x46 Play/Pause, Next, Repeat
                    ui.allocate_ui_with_layout(
                        Vec2::new(center_w, 50.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.add_space(4.0);
                            if icon_button(
                                ui,
                                Vec2::splat(38.0),
                                self.queue.shuffle,
                                "シャッフル",
                                p,
                                paint_shuffle_icon,
                            )
                            .clicked()
                            {
                                self.queue.shuffle = !self.queue.shuffle;
                            }

                            let has_queue = !self.queue.items.is_empty();
                            if icon_button(
                                ui,
                                Vec2::splat(38.0),
                                false,
                                "前へ",
                                p,
                                paint_prev_icon,
                            )
                            .clicked()
                                && has_queue
                            {
                                self.play_prev_track();
                            }

                            if play_circle_button(
                                ui,
                                metrics::MINI_PLAY_SIZE,
                                matches!(snap.status, PlaybackStatus::Playing),
                                snap.current_track.is_some(),
                                p,
                            )
                            .clicked()
                                && snap.current_track.is_some()
                            {
                                self.engine.play_or_pause();
                            }

                            if icon_button(
                                ui,
                                Vec2::splat(38.0),
                                false,
                                "次へ",
                                p,
                                paint_next_icon,
                            )
                            .clicked()
                                && has_queue
                            {
                                self.play_next_track();
                            }

                            let rep_active = self.queue.repeat != RepeatMode::Off;
                            let rep_one = self.queue.repeat == RepeatMode::One;
                            let rep_tip = match self.queue.repeat {
                                RepeatMode::Off => "リピート: オフ",
                                RepeatMode::All => "リピート: 全曲",
                                RepeatMode::One => "リピート: 1曲",
                            };
                            if icon_button(ui, Vec2::splat(38.0), rep_active, rep_tip, p, |pt, r, c| {
                                paint_repeat_icon(pt, r, c, rep_one);
                            })
                            .clicked()
                            {
                                self.queue.repeat = self.queue.repeat.next();
                                self.sync_prefetch();
                            }
                        },
                    );

                    // Right column: Expand, Volume slider, Mute, Queue icon
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if icon_button(
                            ui,
                            Vec2::splat(38.0),
                            false,
                            "拡大プレイヤーを開く",
                            p,
                            paint_expand_icon,
                        )
                        .clicked()
                        {
                            self.view_mode = PlayerViewMode::Expanded;
                        }

                        let mut vol = snap.volume * 100.0;
                        let vol_resp = paint_slim_slider(ui, &mut vol, 0.0..=100.0, 92.0, p);
                        if vol_resp.changed() {
                            let v = vol / 100.0;
                            self.engine.set_volume(v);
                            self.settings.volume = v;
                        }
                        if vol_resp.drag_stopped() {
                            self.save_settings();
                        }

                        let muted = snap.muted;
                        if icon_button(
                            ui,
                            Vec2::splat(36.0),
                            muted,
                            if muted { "ミュート解除" } else { "ミュート" },
                            p,
                            |pt, r, c| paint_volume_icon(pt, r, c, muted),
                        )
                        .clicked()
                        {
                            self.engine.toggle_mute();
                        }

                        if icon_button(
                            ui,
                            Vec2::splat(38.0),
                            self.side_panel == Some(SidePanelTab::Queue),
                            "キュー",
                            p,
                            paint_queue_icon,
                        )
                        .clicked()
                        {
                            self.toggle_side_panel(SidePanelTab::Queue, snap, ctx);
                        }

                        if icon_button(
                            ui,
                            Vec2::splat(38.0),
                            self.side_panel == Some(SidePanelTab::Lyrics),
                            "歌詞",
                            p,
                            paint_lyrics_icon,
                        )
                        .clicked()
                        {
                            self.toggle_side_panel(SidePanelTab::Lyrics, snap, ctx);
                        }

                        if let Some(ref tr) = snap.current_track {
                            let liked = self.liked_ids.contains(&tr.id);
                            if icon_button(
                                ui,
                                Vec2::splat(36.0),
                                liked,
                                if liked { "いいね済み" } else { "いいね" },
                                p,
                                |pt, r, c| paint_heart_icon(pt, r, c, liked),
                            )
                            .clicked()
                            {
                                self.toggle_like_for_track(&tr.id.clone());
                            }
                            let dl_active = matches!(
                                self.download_mgr.state(),
                                DownloadState::Downloading { .. }
                            );
                            if icon_button(
                                ui,
                                Vec2::splat(36.0),
                                dl_active,
                                "MP3 ダウンロード",
                                p,
                                paint_download_icon,
                            )
                            .clicked()
                            {
                                self.start_download_for_track(tr);
                            }
                        }
                    });
                });
            });

        // Top-edge 1px hairline border + interactive thin seek line (.mini-seek)
        let r = resp.response.rect;
        let dur = snap.duration_secs.max(1.0);
        egui::Area::new(egui::Id::new("mini_seek_area"))
            .order(egui::Order::Middle)
            .fixed_pos(Pos2::new(r.left(), r.top() - 3.0))
            .show(ctx, |ui| {
                let (hit_rect, seek_resp) =
                    ui.allocate_exact_size(Vec2::new(r.width(), 10.0), Sense::click_and_drag());
                let seek_hovered = seek_resp.hovered() || seek_resp.dragged();
                let line_h = if seek_hovered { 5.0 } else { 3.0 };

                let mut frac =
                    (self.seek_drag_secs.unwrap_or(snap.position_secs) / dur).clamp(0.0, 1.0);
                if seek_resp.dragged() || (seek_resp.clicked() && snap.current_track.is_some()) {
                    if let Some(pos) = seek_resp.interact_pointer_pos() {
                        frac = ((pos.x - hit_rect.left()) as f64
                            / hit_rect.width().max(1.0) as f64)
                            .clamp(0.0, 1.0);
                        let target_secs = frac * dur;
                        if seek_resp.dragged() {
                            self.seek_drag_secs = Some(target_secs);
                        } else {
                            self.seek_and_check_ab(target_secs);
                            self.seek_drag_secs = None;
                        }
                    }
                }
                if seek_resp.drag_stopped() {
                    if let Some(target_secs) = self.seek_drag_secs.take() {
                        self.seek_and_check_ab(target_secs);
                    }
                }

                let track_rect = Rect::from_min_max(
                    Pos2::new(r.left(), r.top()),
                    Pos2::new(r.right(), r.top() + line_h),
                );
                ui.painter().rect_filled(track_rect, 0.0, p.mini_seek_track);
                if snap.current_track.is_some() {
                    if let AbLoopState::Active(a, b) = self.ab_loop {
                        let af = (a / dur).clamp(0.0, 1.0) as f32;
                        let bf = (b / dur).clamp(0.0, 1.0) as f32;
                        let ab_rect = Rect::from_min_max(
                            Pos2::new(r.left() + r.width() * af, track_rect.top()),
                            Pos2::new(r.left() + r.width() * bf, track_rect.bottom()),
                        );
                        ui.painter().rect_filled(ab_rect, 0.0, p.accent_with_alpha(120));
                    }
                }
                if snap.current_track.is_some() && frac > 0.0 {
                    let head_x = r.left() + r.width() * frac as f32;
                    let fill_rect = Rect::from_min_max(
                        track_rect.left_top(),
                        Pos2::new(head_x, track_rect.bottom()),
                    );
                    ui.painter().rect_filled(fill_rect, 0.0, p.accent);
                    // Glowing tip dot (#miniSeekFill::after)
                    let cy = track_rect.center().y;
                    ui.painter()
                        .circle_filled(Pos2::new(head_x, cy), 5.5, p.accent_with_alpha(85));
                    ui.painter()
                        .circle_filled(Pos2::new(head_x, cy), 3.5, p.thumb_fill);
                }
            });
    }

    fn render_expanded_player(
        &mut self,
        ctx: &egui::Context,
        p: &ThemePalette,
        snap: &PlaybackSnapshot,
    ) {
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(Color32::TRANSPARENT)
                    .inner_margin(Margin::symmetric(44, 32)),
            )
            .show(ctx, |ui| {
                let avail = ui.available_size();
                let left_w = (avail.x * 0.42).clamp(280.0, 560.0);
                let art_side = left_w.min(avail.y - 32.0).max(200.0);

                ui.horizontal_centered(|ui| {
                    // Left column: Art stage with bass-reactive radial glow
                    ui.allocate_ui_with_layout(
                        Vec2::new(left_w, avail.y),
                        Layout::centered_and_justified(egui::Direction::TopDown),
                        |ui| {
                            self.paint_artwork_stage(ui, art_side, p);
                        },
                    );

                    ui.add_space(40.0);

                    // Right column: Status + Title/Artist/Album + Seek + Controls + Action Row
                    ui.vertical(|ui| {
                        ui.set_max_width((avail.x - left_w - 48.0).max(280.0));
                        ui.add_space(((avail.y - 360.0) * 0.42).max(12.0));

                        // .now-label row with 38x38 circular glass close button
                        ui.horizontal(|ui| {
                            let (close_rect, close_resp) =
                                ui.allocate_exact_size(Vec2::splat(38.0), Sense::click());
                            let close_bg = if close_resp.hovered() {
                                p.card_hover_bg
                            } else {
                                p.card_bg
                            };
                            ui.painter().circle_filled(close_rect.center(), 19.0, close_bg);
                            ui.painter().circle_stroke(
                                close_rect.center(),
                                18.5,
                                Stroke::new(1.0_f32, p.line_hair),
                            );
                            paint_collapse_icon(
                                ui.painter(),
                                close_rect.shrink(9.5),
                                if close_resp.hovered() {
                                    p.text_primary
                                } else {
                                    p.text_sub
                                },
                            );
                            if close_resp.on_hover_text("閉じる (Esc)").clicked() {
                                self.view_mode = PlayerViewMode::Browse;
                            }

                            ui.add_space(8.0);
                            let (dot_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
                            let is_playing = matches!(snap.status, PlaybackStatus::Playing);
                            if is_playing {
                                ui.painter().circle_filled(
                                    dot_rect.center(),
                                    6.5,
                                    p.accent_with_alpha(90),
                                );
                                ui.painter().circle_filled(dot_rect.center(), 3.5, p.accent);
                            } else {
                                ui.painter().circle_filled(dot_rect.center(), 3.5, p.dot_idle);
                            }
                            ui.add_space(4.0);
                            let status_txt = match &snap.status {
                                PlaybackStatus::Loading => "読み込み中...",
                                PlaybackStatus::Playing => "再生中",
                                PlaybackStatus::Paused => "一時停止",
                                PlaybackStatus::Error(e) => e.as_str(),
                                _ => "曲を選んでください",
                            };
                            ui.label(RichText::new(status_txt).size(11.5).color(p.text_sub));
                        });
                        ui.add_space(10.0);

                        if let Some(ref track) = snap.current_track {
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&track.title)
                                        .size(34.0)
                                        .strong()
                                        .color(p.text_primary),
                                )
                                .wrap(),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(track.artists_display())
                                    .size(17.0)
                                    .color(p.text_primary),
                            );
                            if let Some(ref alb) = track.album {
                                ui.add_space(2.0);
                                ui.label(RichText::new(alb).size(13.5).color(p.text_sub));
                            }
                        } else {
                            ui.label(
                                RichText::new("選曲待ち")
                                    .size(34.0)
                                    .strong()
                                    .color(p.text_sub),
                            );
                        }

                        ui.add_space(22.0);
                        self.render_expanded_seek_row(ui, p, snap, ui.available_width());
                        ui.add_space(24.0);
                        self.render_player_controls_pill(ui, p, snap, true);
                        ui.add_space(24.0);
                        self.render_player_action_row(ui, p, snap, false);
                    });
                });
            });
    }

    fn render_theater_player(
        &mut self,
        ctx: &egui::Context,
        p: &ThemePalette,
        snap: &PlaybackSnapshot,
    ) {
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(Color32::TRANSPARENT)
                    .inner_margin(Margin::symmetric(32, 24)),
            )
            .show(ctx, |ui| {
                let avail = ui.available_size();
                let art_side = (avail.y * 0.42).clamp(180.0, 460.0);

                ui.vertical_centered(|ui| {
                    ui.add_space(((avail.y - art_side - 280.0) * 0.45).max(8.0));

                    self.paint_artwork_stage(ui, art_side, p);
                    ui.add_space(20.0);

                    if let Some(ref track) = snap.current_track {
                        ui.label(
                            RichText::new(&track.title)
                                .size(34.0)
                                .strong()
                                .color(p.text_primary),
                        );
                        ui.add_space(4.0);
                        let sub = match &track.album {
                            Some(alb) => format!("{}  •  {}", track.artists_display(), alb),
                            None => track.artists_display(),
                        };
                        ui.label(RichText::new(sub).size(15.5).color(p.text_sub));
                    } else {
                        ui.label(
                            RichText::new("選曲待ち")
                                .size(34.0)
                                .strong()
                                .color(p.text_sub),
                        );
                    }

                    ui.add_space(18.0);
                    let content_w = avail.x.min(720.0);
                    self.render_expanded_seek_row(ui, p, snap, content_w);
                    ui.add_space(18.0);
                    ui.allocate_ui(Vec2::new(414.0, 60.0), |ui| {
                        self.render_player_controls_pill(ui, p, snap, true);
                    });
                    ui.add_space(18.0);
                    ui.allocate_ui(Vec2::new(340.0, 40.0), |ui| {
                        self.render_player_action_row(ui, p, snap, true);
                    });
                });
            });
    }

    fn paint_artwork_stage(&self, ui: &mut egui::Ui, side: f32, p: &ThemePalette) {
        let (rect, _resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
        let bass = self.viz_state.bass_level();
        let glow_scale = 1.0 + bass * 0.14;
        let glow_r = side * 0.72 * glow_scale;
        let max_alpha = (0.26 + bass * 0.28).min(0.55);

        // Smooth feathered radial gradient mesh (no hard circle edges)
        let center = rect.center();
        let rings = 8usize;
        let segs = 36usize;
        let mut mesh = egui::Mesh::default();
        mesh.vertices.push(egui::epaint::Vertex {
            pos: center,
            uv: Pos2::ZERO,
            color: p.accent_with_alpha((max_alpha * 255.0) as u8),
        });
        for ring in 1..=rings {
            let t = ring as f32 / rings as f32;
            let r = glow_r * t;
            let falloff = (1.0 - t) * (1.0 - t);
            let a = (max_alpha * falloff * 255.0) as u8;
            let col = p.accent_with_alpha(a);
            for seg in 0..segs {
                let ang = (seg as f32 / segs as f32) * std::f32::consts::TAU;
                mesh.vertices.push(egui::epaint::Vertex {
                    pos: Pos2::new(center.x + r * ang.cos(), center.y + r * ang.sin()),
                    uv: Pos2::ZERO,
                    color: col,
                });
            }
        }
        // Inner ring triangles
        for seg in 0..segs {
            let next = (seg + 1) % segs;
            mesh.indices
                .extend_from_slice(&[0, 1 + seg as u32, 1 + next as u32]);
        }
        // Outer ring quads
        for ring in 1..rings {
            let base_in = 1 + (ring - 1) * segs;
            let base_out = 1 + ring * segs;
            for seg in 0..segs {
                let next = (seg + 1) % segs;
                let i0 = (base_in + seg) as u32;
                let i1 = (base_in + next) as u32;
                let o0 = (base_out + seg) as u32;
                let o1 = (base_out + next) as u32;
                mesh.indices.extend_from_slice(&[i0, o0, o1, i0, o1, i1]);
            }
        }
        ui.painter().add(egui::Shape::mesh(mesh));

        // .art-frame frosted glass container (24px radius, 10px pad)
        let frame_cr = CornerRadius::same(metrics::ART_FRAME_RADIUS);
        ui.painter().rect_filled(rect, frame_cr, p.card_bg);
        ui.painter().rect_stroke(
            rect,
            frame_cr,
            Stroke::new(1.0_f32, p.line_hair),
            StrokeKind::Inside,
        );
        ui.painter().line_segment(
            [
                Pos2::new(rect.left() + 20.0, rect.top() + 1.0),
                Pos2::new(rect.right() - 20.0, rect.top() + 1.0),
            ],
            Stroke::new(1.0_f32, p.inner_highlight),
        );

        let inner_rect = rect.shrink(metrics::ART_FRAME_PAD);
        let inner_cr = CornerRadius::same(metrics::ART_INNER_RADIUS);
        if let Some(tex) = self.artwork.current_art_tex() {
            ui.put(
                inner_rect,
                egui::Image::new((tex.id(), inner_rect.size())).corner_radius(inner_cr),
            );
        } else {
            ui.painter().rect_filled(inner_rect, inner_cr, p.card_bg);
            paint_art_placeholder_icon(
                ui.painter(),
                Rect::from_center_size(inner_rect.center(), Vec2::splat(84.0)),
                p.text_sub,
            );
        }
    }

    fn render_expanded_seek_row(
        &mut self,
        ui: &mut egui::Ui,
        p: &ThemePalette,
        snap: &PlaybackSnapshot,
        width: f32,
    ) {
        let dur = snap.duration_secs.max(1.0);
        let cur = self
            .seek_drag_secs
            .unwrap_or(snap.position_secs)
            .clamp(0.0, dur);
        ui.allocate_ui(Vec2::new(width, 24.0), |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format_duration(cur as u64))
                        .size(12.0)
                        .color(p.text_sub),
                );
                let slider_w = (ui.available_width() - 52.0).max(120.0);
                let (hit_rect, resp) =
                    ui.allocate_exact_size(Vec2::new(slider_w, 20.0), Sense::click_and_drag());
                let mut frac = (cur / dur).clamp(0.0, 1.0);
                if resp.dragged() || (resp.clicked() && snap.current_track.is_some()) {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        frac = ((pos.x - hit_rect.left()) as f64
                            / hit_rect.width().max(1.0) as f64)
                            .clamp(0.0, 1.0);
                        let target = frac * dur;
                        if resp.dragged() {
                            self.seek_drag_secs = Some(target);
                        } else {
                            self.seek_and_check_ab(target);
                            self.seek_drag_secs = None;
                        }
                    }
                }
                if resp.drag_stopped() {
                    if let Some(target) = self.seek_drag_secs.take() {
                        self.seek_and_check_ab(target);
                    }
                }

                let track_h = 3.0_f32;
                let cy = hit_rect.center().y;
                let track_rect = Rect::from_min_max(
                    Pos2::new(hit_rect.left(), cy - track_h * 0.5),
                    Pos2::new(hit_rect.right(), cy + track_h * 0.5),
                );
                ui.painter()
                    .rect_filled(track_rect, CornerRadius::same(2), p.seek_track);

                if snap.current_track.is_some() {
                    if let AbLoopState::Active(a, b) = self.ab_loop {
                        let af = (a / dur).clamp(0.0, 1.0) as f32;
                        let bf = (b / dur).clamp(0.0, 1.0) as f32;
                        let ab_rect = Rect::from_min_max(
                            Pos2::new(hit_rect.left() + hit_rect.width() * af, track_rect.top()),
                            Pos2::new(hit_rect.left() + hit_rect.width() * bf, track_rect.bottom()),
                        );
                        ui.painter()
                            .rect_filled(ab_rect, CornerRadius::same(2), p.accent_with_alpha(120));
                    }
                    let fill_x = hit_rect.left() + hit_rect.width() * frac as f32;
                    let fill_rect = Rect::from_min_max(
                        track_rect.left_top(),
                        Pos2::new(fill_x, track_rect.bottom()),
                    );
                    ui.painter()
                        .rect_filled(fill_rect, CornerRadius::same(2), p.accent);
                    let thumb_r = if resp.hovered() || resp.dragged() {
                        7.8
                    } else {
                        6.5
                    };
                    ui.painter()
                        .circle_filled(Pos2::new(fill_x, cy), thumb_r + 3.0, p.accent_with_alpha(64));
                    ui.painter()
                        .circle_filled(Pos2::new(fill_x, cy), thumb_r, p.thumb_fill);
                }

                ui.label(
                    RichText::new(format_duration(snap.duration_secs as u64))
                        .size(12.0)
                        .color(p.text_sub),
                );
            });
        });
    }

    fn render_player_controls_pill(
        &mut self,
        ui: &mut egui::Ui,
        p: &ThemePalette,
        snap: &PlaybackSnapshot,
        with_volume: bool,
    ) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            if icon_button(
                ui,
                Vec2::splat(metrics::GHOST_BTN_SIZE),
                self.queue.shuffle,
                "シャッフル",
                p,
                paint_shuffle_icon,
            )
            .clicked()
            {
                self.queue.shuffle = !self.queue.shuffle;
            }

            let has_queue = !self.queue.items.is_empty();
            if icon_button(
                ui,
                Vec2::splat(metrics::GHOST_BTN_SIZE),
                false,
                "前へ",
                p,
                paint_prev_icon,
            )
            .clicked()
                && has_queue
            {
                self.play_prev_track();
            }

            if play_circle_button(
                ui,
                metrics::EXPANDED_PLAY_SIZE,
                matches!(snap.status, PlaybackStatus::Playing),
                snap.current_track.is_some(),
                p,
            )
            .clicked()
                && snap.current_track.is_some()
            {
                self.engine.play_or_pause();
            }

            if icon_button(
                ui,
                Vec2::splat(metrics::GHOST_BTN_SIZE),
                false,
                "次へ",
                p,
                paint_next_icon,
            )
            .clicked()
                && has_queue
            {
                self.play_next_track();
            }

            let rep_active = self.queue.repeat != RepeatMode::Off;
            let rep_one = self.queue.repeat == RepeatMode::One;
            if icon_button(
                ui,
                Vec2::splat(metrics::GHOST_BTN_SIZE),
                rep_active,
                "リピート",
                p,
                |pt, r, c| paint_repeat_icon(pt, r, c, rep_one),
            )
            .clicked()
            {
                self.queue.repeat = self.queue.repeat.next();
                self.sync_prefetch();
            }

            if with_volume {
                ui.add_space(4.0);
                let muted = snap.muted;
                if icon_button(
                    ui,
                    Vec2::splat(34.0),
                    muted,
                    if muted { "ミュート解除" } else { "ミュート" },
                    p,
                    |pt, r, c| paint_volume_icon(pt, r, c, muted),
                )
                .clicked()
                {
                    self.engine.toggle_mute();
                }
                let mut vol = snap.volume * 100.0;
                let vol_resp = paint_slim_slider(ui, &mut vol, 0.0..=100.0, 104.0, p);
                if vol_resp.changed() {
                    let v = vol / 100.0;
                    self.engine.set_volume(v);
                    self.settings.volume = v;
                }
                if vol_resp.drag_stopped() {
                    self.save_settings();
                }
            }
        });
    }

    fn render_player_action_row(
        &mut self,
        ui: &mut egui::Ui,
        p: &ThemePalette,
        snap: &PlaybackSnapshot,
        is_theater: bool,
    ) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            let h = metrics::VIEW_ACTION_BTN_HEIGHT;

            if glass_pill_button(
                ui,
                h,
                self.side_panel == Some(SidePanelTab::Queue),
                "キュー",
                p,
                None,
                Some(&paint_queue_icon),
            )
            .clicked()
            {
                self.toggle_side_panel(SidePanelTab::Queue, snap, ui.ctx());
            }

            if glass_pill_button(
                ui,
                h,
                self.side_panel == Some(SidePanelTab::Lyrics),
                "歌詞",
                p,
                None,
                Some(&paint_lyrics_icon),
            )
            .clicked()
            {
                self.toggle_side_panel(SidePanelTab::Lyrics, snap, ui.ctx());
            }

            if glass_pill_button(
                ui,
                h,
                is_theater,
                if is_theater {
                    "シアターモードを終了 (T / Esc)"
                } else {
                    "シアターモード (T)"
                },
                p,
                None,
                Some(&paint_theater_icon),
            )
            .clicked()
            {
                self.view_mode = if is_theater {
                    PlayerViewMode::Expanded
                } else {
                    PlayerViewMode::Theater
                };
            }

            let pitch_on = self.settings.pitch_semitones != 0;
            let pitch_label = if pitch_on {
                Some(format!("{:+}", self.settings.pitch_semitones))
            } else {
                None
            };
            let pitch_tip = if pitch_on {
                format!("音程（キー変更）: {:+}半音", self.settings.pitch_semitones)
            } else {
                "音程（キー変更）".to_string()
            };
            if glass_pill_button(
                ui,
                h,
                pitch_on,
                &pitch_tip,
                p,
                pitch_label.as_deref(),
                Some(&paint_pitch_icon),
            )
            .clicked()
            {
                self.show_pitch_modal = !self.show_pitch_modal;
                self.show_sleep_modal = false;
            }

            let ab_on = self.ab_loop != AbLoopState::Off;
            let ab_label = match self.ab_loop {
                AbLoopState::Off => None,
                AbLoopState::SettingA(_) => Some("A".to_string()),
                AbLoopState::Active(_, _) => Some("A-B".to_string()),
            };
            let ab_tip = match self.ab_loop {
                AbLoopState::Off => "A-Bリピート".to_string(),
                AbLoopState::SettingA(a) => {
                    format!("A={}（もう一度押してBを設定）", format_duration(a as u64))
                }
                AbLoopState::Active(a, b) => format!(
                    "A-Bリピート: {} - {}（クリックで解除）",
                    format_duration(a as u64),
                    format_duration(b as u64)
                ),
            };
            if glass_pill_button(
                ui,
                h,
                ab_on,
                &ab_tip,
                p,
                ab_label.as_deref(),
                Some(&paint_ab_loop_icon),
            )
            .clicked()
                && snap.current_track.is_some()
            {
                self.on_ab_loop_clicked(snap.position_secs);
            }

            let speed = self.settings.playback_speed;
            let speed_label = if (speed - speed.round()).abs() < 0.05 {
                format!("{:.1}x", speed)
            } else {
                format!("{:.2}x", speed)
            };
            if glass_pill_button(
                ui,
                h,
                (speed - 1.0).abs() > 0.05,
                "再生速度を切り替え",
                p,
                Some(&speed_label),
                None,
            )
            .clicked()
            {
                self.cycle_playback_speed();
            }

            let sleep_on = self.sleep_timer != SleepTimer::Off;
            let sleep_label = match self.sleep_timer {
                SleepTimer::Off => None,
                SleepTimer::EndOfTrack => Some("曲末".to_string()),
                SleepTimer::Deadline(dl) => {
                    let rem = dl.saturating_duration_since(Instant::now()).as_secs();
                    Some(format!("{}:{:02}", rem / 60, rem % 60))
                }
            };
            let sleep_tip = match self.sleep_timer {
                SleepTimer::Off => "スリープタイマー".to_string(),
                SleepTimer::EndOfTrack => "スリープ: この曲の終了後".to_string(),
                SleepTimer::Deadline(dl) => {
                    let rem = dl.saturating_duration_since(Instant::now()).as_secs();
                    format!("スリープ: 残り {}:{:02}", rem / 60, rem % 60)
                }
            };
            if glass_pill_button(
                ui,
                h,
                sleep_on,
                &sleep_tip,
                p,
                sleep_label.as_deref(),
                Some(&paint_sleep_icon),
            )
            .clicked()
            {
                self.show_sleep_modal = !self.show_sleep_modal;
                self.show_pitch_modal = false;
            }

            if let Some(ref tr) = snap.current_track {
                let liked = self.liked_ids.contains(&tr.id);
                if glass_pill_button(
                    ui,
                    h,
                    liked,
                    if liked { "いいね済み" } else { "いいね" },
                    p,
                    None,
                    Some(&|pt, r, c| paint_heart_icon(pt, r, c, liked)),
                )
                .clicked()
                {
                    self.toggle_like_for_track(&tr.id.clone());
                }

                let dl_state = self.download_mgr.state();
                let (dl_on, dl_label) = match dl_state {
                    DownloadState::Downloading { progress_pct, .. } => {
                        (true, Some(format!("{:.0}%", progress_pct)))
                    }
                    _ => (false, None),
                };
                if glass_pill_button(
                    ui,
                    h,
                    dl_on,
                    "MP3 ダウンロード",
                    p,
                    dl_label.as_deref(),
                    Some(&paint_download_icon),
                )
                .clicked()
                {
                    self.start_download_for_track(tr);
                }
            }
        });
    }

    fn show_toast(&mut self, msg: String) {
        self.toast = Some((msg, Instant::now()));
    }

    fn toggle_like_for_track(&mut self, video_id: &str) {
        let now_liked = if self.liked_ids.contains(video_id) {
            self.liked_ids.remove(video_id);
            false
        } else {
            self.liked_ids.insert(video_id.to_string());
            true
        };
        if let Some(ref client) = self.auth_ytm {
            let c = client.clone();
            let vid = video_id.to_string();
            self.rt.spawn(async move {
                let _ = c.rate_track(&vid, now_liked).await;
            });
        }
        self.show_toast(if now_liked {
            "高評価しました".to_string()
        } else {
            "高評価を解除しました".to_string()
        });
    }

    fn start_download_for_track(&mut self, track: &Track) {
        let cookie = {
            let p = default_cookie_path();
            if p.exists() {
                Some(p)
            } else {
                None
            }
        };
        match self.download_mgr.start_download(
            &self.rt,
            track.id.clone(),
            track.title.clone(),
            &self.settings.download_dir,
            cookie,
        ) {
            Ok(()) => self.show_toast(format!("ダウンロード開始: {}", track.title)),
            Err(err) => self.show_toast(err),
        }
    }

    fn trigger_library_load(&mut self, ctx: &egui::Context) {
        let Some(ref client) = self.auth_ytm else {
            *self.library_state.lock().unwrap() = LibraryState::Unauthenticated;
            return;
        };
        self.library_loaded = true;
        *self.library_state.lock().unwrap() = LibraryState::Loading;
        let c = client.clone();
        let st_ref = Arc::clone(&self.library_state);
        let ctx_c = ctx.clone();
        self.rt.spawn(async move {
            let res = c.fetch_library().await;
            *st_ref.lock().unwrap() = match res {
                Ok(data) => LibraryState::Loaded(data),
                Err(err) => LibraryState::Error(err),
            };
            ctx_c.request_repaint();
        });
    }

    fn process_api_commands(&mut self, ctx: &egui::Context) {
        while let Ok(cmd) = self.api_cmd_rx.try_recv() {
            match cmd {
                ApiCommand::Play => self.engine.set_paused(false),
                ApiCommand::Pause => self.engine.set_paused(true),
                ApiCommand::TogglePlay => self.engine.play_or_pause(),
                ApiCommand::Next => self.play_next_track(),
                ApiCommand::Previous => self.play_prev_track(),
                ApiCommand::Like => {
                    if let Some(t) = self.engine.snapshot().current_track {
                        if !self.liked_ids.contains(&t.id) {
                            self.toggle_like_for_track(&t.id);
                        }
                    }
                }
                ApiCommand::Dislike => {
                    if let Some(t) = self.engine.snapshot().current_track {
                        if self.liked_ids.contains(&t.id) {
                            self.toggle_like_for_track(&t.id);
                        }
                    }
                }
                ApiCommand::SeekTo(sec) => {
                    self.seek_drag_secs = None;
                    self.engine.seek(sec);
                }
                ApiCommand::GoBack(delta) => {
                    let cur = self.engine.snapshot().position_secs;
                    self.engine.seek((cur - delta).max(0.0));
                }
                ApiCommand::GoForward(delta) => {
                    let cur = self.engine.snapshot().position_secs;
                    self.engine.seek(cur + delta);
                }
                ApiCommand::ToggleShuffle => {
                    self.queue.shuffle = !self.queue.shuffle;
                    self.sync_prefetch();
                }
                ApiCommand::SwitchRepeat(clicks) => {
                    for _ in 0..clicks {
                        self.queue.repeat = self.queue.repeat.next();
                    }
                    self.sync_prefetch();
                }
                ApiCommand::SetVolume(v) => {
                    let clamped = v.clamp(0.0, 1.0);
                    self.engine.set_volume(clamped);
                    self.settings.volume = clamped;
                    self.save_settings();
                }
                ApiCommand::ToggleMute => self.engine.toggle_mute(),
                ApiCommand::SetFullscreen(fs) => {
                    self.fullscreen = fs;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(fs));
                }
                ApiCommand::Focus => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                }
                ApiCommand::PlaySong {
                    video_id,
                    title,
                    artist,
                    thumbnail,
                    ..
                } => {
                    if is_valid_video_id(&video_id) {
                        let tr = Track {
                            id: video_id.clone(),
                            title: if title.is_empty() { video_id } else { title },
                            artists: if artist.is_empty() {
                                Vec::new()
                            } else {
                                vec![artist]
                            },
                            artist_id: None,
                            album: None,
                            album_id: None,
                            duration_secs: None,
                            thumbnail_url: if thumbnail.is_empty() {
                                None
                            } else {
                                Some(thumbnail)
                            },
                        };
                        self.play_track_now(tr);
                    }
                }
                ApiCommand::QueueAdd {
                    track,
                    insert_after_current,
                } => {
                    if insert_after_current {
                        self.queue.play_next(track);
                    } else {
                        self.queue.enqueue_end(track);
                    }
                    self.sync_prefetch();
                }
                ApiCommand::QueueJump(idx) => {
                    if let Some(tr) = self.queue.jump_to(idx).cloned() {
                        self.crossfade_triggered = false;
                        self.seek_drag_secs = None;
                        self.engine.play_track(tr);
                        self.sync_prefetch();
                    }
                }
                ApiCommand::QueueClear => {
                    self.queue.clear_upcoming();
                    self.sync_prefetch();
                }
                ApiCommand::QueueMove { rel_from, rel_to } => {
                    if let Some(cur) = self.queue.current_index {
                        let from = cur + 1 + rel_from;
                        let to = cur + 1 + rel_to;
                        self.queue.move_item(from, to);
                        self.sync_prefetch();
                    }
                }
                ApiCommand::QueueRemove(rel_idx) => {
                    if let Some(cur) = self.queue.current_index {
                        let abs = cur + 1 + rel_idx;
                        let _ = self.queue.remove(abs);
                        self.sync_prefetch();
                    }
                }
            }
        }
    }

    fn sync_api_and_integrations(&mut self, ctx: &egui::Context, snap: &PlaybackSnapshot) {
        // Update API snapshot
        {
            let mut s = self.api_snapshot.write().unwrap();
            s.current_track = snap.current_track.clone();
            s.is_paused = !matches!(snap.status, PlaybackStatus::Playing | PlaybackStatus::Loading);
            s.position_secs = snap.position_secs;
            s.duration_secs = snap.duration_secs;
            s.volume = snap.volume;
            s.muted = snap.muted;
            s.shuffle = self.queue.shuffle;
            s.repeat = self.queue.repeat;
            s.liked = snap
                .current_track
                .as_ref()
                .is_some_and(|t| self.liked_ids.contains(&t.id));
            s.fullscreen = self.fullscreen;
            s.queue_items = self.queue.items.clone();
            s.queue_index = self.queue.current_index;
            s.underrun_count = snap.underrun_count;
        }

        // Sync HTTP API server lifecycle
        let api_enabled = self.settings.api_enabled || self.verify_api_port.is_some();
        let api_port = self.verify_api_port.unwrap_or(self.settings.api_port);
        let api_token = self
            .verify_api_token
            .as_deref()
            .unwrap_or(&self.settings.api_token)
            .to_string();
        let ytm_clone = self.ytm.clone();
        let search_fn: ApiSearchFn = Arc::new(move |q| {
            let ytm = ytm_clone.clone();
            Box::pin(async move { ytm.search_tracks(&q).await })
        });
        let ctx_wake = ctx.clone();
        let wake_fn: Arc<dyn Fn() + Send + Sync> = Arc::new(move || ctx_wake.request_repaint());
        self.api_controller.sync(
            &self.rt,
            api_enabled,
            api_port,
            &api_token,
            Arc::clone(&self.api_snapshot),
            self.api_cmd_tx.clone(),
            search_fn,
            wake_fn,
        );

        let is_playing = matches!(snap.status, PlaybackStatus::Playing);
        let is_paused = !is_playing;

        // Discord RPC
        self.discord_rpc.maybe_update(
            &self.settings,
            snap.current_track.as_ref(),
            is_paused,
            snap.position_secs,
            snap.duration_secs,
        );

        // Last.fm Scrobbler
        self.lastfm.on_tick(
            &self.rt,
            &self.settings,
            snap.current_track.as_ref(),
            is_playing,
            snap.duration_secs,
        );

        // SponsorBlock (opt-in)
        if self.settings.sponsor_block_enabled
            && is_playing
            && self.ab_loop == AbLoopState::Off
        {
            if let Some(ref tr) = snap.current_track {
                if let Some((seg, target)) = self.sponsorblock.check_skip(
                    &self.rt,
                    &tr.id,
                    snap.position_secs,
                    snap.duration_secs,
                    &self.settings.sponsor_block_categories,
                ) {
                    self.engine.seek(target);
                    self.show_toast(format!("SponsorBlock: {} 区間をスキップ", seg.category));
                }
            }
        }

        // YTM History Sync (opt-in)
        self.ytm_history.on_tick(
            &self.rt,
            self.auth_ytm.as_ref(),
            self.settings.ytm_history_sync,
            snap.current_track.as_ref().map(|t| t.id.as_str()),
            is_paused,
            snap.position_secs,
            snap.duration_secs,
        );

        // Poll async auth / cookie / download results
        let lfm_start = self.lastfm_start_res.lock().unwrap().take();
        if let Some(res) = lfm_start {
            match res {
                Ok(_) => self.show_toast(
                    "ブラウザで承認後、「認証を完了」を押してください".to_string(),
                ),
                Err(e) => self.show_toast(e),
            }
        }
        let lfm_complete = self.lastfm_complete_res.lock().unwrap().take();
        if let Some(res) = lfm_complete {
            match res {
                Ok((sk, user)) => {
                    self.settings.lastfm_session_key = sk;
                    self.settings.lastfm_username = user.clone();
                    self.save_settings();
                    self.show_toast(format!("Last.fm 連携完了: {}", user));
                }
                Err(e) => self.show_toast(e),
            }
        }
        let cookie_res = self.cookie_import_res.lock().unwrap().take();
        if let Some(res) = cookie_res {
            match res {
                Ok(jar) => {
                    self.cookie_jar = Some(jar.clone());
                    self.auth_ytm = Some(AuthenticatedYtmClient::new(jar));
                    self.library_loaded = false;
                    self.trigger_library_load(ctx);
                    self.show_toast("YouTube Music Cookie をインポートしました".to_string());
                }
                Err(e) => self.show_toast(e),
            }
        }
        match self.download_mgr.state() {
            DownloadState::Completed { title, path } => {
                let key = format!("ok:{}", title);
                if self.last_dl_notified.as_deref() != Some(&key) {
                    self.last_dl_notified = Some(key);
                    self.show_toast(format!("保存完了: {} ({})", title, path));
                }
            }
            DownloadState::Error(err) => {
                let key = format!("err:{}", err);
                if self.last_dl_notified.as_deref() != Some(&key) {
                    self.last_dl_notified = Some(key);
                    self.show_toast(format!("ダウンロード失敗: {}", err));
                }
            }
            _ => {}
        }
    }

    fn render_pitch_modal(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let mut open = self.show_pitch_modal;
        egui::Window::new("音程（キー変更）")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(
                Frame::new()
                    .fill(p.modal_bg)
                    .stroke(Stroke::new(1.0_f32, p.line_hair))
                    .corner_radius(CornerRadius::same(metrics::MODAL_RADIUS))
                    .inner_margin(Margin::symmetric(22, 20)),
            )
            .show(ctx, |ui| {
                ui.set_min_width(300.0);
                let semis = self.settings.pitch_semitones;
                let readout = if semis == 0 {
                    "±0（原曲）".to_string()
                } else {
                    format!("{:+} 半音", semis)
                };
                ui.label(
                    RichText::new(readout)
                        .size(18.0)
                        .strong()
                        .color(p.accent),
                );
                ui.add_space(10.0);

                let mut s = semis;
                let resp = ui.add(
                    egui::Slider::new(&mut s, -12..=12)
                        .suffix(" 半音")
                        .trailing_fill(true),
                );
                if resp.changed() {
                    self.settings.pitch_semitones = s;
                    self.apply_dsp();
                }
                if resp.drag_stopped() {
                    self.save_settings();
                }

                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    for preset in [-4, -2, -1, 0, 1, 2, 4] {
                        let label = if preset == 0 {
                            "原曲".to_string()
                        } else {
                            format!("{:+}", preset)
                        };
                        if settings_chip(ui, &label, self.settings.pitch_semitones == preset, p)
                            .clicked()
                        {
                            self.settings.pitch_semitones = preset;
                            self.apply_dsp();
                            self.save_settings();
                        }
                    }
                });
            });
        self.show_pitch_modal = open;
    }

    fn render_sleep_modal(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let mut open = self.show_sleep_modal;
        egui::Window::new("スリープタイマー")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(
                Frame::new()
                    .fill(p.modal_bg)
                    .stroke(Stroke::new(1.0_f32, p.line_hair))
                    .corner_radius(CornerRadius::same(metrics::MODAL_RADIUS))
                    .inner_margin(Margin::symmetric(22, 20)),
            )
            .show(ctx, |ui| {
                ui.set_min_width(280.0);
                let status_str = match self.sleep_timer {
                    SleepTimer::Off => "未設定".to_string(),
                    SleepTimer::EndOfTrack => "この曲の終了後に停止".to_string(),
                    SleepTimer::Deadline(dl) => {
                        let rem = dl.saturating_duration_since(Instant::now()).as_secs();
                        format!("残り {}分{:02}秒", rem / 60, rem % 60)
                    }
                };
                ui.label(RichText::new(status_str).size(14.0).color(p.accent));
                ui.add_space(10.0);

                ui.horizontal_wrapped(|ui| {
                    for mins in [15u64, 30, 45, 60, 90] {
                        if settings_chip(ui, &format!("{}分", mins), false, p).clicked() {
                            self.sleep_timer = SleepTimer::Deadline(
                                Instant::now() + Duration::from_secs(mins * 60),
                            );
                            self.show_sleep_modal = false;
                        }
                    }
                    if settings_chip(
                        ui,
                        "この曲の終了後",
                        self.sleep_timer == SleepTimer::EndOfTrack,
                        p,
                    )
                    .clicked()
                    {
                        self.sleep_timer = SleepTimer::EndOfTrack;
                        self.show_sleep_modal = false;
                    }
                });

                if self.sleep_timer != SleepTimer::Off {
                    ui.add_space(10.0);
                    if settings_chip(ui, "タイマーを解除", false, p).clicked() {
                        self.sleep_timer = SleepTimer::Off;
                        self.show_sleep_modal = false;
                    }
                }
            });
        self.show_sleep_modal = open;
    }

    fn render_shortcuts_modal(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let mut open = self.show_shortcuts_modal;
        let mut open_key_settings = false;
        let mut close_now = false;
        egui::Window::new("キーボードショートカット")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(
                Frame::new()
                    .fill(p.modal_bg)
                    .stroke(Stroke::new(1.0_f32, p.line_hair))
                    .corner_radius(CornerRadius::same(metrics::MODAL_RADIUS))
                    .inner_margin(Margin::symmetric(22, 20)),
            )
            .show(ctx, |ui| {
                ui.set_min_width(400.0);
                ui.set_max_width(460.0);
                ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                    for def in KEY_ACTION_DEFS {
                        let binds = effective_key_bindings(&self.settings.key_bindings, def.id);
                        ui.horizontal(|ui| {
                            ui.set_min_height(28.0);
                            ui.label(RichText::new(def.label).size(13.0).color(p.text_sub));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if binds.is_empty() {
                                    ui.label(
                                        RichText::new("—（未設定）")
                                            .size(12.0)
                                            .color(p.text_sub),
                                    );
                                } else {
                                    for b in binds.iter().rev() {
                                        paint_kbd_badge(ui, &display_key_label(b), p);
                                    }
                                }
                            });
                        });
                        ui.separator();
                    }
                    for (label, tok) in [
                        ("検索にフォーカス（固定）", "Ctrl K"),
                        ("フルスクリーン切替（固定）", "F11"),
                        ("閉じる（固定）", "Esc"),
                    ] {
                        ui.horizontal(|ui| {
                            ui.set_min_height(28.0);
                            ui.label(RichText::new(label).size(13.0).color(p.text_sub));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                paint_kbd_badge(ui, tok, p);
                            });
                        });
                        ui.separator();
                    }
                });
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    if settings_chip(ui, "キーを変更する", false, p).clicked() {
                        open_key_settings = true;
                    }
                    if settings_chip(ui, "閉じる", true, p).clicked() {
                        close_now = true;
                    }
                });
            });
        self.show_shortcuts_modal = open && !close_now && !open_key_settings;
        if open_key_settings {
            self.show_key_settings_modal = true;
        }
    }

    fn render_key_settings_modal(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let mut open = self.show_key_settings_modal;
        let mut close_now = false;
        egui::Window::new("キー設定")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .frame(
                Frame::new()
                    .fill(p.modal_bg)
                    .stroke(Stroke::new(1.0_f32, p.line_hair))
                    .corner_radius(CornerRadius::same(metrics::MODAL_RADIUS))
                    .inner_margin(Margin::symmetric(22, 20)),
            )
            .show(ctx, |ui| {
                ui.set_min_width(450.0);
                ui.set_max_width(520.0);
                ui.label(
                    RichText::new(&self.key_settings_status)
                        .size(12.5)
                        .color(p.accent),
                );
                ui.label(
                    RichText::new("Esc（閉じる）・Ctrl+K（検索）・F11（フルスクリーン）は固定です。")
                        .size(11.5)
                        .color(p.text_sub),
                );
                ui.add_space(8.0);
                ScrollArea::vertical().max_height(340.0).show(ui, |ui| {
                    for def in KEY_ACTION_DEFS {
                        let capturing = self.capturing_key_action.as_deref() == Some(def.id);
                        let binds = effective_key_bindings(&self.settings.key_bindings, def.id);
                        let row_fill = if capturing {
                            p.accent_with_alpha(36)
                        } else {
                            Color32::TRANSPARENT
                        };
                        Frame::new()
                            .fill(row_fill)
                            .corner_radius(CornerRadius::same(8))
                            .inner_margin(Margin::symmetric(6, 5))
                            .show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(def.label).size(13.0).color(p.text_primary),
                                    );
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if settings_chip(ui, "初期", false, p).clicked() {
                                            if capturing {
                                                self.capturing_key_action = None;
                                            }
                                            reset_key_binding(&mut self.settings.key_bindings, def.id);
                                            self.save_settings();
                                            self.key_settings_status =
                                                format!("{} をデフォルトに戻しました", def.label);
                                        }
                                        let change_lbl = if capturing {
                                            "キー入力待ち…"
                                        } else {
                                            "変更"
                                        };
                                        if settings_chip(ui, change_lbl, capturing, p).clicked() {
                                            if capturing {
                                                self.capturing_key_action = None;
                                                self.key_settings_status.clear();
                                            } else {
                                                self.capturing_key_action =
                                                    Some(def.id.to_string());
                                                self.key_settings_status = format!(
                                                    "{}: キーを押してください（Escでキャンセル）",
                                                    def.label
                                                );
                                            }
                                        }
                                        if binds.is_empty() {
                                            ui.label(
                                                RichText::new("未設定")
                                                    .size(11.5)
                                                    .color(p.text_sub),
                                            );
                                        } else {
                                            for b in binds.iter().rev() {
                                                paint_kbd_badge(ui, &display_key_label(b), p);
                                            }
                                        }
                                    });
                                });
                            });
                    }
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    if settings_chip(ui, "すべてデフォルトに戻す", false, p).clicked() {
                        self.capturing_key_action = None;
                        self.settings.key_bindings.clear();
                        self.save_settings();
                        self.key_settings_status =
                            "すべてのキーをデフォルトに戻しました".to_string();
                    }
                    if settings_chip(ui, "閉じる", true, p).clicked() {
                        close_now = true;
                    }
                });
            });
        self.show_key_settings_modal = open && !close_now;
        if !self.show_key_settings_modal {
            self.capturing_key_action = None;
        }
    }
}

fn paint_kbd_badge(ui: &mut egui::Ui, label: &str, p: &ThemePalette) {
    Frame::new()
        .fill(p.glass_input_bg)
        .stroke(Stroke::new(1.0_f32, p.line_hair))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(
                RichText::new(label)
                    .size(11.5)
                    .monospace()
                    .color(p.text_primary),
            );
        });
}

fn capture_pressed_key_descriptors(ctx: &egui::Context) -> Vec<String> {
    let mut out = Vec::new();
    let events = ctx.input(|i| i.events.clone());
    for ev in &events {
        if let egui::Event::Key {
            key,
            pressed: true,
            repeat: false,
            modifiers,
            ..
        } = ev
        {
            if let Some(desc) = key_to_descriptor(*key, modifiers.shift) {
                if !out.contains(&desc) {
                    out.push(desc);
                }
            }
        }
    }
    for ev in &events {
        if let egui::Event::Text(text) = ev {
            if text.chars().count() == 1 {
                let ch = text.chars().next().unwrap();
                if !ch.is_whitespace() && !ch.is_control() {
                    let desc = if ch.is_ascii_alphabetic() {
                        ch.to_ascii_lowercase().to_string()
                    } else {
                        ch.to_string()
                    };
                    if !out.contains(&desc) {
                        out.push(desc);
                    }
                }
            }
        }
    }
    out
}

fn key_to_descriptor(key: Key, shift: bool) -> Option<String> {
    let s = match key {
        Key::Space => "Space",
        Key::Escape => "Escape",
        Key::ArrowLeft => "ArrowLeft",
        Key::ArrowRight => "ArrowRight",
        Key::ArrowUp => "ArrowUp",
        Key::ArrowDown => "ArrowDown",
        Key::Slash => {
            if shift {
                "?"
            } else {
                "/"
            }
        }
        Key::Questionmark => "?",
        Key::A => "a",
        Key::B => "b",
        Key::C => "c",
        Key::D => "d",
        Key::E => "e",
        Key::F => "f",
        Key::G => "g",
        Key::H => "h",
        Key::I => "i",
        Key::J => "j",
        Key::K => "k",
        Key::L => "l",
        Key::M => "m",
        Key::N => "n",
        Key::O => "o",
        Key::P => "p",
        Key::Q => "q",
        Key::R => "r",
        Key::S => "s",
        Key::T => "t",
        Key::U => "u",
        Key::V => "v",
        Key::W => "w",
        Key::X => "x",
        Key::Y => "y",
        Key::Z => "z",
        Key::Num0 => "0",
        Key::Num1 => "1",
        Key::Num2 => "2",
        Key::Num3 => "3",
        Key::Num4 => "4",
        Key::Num5 => "5",
        Key::Num6 => "6",
        Key::Num7 => "7",
        Key::Num8 => "8",
        Key::Num9 => "9",
        Key::F1 => "F1",
        Key::F2 => "F2",
        Key::F3 => "F3",
        Key::F4 => "F4",
        Key::F5 => "F5",
        Key::F6 => "F6",
        Key::F7 => "F7",
        Key::F8 => "F8",
        Key::F9 => "F9",
        Key::F10 => "F10",
        Key::F11 => "F11",
        Key::F12 => "F12",
        _ => return None,
    };
    Some(s.to_string())
}

fn settings_chip(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    p: &ThemePalette,
) -> egui::Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(12.5).color(p.text_primary))
            .fill(if selected {
                p.accent_with_alpha(72)
            } else {
                p.card_bg
            })
            .stroke(Stroke::new(
                1.0_f32,
                if selected {
                    p.accent_with_alpha(178)
                } else {
                    p.line_hair
                },
            ))
            .corner_radius(CornerRadius::same(16))
            .min_size(Vec2::new(48.0, 28.0)),
    )
}

fn nav_item_button(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    p: &ThemePalette,
    paint_icon: impl FnOnce(&egui::Painter, Rect, Color32),
) -> egui::Response {
    let width = ui.available_width();
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(width, metrics::NAV_ITEM_HEIGHT), Sense::click());
    let hovered = resp.hovered();
    let cr = CornerRadius::same(metrics::NAV_ITEM_RADIUS);

    if active {
        // Horizontal accent gradient matching .nav-item.active
        let mut mesh = egui::epaint::Mesh::default();
        let c_left = p.accent_with_alpha(76);
        let c_right = p.accent_with_alpha(30);
        let idx = mesh.vertices.len() as u32;
        mesh.vertices.push(egui::epaint::Vertex { pos: rect.left_top(), uv: Pos2::ZERO, color: c_left });
        mesh.vertices.push(egui::epaint::Vertex { pos: rect.right_top(), uv: Pos2::ZERO, color: c_right });
        mesh.vertices.push(egui::epaint::Vertex { pos: rect.right_bottom(), uv: Pos2::ZERO, color: c_right });
        mesh.vertices.push(egui::epaint::Vertex { pos: rect.left_bottom(), uv: Pos2::ZERO, color: c_left });
        mesh.indices.extend_from_slice(&[idx, idx + 1, idx + 2, idx, idx + 2, idx + 3]);
        ui.painter().add(egui::Shape::mesh(mesh));
        ui.painter().rect_stroke(
            rect,
            cr,
            Stroke::new(1.0_f32, p.accent_with_alpha(102)),
            StrokeKind::Inside,
        );
        ui.painter().line_segment(
            [
                Pos2::new(rect.left() + 10.0, rect.top() + 1.0),
                Pos2::new(rect.right() - 10.0, rect.top() + 1.0),
            ],
            Stroke::new(1.0_f32, p.inner_highlight),
        );
    } else if hovered {
        ui.painter().rect_filled(rect, cr, p.card_hover_bg);
    }

    let fg = if active || hovered {
        p.text_primary
    } else {
        p.text_sub
    };
    let icon_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 13.0, rect.center().y - 10.5),
        Vec2::splat(21.0),
    );
    paint_icon(ui.painter(), icon_rect, fg);

    ui.painter().text(
        Pos2::new(rect.left() + 47.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(14.0),
        fg,
    );

    resp
}

fn paint_section_title(ui: &mut egui::Ui, text: &str, size: f32, p: &ThemePalette) {
    ui.horizontal(|ui| {
        let (bar_rect, _) = ui.allocate_exact_size(Vec2::new(18.0, 14.0), Sense::hover());
        let bar = Rect::from_center_size(bar_rect.center(), Vec2::new(18.0, 3.0));
        ui.painter()
            .rect_filled(bar, CornerRadius::same(2), p.accent);
        ui.add_space(6.0);
        ui.label(
            RichText::new(text)
                .size(size)
                .strong()
                .color(p.text_primary),
        );
    });
}

fn paint_thumb_box(
    ui: &mut egui::Ui,
    tex: Option<&TextureHandle>,
    size: Vec2,
    radius: f32,
    p: &ThemePalette,
) -> Rect {
    let (rect, _resp) = ui.allocate_exact_size(size, Sense::hover());
    let cr = CornerRadius::same(radius.round() as u8);
    if let Some(t) = tex {
        ui.put(rect, egui::Image::new((t.id(), size)).corner_radius(cr));
    } else {
        ui.painter().rect_filled(rect, cr, p.card_bg);
        ui.painter()
            .rect_stroke(rect, cr, Stroke::new(1.0_f32, p.line_hair), StrokeKind::Inside);
        paint_music_note_icon(ui.painter(), rect.shrink(size.y * 0.22), p.text_sub);
    }
    rect
}
