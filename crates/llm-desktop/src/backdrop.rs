//! The blurred jacket behind everything, prepared once per song on the CPU at a
//! quarter of the window's size. Same recipe as style.css: cover, scale 1.15,
//! blur 36px, saturate 1.4, brightness .64, a dark veil, 85% over the base colours.
use slint::{Rgba8Pixel, SharedPixelBuffer};

const SCALE: f32 = 4.0;
pub type Rgb = [f32; 3];
pub type Pixels = SharedPixelBuffer<Rgba8Pixel>;

fn hex(v: u32) -> Rgb {
    [
        (v >> 16) as u8 as f32 / 255.,
        (v >> 8) as u8 as f32 / 255.,
        v as u8 as f32 / 255.,
    ]
}
fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}
fn saturate(c: Rgb, s: f32) -> Rgb {
    let grey = 0.213 * c[0] + 0.715 * c[1] + 0.072 * c[2];
    std::array::from_fn(|i| (grey + (c[i] - grey) * s).clamp(0., 1.))
}

fn blur_line(src: &[Rgb], dst: &mut [Rgb], kernel: &[f32]) {
    let r = kernel.len() / 2;
    let last = src.len() - 1;
    for (x, out) in dst.iter_mut().enumerate() {
        let mut sum = [0f32; 3];
        for (k, w) in kernel.iter().enumerate() {
            let p = src[(x + k).saturating_sub(r).min(last)];
            for i in 0..3 {
                sum[i] += p[i] * w;
            }
        }
        *out = sum;
    }
}

pub fn blur(px: &mut [Rgb], w: usize, h: usize, sigma: f32) {
    let r = (sigma * 3.).ceil() as i32;
    let mut kernel: Vec<f32> = (-r..=r)
        .map(|i| (-(i * i) as f32 / (2. * sigma * sigma)).exp())
        .collect();
    let total: f32 = kernel.iter().sum();
    kernel.iter_mut().for_each(|k| *k /= total);
    let mut tmp = vec![[0f32; 3]; w * h];
    for y in 0..h {
        blur_line(
            &px[y * w..(y + 1) * w],
            &mut tmp[y * w..(y + 1) * w],
            &kernel,
        );
    }
    let mut col = vec![[0f32; 3]; h];
    let mut out = vec![[0f32; 3]; h];
    for x in 0..w {
        for y in 0..h {
            col[y] = tmp[y * w + x];
        }
        blur_line(&col, &mut out, &kernel);
        for y in 0..h {
            px[y * w + x] = out[y];
        }
    }
}

/// A picture of the window blurred, at half its size.
pub fn blurred(p: &Pixels, sigma: f32) -> Pixels {
    let (w, h) = (p.width() as usize, p.height() as usize);
    let (hw, hh) = ((w / 2).max(1), (h / 2).max(1));
    let src = p.as_slice();
    let mut px: Vec<Rgb> = (0..hw * hh)
        .map(|i| {
            let (x, y) = (i % hw * 2, i / hw * 2);
            let mut sum = [0f32; 3];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let c = src[(y + dy).min(h - 1) * w + (x + dx).min(w - 1)];
                for (s, v) in sum.iter_mut().zip([c.r, c.g, c.b]) {
                    *s += v as f32 / 4.;
                }
            }
            sum
        })
        .collect();
    blur(&mut px, hw, hh, sigma / 2.);
    let mut out = Pixels::new(hw as u32, hh as u32);
    for (o, c) in out.make_mut_slice().iter_mut().zip(&px) {
        *o = Rgba8Pixel {
            r: c[0].round() as u8,
            g: c[1].round() as u8,
            b: c[2].round() as u8,
            a: 255,
        };
    }
    out
}

/// Theme and the blur's strength and opacity (1 is the usual).
#[derive(Clone, Copy, PartialEq)]
pub struct Style {
    pub light: bool,
    pub flat: bool,
    pub blur: f32,
    pub opacity: f32,
}

/// Returns the backdrop and how it looks through the glass panels.
pub fn build(
    art: Option<&image::RgbImage>,
    accent: [u8; 3],
    win: (f32, f32),
    style: Style,
) -> (Pixels, Pixels) {
    let light = style.light;
    if style.flat {
        // One colour is enough, and is stretched.
        let c = if light {
            Rgba8Pixel::new(0xf2, 0xf0, 0xf8, 255)
        } else {
            Rgba8Pixel::new(0x10, 0x0f, 0x18, 255)
        };
        let mut one = Pixels::new(1, 1);
        one.make_mut_slice()[0] = c;
        return (one.clone(), one);
    }
    let art = art.filter(|_| style.opacity > 0.);
    let (w, h) = (
        (win.0 / SCALE).ceil().max(8.) as usize,
        (win.1 / SCALE).ceil().max(8.) as usize,
    );
    let accent: Rgb = accent.map(|v| v as f32 / 255.);
    let jacket = art.map(|art| {
        // 48px beyond the window on each side, then scaled by 1.15 around the middle.
        let (bw, bh) = ((win.0 + 96.) * 1.15 / SCALE, (win.1 + 96.) * 1.15 / SCALE);
        let (iw, ih) = (art.width() as f32, art.height() as f32);
        let k = (bw / iw).max(bh / ih);
        let (cw, ch) = ((bw / k).min(iw), (bh / k).min(ih));
        let crop = image::imageops::crop_imm(
            art,
            ((iw - cw) / 2.) as u32,
            ((ih - ch) / 2.) as u32,
            cw.max(1.) as u32,
            ch.max(1.) as u32,
        )
        .to_image();
        let (tw, th) = (bw.round() as usize, bh.round() as usize);
        let small = image::imageops::resize(
            &crop,
            tw as u32,
            th as u32,
            image::imageops::FilterType::Triangle,
        );
        let mut px: Vec<Rgb> = small
            .pixels()
            .map(|p| p.0.map(|v| v as f32 / 255.))
            .collect();
        if style.blur > 0. {
            blur(&mut px, tw, th, 36. * 1.15 / SCALE * style.blur);
        }
        (px, tw, (tw - w) / 2, (th - h) / 2)
    });
    let (sin, cos) = 160f32.to_radians().sin_cos();
    let len = (win.0 * sin).abs() + (win.1 * cos).abs();
    let (c0, c1, c2) = if light {
        (hex(0xf8f6fc), hex(0xefedf6), hex(0xe7e3f0))
    } else {
        (hex(0x17141f), hex(0x0d0c13), hex(0x090910))
    };
    let (low, high) = if light { (0.14, 0.22) } else { (0.12, 0.20) };
    let (colour, bright, show) = if light {
        (1.3, 1.16, 0.5)
    } else {
        (1.4, 0.64, 0.85)
    };
    let radial = |x: f32, y: f32, rx: f32, ry: f32, cx: f32, cy: f32, a: f32, stop: f32| {
        let d = ((x - cx * win.0) / (rx * win.0)).hypot((y - cy * win.1) / (ry * win.1));
        a * (1. - d / stop).clamp(0., 1.)
    };
    let mut plain = Pixels::new(w as u32, h as u32);
    let mut glass = Pixels::new(w as u32, h as u32);
    let (out, out_glass) = (plain.make_mut_slice(), glass.make_mut_slice());
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (
                (x as f32 + 0.5) / w as f32 * win.0,
                (y as f32 + 0.5) / h as f32 * win.1,
            );
            let t = ((fx - win.0 / 2.) * sin - (fy - win.1 / 2.) * cos) / len + 0.5;
            let mut c = if t < 0.55 {
                mix(c0, c1, t / 0.55)
            } else {
                mix(c1, c2, (t - 0.55) / 0.45)
            };
            c = mix(c, accent, radial(fx, fy, 0.55, 0.60, 0.12, 0.88, low, 0.70));
            c = mix(
                c,
                accent,
                radial(fx, fy, 0.60, 0.45, 0.78, 0.08, high, 0.65),
            );
            if let Some((px, tw, ox, oy)) = &jacket {
                let j = saturate(px[(y + oy) * tw + x + ox], colour).map(|v| (v * bright).min(1.));
                let v = (fy + 48.) / (win.1 + 96.);
                let j = if light {
                    if v < 0.68 {
                        mix(j, [1.; 3], 0.22 + 0.23 * v / 0.68)
                    } else {
                        mix(j, hex(0xf7f5fc), 0.45 + 0.33 * (v - 0.68) / 0.32)
                    }
                } else if v < 0.68 {
                    mix(j, hex(0x0a090f), 0.40 + 0.24 * v / 0.68)
                } else {
                    mix(j, hex(0x09090e), 0.64 + 0.20 * (v - 0.68) / 0.32)
                };
                c = mix(c, j, show * style.opacity);
            }
            // A fixed half-step pattern hides the bands 8 bits leave in dark gradients.
            let d = ((x * 7 + y * 13) % 16) as f32 / 16. - 0.47;
            let put = |c: Rgb| {
                let [r, g, b] = c.map(|v| (v * 255. + 0.5 + d * 0.6).clamp(0., 255.) as u8);
                Rgba8Pixel::new(r, g, b, 255)
            };
            out[y * w + x] = put(c);
            out_glass[y * w + x] = put(saturate(c, 1.35));
        }
    }
    (plain, glass)
}

/// The shadow around the jacket's frame (0 28px 70px at 50%) without the part under the
/// frame, at half size, reaching 105px beyond the frame (77px above, 133px below).
/// `flat` is the small one of the light mode.
pub fn frame_shadow(w: f32, h: f32, flat: Option<bool>) -> Pixels {
    let (down, blur, dark) = match flat {
        None => (28., 35., 0.5),
        Some(light) => (12., 15., if light { 0.14 } else { 0.42 }),
    };
    let (iw, ih) = (
        ((w + 210.) / 2.).round() as u32,
        ((h + 210.) / 2.).round() as u32,
    );
    // How much of a blurred line of length `len` (sigma 35px) lies at `p`.
    let edge = |p: f32| 1. / (1. + (-1.702 * p / blur).exp());
    let line = |p: f32, len: f32| edge(p) - edge(p - len);
    let mut out = Pixels::new(iw, ih);
    for (i, o) in out.make_mut_slice().iter_mut().enumerate() {
        let x = ((i as u32 % iw) as f32 + 0.5) * 2. - 105.;
        let y = ((i as u32 / iw) as f32 + 0.5) * 2. - 77.;
        let dx = (24. - x).max(x - (w - 24.)).max(0.);
        let dy = (24. - y).max(y - (h - 24.)).max(0.);
        let outside = ((dx.hypot(dy) - 24.) / 2. + 0.5).clamp(0., 1.);
        *o = Rgba8Pixel::new(
            0,
            0,
            0,
            (line(x, w) * line(y - down, h) * dark * outside * 255.) as u8,
        );
    }
    out
}

/// Accent colour of a jacket: the mean of its middle tones on a 24x24 grid.
pub fn accent(art: &image::RgbImage) -> Option<[u8; 3]> {
    let small = image::imageops::resize(art, 24, 24, image::imageops::FilterType::Triangle);
    let (mut sum, mut n) = ([0u32; 3], 0u32);
    for p in small.pixels().step_by(4) {
        let lum = p.0.iter().map(|&v| v as u32).sum::<u32>() as f32 / 3.;
        if lum > 26. && lum < 228. {
            (0..3).for_each(|i| sum[i] += p.0[i] as u32);
            n += 1;
        }
    }
    (n > 0).then(|| sum.map(|s| ((s as f32 / n as f32).round()) as u8))
}

/// Cuts a picture to `w` x `h` (cover) and rounds its corners, so that drawing it
/// needs neither a mask nor more pixels than are shown.
pub fn rounded(art: &image::RgbImage, w: u32, h: u32, radius: f32) -> Pixels {
    let (iw, ih) = (art.width() as f32, art.height() as f32);
    let k = (w as f32 / iw).max(h as f32 / ih);
    let (cw, ch) = ((w as f32 / k).min(iw), (h as f32 / k).min(ih));
    let crop = image::imageops::crop_imm(
        art,
        ((iw - cw) / 2.) as u32,
        ((ih - ch) / 2.) as u32,
        (cw.round() as u32).max(1),
        (ch.round() as u32).max(1),
    )
    .to_image();
    let filter = if k < 1. {
        image::imageops::FilterType::CatmullRom
    } else {
        image::imageops::FilterType::Triangle
    };
    let small = image::imageops::resize(&crop, w, h, filter);
    let mut out = Pixels::new(w, h);
    for (i, (o, p)) in out
        .make_mut_slice()
        .iter_mut()
        .zip(small.pixels())
        .enumerate()
    {
        let (x, y) = ((i as u32 % w) as f32 + 0.5, (i as u32 / w) as f32 + 0.5);
        let dx = (radius - x).max(x - (w as f32 - radius)).max(0.);
        let dy = (radius - y).max(y - (h as f32 - radius)).max(0.);
        let a = (radius - dx.hypot(dy) + 0.5).clamp(0., 1.);
        *o = Rgba8Pixel::new(p.0[0], p.0[1], p.0[2], (a * 255.) as u8);
    }
    out
}
