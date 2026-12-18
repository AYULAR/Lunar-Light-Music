use std::f32::consts::{PI, TAU};

use egui::epaint::{Mesh, PathShape, Vertex};
use egui::{Color32, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2};

use crate::theme::ThemePalette;

/// Paints the Lunar brand crescent + play triangle icon.
pub fn paint_lunar_brand_icon(painter: &egui::Painter, rect: Rect) {
    let center = rect.center();
    let r = rect.width().min(rect.height()) * 0.44;

    // Outer crescent approximated as an arc polygon
    let mut pts = Vec::with_capacity(40);
    // Outer arc from -55 deg to +235 deg (around left side)
    let steps = 20;
    let a_start = -55.0_f32.to_radians();
    let a_end = 55.0_f32.to_radians();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let angle = a_end + (TAU - (a_end - a_start)) * t;
        pts.push(Pos2::new(
            center.x + r * angle.cos(),
            center.y + r * angle.sin(),
        ));
    }
    // Inner cutout arc (shifted slightly right, smaller radius)
    let inner_center = Pos2::new(center.x + r * 0.28, center.y);
    let inner_r = r * 0.78;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let angle = (-65.0_f32).to_radians() + (130.0_f32).to_radians() * t;
        pts.push(Pos2::new(
            inner_center.x + inner_r * angle.cos(),
            inner_center.y + inner_r * angle.sin(),
        ));
    }
    let crescent_color = Color32::from_rgb(168, 95, 168);
    painter.add(PathShape::convex_polygon(
        pts,
        crescent_color,
        Stroke::new(1.0_f32, Color32::from_rgb(208, 108, 146)),
    ));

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
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "1",
            egui::FontId::proportional(s * 0.34),
            color,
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
