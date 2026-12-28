//! What is worked out for the picture at the start, and tonight's moon.
use std::rc::Rc;
use std::time::{Duration, Instant};

use image::RgbaImage;
use slint::{Image, Rgba8Pixel, TimerMode};

use crate::backdrop::Pixels;
use crate::App;

const SHOWN: Duration = Duration::from_millis(1550);
const FADE: Duration = Duration::from_millis(750);

/// The logo's shape in white, blurred, with as much room around it as half its width.
fn glow(logo: &RgbaImage) -> Pixels {
    let small = image::imageops::resize(logo, 62, 62, image::imageops::FilterType::Triangle);
    let mut a = vec![0f32; 124 * 124];
    for (x, y, p) in small.enumerate_pixels() {
        a[(y as usize + 31) * 124 + x as usize + 31] = p[3] as f32;
    }
    // Three passes of a box, each way, are close to a blur of sigma 5 at half size.
    for _ in 0..3 {
        for down in [false, true] {
            let at = |i: usize, j: usize| if down { j * 124 + i } else { i * 124 + j };
            let from = a.clone();
            for i in 0..124 {
                for j in 0..124usize {
                    let around = j.saturating_sub(5)..(j + 6).min(124);
                    a[at(i, j)] = around.map(|k| from[at(i, k)]).sum::<f32>() / 11.;
                }
            }
        }
    }
    let mut out = Pixels::new(124, 124);
    for (o, v) in out.make_mut_slice().iter_mut().zip(a) {
        *o = Rgba8Pixel::new(255, 255, 255, v.round() as u8);
    }
    out
}

/// White that fades towards the edges, to be stretched over the window.
fn wash() -> Pixels {
    let mut out = Pixels::new(128, 128);
    for (i, o) in out.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i % 128) as f32 - 63.5, (i / 128) as f32 - 63.5);
        let t = (1. - x.hypot(y) / 64. / 0.65).max(0.);
        *o = Rgba8Pixel::new(255, 255, 255, (t * 255.) as u8);
    }
    out
}

/// A band of light that crosses the logo from left to right while `t` goes from 0 to 1.
fn glint(logo: &RgbaImage, t: f32) -> Pixels {
    let (w, h) = logo.dimensions();
    let mut out = Pixels::new(w, h);
    // Of a picture 2.6 times as wide, tilted by 25 degrees, the band is 16 percent.
    let middle = -0.65 + t * 2.3;
    for ((x, y, p), o) in logo.enumerate_pixels().zip(out.make_mut_slice()) {
        let at = x as f32 / w as f32 + (y as f32 / h as f32 - 0.5) * 0.466;
        let light = (1. - (at - middle).abs() / 0.21).max(0.);
        *o = Rgba8Pixel::new(255, 255, 255, (light * 0.55 * p[3] as f32) as u8);
    }
    out
}

/// Name, share of the disc that is lit, and whether it grows.
fn moon(now_ms: i64) -> (&'static str, f64, bool) {
    const MONTH: f64 = 29.530588853;
    // The new moon of 6 January 2000, 18:14.
    let f = ((now_ms - 947_182_440_000) as f64 / 86_400_000.).rem_euclid(MONTH) / MONTH;
    let name = match f {
        f if !(0.03..=0.97).contains(&f) => "新月",
        f if f < 0.22 => "三日月",
        f if f < 0.28 => "上弦の月",
        f if f < 0.47 => "満ちゆく月",
        f if f < 0.53 => "満月",
        f if f < 0.72 => "欠けゆく月",
        f if f < 0.78 => "下弦の月",
        _ => "細い月",
    };
    (name, (1. - (std::f64::consts::TAU * f).cos()) / 2., f < 0.5)
}

impl App {
    pub fn show_moon(&self) {
        let (name, lit, grows) = moon(chrono::Utc::now().timestamp_millis());
        let s = self.s();
        s.set_moon_words(format!("{name} — 照明 {}%", (lit * 100.).round()).into());
        s.set_moon_grows(grows);
        s.set_moon_edge(if grows { 1. - lit } else { lit } as f32);
    }

    pub fn start_splash(self: &Rc<Self>) {
        let wanted = {
            let st = self.set.borrow();
            st.show_splash && !st.reduce_motion && !st.lightweight_mode
        };
        if !wanted {
            return;
        }
        let logo = image::load_from_memory(include_bytes!("../ui/icons/splash.png"))
            .expect("a picture")
            .to_rgba8();
        let s = self.s();
        s.set_splash_logo(Image::from_rgba8(Pixels::clone_from_slice(
            logo.as_raw(),
            logo.width(),
            logo.height(),
        )));
        s.set_splash_glow(Image::from_rgba8(glow(&logo)));
        s.set_splash_wash(Image::from_rgba8(wash()));
        s.set_splash(true);
        let (me, start) = (self.clone(), Instant::now());
        self.splash
            .start(TimerMode::Repeated, Duration::from_millis(16), move || {
                let t = start.elapsed().as_secs_f32() - 1.;
                if start.elapsed() >= SHOWN {
                    return me.end_splash();
                }
                if t > 0. {
                    me.s().set_splash_glint(Image::from_rgba8(glint(
                        &logo,
                        1. - (1. - (t / 1.15).min(1.)).powi(4),
                    )));
                }
            });
    }

    pub fn end_splash(self: &Rc<Self>) {
        let s = self.s();
        if !s.get_splash() || s.get_splash_out() {
            return;
        }
        s.set_splash_out(true);
        let me = self.clone();
        self.splash.start(TimerMode::SingleShot, FADE, move || {
            let s = me.s();
            s.set_splash(false);
            for set in [
                S::set_splash_logo,
                S::set_splash_glow,
                S::set_splash_wash,
                S::set_splash_glint,
            ] {
                set(&s, Image::default());
            }
        });
    }
}

use crate::S;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_moon_is_where_it_was() {
        // Full on 21 January 2000, new on 5 February 2000.
        assert_eq!(moon(948_430_800_000).0, "満月");
        assert_eq!(moon(949_755_780_000).0, "新月");
        let (_, lit, grows) = moon(947_182_440_000 + 5 * 86_400_000);
        assert!(grows && (0.2..0.35).contains(&lit), "{lit}");
    }
}
