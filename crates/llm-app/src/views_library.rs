use egui::{Align, CornerRadius, Frame, Layout, Margin, RichText, ScrollArea, Sense, Stroke, Vec2};
use llm_core::{format_duration, LibraryData, Track};

use crate::artwork::ArtworkManager;
use crate::icons::{paint_download_icon, paint_music_note_icon};
use crate::theme::{metrics, ThemePalette};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LibraryTab {
    Liked,
    Playlists,
    History,
}

pub enum LibraryState {
    Unauthenticated,
    Loading,
    Loaded(LibraryData),
    Error(String),
}

pub enum LibraryAction {
    None,
    OpenSettings,
    Reload,
    PlayTrack(Track),
    PlayNext(Track),
    Enqueue(Track),
    DownloadTrack(Track),
    OpenPlaylist(String),
}

pub fn render_library_view(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    artwork: &mut ArtworkManager,
    state: &LibraryState,
    tab: &mut LibraryTab,
    current_track_id: Option<&str>,
) -> LibraryAction {
    let mut action = LibraryAction::None;

    ui.horizontal(|ui| {
        ui.label(
            RichText::new("ライブラリ")
                .size(26.0)
                .strong()
                .color(p.text_primary),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if matches!(state, LibraryState::Loaded(_) | LibraryState::Error(_))
                && chip_btn(ui, "再読み込み", false, p).clicked()
            {
                action = LibraryAction::Reload;
            }
        });
    });
    ui.add_space(10.0);

    match state {
        LibraryState::Unauthenticated => {
            Frame::new()
                .fill(p.card_bg)
                .stroke(Stroke::new(1.0_f32, p.line_hair))
                .corner_radius(CornerRadius::same(metrics::SETTINGS_CARD_RADIUS))
                .inner_margin(Margin::symmetric(22, 20))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width().min(600.0));
                    ui.label(
                        RichText::new("YouTube Music アカウント未連携")
                            .size(16.0)
                            .strong()
                            .color(p.text_primary),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(
                            "ブラウザの Cookie をインポートすると、高評価した曲・プレイリスト・YouTube Music の再生履歴を同期できます。\n未ログインのままでもホーム・検索・再生は利用できます。",
                        )
                        .size(13.0)
                        .color(p.text_sub),
                    );
                    ui.add_space(12.0);
                    if chip_btn(ui, "設定で Cookie をインポート", true, p).clicked() {
                        action = LibraryAction::OpenSettings;
                    }
                });
            return action;
        }
        LibraryState::Loading => {
            ui.add_space(24.0);
            ui.horizontal(|ui| {
                ui.spinner();
                ui.add_space(8.0);
                ui.label(RichText::new("ライブラリを読み込み中...").color(p.text_sub));
            });
            return action;
        }
        LibraryState::Error(err) => {
            Frame::new()
                .fill(p.card_bg)
                .stroke(Stroke::new(1.0_f32, p.line_hair))
                .corner_radius(CornerRadius::same(14))
                .inner_margin(Margin::symmetric(18, 14))
                .show(ui, |ui| {
                    ui.label(
                        RichText::new(format!("ライブラリの取得に失敗しました: {}", err))
                            .size(13.0)
                            .color(p.error_text),
                    );
                });
            return action;
        }
        LibraryState::Loaded(data) => {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (t, label) in [
                    (
                        LibraryTab::Liked,
                        format!("高評価 ({})", data.liked_songs.len()),
                    ),
                    (
                        LibraryTab::Playlists,
                        format!("プレイリスト ({})", data.playlists.len()),
                    ),
                    (
                        LibraryTab::History,
                        format!("YTM 履歴 ({})", data.history.len()),
                    ),
                ] {
                    if chip_btn(ui, &label, *tab == t, p).clicked() {
                        *tab = t;
                    }
                }
            });
            ui.add_space(12.0);

            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| match *tab {
                    LibraryTab::Liked => {
                        action = render_track_list(
                            ui,
                            ctx,
                            p,
                            artwork,
                            &data.liked_songs,
                            current_track_id,
                            "高評価した曲が見つかりません。",
                        );
                    }
                    LibraryTab::History => {
                        action = render_track_list(
                            ui,
                            ctx,
                            p,
                            artwork,
                            &data.history,
                            current_track_id,
                            "再生履歴が見つかりません。",
                        );
                    }
                    LibraryTab::Playlists => {
                        if data.playlists.is_empty() {
                            ui.label(
                                RichText::new("プレイリストが見つかりません。")
                                    .size(13.0)
                                    .color(p.text_sub),
                            );
                        } else {
                            let avail_w = ui.available_width();
                            let cols = ((avail_w / 184.0).floor() as usize).clamp(2, 5);
                            let gap = 14.0;
                            let card_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32)
                                .max(140.0);
                            for chunk in data.playlists.chunks(cols) {
                                ui.horizontal_top(|ui| {
                                    ui.spacing_mut().item_spacing.x = gap;
                                    for pl in chunk {
                                        let tex = pl
                                            .thumbnail_url
                                            .as_deref()
                                            .and_then(|u| artwork.thumbnail(u, ctx));
                                        ui.vertical(|ui| {
                                            ui.set_width(card_w);
                                            let resp = Frame::new()
                                                .fill(p.card_bg)
                                                .stroke(Stroke::new(1.0_f32, p.line_hair))
                                                .corner_radius(CornerRadius::same(14))
                                                .inner_margin(Margin::same(10))
                                                .show(ui, |ui| {
                                                    let art_sz = (card_w - 20.0).max(80.0);
                                                    let (rect, _) = ui.allocate_exact_size(
                                                        Vec2::splat(art_sz),
                                                        Sense::hover(),
                                                    );
                                                    if let Some(ref t) = tex {
                                                        ui.painter().image(
                                                            t.id(),
                                                            rect,
                                                            egui::Rect::from_min_max(
                                                                egui::pos2(0.0, 0.0),
                                                                egui::pos2(1.0, 1.0),
                                                            ),
                                                            egui::Color32::WHITE,
                                                        );
                                                    } else {
                                                        ui.painter().rect_filled(
                                                            rect,
                                                            CornerRadius::same(10),
                                                            p.card_hover_bg,
                                                        );
                                                        paint_music_note_icon(
                                                            ui.painter(),
                                                            rect.shrink(art_sz * 0.3),
                                                            p.text_sub,
                                                        );
                                                    }
                                                    ui.add_space(8.0);
                                                    ui.add(
                                                        egui::Label::new(
                                                            RichText::new(&pl.name)
                                                                .size(13.5)
                                                                .strong()
                                                                .color(p.text_primary),
                                                        )
                                                        .truncate(),
                                                    );
                                                    if let Some(ref author) = pl.author {
                                                        ui.add(
                                                            egui::Label::new(
                                                                RichText::new(author)
                                                                    .size(11.5)
                                                                    .color(p.text_sub),
                                                            )
                                                            .truncate(),
                                                        );
                                                    }
                                                })
                                                .response
                                                .interact(Sense::click());
                                            if resp.clicked() {
                                                action = LibraryAction::OpenPlaylist(pl.id.clone());
                                            }
                                        });
                                    }
                                });
                                ui.add_space(12.0);
                            }
                        }
                    }
                });
        }
    }

    action
}

fn render_track_list(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    artwork: &mut ArtworkManager,
    tracks: &[Track],
    current_track_id: Option<&str>,
    empty_msg: &str,
) -> LibraryAction {
    let mut action = LibraryAction::None;
    if tracks.is_empty() {
        ui.label(RichText::new(empty_msg).size(13.0).color(p.text_sub));
        return action;
    }

    for t in tracks {
        let is_cur = current_track_id == Some(t.id.as_str());
        let tex = t
            .thumbnail_url
            .as_deref()
            .and_then(|u| artwork.thumbnail(u, ctx));
        let row_bg = if is_cur {
            p.accent_with_alpha(38)
        } else {
            p.card_bg
        };
        let resp = Frame::new()
            .fill(row_bg)
            .stroke(Stroke::new(
                1.0_f32,
                if is_cur { p.accent_with_alpha(120) } else { p.line_hair },
            ))
            .corner_radius(CornerRadius::same(12))
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    let (thumb_rect, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
                    if let Some(ref tx) = tex {
                        ui.painter().image(
                            tx.id(),
                            thumb_rect,
                            egui::Rect::from_min_max(
                                egui::pos2(0.0, 0.0),
                                egui::pos2(1.0, 1.0),
                            ),
                            egui::Color32::WHITE,
                        );
                    } else {
                        ui.painter()
                            .rect_filled(thumb_rect, CornerRadius::same(8), p.card_hover_bg);
                        paint_music_note_icon(ui.painter(), thumb_rect.shrink(12.0), p.text_sub);
                    }
                    ui.add_space(10.0);

                    ui.vertical(|ui| {
                        ui.set_max_width((ui.available_width() - 180.0).max(120.0));
                        ui.add(
                            egui::Label::new(
                                RichText::new(&t.title)
                                    .size(13.5)
                                    .strong()
                                    .color(if is_cur { p.accent } else { p.text_primary }),
                            )
                            .truncate(),
                        );
                        ui.add(
                            egui::Label::new(
                                RichText::new(t.artists_display())
                                    .size(12.0)
                                    .color(p.text_sub),
                            )
                            .truncate(),
                        );
                    });

                    ui.with_layout(Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let (dl_rect, dl_resp) =
                            ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                        paint_download_icon(
                            ui.painter(),
                            dl_rect.shrink(5.0),
                            if dl_resp.hovered() {
                                p.text_primary
                            } else {
                                p.text_sub
                            },
                        );
                        if dl_resp.on_hover_text("MP3 ダウンロード").clicked() {
                            action = LibraryAction::DownloadTrack(t.clone());
                        }
                        if chip_btn(ui, "追加", false, p).clicked() {
                            action = LibraryAction::Enqueue(t.clone());
                        }
                        if chip_btn(ui, "次に再生", false, p).clicked() {
                            action = LibraryAction::PlayNext(t.clone());
                        }
                        if let Some(dur) = t.duration_secs {
                            ui.label(
                                RichText::new(format_duration(dur))
                                    .size(11.5)
                                    .color(p.text_sub),
                            );
                        }
                    });
                });
            })
            .response
            .interact(Sense::click());

        if resp.clicked() && matches!(action, LibraryAction::None) {
            action = LibraryAction::PlayTrack(t.clone());
        }
        ui.add_space(6.0);
    }

    action
}

fn chip_btn(ui: &mut egui::Ui, label: &str, active: bool, p: &ThemePalette) -> egui::Response {
    let fill = if active {
        p.accent_with_alpha(52)
    } else {
        p.card_bg
    };
    let stroke = if active {
        p.accent_with_alpha(160)
    } else {
        p.line_hair
    };
    let fg = if active { p.accent } else { p.text_primary };
    Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, stroke))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(Margin::symmetric(12, 6))
        .show(ui, |ui| {
            ui.label(RichText::new(label).size(12.5).color(fg));
        })
        .response
        .interact(Sense::click())
}
