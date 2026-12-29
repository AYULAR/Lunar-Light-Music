//! Fetching and preparing pictures away from the UI thread.
use std::sync::Arc;
use std::time::Duration;

use image::RgbImage;
use llm_storage::ImageDiskCache;
use tokio::sync::Semaphore;

use crate::backdrop::{rounded, Pixels};

#[derive(Clone)]
pub struct Art {
    http: reqwest::Client,
    cache: Option<Arc<ImageDiskCache>>,
    turns: Arc<Semaphore>,
    lines: Arc<Semaphore>,
    /// Asks again for what the connection did not bring.
    patient: bool,
}

/// Pictures fetched at once, so that they leave room for the sound on a slow connection.
const LINES: usize = 12;
/// Seconds before each new try.
const AGAIN: [u64; 14] = [1, 3, 10, 30, 30, 30, 30, 30, 60, 60, 60, 60, 60, 60];

impl Art {
    pub fn new(cache: Option<Arc<ImageDiskCache>>) -> Self {
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(8))
            .read_timeout(Duration::from_secs(12))
            .build()
            .unwrap_or_default();
        Self {
            http,
            cache,
            turns: Arc::new(Semaphore::new(4)),
            lines: Arc::new(Semaphore::new(LINES)),
            patient: false,
        }
    }

    /// For pictures that have a place on the screen: they come when the connection does.
    pub fn patient(&self) -> Self {
        Self {
            patient: true,
            ..self.clone()
        }
    }

    /// The address of a picture that is there already and close to `url`, or `url`.
    pub fn at_hand(&self, url: &str, shape: Shape, scale: f32) -> String {
        let small = smaller(url, shape.pixels(scale));
        match &self.cache {
            Some(c) if small != url && !c.has(url) && c.has(&small) => small,
            _ => url.into(),
        }
    }

    async fn bytes(&self, url: &str) -> Option<Vec<u8>> {
        if let Some(path) = url.strip_prefix("file:") {
            return std::fs::read(path).ok();
        }
        if let Some(b) = self.cache.as_ref().and_then(|c| c.get_bytes(url)) {
            return Some(b);
        }
        let mut waits = AGAIN.iter();
        let b = loop {
            match self.fetch(url).await {
                Ok(b) => break b,
                // The picture is not there, or nobody waits for it.
                Err(gone) if gone || !self.patient => return None,
                Err(_) => tokio::time::sleep(Duration::from_secs(*waits.next()?)).await,
            }
        };
        if let Some(c) = &self.cache {
            c.put_bytes(url, &b);
        }
        Some(b)
    }

    /// The error says whether another try is of no use.
    async fn fetch(&self, url: &str) -> Result<Vec<u8>, bool> {
        let _line = self.lines.acquire().await.map_err(|_| true)?;
        let r = self.http.get(url).send().await;
        let r = r.map_err(|e| e.is_builder())?;
        let status = r.status();
        if !status.is_success() {
            return Err(!status.is_server_error() && status.as_u16() != 429);
        }
        Ok(r.bytes().await.map_err(|_| false)?.to_vec())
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
        let mut urls = vec![smaller(&url, shape.pixels(scale)), url];
        urls.dedup();
        let img = self.picture(&urls).await?;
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

impl Shape {
    /// The longer side in pixels of the screen.
    fn pixels(self, scale: f32) -> u32 {
        let side = match self {
            Shape::Strip { .. } => 96.,
            Shape::Video => 88.,
            Shape::Square { side, .. } | Shape::Tile { side, .. } => side,
        };
        (side * scale).ceil() as u32
    }
}

/// The same picture in fewer bytes, if that still has the `need`ed pixels each way.
fn smaller(url: &str, need: u32) -> String {
    if url.contains("i.ytimg.com/vi/") {
        let base = url.split('?').next().unwrap_or(url);
        for big in ["/hq720.jpg", "/maxresdefault.jpg"] {
            // Both are 16:9 like this one, which has 320x180.
            if let Some(dir) = base.strip_suffix(big).filter(|_| need <= 180) {
                return format!("{dir}/mqdefault.jpg");
            }
        }
        return url.into();
    }
    let need = need.max(120);
    let large = |at: &str| {
        let digits = |s: &str| -> String { s.chars().take_while(char::is_ascii_digit).collect() };
        let w = digits(at);
        let square = match at[w.len()..].strip_prefix("-h") {
            Some(h) => digits(h) == w,
            None => true,
        };
        square && w.parse().is_ok_and(|w: u32| w > need)
    };
    match url.rfind("=w").or_else(|| url.rfind("=s")) {
        Some(at) if large(&url[at + 2..]) => resized(url, need),
        _ => url.into(),
    }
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
    fn small_places_get_small_pictures() {
        let same = |u: &str, need| assert_eq!(smaller(u, need), u);
        assert_eq!(
            smaller("https://i.ytimg.com/vi/ID/hq720.jpg?sqp=1", 96),
            "https://i.ytimg.com/vi/ID/mqdefault.jpg"
        );
        same("https://i.ytimg.com/vi/ID/hq720.jpg?sqp=1", 200);
        same("https://i.ytimg.com/vi/ID/hqdefault.jpg", 96);
        assert_eq!(
            smaller("https://x/abc=w544-h544-l90-rj", 96),
            "https://x/abc=w120-h120-l90-rj"
        );
        assert_eq!(smaller("https://x/abc=s1200", 200), "https://x/abc=s200");
        same("https://x/abc=w120-h120-l90-rj", 96);
        same("https://x/abc=w544-h306-l90-rj", 96);
        same("https://x/abc", 96);
    }

    /// The connection is gone at first and comes back.
    #[tokio::test]
    async fn waits_for_the_connection() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/a", l.local_addr().unwrap());
        let server = tokio::spawn(async move {
            for n in 0..100 {
                let (mut sock, _) = l.accept().await.unwrap();
                if n % 2 == 0 {
                    continue;
                }
                let _ = sock.read(&mut [0; 2048]).await;
                let _ = sock
                    .write_all(
                        b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nhi",
                    )
                    .await;
            }
        });
        let art = Art::new(None);
        assert_eq!(art.bytes(&url).await, None);
        // The second connection works; the third does not.
        assert_eq!(art.bytes(&url).await, Some(b"hi".to_vec()));
        assert_eq!(art.patient().bytes(&url).await, Some(b"hi".to_vec()));
        server.abort();
    }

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
