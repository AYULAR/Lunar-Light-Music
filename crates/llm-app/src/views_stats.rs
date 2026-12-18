use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, Pos2, Rect, RichText, ScrollArea, Sense,
    Stroke, Vec2,
};
use llm_core::{format_listening_duration, ListeningStats, StatsRange, Track};

use crate::artwork::ArtworkManager;
use crate::icons::{glass_pill_button, paint_music_note_icon};
use crate::theme::{metrics, ThemePalette};

fn rgba(c: Color32, alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        c.r(),
        c.g(),
        c.b(),
        ((c.a() as f32) * alpha).clamp(0.0, 255.0) as u8,
    )
}

pub enum StatsAction {
    None,
    ChangeRange(StatsRange),
    ClearStats,
    PlayTrack(Track),
    OpenArtist {
        name: String,
        artist_id: Option<String>,
    },
}

const WEEKDAY_ORDER: [(usize, &str); 7] = [
    (1, "月"),
    (2, "火"),
    (3, "水"),
    (4, "木"),
    (5, "金"),
    (6, "土"),
    (0, "日"),
];

pub fn render_stats_view(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    artwork: &mut ArtworkManager,
    stats: Option<&ListeningStats>,
    current_range: StatsRange,
    confirm_clear: &mut bool,
) -> StatsAction {
    let mut action = StatsAction::None;

    ScrollArea::vertical()
        .id_salt("stats_view_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            // Toolbar: Range chips + Clear button
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for &range in StatsRange::all_variants() {
                    let active = range == current_range;
                    if glass_pill_button(ui, 30.0, active, "", p, Some(range.label()), None)
                        .clicked()
                        && !active
                    {
                        *confirm_clear = false;
                        action = StatsAction::ChangeRange(range);
                    }
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let has_data = stats.is_some_and(|s| s.total_plays > 0);
                    if *confirm_clear {
                        if glass_pill_button(ui, 30.0, false, "", p, Some("キャンセル"), None)
                            .clicked()
                        {
                            *confirm_clear = false;
                        }
                        if glass_pill_button(ui, 30.0, true, "", p, Some("本当にリセット"), None)
                            .clicked()
                        {
                            *confirm_clear = false;
                            action = StatsAction::ClearStats;
                        }
                    } else {
                        ui.add_enabled_ui(has_data, |ui| {
                            if glass_pill_button(
                                ui,
                                30.0,
                                false,
                                "",
                                p,
                                Some("統計をリセット"),
                                None,
                            )
                            .clicked()
                            {
                                *confirm_clear = true;
                            }
                        });
                    }
                });
            });

            ui.add_space(16.0);

            let Some(stats) = stats else {
                render_empty_card(ui, p);
                return;
            };
            if stats.total_plays == 0 {
                render_empty_card(ui, p);
                return;
            }

            // 1. 4-Column KPI Grid
            let avail_w = ui.available_width();
            let gap = 12.0;
            let kpi_cols = if avail_w >= 760.0 { 4 } else { 2 };
            let kpi_w = ((avail_w - gap * (kpi_cols as f32 - 1.0)) / kpi_cols as f32).max(140.0);

            let kpis = [
                (
                    "合計再生時間".to_string(),
                    format_listening_duration(stats.total_secs),
                    stats
                        .peak_hour
                        .map(|h| format!("ピーク時間帯 {}時台", h))
                        .unwrap_or_else(|| "ローカル計測".to_string()),
                ),
                (
                    "再生回数".to_string(),
                    format!("{} 回", stats.total_plays),
                    format!("{} 曲を再生", stats.unique_tracks),
                ),
                (
                    "聴いたアーティスト".to_string(),
                    format!("{} 組", stats.unique_artists),
                    stats
                        .top_artists
                        .first()
                        .map(|a| format!("1位: {}", a.artist_name))
                        .unwrap_or_else(|| "集計中".to_string()),
                ),
                (
                    "連続再生日数".to_string(),
                    format!("{} 日", stats.streak_days),
                    if stats.streak_days > 0 {
                        "毎日リスニング継続中".to_string()
                    } else {
                        "今日からスタート".to_string()
                    },
                ),
            ];

            for row_chunk in kpis.chunks(kpi_cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for (label, value, sub) in row_chunk {
                        ui.vertical(|ui| {
                            ui.set_width(kpi_w);
                            stats_card_frame(p).show(ui, |ui| {
                                ui.set_width((kpi_w - 36.0).max(100.0));
                                ui.label(RichText::new(label).size(12.0).color(p.text_sub));
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(value)
                                        .size(22.0)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(sub).size(12.0).color(p.text_sub),
                                    )
                                    .truncate(),
                                );
                            });
                        });
                    }
                });
                ui.add_space(12.0);
            }

            // 2. Charts Grid (Hourly 24h & Weekday 7d)
            let two_col = avail_w >= 760.0;
            let half_w = if two_col {
                (avail_w - 14.0) * 0.5
            } else {
                avail_w
            };

            if two_col {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    render_hourly_card(ui, p, stats, half_w);
                    render_weekday_card(ui, p, stats, half_w);
                });
            } else {
                render_hourly_card(ui, p, stats, half_w);
                ui.add_space(14.0);
                render_weekday_card(ui, p, stats, half_w);
            }

            ui.add_space(14.0);

            // 3. Rankings Grid (Top Tracks & Top Artists)
            if two_col {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 14.0;
                    if let Some(act) = render_top_tracks_card(ui, ctx, p, artwork, stats, half_w) {
                        action = act;
                    }
                    if let Some(act) = render_top_artists_card(ui, ctx, p, artwork, stats, half_w) {
                        action = act;
                    }
                });
            } else {
                if let Some(act) = render_top_tracks_card(ui, ctx, p, artwork, stats, half_w) {
                    action = act;
                }
                ui.add_space(14.0);
                if let Some(act) = render_top_artists_card(ui, ctx, p, artwork, stats, half_w) {
                    action = act;
                }
            }

            ui.add_space(20.0);
        });

    action
}

fn stats_card_frame(p: &ThemePalette) -> Frame {
    Frame::new()
        .fill(p.card_bg)
        .stroke(Stroke::new(1.0_f32, p.line_hair))
        .corner_radius(CornerRadius::same(metrics::SETTINGS_CARD_RADIUS))
        .inner_margin(Margin::symmetric(18, 16))
}

fn render_empty_card(ui: &mut egui::Ui, p: &ThemePalette) {
    stats_card_frame(p).show(ui, |ui| {
        ui.set_width((ui.available_width() - 36.0).max(200.0));
        ui.add_space(18.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new("まだリスニングデータがありません")
                    .size(16.0)
                    .strong()
                    .color(p.text_primary),
            );
            ui.add_space(6.0);
            ui.label(
                RichText::new(
                    "10秒以上再生した曲はこの端末内だけに自動記録され、外部には送信されません。",
                )
                .size(13.0)
                .color(p.text_sub),
            );
        });
        ui.add_space(18.0);
    });
}

fn render_card_head(ui: &mut egui::Ui, p: &ThemePalette, title: &str, meta: &str) {
    ui.horizontal(|ui| {
        let (bar, _) = ui.allocate_exact_size(Vec2::new(18.0, 3.0), Sense::hover());
        ui.painter()
            .rect_filled(bar, CornerRadius::same(2), p.accent);
        ui.label(RichText::new(title).size(14.5).strong().color(p.text_primary));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if !meta.is_empty() {
                ui.label(RichText::new(meta).size(12.0).color(p.text_sub));
            }
        });
    });
    ui.add_space(12.0);
}

fn render_hourly_card(ui: &mut egui::Ui, p: &ThemePalette, stats: &ListeningStats, card_w: f32) {
    ui.vertical(|ui| {
        ui.set_width(card_w);
        stats_card_frame(p).show(ui, |ui| {
            let inner_w = (card_w - 36.0).max(180.0);
            ui.set_width(inner_w);
        let meta = stats
            .peak_hour
            .map(|h| format!("よく聴く時間: {}時台", h))
            .unwrap_or_default();
        render_card_head(ui, p, "時間帯リズム", &meta);

        let max_val = stats.hourly_secs.iter().copied().max().unwrap_or(1).max(1);
        let chart_h = 112.0;
        let col_gap = 3.0;
        let col_w = ((inner_w - col_gap * 23.0) / 24.0).max(4.0);

        let (chart_rect, _) =
            ui.allocate_exact_size(Vec2::new(inner_w, chart_h + 18.0), Sense::hover());
        let painter = ui.painter_at(chart_rect);

        for h in 0..24 {
            let secs = stats.hourly_secs[h];
            let is_peak = stats.peak_hour == Some(h);
            let x = chart_rect.left() + h as f32 * (col_w + col_gap);
            let bar_w = col_w.min(14.0);
            let bar_x = x + (col_w - bar_w) * 0.5;
            let bar_bottom = chart_rect.top() + chart_h;

            let bar_h = if secs > 0 {
                ((secs as f32 / max_val as f32) * chart_h).max(7.0)
            } else {
                2.0
            };
            let bar_rect = Rect::from_min_max(
                Pos2::new(bar_x, bar_bottom - bar_h),
                Pos2::new(bar_x + bar_w, bar_bottom),
            );
            let fill = if secs == 0 {
                rgba(p.line_hair, 0.55)
            } else if is_peak {
                p.accent
            } else {
                rgba(p.accent, 0.72)
            };
            painter.rect_filled(
                bar_rect,
                CornerRadius {
                    nw: 5,
                    ne: 5,
                    sw: 2,
                    se: 2,
                },
                fill,
            );

            let hover_rect = Rect::from_min_max(
                Pos2::new(x, chart_rect.top()),
                Pos2::new(x + col_w, chart_rect.bottom()),
            );
            ui.interact(hover_rect, ui.id().with(("hour", h)), Sense::hover())
                .on_hover_text(format!("{}時台: {}", h, format_listening_duration(secs)));

            if matches!(h, 0 | 6 | 12 | 18 | 23) {
                painter.text(
                    Pos2::new(x + col_w * 0.5, bar_bottom + 9.0),
                    egui::Align2::CENTER_CENTER,
                    format!("{}", h),
                    egui::FontId::proportional(10.5),
                    if is_peak { p.text_primary } else { p.text_sub },
                );
            }
        }
        });
    });
}

fn render_weekday_card(ui: &mut egui::Ui, p: &ThemePalette, stats: &ListeningStats, card_w: f32) {
    ui.vertical(|ui| {
        ui.set_width(card_w);
        stats_card_frame(p).show(ui, |ui| {
            let inner_w = (card_w - 36.0).max(180.0);
            ui.set_width(inner_w);
        let best = WEEKDAY_ORDER
            .iter()
            .filter_map(|&(idx, lbl)| {
                let s = stats.weekday_secs[idx];
                (s > 0).then_some((idx, lbl, s))
            })
            .max_by_key(|&(_, _, s)| s);
        let meta = best
            .map(|(_, lbl, _)| format!("よく聴く曜日: {}曜日", lbl))
            .unwrap_or_default();
        render_card_head(ui, p, "曜日バランス", &meta);

        let max_val = stats.weekday_secs.iter().copied().max().unwrap_or(1).max(1);
        let chart_h = 112.0;
        let col_gap = 10.0;
        let col_w = ((inner_w - col_gap * 6.0) / 7.0).max(14.0);

        let (chart_rect, _) =
            ui.allocate_exact_size(Vec2::new(inner_w, chart_h + 18.0), Sense::hover());
        let painter = ui.painter_at(chart_rect);

        for (col_i, &(day_idx, day_lbl)) in WEEKDAY_ORDER.iter().enumerate() {
            let secs = stats.weekday_secs[day_idx];
            let is_peak = best.is_some_and(|(b_idx, _, _)| b_idx == day_idx);
            let x = chart_rect.left() + col_i as f32 * (col_w + col_gap);
            let bar_w = col_w.min(24.0);
            let bar_x = x + (col_w - bar_w) * 0.5;
            let bar_bottom = chart_rect.top() + chart_h;

            let bar_h = if secs > 0 {
                ((secs as f32 / max_val as f32) * chart_h).max(7.0)
            } else {
                2.0
            };
            let bar_rect = Rect::from_min_max(
                Pos2::new(bar_x, bar_bottom - bar_h),
                Pos2::new(bar_x + bar_w, bar_bottom),
            );
            let fill = if secs == 0 {
                rgba(p.line_hair, 0.55)
            } else if is_peak {
                p.accent
            } else {
                rgba(p.accent, 0.72)
            };
            painter.rect_filled(
                bar_rect,
                CornerRadius {
                    nw: 6,
                    ne: 6,
                    sw: 3,
                    se: 3,
                },
                fill,
            );

            let hover_rect = Rect::from_min_max(
                Pos2::new(x, chart_rect.top()),
                Pos2::new(x + col_w, chart_rect.bottom()),
            );
            ui.interact(hover_rect, ui.id().with(("wday", day_idx)), Sense::hover())
                .on_hover_text(format!("{}曜日: {}", day_lbl, format_listening_duration(secs)));

            painter.text(
                Pos2::new(x + col_w * 0.5, bar_bottom + 9.0),
                egui::Align2::CENTER_CENTER,
                day_lbl,
                egui::FontId::proportional(11.0),
                if is_peak { p.text_primary } else { p.text_sub },
            );
        }
        });
    });
}

fn render_top_tracks_card(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    artwork: &mut ArtworkManager,
    stats: &ListeningStats,
    card_w: f32,
) -> Option<StatsAction> {
    let mut act = None;
    ui.vertical(|ui| {
        ui.set_width(card_w);
        stats_card_frame(p).show(ui, |ui| {
            let inner_w = (card_w - 36.0).max(200.0);
            ui.set_width(inner_w);
        render_card_head(ui, p, "よく聴いた曲 TOP 10", "クリックで再生");

        let max_plays = stats
            .top_tracks
            .iter()
            .map(|t| t.plays)
            .max()
            .unwrap_or(1)
            .max(1);

        for (idx, tr) in stats.top_tracks.iter().enumerate() {
            let row_rect = Frame::new()
                .fill(Color32::TRANSPARENT)
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.set_width((inner_w - 16.0).max(160.0));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        ui.allocate_ui_with_layout(
                            Vec2::new(22.0, 42.0),
                            Layout::centered_and_justified(egui::Direction::LeftToRight),
                            |ui| {
                                ui.label(
                                    RichText::new(format!("{}", idx + 1))
                                        .size(12.5)
                                        .strong()
                                        .color(if idx < 3 { p.accent } else { p.text_sub }),
                                );
                            },
                        );

                        let (thumb_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(42.0), Sense::hover());
                        if let Some(tex) = tr
                            .thumbnail_url
                            .as_deref()
                            .and_then(|u| artwork.thumbnail(u, ctx))
                        {
                            ui.put(
                                thumb_rect,
                                egui::Image::new((tex.id(), thumb_rect.size()))
                                    .corner_radius(CornerRadius::same(10)),
                            );
                        } else {
                            ui.painter().rect_filled(
                                thumb_rect,
                                CornerRadius::same(10),
                                rgba(p.text_primary, 0.08),
                            );
                            paint_music_note_icon(ui.painter(), thumb_rect.shrink(10.0), p.text_sub);
                        }

                        let info_w = (ui.available_width() - 68.0).max(60.0);
                        ui.vertical(|ui| {
                            ui.set_width(info_w);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&tr.title)
                                        .size(13.5)
                                        .strong()
                                        .color(p.text_primary),
                                )
                                .truncate(),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&tr.artist).size(12.0).color(p.text_sub),
                                )
                                .truncate(),
                            );
                            ui.add_space(3.0);
                            let (bar_rect, _) = ui
                                .allocate_exact_size(Vec2::new(info_w, 4.0), Sense::hover());
                            ui.painter().rect_filled(
                                bar_rect,
                                CornerRadius::same(2),
                                rgba(p.text_primary, 0.08),
                            );
                            let frac = (tr.plays as f32 / max_plays as f32).clamp(0.08, 1.0);
                            let fill_rect = Rect::from_min_max(
                                bar_rect.min,
                                Pos2::new(
                                    bar_rect.left() + bar_rect.width() * frac,
                                    bar_rect.bottom(),
                                ),
                            );
                            ui.painter()
                                .rect_filled(fill_rect, CornerRadius::same(2), p.accent);
                        });

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.vertical(|ui| {
                                ui.with_layout(Layout::top_down(Align::Max), |ui| {
                                    ui.label(
                                        RichText::new(format!("{}回", tr.plays))
                                            .size(12.5)
                                            .strong()
                                            .color(p.text_primary),
                                    );
                                    ui.label(
                                        RichText::new(format_listening_duration(tr.total_secs))
                                            .size(11.0)
                                            .color(p.text_sub),
                                    );
                                });
                            });
                        });
                    });
                })
                .response;

            let resp = row_rect.interact(Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(
                    resp.rect,
                    CornerRadius::same(12),
                    rgba(p.text_primary, 0.06),
                );
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                act = Some(StatsAction::PlayTrack(Track {
                    id: tr.video_id.clone(),
                    title: tr.title.clone(),
                    artists: vec![tr.artist.clone()],
                    artist_id: None,
                    album: None,
                    album_id: None,
                    duration_secs: None,
                    thumbnail_url: tr.thumbnail_url.clone(),
                }));
            }
            ui.add_space(4.0);
        }
        });
    });
    act
}

fn render_top_artists_card(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    artwork: &mut ArtworkManager,
    stats: &ListeningStats,
    card_w: f32,
) -> Option<StatsAction> {
    let mut act = None;
    ui.vertical(|ui| {
        ui.set_width(card_w);
        stats_card_frame(p).show(ui, |ui| {
            let inner_w = (card_w - 36.0).max(200.0);
            ui.set_width(inner_w);
        render_card_head(ui, p, "よく聴いたアーティスト TOP 8", "クリックで表示");

        let max_plays = stats
            .top_artists
            .iter()
            .map(|a| a.plays)
            .max()
            .unwrap_or(1)
            .max(1);

        for (idx, ar) in stats.top_artists.iter().enumerate() {
            let row_rect = Frame::new()
                .fill(Color32::TRANSPARENT)
                .corner_radius(CornerRadius::same(12))
                .inner_margin(Margin::symmetric(8, 6))
                .show(ui, |ui| {
                    ui.set_width((inner_w - 16.0).max(160.0));
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        ui.allocate_ui_with_layout(
                            Vec2::new(22.0, 42.0),
                            Layout::centered_and_justified(egui::Direction::LeftToRight),
                            |ui| {
                                ui.label(
                                    RichText::new(format!("{}", idx + 1))
                                        .size(12.5)
                                        .strong()
                                        .color(if idx < 3 { p.accent } else { p.text_sub }),
                                );
                            },
                        );

                        // Circular artist profile image (NEVER track cover)
                        let (avatar_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(42.0), Sense::hover());
                        if let Some(tex) = ar
                            .avatar_url
                            .as_deref()
                            .and_then(|u| artwork.thumbnail(u, ctx))
                        {
                            ui.put(
                                avatar_rect,
                                egui::Image::new((tex.id(), avatar_rect.size()))
                                    .corner_radius(CornerRadius::same(21)),
                            );
                        } else {
                            ui.painter().circle_filled(
                                avatar_rect.center(),
                                21.0,
                                rgba(p.accent, 0.18),
                            );
                            let initial = ar
                                .artist_name
                                .chars()
                                .next()
                                .unwrap_or('?')
                                .to_uppercase()
                                .to_string();
                            ui.painter().text(
                                avatar_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                initial,
                                egui::FontId::proportional(16.0),
                                p.text_primary,
                            );
                        }

                        let info_w = (ui.available_width() - 56.0).max(60.0);
                        ui.vertical(|ui| {
                            ui.set_width(info_w);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(&ar.artist_name)
                                        .size(13.5)
                                        .strong()
                                        .color(p.text_primary),
                                )
                                .truncate(),
                            );
                            ui.add(
                                egui::Label::new(
                                    RichText::new(format!(
                                        "{}曲 · {}",
                                        ar.track_count,
                                        format_listening_duration(ar.total_secs)
                                    ))
                                    .size(12.0)
                                    .color(p.text_sub),
                                )
                                .truncate(),
                            );
                            ui.add_space(3.0);
                            let (bar_rect, _) = ui
                                .allocate_exact_size(Vec2::new(info_w, 4.0), Sense::hover());
                            ui.painter().rect_filled(
                                bar_rect,
                                CornerRadius::same(2),
                                rgba(p.text_primary, 0.08),
                            );
                            let frac = (ar.plays as f32 / max_plays as f32).clamp(0.08, 1.0);
                            let fill_rect = Rect::from_min_max(
                                bar_rect.min,
                                Pos2::new(
                                    bar_rect.left() + bar_rect.width() * frac,
                                    bar_rect.bottom(),
                                ),
                            );
                            ui.painter()
                                .rect_filled(fill_rect, CornerRadius::same(2), p.accent);
                        });

                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("{}回", ar.plays))
                                    .size(12.5)
                                    .strong()
                                    .color(p.text_primary),
                            );
                        });
                    });
                })
                .response;

            let resp = row_rect.interact(Sense::click());
            if resp.hovered() {
                ui.painter().rect_filled(
                    resp.rect,
                    CornerRadius::same(12),
                    rgba(p.text_primary, 0.06),
                );
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.clicked() {
                act = Some(StatsAction::OpenArtist {
                    name: ar.artist_name.clone(),
                    artist_id: ar.artist_id.clone(),
                });
            }
            ui.add_space(4.0);
        }
        });
    });
    act
}
