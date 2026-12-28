//! Asks YouTube for a song's address directly, which takes a fraction of the time that
//! starting yt-dlp does. yt-dlp stays for whatever this cannot get.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use llm_core::{AudioSourceResolver, ResolvedAudioStream};
use serde_json::{json, Value};

use crate::YtDlpResolver;

/// Longer than this and yt-dlp has its turn.
const PATIENCE: Duration = Duration::from_secs(5);
const VISITOR_TTL: Duration = Duration::from_secs(30 * 60);
/// A visitor id can be one that YouTube refuses; the next one mostly is not.
const VISITORS: usize = 3;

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
    slow: YtDlpResolver,
}

impl DirectResolver {
    pub fn new(rt: tokio::runtime::Handle, slow: YtDlpResolver) -> Self {
        Self {
            rt,
            http: reqwest::Client::new(),
            visitor: Mutex::new(None),
            slow,
        }
    }

    /// Gets the visitor id and opens the connection that the first song then finds ready.
    pub async fn warm_up(&self) {
        let _ = tokio::time::timeout(PATIENCE, self.visitor(None)).await;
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
        Ok(found)
    }

    async fn direct(
        &self,
        video_id: &str,
        prefer_aac: bool,
    ) -> Result<ResolvedAudioStream, String> {
        let mut refused = None;
        let mut why = String::new();
        for _ in 0..VISITORS {
            let id = self.visitor(refused.as_deref()).await.map_err(|r| r.why)?;
            match self.ask(video_id, prefer_aac, &id).await {
                Ok(found) => return Ok(found),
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
        let quick = self.rt.block_on(async {
            tokio::time::timeout(PATIENCE, self.direct(video_id, prefer_aac))
                .await
                .unwrap_or_else(|_| Err("took too long".into()))
        });
        quick.or_else(|why| {
            eprintln!("[llm] address of {video_id}: {why}; asking yt-dlp");
            self.slow.resolve(video_id, prefer_aac)
        })
    }

    /// The address stopped working, so the other way comes first.
    fn resolve_for_retry(
        &self,
        video_id: &str,
        prefer_aac: bool,
    ) -> Result<ResolvedAudioStream, String> {
        self.slow.resolve_for_retry(video_id, prefer_aac)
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
