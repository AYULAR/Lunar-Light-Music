use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use llm_core::{is_valid_video_id, SponsorSegment};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::runtime::Handle;

pub const ALL_CATEGORIES: [&str; 6] = [
    "music_offtopic",
    "sponsor",
    "intro",
    "outro",
    "selfpromo",
    "interaction",
];

pub const DEFAULT_CATEGORIES: [&str; 4] = ["music_offtopic", "sponsor", "intro", "outro"];

const CACHE_TTL: Duration = Duration::from_secs(30 * 60);
const CACHE_MAX_ENTRIES: usize = 200;
/// How long to leave the server alone after it could not be asked.
const RETRY_AFTER: Duration = Duration::from_secs(30);

/// Computes the 4-hex-char SHA-256 prefix for SponsorBlock's hash-prefix lookup API.
pub fn hash_prefix(video_id: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(video_id.as_bytes());
    let digest = format!("{:x}", hasher.finalize());
    digest.chars().take(4).collect()
}

/// Parses a SponsorBlock `/api/skipSegments/<prefix>` JSON response for `video_id`.
pub fn parse_hash_prefix_response(
    json: &Value,
    video_id: &str,
    allowed_categories: &[String],
) -> Vec<SponsorSegment> {
    let Some(arr) = json.as_array() else {
        return Vec::new();
    };
    if video_id.is_empty() {
        return Vec::new();
    }
    let allowed: HashSet<&str> = if allowed_categories.is_empty() {
        DEFAULT_CATEGORIES.iter().copied().collect()
    } else {
        allowed_categories.iter().map(|s| s.as_str()).collect()
    };

    let Some(entry) = arr
        .iter()
        .find(|item| item.get("videoID").and_then(|v| v.as_str()) == Some(video_id))
    else {
        return Vec::new();
    };
    let Some(segments) = entry.get("segments").and_then(|v| v.as_array()) else {
        return Vec::new();
    };

    let mut out = Vec::new();
    for seg in segments {
        let Some(pair) = seg.get("segment").and_then(|v| v.as_array()) else {
            continue;
        };
        if pair.len() != 2 {
            continue;
        }
        let Some(cat) = seg.get("category").and_then(|v| v.as_str()) else {
            continue;
        };
        if !allowed.contains(cat) {
            continue;
        }
        let Some(start) = pair[0].as_f64() else {
            continue;
        };
        let Some(end) = pair[1].as_f64() else {
            continue;
        };
        if !start.is_finite() || !end.is_finite() || start < 0.0 || end <= start {
            continue;
        }
        let id = seg
            .get("UUID")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("{}:{}:{}", cat, start, end));
        out.push(SponsorSegment {
            id,
            category: cat.to_string(),
            start,
            end,
        });
    }
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}

/// Finds the first unskipped segment covering `current_time` and returns `(segment, target_sec)`.
pub fn find_segment_to_skip(
    segments: &[SponsorSegment],
    current_time: f64,
    skipped_ids: &HashSet<String>,
    duration: f64,
) -> Option<(SponsorSegment, f64)> {
    if !current_time.is_finite() || current_time < 0.0 {
        return None;
    }
    for seg in segments {
        if skipped_ids.contains(&seg.id) {
            continue;
        }
        if current_time >= seg.start && current_time < seg.end - 0.5 {
            let target_sec = if duration > 0.0 && seg.end >= duration - 1.0 {
                seg.start.max(duration - 0.5)
            } else {
                seg.end
            };
            return Some((seg.clone(), target_sec));
        }
    }
    None
}

struct CachedSegments {
    segments: Vec<SponsorSegment>,
    fetched_at: Instant,
}

/// Opt-in SponsorBlock segment fetcher and skip tracker.
pub struct SponsorBlockClient {
    http: reqwest::Client,
    cache: Arc<Mutex<HashMap<String, CachedSegments>>>,
    inflight: Arc<Mutex<HashSet<String>>>,
    current_video_id: String,
    skipped_ids: HashSet<String>,
    last_skip_at: Option<Instant>,
}

impl Default for SponsorBlockClient {
    fn default() -> Self {
        Self::new()
    }
}

impl SponsorBlockClient {
    pub fn new() -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(4))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            cache: Arc::new(Mutex::new(HashMap::new())),
            inflight: Arc::new(Mutex::new(HashSet::new())),
            current_video_id: String::new(),
            skipped_ids: HashSet::new(),
            last_skip_at: None,
        }
    }

    pub fn reset(&mut self) {
        self.current_video_id.clear();
        self.skipped_ids.clear();
        self.last_skip_at = None;
    }

    /// Checks current playback position against cached segments; triggers background fetch on cache miss.
    /// Returns `Some((segment, target_sec))` when a skip should occur.
    pub fn check_skip(
        &mut self,
        rt: &Handle,
        video_id: &str,
        current_time: f64,
        duration: f64,
        categories: &[String],
    ) -> Option<(SponsorSegment, f64)> {
        if !is_valid_video_id(video_id) {
            return None;
        }
        if self.current_video_id != video_id {
            self.current_video_id = video_id.to_string();
            self.skipped_ids.clear();
            self.last_skip_at = None;
        }
        if let Some(last) = self.last_skip_at {
            if last.elapsed() < Duration::from_millis(1500) {
                return None;
            }
        }

        let mut cats: Vec<String> = categories
            .iter()
            .filter(|c| ALL_CATEGORIES.contains(&c.as_str()))
            .cloned()
            .collect();
        if cats.is_empty() {
            cats = DEFAULT_CATEGORIES.iter().map(|s| s.to_string()).collect();
        }
        cats.sort();
        let key = format!("{}|{}", video_id, cats.join(","));

        let hit = {
            let mut guard = self.cache.lock().unwrap();
            if let Some(entry) = guard.get(&key) {
                if entry.fetched_at.elapsed() < CACHE_TTL {
                    Some(entry.segments.clone())
                } else {
                    guard.remove(&key);
                    None
                }
            } else {
                None
            }
        };

        let Some(segments) = hit else {
            self.spawn_fetch(rt, video_id.to_string(), cats, key);
            return None;
        };

        if let Some((seg, target_sec)) =
            find_segment_to_skip(&segments, current_time, &self.skipped_ids, duration)
        {
            self.skipped_ids.insert(seg.id.clone());
            self.last_skip_at = Some(Instant::now());
            return Some((seg, target_sec));
        }
        None
    }

    fn spawn_fetch(&self, rt: &Handle, video_id: String, cats: Vec<String>, key: String) {
        {
            let mut inf = self.inflight.lock().unwrap();
            if !inf.insert(key.clone()) {
                return;
            }
        }
        let http = self.http.clone();
        let cache = Arc::clone(&self.cache);
        let inflight = Arc::clone(&self.inflight);
        rt.spawn(async move {
            let prefix = hash_prefix(&video_id);
            let cats_json = serde_json::to_string(&cats).unwrap_or_else(|_| "[]".to_string());
            let encoded_cats: String = cats_json
                .bytes()
                .map(|b| {
                    if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
                        (b as char).to_string()
                    } else {
                        format!("%{:02X}", b)
                    }
                })
                .collect();
            let url = format!(
                "https://sponsor.ajay.app/api/skipSegments/{}?categories={}",
                prefix, encoded_cats
            );
            // Nothing at all is an answer too; no answer is asked for again later.
            let answer = match http
                .get(&url)
                .header("Accept", "application/json")
                .send()
                .await
            {
                Ok(resp) if resp.status().as_u16() == 404 => Some(Vec::new()),
                Ok(resp) if resp.status().is_success() => resp
                    .json::<Value>()
                    .await
                    .ok()
                    .map(|json| parse_hash_prefix_response(&json, &video_id, &cats)),
                _ => None,
            };
            let Some(segments) = answer else {
                tokio::time::sleep(RETRY_AFTER).await;
                inflight.lock().unwrap().remove(&key);
                return;
            };

            {
                let mut guard = cache.lock().unwrap();
                if guard.len() >= CACHE_MAX_ENTRIES {
                    if let Some(oldest) = guard
                        .iter()
                        .min_by_key(|(_, v)| v.fetched_at)
                        .map(|(k, _)| k.clone())
                    {
                        guard.remove(&oldest);
                    }
                }
                guard.insert(
                    key.clone(),
                    CachedSegments {
                        segments,
                        fetched_at: Instant::now(),
                    },
                );
            }
            inflight.lock().unwrap().remove(&key);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sponsorblock_prefix_parse_and_skip() {
        let p = hash_prefix("dQw4w9WgXcQ");
        assert_eq!(p.len(), 4);
        assert!(p.chars().all(|c| c.is_ascii_hexdigit()));

        let resp = json!([
            {
                "videoID": "other123456",
                "segments": [{ "segment": [0.0, 10.0], "category": "intro", "UUID": "x" }]
            },
            {
                "videoID": "dQw4w9WgXcQ",
                "segments": [
                    { "segment": [15.0, 30.0], "category": "sponsor", "UUID": "u1" },
                    { "segment": [5.0, 12.0], "category": "selfpromo", "UUID": "u2" },
                    { "segment": [180.0, 195.0], "category": "outro", "UUID": "u3" }
                ]
            }
        ]);
        let allowed = vec!["sponsor".to_string(), "outro".to_string()];
        let segs = parse_hash_prefix_response(&resp, "dQw4w9WgXcQ", &allowed);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].id, "u1");
        assert_eq!(segs[1].id, "u3");

        let mut skipped = HashSet::new();
        let hit = find_segment_to_skip(&segs, 20.0, &skipped, 195.0).unwrap();
        assert_eq!(hit.0.id, "u1");
        assert!((hit.1 - 30.0).abs() < 1e-6);

        skipped.insert("u1".to_string());
        assert!(find_segment_to_skip(&segs, 20.0, &skipped, 195.0).is_none());

        // Outro near end clamps to duration - 0.5
        let outro_hit = find_segment_to_skip(&segs, 185.0, &skipped, 195.0).unwrap();
        assert!((outro_hit.1 - 194.5).abs() < 1e-6);
    }
}
