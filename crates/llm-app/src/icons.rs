use std::f32::consts::{PI, TAU};
use std::ops::RangeInclusive;

use egui::epaint::{Mesh, PathShape, Vertex};
use egui::{Color32, CornerRadius, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2};

use crate::theme::ThemePalette;

/// Paints the Lunar brand crescent + play triangle icon (fallback when PNG asset is unavailable).
pub fn paint_lunar_brand_icon(painter: &egui::Painter, rect: Rect) {
    let center = rect.center();
    let r = rect.width().min(rect.height()) * 0.44;
    let inner_center = Pos2::new(center.x + r * 0.28, center.y);
    let inner_r = r * 0.78;
    let steps = 24usize;
    let a_start = 52.0_f32.to_radians();
    let a_end = 308.0_f32.to_radians();
    let crescent_color = Color32::from_rgb(168, 95, 168);

    let mut mesh = Mesh::default();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let angle = a_start + (a_end - a_start) * t;
        let outer_p = Pos2::new(center.x + r * angle.cos(), center.y + r * angle.sin());
        let inner_p = Pos2::new(
            inner_center.x + inner_r * angle.cos(),
            inner_center.y + inner_r * angle.sin(),
        );
        mesh.vertices.push(Vertex {
            pos: outer_p,
            uv: Pos2::ZERO,
            color: crescent_color,
        });
        mesh.vertices.push(Vertex {
            pos: inner_p,
            uv: Pos2::ZERO,
            color: crescent_color,
        });
    }
    for i in 0..steps {
        let b = (i * 2) as u32;
        mesh.indices
            .extend_from_slice(&[b, b + 1, b + 2, b + 1, b + 3, b + 2]);
    }
    painter.add(egui::Shape::mesh(mesh));

    // Small play triangle nestled in the crescent opening
    let p0 = Pos2::new(center.x + r * 0.14, center.y - r * 0.34);
    let p1 = Pos2::new(center.x + r * 0.76, center.y);
    let p2 = Pos2::new(center.x + r * 0.14, center.y + r * 0.34);
    painter.add(PathShape::convex_polygon(
        vec![p0, p1, p2],
        Color32::from_rgb(232, 118, 111),
        Stroke::NONE,
    ));
}

pub fn paint_search_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let s = rect.width().min(rect.height());
    let stroke_w = (s * 0.11).max(1.5);
    let lens_r = s * 0.28;
    let lens_center = Pos2::new(
        rect.left() + s * 0.42,
        rect.top() + s * 0.42,
    );
    painter.circle_stroke(lens_center, lens_r, Stroke::new(stroke_w, color));
    let dir = Vec2::new(0.707, 0.707);
    let handle_start = lens_center + dir * lens_r;
    let handle_end = lens_center + dir * (lens_r + s * 0.28);
    painter.line_segment([handle_start, handle_end], Stroke::new(stroke_w * 1.15, color));
}

pub fn paint_settings_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let outer_r = s * 0.36;
    let tooth_r = s * 0.44;
    let inner_r = s * 0.15;
    let stroke_w = (s * 0.10).max(1.5);

    painter.circle_stroke(c, outer_r * 0.78, Stroke::new(stroke_w, color));
    painter.circle_stroke(c, inner_r, Stroke::new(stroke_w, color));

    for i in 0..8 {
        let angle = (i as f32) * (TAU / 8.0);
        let dir = Vec2::new(angle.cos(), angle.sin());
        let p0 = c + dir * (outer_r * 0.72);
        let p1 = c + dir * tooth_r;
        painter.line_segment([p0, p1], Stroke::new(stroke_w * 1.35, color));
    }
}

pub fn paint_queue_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let s = rect.width().min(rect.height());
    let x0 = rect.left() + s * 0.12;
    let stroke_w = (s * 0.095).max(1.5);

    let y1 = rect.top() + s * 0.26;
    let y2 = rect.top() + s * 0.48;
    let y3 = rect.top() + s * 0.70;
    painter.line_segment(
        [Pos2::new(x0, y1), Pos2::new(x0 + s * 0.56, y1)],
        Stroke::new(stroke_w, color),
    );
    painter.line_segment(
        [Pos2::new(x0, y2), Pos2::new(x0 + s * 0.56, y2)],
        Stroke::new(stroke_w, color),
    );
    painter.line_segment(
        [Pos2::new(x0, y3), Pos2::new(x0 + s * 0.34, y3)],
        Stroke::new(stroke_w, color),
    );

    // Small play triangle at bottom-right
    let tx = rect.left() + s * 0.62;
    let ty = rect.top() + s * 0.68;
    let ts = s * 0.22;
    painter.add(PathShape::convex_polygon(
        vec![
            Pos2::new(tx, ty - ts * 0.65),
            Pos2::new(tx + ts, ty),
            Pos2::new(tx, ty + ts * 0.65),
        ],
        color,
        Stroke::NONE,
    ));
}

pub fn paint_play_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let dx = s * 0.26;
    let dy = s * 0.32;
    let offset = s * 0.04;
    painter.add(PathShape::convex_polygon(
        vec![
            Pos2::new(c.x - dx + offset, c.y - dy),
            Pos2::new(c.x + dx + offset, c.y),
            Pos2::new(c.x - dx + offset, c.y + dy),
        ],
        color,
        Stroke::NONE,
    ));
}

pub fn paint_pause_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let bar_w = s * 0.16;
    let bar_h = s * 0.56;
    let gap = s * 0.12;
    let left_rect = Rect::from_center_size(Pos2::new(c.x - gap - bar_w * 0.5, c.y), Vec2::new(bar_w, bar_h));
    let right_rect = Rect::from_center_size(Pos2::new(c.x + gap + bar_w * 0.5, c.y), Vec2::new(bar_w, bar_h));
    painter.rect_filled(left_rect, 1.5, color);
    painter.rect_filled(right_rect, 1.5, color);
}

pub fn paint_prev_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let bar_w = (s * 0.10).max(1.8);
    let h = s * 0.52;
    let bar_rect = Rect::from_center_size(Pos2::new(c.x - s * 0.24, c.y), Vec2::new(bar_w, h));
    painter.rect_filled(bar_rect, 1.0, color);

    painter.add(PathShape::convex_polygon(
        vec![
            Pos2::new(c.x - s * 0.14, c.y),
            Pos2::new(c.x + s * 0.28, c.y - h * 0.5),
            Pos2::new(c.x + s * 0.28, c.y + h * 0.5),
        ],
        color,
        Stroke::NONE,
    ));
}

pub fn paint_next_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let bar_w = (s * 0.10).max(1.8);
    let h = s * 0.52;
    let bar_rect = Rect::from_center_size(Pos2::new(c.x + s * 0.24, c.y), Vec2::new(bar_w, h));
    painter.rect_filled(bar_rect, 1.0, color);

    painter.add(PathShape::convex_polygon(
        vec![
            Pos2::new(c.x + s * 0.14, c.y),
            Pos2::new(c.x - s * 0.28, c.y - h * 0.5),
            Pos2::new(c.x - s * 0.28, c.y + h * 0.5),
        ],
        color,
        Stroke::NONE,
    ));
}

pub fn paint_shuffle_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let s = rect.width().min(rect.height());
    let w = (s * 0.095).max(1.4);
    let l = rect.left() + s * 0.16;
    let r = rect.right() - s * 0.16;
    let t = rect.top() + s * 0.28;
    let b = rect.bottom() - s * 0.28;
    let mid_l = rect.left() + s * 0.42;
    let mid_r = rect.left() + s * 0.58;

    // Two crossing paths
    painter.line_segment([Pos2::new(l, t), Pos2::new(mid_l, t)], Stroke::new(w, color));
    painter.line_segment([Pos2::new(mid_l, t), Pos2::new(mid_r, b)], Stroke::new(w, color));
    painter.line_segment([Pos2::new(mid_r, b), Pos2::new(r, b)], Stroke::new(w, color));

    painter.line_segment([Pos2::new(l, b), Pos2::new(mid_l, b)], Stroke::new(w, color));
    painter.line_segment([Pos2::new(mid_l, b), Pos2::new(mid_r, t)], Stroke::new(w, color));
    painter.line_segment([Pos2::new(mid_r, t), Pos2::new(r, t)], Stroke::new(w, color));

    // Arrowheads
    let ah = s * 0.12;
    painter.add(PathShape::convex_polygon(
        vec![Pos2::new(r + ah * 0.4, t), Pos2::new(r - ah, t - ah), Pos2::new(r - ah, t + ah)],
        color,
        Stroke::NONE,
    ));
    painter.add(PathShape::convex_polygon(
        vec![Pos2::new(r + ah * 0.4, b), Pos2::new(r - ah, b - ah), Pos2::new(r - ah, b + ah)],
        color,
        Stroke::NONE,
    ));
}

pub fn paint_repeat_icon(painter: &egui::Painter, rect: Rect, color: Color32, one_mode: bool) {
    let s = rect.width().min(rect.height());
    let w = (s * 0.095).max(1.4);
    let l = rect.left() + s * 0.20;
    let r = rect.right() - s * 0.20;
    let t = rect.top() + s * 0.27;
    let b = rect.bottom() - s * 0.27;

    // Top loop bar
    painter.line_segment([Pos2::new(l, t + s * 0.14), Pos2::new(l, t)], Stroke::new(w, color));
    painter.line_segment([Pos2::new(l, t), Pos2::new(r - s * 0.06, t)], Stroke::new(w, color));
    let ah = s * 0.11;
    painter.add(PathShape::convex_polygon(
        vec![Pos2::new(r + ah * 0.4, t), Pos2::new(r - ah, t - ah), Pos2::new(r - ah, t + ah)],
        color,
        Stroke::NONE,
    ));

    // Bottom loop bar
    painter.line_segment([Pos2::new(r, b - s * 0.14), Pos2::new(r, b)], Stroke::new(w, color));
    painter.line_segment([Pos2::new(r, b), Pos2::new(l + s * 0.06, b)], Stroke::new(w, color));
    painter.add(PathShape::convex_polygon(
        vec![Pos2::new(l - ah * 0.4, b), Pos2::new(l + ah, b - ah), Pos2::new(l + ah, b + ah)],
        color,
        Stroke::NONE,
    ));

    if one_mode {
        let badge_r = (s * 0.22).max(5.5);
        let badge_c = Pos2::new(rect.right() - badge_r * 0.4, rect.top() + badge_r * 0.4);
        painter.circle_filled(badge_c, badge_r, color);
        painter.text(
            badge_c,
            egui::Align2::CENTER_CENTER,
            "1",
            egui::FontId::proportional((badge_r * 1.45).max(8.0)),
            Color32::from_rgb(20, 16, 29),
        );
    }
}

pub fn paint_volume_icon(painter: &egui::Painter, rect: Rect, color: Color32, muted: bool) {
    let s = rect.width().min(rect.height());
    let c = rect.center();
    let x0 = rect.left() + s * 0.16;

    // Speaker body
    painter.add(PathShape::convex_polygon(
        vec![
            Pos2::new(x0, c.y - s * 0.13),
            Pos2::new(x0 + s * 0.16, c.y - s * 0.13),
            Pos2::new(x0 + s * 0.36, c.y - s * 0.28),
            Pos2::new(x0 + s * 0.36, c.y + s * 0.28),
            Pos2::new(x0 + s * 0.16, c.y + s * 0.13),
            Pos2::new(x0, c.y + s * 0.13),
        ],
        color,
        Stroke::NONE,
    ));

    let w = (s * 0.085).max(1.3);
    if muted {
        let mx = rect.left() + s * 0.68;
        let d = s * 0.13;
        painter.line_segment([Pos2::new(mx - d, c.y - d), Pos2::new(mx + d, c.y + d)], Stroke::new(w, color));
        painter.line_segment([Pos2::new(mx + d, c.y - d), Pos2::new(mx - d, c.y + d)], Stroke::new(w, color));
    } else {
        // Two sound wave arcs
        for (arc_r, spread) in [(s * 0.16, 0.55_f32), (s * 0.28, 0.72_f32)] {
            let origin = Pos2::new(x0 + s * 0.42, c.y);
            let mut pts = Vec::with_capacity(8);
            for i in 0..=6 {
                let t = i as f32 / 6.0;
                let a = -spread + (2.0 * spread) * t;
                pts.push(Pos2::new(origin.x + arc_r * a.cos(), origin.y + arc_r * a.sin()));
            }
            painter.add(egui::Shape::line(pts, Stroke::new(w, color)));
        }
    }
}

pub fn paint_close_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let d = rect.width().min(rect.height()) * 0.26;
    let w = (rect.width().min(rect.height()) * 0.10).max(1.5);
    painter.line_segment([Pos2::new(c.x - d, c.y - d), Pos2::new(c.x + d, c.y + d)], Stroke::new(w, color));
    painter.line_segment([Pos2::new(c.x + d, c.y - d), Pos2::new(c.x - d, c.y + d)], Stroke::new(w, color));
}

/// Library / collection icon (rounded stack of albums/books).
pub fn paint_library_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let s = rect.width().min(rect.height());
    let w = (s * 0.085).max(1.3);
    let c = rect.center();
    let box_r = Rect::from_center_size(
        Pos2::new(c.x + s * 0.06, c.y + s * 0.06),
        Vec2::splat(s * 0.56),
    );
    painter.rect_stroke(box_r, CornerRadius::same(3), Stroke::new(w, color), StrokeKind::Middle);
    // Top-left L-shelf
    let x0 = c.x - s * 0.34;
    let y0 = c.y - s * 0.34;
    let x1 = c.x + s * 0.16;
    let y1 = c.y + s * 0.16;
    painter.line_segment([Pos2::new(x0, y1), Pos2::new(x0, y0)], Stroke::new(w, color));
    painter.line_segment([Pos2::new(x0, y0), Pos2::new(x1, y0)], Stroke::new(w, color));
    // Note dot inside box
    painter.circle_filled(box_r.center(), (s * 0.09).max(1.8), color);
}

/// Heart icon (outline or filled).
pub fn paint_heart_icon(painter: &egui::Painter, rect: Rect, color: Color32, filled: bool) {
    let c = rect.center();
    let s = rect.width().min(rect.height()) * 0.42;
    let w = (rect.width().min(rect.height()) * 0.09).max(1.4);
    let pts = vec![
        Pos2::new(c.x, c.y + s * 0.78),
        Pos2::new(c.x - s * 0.86, c.y + s * 0.05),
        Pos2::new(c.x - s * 0.86, c.y - s * 0.45),
        Pos2::new(c.x - s * 0.45, c.y - s * 0.74),
        Pos2::new(c.x, c.y - s * 0.38),
        Pos2::new(c.x + s * 0.45, c.y - s * 0.74),
        Pos2::new(c.x + s * 0.86, c.y - s * 0.45),
        Pos2::new(c.x + s * 0.86, c.y + s * 0.05),
    ];
    if filled {
        painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
    } else {
        painter.add(egui::Shape::closed_line(pts, Stroke::new(w, color)));
    }
}

/// Download icon (downward arrow into a tray).
pub fn paint_download_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let w = (s * 0.09).max(1.4);
    let top_y = c.y - s * 0.32;
    let tip_y = c.y + s * 0.14;
    let wing = s * 0.20;
    painter.line_segment([Pos2::new(c.x, top_y), Pos2::new(c.x, tip_y)], Stroke::new(w, color));
    painter.line_segment(
        [Pos2::new(c.x - wing, tip_y - wing), Pos2::new(c.x, tip_y)],
        Stroke::new(w, color),
    );
    painter.line_segment(
        [Pos2::new(c.x + wing, tip_y - wing), Pos2::new(c.x, tip_y)],
        Stroke::new(w, color),
    );
    // Tray
    let y_tray = c.y + s * 0.32;
    let x_l = c.x - s * 0.32;
    let x_r = c.x + s * 0.32;
    let tick = s * 0.12;
    painter.line_segment([Pos2::new(x_l, y_tray - tick), Pos2::new(x_l, y_tray)], Stroke::new(w, color));
    painter.line_segment([Pos2::new(x_l, y_tray), Pos2::new(x_r, y_tray)], Stroke::new(w, color));
    painter.line_segment([Pos2::new(x_r, y_tray), Pos2::new(x_r, y_tray - tick)], Stroke::new(w, color));
}

/// Paints a lunar phase disc matching `.lunar-phase` in LunarMusic.
pub fn paint_moon_phase_disc(
    painter: &egui::Painter,
    rect: Rect,
    illumination_pct: u32,
    is_light: bool,
) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.42;
    let dark_fill = if is_light {
        Color32::from_rgba_unmultiplied(34, 30, 46, 38)
    } else {
        Color32::from_rgba_unmultiplied(255, 255, 255, 36)
    };
    let lit_fill = if is_light {
        Color32::from_rgb(180, 148, 86)
    } else {
        Color32::from_rgb(242, 227, 187)
    };

    painter.circle_filled(c, r, dark_fill);

    // Draw illuminated fraction as a clipped crescent/disc mesh
    let frac = (illumination_pct as f32 / 100.0).clamp(0.0, 1.0);
    if frac > 0.04 {
        let mut mesh = Mesh::default();
        let segs = 20;
        let center_idx = mesh.vertices.len() as u32;
        mesh.vertices.push(Vertex {
            pos: c,
            uv: Pos2::ZERO,
            color: lit_fill,
        });
        let start_a = -PI * 0.5;
        let end_a = PI * 0.5;
        for i in 0..=segs {
            let t = i as f32 / segs as f32;
            let a = start_a + (end_a - start_a) * t;
            mesh.vertices.push(Vertex {
                pos: Pos2::new(c.x + r * a.cos(), c.y + r * a.sin()),
                uv: Pos2::ZERO,
                color: lit_fill,
            });
        }
        // Terminator curve
        let term_x_scale = 1.0 - 2.0 * frac;
        for i in 0..=segs {
            let t = 1.0 - (i as f32 / segs as f32);
            let a = start_a + (end_a - start_a) * t;
            mesh.vertices.push(Vertex {
                pos: Pos2::new(c.x + r * term_x_scale * a.cos(), c.y + r * a.sin()),
                uv: Pos2::ZERO,
                color: lit_fill,
            });
        }
        let total = mesh.vertices.len() as u32 - 1;
        for i in 1..total {
            mesh.indices.extend_from_slice(&[center_idx, i, i + 1]);
        }
        painter.add(egui::Shape::mesh(mesh));
    }
}

/// Circular/pill ghost icon button matching `.ghost-btn` in LunarMusic.
pub fn icon_button(
    ui: &mut Ui,
    size: Vec2,
    active: bool,
    tooltip: &str,
    p: &ThemePalette,
    paint_fn: impl FnOnce(&egui::Painter, Rect, Color32),
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    let bg = if active {
        p.accent_with_alpha(46)
    } else if hovered {
        p.card_hover_bg
    } else {
        Color32::TRANSPARENT
    };
    let radius = (size.x.min(size.y) * 0.5).round() as u8;
    if bg != Color32::TRANSPARENT {
        ui.painter().rect_filled(rect, egui::CornerRadius::same(radius), bg);
    }
    if active {
        ui.painter().rect_stroke(
            rect,
            egui::CornerRadius::same(radius),
            Stroke::new(1.0_f32, p.accent_with_alpha(120)),
            StrokeKind::Inside,
        );
    }
    let fg = if active {
        p.accent
    } else if hovered {
        p.text_primary
    } else {
        p.text_sub
    };
    let icon_rect = rect.shrink2(Vec2::splat((size.x.min(size.y) * 0.22).max(4.0)));
    paint_fn(ui.painter(), icon_rect, fg);
    if !tooltip.is_empty() {
        resp.on_hover_text(tooltip)
    } else {
        resp
    }
}

/// Chevron up (expand player).
pub fn paint_expand_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let w = rect.width();
    let h = rect.height();
    let sw = (w * 0.11).max(1.6);
    painter.line_segment(
        [
            Pos2::new(rect.left() + w * 0.20, rect.top() + h * 0.65),
            Pos2::new(rect.left() + w * 0.50, rect.top() + h * 0.34),
        ],
        Stroke::new(sw, color),
    );
    painter.line_segment(
        [
            Pos2::new(rect.left() + w * 0.50, rect.top() + h * 0.34),
            Pos2::new(rect.left() + w * 0.80, rect.top() + h * 0.65),
        ],
        Stroke::new(sw, color),
    );
}

/// Chevron down (collapse player).
pub fn paint_collapse_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let w = rect.width();
    let h = rect.height();
    let sw = (w * 0.11).max(1.6);
    painter.line_segment(
        [
            Pos2::new(rect.left() + w * 0.20, rect.top() + h * 0.35),
            Pos2::new(rect.left() + w * 0.50, rect.top() + h * 0.66),
        ],
        Stroke::new(sw, color),
    );
    painter.line_segment(
        [
            Pos2::new(rect.left() + w * 0.50, rect.top() + h * 0.66),
            Pos2::new(rect.left() + w * 0.80, rect.top() + h * 0.35),
        ],
        Stroke::new(sw, color),
    );
}

/// Four-corner theater/expand frame icon.
pub fn paint_theater_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let w = rect.width();
    let h = rect.height();
    let sw = (w * 0.10).max(1.5);
    let st = Stroke::new(sw, color);
    let l = rect.left() + w * 0.16;
    let r = rect.left() + w * 0.84;
    let t = rect.top() + h * 0.16;
    let b = rect.top() + h * 0.84;
    let arm = w * 0.22;
    painter.line_segment([Pos2::new(l, t + arm), Pos2::new(l, t)], st);
    painter.line_segment([Pos2::new(l, t), Pos2::new(l + arm, t)], st);
    painter.line_segment([Pos2::new(r - arm, t), Pos2::new(r, t)], st);
    painter.line_segment([Pos2::new(r, t), Pos2::new(r, t + arm)], st);
    painter.line_segment([Pos2::new(l, b - arm), Pos2::new(l, b)], st);
    painter.line_segment([Pos2::new(l, b), Pos2::new(l + arm, b)], st);
    painter.line_segment([Pos2::new(r - arm, b), Pos2::new(r, b)], st);
    painter.line_segment([Pos2::new(r, b), Pos2::new(r, b - arm)], st);
}

/// Pitch (note + up/down indicator).
pub fn paint_pitch_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let w = rect.width();
    let h = rect.height();
    let sw = (w * 0.10).max(1.4);
    let head = Pos2::new(rect.left() + w * 0.34, rect.top() + h * 0.72);
    painter.circle_filled(head, w * 0.14, color);
    let stem_x = head.x + w * 0.11;
    painter.line_segment(
        [Pos2::new(stem_x, head.y), Pos2::new(stem_x, rect.top() + h * 0.20)],
        Stroke::new(sw, color),
    );
    painter.line_segment(
        [
            Pos2::new(stem_x, rect.top() + h * 0.20),
            Pos2::new(rect.left() + w * 0.62, rect.top() + h * 0.26),
        ],
        Stroke::new(sw * 1.2, color),
    );
    // Up/down arrows on the right
    let ax = rect.left() + w * 0.78;
    painter.line_segment(
        [Pos2::new(ax, rect.top() + h * 0.22), Pos2::new(ax, rect.top() + h * 0.78)],
        Stroke::new(sw * 0.85, color),
    );
    painter.line_segment(
        [Pos2::new(ax - w * 0.10, rect.top() + h * 0.34), Pos2::new(ax, rect.top() + h * 0.20)],
        Stroke::new(sw * 0.85, color),
    );
    painter.line_segment(
        [Pos2::new(ax + w * 0.10, rect.top() + h * 0.34), Pos2::new(ax, rect.top() + h * 0.20)],
        Stroke::new(sw * 0.85, color),
    );
}

/// A-B loop arrows icon.
pub fn paint_ab_loop_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let w = rect.width();
    let h = rect.height();
    let sw = (w * 0.10).max(1.4);
    let st = Stroke::new(sw, color);
    let y1 = rect.top() + h * 0.34;
    let y2 = rect.top() + h * 0.66;
    painter.circle_filled(Pos2::new(rect.left() + w * 0.18, y1), w * 0.08, color);
    painter.line_segment([Pos2::new(rect.left() + w * 0.28, y1), Pos2::new(rect.left() + w * 0.78, y1)], st);
    painter.line_segment([Pos2::new(rect.left() + w * 0.64, y1 - h * 0.12), Pos2::new(rect.left() + w * 0.78, y1)], st);
    painter.line_segment([Pos2::new(rect.left() + w * 0.64, y1 + h * 0.12), Pos2::new(rect.left() + w * 0.78, y1)], st);

    painter.circle_filled(Pos2::new(rect.left() + w * 0.82, y2), w * 0.08, color);
    painter.line_segment([Pos2::new(rect.left() + w * 0.72, y2), Pos2::new(rect.left() + w * 0.22, y2)], st);
    painter.line_segment([Pos2::new(rect.left() + w * 0.36, y2 - h * 0.12), Pos2::new(rect.left() + w * 0.22, y2)], st);
    painter.line_segment([Pos2::new(rect.left() + w * 0.36, y2 + h * 0.12), Pos2::new(rect.left() + w * 0.22, y2)], st);
}

/// Sleep timer clock icon.
pub fn paint_sleep_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let r = rect.width().min(rect.height()) * 0.38;
    let sw = (r * 0.20).max(1.4);
    painter.circle_stroke(c, r, Stroke::new(sw, color));
    painter.line_segment([c, Pos2::new(c.x, c.y - r * 0.55)], Stroke::new(sw, color));
    painter.line_segment([c, Pos2::new(c.x + r * 0.45, c.y + r * 0.25)], Stroke::new(sw, color));
}

/// House icon matching `#homeBtn` SVG in `index.html`.
pub fn paint_home_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let w = rect.width();
    let h = rect.height();
    let roof = vec![
        Pos2::new(rect.left() + w * 0.50, rect.top() + h * 0.14),
        Pos2::new(rect.left() + w * 0.88, rect.top() + h * 0.48),
        Pos2::new(rect.left() + w * 0.76, rect.top() + h * 0.48),
        Pos2::new(rect.left() + w * 0.76, rect.top() + h * 0.84),
        Pos2::new(rect.left() + w * 0.58, rect.top() + h * 0.84),
        Pos2::new(rect.left() + w * 0.58, rect.top() + h * 0.60),
        Pos2::new(rect.left() + w * 0.42, rect.top() + h * 0.60),
        Pos2::new(rect.left() + w * 0.42, rect.top() + h * 0.84),
        Pos2::new(rect.left() + w * 0.24, rect.top() + h * 0.84),
        Pos2::new(rect.left() + w * 0.24, rect.top() + h * 0.48),
        Pos2::new(rect.left() + w * 0.12, rect.top() + h * 0.48),
    ];
    painter.add(egui::Shape::convex_polygon(
        vec![roof[0], roof[1], roof[10]],
        color,
        Stroke::NONE,
    ));
    painter.rect_filled(
        Rect::from_min_max(roof[9], Pos2::new(roof[7].x, roof[7].y)),
        CornerRadius::same(1),
        color,
    );
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(roof[4].x, roof[2].y),
            Pos2::new(roof[3].x, roof[3].y),
        ),
        CornerRadius::same(1),
        color,
    );
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(roof[9].x, roof[9].y),
            Pos2::new(roof[2].x, roof[6].y),
        ),
        CornerRadius::ZERO,
        color,
    );
}

/// 3 vertical bars matching `#statsBtn` SVG in `index.html`.
pub fn paint_stats_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let w = rect.width();
    let h = rect.height();
    let bar_w = (w * 0.15).max(2.0);
    let bottom = rect.top() + h * 0.80;
    let specs = [(0.24, 0.46), (0.50, 0.22), (0.76, 0.58)];
    for (x_frac, top_frac) in specs {
        let cx = rect.left() + w * x_frac;
        let r = Rect::from_min_max(
            Pos2::new(cx - bar_w * 0.5, rect.top() + h * top_frac),
            Pos2::new(cx + bar_w * 0.5, bottom),
        );
        painter.rect_filled(r, CornerRadius::same(1), color);
    }
}

/// Sharp 3-line lyrics / caption icon.
pub fn paint_lyrics_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let w = rect.width();
    let h = rect.height();
    let sw = (w * 0.10).max(1.5);
    let l = rect.left() + w * 0.16;
    let lines = [(0.28, 0.68), (0.50, 0.52), (0.72, 0.60)];
    for (y_frac, len_frac) in lines {
        let y = rect.top() + h * y_frac;
        painter.line_segment(
            [Pos2::new(l, y), Pos2::new(l + w * len_frac, y)],
            Stroke::new(sw, color),
        );
    }
}

/// Left triangle navigation arrow matching `#navBack` in `index.html`.
pub fn paint_back_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let w = rect.width();
    let h = rect.height();
    let pts = vec![
        Pos2::new(rect.left() + w * 0.30, rect.top() + h * 0.50),
        Pos2::new(rect.left() + w * 0.66, rect.top() + h * 0.22),
        Pos2::new(rect.left() + w * 0.66, rect.top() + h * 0.78),
    ];
    painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

/// Right triangle navigation arrow matching `#navForward` in `index.html`.
pub fn paint_forward_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let w = rect.width();
    let h = rect.height();
    let pts = vec![
        Pos2::new(rect.left() + w * 0.70, rect.top() + h * 0.50),
        Pos2::new(rect.left() + w * 0.34, rect.top() + h * 0.22),
        Pos2::new(rect.left() + w * 0.34, rect.top() + h * 0.78),
    ];
    painter.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

/// Minimalist person silhouette for artist avatar fallback.
pub fn paint_artist_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    painter.circle_filled(Pos2::new(c.x, rect.top() + s * 0.36), s * 0.16, color);
    let shoulders = Rect::from_center_size(
        Pos2::new(c.x, rect.top() + s * 0.72),
        Vec2::new(s * 0.52, s * 0.26),
    );
    painter.rect_filled(shoulders, CornerRadius::same((s * 0.13) as u8), color);
}

/// Disc outline placeholder matching `#artPlaceholder` SVG in `index.html`.
pub fn paint_art_placeholder_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let ring_col = Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        ((color.a() as f32) * 0.55) as u8,
    );
    let dot_col = Color32::from_rgba_unmultiplied(
        color.r(),
        color.g(),
        color.b(),
        ((color.a() as f32) * 0.70) as u8,
    );
    painter.circle_stroke(c, s * 0.30, Stroke::new((s * 0.022).max(1.8), ring_col));
    painter.circle_filled(c, (s * 0.038).max(3.0), dot_col);
}

/// Crisp vector eighth-note icon for small thumbnail placeholders.
pub fn paint_music_note_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let w = rect.width();
    let h = rect.height();
    let sw = (w * 0.11).max(1.4);
    let head = Pos2::new(rect.left() + w * 0.38, rect.top() + h * 0.70);
    painter.circle_filled(head, (w * 0.15).max(2.5), color);
    let stem_x = head.x + (w * 0.11).max(1.8);
    let top_y = rect.top() + h * 0.22;
    painter.line_segment(
        [Pos2::new(stem_x, head.y), Pos2::new(stem_x, top_y)],
        Stroke::new(sw, color),
    );
    painter.line_segment(
        [
            Pos2::new(stem_x, top_y),
            Pos2::new(rect.left() + w * 0.72, rect.top() + h * 0.32),
        ],
        Stroke::new(sw * 1.25, color),
    );
}

/// Sharp monochrome `+` cross icon.
pub fn paint_plus_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let c = rect.center();
    let arm = rect.width().min(rect.height()) * 0.30;
    let sw = (rect.width().min(rect.height()) * 0.11).max(1.5);
    painter.line_segment(
        [Pos2::new(c.x - arm, c.y), Pos2::new(c.x + arm, c.y)],
        Stroke::new(sw, color),
    );
    painter.line_segment(
        [Pos2::new(c.x, c.y - arm), Pos2::new(c.x, c.y + arm)],
        Stroke::new(sw, color),
    );
}

/// Sharp "Play Next" icon (two queue lines + small forward play triangle).
pub fn paint_play_next_icon(painter: &egui::Painter, rect: Rect, color: Color32) {
    let s = rect.width().min(rect.height());
    let sw = (s * 0.10).max(1.4);
    let l = rect.left() + s * 0.14;
    let y1 = rect.top() + s * 0.30;
    let y2 = rect.top() + s * 0.52;
    let y3 = rect.top() + s * 0.74;
    painter.line_segment([Pos2::new(l, y1), Pos2::new(l + s * 0.42, y1)], Stroke::new(sw, color));
    painter.line_segment([Pos2::new(l, y2), Pos2::new(l + s * 0.42, y2)], Stroke::new(sw, color));
    painter.line_segment([Pos2::new(l, y3), Pos2::new(l + s * 0.28, y3)], Stroke::new(sw, color));

    let tx = rect.left() + s * 0.62;
    let ty = rect.top() + s * 0.58;
    let ts = s * 0.22;
    painter.add(PathShape::convex_polygon(
        vec![
            Pos2::new(tx, ty - ts * 0.75),
            Pos2::new(tx + ts, ty),
            Pos2::new(tx, ty + ts * 0.75),
        ],
        color,
        Stroke::NONE,
    ));
}

/// 3-bar equalizer indicator matching `.eq` / `.q-eq` in `LunarMusic/renderer/style.css`.
pub fn paint_eq_bars(
    painter: &egui::Painter,
    rect: Rect,
    color: Color32,
    playing: bool,
    time_secs: f64,
) {
    let bar_w = 3.0_f32;
    let gap = 2.5_f32;
    let max_h = rect.height().min(14.0);
    let total_w = bar_w * 3.0 + gap * 2.0;
    let start_x = rect.center().x - total_w * 0.5;
    let bottom_y = rect.center().y + max_h * 0.5;
    let phases = [0.0_f64, 0.18, 0.36];

    for (i, phase) in phases.iter().enumerate() {
        let scale = if playing {
            let s = ((time_secs + phase) * 5.2).sin() * 0.5 + 0.5;
            0.36 + 0.64 * (s as f32)
        } else {
            0.36
        };
        let h = (max_h * scale).max(3.0);
        let x = start_x + (bar_w + gap) * i as f32;
        let bar_rect = Rect::from_min_max(Pos2::new(x, bottom_y - h), Pos2::new(x + bar_w, bottom_y));
        painter.rect_filled(bar_rect, CornerRadius::same(1), color);
    }
}

/// Translucent `.glass-btn` pill button matching `LunarMusic/renderer/style.css`.
pub fn glass_pill_button(
    ui: &mut Ui,
    height: f32,
    active: bool,
    tooltip: &str,
    p: &ThemePalette,
    label_opt: Option<&str>,
    paint_icon_opt: Option<&dyn Fn(&egui::Painter, Rect, Color32)>,
) -> Response {
    let icon_sz = if height >= 36.0 { 18.0 } else { 15.0 };
    let pad_x = if label_opt.is_some() { 14.0 } else { 10.0 };
    let gap = if label_opt.is_some() && paint_icon_opt.is_some() {
        6.0
    } else {
        0.0
    };
    let font_size = if height >= 36.0 { 13.5 } else { 12.5 };

    let text_galley = label_opt.map(|txt| {
        ui.painter().layout_no_wrap(
            txt.to_string(),
            egui::FontId::proportional(font_size),
            p.text_primary,
        )
    });
    let text_w = text_galley.as_ref().map(|g| g.size().x).unwrap_or(0.0);
    let icon_w = if paint_icon_opt.is_some() { icon_sz } else { 0.0 };
    let total_w = (pad_x * 2.0 + icon_w + gap + text_w).max(height);

    let (rect, resp) = ui.allocate_exact_size(Vec2::new(total_w, height), Sense::click());
    let hovered = resp.hovered();
    let radius = (height * 0.5).round() as u8;
    let cr = CornerRadius::same(radius);

    let bg = if active {
        p.accent_with_alpha(51)
    } else if hovered {
        p.card_hover_bg
    } else {
        p.card_bg
    };
    let border_col = if active {
        p.accent_with_alpha(153)
    } else {
        p.line_hair
    };

    ui.painter().rect_filled(rect, cr, bg);
    ui.painter()
        .rect_stroke(rect, cr, Stroke::new(1.0_f32, border_col), StrokeKind::Inside);

    // Subtle 1px top inner highlight
    let inset_x = (height * 0.35).min(12.0);
    ui.painter().line_segment(
        [
            Pos2::new(rect.left() + inset_x, rect.top() + 1.0),
            Pos2::new(rect.right() - inset_x, rect.top() + 1.0),
        ],
        Stroke::new(1.0_f32, p.inner_highlight),
    );

    let fg = if active { p.accent } else { p.text_primary };
    let content_w = icon_w + gap + text_w;
    let mut cursor_x = rect.center().x - content_w * 0.5;

    if let Some(paint_icon) = paint_icon_opt {
        let icon_rect = Rect::from_min_size(
            Pos2::new(cursor_x, rect.center().y - icon_sz * 0.5),
            Vec2::splat(icon_sz),
        );
        paint_icon(ui.painter(), icon_rect, fg);
        cursor_x += icon_sz + gap;
    }

    if let Some(galley) = text_galley {
        let text_pos = Pos2::new(cursor_x, rect.center().y - galley.size().y * 0.5);
        ui.painter().galley(text_pos, galley, fg);
    }

    if !tooltip.is_empty() {
        resp.on_hover_text(tooltip)
    } else {
        resp
    }
}

/// Circular `.play-btn` / `.mini-play` button matching `LunarMusic/renderer/style.css`.
pub fn play_circle_button(
    ui: &mut Ui,
    diameter: f32,
    playing: bool,
    enabled: bool,
    p: &ThemePalette,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::click());
    let hovered = enabled && resp.hovered();
    let bg = if !enabled {
        p.card_bg
    } else if hovered {
        p.play_btn_hover_bg
    } else {
        p.play_btn_bg
    };
    let border = if enabled { p.play_btn_border } else { p.line_hair };
    let fg = if enabled { p.play_btn_fg } else { p.text_sub };

    let r = diameter * 0.5;
    ui.painter().circle_filled(rect.center(), r, bg);
    ui.painter()
        .circle_stroke(rect.center(), r - 0.5, Stroke::new(1.0_f32, border));

    let icon_r = rect.shrink(diameter * 0.28);
    if playing {
        paint_pause_icon(ui.painter(), icon_r, fg);
    } else {
        paint_play_icon(ui.painter(), icon_r, fg);
    }
    resp
}

/// Slim custom slider matching `#volume` / `#barVolume` in `LunarMusic/renderer/style.css`.
pub fn paint_slim_slider(
    ui: &mut Ui,
    value: &mut f32,
    range: RangeInclusive<f32>,
    width: f32,
    p: &ThemePalette,
) -> Response {
    let (hit_rect, mut resp) =
        ui.allocate_exact_size(Vec2::new(width, 18.0), Sense::click_and_drag());
    let min = *range.start();
    let max = *range.end();
    let span = (max - min).max(f32::EPSILON);

    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let frac = ((pos.x - hit_rect.left()) / hit_rect.width().max(1.0)).clamp(0.0, 1.0);
            let next = min + frac * span;
            if (next - *value).abs() > f32::EPSILON {
                *value = next;
                resp.mark_changed();
            }
        }
    }

    let frac = ((*value - min) / span).clamp(0.0, 1.0);
    let cy = hit_rect.center().y;
    let track_rect = Rect::from_min_max(
        Pos2::new(hit_rect.left(), cy - 1.5),
        Pos2::new(hit_rect.right(), cy + 1.5),
    );
    ui.painter()
        .rect_filled(track_rect, CornerRadius::same(2), p.volume_track);

    let thumb_x = hit_rect.left() + hit_rect.width() * frac;
    if frac > 0.0 {
        let fill_rect = Rect::from_min_max(
            track_rect.left_top(),
            Pos2::new(thumb_x, track_rect.bottom()),
        );
        ui.painter()
            .rect_filled(fill_rect, CornerRadius::same(2), p.accent);
    }

    let thumb_r = if resp.hovered() || resp.dragged() {
        6.2
    } else {
        5.5
    };
    ui.painter()
        .circle_filled(Pos2::new(thumb_x, cy), thumb_r, p.thumb_fill);
    ui.painter().circle_stroke(
        Pos2::new(thumb_x, cy),
        thumb_r,
        Stroke::new(0.8_f32, p.line_hair),
    );

    resp
}
