use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::{
    Align, Color32, CornerRadius, Frame, Key, Layout, Margin, Pos2, Rect, RichText, ScrollArea,
    Sense, Stroke, StrokeKind, TextEdit, TextureHandle, Vec2,
};
use llm_audio::AudioEngine;
use llm_core::{
    format_duration, AppSettings, PlaybackSnapshot, PlaybackStatus, QueueState, RepeatMode,
    ThemeMode, Track,
};
use llm_storage::{DiskLruCache, ImageDiskCache, SettingsStore};
use llm_ytm::YtmClient;
use tokio::runtime::Handle;

use crate::artwork::ArtworkManager;
use crate::icons::{
    icon_button, paint_close_icon, paint_lunar_brand_icon, paint_moon_phase_disc, paint_next_icon,
    paint_pause_icon, paint_play_icon, paint_prev_icon, paint_queue_icon, paint_repeat_icon,
    paint_search_icon, paint_settings_icon, paint_shuffle_icon, paint_volume_icon,
};
use crate::theme::{
    apply_egui_visuals, compute_lunar_phase, paint_ambient_backdrop, AmbientBackdropCache,
    ThemePalette,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActiveView {
    Search,
    Settings,
}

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
    bg_cache: AmbientBackdropCache,
    active_view: ActiveView,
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
            bg_cache: AmbientBackdropCache::default(),
            active_view: ActiveView::Search,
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

    fn trigger_search(&mut self, ctx: &egui::Context) {
        let query = self.query.trim().to_string();
        if query.is_empty() {
            return;
        }
        self.active_view = ActiveView::Search;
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

        // Left Sidebar (228px, LunarMusic glass style)
        self.render_sidebar(ctx, &palette);

        // Bottom Player Bar (72px, LunarMusic #miniPlayer style)
        self.render_player_bar(ctx, &palette, &snap);

        // Top Toolbar (48px, LunarMusic #toolbar style)
        self.render_top_bar(ctx, &palette);

        // Right Queue Side Panel (340px, LunarMusic #sidePanel style)
        if self.show_queue {
            self.render_queue_panel(ctx, &palette);
        }

        // Main Content Area (transparent over ambient backdrop)
        self.render_main_content(ctx, &palette, &snap);
    }
}

impl LunarApp {
    fn render_sidebar(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let resp = egui::SidePanel::left("sidebar")
            .exact_width(228.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(p.sidebar_bg)
                    .inner_margin(Margin::symmetric(14, 18)),
            )
            .show(ctx, |ui| {
                // Brand row: crescent + play icon + "Lunar"
                ui.horizontal(|ui| {
                    ui.add_space(6.0);
                    let (icon_rect, _) = ui.allocate_exact_size(Vec2::splat(22.0), Sense::hover());
                    paint_lunar_brand_icon(ui.painter(), icon_rect);
                    ui.add_space(8.0);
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
                    "Search",
                    self.active_view == ActiveView::Search,
                    p,
                    paint_search_icon,
                )
                .clicked()
                {
                    self.active_view = ActiveView::Search;
                }
                ui.add_space(4.0);

                if nav_item_button(
                    ui,
                    "Settings",
                    self.active_view == ActiveView::Settings,
                    p,
                    paint_settings_icon,
                )
                .clicked()
                {
                    self.active_view = ActiveView::Settings;
                }

                // Bottom footer: Lunar phase + Unofficial client
                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    ui.label(
                        RichText::new("Unofficial client")
                            .size(11.0)
                            .color(p.text_sub),
                    );
                    ui.add_space(6.0);

                    let (phase_name, illum) = compute_lunar_phase();
                    ui.horizontal(|ui| {
                        let (disc_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                        paint_moon_phase_disc(
                            ui.painter(),
                            disc_rect,
                            illum,
                            p.mode == ThemeMode::Light,
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!("{} · {}%", phase_name, illum))
                                .size(11.5)
                                .color(p.text_sub),
                        );
                    });
                });
            });

        // Right-edge 1px hairline border
        let r = resp.response.rect;
        ctx.layer_painter(egui::LayerId::background()).line_segment(
            [Pos2::new(r.right(), r.top()), Pos2::new(r.right(), r.bottom())],
            Stroke::new(1.0_f32, p.line_hair),
        );
    }

    fn render_top_bar(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let resp = egui::TopBottomPanel::top("top_bar")
            .exact_height(48.0)
            .frame(
                Frame::new()
                    .fill(p.topbar_bg)
                    .inner_margin(Margin::symmetric(16, 8)),
            )
            .show(ctx, |ui| {
                let mut submit_search = false;
                ui.horizontal_centered(|ui| {
                    let avail = ui.available_width();
                    let input_w = (avail - 130.0).min(460.0).max(180.0);

                    // Glass pill search input (.glass-input)
                    Frame::new()
                        .fill(p.glass_input_bg)
                        .stroke(Stroke::new(1.0_f32, p.line_hair))
                        .corner_radius(CornerRadius::same(16))
                        .inner_margin(Margin::symmetric(12, 4))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                let (icon_rect, _) =
                                    ui.allocate_exact_size(Vec2::splat(15.0), Sense::hover());
                                paint_search_icon(ui.painter(), icon_rect, p.text_sub);
                                ui.add_space(6.0);

                                let resp = ui.add_sized(
                                    Vec2::new((input_w - 28.0).max(120.0), 22.0),
                                    TextEdit::singleline(&mut self.query)
                                        .frame(false)
                                        .hint_text("曲・アーティスト・アルバムを検索"),
                                );
                                if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                    submit_search = true;
                                }
                            });
                        });

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let q_count = self.queue.items.len();
                        let q_label = if q_count > 0 {
                            format!("キュー ({})", q_count)
                        } else {
                            "キュー".to_string()
                        };
                        let q_fill = if self.show_queue {
                            p.accent_with_alpha(48)
                        } else {
                            p.card_bg
                        };
                        let q_stroke = if self.show_queue {
                            Stroke::new(1.0_f32, p.accent)
                        } else {
                            Stroke::new(1.0_f32, p.line_hair)
                        };
                        let q_btn = egui::Button::new(
                            RichText::new(q_label).size(12.5).color(p.text_primary),
                        )
                        .fill(q_fill)
                        .stroke(q_stroke)
                        .corner_radius(CornerRadius::same(16))
                        .min_size(Vec2::new(76.0, 30.0));

                        if ui.add(q_btn).clicked() {
                            self.show_queue = !self.show_queue;
                        }
                    });
                });

                if submit_search {
                    self.trigger_search(ctx);
                }
            });

        // Bottom-edge 1px hairline border
        let r = resp.response.rect;
        ctx.layer_painter(egui::LayerId::background()).line_segment(
            [Pos2::new(r.left(), r.bottom()), Pos2::new(r.right(), r.bottom())],
            Stroke::new(1.0_f32, p.line_hair),
        );
    }

    fn render_queue_panel(&mut self, ctx: &egui::Context, p: &ThemePalette) {
        let resp = egui::SidePanel::right("queue_panel")
            .exact_width(340.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(p.sidepanel_bg)
                    .inner_margin(Margin::symmetric(16, 14)),
            )
            .show(ctx, |ui| {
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
                            Vec2::splat(28.0),
                            false,
                            "閉じる",
                            p,
                            paint_close_icon,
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
                                .stroke(Stroke::new(1.0_f32, p.line_hair))
                                .corner_radius(CornerRadius::same(14))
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
                            p.accent_with_alpha(40)
                        } else if is_being_dragged {
                            p.accent_with_alpha(26)
                        } else {
                            Color32::TRANSPARENT
                        };
                        let stroke = if is_current {
                            Stroke::new(1.0_f32, p.accent_with_alpha(115))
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
                            .corner_radius(CornerRadius::same(16))
                            .inner_margin(Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    paint_thumb_box(ui, thumb.as_ref(), Vec2::splat(40.0), 10.0, p);
                                    ui.add_space(8.0);

                                    ui.vertical(|ui| {
                                        ui.set_max_width(196.0);
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&track.title)
                                                    .size(13.5)
                                                    .strong()
                                                    .color(title_color),
                                            )
                                            .truncate(),
                                        );
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(track.artists_display())
                                                    .size(11.5)
                                                    .color(p.text_sub),
                                            )
                                            .truncate(),
                                        );
                                    });

                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if icon_button(
                                            ui,
                                            Vec2::splat(24.0),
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
                                CornerRadius::same(16),
                                Color32::from_rgba_unmultiplied(
                                    p.card_hover_bg.r(),
                                    p.card_hover_bg.g(),
                                    p.card_hover_bg.b(),
                                    18,
                                ),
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
        ctx.layer_painter(egui::LayerId::background()).line_segment(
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
        let mut action_play: Option<Track> = None;
        let mut action_play_next: Option<Track> = None;
        let mut action_enqueue: Option<Track> = None;

        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(Color32::TRANSPARENT)
                    .inner_margin(Margin::symmetric(28, 18)),
            )
            .show(ctx, |ui| match self.active_view {
                ActiveView::Settings => {
                    self.render_settings_view(ui, p);
                }
                ActiveView::Search => {
                    let tracks_opt: Option<Result<Vec<Track>, String>> = {
                        let st = self.search_state.lock().unwrap();
                        match &*st {
                            SearchState::Idle => {
                                ui.centered_and_justified(|ui| {
                                    ui.label(
                                        RichText::new(
                                            "上の検索バーから曲・アーティスト・アルバムを検索してください",
                                        )
                                        .size(14.5)
                                        .color(p.text_sub),
                                    );
                                });
                                None
                            }
                            SearchState::Loading => {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.add_space(8.0);
                                    ui.label(
                                        RichText::new("検索中...").size(14.0).color(p.text_sub),
                                    );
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
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new("検索結果")
                                        .size(22.0)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                ui.add_space(10.0);
                                ui.label(
                                    RichText::new(format!("{} 件", tracks.len()))
                                        .size(12.5)
                                        .color(p.text_sub),
                                );
                            });
                            ui.add_space(14.0);

                            let playing_id = snap.current_track.as_ref().map(|t| t.id.as_str());

                            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                                for (idx, track) in tracks.iter().enumerate() {
                                    let is_active = playing_id == Some(track.id.as_str());
                                    let row_fill = if is_active {
                                        p.accent_with_alpha(40)
                                    } else {
                                        Color32::TRANSPARENT
                                    };
                                    let row_stroke = if is_active {
                                        Stroke::new(1.0_f32, p.accent_with_alpha(115))
                                    } else {
                                        Stroke::NONE
                                    };

                                    let thumb = track
                                        .thumbnail_url
                                        .as_deref()
                                        .and_then(|u| self.artwork.thumbnail(u, ctx));

                                    let resp = Frame::new()
                                        .fill(row_fill)
                                        .stroke(row_stroke)
                                        .corner_radius(CornerRadius::same(12))
                                        .inner_margin(Margin::symmetric(12, 8))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(format!("{:>2}", idx + 1))
                                                        .size(12.5)
                                                        .color(if is_active {
                                                            p.accent
                                                        } else {
                                                            p.text_sub
                                                        }),
                                                );
                                                ui.add_space(10.0);

                                                paint_thumb_box(
                                                    ui,
                                                    thumb.as_ref(),
                                                    Vec2::splat(48.0),
                                                    10.0,
                                                    p,
                                                );
                                                ui.add_space(12.0);

                                                ui.vertical(|ui| {
                                                    ui.set_max_width(
                                                        (ui.available_width() - 210.0).max(140.0),
                                                    );
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(&track.title)
                                                                .size(15.0)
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
                                                        Some(alb) => format!(
                                                            "{}  •  {}",
                                                            track.artists_display(),
                                                            alb
                                                        ),
                                                        None => track.artists_display(),
                                                    };
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(sub)
                                                                .size(12.5)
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
                                                                .stroke(Stroke::new(
                                                                    1.0_f32,
                                                                    p.line_hair,
                                                                ))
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
                                                                .stroke(Stroke::new(
                                                                    1.0_f32,
                                                                    p.line_hair,
                                                                ))
                                                                .corner_radius(CornerRadius::same(12))
                                                                .min_size(Vec2::new(44.0, 26.0)),
                                                            )
                                                            .on_hover_text("次に再生")
                                                            .clicked()
                                                        {
                                                            action_play_next = Some(track.clone());
                                                        }

                                                        ui.add_space(10.0);
                                                        let dur_str = track
                                                            .duration_secs
                                                            .map(format_duration)
                                                            .unwrap_or_else(|| "--:--".to_string());
                                                        ui.label(
                                                            RichText::new(dur_str)
                                                                .size(12.5)
                                                                .color(p.text_sub),
                                                        );
                                                    },
                                                );
                                            });
                                        })
                                        .response
                                        .interact(Sense::click());

                                    if resp.hovered() && !is_active {
                                        ui.painter().rect_filled(
                                            resp.rect,
                                            CornerRadius::same(12),
                                            Color32::from_rgba_unmultiplied(
                                                p.card_hover_bg.r(),
                                                p.card_hover_bg.g(),
                                                p.card_hover_bg.b(),
                                                18,
                                            ),
                                        );
                                    }

                                    if resp.clicked() {
                                        action_play = Some(track.clone());
                                    }
                                    ui.add_space(4.0);
                                }
                            });
                        }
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

    fn render_settings_view(&mut self, ui: &mut egui::Ui, p: &ThemePalette) {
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
            .corner_radius(CornerRadius::same(14))
            .inner_margin(Margin::symmetric(18, 16))
            .show(ui, |ui| {
                ui.set_width(ui.available_width().min(560.0));
                ui.label(
                    RichText::new("外観 / テーマ")
                        .size(14.5)
                        .strong()
                        .color(p.text_primary),
                );
                ui.add_space(10.0);

                ui.horizontal(|ui| {
                    for (mode, label) in [
                        (ThemeMode::Dark, "ダークテーマ"),
                        (ThemeMode::Light, "ライトテーマ"),
                    ] {
                        let selected = self.settings.theme == mode;
                        let btn = egui::Button::new(
                            RichText::new(label).size(13.0).color(if selected {
                                p.button_text_on_accent
                            } else {
                                p.text_primary
                            }),
                        )
                        .fill(if selected { p.accent } else { p.card_bg })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if selected { p.accent } else { p.line_hair },
                        ))
                        .corner_radius(CornerRadius::same(14))
                        .min_size(Vec2::new(124.0, 32.0));

                        if ui.add(btn).clicked() && !selected {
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
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new(lw_label).size(12.5).color(p.text_primary),
                        )
                        .fill(if lw_selected {
                            p.accent_with_alpha(48)
                        } else {
                            p.card_bg
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if lw_selected { p.accent } else { p.line_hair },
                        ))
                        .corner_radius(CornerRadius::same(12))
                        .min_size(Vec2::new(320.0, 32.0)),
                    )
                    .clicked()
                {
                    self.settings.lightweight_mode = !self.settings.lightweight_mode;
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
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::symmetric(18, 16))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().min(560.0));
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("オーディオディスクキャッシュ")
                                    .size(14.5)
                                    .strong()
                                    .color(p.text_primary),
                            );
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
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new("キャッシュを削除")
                                            .size(12.5)
                                            .color(p.text_primary),
                                    )
                                    .fill(p.card_bg)
                                    .stroke(Stroke::new(1.0_f32, p.line_hair))
                                    .corner_radius(CornerRadius::same(12))
                                    .min_size(Vec2::new(120.0, 32.0)),
                                )
                                .clicked()
                            {
                                let _ = dc.clear();
                            }
                        });
                    });
                });
        }
    }

    fn render_player_bar(
        &mut self,
        ctx: &egui::Context,
        p: &ThemePalette,
        snap: &PlaybackSnapshot,
    ) {
        let resp = egui::TopBottomPanel::bottom("player_bar")
            .exact_height(72.0)
            .frame(
                Frame::new()
                    .fill(p.playerbar_bg)
                    .inner_margin(Margin::symmetric(18, 10)),
            )
            .show(ctx, |ui| {
                // 3-column balanced layout matching #miniPlayer
                let bar_rect = ui.max_rect();
                let dur = snap.duration_secs.max(1.0);
                let display_pos = self
                    .seek_drag_secs
                    .unwrap_or(snap.position_secs)
                    .clamp(0.0, dur);

                ui.horizontal_centered(|ui| {
                    let total_w = ui.available_width();
                    let side_w = ((total_w - 280.0) * 0.5).max(160.0);

                    // Left column: artwork + title/artist + time
                    ui.allocate_ui_with_layout(
                        Vec2::new(side_w, 50.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            let art_tex = self.artwork.current_art_tex().cloned();
                            paint_thumb_box(ui, art_tex.as_ref(), Vec2::splat(46.0), 10.0, p);
                            ui.add_space(10.0);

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
                                    let sub_color = if matches!(snap.status, PlaybackStatus::Error(_))
                                    {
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
                                            .size(11.5)
                                            .color(p.text_sub),
                                    );
                                }
                            });
                        },
                    );

                    // Center column: Shuffle, Prev, 44x44 Play/Pause, Next, Repeat
                    ui.allocate_ui_with_layout(
                        Vec2::new(260.0, 50.0),
                        Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.add_space(16.0);
                            if icon_button(
                                ui,
                                Vec2::splat(34.0),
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
                            let prev_resp = icon_button(
                                ui,
                                Vec2::splat(36.0),
                                false,
                                "前へ",
                                p,
                                paint_prev_icon,
                            );
                            if prev_resp.clicked() && has_queue {
                                self.play_prev_track();
                            }

                            // 44x44 circular Play/Pause button (.mini-play)
                            let (play_rect, play_resp) =
                                ui.allocate_exact_size(Vec2::splat(44.0), Sense::click());
                            let play_bg = if snap.current_track.is_some() {
                                if play_resp.hovered() {
                                    p.accent
                                } else {
                                    p.play_btn_bg
                                }
                            } else {
                                p.card_bg
                            };
                            let play_fg = if snap.current_track.is_some() {
                                if play_resp.hovered() {
                                    p.button_text_on_accent
                                } else {
                                    p.play_btn_fg
                                }
                            } else {
                                p.text_sub
                            };
                            ui.painter().circle_filled(play_rect.center(), 22.0, play_bg);
                            let icon_r = play_rect.shrink(11.0);
                            if matches!(snap.status, PlaybackStatus::Playing) {
                                paint_pause_icon(ui.painter(), icon_r, play_fg);
                            } else {
                                paint_play_icon(ui.painter(), icon_r, play_fg);
                            }
                            if play_resp.clicked() && snap.current_track.is_some() {
                                self.engine.play_or_pause();
                            }

                            let next_resp = icon_button(
                                ui,
                                Vec2::splat(36.0),
                                false,
                                "次へ",
                                p,
                                paint_next_icon,
                            );
                            if next_resp.clicked() && has_queue {
                                self.play_next_track();
                            }

                            let rep_active = self.queue.repeat != RepeatMode::Off;
                            let rep_one = self.queue.repeat == RepeatMode::One;
                            let rep_tip = match self.queue.repeat {
                                RepeatMode::Off => "リピート: オフ",
                                RepeatMode::All => "リピート: 全曲",
                                RepeatMode::One => "リピート: 1曲",
                            };
                            if icon_button(ui, Vec2::splat(34.0), rep_active, rep_tip, p, |pt, r, c| {
                                paint_repeat_icon(pt, r, c, rep_one);
                            })
                            .clicked()
                            {
                                self.queue.repeat = self.queue.repeat.next();
                                self.sync_prefetch();
                            }
                        },
                    );

                    // Right column: Volume slider, Mute, Queue icon
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut vol = snap.volume * 100.0;
                        let vol_resp = ui.add_sized(
                            Vec2::new(92.0, 16.0),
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

                        let muted = snap.muted;
                        if icon_button(
                            ui,
                            Vec2::splat(32.0),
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
                            Vec2::splat(32.0),
                            self.show_queue,
                            "キュー",
                            p,
                            paint_queue_icon,
                        )
                        .clicked()
                        {
                            self.show_queue = !self.show_queue;
                        }
                    });
                });

                let _ = bar_rect;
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
                            self.engine.seek(target_secs);
                            self.seek_drag_secs = None;
                        }
                    }
                }
                if seek_resp.drag_stopped() {
                    if let Some(target_secs) = self.seek_drag_secs.take() {
                        self.engine.seek(target_secs);
                    }
                }

                let track_rect = Rect::from_min_max(
                    Pos2::new(r.left(), r.top()),
                    Pos2::new(r.right(), r.top() + line_h),
                );
                ui.painter().rect_filled(track_rect, 0.0, p.line_hair);
                if snap.current_track.is_some() && frac > 0.0 {
                    let fill_rect = Rect::from_min_max(
                        track_rect.left_top(),
                        Pos2::new(r.left() + r.width() * frac as f32, track_rect.bottom()),
                    );
                    ui.painter().rect_filled(fill_rect, 0.0, p.accent);
                }
            });
    }
}

fn nav_item_button(
    ui: &mut egui::Ui,
    label: &str,
    active: bool,
    p: &ThemePalette,
    paint_icon: impl FnOnce(&egui::Painter, Rect, Color32),
) -> egui::Response {
    let width = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 44.0), Sense::click());
    let hovered = resp.hovered();

    let bg = if active {
        p.accent_with_alpha(58)
    } else if hovered {
        p.card_hover_bg
    } else {
        Color32::TRANSPARENT
    };
    if bg != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, CornerRadius::same(12), bg);
    }
    if active {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(12),
            Stroke::new(1.0_f32, p.accent_with_alpha(105)),
            StrokeKind::Inside,
        );
    }

    let fg = if active || hovered {
        p.text_primary
    } else {
        p.text_sub
    };
    let icon_rect = Rect::from_min_size(
        Pos2::new(rect.left() + 14.0, rect.center().y - 10.0),
        Vec2::splat(20.0),
    );
    paint_icon(ui.painter(), icon_rect, fg);

    ui.painter().text(
        Pos2::new(rect.left() + 46.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        egui::FontId::proportional(14.0),
        fg,
    );

    resp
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
            .rect_stroke(rect, cr, Stroke::new(1.0_f32, p.line_hair), StrokeKind::Inside);
    } else {
        ui.painter().rect_filled(rect, cr, p.card_bg);
        ui.painter()
            .rect_stroke(rect, cr, Stroke::new(1.0_f32, p.line_hair), StrokeKind::Inside);
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "♪",
            egui::FontId::proportional(size.y * 0.42),
            p.text_sub,
        );
    }
}
