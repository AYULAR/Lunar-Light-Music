//! Asks YouTube for a song's address directly, which takes a fraction of the time that
//! starting yt-dlp does. yt-dlp stays for whatever this cannot get.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use llm_core::{AudioSourceResolver, ResolvedAudioStream};
use serde_json::{json, Value};
use tokio::sync::Notify;

use crate::{VideoStream, YtDlpResolver};

/// Longer than this and only yt-dlp is left.
const PATIENCE: Duration = Duration::from_secs(15);
/// After this long, or this many refused ids, yt-dlp is asked at the same time.
const HEAD_START: Duration = Duration::from_secs(4);
const REFUSALS: usize = 2;
/// An address that stops working after this long has run out, and a new one will do.
const RAN_OUT: Duration = Duration::from_secs(10 * 60);
/// How long an id that worked is used in later launches.
const KEPT_FOR: Duration = Duration::from_secs(24 * 60 * 60);
/// The addresses of pictures stay good for some hours.
const PICTURES_TTL: Duration = Duration::from_secs(60 * 60);
const VISITOR_TTL: Duration = Duration::from_secs(30 * 60);
/// A visitor id can be one that YouTube refuses; the next one mostly is not.
const VISITORS: usize = 5;

/// The client yt-dlp is told to use as well.
const CLIENT_NAME: &str = "VISIONOS";
const CLIENT_ID: &str = "101";
const CLIENT_VERSION: &str = "1.02";
const USER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";

/// Why there is no address, and whether another visitor id may help.
struct Refused {
    why: String,
    visitor: bool,
}

impl Refused {
    fn plain(why: impl ToString) -> Self {
        Self {
            why: why.to_string(),
            visitor: false,
        }
    }
}

pub struct DirectResolver {
    rt: tokio::runtime::Handle,
    http: reqwest::Client,
    visitor: Mutex<Option<(String, Instant)>>,
    /// Where an id that worked is kept for the next launch.
    kept: Option<PathBuf>,
    /// When a song last got its address here.
    given: Mutex<HashMap<String, Instant>>,
    /// The pictures of the videos that were asked for; they come with the sound.
    pictures: Mutex<HashMap<String, (Instant, Vec<VideoStream>)>>,
    slow: YtDlpResolver,
}

impl DirectResolver {
    pub fn new(rt: tokio::runtime::Handle, slow: YtDlpResolver) -> Self {
        Self {
            rt,
            http: llm_core::web().build().unwrap_or_default(),
            visitor: Mutex::new(None),
            kept: None,
            given: Mutex::default(),
            pictures: Mutex::default(),
            slow,
        }
    }

    /// Goes on with the id in `path` if it worked lately, and keeps the next good one there.
    pub fn keeping(mut self, path: PathBuf) -> Self {
        let young = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age < KEPT_FOR);
        let id = std::fs::read_to_string(&path).unwrap_or_default();
        if young && !id.trim().is_empty() {
            self.visitor = Mutex::new(Some((id.trim().into(), Instant::now())));
        }
        self.kept = Some(path);
        self
    }

    /// Every picture there is of a video, at once where its sound was asked for before.
    pub fn videos(&self, video_id: &str) -> Result<Vec<VideoStream>, String> {
        if let Some(known) = self.known_videos(video_id) {
            return Ok(known);
        }
        let asked = self.rt.block_on(async {
            let trouble = Notify::new();
            tokio::time::timeout(PATIENCE, self.direct(video_id, false, &trouble)).await
        });
        if matches!(asked, Ok(Ok(_))) {
            if let Some(known) = self.known_videos(video_id) {
                return Ok(known);
            }
        }
        self.videos_anew(video_id)
    }

    /// The same by the other way, for when an address was refused.
    pub fn videos_anew(&self, video_id: &str) -> Result<Vec<VideoStream>, String> {
        let all = self.slow.resolve_videos(video_id)?;
        self.keep_videos(video_id, all.clone());
        Ok(all)
    }

    fn known_videos(&self, video_id: &str) -> Option<Vec<VideoStream>> {
        let known = self.pictures.lock().unwrap_or_else(|e| e.into_inner());
        let (at, all) = known.get(video_id)?;
        (at.elapsed() < PICTURES_TTL).then(|| all.clone())
    }

    fn keep_videos(&self, video_id: &str, all: Vec<VideoStream>) {
        let mut known = self.pictures.lock().unwrap_or_else(|e| e.into_inner());
        known.retain(|_, (at, _)| at.elapsed() < PICTURES_TTL);
        if !all.is_empty() {
            known.insert(video_id.into(), (Instant::now(), all));
        }
    }

    /// `id` got a song, so it is good for the next ones.
    fn worked(&self, id: &str, video_id: &str) {
        let now = Instant::now();
        let mut given = self.given.lock().unwrap_or_else(|e| e.into_inner());
        given.retain(|_, at| at.elapsed() < KEPT_FOR);
        given.insert(video_id.into(), now);
        let mut visitor = self.visitor.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, at)) = visitor.as_mut().filter(|(v, _)| v == id) {
            *at = now;
            if let Some(path) = &self.kept {
                if std::fs::read_to_string(path).ok().as_deref() != Some(id) {
                    let _ = std::fs::write(path, id);
                }
            }
        }
    }

    /// Gets the visitor id and opens the connection that the first song then finds ready.
    pub async fn warm_up(&self) {
        let known = self
            .visitor
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some();
        let _ = tokio::time::timeout(PATIENCE, async {
            if known {
                let _ = self
                    .http
                    .get("https://www.youtube.com/generate_204")
                    .send()
                    .await;
            } else {
                let _ = self.visitor(None).await;
            }
        })
        .await;
    }

    /// `refused` is an id that was no good.
    async fn visitor(&self, refused: Option<&str>) -> Result<String, Refused> {
        if let Some((id, at)) = &*self.visitor.lock().unwrap_or_else(|e| e.into_inner()) {
            if at.elapsed() < VISITOR_TTL && refused != Some(id) {
                return Ok(id.clone());
            }
        }
        let body = json!({ "context": { "client": { "clientName": "WEB", "clientVersion": "2.20260101.00.00" } } });
        let got: Value = self
            .http
            .post("https://www.youtube.com/youtubei/v1/visitor_id?prettyPrint=false")
            .header("User-Agent", "Mozilla/5.0")
            .json(&body)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(Refused::plain)?
            .json()
            .await
            .map_err(Refused::plain)?;
        let id = got["responseContext"]["visitorData"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Refused::plain("no visitor id"))?
            .to_string();
        *self.visitor.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((id.clone(), Instant::now()));
        Ok(id)
    }

    async fn ask(
        &self,
        video_id: &str,
        prefer_aac: bool,
        visitor: &str,
    ) -> Result<ResolvedAudioStream, Refused> {
        let body = json!({
            "videoId": video_id,
            "context": { "client": {
                "clientName": CLIENT_NAME, "clientVersion": CLIENT_VERSION,
                "deviceMake": "Apple", "deviceModel": "RealityDevice17,1",
                "osName": "visionOS", "osVersion": "26.5.23O471",
                "hl": "en", "gl": "US", "visitorData": visitor,
            } },
            "contentCheckOk": true,
            "racyCheckOk": true,
        });
        let answer: Value = self
            .http
            .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
            .header("User-Agent", USER_AGENT)
            .header("X-YouTube-Client-Name", CLIENT_ID)
            .header("X-YouTube-Client-Version", CLIENT_VERSION)
            .header("X-Goog-Visitor-Id", visitor)
            .json(&body)
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| Refused {
                visitor: e.status() == Some(reqwest::StatusCode::FORBIDDEN),
                why: e.to_string(),
            })?
            .json()
            .await
            .map_err(Refused::plain)?;
        let state = &answer["playabilityStatus"];
        if let Some(status) = state["status"].as_str().filter(|s| *s != "OK") {
            return Err(Refused {
                why: format!("{status}: {}", state["reason"].as_str().unwrap_or("")),
                visitor: status == "LOGIN_REQUIRED",
            });
        }
        let found = pick(&answer, prefer_aac)
            .ok_or_else(|| Refused::plain("no direct address in the answer"))?;
        // A refused id shows only past the first part of the song.
        let checked = self
            .http
            .get(&found.url)
            .header("User-Agent", USER_AGENT)
            .header("Range", probe(found.size))
            .send()
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| Refused {
                why: format!("the address does not work: {}", e.without_url()),
                visitor: true,
            })?;
        let _ = checked.bytes().await;
        self.keep_videos(video_id, pictures(&answer));
        Ok(found)
    }

    async fn direct(
        &self,
        video_id: &str,
        prefer_aac: bool,
        in_trouble: &Notify,
    ) -> Result<ResolvedAudioStream, String> {
        let mut refused = None;
        let mut why = String::new();
        for n in 0..VISITORS {
            if n == REFUSALS {
                in_trouble.notify_one();
            }
            let id = self.visitor(refused.as_deref()).await.map_err(|r| r.why)?;
            match self.ask(video_id, prefer_aac, &id).await {
                Ok(found) => {
                    self.worked(&id, video_id);
                    return Ok(found);
                }
                Err(r) if r.visitor => {
                    why = r.why;
                    refused = Some(id);
                }
                Err(r) => return Err(r.why),
            }
        }
        Err(why)
    }
}

impl AudioSourceResolver for DirectResolver {
    fn resolve(&self, video_id: &str, prefer_aac: bool) -> Result<ResolvedAudioStream, String> {
        let in_trouble = Notify::new();
        let quick = async {
            tokio::time::timeout(PATIENCE, self.direct(video_id, prefer_aac, &in_trouble))
                .await
                .unwrap_or_else(|_| Err("took too long".into()))
        };
        let late = async {
            tokio::select! {
                _ = in_trouble.notified() => {}
                _ = tokio::time::sleep(HEAD_START) => {}
            }
        };
        let slow = || {
            let (slow, id) = (self.slow.clone(), video_id.to_string());
            async move {
                tokio::task::spawn_blocking(move || slow.resolve(&id, prefer_aac))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()))
            }
        };
        self.rt.block_on(first_good(quick, late, slow))
    }

    /// The address stopped working. Unless it was an old one, the other way comes first.
    fn resolve_for_retry(
        &self,
        video_id: &str,
        prefer_aac: bool,
    ) -> Result<ResolvedAudioStream, String> {
        let ran_out = self
            .given
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(video_id)
            .is_some_and(|at| at.elapsed() > RAN_OUT);
        if ran_out {
            return self.resolve(video_id, prefer_aac);
        }
        self.slow.resolve_for_retry(video_id, prefer_aac)
    }
}

/// What `quick` gets, or `slow` if that is done sooner. `slow` begins when `quick` fails or
/// `late` is over.
async fn first_good<T, S: std::future::Future<Output = Result<T, String>>>(
    quick: impl std::future::Future<Output = Result<T, String>>,
    late: impl std::future::Future<Output = ()>,
    slow: impl FnOnce() -> S,
) -> Result<T, String> {
    tokio::pin!(quick);
    let early = tokio::select! {
        got = &mut quick => Some(got),
        _ = late => None,
    };
    match early {
        Some(Ok(got)) => return Ok(got),
        Some(Err(why)) => {
            eprintln!("[llm] no direct address: {why}; asking yt-dlp");
            return slow().await;
        }
        None => eprintln!("[llm] a direct address takes long; asking yt-dlp as well"),
    }
    let slow = slow();
    tokio::pin!(slow);
    tokio::select! {
        got = &mut quick => match got {
            Ok(got) => Ok(got),
            Err(_) => slow.await,
        },
        got = &mut slow => match got {
            Ok(got) => Ok(got),
            Err(why) => quick.await.map_err(|_| why),
        },
    }
}

/// A small piece of the later part of the song.
fn probe(size: Option<u64>) -> String {
    match size {
        Some(size) if size > 524_288 => {
            let from = (size * 3 / 4).max(524_288).min(size - 1);
            format!("bytes={from}-{}", (from + 1023).min(size - 1))
        }
        _ => "bytes=0-1023".into(),
    }
}

fn number(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}

/// The pictures in an answer that have an address of their own.
fn pictures(answer: &Value) -> Vec<VideoStream> {
    let one = |f: &Value| {
        let mime = f["mimeType"].as_str()?;
        let vcodec = mime.split("codecs=\"").nth(1)?.split('"').next()?;
        Some(VideoStream {
            format_id: number(&f["itag"])?.to_string(),
            url: f["url"].as_str().filter(|u| !u.is_empty())?.into(),
            width: number(&f["width"])? as u32,
            height: number(&f["height"])? as u32,
            fps: f["fps"].as_f64()?,
            vcodec: vcodec.into(),
        })
    };
    let all = answer["streamingData"]["adaptiveFormats"].as_array();
    all.into_iter()
        .flatten()
        .filter(|f| {
            f["mimeType"]
                .as_str()
                .is_some_and(|m| m.starts_with("video/"))
        })
        .filter_map(one)
        .collect()
}

/// The best sound with an address of its own: in the song's own language, not levelled out,
/// in the wanted format, and then the highest bitrate.
fn pick(answer: &Value, prefer_aac: bool) -> Option<ResolvedAudioStream> {
    let rate = |f: &Value| {
        number(&f["averageBitrate"])
            .or_else(|| number(&f["bitrate"]))
            .unwrap_or(0)
    };
    let mime = |f: &Value| f["mimeType"].as_str().unwrap_or("").to_ascii_lowercase();
    let best = answer["streamingData"]["adaptiveFormats"]
        .as_array()?
        .iter()
        .filter(|f| mime(f).starts_with("audio/"))
        .filter(|f| f["url"].as_str().is_some_and(|u| !u.is_empty()))
        .max_by_key(|f| {
            let m = mime(f);
            let wanted = if prefer_aac {
                m.contains("mp4a")
            } else {
                m.contains("opus")
            };
            (
                f["audioTrack"]["audioIsDefault"] != false,
                f["isDrc"] != true,
                wanted,
                rate(f),
            )
        })?;
    let m = mime(best);
    let is_opus = m.contains("opus");
    let ext = if m.contains("webm") { "webm" } else { "mp4" };
    let codec = if is_opus { "opus" } else { "mp4a" };
    Some(ResolvedAudioStream {
        url: best["url"].as_str()?.into(),
        is_opus,
        ext_hint: ext.into(),
        codec_label: format!("{codec} ({ext}, {:.0} kbps)", rate(best) as f64 / 1000.),
        size: number(&best["contentLength"]).filter(|n| *n > 0),
        headers: vec![("User-Agent".into(), USER_AGENT.into())],
        source_label: "direct".into(),
        duration_secs: number(&best["approxDurationMs"])
            .filter(|n| *n > 0)
            .map(|ms| (ms + 500) / 1000),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn format(mime: &str, rate: u64, more: Value) -> Value {
        let mut f = json!({ "mimeType": mime, "url": format!("https://example.test/{rate}"),
            "averageBitrate": rate, "contentLength": "4000000", "approxDurationMs": "200499" });
        for (k, v) in more.as_object().unwrap() {
            f[k] = v.clone();
        }
        f
    }

    fn answer(formats: Vec<Value>) -> Value {
        json!({ "streamingData": { "adaptiveFormats": formats } })
    }

    const OPUS: &str = "audio/webm; codecs=\"opus\"";
    const AAC: &str = "audio/mp4; codecs=\"mp4a.40.2\"";

    #[test]
    fn takes_the_wanted_format_and_the_highest_bitrate() {
        let a = answer(vec![
            format("video/mp4; codecs=\"avc1\"", 900_000, json!({})),
            format(OPUS, 60_000, json!({})),
            format(OPUS, 130_000, json!({})),
            format(AAC, 129_000, json!({})),
        ]);
        let opus = pick(&a, false).unwrap();
        assert!(opus.is_opus && opus.ext_hint == "webm");
        assert_eq!(opus.url, "https://example.test/130000");
        assert_eq!(
            (opus.size, opus.duration_secs),
            (Some(4_000_000), Some(200))
        );
        let aac = pick(&a, true).unwrap();
        assert!(!aac.is_opus && aac.ext_hint == "mp4");
        assert_eq!(aac.url, "https://example.test/129000");
    }

    #[test]
    fn leaves_dubbed_and_levelled_sound() {
        let a = answer(vec![
            format(
                OPUS,
                140_000,
                json!({ "audioTrack": { "audioIsDefault": false } }),
            ),
            format(
                OPUS,
                135_000,
                json!({ "isDrc": true, "audioTrack": { "audioIsDefault": true } }),
            ),
            format(
                AAC,
                120_000,
                json!({ "audioTrack": { "audioIsDefault": true } }),
            ),
        ]);
        assert_eq!(pick(&a, false).unwrap().url, "https://example.test/120000");
    }

    #[tokio::test]
    async fn the_sooner_way_wins() {
        async fn after(ms: u64, r: Result<&'static str, &str>) -> Result<&'static str, String> {
            tokio::time::sleep(Duration::from_millis(ms)).await;
            r.map_err(String::from)
        }
        let late = || tokio::time::sleep(Duration::from_millis(100));
        let never = || async { panic!("not needed") };
        let got = first_good(after(50, Ok("quick")), late(), never).await;
        assert_eq!(got, Ok("quick"));
        let got = first_good(after(900, Ok("quick")), late(), || after(300, Ok("slow"))).await;
        assert_eq!(got, Ok("slow"));
        let got = first_good(after(200, Ok("quick")), late(), || after(300, Ok("slow"))).await;
        assert_eq!(got, Ok("quick"));
        let got = first_good(after(10, Err("no")), late(), || after(300, Ok("slow"))).await;
        assert_eq!(got, Ok("slow"));
        let got = first_good(after(200, Err("no")), late(), || after(300, Ok("slow"))).await;
        assert_eq!(got, Ok("slow"));
        let got = first_good(after(900, Ok("quick")), late(), || after(300, Err("no"))).await;
        assert_eq!(got, Ok("quick"));
        let got = first_good(after(200, Err("a")), late(), || after(300, Err("b"))).await;
        assert_eq!(got, Err("b".into()));
    }

    #[test]
    fn an_id_that_worked_is_kept() {
        let dir = std::env::temp_dir().join(format!("lunar-visitor-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("id");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let new = || {
            DirectResolver::new(rt.handle().clone(), YtDlpResolver::with_cookies(None))
                .keeping(path.clone())
        };
        let r = new();
        assert!(r.visitor.lock().unwrap().is_none());
        *r.visitor.lock().unwrap() = Some(("good".into(), Instant::now()));
        r.worked("refused", "song");
        assert!(!path.exists());
        r.worked("good", "song");
        assert_eq!(new().visitor.lock().unwrap().as_ref().unwrap().0, "good");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn finds_the_pictures() {
        let size = json!({ "itag": 247, "width": 1280, "height": 720, "fps": 24 });
        let a = answer(vec![
            format(OPUS, 1, json!({})),
            format("video/webm; codecs=\"vp9\"", 2, size.clone()),
            format("video/mp4; codecs=\"avc1.4d401f\"", 3, json!({ "url": "" })),
        ]);
        let got = pictures(&a);
        assert_eq!(got.len(), 1);
        assert_eq!(
            (got[0].format_id.as_str(), got[0].vcodec.as_str()),
            ("247", "vp9")
        );
        assert_eq!((got[0].width, got[0].height), (1280, 720));
        assert!(pictures(&json!({})).is_empty());
    }

    #[test]
    fn needs_an_address() {
        assert!(pick(&answer(vec![format(OPUS, 1, json!({ "url": "" }))]), false).is_none());
        assert!(pick(&json!({}), false).is_none());
    }

    #[test]
    fn probes_behind_the_first_part() {
        assert_eq!(probe(Some(4_000_000)), "bytes=3000000-3001023");
        assert_eq!(probe(Some(600_000)), "bytes=524288-525311");
        assert_eq!(probe(None), "bytes=0-1023");
    }
}
