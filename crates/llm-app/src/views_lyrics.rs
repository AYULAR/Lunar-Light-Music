use std::time::{Duration, Instant};

use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, RichText, ScrollArea, Sense, Stroke, Vec2,
};
use llm_core::{compute_active_lyric_index, format_duration, LyricsData};

use crate::icons::glass_pill_button;
use crate::theme::ThemePalette;

fn rgba(c: Color32, alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        c.r(),
        c.g(),
        c.b(),
        ((c.a() as f32) * alpha).clamp(0.0, 255.0) as u8,
    )
}

pub enum LyricsState {
    Idle,
    Loading,
    Loaded(LyricsData),
    Error(String),
}

pub enum LyricsPanelAction {
    None,
    SeekTo(f64),
    AdjustOffsetMs(i64),
    ResetOffset,
    Retry,
}

pub struct LyricsPanelContext<'a> {
    pub track_id: Option<&'a str>,
    pub pos_secs: f64,
    pub duration_secs: f64,
    pub offset_ms: i64,
    pub state: &'a LyricsState,
    pub last_active_idx: &'a mut Option<usize>,
    pub manual_scroll_at: &'a mut Option<Instant>,
    pub force_scroll: &'a mut bool,
}

pub fn format_offset_sec(offset_ms: i64) -> String {
    let sec = offset_ms as f64 / 1000.0;
    if offset_ms > 0 {
        format!("+{:.2}s", sec)
    } else if offset_ms < 0 {
        format!("{:.2}s", sec)
    } else {
        "0.00s".to_string()
    }
}

pub fn render_lyrics_panel_body(
    ui: &mut egui::Ui,
    p: &ThemePalette,
    ctx: LyricsPanelContext<'_>,
) -> LyricsPanelAction {
    let mut action = LyricsPanelAction::None;

    let Some(_track_id) = ctx.track_id else {
        ui.add_space(32.0);
        ui.vertical_centered(|ui| {
            ui.label(RichText::new("曲を再生してください").size(13.5).color(p.text_sub));
        });
        return action;
    };

    match ctx.state {
        LyricsState::Idle | LyricsState::Loading => {
            ui.add_space(16.0);
            let widths = [0.82, 0.64, 0.75, 0.48, 0.70, 0.58, 0.85, 0.52];
            for w in widths {
                let avail = ui.available_width();
                let (rect, _) =
                    ui.allocate_exact_size(Vec2::new(avail * w, 14.0), Sense::hover());
                ui.painter().rect_filled(
                    rect,
                    CornerRadius::same(7),
                    rgba(p.text_primary, 0.08),
                );
                ui.add_space(14.0);
            }
            return action;
        }
        LyricsState::Error(err) => {
            ui.add_space(24.0);
            ui.vertical_centered(|ui| {
                ui.label(
                    RichText::new(format!("歌詞の取得に失敗しました: {}", err))
                        .size(13.0)
                        .color(p.text_sub),
                );
                ui.add_space(10.0);
                if glass_pill_button(ui, 30.0, false, "", p, Some("再試行"), None).clicked() {
                    action = LyricsPanelAction::Retry;
                }
            });
            return action;
        }
        LyricsState::Loaded(data) => {
            if data.synced.is_empty() && data.plain.is_empty() {
                ui.add_space(28.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("歌詞が見つかりませんでした")
                            .size(13.5)
                            .color(p.text_sub),
                    );
                });
                return action;
            }

            let has_synced = !data.synced.is_empty();
            let active_idx = if has_synced {
                compute_active_lyric_index(&data.synced, ctx.pos_secs, ctx.offset_ms)
            } else {
                None
            };
            let active_changed = active_idx != *ctx.last_active_idx;
            if active_changed {
                *ctx.last_active_idx = active_idx;
            }

            // Sticky-style toolbar at top of lyrics panel
            Frame::new()
                .fill(rgba(p.card_bg, 0.90))
                .stroke(Stroke::new(1.0_f32, p.line_hair))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        let badge_label = if has_synced {
                            "同期歌詞"
                        } else {
                            "テキスト歌詞"
                        };
                        Frame::new()
                            .fill(rgba(p.text_primary, 0.08))
                            .corner_radius(CornerRadius::same(99))
                            .inner_margin(Margin::symmetric(8, 3))
                            .show(ui, |ui| {
                                ui.label(RichText::new(badge_label).size(11.0).color(p.text_sub));
                            });

                        if has_synced {
                            if glass_pill_button(
                                ui,
                                24.0,
                                false,
                                "歌詞を0.25秒早く表示",
                                p,
                                Some("−0.25s"),
                                None,
                            )
                            .clicked()
                            {
                                action = LyricsPanelAction::AdjustOffsetMs(-250);
                            }
                            let offset_str = format_offset_sec(ctx.offset_ms);
                            if glass_pill_button(
                                ui,
                                24.0,
                                ctx.offset_ms != 0,
                                "クリックでタイミング調整をリセット",
                                p,
                                Some(&offset_str),
                                None,
                            )
                            .clicked()
                            {
                                action = LyricsPanelAction::ResetOffset;
                            }
                            if glass_pill_button(
                                ui,
                                24.0,
                                false,
                                "歌詞を0.25秒遅く表示",
                                p,
                                Some("+0.25s"),
                                None,
                            )
                            .clicked()
                            {
                                action = LyricsPanelAction::AdjustOffsetMs(250);
                            }
                            if glass_pill_button(
                                ui,
                                24.0,
                                false,
                                "再生中の歌詞へスクロール",
                                p,
                                Some("現在位置へ"),
                                None,
                            )
                            .clicked()
                            {
                                *ctx.manual_scroll_at = None;
                                *ctx.force_scroll = true;
                            }
                        }
                    });
                });

            ui.add_space(10.0);

            let allow_auto_scroll = *ctx.force_scroll
                || (active_changed
                    && ctx
                        .manual_scroll_at
                        .map(|t| t.elapsed() > Duration::from_secs(4))
                        .unwrap_or(true));
            let should_scroll_now = *ctx.force_scroll || (active_changed && allow_auto_scroll);
            *ctx.force_scroll = false;

            let scroll_out = ScrollArea::vertical()
                .id_salt("lyrics_panel_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(16.0);
                    let width = ui.available_width();
                    if has_synced {
                        for (i, line) in data.synced.iter().enumerate() {
                            let is_active = active_idx == Some(i);
                            let target_raw = line.time_secs + (ctx.offset_ms as f64 / 1000.0);
                            let seek_target = if ctx.duration_secs > 0.0 {
                                target_raw.clamp(0.0, ctx.duration_secs)
                            } else {
                                target_raw.max(0.0)
                            };

                            let resp = Frame::new()
                                .fill(if is_active {
                                    rgba(p.accent, 0.16)
                                } else {
                                    Color32::TRANSPARENT
                                })
                                .corner_radius(CornerRadius::same(14))
                                .inner_margin(Margin::symmetric(12, 9))
                                .show(ui, |ui| {
                                    ui.set_width((width - 24.0).max(60.0));
                                    ui.with_layout(Layout::top_down(Align::Center), |ui| {
                                        let mut rt = RichText::new(&line.text)
                                            .size(if is_active { 16.5 } else { 15.0 })
                                            .color(if is_active {
                                                p.text_primary
                                            } else {
                                                rgba(p.text_sub, 0.72)
                                            });
                                        if is_active {
                                            rt = rt.strong();
                                        }
                                        ui.add(egui::Label::new(rt).wrap());
                                    });
                                })
                                .response
                                .interact(Sense::click());

                            let resp = resp.on_hover_text(format!(
                                "{} から再生",
                                format_duration(line.time_secs.max(0.0) as u64)
                            ));

                            if resp.hovered() {
                                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                            }

                            if resp.clicked() {
                                *ctx.manual_scroll_at = None;
                                *ctx.force_scroll = true;
                                action = LyricsPanelAction::SeekTo(seek_target);
                            }

                            if is_active && should_scroll_now {
                                resp.scroll_to_me(Some(Align::Center));
                            }
                            ui.add_space(4.0);
                        }
                    } else {
                        for line in &data.plain {
                            ui.with_layout(Layout::top_down(Align::Center), |ui| {
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(line).size(15.0).color(p.text_sub),
                                    )
                                    .wrap(),
                                );
                            });
                            ui.add_space(8.0);
                        }
                    }
                    ui.add_space(80.0);
                });

            // Detect user scroll wheel / drag inside lyrics panel
            if scroll_out.inner_rect.contains(
                ui.input(|i| i.pointer.hover_pos().unwrap_or(egui::Pos2::ZERO)),
            ) {
                let wheel = ui.input(|i| i.raw_scroll_delta.y.abs());
                if wheel > 1.0 {
                    *ctx.manual_scroll_at = Some(Instant::now());
                }
            }
        }
    }

    action
}
