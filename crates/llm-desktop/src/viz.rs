//! The bars behind the player: same smoothing and drawing as modules/visualizer.js
//! with the settings' values.
use std::fmt::Write;

const BANDS: usize = 48;
pub const POINTS: usize = 13;
/// Of the wave, from back to front: lowest and highest band, height at rest, height
/// with sound, opacity, turn of the colour, speed.
const WAVES: [(f32, f32, f32, f32, f32, f32, f32); 3] = [
    (26., 47., 0.31, 0.46, 0.20, 34., 0.00042),
    (9., 25., 0.24, 0.42, 0.30, 17., -0.00055),
    (0., 8., 0.16, 0.38, 0.46, 0., 0.0007),
];

/// What the settings say about it.
#[derive(Clone)]
pub struct Look {
    pub sensitivity: f32,
    pub response: f32,
    pub contrast: f32,
    pub ceiling: f32,
    pub height: f32,
    pub width: f32,
    pub bars: usize,
    pub wave: bool,
}

impl Default for Look {
    fn default() -> Self {
        Self {
            sensitivity: 1.15,
            response: 0.65,
            contrast: 1.15,
            ceiling: 1.,
            height: 0.26,
            width: 0.66,
            bars: 64,
            wave: false,
        }
    }
}

/// How strong the canvas as a whole is.
pub fn alpha(strength: f32, light: bool, wave: bool) -> f32 {
    strength
        * if wave {
            1.15
        } else if light {
            0.46
        } else {
            0.34
        }
}

pub struct Mote {
    fx: f32,
    y: f32,
    r: f32,
    speed: f32,
    phase: f32,
}

pub struct Frame {
    pub floor: f32,
    /// x, y, radius, alpha
    pub motes: Vec<(f32, f32, f32, f32)>,
    /// left, right, top, radius of the upper corners
    pub bars: Vec<(f32, f32, f32, f32)>,
    /// How high the layers of the wave stand at each point, from the top of their part.
    pub wave: Option<[[f32; POINTS]; 3]>,
    /// The size of what the bars or the wave stand in.
    pub area: (f32, f32),
    pub settled: bool,
}

pub struct Viz {
    prev: ([f32; BANDS], f32),
    last: ([f32; BANDS], f32),
    out: [f32; BANDS],
    mem: [f32; BANDS],
    peak: [f32; BANDS],
    fall: [f32; BANDS],
    autosens: f32,
    sens_init: bool,
    bass: f32,
    level: f32,
    /// How far the wave has risen.
    presence: f32,
    motes: Vec<Mote>,
    seed: u32,
}

impl Viz {
    pub fn new() -> Self {
        Self {
            prev: ([0.; BANDS], -1e6),
            last: ([0.; BANDS], -1e6),
            out: [0.; BANDS],
            mem: [0.; BANDS],
            peak: [0.; BANDS],
            fall: [0.; BANDS],
            autosens: 1.,
            sens_init: true,
            bass: 0.,
            level: 0.,
            presence: 0.,
            motes: Vec::new(),
            seed: 7,
        }
    }

    fn rand(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.seed >> 8) as f32 / (1u32 << 24) as f32
    }

    /// After another preset the automatic gain starts anew.
    pub fn calm_down(&mut self) {
        (self.autosens, self.sens_init) = (1., true);
    }

    pub fn push(&mut self, bands: [f32; BANDS], now_ms: f32) {
        self.prev = std::mem::replace(&mut self.last, (bands, now_ms));
    }

    /// Moves on by `dt` ms; the frame is in pixels of an area `w` wide and `h` high.
    #[allow(clippy::too_many_arguments)]
    pub fn step(&mut self, look: &Look, now: f32, dt: f32, w: f32, h: f32, playing: bool) -> Frame {
        let dt = dt.clamp(8., 50.);
        let k = 1. - (-dt / 90.).exp();
        let fps = (1000. / dt).clamp(20., 120.);
        let fmod = (66. / fps).clamp(0.5, 2.2);
        let nr = 0.77f32;
        let gravity = fmod.powf(2.5) * 2. / nr * (0.6 + 1.2 * look.response);
        let integral = fmod.powf(0.1);
        let clip = (0.75 + 0.35 * look.sensitivity) * look.ceiling;
        let fresh = playing && now - self.last.1 < 400.;
        let span = (self.last.1 - self.prev.1).clamp(8., 400.);
        let t = ((now - self.last.1) / span).clamp(0., 1.);
        let signal = fresh && self.last.0.iter().any(|&v| v > 0.0005);

        let (mut over, mut bass, mut level, mut top) = (false, 0., 0., 0f32);
        let mut cur = [0f32; BANDS];
        for i in 0..BANDS {
            let raw = if fresh {
                (self.prev.0[i] + (self.last.0[i] - self.prev.0[i]) * t).max(0.)
            } else {
                0.
            };
            let scaled = raw.powf(look.contrast) * self.autosens;
            let mut v = if scaled < self.out[i] {
                let v = (self.peak[i] * (1. - self.fall[i] * self.fall[i] * gravity)).max(0.);
                self.fall[i] += 0.028 * (dt / 16.667);
                v
            } else {
                self.peak[i] = scaled;
                self.fall[i] = 0.;
                scaled
            };
            self.out[i] = v;
            v += self.mem[i] * nr / integral;
            self.mem[i] = v;
            over |= v > clip;
            cur[i] = v.min(look.ceiling);
            top = top.max(cur[i]);
            level += cur[i];
            if i < 4 {
                bass += cur[i];
            }
        }
        if signal {
            if over {
                self.autosens *= 1. - 0.02 * fmod;
                self.sens_init = false;
            } else {
                self.autosens *= 1. + if self.sens_init { 0.06 } else { 0.001 } * fmod;
            }
        }
        self.autosens = self.autosens.clamp(0.02, 12.);
        self.bass += ((bass / 4.).min(1.) - self.bass) * k;
        self.level += ((level / BANDS as f32).min(1.) - self.level) * k;
        let soft: [f32; BANDS] = std::array::from_fn(|i| {
            0.18 * cur[i.saturating_sub(1)] + 0.64 * cur[i] + 0.18 * cur[(i + 1).min(BANDS - 1)]
        });

        if look.wave {
            self.presence +=
                (if playing { 1. } else { 0. } - self.presence) * (1. - (-dt / 260.).exp());
            let scale = (look.height / 0.26).min(1.5);
            let layer = |l| wave(l, &soft, now, h * 0.28, self.presence, scale);
            return Frame {
                floor: 0.,
                motes: vec![],
                bars: vec![],
                wave: Some([layer(0), layer(1), layer(2)]),
                area: (w, h * 0.28),
                settled: !playing && top < 0.003 && self.presence < 0.01,
            };
        }

        let bars = look.bars;
        // A bar may be higher than the setting says, up to the ceiling.
        let (max_h, area) = (
            h * look.height,
            h * (look.height * look.ceiling.max(1.)).min(1.),
        );
        let slot = w / bars as f32;
        let bw = (slot * look.width).max(2.);
        let mut stand = Vec::with_capacity(bars);
        for i in 0..bars {
            let breathe = if playing {
                0.016 + 0.011 * (now * 0.0011 + i as f32 * 0.42).sin()
            } else {
                0.
            };
            let pos = i as f32 / (bars - 1) as f32 * (BANDS - 1) as f32;
            let lo = pos as usize;
            let v = soft[lo] + (soft[(lo + 1).min(BANDS - 1)] - soft[lo]) * (pos - lo as f32);
            let v = (v.max(0.) + breathe * (1. - self.level)).min(look.ceiling);
            let bh = if playing {
                (v * max_h).max(2.)
            } else {
                v * max_h
            };
            if bh < 0.5 {
                continue;
            }
            let r = (bw / 2.).min(6.).min(bh);
            let (x0, y0) = (i as f32 * slot + (slot - bw) / 2., h - bh);
            stand.push((x0, x0 + bw, y0, r));
        }

        if self.motes.is_empty() {
            for _ in 0..24 {
                let m = Mote {
                    fx: self.rand(),
                    y: self.rand() * h,
                    r: 0.7 + self.rand() * 1.3,
                    speed: 5. + self.rand() * 13.,
                    phase: self.rand() * std::f32::consts::TAU,
                };
                self.motes.push(m);
            }
        }
        let fade = if playing { 1. } else { (top * 4.).min(1.) };
        let sec = now / 1000.;
        let mut motes = Vec::with_capacity(24);
        for i in 0..self.motes.len() {
            let fresh_x = self.rand();
            let m = &mut self.motes[i];
            if playing || self.level > 0.02 {
                m.y -= m.speed * (1. + self.bass * 1.4) * dt / 1000.;
            }
            if m.y < -4. {
                m.y = h + 4.;
                m.fx = fresh_x;
            }
            let twinkle = 0.35 + 0.65 * (0.5 + 0.5 * (sec * 0.9 + m.phase).sin());
            motes.push((
                m.fx * w + (sec * 0.4 + m.phase).sin() * 6.,
                m.y,
                m.r,
                0.22 * twinkle * fade,
            ));
        }
        Frame {
            floor: (fade * (0.16 + self.bass * 0.45)).min(0.65),
            motes,
            // From the top of the whole.
            bars: stand,
            wave: None,
            area: (w, area),
            settled: !playing && top < 0.003 && self.level < 0.003,
        }
    }
}

/// One layer of the wave: how high it stands at a few points, mirrored around the middle.
fn wave(
    layer: usize,
    bands: &[f32; BANDS],
    now: f32,
    h: f32,
    presence: f32,
    scale: f32,
) -> [f32; POINTS] {
    let (lo, hi, base, amp, _, _, speed) = WAVES[layer];
    let from_middle = |i: usize| (i as f32 / (POINTS - 1) as f32 - 0.5).abs() * 2.;
    let v: [f32; POINTS] = std::array::from_fn(|i| {
        let pos = lo + from_middle(i) * (hi - lo);
        let at = pos as usize;
        bands[at] + (bands[(at + 1).min(BANDS - 1)] - bands[at]) * (pos - at as f32)
    });
    std::array::from_fn(|i| {
        let v = 0.5 * v[i] + 0.25 * (v[i.saturating_sub(1)] + v[(i + 1).min(POINTS - 1)]);
        let swell = 0.045 * (now * speed + i as f32 * 0.85 + layer as f32 * 2.1).sin();
        let lift = base
            + swell
            + amp
                * v.min(1.)
                * (0.4 + 0.6 * (from_middle(i) * std::f32::consts::FRAC_PI_2).cos())
                * scale;
        h - (lift * presence).min(0.97) * h
    })
}

/// The bars as an outline in the first text, or the three layers of the wave: for where the
/// graphics card is not asked itself (see stage.rs).
pub fn outlines(f: &Frame, h: f32) -> [String; 3] {
    let mut paths = <[String; 3]>::default();
    let (w, area) = f.area;
    if let Some(layers) = &f.wave {
        for (path, y) in paths.iter_mut().zip(layers) {
            curve(path, y, w, area);
        }
        return paths;
    }
    let path = &mut paths[0];
    // Two points in the corners keep the outline, and with it the colours, in place.
    let _ = write!(path, "M0 0L0 0ZM{w:.1} {area:.1}L{w:.1} {area:.1}Z");
    for &(x0, x1, top, r) in &f.bars {
        let y0 = top - (h - area);
        let _ = write!(
            path,
            "M{x0:.2} {area:.2}L{x0:.2} {:.2}Q{x0:.2} {y0:.2} {:.2} {y0:.2}L{:.2} {y0:.2}Q{x1:.2} {y0:.2} {x1:.2} {:.2}L{x1:.2} {area:.2}Z",
            y0 + r, x0 + r, x1 - r, y0 + r
        );
    }
    paths
}

/// A smooth line through the points, closed at the bottom.
fn curve(path: &mut String, y: &[f32; POINTS], w: f32, h: f32) {
    let step = w / (POINTS - 1) as f32;
    let _ = write!(path, "M0 0L0 0ZM0 {:.2}", y[0]);
    for i in 0..POINTS - 1 {
        let (before, a, b, after) = (
            y[i.saturating_sub(1)],
            y[i],
            y[i + 1],
            y[(i + 2).min(POINTS - 1)],
        );
        let x = i as f32;
        let _ = write!(
            path,
            "C{:.2} {:.2} {:.2} {:.2} {:.2} {b:.2}",
            (x + 1. / 3.) * step,
            a + (b - before) / 6.,
            (x + 2. / 3.) * step,
            b - (after - a) / 6.,
            (x + 1.) * step
        );
    }
    let _ = write!(path, "L{w:.2} {h:.2}L0 {h:.2}Z");
}

/// The colour that wanders around the wheel.
pub fn gaming(now_ms: f32) -> [u8; 3] {
    to_rgb((now_ms * 0.045) % 360., 0.85, 0.6)
}

pub type Paint = (u8, u8, u8, f32);

/// Of the bars from the bottom up, or of the wave's layers from back to front.
pub fn colors(rgb: [u8; 3], light: bool, wave: bool, gaming: bool, strength: f32) -> [Paint; 3] {
    let (h, s, l) = to_hsl(rgb);
    let all = alpha(strength, light, wave);
    let c = |h, s: f32, l, a: f32| {
        let [r, g, b] = to_rgb(h, s.min(1.), l);
        (r, g, b, (a * all).min(1.))
    };
    if wave {
        return WAVES.map(|(_, _, _, _, a, turn, _)| c(h + turn, s, l, a));
    }
    if gaming {
        return [
            c(h, 1., 0.5, 0.95),
            c(h + 45., 1., 0.55, 0.78),
            c(h + 90., 1., 0.68, 0.58),
        ];
    }
    let (deep, mid, high) = ((s * 1.25).max(0.48), (s * 1.15).max(0.42), s.max(0.4));
    if light {
        return [
            c(h, deep, (l * 0.52).max(0.32), 0.82),
            c(h, mid, (l * 0.95).min(0.62), 0.58),
            c(h + 38., high, (l + 0.14).min(0.76), 0.42),
        ];
    }
    [
        c(h, deep, l * 0.55, 0.90),
        c(h, mid, (l * 1.05).min(0.72), 0.62),
        c(h + 38., high, (l + 0.24).min(0.84), 0.46),
    ]
}

fn to_hsl(rgb: [u8; 3]) -> (f32, f32, f32) {
    let [r, g, b] = rgb.map(|v| v as f32 / 255.);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (d, l) = (max - min, (max + min) / 2.);
    if d == 0. {
        return (0., 0., l);
    }
    let s = if l > 0.5 {
        d / (2. - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == r {
        (g - b) / d + if g < b { 6. } else { 0. }
    } else if max == g {
        (b - r) / d + 2.
    } else {
        (r - g) / d + 4.
    };
    (h * 60., s, l)
}

pub fn to_rgb(h: f32, s: f32, l: f32) -> [u8; 3] {
    let h = h.rem_euclid(360.) / 360.;
    let q = if l < 0.5 { l * (1. + s) } else { l + s - l * s };
    let p = 2. * l - q;
    [h + 1. / 3., h, h - 1. / 3.].map(|t| {
        let t = t.rem_euclid(1.);
        let v = if t < 1. / 6. {
            p + (q - p) * 6. * t
        } else if t < 0.5 {
            q
        } else if t < 2. / 3. {
            p + (q - p) * (2. / 3. - t) * 6.
        } else {
            p
        };
        (v * 255.).round() as u8
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_survive_the_round_trip() {
        for rgb in [[117, 87, 116], [255, 0, 0], [12, 200, 90], [128, 128, 128]] {
            let (h, s, l) = to_hsl(rgb);
            assert_eq!(to_rgb(h, s, l), rgb);
        }
    }

    #[test]
    fn bars_rise_with_sound_and_settle_after_it() {
        let (mut viz, look) = (Viz::new(), Look::default());
        let mut now = 0.;
        for _ in 0..120 {
            now += 16.;
            viz.push([0.4; BANDS], now);
            let f = viz.step(&look, now, 16., 952., 712., true);
            assert!(!f.settled);
            assert_eq!(f.bars.len(), look.bars);
            assert_eq!(outlines(&f, 712.)[0].matches('Q').count(), look.bars * 2);
        }
        assert!(viz.level > 0.5, "level {}", viz.level);
        let settled = (0..400).any(|_| {
            now += 16.;
            viz.step(&look, now, 16., 952., 712., false).settled
        });
        assert!(settled);
    }

    #[test]
    fn the_wave_rises_stays_inside_and_settles() {
        let (mut viz, look) = (
            Viz::new(),
            Look {
                wave: true,
                ..Look::default()
            },
        );
        let mut now = 0.;
        let mut heights = |viz: &mut Viz, playing| {
            now += 16.;
            if playing {
                viz.push([0.4; BANDS], now);
            }
            let f = viz.step(&look, now, 16., 952., 712., playing);
            let front = f.wave.unwrap()[2][6];
            (front, f.settled)
        };
        let first = heights(&mut viz, true).0;
        let last = (0..200).map(|_| heights(&mut viz, true).0).last().unwrap();
        assert!(last < first - 40. && last > 0., "{first} {last}");
        assert!((0..400).any(|_| heights(&mut viz, false).1));
    }
}
