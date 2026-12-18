use egui::{
    Align, Color32, CornerRadius, Frame, Layout, Margin, Pos2, Rect, RichText, ScrollArea, Sense,
    Stroke, Vec2,
};
use llm_core::{
    format_duration, AlbumDetail, AlbumSummary, ArtistDetail, ArtistSummary, HomeFeed,
    PlaylistDetail, PlaylistSummary, SearchFilter, SearchResultItem, SearchResults, Track,
};

use crate::artwork::ArtworkManager;
use crate::icons::{
    glass_pill_button, paint_artist_icon, paint_eq_bars, paint_music_note_icon, paint_play_icon,
    paint_play_next_icon, paint_plus_icon, paint_shuffle_icon,
};
use crate::theme::{metrics, ThemePalette};

fn rgba(c: Color32, alpha: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(
        c.r(),
        c.g(),
        c.b(),
        ((c.a() as f32) * alpha).clamp(0.0, 255.0) as u8,
    )
}

pub enum HomeFeedState {
    Loading,
    Loaded(HomeFeed),
    Error(String),
}

pub enum SearchResultsState {
    Idle,
    Loading,
    Loaded(SearchResults),
    Error(String),
}

pub enum DetailState<T> {
    Loading,
    Loaded(T),
    Error(String),
}

pub enum ExploreAction {
    None,
    PlayTrack(Track),
    PlayNext(Track),
    AddToQueue(Track),
    PlayTrackList {
        tracks: Vec<Track>,
        start_idx: usize,
        shuffle: bool,
    },
    ChangeSearchFilter(SearchFilter),
    OpenArtist(String),
    OpenAlbum(String),
    OpenPlaylist(String),
    RetryHome,
}

fn section_heading(ui: &mut egui::Ui, p: &ThemePalette, title: &str) {
    ui.horizontal(|ui| {
        let (bar, _) = ui.allocate_exact_size(Vec2::new(18.0, 3.0), Sense::hover());
        ui.painter()
            .rect_filled(bar, CornerRadius::same(2), p.accent);
        ui.label(RichText::new(title).size(15.0).strong().color(p.text_primary));
    });
    ui.add_space(10.0);
}

pub fn render_home_view(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    artwork: &mut ArtworkManager,
    state: &HomeFeedState,
    current_track_id: Option<&str>,
    is_playing: bool,
) -> ExploreAction {
    let mut action = ExploreAction::None;

    ScrollArea::vertical()
        .id_salt("home_view_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| match state {
            HomeFeedState::Loading => {
                ui.add_space(24.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new("ホームフィードを読み込み中...")
                            .size(14.0)
                            .color(p.text_sub),
                    );
                });
            }
            HomeFeedState::Error(err) => {
                ui.add_space(20.0);
                ui.label(RichText::new(err).size(13.5).color(p.text_sub));
                ui.add_space(8.0);
                if glass_pill_button(ui, 32.0, false, "", p, Some("再読み込み"), None).clicked() {
                    action = ExploreAction::RetryHome;
                }
            }
            HomeFeedState::Loaded(feed) => {
                let avail_w = ui.available_width();

                // 1. Quick Picks grid
                if !feed.quick_picks.is_empty() {
                    section_heading(ui, p, "クイックピック");
                    let cols = if avail_w >= 860.0 {
                        3
                    } else if avail_w >= 540.0 {
                        2
                    } else {
                        1
                    };
                    let gap = 10.0;
                    let card_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32).max(200.0);
                    for chunk in feed.quick_picks.chunks(cols) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for tr in chunk {
                                if let Some(act) = render_quick_pick_card(
                                    ui,
                                    ctx,
                                    p,
                                    artwork,
                                    tr,
                                    card_w,
                                    current_track_id == Some(tr.id.as_str()),
                                ) {
                                    action = act;
                                }
                            }
                        });
                        ui.add_space(8.0);
                    }
                    ui.add_space(16.0);
                }

                // 2. New Albums grid
                if !feed.new_albums.is_empty() {
                    section_heading(ui, p, "ニューリリース アルバム");
                    if let Some(act) =
                        render_album_grid(ui, ctx, p, artwork, &feed.new_albums, avail_w)
                    {
                        action = act;
                    }
                    ui.add_space(16.0);
                }

                // 3. Top Artists circular grid
                if !feed.top_artists.is_empty() {
                    section_heading(ui, p, "注目アーティスト");
                    if let Some(act) =
                        render_artist_grid(ui, ctx, p, artwork, &feed.top_artists, avail_w)
                    {
                        action = act;
                    }
                    ui.add_space(16.0);
                }

                // 4. Trending Tracks
                if !feed.trending_tracks.is_empty() {
                    section_heading(ui, p, "急上昇トラック");
                    for tr in &feed.trending_tracks {
                        if let Some(act) = render_track_row(
                            ui,
                            ctx,
                            p,
                            artwork,
                            tr,
                            None,
                            current_track_id == Some(tr.id.as_str()),
                            is_playing,
                        ) {
                            action = act;
                        }
                        ui.add_space(4.0);
                    }
                }
                ui.add_space(20.0);
            }
        });

    action
}

fn render_quick_pick_card(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    artwork: &mut ArtworkManager,
    track: &Track,
    card_w: f32,
    is_current: bool,
) -> Option<ExploreAction> {
    let mut act = None;
    let resp = Frame::new()
        .fill(if is_current {
            rgba(p.accent, 0.16)
        } else {
            p.card_bg
        })
        .stroke(Stroke::new(
            1.0_f32,
            if is_current {
                rgba(p.accent, 0.45)
            } else {
                p.line_hair
            },
        ))
        .corner_radius(CornerRadius::same(metrics::SEARCH_ROW_RADIUS))
        .inner_margin(Margin::symmetric(10, 8))
        .show(ui, |ui| {
            ui.set_width((card_w - 20.0).max(150.0));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (thumb_rect, _) = ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
                if let Some(tex) = track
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
                    paint_music_note_icon(ui.painter(), thumb_rect.shrink(12.0), p.text_sub);
                }

                let text_w = (ui.available_width() - 34.0).max(60.0);
                ui.vertical(|ui| {
                    ui.set_width(text_w);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&track.title)
                                .size(13.5)
                                .strong()
                                .color(if is_current { p.accent } else { p.text_primary }),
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
                    let (btn_rect, btn_resp) =
                        ui.allocate_exact_size(Vec2::splat(26.0), Sense::click());
                    let bg = if btn_resp.hovered() {
                        rgba(p.text_primary, 0.14)
                    } else {
                        Color32::TRANSPARENT
                    };
                    ui.painter()
                        .circle_filled(btn_rect.center(), 13.0, bg);
                    paint_play_next_icon(ui.painter(), btn_rect.shrink(5.0), p.text_sub);
                    if btn_resp.on_hover_text("次に再生").clicked() {
                        act = Some(ExploreAction::PlayNext(track.clone()));
                    }
                });
            });
        })
        .response;

    let click_resp = resp.interact(Sense::click());
    if click_resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if click_resp.clicked() && act.is_none() {
        act = Some(ExploreAction::PlayTrack(track.clone()));
    }
    act
}

pub fn render_search_view(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    artwork: &mut ArtworkManager,
    query: &str,
    active_filter: SearchFilter,
    state: &SearchResultsState,
    current_track_id: Option<&str>,
    is_playing: bool,
) -> ExploreAction {
    let mut action = ExploreAction::None;

    // Filter chips bar
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
        for &filter in SearchFilter::all_variants() {
            let active = filter == active_filter;
            if glass_pill_button(ui, 30.0, active, "", p, Some(filter.label()), None).clicked()
                && !active
            {
                action = ExploreAction::ChangeSearchFilter(filter);
            }
        }
    });
    ui.add_space(14.0);

    ScrollArea::vertical()
        .id_salt("search_results_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| match state {
            SearchResultsState::Idle => {
                ui.add_space(28.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(
                            "上部の検索バーから曲・アーティスト・アルバムを検索できます",
                        )
                        .size(14.0)
                        .color(p.text_sub),
                    );
                });
            }
            SearchResultsState::Loading => {
                ui.add_space(20.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new(format!("「{}」を検索中...", query))
                            .size(14.0)
                            .color(p.text_sub),
                    );
                });
            }
            SearchResultsState::Error(err) => {
                ui.add_space(20.0);
                ui.label(RichText::new(err).size(13.5).color(p.text_sub));
            }
            SearchResultsState::Loaded(res) => {
                if res.top_result.is_none() && res.items.is_empty() {
                    ui.add_space(20.0);
                    ui.label(
                        RichText::new("検索結果が見つかりませんでした")
                            .size(14.0)
                            .color(p.text_sub),
                    );
                    return;
                }

                if let Some(top) = &res.top_result {
                    section_heading(ui, p, "上位の検索結果");
                    if let Some(act) = render_top_result_card(ui, ctx, p, artwork, top) {
                        action = act;
                    }
                    ui.add_space(18.0);
                }

                if !res.items.is_empty() {
                    section_heading(ui, p, "検索結果");
                    for item in &res.items {
                        let act = match item {
                            SearchResultItem::Track(tr) => render_track_row(
                                ui,
                                ctx,
                                p,
                                artwork,
                                tr,
                                None,
                                current_track_id == Some(tr.id.as_str()),
                                is_playing,
                            ),
                            SearchResultItem::Album(al) => render_album_row(ui, ctx, p, artwork, al),
                            SearchResultItem::Artist(ar) => {
                                render_artist_row(ui, ctx, p, artwork, ar)
                            }
                            SearchResultItem::Playlist(pl) => {
                                render_playlist_row(ui, ctx, p, artwork, pl)
                            }
                        };
                        if let Some(a) = act {
                            action = a;
                        }
                        ui.add_space(5.0);
                    }
                }
                ui.add_space(20.0);
            }
        });

    action
}

fn render_top_result_card(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    artwork: &mut ArtworkManager,
    item: &SearchResultItem,
) -> Option<ExploreAction> {
    let mut act = None;
    let (eyebrow, title, sub, thumb_url, is_circle, primary_label) = match item {
        SearchResultItem::Track(t) => (
            "曲",
            t.title.clone(),
            t.artists_display(),
            t.thumbnail_url.as_deref(),
            false,
            "再生",
        ),
        SearchResultItem::Artist(a) => (
            "アーティスト",
            a.name.clone(),
            a.subscriber_count
                .map(|c| format!("登録者 {} 人", c))
                .unwrap_or_else(|| "アーティスト".to_string()),
            a.avatar_url.as_deref(),
            true,
            "開く",
        ),
        SearchResultItem::Album(a) => (
            a.album_type.as_str(),
            a.name.clone(),
            format!(
                "{}{}",
                a.artists_display(),
                a.year.map(|y| format!(" · {}", y)).unwrap_or_default()
            ),
            a.cover_url.as_deref(),
            false,
            "開く",
        ),
        SearchResultItem::Playlist(pl) => (
            "プレイリスト",
            pl.name.clone(),
            pl.author.clone().unwrap_or_else(|| "YouTube Music".to_string()),
            pl.thumbnail_url.as_deref(),
            false,
            "開く",
        ),
    };

    let card_resp = Frame::new()
        .fill(rgba(p.accent, 0.20))
        .stroke(Stroke::new(1.0_f32, rgba(p.accent, 0.34)))
        .corner_radius(CornerRadius::same(22))
        .inner_margin(Margin::symmetric(22, 20))
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 44.0).max(220.0));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 22.0;
                let (thumb_rect, _) = ui.allocate_exact_size(Vec2::splat(136.0), Sense::hover());
                let cr = if is_circle {
                    CornerRadius::same(68)
                } else {
                    CornerRadius::same(16)
                };
                if let Some(tex) = thumb_url.and_then(|u| artwork.thumbnail(u, ctx)) {
                    ui.put(
                        thumb_rect,
                        egui::Image::new((tex.id(), thumb_rect.size())).corner_radius(cr),
                    );
                } else {
                    ui.painter()
                        .rect_filled(thumb_rect, cr, rgba(p.text_primary, 0.08));
                    if is_circle {
                        paint_artist_icon(ui.painter(), thumb_rect.shrink(34.0), p.text_sub);
                    } else {
                        paint_music_note_icon(ui.painter(), thumb_rect.shrink(38.0), p.text_sub);
                    }
                }

                ui.vertical(|ui| {
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let (bar, _) = ui.allocate_exact_size(Vec2::new(22.0, 2.0), Sense::hover());
                        ui.painter().rect_filled(bar, CornerRadius::same(1), p.accent);
                        ui.label(
                            RichText::new(eyebrow)
                                .size(11.0)
                                .strong()
                                .color(rgba(p.text_primary, 0.72)),
                        );
                    });
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&title)
                                .size(26.0)
                                .strong()
                                .color(p.text_primary),
                        )
                        .truncate(),
                    );
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(RichText::new(&sub).size(13.5).color(p.text_sub))
                            .truncate(),
                    );
                    ui.add_space(14.0);

                    ui.horizontal(|ui| {
                        let (btn_rect, btn_resp) =
                            ui.allocate_exact_size(Vec2::new(112.0, 38.0), Sense::click());
                        ui.painter().rect_filled(
                            btn_rect,
                            CornerRadius::same(19),
                            Color32::WHITE,
                        );
                        let icon_rect = Rect::from_center_size(
                            Pos2::new(btn_rect.left() + 26.0, btn_rect.center().y),
                            Vec2::splat(16.0),
                        );
                        paint_play_icon(
                            ui.painter(),
                            icon_rect,
                            Color32::from_rgb(22, 18, 31),
                        );
                        ui.painter().text(
                            Pos2::new(btn_rect.left() + 42.0, btn_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            primary_label,
                            egui::FontId::proportional(14.0),
                            Color32::from_rgb(22, 18, 31),
                        );
                        if btn_resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if btn_resp.clicked() {
                            act = Some(open_or_play_item(item));
                        }
                    });
                });
            });
        })
        .response;

    let click_resp = card_resp.interact(Sense::click());
    if click_resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if click_resp.clicked() && act.is_none() {
        act = Some(open_or_play_item(item));
    }
    act
}

fn open_or_play_item(item: &SearchResultItem) -> ExploreAction {
    match item {
        SearchResultItem::Track(t) => ExploreAction::PlayTrack(t.clone()),
        SearchResultItem::Artist(a) => ExploreAction::OpenArtist(a.id.clone()),
        SearchResultItem::Album(a) => ExploreAction::OpenAlbum(a.id.clone()),
        SearchResultItem::Playlist(p) => ExploreAction::OpenPlaylist(p.id.clone()),
    }
}

pub fn render_artist_detail_view(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    artwork: &mut ArtworkManager,
    state: &DetailState<ArtistDetail>,
    current_track_id: Option<&str>,
    is_playing: bool,
) -> ExploreAction {
    let mut action = ExploreAction::None;

    ScrollArea::vertical()
        .id_salt("artist_detail_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| match state {
            DetailState::Loading => {
                ui.add_space(24.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(
                        RichText::new("アーティスト情報を読み込み中...").color(p.text_sub),
                    );
                });
            }
            DetailState::Error(err) => {
                ui.add_space(20.0);
                ui.label(RichText::new(err).color(p.text_sub));
            }
            DetailState::Loaded(artist) => {
                let avail_w = ui.available_width();
                Frame::new()
                    .fill(p.card_bg)
                    .stroke(Stroke::new(1.0_f32, p.line_hair))
                    .corner_radius(CornerRadius::same(20))
                    .inner_margin(Margin::symmetric(20, 18))
                    .show(ui, |ui| {
                        ui.set_width((avail_w - 40.0).max(200.0));
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 18.0;
                            let (avatar_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(112.0), Sense::hover());
                            if let Some(tex) = artist
                                .header_image_url
                                .as_deref()
                                .and_then(|u| artwork.thumbnail(u, ctx))
                            {
                                ui.put(
                                    avatar_rect,
                                    egui::Image::new((tex.id(), avatar_rect.size()))
                                        .corner_radius(CornerRadius::same(56)),
                                );
                            } else {
                                ui.painter().circle_filled(
                                    avatar_rect.center(),
                                    56.0,
                                    rgba(p.accent, 0.18),
                                );
                                paint_artist_icon(
                                    ui.painter(),
                                    avatar_rect.shrink(28.0),
                                    p.text_sub,
                                );
                            }

                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("アーティスト")
                                        .size(11.5)
                                        .strong()
                                        .color(p.accent),
                                );
                                ui.label(
                                    RichText::new(&artist.name)
                                        .size(26.0)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                if let Some(subs) = artist.subscriber_count {
                                    ui.label(
                                        RichText::new(format!("登録者 {} 人", subs))
                                            .size(12.5)
                                            .color(p.text_sub),
                                    );
                                }
                                if let Some(desc) = &artist.description {
                                    ui.add_space(4.0);
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(desc).size(12.5).color(p.text_sub),
                                        )
                                        .truncate(),
                                    );
                                }
                                ui.add_space(10.0);
                                if !artist.tracks.is_empty() {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 10.0;
                                        if glass_pill_button(
                                            ui,
                                            34.0,
                                            true,
                                            "",
                                            p,
                                            Some("すべて再生"),
                                            None,
                                        )
                                        .clicked()
                                        {
                                            action = ExploreAction::PlayTrackList {
                                                tracks: artist.tracks.clone(),
                                                start_idx: 0,
                                                shuffle: false,
                                            };
                                        }
                                        if glass_pill_button(
                                            ui,
                                            34.0,
                                            false,
                                            "",
                                            p,
                                            Some("シャッフル"),
                                            None,
                                        )
                                        .clicked()
                                        {
                                            action = ExploreAction::PlayTrackList {
                                                tracks: artist.tracks.clone(),
                                                start_idx: 0,
                                                shuffle: true,
                                            };
                                        }
                                    });
                                }
                            });
                        });
                    });

                ui.add_space(18.0);

                if !artist.tracks.is_empty() {
                    section_heading(ui, p, "人気の曲");
                    for (idx, tr) in artist.tracks.iter().enumerate() {
                        if let Some(act) = render_track_row(
                            ui,
                            ctx,
                            p,
                            artwork,
                            tr,
                            Some(idx + 1),
                            current_track_id == Some(tr.id.as_str()),
                            is_playing,
                        ) {
                            action = act;
                        }
                        ui.add_space(4.0);
                    }
                    ui.add_space(16.0);
                }

                if !artist.albums.is_empty() {
                    section_heading(ui, p, "アルバム");
                    if let Some(act) =
                        render_album_grid(ui, ctx, p, artwork, &artist.albums, avail_w)
                    {
                        action = act;
                    }
                    ui.add_space(16.0);
                }

                if !artist.similar_artists.is_empty() {
                    section_heading(ui, p, "関連アーティスト");
                    if let Some(act) =
                        render_artist_grid(ui, ctx, p, artwork, &artist.similar_artists, avail_w)
                    {
                        action = act;
                    }
                }
                ui.add_space(20.0);
            }
        });

    action
}

pub fn render_album_detail_view(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    artwork: &mut ArtworkManager,
    state: &DetailState<AlbumDetail>,
    current_track_id: Option<&str>,
    is_playing: bool,
) -> ExploreAction {
    let mut action = ExploreAction::None;

    ScrollArea::vertical()
        .id_salt("album_detail_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| match state {
            DetailState::Loading => {
                ui.add_space(24.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("アルバムを読み込み中...").color(p.text_sub));
                });
            }
            DetailState::Error(err) => {
                ui.add_space(20.0);
                ui.label(RichText::new(err).color(p.text_sub));
            }
            DetailState::Loaded(album) => {
                let avail_w = ui.available_width();
                Frame::new()
                    .fill(p.card_bg)
                    .stroke(Stroke::new(1.0_f32, p.line_hair))
                    .corner_radius(CornerRadius::same(20))
                    .inner_margin(Margin::symmetric(20, 18))
                    .show(ui, |ui| {
                        ui.set_width((avail_w - 40.0).max(200.0));
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 18.0;
                            let (cover_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(136.0), Sense::hover());
                            if let Some(tex) = album
                                .cover_url
                                .as_deref()
                                .and_then(|u| artwork.thumbnail(u, ctx))
                            {
                                ui.put(
                                    cover_rect,
                                    egui::Image::new((tex.id(), cover_rect.size()))
                                        .corner_radius(CornerRadius::same(16)),
                                );
                            } else {
                                ui.painter().rect_filled(
                                    cover_rect,
                                    CornerRadius::same(16),
                                    rgba(p.text_primary, 0.08),
                                );
                                paint_music_note_icon(
                                    ui.painter(),
                                    cover_rect.shrink(36.0),
                                    p.text_sub,
                                );
                            }

                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new(&album.album_type)
                                        .size(11.5)
                                        .strong()
                                        .color(p.accent),
                                );
                                ui.label(
                                    RichText::new(&album.name)
                                        .size(25.0)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                let meta = format!(
                                    "{}{} · {}曲",
                                    album.artists_display(),
                                    album.year.map(|y| format!(" · {}", y)).unwrap_or_default(),
                                    album.tracks.len()
                                );
                                let artist_resp = ui.add(
                                    egui::Label::new(
                                        RichText::new(meta).size(13.0).color(p.text_sub),
                                    )
                                    .sense(Sense::click()),
                                );
                                if artist_resp.hovered() && album.artist_id.is_some() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if artist_resp.clicked() {
                                    if let Some(aid) = &album.artist_id {
                                        action = ExploreAction::OpenArtist(aid.clone());
                                    }
                                }
                                ui.add_space(12.0);
                                if !album.tracks.is_empty() {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 10.0;
                                        if glass_pill_button(
                                            ui,
                                            34.0,
                                            true,
                                            "",
                                            p,
                                            Some("すべて再生"),
                                            None,
                                        )
                                        .clicked()
                                        {
                                            action = ExploreAction::PlayTrackList {
                                                tracks: album.tracks.clone(),
                                                start_idx: 0,
                                                shuffle: false,
                                            };
                                        }
                                        if glass_pill_button(
                                            ui,
                                            34.0,
                                            false,
                                            "",
                                            p,
                                            Some("シャッフル"),
                                            None,
                                        )
                                        .clicked()
                                        {
                                            action = ExploreAction::PlayTrackList {
                                                tracks: album.tracks.clone(),
                                                start_idx: 0,
                                                shuffle: true,
                                            };
                                        }
                                    });
                                }
                            });
                        });
                    });

                ui.add_space(16.0);
                for (idx, tr) in album.tracks.iter().enumerate() {
                    if let Some(act) = render_track_row(
                        ui,
                        ctx,
                        p,
                        artwork,
                        tr,
                        Some(idx + 1),
                        current_track_id == Some(tr.id.as_str()),
                        is_playing,
                    ) {
                        if matches!(act, ExploreAction::PlayTrack(_)) {
                            action = ExploreAction::PlayTrackList {
                                tracks: album.tracks.clone(),
                                start_idx: idx,
                                shuffle: false,
                            };
                        } else {
                            action = act;
                        }
                    }
                    ui.add_space(4.0);
                }
                ui.add_space(20.0);
            }
        });

    action
}

pub fn render_playlist_detail_view(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    artwork: &mut ArtworkManager,
    state: &DetailState<PlaylistDetail>,
    current_track_id: Option<&str>,
    is_playing: bool,
) -> ExploreAction {
    let mut action = ExploreAction::None;

    ScrollArea::vertical()
        .id_salt("playlist_detail_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| match state {
            DetailState::Loading => {
                ui.add_space(24.0);
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(RichText::new("プレイリストを読み込み中...").color(p.text_sub));
                });
            }
            DetailState::Error(err) => {
                ui.add_space(20.0);
                ui.label(RichText::new(err).color(p.text_sub));
            }
            DetailState::Loaded(pl) => {
                let avail_w = ui.available_width();
                Frame::new()
                    .fill(p.card_bg)
                    .stroke(Stroke::new(1.0_f32, p.line_hair))
                    .corner_radius(CornerRadius::same(20))
                    .inner_margin(Margin::symmetric(20, 18))
                    .show(ui, |ui| {
                        ui.set_width((avail_w - 40.0).max(200.0));
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 18.0;
                            let (cover_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(136.0), Sense::hover());
                            if let Some(tex) = pl
                                .thumbnail_url
                                .as_deref()
                                .and_then(|u| artwork.thumbnail(u, ctx))
                            {
                                ui.put(
                                    cover_rect,
                                    egui::Image::new((tex.id(), cover_rect.size()))
                                        .corner_radius(CornerRadius::same(16)),
                                );
                            } else {
                                ui.painter().rect_filled(
                                    cover_rect,
                                    CornerRadius::same(16),
                                    rgba(p.text_primary, 0.08),
                                );
                                paint_music_note_icon(
                                    ui.painter(),
                                    cover_rect.shrink(36.0),
                                    p.text_sub,
                                );
                            }

                            ui.vertical(|ui| {
                                ui.label(
                                    RichText::new("プレイリスト")
                                        .size(11.5)
                                        .strong()
                                        .color(p.accent),
                                );
                                ui.label(
                                    RichText::new(&pl.name)
                                        .size(24.0)
                                        .strong()
                                        .color(p.text_primary),
                                );
                                let count = pl.track_count.unwrap_or(pl.tracks.len() as u64);
                                let meta = format!(
                                    "{} · {}曲",
                                    pl.author.as_deref().unwrap_or("YouTube Music"),
                                    count
                                );
                                ui.label(RichText::new(meta).size(13.0).color(p.text_sub));
                                ui.add_space(12.0);
                                if !pl.tracks.is_empty() {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 10.0;
                                        if glass_pill_button(
                                            ui,
                                            34.0,
                                            true,
                                            "",
                                            p,
                                            Some("すべて再生"),
                                            None,
                                        )
                                        .clicked()
                                        {
                                            action = ExploreAction::PlayTrackList {
                                                tracks: pl.tracks.clone(),
                                                start_idx: 0,
                                                shuffle: false,
                                            };
                                        }
                                        if glass_pill_button(
                                            ui,
                                            34.0,
                                            false,
                                            "",
                                            p,
                                            Some("シャッフル"),
                                            None,
                                        )
                                        .clicked()
                                        {
                                            action = ExploreAction::PlayTrackList {
                                                tracks: pl.tracks.clone(),
                                                start_idx: 0,
                                                shuffle: true,
                                            };
                                        }
                                    });
                                }
                            });
                        });
                    });

                ui.add_space(16.0);
                for (idx, tr) in pl.tracks.iter().enumerate() {
                    if let Some(act) = render_track_row(
                        ui,
                        ctx,
                        p,
                        artwork,
                        tr,
                        Some(idx + 1),
                        current_track_id == Some(tr.id.as_str()),
                        is_playing,
                    ) {
                        if matches!(act, ExploreAction::PlayTrack(_)) {
                            action = ExploreAction::PlayTrackList {
                                tracks: pl.tracks.clone(),
                                start_idx: idx,
                                shuffle: false,
                            };
                        } else {
                            action = act;
                        }
                    }
                    ui.add_space(4.0);
                }
                ui.add_space(20.0);
            }
        });

    action
}

fn render_album_grid(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    artwork: &mut ArtworkManager,
    albums: &[AlbumSummary],
    avail_w: f32,
) -> Option<ExploreAction> {
    let mut act = None;
    let gap = 16.0;
    let cols = ((avail_w + gap) / 172.0).floor().max(2.0) as usize;
    let card_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32).min(186.0);

    for chunk in albums.chunks(cols) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for al in chunk {
                ui.vertical(|ui| {
                    ui.set_width(card_w);
                    let (img_rect, img_resp) =
                        ui.allocate_exact_size(Vec2::splat(card_w), Sense::click());
                    if let Some(tex) = al
                        .cover_url
                        .as_deref()
                        .and_then(|u| artwork.thumbnail(u, ctx))
                    {
                        ui.put(
                            img_rect,
                            egui::Image::new((tex.id(), img_rect.size()))
                                .corner_radius(CornerRadius::same(16)),
                        );
                    } else {
                        ui.painter().rect_filled(
                            img_rect,
                            CornerRadius::same(16),
                            rgba(p.text_primary, 0.08),
                        );
                        paint_music_note_icon(ui.painter(), img_rect.shrink(40.0), p.text_sub);
                    }
                    ui.add_space(6.0);
                    let title_resp = ui.add(
                        egui::Label::new(
                            RichText::new(&al.name)
                                .size(13.5)
                                .strong()
                                .color(p.text_primary),
                        )
                        .truncate()
                        .sense(Sense::click()),
                    );
                    let sub = format!(
                        "{}{}",
                        al.artists_display(),
                        al.year.map(|y| format!(" · {}", y)).unwrap_or_default()
                    );
                    ui.add(
                        egui::Label::new(RichText::new(sub).size(12.0).color(p.text_sub))
                            .truncate(),
                    );
                    if img_resp.hovered() || title_resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if img_resp.clicked() || title_resp.clicked() {
                        act = Some(ExploreAction::OpenAlbum(al.id.clone()));
                    }
                });
            }
        });
        ui.add_space(14.0);
    }
    act
}

fn render_artist_grid(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    artwork: &mut ArtworkManager,
    artists: &[ArtistSummary],
    avail_w: f32,
) -> Option<ExploreAction> {
    let mut act = None;
    let gap = 16.0;
    let cols = ((avail_w + gap) / 160.0).floor().max(2.0) as usize;
    let card_w = ((avail_w - gap * (cols as f32 - 1.0)) / cols as f32).min(168.0);

    for chunk in artists.chunks(cols) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for ar in chunk {
                ui.vertical(|ui| {
                    ui.set_width(card_w);
                    let (img_rect, img_resp) =
                        ui.allocate_exact_size(Vec2::splat(card_w), Sense::click());
                    let cr = CornerRadius::same((card_w * 0.5).min(120.0) as u8);
                    if let Some(tex) = ar
                        .avatar_url
                        .as_deref()
                        .and_then(|u| artwork.thumbnail(u, ctx))
                    {
                        ui.put(
                            img_rect,
                            egui::Image::new((tex.id(), img_rect.size())).corner_radius(cr),
                        );
                    } else {
                        ui.painter().circle_filled(
                            img_rect.center(),
                            card_w * 0.5,
                            rgba(p.accent, 0.16),
                        );
                        paint_artist_icon(ui.painter(), img_rect.shrink(38.0), p.text_sub);
                    }
                    ui.add_space(6.0);
                    ui.with_layout(Layout::top_down(Align::Center), |ui| {
                        let title_resp = ui.add(
                            egui::Label::new(
                                RichText::new(&ar.name)
                                    .size(13.5)
                                    .strong()
                                    .color(p.text_primary),
                            )
                            .truncate()
                            .sense(Sense::click()),
                        );
                        if img_resp.hovered() || title_resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if img_resp.clicked() || title_resp.clicked() {
                            act = Some(ExploreAction::OpenArtist(ar.id.clone()));
                        }
                    });
                });
            }
        });
        ui.add_space(14.0);
    }
    act
}

fn render_track_row(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    artwork: &mut ArtworkManager,
    track: &Track,
    index_num: Option<usize>,
    is_current: bool,
    is_playing: bool,
) -> Option<ExploreAction> {
    let mut act = None;
    let time_s = ui.input(|i| i.time);
    let row_resp = Frame::new()
        .fill(if is_current {
            rgba(p.accent, 0.16)
        } else {
            p.card_bg
        })
        .stroke(Stroke::new(
            1.0_f32,
            if is_current {
                rgba(p.accent, 0.45)
            } else {
                p.line_hair
            },
        ))
        .corner_radius(CornerRadius::same(metrics::SEARCH_ROW_RADIUS))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 24.0).max(200.0));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;

                if let Some(num) = index_num {
                    let (idx_rect, _) = ui.allocate_exact_size(Vec2::new(22.0, 46.0), Sense::hover());
                    if is_current {
                        paint_eq_bars(ui.painter(), idx_rect, p.accent, is_playing, time_s);
                    } else {
                        ui.painter().text(
                            idx_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            format!("{}", num),
                            egui::FontId::proportional(12.5),
                            p.text_sub,
                        );
                    }
                }

                let (thumb_rect, _) = ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
                if let Some(tex) = track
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
                    paint_music_note_icon(ui.painter(), thumb_rect.shrink(12.0), p.text_sub);
                }
                if is_current && index_num.is_none() {
                    ui.painter().rect_filled(
                        thumb_rect,
                        CornerRadius::same(10),
                        Color32::from_rgba_unmultiplied(10, 9, 16, 130),
                    );
                    paint_eq_bars(
                        ui.painter(),
                        thumb_rect.shrink(12.0),
                        p.accent,
                        is_playing,
                        time_s,
                    );
                }

                let meta_w = (ui.available_width() - 130.0).max(80.0);
                ui.vertical(|ui| {
                    ui.set_width(meta_w);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&track.title)
                                .size(14.0)
                                .strong()
                                .color(if is_current { p.accent } else { p.text_primary }),
                        )
                        .truncate(),
                    );
                    let mut sub = track.artists_display();
                    if let Some(album) = &track.album {
                        if !album.is_empty() {
                            sub.push_str(" · ");
                            sub.push_str(album);
                        }
                    }
                    let artist_resp = ui.add(
                        egui::Label::new(RichText::new(sub).size(12.0).color(p.text_sub))
                            .truncate()
                            .sense(Sense::click()),
                    );
                    if artist_resp.hovered() && track.artist_id.is_some() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if artist_resp.clicked() {
                        if let Some(aid) = &track.artist_id {
                            act = Some(ExploreAction::OpenArtist(aid.clone()));
                        }
                    }
                });

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let (q_rect, q_resp) =
                        ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                    ui.painter().circle_filled(
                        q_rect.center(),
                        14.0,
                        if q_resp.hovered() {
                            rgba(p.text_primary, 0.14)
                        } else {
                            rgba(p.text_primary, 0.05)
                        },
                    );
                    paint_plus_icon(ui.painter(), q_rect.shrink(6.0), p.text_primary);
                    if q_resp.on_hover_text("キューに追加").clicked() {
                        act = Some(ExploreAction::AddToQueue(track.clone()));
                    }

                    let (pn_rect, pn_resp) =
                        ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
                    ui.painter().circle_filled(
                        pn_rect.center(),
                        14.0,
                        if pn_resp.hovered() {
                            rgba(p.text_primary, 0.14)
                        } else {
                            rgba(p.text_primary, 0.05)
                        },
                    );
                    paint_play_next_icon(ui.painter(), pn_rect.shrink(5.0), p.text_primary);
                    if pn_resp.on_hover_text("次に再生").clicked() {
                        act = Some(ExploreAction::PlayNext(track.clone()));
                    }

                    if let Some(dur) = track.duration_secs {
                        ui.label(
                            RichText::new(format_duration(dur))
                                .size(12.0)
                                .color(p.text_sub),
                        );
                    }
                });
            });
        })
        .response;

    let click_resp = row_resp.interact(Sense::click());
    if click_resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if click_resp.clicked() && act.is_none() {
        act = Some(ExploreAction::PlayTrack(track.clone()));
    }
    act
}

fn render_album_row(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    artwork: &mut ArtworkManager,
    album: &AlbumSummary,
) -> Option<ExploreAction> {
    let mut act = None;
    let resp = Frame::new()
        .fill(p.card_bg)
        .stroke(Stroke::new(1.0_f32, p.line_hair))
        .corner_radius(CornerRadius::same(metrics::SEARCH_ROW_RADIUS))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 24.0).max(200.0));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let (thumb_rect, _) = ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
                if let Some(tex) = album
                    .cover_url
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
                    paint_music_note_icon(ui.painter(), thumb_rect.shrink(12.0), p.text_sub);
                }

                ui.vertical(|ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(&album.name)
                                .size(14.0)
                                .strong()
                                .color(p.text_primary),
                        )
                        .truncate(),
                    );
                    let sub = format!(
                        "{} · {}{}",
                        album.album_type,
                        album.artists_display(),
                        album.year.map(|y| format!(" · {}", y)).unwrap_or_default()
                    );
                    ui.add(
                        egui::Label::new(RichText::new(sub).size(12.0).color(p.text_sub))
                            .truncate(),
                    );
                });
            });
        })
        .response
        .interact(Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked() {
        act = Some(ExploreAction::OpenAlbum(album.id.clone()));
    }
    act
}

fn render_artist_row(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    artwork: &mut ArtworkManager,
    artist: &ArtistSummary,
) -> Option<ExploreAction> {
    let mut act = None;
    let resp = Frame::new()
        .fill(p.card_bg)
        .stroke(Stroke::new(1.0_f32, p.line_hair))
        .corner_radius(CornerRadius::same(metrics::SEARCH_ROW_RADIUS))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 24.0).max(200.0));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let (thumb_rect, _) = ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
                if let Some(tex) = artist
                    .avatar_url
                    .as_deref()
                    .and_then(|u| artwork.thumbnail(u, ctx))
                {
                    ui.put(
                        thumb_rect,
                        egui::Image::new((tex.id(), thumb_rect.size()))
                            .corner_radius(CornerRadius::same(23)),
                    );
                } else {
                    ui.painter()
                        .circle_filled(thumb_rect.center(), 23.0, rgba(p.accent, 0.16));
                    paint_artist_icon(ui.painter(), thumb_rect.shrink(12.0), p.text_sub);
                }

                ui.vertical(|ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(&artist.name)
                                .size(14.0)
                                .strong()
                                .color(p.text_primary),
                        )
                        .truncate(),
                    );
                    let sub = artist
                        .subscriber_count
                        .map(|c| format!("アーティスト · 登録者 {} 人", c))
                        .unwrap_or_else(|| "アーティスト".to_string());
                    ui.add(
                        egui::Label::new(RichText::new(sub).size(12.0).color(p.text_sub))
                            .truncate(),
                    );
                });
            });
        })
        .response
        .interact(Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked() {
        act = Some(ExploreAction::OpenArtist(artist.id.clone()));
    }
    act
}

fn render_playlist_row(
    ui: &mut egui::Ui,
    ctx: &egui::Context,
    p: &ThemePalette,
    artwork: &mut ArtworkManager,
    pl: &PlaylistSummary,
) -> Option<ExploreAction> {
    let mut act = None;
    let resp = Frame::new()
        .fill(p.card_bg)
        .stroke(Stroke::new(1.0_f32, p.line_hair))
        .corner_radius(CornerRadius::same(metrics::SEARCH_ROW_RADIUS))
        .inner_margin(Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.set_width((ui.available_width() - 24.0).max(200.0));
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let (thumb_rect, _) = ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
                if let Some(tex) = pl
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
                    paint_shuffle_icon(ui.painter(), thumb_rect.shrink(14.0), p.text_sub);
                }

                ui.vertical(|ui| {
                    ui.add(
                        egui::Label::new(
                            RichText::new(&pl.name)
                                .size(14.0)
                                .strong()
                                .color(p.text_primary),
                        )
                        .truncate(),
                    );
                    let sub = format!(
                        "プレイリスト · {}{}",
                        pl.author.as_deref().unwrap_or("YouTube Music"),
                        pl.track_count
                            .map(|c| format!(" · {}曲", c))
                            .unwrap_or_default()
                    );
                    ui.add(
                        egui::Label::new(RichText::new(sub).size(12.0).color(p.text_sub))
                            .truncate(),
                    );
                });
            });
        })
        .response
        .interact(Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked() {
        act = Some(ExploreAction::OpenPlaylist(pl.id.clone()));
    }
    act
}
