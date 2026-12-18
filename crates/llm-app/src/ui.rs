use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::{
    Align, Color32, CornerRadius, Frame, Key, Layout, Margin, Pos2, Rect, RichText, ScrollArea,
    Sense, Stroke, TextEdit, TextureHandle, Vec2,
};
use llm_audio::AudioEngine;
use llm_core::{
    format_duration, AppSettings, PlaybackSnapshot, PlaybackStatus, QueueState, ThemeMode, Track,
};
use llm_storage::{DiskLruCache, ImageDiskCache, SettingsStore};
use llm_ytm::YtmClient;
use tokio::runtime::Handle;

use crate::artwork::ArtworkManager;
use crate::theme::{apply_egui_visuals, compute_lunar_phase, paint_ambient_backdrop, ThemePalette};

enum SearchState {
    Idle,
    Loading,
    Results(Vec<Track>),
    Error(String),
}

pub struct LunarApp {
    rt: Handle,
    ytm: YtmClient,
    engine: AudioEngine,
    audio_cache: Option<Arc<DiskLruCache>>,
    settings_store: Option<SettingsStore>,
    settings: AppSettings,
    artwork: ArtworkManager,
    queue: QueueState,
    show_queue: bool,
    drag_queue_idx: Option<usize>,
    last_prefetched_id: Option<String>,
    last_art_track_id: Option<String>,
    query: String,
    search_state: Arc<Mutex<SearchState>>,
    search_seq: Arc<AtomicU64>,
    verify_query: Option<String>,
    verify_phase2: bool,
    verify_phase2_triggered: bool,
    verify_phase2_reported: bool,
    seek_drag_secs: Option<f64>,
    fonts_configured: bool,
    last_visuals_sig: Option<(ThemeMode, bool, Color32)>,
}

impl LunarApp {
    pub fn new(
        rt: Handle,
        ytm: YtmClient,
        engine: AudioEngine,
        audio_cache: Option<Arc<DiskLruCache>>,
        image_cache: Arc<ImageDiskCache>,
        settings_store: Option<SettingsStore>,
        settings: AppSettings,
    ) -> Self {
        let verify_query = std::env::var("LLM_VERIFY_QUERY")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let verify_phase2 = std::env::var("LLM_VERIFY_PHASE2").ok().as_deref() == Some("1");
        let artwork = ArtworkManager::new(rt.clone(), image_cache);
        Self {
            rt,
            ytm,
            engine,
            audio_cache,
            settings_store,
            settings,
            artwork,
            queue: QueueState::new(),
            show_queue: false,
            drag_queue_idx: None,
            last_prefetched_id: None,
            last_art_track_id: None,
            query: String::new(),
            search_state: Arc::new(Mutex::new(SearchState::Idle)),
            search_seq: Arc::new(AtomicU64::new(0)),
            verify_query,
            verify_phase2,
            verify_phase2_triggered: false,
            verify_phase2_reported: false,
            seek_drag_secs: None,
            fonts_configured: false,
            last_visuals_sig: None,
        }
    }

    fn save_settings(&self) {
        if let Some(ref store) = self.settings_store {
            let _ = store.save(&self.settings);
        }
    }

    fn trigger_search(&self, ctx: &egui::Context) {
        let query = self.query.trim().to_string();
        if query.is_empty() {
            return;
        }
        let seq = self.search_seq.fetch_add(1, Ordering::SeqCst) + 1;
        *self.search_state.lock().unwrap() = SearchState::Loading;
        let ytm = self.ytm.clone();
        let state_arc = Arc::clone(&self.search_state);
        let seq_arc = Arc::clone(&self.search_seq);
        let ctx_clone = ctx.clone();
        let verify_mode = std::env::var_os("LLM_VERIFY_QUERY").is_some();

        self.rt.spawn(async move {
            let res = ytm.search_tracks(&query).await;
            if verify_mode {
                match &res {
                    Ok(tracks) => {
                        let first = tracks.first().map(|t| t.title.as_str()).unwrap_or("");
                        eprintln!("[verify] search_ok count={} first={:?}", tracks.len(), first);
                    }
                    Err(e) => {
                        eprintln!("[verify] search_err {}", e);
                    }
                }
            }
            if seq_arc.load(Ordering::SeqCst) == seq {
                let mut st = state_arc.lock().unwrap();
                *st = match res {
                    Ok(tracks) => SearchState::Results(tracks),
                    Err(e) => SearchState::Error(e),
                };
            }
            ctx_clone.request_repaint();
        });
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
            if let Some(q) = self.verify_query.take() {
                self.query = q;
                self.trigger_search(ctx);
            }
        }

        // Upload any completed artwork/thumbnail textures
        self.artwork.poll_uploads(ctx);

        let snap = self.engine.snapshot();

        // Auto-advance when current track finishes naturally
        if matches!(snap.status, PlaybackStatus::Ended) {
            if let Some(next) = self.queue.advance_next().cloned() {
                self.seek_drag_secs = None;
                self.engine.play_track(next);
                self.sync_prefetch();
            } else {
                self.engine.stop();
            }
        }

        // Trigger 1-shot artwork download, dominant accent extraction & backdrop blur on track change
        let cur_id = snap.current_track.as_ref().map(|t| t.id.as_str());
        if cur_id != self.last_art_track_id.as_deref() {
            self.last_art_track_id = cur_id.map(|s| s.to_string());
            if let Some(ref track) = snap.current_track {
                self.artwork
                    .set_current_track(&track.id, track.thumbnail_url.as_deref(), ctx);
            }
            self.sync_prefetch();
        }

        // Phase 2 automated verification hook
        if self.verify_phase2 && !self.verify_phase2_triggered {
            let two_tracks = {
                let st = self.search_state.lock().unwrap();
                if let SearchState::Results(ref tracks) = *st {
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
                self.show_queue = true;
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
            if matches!(snap.status, PlaybackStatus::Playing) && self.artwork.current_blurred_tex().is_some() {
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

        // Build theme palette and apply egui visuals when mode/lightweight/accent changes
        let accent = self.artwork.current_accent();
        let palette = ThemePalette::from_mode(self.settings.theme, self.settings.lightweight_mode, accent);
        let sig = (self.settings.theme, self.settings.lightweight_mode, accent);
        if self.last_visuals_sig != Some(sig) {
            apply_egui_visuals(ctx, &palette);
            self.last_visuals_sig = Some(sig);
        }

        // Paint moonlit ambient backdrop (1-shot blurred artwork + theme veil + stars)
        paint_ambient_backdrop(ctx, &palette, self.artwork.current_blurred_tex());

        // Adaptive repaint cadence (slower in lightweight mode)
        if matches!(
            snap.status,
            PlaybackStatus::Loading | PlaybackStatus::Playing
        ) {
            let interval_ms = if self.settings.lightweight_mode { 250 } else { 100 };
            ctx.request_repaint_after(Duration::from_millis(interval_ms));
        }

        // Global Space key for play/pause when not typing in search box
        if !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(Key::Space)) {
            self.engine.play_or_pause();
        }

        // Left Sidebar (228px, Lunar Music glass style)
        self.render_sidebar(ctx, &palette);

        // Bottom Player Bar (always visible)
        self.render_player_bar(ctx, &palette, &snap);

        // Top Toolbar (glass search pill + queue toggle)
        self.render_top_bar(ctx, &palette);

        // Right Queue Side Panel (toggleable, drag-to-reorder)
        if self.show_queue {
            self.render_queue_panel(ctx, &palette);
        }

        // Main Content Area (transparent over ambient backdrop)
        self.render_main_content(ctx, &palette, &snap);
    }
}

impl LunarApp {
    fn render_sidebar(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        egui::SidePanel::left("sidebar")
            .exact_width(228.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(p.sidebar_bg)
                    .inner_margin(Margin::symmetric(14, 18))
                    .stroke(Stroke::new(1.0_f32, p.line_hair)),
            )
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("LUNAR LIGHT")
                        .size(16.0)
                        .strong()
                        .color(p.text_primary),
                );
                ui.add_space(18.0);

                // Active Search nav pill
                Frame::new()
                    .fill(p.accent_with_alpha(52))
                    .stroke(Stroke::new(1.0_f32, p.accent_with_alpha(120)))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(Margin::symmetric(13, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(
                            RichText::new("🔍  検索")
                                .size(14.0)
                                .strong()
                                .color(p.text_primary),
                        );
                    });

                ui.add_space(22.0);
                ui.label(
                    RichText::new("APPEARANCE")
                        .size(10.5)
                        .strong()
                        .color(p.text_sub),
                );
                ui.add_space(8.0);

                let theme_label = match self.settings.theme {
                    ThemeMode::Dark => "🌙  ダークテーマ",
                    ThemeMode::Light => "☀  ライトテーマ",
                };
                if ui
                    .add_sized(
                        Vec2::new(ui.available_width(), 34.0),
                        egui::Button::new(RichText::new(theme_label).size(12.5).color(p.text_primary))
                            .fill(p.card_bg)
                            .stroke(Stroke::new(1.0_f32, p.line_hair))
                            .corner_radius(CornerRadius::same(10)),
                    )
                    .clicked()
                {
                    self.settings.theme = match self.settings.theme {
                        ThemeMode::Dark => ThemeMode::Light,
                        ThemeMode::Light => ThemeMode::Dark,
                    };
                    self.save_settings();
                }

                ui.add_space(6.0);

                let lw_label = if self.settings.lightweight_mode {
                    "⚡  軽量モード: ON"
                } else {
                    "✨  軽量モード: OFF"
                };
                let lw_fill = if self.settings.lightweight_mode {
                    p.accent_with_alpha(48)
                } else {
                    p.card_bg
                };
                if ui
                    .add_sized(
                        Vec2::new(ui.available_width(), 34.0),
                        egui::Button::new(RichText::new(lw_label).size(12.5).color(p.text_primary))
                            .fill(lw_fill)
                            .stroke(Stroke::new(1.0_f32, p.line_hair))
                            .corner_radius(CornerRadius::same(10)),
                    )
                    .clicked()
                {
                    self.settings.lightweight_mode = !self.settings.lightweight_mode;
                    self.save_settings();
                }

                // Bottom footer: Tonight's Moon Phase + Disk Cache stats
                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    if let Some(ref dc) = self.audio_cache {
                        let st = dc.stats();
                        let mb = st.total_bytes as f64 / (1024.0 * 1024.0);
                        ui.label(
                            RichText::new(format!("キャッシュ: {}曲 / {:.1} MB", st.entries, mb))
                                .size(11.0)
                                .color(p.text_sub),
                        );
                        ui.add_space(4.0);
                    }
                    let (phase_name, illum) = compute_lunar_phase();
                    ui.label(
                        RichText::new(format!("{} — 照明 {}%", phase_name, illum))
                            .size(11.0)
                            .color(p.text_sub),
                    );
                });
            });
    }

    fn render_top_bar(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        egui::TopBottomPanel::top("top_bar")
            .exact_height(56.0)
            .frame(
                Frame::new()
                    .fill(p.topbar_bg)
                    .inner_margin(Margin::symmetric(18, 10))
                    .stroke(Stroke::new(1.0_f32, p.line_hair)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    let avail = ui.available_width();
                    let input_w = (avail - 210.0).min(460.0).max(180.0);

                    Frame::new()
                        .fill(p.glass_input_bg)
                        .stroke(Stroke::new(1.0_f32, p.line_hair))
                        .corner_radius(CornerRadius::same(17))
                        .inner_margin(Margin::symmetric(12, 4))
                        .show(ui, |ui| {
                            let resp = ui.add_sized(
                                Vec2::new(input_w, 24.0),
                                TextEdit::singleline(&mut self.query)
                                    .frame(false)
                                    .hint_text("曲名・アーティスト名で検索..."),
                            );
                            let enter_pressed =
                                resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                            if enter_pressed {
                                self.trigger_search(ctx);
                            }
                        });

                    let search_btn = egui::Button::new(
                        RichText::new("検索")
                            .size(13.0)
                            .strong()
                            .color(p.text_primary),
                    )
                    .fill(p.card_bg)
                    .stroke(Stroke::new(1.0_f32, p.line_hair))
                    .corner_radius(CornerRadius::same(16))
                    .min_size(Vec2::new(68.0, 32.0));

                    if ui.add(search_btn).clicked() {
                        self.trigger_search(ctx);
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let q_label = format!("キュー ({})", self.queue.items.len());
                        let q_fill = if self.show_queue {
                            p.accent_with_alpha(58)
                        } else {
                            p.card_bg
                        };
                        let q_stroke = if self.show_queue {
                            Stroke::new(1.0_f32, p.accent)
                        } else {
                            Stroke::new(1.0_f32, p.line_hair)
                        };
                        let q_btn = egui::Button::new(
                            RichText::new(q_label).size(12.5).strong().color(p.text_primary),
                        )
                        .fill(q_fill)
                        .stroke(q_stroke)
                        .corner_radius(CornerRadius::same(16))
                        .min_size(Vec2::new(96.0, 32.0));

                        if ui.add(q_btn).clicked() {
                            self.show_queue = !self.show_queue;
                        }
                    });
                });
            });
    }

    fn render_queue_panel(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        egui::SidePanel::right("queue_panel")
            .exact_width(340.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(p.sidepanel_bg)
                    .inner_margin(Margin::symmetric(14, 14))
                    .stroke(Stroke::new(1.0_f32, p.line_hair)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format!("再生キュー ({})", self.queue.items.len()))
                            .size(15.5)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(RichText::new("✕").size(13.0).color(p.text_sub))
                                    .fill(Color32::TRANSPARENT)
                                    .min_size(Vec2::new(26.0, 26.0)),
                            )
                            .clicked()
                        {
                            self.show_queue = false;
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("クリア").size(11.5).color(p.text_sub),
                                )
                                .fill(p.card_bg)
                                .corner_radius(CornerRadius::same(12))
                                .min_size(Vec2::new(56.0, 26.0)),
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
                        .size(11.0)
                        .color(p.text_sub),
                );
                ui.add_space(10.0);

                if self.queue.items.is_empty() {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            RichText::new("キューは空です")
                                .size(13.0)
                                .color(p.text_sub),
                        );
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
                        let is_being_dragged = self.drag_queue_idx == Some(idx);

                        let fill = if is_current {
                            p.accent_with_alpha(46)
                        } else if is_being_dragged {
                            p.accent_with_alpha(28)
                        } else {
                            p.card_bg
                        };
                        let stroke = if is_current {
                            Stroke::new(1.0_f32, p.accent)
                        } else {
                            Stroke::new(1.0_f32, p.line_hair)
                        };

                        let thumb = track
                            .thumbnail_url
                            .as_deref()
                            .and_then(|u| self.artwork.thumbnail(u, ctx));

                        let row_resp = Frame::new()
                            .fill(fill)
                            .stroke(stroke)
                            .corner_radius(CornerRadius::same(10))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    let idx_label = if is_current {
                                        "▶".to_string()
                                    } else {
                                        format!("{}", idx + 1)
                                    };
                                    ui.label(
                                        RichText::new(idx_label)
                                            .size(11.5)
                                            .strong()
                                            .color(if is_current { p.accent } else { p.text_sub }),
                                    );

                                    paint_thumb_box(ui, thumb.as_ref(), Vec2::splat(36.0), 6.0, p);
                                    ui.add_space(6.0);

                                    ui.vertical(|ui| {
                                        ui.set_max_width(175.0);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&track.title)
                                                    .size(13.0)
                                                    .strong()
                                                    .color(if is_current {
                                                        p.accent
                                                    } else {
                                                        p.text_primary
                                                    }),
                                            )
                                            .truncate(),
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(track.artists_display())
                                                    .size(11.0)
                                                    .color(p.text_sub),
                                            )
                                            .truncate(),
                                        );
                                    });

                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui
                                            .add(
                                                egui::Button::new(
                                                    RichText::new("✕")
                                                        .size(11.0)
                                                        .color(p.text_sub),
                                                )
                                                .fill(Color32::TRANSPARENT)
                                                .min_size(Vec2::new(22.0, 22.0)),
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

                        if row_resp.drag_started() {
                            self.drag_queue_idx = Some(idx);
                        }
                        if let (Some(_dragging), Some(pos)) = (self.drag_queue_idx, pointer_pos) {
                            if row_resp.rect.contains(pos) {
                                drop_target = Some(idx);
                                ui.painter().line_segment(
                                    [
                                        Pos2::new(row_resp.rect.left() + 6.0, row_resp.rect.top()),
                                        Pos2::new(row_resp.rect.right() - 6.0, row_resp.rect.top()),
                                    ],
                                    Stroke::new(2.0_f32, p.accent),
                                );
                            }
                        }
                        if row_resp.clicked() && self.drag_queue_idx.is_none() {
                            jump_idx = Some(idx);
                        }

                        ui.add_space(6.0);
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
    }

    fn render_main_content(
        &mut self,
        ctx: &egui::Context,
        p: &ThemePalette,
        snap: &PlaybackSnapshot,
    ) {
        let mut action_play: Option<Track> = None;
        let mut action_play_next: Option<Track> = None;
        let mut action_enqueue: Option<Track> = None;

        egui::CentralPanel::default()
            .frame(Frame::new().fill(Color32::TRANSPARENT).inner_margin(Margin::symmetric(24, 16)))
            .show(ctx, |ui| {
                let tracks_opt: Option<Result<Vec<Track>, String>> = {
                    let st = self.search_state.lock().unwrap();
                    match &*st {
                        SearchState::Idle => {
                            ui.centered_and_justified(|ui| {
                                ui.label(
                                    RichText::new("YouTube Music から楽曲を検索して再生します")
                                        .size(15.0)
                                        .color(p.text_sub),
                                );
                            });
                            None
                        }
                        SearchState::Loading => {
                            ui.horizontal(|ui| {
                                ui.spinner();
                                ui.add_space(8.0);
                                ui.label(RichText::new("検索中...").size(14.0).color(p.text_sub));
                            });
                            None
                        }
                        SearchState::Error(err) => Some(Err(err.clone())),
                        SearchState::Results(tracks) => Some(Ok(tracks.clone())),
                    }
                };

                let Some(res) = tracks_opt else {
                    return;
                };

                match res {
                    Err(err) => {
                        ui.label(
                            RichText::new(format!("検索エラー: {}", err))
                                .size(14.0)
                                .color(p.error_text),
                        );
                    }
                    Ok(tracks) if tracks.is_empty() => {
                        ui.label(
                            RichText::new("検索結果が見つかりませんでした。")
                                .size(14.0)
                                .color(p.text_sub),
                        );
                    }
                    Ok(tracks) => {
                        ui.label(
                            RichText::new(format!("検索結果 ({} 件)", tracks.len()))
                                .size(13.0)
                                .strong()
                                .color(p.text_sub),
                        );
                        ui.add_space(10.0);

                        let playing_id = snap.current_track.as_ref().map(|t| t.id.as_str());

                        ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                            for (idx, track) in tracks.iter().enumerate() {
                                let is_active = playing_id == Some(track.id.as_str());
                                let card_fill = if is_active {
                                    p.accent_with_alpha(40)
                                } else {
                                    p.card_bg
                                };
                                let card_stroke = if is_active {
                                    Stroke::new(1.0_f32, p.accent)
                                } else {
                                    Stroke::new(1.0_f32, p.line_hair)
                                };

                                let thumb = track
                                    .thumbnail_url
                                    .as_deref()
                                    .and_then(|u| self.artwork.thumbnail(u, ctx));

                                let resp = Frame::new()
                                    .fill(card_fill)
                                    .stroke(card_stroke)
                                    .corner_radius(CornerRadius::same(12))
                                    .inner_margin(Margin::symmetric(12, 9))
                                    .show(ui, |ui| {
                                        ui.set_width(ui.available_width());
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(format!("{:>2}", idx + 1))
                                                    .size(12.5)
                                                    .color(if is_active { p.accent } else { p.text_sub }),
                                            );
                                            ui.add_space(8.0);

                                            paint_thumb_box(
                                                ui,
                                                thumb.as_ref(),
                                                Vec2::splat(44.0),
                                                8.0,
                                                p,
                                            );
                                            ui.add_space(10.0);

                                            ui.vertical(|ui| {
                                                ui.set_max_width((ui.available_width() - 210.0).max(140.0));
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(&track.title)
                                                            .size(14.5)
                                                            .strong()
                                                            .color(if is_active {
                                                                p.accent
                                                            } else {
                                                                p.text_primary
                                                            }),
                                                    )
                                                    .truncate(),
                                                );
                                                let sub = match &track.album {
                                                    Some(alb) => {
                                                        format!("{}  •  {}", track.artists_display(), alb)
                                                    }
                                                    None => track.artists_display(),
                                                };
                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(sub)
                                                            .size(12.0)
                                                            .color(p.text_sub),
                                                    )
                                                    .truncate(),
                                                );
                                            });

                                            ui.with_layout(
                                                Layout::right_to_left(Align::Center),
                                                |ui| {
                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                RichText::new("+")
                                                                    .size(12.5)
                                                                    .color(p.text_primary),
                                                            )
                                                            .fill(p.card_bg)
                                                            .stroke(Stroke::new(1.0_f32, p.line_hair))
                                                            .corner_radius(CornerRadius::same(12))
                                                            .min_size(Vec2::new(28.0, 26.0)),
                                                        )
                                                        .on_hover_text("キュー末尾に追加")
                                                        .clicked()
                                                    {
                                                        action_enqueue = Some(track.clone());
                                                    }

                                                    if ui
                                                        .add(
                                                            egui::Button::new(
                                                                RichText::new("次へ")
                                                                    .size(11.5)
                                                                    .color(p.text_primary),
                                                            )
                                                            .fill(p.card_bg)
                                                            .stroke(Stroke::new(1.0_f32, p.line_hair))
                                                            .corner_radius(CornerRadius::same(12))
                                                            .min_size(Vec2::new(44.0, 26.0)),
                                                        )
                                                        .on_hover_text("次に再生")
                                                        .clicked()
                                                    {
                                                        action_play_next = Some(track.clone());
                                                    }

                                                    ui.add_space(6.0);
                                                    let dur_str = track
                                                        .duration_secs
                                                        .map(format_duration)
                                                        .unwrap_or_else(|| "--:--".to_string());
                                                    ui.label(
                                                        RichText::new(dur_str)
                                                            .size(12.0)
                                                            .color(p.text_sub),
                                                    );
                                                },
                                            );
                                        });
                                    })
                                    .response
                                    .interact(Sense::click());

                                if resp.clicked() {
                                    action_play = Some(track.clone());
                                }
                                ui.add_space(6.0);
                            }
                        });
                    }
                }
            });

        if let Some(track) = action_play {
            self.play_track_now(track);
        }
        if let Some(track) = action_play_next {
            self.play_next_in_queue(track);
        }
        if let Some(track) = action_enqueue {
            self.enqueue_track(track);
        }
    }

    fn render_player_bar(
        &mut self,
        ctx: &egui::Context,
        p: &ThemePalette,
        snap: &PlaybackSnapshot,
    ) {
        egui::TopBottomPanel::bottom("player_bar")
            .exact_height(94.0)
            .frame(
                Frame::new()
                    .fill(p.playerbar_bg)
                    .inner_margin(Margin::symmetric(16, 10))
                    .stroke(Stroke::new(1.0_f32, p.line_hair)),
            )
            .show(ctx, |ui| {
                let dur = snap.duration_secs.max(1.0);
                let mut slider_val = self
                    .seek_drag_secs
                    .unwrap_or(snap.position_secs)
                    .clamp(0.0, dur);

                // Seek bar row
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(format_duration(slider_val as u64))
                            .size(11.5)
                            .color(p.text_sub),
                    );
                    let slider_w = (ui.available_width() - 52.0).max(120.0);
                    let resp = ui.add_sized(
                        Vec2::new(slider_w, 16.0),
                        egui::Slider::new(&mut slider_val, 0.0..=dur)
                            .show_value(false)
                            .trailing_fill(true),
                    );
                    if resp.dragged() {
                        self.seek_drag_secs = Some(slider_val);
                    }
                    if resp.drag_stopped() || (resp.clicked() && !resp.dragged()) {
                        self.engine.seek(slider_val);
                        self.seek_drag_secs = None;
                    }
                    ui.label(
                        RichText::new(format_duration(snap.duration_secs as u64))
                            .size(11.5)
                            .color(p.text_sub),
                    );
                });

                ui.add_space(6.0);

                // Controls row
                ui.horizontal(|ui| {
                    let art_tex = self.artwork.current_art_tex().cloned();
                    paint_thumb_box(ui, art_tex.as_ref(), Vec2::splat(48.0), 10.0, p);
                    ui.add_space(8.0);

                    // Left: Track info
                    ui.vertical(|ui| {
                        ui.set_max_width(320.0);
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
                            let status_detail = match &snap.status {
                                PlaybackStatus::Loading => "読み込み中...".to_string(),
                                PlaybackStatus::Error(err) => format!("エラー: {}", err),
                                _ => format!(
                                    "{}  •  {}  •  バッファ {:.1}s",
                                    track.artists_display(),
                                    snap.codec_label,
                                    snap.buffered_secs,
                                ),
                            };
                            let detail_color = if matches!(snap.status, PlaybackStatus::Error(_)) {
                                p.error_text
                            } else {
                                p.text_sub
                            };
                            ui.add(
                                egui::Label::new(
                                    RichText::new(status_detail).size(11.5).color(detail_color),
                                )
                                .truncate(),
                            );
                        } else {
                            ui.label(
                                RichText::new("再生中の曲はありません")
                                    .size(13.5)
                                    .color(p.text_sub),
                            );
                            ui.label(
                                RichText::new("上の検索バーから曲を検索してクリックしてください")
                                    .size(11.5)
                                    .color(p.text_sub),
                            );
                        }
                    });

                    // Right & Transport controls
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut vol = snap.volume * 100.0;
                        let vol_resp = ui.add_sized(
                            Vec2::new(105.0, 18.0),
                            egui::Slider::new(&mut vol, 0.0..=100.0)
                                .show_value(false)
                                .trailing_fill(true),
                        );
                        if vol_resp.changed() {
                            let v = vol / 100.0;
                            self.engine.set_volume(v);
                            self.settings.volume = v;
                        }
                        if vol_resp.drag_stopped() {
                            self.save_settings();
                        }

                        let mute_label = if snap.muted { "🔇" } else { "🔊" };
                        if ui.button(mute_label).clicked() {
                            self.engine.toggle_mute();
                        }

                        ui.add_space(12.0);

                        // Repeat button
                        let rep_label = format!("🔁 {}", self.queue.repeat.label());
                        let rep_active = self.queue.repeat != llm_core::RepeatMode::Off;
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(rep_label).size(11.5).color(if rep_active {
                                        p.accent
                                    } else {
                                        p.text_sub
                                    }),
                                )
                                .fill(p.card_bg)
                                .corner_radius(CornerRadius::same(12))
                                .min_size(Vec2::new(54.0, 28.0)),
                            )
                            .clicked()
                        {
                            self.queue.repeat = self.queue.repeat.next();
                            self.sync_prefetch();
                        }

                        // Shuffle button
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("🔀").size(13.0).color(if self.queue.shuffle {
                                        p.accent
                                    } else {
                                        p.text_sub
                                    }),
                                )
                                .fill(p.card_bg)
                                .corner_radius(CornerRadius::same(12))
                                .min_size(Vec2::new(32.0, 28.0)),
                            )
                            .on_hover_text("シャッフル")
                            .clicked()
                        {
                            self.queue.shuffle = !self.queue.shuffle;
                        }

                        // Next button
                        if ui
                            .add_enabled(
                                !self.queue.items.is_empty(),
                                egui::Button::new(
                                    RichText::new("⏭").size(14.0).color(p.text_primary),
                                )
                                .fill(p.card_bg)
                                .corner_radius(CornerRadius::same(14))
                                .min_size(Vec2::new(34.0, 30.0)),
                            )
                            .clicked()
                        {
                            self.play_next_track();
                        }

                        // Play / Pause pill
                        let play_label = match snap.status {
                            PlaybackStatus::Playing => "⏸ 一時停止",
                            PlaybackStatus::Loading => "⏳ 読込中",
                            _ => "▶ 再生",
                        };
                        let play_btn = egui::Button::new(
                            RichText::new(play_label)
                                .size(13.0)
                                .strong()
                                .color(p.button_text_on_accent),
                        )
                        .fill(p.accent)
                        .corner_radius(CornerRadius::same(16))
                        .min_size(Vec2::new(92.0, 32.0));

                        if ui.add_enabled(snap.current_track.is_some(), play_btn).clicked() {
                            self.engine.play_or_pause();
                        }

                        // Prev button
                        if ui
                            .add_enabled(
                                !self.queue.items.is_empty(),
                                egui::Button::new(
                                    RichText::new("⏮").size(14.0).color(p.text_primary),
                                )
                                .fill(p.card_bg)
                                .corner_radius(CornerRadius::same(14))
                                .min_size(Vec2::new(34.0, 30.0)),
                            )
                            .clicked()
                        {
                            self.play_prev_track();
                        }
                    });
                });
            });
    }
}

fn paint_thumb_box(
    ui: &mut egui::Ui,
    tex: Option<&TextureHandle>,
    size: Vec2,
    radius: f32,
    p: &ThemePalette,
) {
    let (rect, _resp) = ui.allocate_exact_size(size, Sense::hover());
    let cr = CornerRadius::same(radius.round() as u8);
    if let Some(t) = tex {
        ui.painter().image(
            t.id(),
            rect,
            Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
        ui.painter()
            .rect_stroke(rect, cr, Stroke::new(1.0_f32, p.line_hair), egui::StrokeKind::Inside);
    } else {
        ui.painter().rect_filled(rect, cr, p.card_bg);
        ui.painter()
            .rect_stroke(rect, cr, Stroke::new(1.0_f32, p.line_hair), egui::StrokeKind::Inside);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "♪",
            egui::FontId::proportional(size.y * 0.42),
            p.text_sub,
        );
    }
}
