//! Fetching and preparing pictures away from the UI thread.
use std::sync::Arc;

use image::RgbImage;
use llm_storage::ImageDiskCache;
use tokio::sync::Semaphore;

use crate::backdrop::{rounded, Pixels};

#[derive(Clone)]
pub struct Art {
    http: reqwest::Client,
    cache: Option<Arc<ImageDiskCache>>,
    turns: Arc<Semaphore>,
}

impl Art {
    pub fn new(cache: Option<Arc<ImageDiskCache>>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(20))
            .build()
            .unwrap_or_default();
        Self {
            http,
            cache,
            turns: Arc::new(Semaphore::new(4)),
        }
    }

    async fn bytes(&self, url: &str) -> Option<Vec<u8>> {
        if let Some(path) = url.strip_prefix("file:") {
            return std::fs::read(path).ok();
        }
        if let Some(b) = self.cache.as_ref().and_then(|c| c.get_bytes(url)) {
            return Some(b);
        }
        let r = self
            .http
            .get(url)
            .send()
            .await
            .ok()?
            .error_for_status()
            .ok()?;
        let b = r.bytes().await.ok()?.to_vec();
        if let Some(c) = &self.cache {
            c.put_bytes(url, &b);
        }
        Some(b)
    }

    /// The first of `urls` that is a real picture. YouTube answers with a 120x90
    /// placeholder where a size is missing.
    pub async fn picture(&self, urls: &[String]) -> Option<RgbImage> {
        for url in urls {
            let Some(bytes) = self.bytes(url).await else {
                continue;
            };
            let _turn = self.turns.acquire().await.ok()?;
            let img = tokio::task::spawn_blocking(move || {
                image::load_from_memory(&bytes).ok().map(|i| i.into_rgb8())
            })
            .await
            .ok()?;
            match img {
                Some(i) if i.dimensions() != (120, 90) => return Some(i),
                _ => {}
            }
        }
        None
    }

    /// A thumbnail in exactly the pixels it is shown in.
    pub async fn thumb(&self, url: String, shape: Shape, scale: f32) -> Option<Pixels> {
        let img = self.picture(&[url]).await?;
        tokio::task::spawn_blocking(move || {
            let (w, h, r) = match shape {
                Shape::Strip { radius } => (
                    (48. * img.width() as f32 / img.height() as f32).min(96.),
                    48.,
                    radius,
                ),
                Shape::Video => (88., 48., 8.),
                Shape::Tile { side, radius } => (side, side, radius),
                Shape::Square { side, round } => (side, side, if round { side / 2. } else { 15. }),
            };
            let px = |v: f32| (v * scale).round().max(1.) as u32;
            rounded(&img, px(w), px(h), r * scale)
        })
        .await
        .ok()
    }
}

#[derive(Clone, Copy)]
pub enum Shape {
    /// 48px high, as wide as the picture (at most 96px).
    Strip {
        radius: f32,
    },
    Video,
    Square {
        side: f32,
        round: bool,
    },
    Tile {
        side: f32,
        radius: f32,
    },
}

/// Bigger versions of a thumbnail address, best first.
pub fn large(url: &str, size: u32) -> Vec<String> {
    if url.contains("i.ytimg.com/") {
        let base = url.split('?').next().unwrap_or(url);
        let Some(cut) = base.rfind('/') else {
            return vec![url.into()];
        };
        let dir = &base[..cut];
        return vec![
            format!("{dir}/sddefault.jpg"),
            format!("{dir}/hqdefault.jpg"),
            format!("{dir}/mqdefault.jpg"),
            url.into(),
        ];
    }
    vec![resized(url, size), url.into()]
}

/// `=w60-h60...` and `=s60...` name the size a picture is sent in.
pub fn resized(url: &str, size: u32) -> String {
    for (mark, new) in [
        ("=w", format!("=w{size}-h{size}")),
        ("=s", format!("=s{size}")),
    ] {
        let Some(at) = url.rfind(mark) else { continue };
        let digits = |s: &str| s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let mut rest = &url[at + 2..];
        let n = digits(rest);
        if n == 0 {
            continue;
        }
        rest = &rest[n..];
        if let Some(h) = rest.strip_prefix("-h") {
            if digits(h) > 0 {
                rest = &h[digits(h)..];
            }
        }
        return format!("{}{new}{rest}", &url[..at]);
    }
    url.into()
}

/// The part of a 4:3 YouTube still that holds the 16:9 picture.
pub fn cropped(img: &RgbImage) -> RgbImage {
    let (w, h) = img.dimensions();
    if (w as f32 / h as f32 - 4. / 3.).abs() < 0.05 {
        let inner = w * 9 / 16;
        return image::imageops::crop_imm(img, 0, (h - inner) / 2, w, inner).to_image();
    }
    img.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_are_rewritten() {
        assert_eq!(
            resized("https://x/abc=w60-h60-l90-rj", 544),
            "https://x/abc=w544-h544-l90-rj"
        );
        assert_eq!(resized("https://x/abc=s120", 544), "https://x/abc=s544");
        assert_eq!(resized("https://x/abc", 544), "https://x/abc");
        assert_eq!(
            large("https://i.ytimg.com/vi/ID/hq720.jpg?sqp=1", 544)[0],
            "https://i.ytimg.com/vi/ID/sddefault.jpg"
        );
    }
}
