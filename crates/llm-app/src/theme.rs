use std::time::{SystemTime, UNIX_EPOCH};

use egui::epaint::{Mesh, Vertex};
use egui::{
    Color32, ColorImage, CornerRadius, LayerId, Pos2, Rect, Stroke, TextureHandle,
    TextureOptions,
};
use llm_core::ThemeMode;

pub const DEFAULT_ACCENT: Color32 = Color32::from_rgb(167, 139, 250);

/// Layout & geometry metrics ported directly from `LunarMusic/renderer/style.css`.
pub mod metrics {
    pub const SIDEBAR_WIDTH: f32 = 228.0;
    pub const TOPBAR_HEIGHT: f32 = 48.0;
    pub const PLAYERBAR_HEIGHT: f32 = 72.0;
    pub const SIDEPANEL_WIDTH: f32 = 384.0;
    pub const NAV_ITEM_HEIGHT: f32 = 44.0;
    pub const NAV_ITEM_RADIUS: u8 = 12;
    pub const SEARCH_PILL_MAX_W: f32 = 460.0;
    pub const SEARCH_PILL_HEIGHT: f32 = 32.0;
    pub const GLASS_BTN_HEIGHT: f32 = 32.0;
    pub const VIEW_ACTION_BTN_HEIGHT: f32 = 38.0;
    pub const MINI_PLAY_SIZE: f32 = 46.0;
    pub const EXPANDED_PLAY_SIZE: f32 = 58.0;
    pub const GHOST_BTN_SIZE: f32 = 44.0;
    pub const ART_FRAME_PAD: f32 = 10.0;
    pub const ART_FRAME_RADIUS: u8 = 24;
    pub const ART_INNER_RADIUS: u8 = 16;
    pub const SEARCH_ROW_RADIUS: u8 = 15;
    pub const QUEUE_ROW_RADIUS: u8 = 16;
    pub const SETTINGS_CARD_RADIUS: u8 = 20;
    pub const MODAL_RADIUS: u8 = 22;
}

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
    pub modal_bg: Color32,
    pub card_bg: Color32,
    pub card_hover_bg: Color32,
    pub glass_input_bg: Color32,
    pub glass_input_focus_bg: Color32,
    pub inner_highlight: Color32,
    pub seek_track: Color32,
    pub mini_seek_track: Color32,
    pub volume_track: Color32,
    pub thumb_fill: Color32,
    pub text_primary: Color32,
    pub text_sub: Color32,
    pub line_hair: Color32,
    pub play_btn_bg: Color32,
    pub play_btn_hover_bg: Color32,
    pub play_btn_border: Color32,
    pub play_btn_fg: Color32,
    pub dot_idle: Color32,
    pub error_text: Color32,
    pub veil_top: Color32,
    pub veil_mid: Color32,
    pub veil_bot: Color32,
}

impl ThemePalette {
    pub fn from_mode(mode: ThemeMode, lightweight: bool, accent: Color32) -> Self {
        let play_btn_bg = Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 41);
        let play_btn_hover_bg =
            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 66);
        let play_btn_border =
            Color32::from_rgba_unmultiplied(accent.r(), accent.g(), accent.b(), 97);

        match mode {
            ThemeMode::Dark => Self {
                mode,
                lightweight,
                accent,
                base_bg: if lightweight {
                    Color32::from_rgb(16, 15, 24)
                } else {
                    Color32::from_rgb(13, 12, 19)
                },
                sidebar_bg: if lightweight {
                    Color32::from_rgb(20, 19, 30)
                } else {
                    Color32::from_rgba_unmultiplied(10, 9, 16, 163)
                },
                topbar_bg: if lightweight {
                    Color32::from_rgb(20, 19, 30)
                } else {
                    Color32::from_rgba_unmultiplied(13, 12, 20, 138)
                },
                playerbar_bg: if lightweight {
                    Color32::from_rgb(22, 21, 34)
                } else {
                    Color32::from_rgba_unmultiplied(13, 12, 20, 184)
                },
                sidepanel_bg: if lightweight {
                    Color32::from_rgb(21, 20, 32)
                } else {
                    Color32::from_rgba_unmultiplied(13, 12, 20, 230)
                },
                modal_bg: if lightweight {
                    Color32::from_rgb(25, 24, 39)
                } else {
                    Color32::from_rgba_unmultiplied(20, 18, 32, 245)
                },
                card_bg: if lightweight {
                    Color32::from_rgb(24, 22, 36)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 18)
                },
                card_hover_bg: if lightweight {
                    Color32::from_rgb(35, 32, 52)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 28)
                },
                glass_input_bg: if lightweight {
                    Color32::from_rgb(26, 24, 38)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 18)
                },
                glass_input_focus_bg: if lightweight {
                    Color32::from_rgb(35, 32, 52)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 28)
                },
                inner_highlight: Color32::from_rgba_unmultiplied(255, 255, 255, 26),
                seek_track: Color32::from_rgba_unmultiplied(255, 255, 255, 41),
                mini_seek_track: Color32::from_rgba_unmultiplied(255, 255, 255, 26),
                volume_track: Color32::from_rgba_unmultiplied(255, 255, 255, 46),
                thumb_fill: Color32::WHITE,
                text_primary: Color32::from_rgb(246, 243, 255),
                text_sub: Color32::from_rgba_unmultiplied(246, 243, 255, 158),
                line_hair: Color32::from_rgba_unmultiplied(255, 255, 255, 36),
                play_btn_bg,
                play_btn_hover_bg,
                play_btn_border,
                play_btn_fg: Color32::from_rgb(246, 243, 255),
                dot_idle: Color32::from_rgb(111, 106, 128),
                error_text: Color32::from_rgb(248, 113, 113),
                veil_top: Color32::from_rgba_unmultiplied(10, 9, 15, 102),
                veil_mid: Color32::from_rgba_unmultiplied(10, 9, 15, 163),
                veil_bot: Color32::from_rgba_unmultiplied(9, 9, 14, 214),
            },
            ThemeMode::Light => Self {
                mode,
                lightweight,
                accent,
                base_bg: if lightweight {
                    Color32::from_rgb(242, 240, 248)
                } else {
                    Color32::from_rgb(239, 237, 246)
                },
                sidebar_bg: if lightweight {
                    Color32::from_rgb(246, 244, 251)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 133)
                },
                topbar_bg: if lightweight {
                    Color32::from_rgb(246, 244, 251)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 128)
                },
                playerbar_bg: if lightweight {
                    Color32::from_rgb(243, 241, 250)
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 158)
                },
                sidepanel_bg: if lightweight {
                    Color32::from_rgb(247, 245, 252)
                } else {
                    Color32::from_rgba_unmultiplied(250, 249, 253, 235)
                },
                modal_bg: if lightweight {
                    Color32::WHITE
                } else {
                    Color32::from_rgba_unmultiplied(255, 255, 255, 247)
                },
                card_bg: if lightweight {
                    Color32::from_rgb(232, 229, 242)
                } else {
                    Color32::from_rgba_unmultiplied(34, 30, 46, 13)
                },
                card_hover_bg: if lightweight {
                    Color32::from_rgb(220, 216, 234)
                } else {
                    Color32::from_rgba_unmultiplied(34, 30, 46, 18)
                },
                glass_input_bg: if lightweight {
                    Color32::from_rgb(234, 231, 244)
                } else {
                    Color32::from_rgba_unmultiplied(34, 30, 46, 13)
                },
                glass_input_focus_bg: if lightweight {
                    Color32::from_rgb(226, 222, 238)
                } else {
                    Color32::from_rgba_unmultiplied(34, 30, 46, 18)
                },
                inner_highlight: Color32::from_rgba_unmultiplied(255, 255, 255, 160),
                seek_track: Color32::from_rgba_unmultiplied(34, 30, 46, 41),
                mini_seek_track: Color32::from_rgba_unmultiplied(34, 30, 46, 31),
                volume_track: Color32::from_rgba_unmultiplied(34, 30, 46, 51),
                thumb_fill: Color32::WHITE,
                text_primary: Color32::from_rgb(34, 30, 46),
                text_sub: Color32::from_rgba_unmultiplied(34, 30, 46, 158),
                line_hair: Color32::from_rgba_unmultiplied(34, 30, 46, 36),
                play_btn_bg,
                play_btn_hover_bg,
                play_btn_border,
                play_btn_fg: Color32::from_rgb(34, 30, 46),
                dot_idle: Color32::from_rgb(138, 132, 156),
                error_text: Color32::from_rgb(198, 40, 40),
                veil_top: Color32::from_rgba_unmultiplied(255, 255, 255, 56),
                veil_mid: Color32::from_rgba_unmultiplied(255, 255, 255, 115),
                veil_bot: Color32::from_rgba_unmultiplied(247, 245, 252, 199),
            },
        }
    }

    pub fn accent_with_alpha(&self, alpha: u8) -> Color32 {
        Color32::from_rgba_unmultiplied(self.accent.r(), self.accent.g(), self.accent.b(), alpha)
    }
}

/// Caches the 1-shot pre-rendered 256x256 smooth radial-gradient ambient backdrop texture.
#[derive(Default)]
pub struct AmbientBackdropCache {
    key: Option<(ThemeMode, Color32)>,
    tex: Option<TextureHandle>,
}

impl AmbientBackdropCache {
    pub fn ensure_texture(
        &mut self,
        ctx: &egui::Context,
        mode: ThemeMode,
        accent: Color32,
    ) -> &TextureHandle {
        if self.key == Some((mode, accent)) && self.tex.is_some() {
            return self.tex.as_ref().unwrap();
        }
        let img = build_ambient_gradient_image(mode, accent);
        let tex = ctx.load_texture("ambient_gradient_bg", img, TextureOptions::LINEAR);
        self.key = Some((mode, accent));
        self.tex = Some(tex);
        self.tex.as_ref().unwrap()
    }
}

fn lerp_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn build_ambient_gradient_image(mode: ThemeMode, accent: Color32) -> ColorImage {
    const SIZE: usize = 256;
    let mut pixels = vec![Color32::BLACK; SIZE * SIZE];

    // 160deg linear gradient direction
    let rad = 160.0_f32.to_radians();
    let dx = rad.sin();
    let dy = -rad.cos();

    let (c0, c1, c2, g1_alpha, g2_alpha) = match mode {
        ThemeMode::Dark => (
            [23.0, 20.0, 31.0], // #17141f
            [13.0, 12.0, 19.0], // #0d0c13
            [9.0, 9.0, 16.0],   // #090910
            0.20_f32,
            0.12_f32,
        ),
        ThemeMode::Light => (
            [248.0, 246.0, 252.0], // #f8f6fc
            [239.0, 237.0, 246.0], // #efedf6
            [231.0, 227.0, 240.0], // #e7e3f0
            0.22_f32,
            0.14_f32,
        ),
    };

    let acc = [accent.r() as f32, accent.g() as f32, accent.b() as f32];

    for y in 0..SIZE {
        let v = y as f32 / (SIZE - 1) as f32;
        for x in 0..SIZE {
            let u = x as f32 / (SIZE - 1) as f32;

            // Project (u - 0.5, v - 0.5) onto 160deg axis normalized to [0, 1]
            let proj = ((u - 0.5) * dx + (v - 0.5) * dy) * 0.85 + 0.5;
            let mut rgb = if proj < 0.55 {
                lerp_rgb(c0, c1, proj / 0.55)
            } else {
                lerp_rgb(c1, c2, (proj - 0.55) / 0.45)
            };

            // Radial glow 1: center (0.78, 0.08), radii (0.60, 0.45)
            let d1 = (((u - 0.78) / 0.60).powi(2) + ((v - 0.08) / 0.45).powi(2)).sqrt();
            let a1 = (1.0 - d1).clamp(0.0, 1.0).powi(2) * g1_alpha;

            // Radial glow 2: center (0.12, 0.88), radii (0.55, 0.60)
            let d2 = (((u - 0.12) / 0.55).powi(2) + ((v - 0.88) / 0.60).powi(2)).sqrt();
            let a2 = (1.0 - d2).clamp(0.0, 1.0).powi(2) * g2_alpha;

            for c in 0..3 {
                rgb[c] = rgb[c] * (1.0 - a1) + acc[c] * a1;
                rgb[c] = rgb[c] * (1.0 - a2) + acc[c] * a2;
            }

            pixels[y * SIZE + x] = Color32::from_rgb(
                rgb[0].round().clamp(0.0, 255.0) as u8,
                rgb[1].round().clamp(0.0, 255.0) as u8,
                rgb[2].round().clamp(0.0, 255.0) as u8,
            );
        }
    }

    ColorImage {
        size: [SIZE, SIZE],
        pixels,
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

/// Paints the moonlit ambient backdrop onto `LayerId::background()` BEFORE any panels render,
/// guaranteeing it stays underneath all UI panels and never blocks input.
pub fn paint_ambient_backdrop(
    ctx: &egui::Context,
    p: &ThemePalette,
    blurred_tex: Option<&TextureHandle>,
    bg_cache: &mut AmbientBackdropCache,
) {
    let screen = ctx.screen_rect();
    let painter = ctx.layer_painter(LayerId::background());

    if p.lightweight {
        painter.rect_filled(screen, 0.0, p.base_bg);
        return;
    }

    // Smooth radial-gradient ambient backdrop texture
    let bg_tex = bg_cache.ensure_texture(ctx, p.mode, p.accent);
    painter.image(
        bg_tex.id(),
        screen,
        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
        Color32::WHITE,
    );

    // 1-shot pre-blurred artwork texture scaled to cover the window (#jacketBlur)
    if let Some(tex) = blurred_tex {
        let tex_size = tex.size_vec2();
        if tex_size.x > 0.0 && tex_size.y > 0.0 {
            let scale = (screen.width() / tex_size.x).max(screen.height() / tex_size.y) * 1.15;
            let draw_size = tex_size * scale;
            let draw_rect = Rect::from_center_size(screen.center(), draw_size);
            let tint = match p.mode {
                ThemeMode::Dark => Color32::from_rgba_unmultiplied(255, 255, 255, 196),
                ThemeMode::Light => Color32::from_rgba_unmultiplied(255, 255, 255, 128),
            };
            painter.image(
                tex.id(),
                draw_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                tint,
            );
        }

        // Vertical readability veil (#jacketBlur::after)
        let mid_y = screen.top() + screen.height() * 0.68;
        let mut mesh = Mesh::default();
        let tl = mesh.vertices.len() as u32;
        mesh.vertices.push(Vertex { pos: screen.left_top(), uv: Pos2::ZERO, color: p.veil_top });
        mesh.vertices.push(Vertex { pos: screen.right_top(), uv: Pos2::ZERO, color: p.veil_top });
        mesh.vertices.push(Vertex { pos: Pos2::new(screen.left(), mid_y), uv: Pos2::ZERO, color: p.veil_mid });
        mesh.vertices.push(Vertex { pos: Pos2::new(screen.right(), mid_y), uv: Pos2::ZERO, color: p.veil_mid });
        mesh.vertices.push(Vertex { pos: screen.left_bottom(), uv: Pos2::ZERO, color: p.veil_bot });
        mesh.vertices.push(Vertex { pos: screen.right_bottom(), uv: Pos2::ZERO, color: p.veil_bot });
        mesh.indices.extend_from_slice(&[
            tl, tl + 1, tl + 3, tl, tl + 3, tl + 2,
            tl + 2, tl + 3, tl + 5, tl + 2, tl + 5, tl + 4,
        ]);
        painter.add(egui::Shape::mesh(mesh));
    }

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
        ThemeMode::Light => 0.16_f32,
    };
    for _ in 0..56 {
        let r = if next_rand() < 0.85 { 0.9 } else { 1.4 };
        let x = screen.left() + next_rand() * screen.width();
        let y = screen.top() + next_rand() * screen.height();
        let alpha = ((0.12 + next_rand() * 0.42) * star_scale * 255.0) as u8;
        let color = Color32::from_rgba_unmultiplied(star_rgb.0, star_rgb.1, star_rgb.2, alpha);
        painter.circle_filled(Pos2::new(x, y), r, color);
    }
}
