use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use egui::{Color32, ColorImage, TextureHandle, TextureOptions};
use image::imageops::FilterType;
use image::RgbaImage;
use llm_storage::ImageDiskCache;
use tokio::runtime::Handle;

use crate::theme::DEFAULT_ACCENT;

struct CurrentArtworkResult {
    track_id: String,
    accent: Color32,
    thumb_image: ColorImage,
    blurred_image: ColorImage,
}

enum ThumbEntry {
    Loading,
    Ready(TextureHandle),
    Failed,
}

/// Manages thumbnail textures and 1-shot blurred ambient backdrop + dominant accent color extraction.
pub struct ArtworkManager {
    rt: Handle,
    http: reqwest::Client,
    disk_cache: Arc<ImageDiskCache>,
    thumbs: HashMap<String, ThumbEntry>,
    completed_thumbs: Arc<Mutex<Vec<(String, Option<ColorImage>)>>>,
    current_track_id: Option<String>,
    current_accent: Color32,
    current_blurred_tex: Option<TextureHandle>,
    current_art_tex: Option<TextureHandle>,
    pending_current: Arc<Mutex<Option<CurrentArtworkResult>>>,
    in_flight_thumbs: HashSet<String>,
}

impl ArtworkManager {
    pub fn new(rt: Handle, disk_cache: Arc<ImageDiskCache>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(12))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        Self {
            rt,
            http,
            disk_cache,
            thumbs: HashMap::new(),
            completed_thumbs: Arc::new(Mutex::new(Vec::new())),
            current_track_id: None,
            current_accent: DEFAULT_ACCENT,
            current_blurred_tex: None,
            current_art_tex: None,
            pending_current: Arc::new(Mutex::new(None)),
            in_flight_thumbs: HashSet::new(),
        }
    }

    pub fn current_accent(&self) -> Color32 {
        self.current_accent
    }

    pub fn current_blurred_tex(&self) -> Option<&TextureHandle> {
        self.current_blurred_tex.as_ref()
    }

    pub fn current_art_tex(&self) -> Option<&TextureHandle> {
        self.current_art_tex.as_ref()
    }

    /// Uploads any background-decoded textures onto the egui GPU context.
    pub fn poll_uploads(&mut self, ctx: &egui::Context) -> bool {
        let mut changed = false;

        if let Some(res) = self.pending_current.lock().unwrap().take() {
            if self.current_track_id.as_deref() == Some(res.track_id.as_str()) {
                self.current_accent = res.accent;
                self.current_art_tex = Some(ctx.load_texture(
                    format!("art_cur_{}", res.track_id),
                    res.thumb_image,
                    TextureOptions::LINEAR,
                ));
                self.current_blurred_tex = Some(ctx.load_texture(
                    format!("art_blur_{}", res.track_id),
                    res.blurred_image,
                    TextureOptions::LINEAR,
                ));
                changed = true;
            }
        }

        let ready_list: Vec<(String, Option<ColorImage>)> = {
            let mut guard = self.completed_thumbs.lock().unwrap();
            std::mem::take(&mut *guard)
        };
        for (url, img_opt) in ready_list {
            self.in_flight_thumbs.remove(&url);
            match img_opt {
                Some(img) => {
                    let tex = ctx.load_texture(
                        format!("thumb_{}", url),
                        img,
                        TextureOptions::LINEAR,
                    );
                    self.thumbs.insert(url, ThumbEntry::Ready(tex));
                }
                None => {
                    self.thumbs.insert(url, ThumbEntry::Failed);
                }
            }
            changed = true;
        }

        changed
    }

    /// Triggers 1-shot artwork download, dominant accent extraction, and blur generation on track change.
    pub fn set_current_track(&mut self, track_id: &str, thumb_url: Option<&str>, ctx: &egui::Context) {
        if self.current_track_id.as_deref() == Some(track_id) {
            return;
        }
        self.current_track_id = Some(track_id.to_string());
        self.current_art_tex = None;
        self.current_blurred_tex = None;
        self.current_accent = DEFAULT_ACCENT;

        let Some(url) = thumb_url.map(|s| s.to_string()).filter(|s| !s.is_empty()) else {
            return;
        };

        let tid = track_id.to_string();
        let http = self.http.clone();
        let disk_cache = Arc::clone(&self.disk_cache);
        let pending = Arc::clone(&self.pending_current);
        let ctx_clone = ctx.clone();

        self.rt.spawn(async move {
            let Some(bytes) = fetch_or_cached_bytes(&http, &disk_cache, &url).await else {
                return;
            };
            let tid_inner = tid.clone();
            let processed = tokio::task::spawn_blocking(move || {
                let dyn_img = image::load_from_memory(&bytes).ok()?;
                let rgba = dyn_img.to_rgba8();
                let accent = extract_dominant_accent(&rgba);
                let thumb_rgba = image::imageops::resize(&rgba, 96, 96, FilterType::Triangle);
                let thumb_image = ColorImage::from_rgba_unmultiplied(
                    [thumb_rgba.width() as usize, thumb_rgba.height() as usize],
                    thumb_rgba.as_raw(),
                );
                let blurred_image = build_blurred_backdrop(&rgba);
                Some(CurrentArtworkResult {
                    track_id: tid_inner,
                    accent,
                    thumb_image,
                    blurred_image,
                })
            })
            .await
            .ok()
            .flatten();

            if let Some(res) = processed {
                *pending.lock().unwrap() = Some(res);
                ctx_clone.request_repaint();
            }
        });
    }

    /// Returns a thumbnail texture if already loaded, or queues an async fetch on first request.
    pub fn thumbnail(&mut self, url: &str, ctx: &egui::Context) -> Option<TextureHandle> {
        if url.is_empty() {
            return None;
        }
        match self.thumbs.get(url) {
            Some(ThumbEntry::Ready(tex)) => return Some(tex.clone()),
            Some(ThumbEntry::Loading) | Some(ThumbEntry::Failed) => return None,
            None => {}
        }

        self.thumbs.insert(url.to_string(), ThumbEntry::Loading);
        self.in_flight_thumbs.insert(url.to_string());

        let url_owned = url.to_string();
        let http = self.http.clone();
        let disk_cache = Arc::clone(&self.disk_cache);
        let completed = Arc::clone(&self.completed_thumbs);
        let ctx_clone = ctx.clone();

        self.rt.spawn(async move {
            let decoded = match fetch_or_cached_bytes(&http, &disk_cache, &url_owned).await {
                Some(bytes) => tokio::task::spawn_blocking(move || {
                    let img = image::load_from_memory(&bytes).ok()?;
                    let thumb = img.resize_to_fill(96, 96, FilterType::Triangle).to_rgba8();
                    Some(ColorImage::from_rgba_unmultiplied(
                        [thumb.width() as usize, thumb.height() as usize],
                        thumb.as_raw(),
                    ))
                })
                .await
                .ok()
                .flatten(),
                None => None,
            };
            completed.lock().unwrap().push((url_owned, decoded));
            ctx_clone.request_repaint();
        });

        None
    }
}

async fn fetch_or_cached_bytes(
    http: &reqwest::Client,
    disk_cache: &ImageDiskCache,
    url: &str,
) -> Option<Vec<u8>> {
    if let Some(cached) = disk_cache.get_bytes(url) {
        return Some(cached);
    }
    let resp = http.get(url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?.to_vec();
    if !bytes.is_empty() {
        disk_cache.put_bytes(url, &bytes);
        Some(bytes)
    } else {
        None
    }
}

/// Extracts a constrained vibrant accent color from artwork, suitable for dark & light glass UI.
pub fn extract_dominant_accent(img: &RgbaImage) -> Color32 {
    let small = image::imageops::resize(img, 32, 32, FilterType::Nearest);
    let mut sum_r = 0.0_f64;
    let mut sum_g = 0.0_f64;
    let mut sum_b = 0.0_f64;
    let mut total_w = 0.0_f64;

    for px in small.pixels() {
        let [r, g, b, a] = px.0;
        if a < 128 {
            continue;
        }
        let rf = r as f64 / 255.0;
        let gf = g as f64 / 255.0;
        let bf = b as f64 / 255.0;
        let max_c = rf.max(gf).max(bf);
        let min_c = rf.min(gf).min(bf);
        let luma = 0.2126 * rf + 0.7152 * gf + 0.0722 * bf;
        let sat = if max_c > 0.0 { (max_c - min_c) / max_c } else { 0.0 };

        // Filter out near-black, near-white, and desaturated grays
        if luma < 0.12 || luma > 0.88 || sat < 0.18 {
            continue;
        }
        let weight = sat * sat;
        sum_r += rf * weight;
        sum_g += gf * weight;
        sum_b += bf * weight;
        total_w += weight;
    }

    if total_w <= 0.001 {
        return DEFAULT_ACCENT;
    }

    let mut r = (sum_r / total_w) as f32;
    let mut g = (sum_g / total_w) as f32;
    let mut b = (sum_b / total_w) as f32;

    // Keep accent readable by lifting dark averages slightly
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if luma < 0.42 && luma > 0.01 {
        let boost = (0.48 / luma).min(2.0);
        r = (r * boost).min(1.0);
        g = (g * boost).min(1.0);
        b = (b * boost).min(1.0);
    }

    Color32::from_rgb(
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
    )
}

/// Builds a 1-shot pre-blurred 128x128 ColorImage for the ambient backdrop.
pub fn build_blurred_backdrop(img: &RgbaImage) -> ColorImage {
    let small = image::imageops::resize(img, 128, 128, FilterType::Triangle);
    let w = small.width() as usize;
    let h = small.height() as usize;
    let mut buf = small.into_raw();

    // 3-pass separable box blur approximates a smooth Gaussian blur at negligible CPU cost.
    let mut tmp = vec![0u8; buf.len()];
    for _ in 0..3 {
        box_blur_h(&buf, &mut tmp, w, h, 8);
        box_blur_v(&tmp, &mut buf, w, h, 8);
    }

    ColorImage::from_rgba_unmultiplied([w, h], &buf)
}

fn box_blur_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, radius: usize) {
    let win = (radius * 2 + 1) as u32;
    for y in 0..h {
        let row = y * w * 4;
        for x in 0..w {
            let mut acc = [0u32; 4];
            for dx in -(radius as isize)..=(radius as isize) {
                let sx = (x as isize + dx).clamp(0, (w - 1) as isize) as usize;
                let idx = row + sx * 4;
                acc[0] += src[idx] as u32;
                acc[1] += src[idx + 1] as u32;
                acc[2] += src[idx + 2] as u32;
                acc[3] += src[idx + 3] as u32;
            }
            let out = row + x * 4;
            dst[out] = (acc[0] / win) as u8;
            dst[out + 1] = (acc[1] / win) as u8;
            dst[out + 2] = (acc[2] / win) as u8;
            dst[out + 3] = (acc[3] / win) as u8;
        }
    }
}

fn box_blur_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, radius: usize) {
    let win = (radius * 2 + 1) as u32;
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0u32; 4];
            for dy in -(radius as isize)..=(radius as isize) {
                let sy = (y as isize + dy).clamp(0, (h - 1) as isize) as usize;
                let idx = (sy * w + x) * 4;
                acc[0] += src[idx] as u32;
                acc[1] += src[idx + 1] as u32;
                acc[2] += src[idx + 2] as u32;
                acc[3] += src[idx + 3] as u32;
            }
            let out = (y * w + x) * 4;
            dst[out] = (acc[0] / win) as u8;
            dst[out + 1] = (acc[1] / win) as u8;
            dst[out + 2] = (acc[2] / win) as u8;
            dst[out + 3] = (acc[3] / win) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;

    #[test]
    fn extract_dominant_accent_picks_vibrant_color() {
        let mut img = RgbaImage::from_pixel(16, 16, Rgba([10, 10, 10, 255]));
        for y in 4..12 {
            for x in 4..12 {
                img.put_pixel(x, y, Rgba([56, 189, 248, 255]));
            }
        }
        let accent = extract_dominant_accent(&img);
        assert!(accent.b() > accent.r());
        assert_ne!(accent, DEFAULT_ACCENT);
    }

    #[test]
    fn build_blurred_backdrop_outputs_128x128() {
        let img = RgbaImage::from_pixel(64, 64, Rgba([120, 80, 200, 255]));
        let blurred = build_blurred_backdrop(&img);
        assert_eq!(blurred.size, [128, 128]);
    }
}
