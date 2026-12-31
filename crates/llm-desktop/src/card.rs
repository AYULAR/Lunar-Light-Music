//! One song as a picture to post: its cover and its name on the cover's own blurred colours.
use std::sync::Mutex;

use image::RgbImage;
use llm_core::Track;
use parley::{
    style::{FontWeight, LineHeight, OverflowWrap},
    Alignment, AlignmentOptions, FontContext, FontFamily, Layout, LayoutContext,
    PositionedLayoutItem, StyleProperty,
};
use swash::scale::{image::Content, Render, ScaleContext, Source, StrikeWith};

use crate::{
    art,
    backdrop::{self, Pixels, Rgb},
    on_ui, App, Rc,
};

const W: u32 = 1600;
const H: u32 = 900;
const EDGE: f32 = 96.;
const GAP: f32 = 84.;
const RADIUS: f32 = 52.;
/// What is blurred is worked out on a grid this many times coarser.
const COARSE: u32 = 10;

pub fn draw(cover: &RgbImage, title: &str, artist: &str, font: &str) -> RgbImage {
    let mut out = ground(cover);
    let aspect = cover.width() as f32 / cover.height() as f32;
    let w = (652. * aspect).min(800.);
    let h = w / aspect;
    let (x, y) = (EDGE, (H as f32 - h) / 2.);
    shade(&mut out, x, y + 40., w, h);
    let pic = backdrop::rounded(cover, w.round() as u32, h.round() as u32, RADIUS);
    for (i, p) in pic.as_slice().iter().enumerate() {
        let (px, py) = (i as u32 % pic.width(), i as u32 / pic.width());
        let at = out.get_pixel_mut(x as u32 + px, y as u32 + py);
        mix(at, [p.r, p.g, p.b], p.a as f32 / 255.);
    }

    let left = x + w + GAP;
    let room = W as f32 - EDGE - left;
    let mut pen = Pen::new(font);
    // Long names get smaller letters before they are cut.
    let mut size = 84.;
    // One that nearly fits a line gets it, so that no single letter is left over.
    let one = pen.lay(title, size, true, f32::MAX).width();
    if one > room && one * 68. / size <= room {
        size = (size * room / one).floor();
    }
    let mut name = pen.lay(title, size, true, room);
    while size > 52. {
        let lines = match size as u32 {
            69.. => 2,
            59.. => 3,
            _ => 4,
        };
        if name.len() <= lines && name.calculate_content_widths().min <= room {
            break;
        }
        size -= 4.;
        name = pen.lay(title, size, true, room);
    }
    if name.len() > 5 {
        name = pen.cut(title, size, true, room, 5);
    } else {
        // Lines of about the same length.
        let lines = name.len();
        let mut narrow = room * 0.96;
        while lines > 1 && narrow > room * 0.4 {
            let even = pen.lay(title, size, true, narrow);
            if even.len() > lines || even.calculate_content_widths().min > narrow {
                break;
            }
            name = even;
            narrow -= room * 0.04;
        }
    }
    let by = (!artist.is_empty()).then(|| pen.cut(artist, 46., false, room, 2));
    let gap = if by.is_some() { 30. } else { 0. };
    let mut top = (H as f32 - name.height() - gap - by.as_ref().map_or(0., |b| b.height())) / 2.;
    pen.write(&mut out, &name, left, top, 1.);
    if let Some(by) = &by {
        top += name.height() + gap;
        pen.write(&mut out, by, left, top, 0.77);
    }
    out
}

fn mix(p: &mut image::Rgb<u8>, c: [u8; 3], a: f32) {
    for (v, c) in p.0.iter_mut().zip(c) {
        *v = (*v as f32 + (c as f32 - *v as f32) * a).round() as u8;
    }
}

/// A value between the points of a coarse grid.
fn between(grid: &[Rgb], gw: usize, gh: usize, x: f32, y: f32) -> Rgb {
    let (x, y) = (
        x.clamp(0., gw as f32 - 1.001),
        y.clamp(0., gh as f32 - 1.001),
    );
    let (x0, y0) = (x as usize, y as usize);
    let (tx, ty) = (x - x0 as f32, y - y0 as f32);
    let at = |x: usize, y: usize| grid[y * gw + x];
    std::array::from_fn(|i| {
        let up = at(x0, y0)[i] * (1. - tx) + at(x0 + 1, y0)[i] * tx;
        let down = at(x0, y0 + 1)[i] * (1. - tx) + at(x0 + 1, y0 + 1)[i] * tx;
        up * (1. - ty) + down * ty
    })
}

/// The cover out of focus, richer and darker than it is. Worked out in fractions and
/// dithered, so that dark colours show no steps.
fn ground(cover: &RgbImage) -> RgbImage {
    const ZOOM: f32 = 1.36;
    let (gw, gh) = ((W / COARSE) as f32, (H / COARSE) as f32);
    let (iw, ih) = ((gw * ZOOM).round() as u32, (gh * ZOOM).round() as u32);
    let small = backdrop::rounded(cover, iw, ih, 0.);
    let mut px: Vec<Rgb> = small
        .as_slice()
        .iter()
        .map(|p| [p.r, p.g, p.b].map(f32::from))
        .collect();
    backdrop::blur(&mut px, iw as usize, ih as usize, 9.5);
    for c in &mut px {
        let grey = 0.213 * c[0] + 0.715 * c[1] + 0.072 * c[2];
        *c = c.map(|v| (grey + (v - grey) * 1.9).clamp(0., 255.) * 0.8);
    }
    let (ox, oy) = ((iw as f32 - gw) / 2., (ih as f32 - gh) / 2.);
    let mut seed = 1u32;
    RgbImage::from_fn(W, H, |x, y| {
        let (x, y) = (x as f32 / W as f32, y as f32 / H as f32);
        let c = between(
            &px,
            iw as usize,
            ih as usize,
            ox + x * gw - 0.5,
            oy + y * gh - 0.5,
        );
        let t = y * 0.9 + x * 0.1;
        let dark = if t < 0.6 {
            0.18 + t / 0.6 * 0.28
        } else {
            0.46 + (t - 0.6) / 0.4 * 0.18
        };
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = (seed >> 16 & 255) as f32 / 256.;
        let night = [9., 9., 15.];
        image::Rgb(std::array::from_fn(|i| {
            (c[i] * (1. - dark) + night[i] * dark + noise) as u8
        }))
    })
}

/// The soft shadow of a rounded picture.
fn shade(out: &mut RgbImage, x: f32, y: f32, w: f32, h: f32) {
    let k = COARSE as f32;
    let (gw, gh) = ((W / COARSE) as usize, (H / COARSE) as usize);
    let r = RADIUS / k;
    let (cx, cy) = ((x + w / 2.) / k, (y + h / 2.) / k);
    let mut mask: Vec<Rgb> = (0..gw * gh)
        .map(|i| {
            let dx = ((i % gw) as f32 + 0.5 - cx).abs() - w / 2. / k + r;
            let dy = ((i / gw) as f32 + 0.5 - cy).abs() - h / 2. / k + r;
            let far = dx.max(0.).hypot(dy.max(0.)) + dx.max(dy).min(0.) - r;
            [(0.5 - far).clamp(0., 1.); 3]
        })
        .collect();
    backdrop::blur(&mut mask, gw, gh, 60. / k);
    for (px, py, p) in out.enumerate_pixels_mut() {
        let (gx, gy) = ((px as f32 + 0.5) / k - 0.5, (py as f32 + 0.5) / k - 0.5);
        let a = between(&mask, gw, gh, gx, gy)[0] * 0.47;
        p.0 = p.0.map(|v| (v as f32 * (1. - a)).round() as u8);
    }
}

struct Pen<'a> {
    fonts: FontContext,
    layouts: LayoutContext<()>,
    scale: ScaleContext,
    font: &'a str,
}

impl<'a> Pen<'a> {
    fn new(font: &'a str) -> Self {
        Self {
            fonts: FontContext::new(),
            layouts: LayoutContext::new(),
            scale: ScaleContext::new(),
            font,
        }
    }

    fn lay(&mut self, s: &str, size: f32, bold: bool, room: f32) -> Layout<()> {
        let mut b = self.layouts.ranged_builder(&mut self.fonts, s, 1., true);
        b.push_default(StyleProperty::FontFamily(FontFamily::named(self.font)));
        b.push_default(StyleProperty::FontSize(size));
        b.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(1.3)));
        b.push_default(StyleProperty::OverflowWrap(OverflowWrap::BreakWord));
        b.push_default(StyleProperty::Locale("ja-JP".parse().ok()));
        let weight = if bold { 700. } else { 400. };
        b.push_default(StyleProperty::FontWeight(FontWeight::new(weight)));
        let mut l = b.build(s);
        l.break_all_lines(Some(room));
        l.align(Alignment::Start, AlignmentOptions::default());
        l
    }

    /// At most so many lines, with dots where the rest is missing.
    fn cut(&mut self, s: &str, size: f32, bold: bool, room: f32, lines: usize) -> Layout<()> {
        let whole = self.lay(s, size, bold, room);
        let Some(last) = whole.get(lines - 1).filter(|_| whole.len() > lines) else {
            return whole;
        };
        let mut kept = s[..last.text_range().end].trim_end().to_string();
        loop {
            let l = self.lay(&format!("{}…", kept.trim_end()), size, bold, room);
            if l.len() <= lines || kept.pop().is_none() {
                return l;
            }
        }
    }

    fn write(&mut self, out: &mut RgbImage, l: &Layout<()>, x: f32, y: f32, strength: f32) {
        const INK: [u8; 3] = [0xf6, 0xf3, 0xff];
        for item in l.lines().flat_map(|line| line.items()) {
            let PositionedLayoutItem::GlyphRun(run) = item else {
                continue;
            };
            let part = run.run();
            let font = part.font();
            let Some(face) = swash::FontRef::from_index(font.data.as_ref(), font.index as usize)
            else {
                continue;
            };
            let size = part.font_size();
            let mut scaler = self
                .scale
                .builder(face)
                .size(size)
                .normalized_coords(part.normalized_coords().iter().map(|c| c.to_bits()))
                .build();
            let bold = if part.synthesis().embolden() {
                size / 40.
            } else {
                0.
            };
            for g in run.positioned_glyphs() {
                let (gx, gy) = (x + g.x, y + g.y);
                let Some(img) = Render::new(&[
                    Source::ColorOutline(0),
                    Source::ColorBitmap(StrikeWith::BestFit),
                    Source::Outline,
                ])
                .offset(swash::zeno::Vector::new(gx.fract(), 0.))
                .embolden(bold)
                .render(&mut scaler, g.id as u16) else {
                    continue;
                };
                let (left, top) = (
                    gx.floor() as i32 + img.placement.left,
                    gy.round() as i32 - img.placement.top,
                );
                let wide = img.placement.width as i32;
                let mut dot = |i: usize, c: [u8; 3], a: u8| {
                    let (px, py) = (left + i as i32 % wide, top + i as i32 / wide);
                    if (0..W as i32).contains(&px) && (0..H as i32).contains(&py) {
                        let p = out.get_pixel_mut(px as u32, py as u32);
                        mix(p, c, a as f32 / 255. * strength);
                    }
                };
                if img.content == Content::Mask {
                    for (i, a) in img.data.iter().enumerate() {
                        dot(i, INK, *a);
                    }
                } else {
                    for (i, c) in img.data.as_chunks::<4>().0.iter().enumerate() {
                        dot(i, [c[0], c[1], c[2]], c[3]);
                    }
                }
            }
        }
    }
}

/// The card on offer, and the song it is of.
pub struct Card {
    track: Track,
    picture: Option<RgbImage>,
}

/// What was copied has to stay with someone for as long as it can be pasted.
static CLIP: Mutex<Option<arboard::Clipboard>> = Mutex::new(None);

fn copy(img: &RgbImage) -> Result<(), String> {
    let rgba = image::DynamicImage::ImageRgb8(img.clone()).into_rgba8();
    let data = arboard::ImageData {
        width: W as usize,
        height: H as usize,
        bytes: rgba.into_raw().into(),
    };
    let mut clip = CLIP.lock().map_err(|e| e.to_string())?;
    let mut now = arboard::Clipboard::new().map_err(|e| e.to_string())?;
    now.set_image(data).map_err(|e| e.to_string())?;
    *clip = Some(now);
    Ok(())
}

/// A name every file system takes.
fn file_name(t: &Track) -> String {
    let all = format!("{} - {}", t.title, t.artists.join(", "));
    let kept: String = all
        .chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => ' ',
            c => c,
        })
        .take(80)
        .collect();
    format!("{}.png", kept.trim_matches([' ', '.', '-']))
}

impl App {
    /// Shows the card of the song that plays, with the ways to pass it on.
    pub fn ask_share(self: &Rc<Self>) {
        let Some(track) = self.current() else {
            return self.notice("曲を選んでください", false);
        };
        let s = self.s();
        s.set_card(slint::Image::default());
        s.set_card_ready(false);
        s.set_card_note("カードを作っています…".into());
        self.open_modal("share");
        let url = track.thumbnail_url.clone().unwrap_or_default();
        let id = track.id.clone();
        *self.card.borrow_mut() = Some(Card {
            track: track.clone(),
            picture: None,
        });
        let art = self.back.art.clone();
        let (font, scale) = (s.get_font().to_string(), self.scale());
        self.back.rt.spawn(async move {
            let cover = match url.is_empty() {
                true => None,
                false => art.picture(&art::large(&url, 1200)).await,
            };
            let made = match cover {
                Some(c) => tokio::task::spawn_blocking(move || {
                    let artist = track.artists.join(", ");
                    let card = draw(&art::cropped(&c), &track.title, &artist, &font);
                    let w = (574. * scale).round() as u32;
                    let look: Pixels = backdrop::rounded(&card, w, w * H / W, 14. * scale);
                    (card, look)
                })
                .await
                .ok(),
                None => None,
            };
            on_ui(move |app| {
                let mut slot = app.card.borrow_mut();
                let Some(card) = slot.as_mut().filter(|c| c.track.id == id) else {
                    return;
                };
                let s = app.s();
                match made {
                    Some((picture, look)) => {
                        card.picture = Some(picture);
                        s.set_card(slint::Image::from_rgba8(look));
                        s.set_card_ready(true);
                        s.set_card_note("".into());
                    }
                    None => s.set_card_note("ジャケットを読み込めませんでした".into()),
                }
            });
        });
    }

    /// The window is gone, and the picture with it.
    pub fn drop_card(&self) {
        *self.card.borrow_mut() = None;
        self.s().set_card(slint::Image::default());
    }

    pub fn share_by(self: &Rc<Self>, way: &str) {
        if way == "link" {
            let track = self
                .card
                .borrow_mut()
                .take()
                .map(|c| c.track)
                .or_else(|| self.current());
            let Some(track) = track else {
                return self.notice("曲を選んでください", false);
            };
            self.s().set_modal("".into());
            self.s().set_card(slint::Image::default());
            let pic = track.thumbnail_url.clone().unwrap_or_default();
            self.ui
                .invoke_copy_text(format!("https://music.youtube.com/watch?v={}", track.id).into());
            return self.toast("リンクをコピーしました", &track.title, &pic);
        }
        let Some(Card { track, picture }) = self.card.borrow_mut().take() else {
            return;
        };
        self.s().set_modal("".into());
        self.s().set_card(slint::Image::default());
        let pic = track.thumbnail_url.clone().unwrap_or_default();
        let Some(img) = picture else { return };
        if way == "copy" {
            self.back.rt.spawn_blocking(move || {
                let done = copy(&img);
                on_ui(move |app| match done {
                    Ok(()) => app.toast("カードの画像をコピーしました", &track.title, &pic),
                    Err(e) => app.toast("画像をコピーできませんでした", &e, &pic),
                });
            });
            return;
        }
        let mut ask = rfd::AsyncFileDialog::new()
            .set_title("カードの画像を保存")
            .set_file_name(file_name(&track))
            .add_filter("PNG", &["png"]);
        if let Some(d) = dirs::picture_dir() {
            ask = ask.set_directory(d);
        }
        self.back.rt.spawn(async move {
            let Some(f) = ask.save_file().await else {
                return;
            };
            let at = f.path().to_path_buf();
            let done = img.save_with_format(&at, image::ImageFormat::Png);
            on_ui(move |app| match done {
                Ok(()) => app.toast("カードの画像を保存しました", &at.to_string_lossy(), &pic),
                Err(e) => app.toast("画像を保存できませんでした", &e.to_string(), &pic),
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::js_item_to_track;

    /// With `CARD_COVER` and `CARD_OUT` set, the pictures can be looked at.
    #[test]
    fn long_names_stay_inside_the_card() {
        let cover = match std::env::var("CARD_COVER") {
            Ok(p) => image::open(p).unwrap().into_rgb8(),
            _ => RgbImage::from_fn(400, 400, |x, y| image::Rgb([x as u8, y as u8, 90])),
        };
        let long = "とても長い曲名をここに書いておいて途中で切れるかどうかを確かめる".repeat(4);
        let names = [
            "月明かりのメモ",
            "Harbor Lights — 港の灯り (Acoustic Version)",
            &long,
        ];
        for (i, name) in names.iter().enumerate() {
            let card = draw(&cover, name, "Lunar Demo", "Segoe UI");
            assert_eq!(card.dimensions(), (W, H));
            if let Ok(dir) = std::env::var("CARD_OUT") {
                card.save(format!("{dir}/card-{i}.png")).unwrap();
            }
        }
        let mut pen = Pen::new("Segoe UI");
        assert!(pen.cut(&long, 52., true, 600., 5).len() <= 5);
    }

    #[test]
    fn file_names_have_no_paths() {
        let mut t = js_item_to_track(&serde_json::json!({ "id": "x", "title": "a/b: c?" }));
        t.artists = vec!["d".into()];
        assert_eq!(file_name(&t), "a_b_ c_ - d.png");
    }
}
