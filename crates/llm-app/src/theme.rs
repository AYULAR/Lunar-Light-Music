use std::time::{SystemTime, UNIX_EPOCH};

use egui::{Color32, CornerRadius, LayerId, Order, Pos2, Rect, Stroke, TextureHandle, Vec2};
use llm_core::ThemeMode;

pub const DEFAULT_ACCENT: Color32 = Color32::from_rgb(167, 139, 250);

/// Resolved Lunar Music color palette for Dark / Light / Lightweight modes.
#[derive(Debug, Clone)]
pub struct ThemePalette {
    pub mode: ThemeMode,
    pub lightweight: bool,
    pub accent: Color32,
    pub base_bg: Color32,
    pub sidebar_bg: Color32,
    pub topbar_bg: Color32,
    pub playerbar_bg: Color32,
    pub sidepanel_bg: Color32,
    pub card_bg: Color32,
    pub card_hover_bg: Color32,
    pub glass_input_bg: Color32,
    pub text_primary: Color32,
    pub text_sub: Color32,
    pub line_hair: Color32,
    pub button_text_on_accent: Color32,
    pub error_text: Color32,
    pub backdrop_veil: Color32,
}

impl ThemePalette {
    pub fn from_mode(mode: ThemeMode, lightweight: bool, accent: Color32) -> Self {
        match mode {
            ThemeMode::Dark => Self {
                mode,
                lightweight,
                accent,
                base_bg: Color32::from_rgb(13, 12, 19),
                sidebar_bg: if lightweight {
                    Color32::from_rgb(14, 13, 21)
                } else {
                    Color32::from_rgba_unmultiplied(10, 9, 16, 178)
                },
                topbar_bg: if lightweight {
                    Color32::from_rgb(16, 15, 24)
                } else {
                    Color32::from_rgba_unmultiplied(13, 12, 20, 156)
                },
                playerbar_bg: if lightweight {
                    Color32::from_rgb(14, 13, 21)
                } else {
                    Color32::from_rgba_unmultiplied(12, 11, 19, 210)
                },
                sidepanel_bg: if lightweight {
                    Color32::from_rgb(17, 16, 26)
                } else {
                    Color32::from_rgba_unmultiplied(13, 12, 20, 230)
                },
                card_bg: if lightweight {
                    Color32::from_rgb(24, 22, 36)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 18)
                },
                card_hover_bg: if lightweight {
                    Color32::from_rgb(35, 32, 52)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 30)
                },
                glass_input_bg: if lightweight {
                    Color32::from_rgb(26, 24, 38)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 18)
                },
                text_primary: Color32::from_rgb(246, 243, 255),
                text_sub: Color32::from_rgba_unmultiplied(246, 243, 255, 168),
                line_hair: Color32::from_rgba_unmultiplied(255, 255, 255, 36),
                button_text_on_accent: Color32::from_rgb(13, 12, 19),
                error_text: Color32::from_rgb(248, 113, 113),
                backdrop_veil: Color32::from_rgba_unmultiplied(10, 9, 15, 150),
            },
            ThemeMode::Light => Self {
                mode,
                lightweight,
                accent,
                base_bg: Color32::from_rgb(243, 241, 249),
                sidebar_bg: if lightweight {
                    Color32::from_rgb(236, 233, 245)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 150)
                },
                topbar_bg: if lightweight {
                    Color32::from_rgb(240, 238, 248)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 145)
                },
                playerbar_bg: if lightweight {
                    Color32::from_rgb(236, 233, 245)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 186)
                },
                sidepanel_bg: if lightweight {
                    Color32::from_rgb(247, 245, 252)
                } else {
                    Color32::from_rgba_unmultiplied(250, 249, 253, 235)
                },
                card_bg: if lightweight {
                    Color32::from_rgb(232, 229, 242)
                } else {
                    Color32::from_rgba_unmultiplied(34, 30, 46, 14)
                },
                card_hover_bg: if lightweight {
                    Color32::from_rgb(220, 216, 234)
                } else {
                    Color32::from_rgba_unmultiplied(34, 30, 46, 24)
                },
                glass_input_bg: if lightweight {
                    Color32::from_rgb(234, 231, 244)
                } else {
                    Color32::from_rgba_unmultiplied(34, 30, 46, 14)
                },
                text_primary: Color32::from_rgb(34, 30, 46),
                text_sub: Color32::from_rgba_unmultiplied(34, 30, 46, 162),
                line_hair: Color32::from_rgba_unmultiplied(34, 30, 46, 36),
                button_text_on_accent: Color32::from_rgb(255, 255, 255),
                error_text: Color32::from_rgb(198, 40, 40),
                backdrop_veil: Color32::from_rgba_unmultiplied(247, 245, 252, 165),
            },
        }
    }

    pub fn accent_with_alpha(&self, alpha: u8) -> Color32 {
        Color32::from_rgba_unmultiplied(self.accent.r(), self.accent.g(), self.accent.b(), alpha)
    }
}

pub fn apply_egui_visuals(ctx: &egui::Context, p: &ThemePalette) {
    let mut visuals = match p.mode {
        ThemeMode::Dark => egui::Visuals::dark(),
        ThemeMode::Light => egui::Visuals::light(),
    };
    visuals.panel_fill = Color32::TRANSPARENT;
    visuals.window_fill = p.sidepanel_bg;
    visuals.extreme_bg_color = p.glass_input_bg;
    visuals.selection.bg_fill = p.accent_with_alpha(64);
    visuals.selection.stroke = Stroke::new(1.0_f32, p.accent);
    visuals.widgets.noninteractive.bg_fill = p.card_bg;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.inactive.bg_fill = p.card_bg;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(10);
    visuals.widgets.hovered.bg_fill = p.card_hover_bg;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(10);
    visuals.widgets.active.bg_fill = p.accent_with_alpha(72);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, p.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(10);
    ctx.set_visuals(visuals);
}

/// Ported from `LunarMusic/renderer/modules/ambient.js` (`computeLunarPhase`).
pub fn compute_lunar_phase() -> (&'static str, u32) {
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0);
    let synodic = 29.530_588_853_f64;
    // 2000-01-06 18:14 UTC in ms
    let known_new_moon = 947_182_440_000.0_f64;
    let age = (((now_ms - known_new_moon) / 86_400_000.0) % synodic + synodic) % synodic;
    let frac = age / synodic;
    let illum = (1.0 - (2.0 * std::f64::consts::PI * frac).cos()) / 2.0;
    let name = if frac < 0.03 || frac > 0.97 {
        "新月"
    } else if frac < 0.22 {
        "三日月"
    } else if frac < 0.28 {
        "上弦の月"
    } else if frac < 0.47 {
        "満ちゆく月"
    } else if frac < 0.53 {
        "満月"
    } else if frac < 0.72 {
        "欠けゆく月"
    } else if frac < 0.78 {
        "下弦の月"
    } else {
        "細い月"
    };
    (name, (illum * 100.0).round() as u32)
}

/// Paints the moonlit ambient backdrop (1-shot blurred artwork + theme veil + subtle stars).
pub fn paint_ambient_backdrop(
    ctx: &egui::Context,
    p: &ThemePalette,
    blurred_tex: Option<&TextureHandle>,
) {
    let screen = ctx.screen_rect();
    let painter = ctx.layer_painter(LayerId::new(Order::Background, egui::Id::new("ambient_bg")));
    painter.rect_filled(screen, 0.0, p.base_bg);

    if p.lightweight {
        return;
    }

    // 1-shot pre-blurred artwork texture scaled to cover the window
    if let Some(tex) = blurred_tex {
        let tex_size = tex.size_vec2();
        if tex_size.x > 0.0 && tex_size.y > 0.0 {
            let scale = (screen.width() / tex_size.x).max(screen.height() / tex_size.y) * 1.15;
            let draw_size = tex_size * scale;
            let draw_rect = Rect::from_center_size(screen.center(), draw_size);
            let tint = match p.mode {
                ThemeMode::Dark => Color32::from_rgba_unmultiplied(255, 255, 255, 200),
                ThemeMode::Light => Color32::from_rgba_unmultiplied(255, 255, 255, 130),
            };
            painter.image(
                tex.id(),
                draw_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                tint,
            );
        }
    }

    // Theme readability veil
    painter.rect_filled(screen, 0.0, p.backdrop_veil);

    // Subtle accent moonlight glow (top-right and bottom-left, matching style.css)
    let top_right = Pos2::new(
        screen.left() + screen.width() * 0.78,
        screen.top() + screen.height() * 0.10,
    );
    let r1 = screen.width().max(screen.height()) * 0.42;
    painter.circle_filled(top_right, r1, p.accent_with_alpha(26));
    painter.circle_filled(top_right, r1 * 0.55, p.accent_with_alpha(22));

    let bot_left = Pos2::new(
        screen.left() + screen.width() * 0.14,
        screen.top() + screen.height() * 0.88,
    );
    let r2 = screen.width().max(screen.height()) * 0.36;
    painter.circle_filled(bot_left, r2, p.accent_with_alpha(18));

    // 56 deterministic stars (seed = 42, matching ambient.js)
    let mut seed: u64 = 42;
    let mut next_rand = || -> f32 {
        seed = (seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223)) % 4_294_967_296;
        (seed as f64 / 4_294_967_296.0) as f32
    };
    let star_rgb = match p.mode {
        ThemeMode::Dark => (255u8, 255u8, 255u8),
        ThemeMode::Light => (110u8, 95u8, 150u8),
    };
    let star_scale = match p.mode {
        ThemeMode::Dark => 1.0_f32,
        ThemeMode::Light => 0.35_f32,
    };
    for _ in 0..56 {
        let r = if next_rand() < 0.85 { 0.9 } else { 1.5 };
        let x = screen.left() + next_rand() * screen.width();
        let y = screen.top() + next_rand() * screen.height();
        let alpha = ((0.12 + next_rand() * 0.42) * star_scale * 255.0) as u8;
        let color = Color32::from_rgba_unmultiplied(star_rgb.0, star_rgb.1, star_rgb.2, alpha);
        painter.circle_filled(Pos2::new(x, y), r, color);
        let _ = Vec2::ZERO;
    }
}
