use std::f32::consts::PI;

use egui::epaint::Vertex;
use egui::{Color32, CornerRadius, Mesh, Painter, Pos2, Rect, Shape, Stroke};
use llm_audio::VIZ_BANDS;
use llm_core::{AppSettings, VizColorMode, VizStyle};

#[derive(Debug, Clone, Copy)]
pub struct VizPreset {
    pub label: &'static str,
    pub sensitivity: f32,
    pub response: f32,
    pub contrast: f32,
    pub ceiling: f32,
}

pub const VIZ_PRESETS: [VizPreset; 3] = [
    VizPreset {
        label: "控えめ",
        sensitivity: 0.85,
        response: 25.0,
        contrast: 1.05,
        ceiling: 0.85,
    },
    VizPreset {
        label: "標準",
        sensitivity: 1.15,
        response: 65.0,
        contrast: 1.15,
        ceiling: 1.0,
    },
    VizPreset {
        label: "激しい",
        sensitivity: 2.2,
        response: 92.0,
        contrast: 1.05,
        ceiling: 1.35,
    },
];

/// Cava-inspired visualizer physics + GPU-native `egui` renderer
/// matching `LunarMusic/renderer/modules/visualizer.js`.
pub struct VisualizerState {
    mem: [f32; VIZ_BANDS],
    peak: [f32; VIZ_BANDS],
    fall: [f32; VIZ_BANDS],
    prev_out: [f32; VIZ_BANDS],
    band_current: [f32; VIZ_BANDS],
    spatial: [f32; VIZ_BANDS],
    latest_raw: [f32; VIZ_BANDS],
    autosens: f32,
    sens_init: bool,
    bass: f32,
    level: f32,
    last_sample_at: f64,
    last_step_at: f64,
}

impl Default for VisualizerState {
    fn default() -> Self {
        Self {
            mem: [0.0; VIZ_BANDS],
            peak: [0.0; VIZ_BANDS],
            fall: [0.0; VIZ_BANDS],
            prev_out: [0.0; VIZ_BANDS],
            band_current: [0.0; VIZ_BANDS],
            spatial: [0.0; VIZ_BANDS],
            latest_raw: [0.0; VIZ_BANDS],
            autosens: 1.0,
            sens_init: true,
            bass: 0.0,
            level: 0.0,
            last_sample_at: -10.0,
            last_step_at: 0.0,
        }
    }
}

impl VisualizerState {
    pub fn reset_autosens(&mut self) {
        self.autosens = 1.0;
        self.sens_init = true;
    }

    pub fn clear(&mut self) {
        self.mem.fill(0.0);
        self.peak.fill(0.0);
        self.fall.fill(0.0);
        self.prev_out.fill(0.0);
        self.band_current.fill(0.0);
        self.spatial.fill(0.0);
        self.latest_raw.fill(0.0);
        self.bass = 0.0;
        self.level = 0.0;
    }

    pub fn push_bands(&mut self, bands: [f32; VIZ_BANDS], now_secs: f64) {
        self.latest_raw = bands;
        self.last_sample_at = now_secs;
    }

    pub fn bass_level(&self) -> f32 {
        self.bass
    }

    pub fn is_active(&self) -> bool {
        self.level > 0.002 || self.bass > 0.002
    }

    pub fn step_and_paint(
        &mut self,
        painter: &Painter,
        rect: Rect,
        now_secs: f64,
        is_playing: bool,
        is_light: bool,
        accent: Color32,
        opacity_scale: f32,
        settings: &AppSettings,
    ) {
        if !settings.visualizer_enabled || rect.width() < 20.0 || rect.height() < 20.0 {
            return;
        }

        let dt_ms = if self.last_step_at > 0.0 {
            ((now_secs - self.last_step_at) * 1000.0).clamp(8.0, 50.0) as f32
        } else {
            16.667
        };
        self.last_step_at = now_secs;

        let resp = settings.viz_response.clamp(0.0, 100.0) / 100.0;
        let fps = (1000.0 / dt_ms).clamp(20.0, 120.0);
        let framerate_mod = (66.0 / fps).clamp(0.5, 2.2);
        let nr = 0.77_f32;
        let gravity_mod = framerate_mod.powf(2.5) * 2.0 / nr * (0.6 + 1.2 * resp);
        let integral_mod = framerate_mod.powf(0.1);
        let sensitivity = settings.viz_sensitivity.clamp(0.5, 2.5);
        let contrast = settings.viz_contrast.clamp(0.8, 1.8);
        let ceiling = settings.viz_ceiling.clamp(0.5, 3.0);
        let clip_level = (0.75 + 0.35 * sensitivity) * ceiling;

        let fresh_sample = is_playing && (now_secs - self.last_sample_at) < 0.4;
        let sample_peak = if fresh_sample {
            self.latest_raw.iter().copied().fold(0.0_f32, f32::max)
        } else {
            0.0
        };
        let has_signal = fresh_sample && sample_peak > 0.0005;

        let mut overshoot = false;
        let mut bass_sum = 0.0_f32;
        let mut level_sum = 0.0_f32;

        for i in 0..VIZ_BANDS {
            let raw_in = if fresh_sample {
                self.latest_raw[i].max(0.0)
            } else {
                0.0
            };
            let scaled = raw_in.powf(contrast) * self.autosens;
            let mut out = if scaled < self.prev_out[i] {
                let f = self.fall[i];
                let decayed = self.peak[i] * (1.0 - f * f * gravity_mod);
                self.fall[i] += 0.028 * (dt_ms / 16.667);
                decayed.max(0.0)
            } else {
                self.peak[i] = scaled;
                self.fall[i] = 0.0;
                scaled
            };
            self.prev_out[i] = out;
            out = self.mem[i] * nr / integral_mod + out;
            self.mem[i] = out;
            if out > clip_level {
                overshoot = true;
            }
            let clipped = out.min(ceiling);
            self.band_current[i] = clipped;
            level_sum += clipped;
            if i < 4 {
                bass_sum += clipped;
            }
        }

        if has_signal {
            if overshoot {
                self.autosens *= 1.0 - 0.02 * framerate_mod;
                self.sens_init = false;
            } else {
                self.autosens *= 1.0 + if self.sens_init { 0.06 } else { 0.001 } * framerate_mod;
            }
            self.autosens = self.autosens.clamp(0.02, 12.0);
        }

        for i in 0..VIZ_BANDS {
            let prev = if i > 0 { self.band_current[i - 1] } else { self.band_current[i] };
            let cur = self.band_current[i];
            let next = if i + 1 < VIZ_BANDS {
                self.band_current[i + 1]
            } else {
                self.band_current[i]
            };
            self.spatial[i] = 0.18 * prev + 0.64 * cur + 0.18 * next;
        }

        let target_bass = (bass_sum / 4.0).min(1.0);
        let target_level = (level_sum / VIZ_BANDS as f32).min(1.0);
        self.bass += (target_bass - self.bass) * 0.28;
        self.level += (target_level - self.level) * 0.25;

        // Choose base color
        let base_rgb = match settings.viz_color_mode {
            VizColorMode::Accent => [accent.r(), accent.g(), accent.b()],
            VizColorMode::Custom => settings.viz_custom_color,
            VizColorMode::Gaming => hsl_to_rgb(((now_secs * 45.0) % 360.0) as f32, 0.85, 0.60),
        };
        let (h, s, l) = rgb_to_hsl(base_rgb);
        let is_gaming = settings.viz_color_mode == VizColorMode::Gaming;

        let bot_rgb = if is_gaming {
            hsl_to_rgb(h, 1.0, 0.50)
        } else {
            hsl_to_rgb(h, (s * 1.25).clamp(0.48, 1.0), if is_light { (l * 0.52).max(0.32) } else { l * 0.55 })
        };
        let top_rgb = if is_gaming {
            hsl_to_rgb((h + 90.0) % 360.0, 1.0, 0.68)
        } else {
            hsl_to_rgb((h + 38.0) % 360.0, s.clamp(0.40, 1.0), if is_light { (l + 0.14).min(0.76) } else { (l + 0.24).min(0.84) })
        };

        let alpha_scale = opacity_scale.clamp(0.0, 1.0);
        let bot_a = ((if is_gaming { 0.92 } else if is_light { 0.78 } else { 0.86 }) * alpha_scale * 255.0) as u8;
        let top_a = ((if is_gaming { 0.55 } else if is_light { 0.40 } else { 0.44 }) * alpha_scale * 255.0) as u8;
        let c_bot = Color32::from_rgba_unmultiplied(bot_rgb[0], bot_rgb[1], bot_rgb[2], bot_a);
        let c_top = Color32::from_rgba_unmultiplied(top_rgb[0], top_rgb[1], top_rgb[2], top_a);

        // Ambient floor glow reactive to bass
        let floor_h = (rect.height() * 0.16).round();
        if floor_h > 4.0 {
            let floor_alpha = ((0.14 + self.bass * 0.36) * alpha_scale * 255.0).min(180.0) as u8;
            let floor_bot = Color32::from_rgba_unmultiplied(base_rgb[0], base_rgb[1], base_rgb[2], floor_alpha);
            let floor_top = Color32::from_rgba_unmultiplied(base_rgb[0], base_rgb[1], base_rgb[2], 0);
            let mut mesh = Mesh::default();
            let y0 = rect.bottom() - floor_h;
            let y1 = rect.bottom();
            mesh.vertices.push(Vertex { pos: Pos2::new(rect.left(), y0), uv: Pos2::ZERO, color: floor_top });
            mesh.vertices.push(Vertex { pos: Pos2::new(rect.right(), y0), uv: Pos2::ZERO, color: floor_top });
            mesh.vertices.push(Vertex { pos: Pos2::new(rect.right(), y1), uv: Pos2::ZERO, color: floor_bot });
            mesh.vertices.push(Vertex { pos: Pos2::new(rect.left(), y1), uv: Pos2::ZERO, color: floor_bot });
            mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
            painter.add(Shape::mesh(mesh));
        }

        let max_h = rect.height() * settings.viz_bar_height.clamp(0.10, 0.45);
        let bars = settings.viz_bar_count.clamp(16, 64);
        let idle = (1.0 - self.level).clamp(0.0, 1.0);

        match settings.viz_style {
            VizStyle::Bars => {
                let slot = rect.width() / bars as f32;
                let bw = (slot * settings.viz_bar_width.clamp(0.3, 1.0)).max(2.0);
                let radius = (bw * 0.42).clamp(1.0, 5.0) as u8;
                let mut mesh = Mesh::default();

                for i in 0..bars {
                    let breathe = if is_playing {
                        0.014 + 0.010 * (now_secs as f32 * 1.1 + i as f32 * 0.42).sin()
                    } else {
                        0.0
                    };
                    let band_v = sample_spatial(&self.spatial, i, bars);
                    let v = (band_v + breathe * idle).clamp(0.0, ceiling);
                    let h_px = (v * max_h).max(if is_playing { 2.0 } else { 0.0 });
                    if h_px <= 0.5 {
                        continue;
                    }
                    let x0 = rect.left() + i as f32 * slot + (slot - bw) * 0.5;
                    let x1 = x0 + bw;
                    let y1 = rect.bottom();
                    let y0 = (y1 - h_px).max(rect.top());

                    if bw <= 6.0 {
                        let base = mesh.vertices.len() as u32;
                        mesh.vertices.push(Vertex { pos: Pos2::new(x0, y0), uv: Pos2::ZERO, color: c_top });
                        mesh.vertices.push(Vertex { pos: Pos2::new(x1, y0), uv: Pos2::ZERO, color: c_top });
                        mesh.vertices.push(Vertex { pos: Pos2::new(x1, y1), uv: Pos2::ZERO, color: c_bot });
                        mesh.vertices.push(Vertex { pos: Pos2::new(x0, y1), uv: Pos2::ZERO, color: c_bot });
                        mesh.indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
                    } else {
                        let t = (h_px / max_h.max(1.0)).clamp(0.0, 1.0);
                        let mid = lerp_color(c_bot, c_top, t * 0.65);
                        painter.rect_filled(
                            Rect::from_min_max(Pos2::new(x0, y0), Pos2::new(x1, y1)),
                            CornerRadius { nw: radius, ne: radius, sw: 0, se: 0 },
                            mid,
                        );
                    }
                }
                if !mesh.vertices.is_empty() {
                    painter.add(Shape::mesh(mesh));
                }
            }
            VizStyle::Wave => {
                let mut pts = Vec::with_capacity(bars);
                let mut pts_back = Vec::with_capacity(bars);
                for i in 0..bars {
                    let breathe = if is_playing {
                        0.016 + 0.011 * (now_secs as f32 * 1.1 + i as f32 * 0.42).sin()
                    } else {
                        0.0
                    };
                    let band_v = sample_spatial(&self.spatial, i, bars);
                    let v = (band_v + breathe * idle).clamp(0.0, ceiling);
                    let x = rect.left() + (rect.width() * i as f32) / (bars.saturating_sub(1).max(1) as f32);
                    let y = rect.bottom() - (v * max_h).max(if is_playing { 2.0 } else { 0.0 });
                    pts.push(Pos2::new(x, y));

                    let back_v = (sample_spatial(&self.spatial, (i + 2).min(bars - 1), bars) * 0.68 + breathe * 0.5 * idle).clamp(0.0, ceiling);
                    let y_back = rect.bottom() - (back_v * max_h).max(0.0);
                    pts_back.push(Pos2::new(x, y_back));
                }

                // Back harmonic filled wave
                let back_top = Color32::from_rgba_unmultiplied(top_rgb[0], top_rgb[1], top_rgb[2], (top_a as f32 * 0.30) as u8);
                let back_bot = Color32::from_rgba_unmultiplied(bot_rgb[0], bot_rgb[1], bot_rgb[2], (bot_a as f32 * 0.30) as u8);
                paint_wave_fill(painter, &pts_back, rect.bottom(), back_top, back_bot);

                // Primary wave fill + bright crest stroke
                paint_wave_fill(painter, &pts, rect.bottom(), c_top, c_bot);
                let crest_col = Color32::from_rgba_unmultiplied(top_rgb[0], top_rgb[1], top_rgb[2], ((0.88 * alpha_scale) * 255.0) as u8);
                painter.add(Shape::line(pts, Stroke::new(2.0_f32, crest_col)));
            }
        }
    }
}

fn sample_spatial(spatial: &[f32; VIZ_BANDS], idx: usize, total: usize) -> f32 {
    if total <= 1 {
        return spatial[0];
    }
    let pos = (idx as f32 / (total - 1) as f32) * (VIZ_BANDS - 1) as f32;
    let lo = (pos.floor() as usize).min(VIZ_BANDS - 1);
    let hi = (lo + 1).min(VIZ_BANDS - 1);
    let frac = pos - lo as f32;
    spatial[lo] + (spatial[hi] - spatial[lo]) * frac
}

fn paint_wave_fill(
    painter: &Painter,
    pts: &[Pos2],
    bottom_y: f32,
    top_col: Color32,
    bot_col: Color32,
) {
    if pts.len() < 2 {
        return;
    }
    let mut mesh = Mesh::default();
    for (i, p) in pts.iter().enumerate() {
        let base = (i as u32) * 2;
        mesh.vertices.push(Vertex { pos: *p, uv: Pos2::ZERO, color: top_col });
        mesh.vertices.push(Vertex { pos: Pos2::new(p.x, bottom_y), uv: Pos2::ZERO, color: bot_col });
        if i + 1 < pts.len() {
            mesh.indices.extend_from_slice(&[base, base + 2, base + 3, base, base + 3, base + 1]);
        }
    }
    painter.add(Shape::mesh(mesh));
}

fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    Color32::from_rgba_unmultiplied(
        (a.r() as f32 + (b.r() as f32 - a.r() as f32) * t) as u8,
        (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t) as u8,
        (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t) as u8,
        (a.a() as f32 + (b.a() as f32 - a.a() as f32) * t) as u8,
    )
}

fn rgb_to_hsl(rgb: [u8; 3]) -> (f32, f32, f32) {
    let r = rgb[0] as f32 / 255.0;
    let g = rgb[1] as f32 / 255.0;
    let b = rgb[2] as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    if (max - min).abs() < 1e-5 {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if (max - r).abs() < 1e-5 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-5 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h * 60.0, s, l)
}

fn hsl_to_rgb(h_deg: f32, s: f32, l: f32) -> [u8; 3] {
    let h = ((h_deg % 360.0) + 360.0) % 360.0 / 360.0;
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    if s < 1e-5 {
        let v = (l * 255.0).round() as u8;
        return [v, v, v];
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue2rgb = |mut t: f32| {
        if t < 0.0 { t += 1.0; }
        if t > 1.0 { t -= 1.0; }
        if t < 1.0 / 6.0 { return p + (q - p) * 6.0 * t; }
        if t < 0.5 { return q; }
        if t < 2.0 / 3.0 { return p + (q - p) * (2.0 / 3.0 - t) * 6.0; }
        p
    };
    [
        (hue2rgb(h + 1.0 / 3.0) * 255.0).round() as u8,
        (hue2rgb(h) * 255.0).round() as u8,
        (hue2rgb(h - 1.0 / 3.0) * 255.0).round() as u8,
    ]
}

/// Keeps `PI` unused warning away if needed; used in cosine helpers if extended.
const _UNUSED_PI: f32 = PI;
