use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use egui::{
    Align, Color32, CornerRadius, Frame, Key, Layout, Margin, RichText, ScrollArea, Stroke,
    TextEdit, Vec2,
};
use llm_audio::AudioEngine;
use llm_core::{format_duration, PlaybackStatus, Track};
use llm_ytm::YtmClient;
use tokio::runtime::Handle;

const BG_INK: Color32 = Color32::from_rgb(13, 12, 19);
const BG_SIDEBAR: Color32 = Color32::from_rgb(10, 9, 16);
const BG_PANEL: Color32 = Color32::from_rgb(21, 19, 32);
const BG_CARD_HOVER: Color32 = Color32::from_rgb(31, 28, 46);
const ACCENT: Color32 = Color32::from_rgb(167, 139, 250);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(246, 243, 255);
const TEXT_SUB: Color32 = Color32::from_rgb(158, 153, 181);
const LINE_HAIR: Color32 = Color32::from_rgba_premultiplied(255, 255, 255, 28);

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
    query: String,
    search_state: Arc<Mutex<SearchState>>,
    search_seq: Arc<AtomicU64>,
    verify_query: Option<String>,
    seek_drag_secs: Option<f64>,
    fonts_configured: bool,
}

impl LunarApp {
    pub fn new(rt: Handle, ytm: YtmClient, engine: AudioEngine) -> Self {
        let verify_query = std::env::var("LLM_VERIFY_QUERY")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        Self {
            rt,
            ytm,
            engine,
            query: String::new(),
            search_state: Arc::new(Mutex::new(SearchState::Idle)),
            search_seq: Arc::new(AtomicU64::new(0)),
            verify_query,
            seek_drag_secs: None,
            fonts_configured: false,
        }
    }

    fn apply_theme(ctx: &egui::Context) {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = BG_INK;
        visuals.window_fill = BG_PANEL;
        visuals.extreme_bg_color = BG_SIDEBAR;
        visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(167, 139, 250, 64);
        visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
        visuals.widgets.noninteractive.bg_fill = BG_PANEL;
        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
        visuals.widgets.inactive.bg_fill = Color32::from_rgb(28, 25, 42);
        visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
        visuals.widgets.hovered.bg_fill = BG_CARD_HOVER;
        visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
        visuals.widgets.active.bg_fill = Color32::from_rgb(45, 39, 68);
        visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
        ctx.set_visuals(visuals);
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
}

impl eframe::App for LunarApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.fonts_configured {
            crate::fonts::configure_japanese_fonts(ctx);
            Self::apply_theme(ctx);
            self.fonts_configured = true;
            if let Some(q) = self.verify_query.take() {
                self.query = q;
                self.trigger_search(ctx);
            }
        }

        let snap = self.engine.snapshot();
        if matches!(
            snap.status,
            PlaybackStatus::Loading | PlaybackStatus::Playing
        ) {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        // Global Space key for play/pause when not typing in search box
        if !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(Key::Space)) {
            self.engine.play_or_pause();
        }

        // Left Sidebar
        egui::SidePanel::left("sidebar")
            .exact_width(210.0)
            .resizable(false)
            .frame(
                Frame::new()
                    .fill(BG_SIDEBAR)
                    .inner_margin(Margin::symmetric(14, 18))
                    .stroke(Stroke::new(1.0_f32, LINE_HAIR)),
            )
            .show(ctx, |ui| {
                ui.label(
                    RichText::new("LUNAR LIGHT")
                        .size(16.0)
                        .strong()
                        .color(TEXT_PRIMARY),
                );
                ui.add_space(18.0);

                Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(167, 139, 250, 42))
                    .stroke(Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(167, 139, 250, 110)))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new("🔍  検索").size(14.0).strong().color(TEXT_PRIMARY));
                    });

                ui.with_layout(Layout::bottom_up(Align::LEFT), |ui| {
                    ui.label(
                        RichText::new("Phase 1 — Minimal Playback")
                            .size(11.0)
                            .color(TEXT_SUB),
                    );
                });
            });

        // Bottom Player Bar
        egui::TopBottomPanel::bottom("player_bar")
            .exact_height(92.0)
            .frame(
                Frame::new()
                    .fill(BG_SIDEBAR)
                    .inner_margin(Margin::symmetric(16, 10))
                    .stroke(Stroke::new(1.0_f32, LINE_HAIR)),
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
                            .color(TEXT_SUB),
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
                            .color(TEXT_SUB),
                    );
                });

                ui.add_space(6.0);

                // Controls row
                ui.horizontal(|ui| {
                    // Left: Track info
                    ui.vertical(|ui| {
                        ui.set_max_width(340.0);
                        if let Some(ref track) = snap.current_track {
                            ui.label(
                                RichText::new(&track.title)
                                    .size(14.0)
                                    .strong()
                                    .color(TEXT_PRIMARY),
                            );
                            let status_detail = match &snap.status {
                                PlaybackStatus::Loading => "読み込み中...".to_string(),
                                PlaybackStatus::Error(err) => format!("エラー: {}", err),
                                _ => format!(
                                    "{}  •  {}  •  バッファ {:.1}s  •  アンダーラン {}",
                                    track.artists_display(),
                                    snap.codec_label,
                                    snap.buffered_bytes_or_secs(&snap),
                                    snap.underrun_count
                                ),
                            };
                            let detail_color = if matches!(snap.status, PlaybackStatus::Error(_)) {
                                Color32::from_rgb(248, 113, 113)
                            } else {
                                TEXT_SUB
                            };
                            ui.label(RichText::new(status_detail).size(11.5).color(detail_color));
                        } else {
                            ui.label(
                                RichText::new("再生中の曲はありません")
                                    .size(13.5)
                                    .color(TEXT_SUB),
                            );
                            ui.label(
                                RichText::new("上の検索バーから曲を検索してクリックしてください")
                                    .size(11.5)
                                    .color(TEXT_SUB),
                            );
                        }
                    });

                    // Center: Play/Pause
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let mut vol = snap.volume * 100.0;
                        let vol_resp = ui.add_sized(
                            Vec2::new(110.0, 18.0),
                            egui::Slider::new(&mut vol, 0.0..=100.0)
                                .show_value(false)
                                .trailing_fill(true),
                        );
                        if vol_resp.changed() {
                            self.engine.set_volume(vol / 100.0);
                        }

                        let mute_label = if snap.muted { "🔇" } else { "🔊" };
                        if ui.button(mute_label).clicked() {
                            self.engine.toggle_mute();
                        }

                        ui.add_space(16.0);

                        let play_label = match snap.status {
                            PlaybackStatus::Playing => "⏸ 一時停止",
                            PlaybackStatus::Loading => "⏳ 読込中",
                            _ => "▶ 再生",
                        };
                        let play_btn = egui::Button::new(
                            RichText::new(play_label).size(13.5).strong().color(BG_INK),
                        )
                        .fill(ACCENT)
                        .corner_radius(CornerRadius::same(16))
                        .min_size(Vec2::new(96.0, 32.0));

                        if ui.add_enabled(snap.current_track.is_some(), play_btn).clicked() {
                            self.engine.play_or_pause();
                        }
                    });
                });
            });

        // Top Search Bar
        egui::TopBottomPanel::top("top_bar")
            .exact_height(60.0)
            .frame(
                Frame::new()
                    .fill(BG_INK)
                    .inner_margin(Margin::symmetric(20, 12))
                    .stroke(Stroke::new(1.0_f32, LINE_HAIR)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    let input_w = (ui.available_width() - 96.0).min(560.0).max(200.0);
                    let resp = ui.add_sized(
                        Vec2::new(input_w, 34.0),
                        TextEdit::singleline(&mut self.query)
                            .hint_text("曲名・アーティスト名で検索...")
                            .margin(Margin::symmetric(12, 8)),
                    );
                    let enter_pressed =
                        resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));

                    let search_btn = egui::Button::new(
                        RichText::new("検索").size(13.5).strong().color(TEXT_PRIMARY),
                    )
                    .fill(Color32::from_rgb(42, 37, 64))
                    .corner_radius(CornerRadius::same(10))
                    .min_size(Vec2::new(76.0, 34.0));

                    if ui.add(search_btn).clicked() || enter_pressed {
                        self.trigger_search(ctx);
                    }
                });
            });

        // Main Content Area
        egui::CentralPanel::default()
            .frame(Frame::new().fill(BG_INK).inner_margin(Margin::symmetric(24, 16)))
            .show(ctx, |ui| {
                let mut clicked_track: Option<Track> = None;

                let st = self.search_state.lock().unwrap();
                match &*st {
                    SearchState::Idle => {
                        ui.centered_and_justified(|ui| {
                            ui.label(
                                RichText::new("YouTube Music から楽曲を検索して再生します")
                                    .size(15.0)
                                    .color(TEXT_SUB),
                            );
                        });
                    }
                    SearchState::Loading => {
                        ui.horizontal(|ui| {
                            ui.spinner();
                            ui.add_space(8.0);
                            ui.label(RichText::new("検索中...").size(14.0).color(TEXT_SUB));
                        });
                    }
                    SearchState::Error(err) => {
                        ui.label(
                            RichText::new(format!("検索エラー: {}", err))
                                .size(14.0)
                                .color(Color32::from_rgb(248, 113, 113)),
                        );
                    }
                    SearchState::Results(tracks) => {
                        if tracks.is_empty() {
                            ui.label(
                                RichText::new("検索結果が見つかりませんでした。")
                                    .size(14.0)
                                    .color(TEXT_SUB),
                            );
                        } else {
                            ui.label(
                                RichText::new(format!("検索結果 ({} 件)", tracks.len()))
                                    .size(13.0)
                                    .strong()
                                    .color(TEXT_SUB),
                            );
                            ui.add_space(10.0);

                            let playing_id = snap.current_track.as_ref().map(|t| t.id.as_str());

                            ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                                for (idx, track) in tracks.iter().enumerate() {
                                    let is_active = playing_id == Some(track.id.as_str());
                                    let card_fill = if is_active {
                                        Color32::from_rgba_unmultiplied(167, 139, 250, 36)
                                    } else {
                                        BG_PANEL
                                    };
                                    let card_stroke = if is_active {
                                        Stroke::new(1.0_f32, ACCENT)
                                    } else {
                                        Stroke::new(1.0_f32, LINE_HAIR)
                                    };

                                    let resp = Frame::new()
                                        .fill(card_fill)
                                        .stroke(card_stroke)
                                        .corner_radius(CornerRadius::same(10))
                                        .inner_margin(Margin::symmetric(14, 10))
                                        .show(ui, |ui| {
                                            ui.set_width(ui.available_width());
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(format!("{:>2}", idx + 1))
                                                        .size(13.0)
                                                        .color(if is_active {
                                                            ACCENT
                                                        } else {
                                                            TEXT_SUB
                                                        }),
                                                );
                                                ui.add_space(10.0);

                                                ui.vertical(|ui| {
                                                    ui.label(
                                                        RichText::new(&track.title)
                                                            .size(14.5)
                                                            .strong()
                                                            .color(if is_active {
                                                                ACCENT
                                                            } else {
                                                                TEXT_PRIMARY
                                                            }),
                                                    );
                                                    let sub = match &track.album {
                                                        Some(alb) => {
                                                            format!("{}  •  {}", track.artists_display(), alb)
                                                        }
                                                        None => track.artists_display(),
                                                    };
                                                    ui.label(
                                                        RichText::new(sub)
                                                            .size(12.0)
                                                            .color(TEXT_SUB),
                                                    );
                                                });

                                                ui.with_layout(
                                                    Layout::right_to_left(Align::Center),
                                                    |ui| {
                                                        let dur_str = track
                                                            .duration_secs
                                                            .map(format_duration)
                                                            .unwrap_or_else(|| "--:--".to_string());
                                                        ui.label(
                                                            RichText::new(dur_str)
                                                                .size(12.5)
                                                                .color(TEXT_SUB),
                                                        );
                                                    },
                                                );
                                            });
                                        })
                                        .response
                                        .interact(egui::Sense::click());

                                    if resp.clicked() {
                                        clicked_track = Some(track.clone());
                                    }
                                    ui.add_space(6.0);
                                }
                            });
                        }
                    }
                }
                drop(st);

                if let Some(track) = clicked_track {
                    self.seek_drag_secs = None;
                    self.engine.play_track(track);
                }
            });
    }
}

trait SnapExt {
    fn buffered_bytes_or_secs(&self, snap: &llm_core::PlaybackSnapshot) -> f64;
}

impl SnapExt for llm_core::PlaybackSnapshot {
    fn buffered_bytes_or_secs(&self, snap: &llm_core::PlaybackSnapshot) -> f64 {
        snap.buffered_secs
    }
}
