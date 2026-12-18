use std::collections::HashMap;
use std::env;
use std::process::Command;

use llm_core::{AudioSourceResolver, ResolvedAudioStream, Track};
use rustypipe::client::RustyPipe;
use serde::Deserialize;

#[derive(Deserialize)]
struct YtDlpFormat {
    url: Option<String>,
    acodec: Option<String>,
    ext: Option<String>,
    abr: Option<f64>,
    tbr: Option<f64>,
    filesize: Option<u64>,
    filesize_approx: Option<u64>,
    protocol: Option<String>,
    http_headers: Option<HashMap<String, String>>,
}

#[derive(Deserialize)]
struct YtDlpOutput {
    url: Option<String>,
    acodec: Option<String>,
    ext: Option<String>,
    abr: Option<f64>,
    tbr: Option<f64>,
    filesize: Option<u64>,
    filesize_approx: Option<u64>,
    protocol: Option<String>,
    http_headers: Option<HashMap<String, String>>,
    requested_formats: Option<Vec<YtDlpFormat>>,
}

/// Default `AudioSourceResolver` using on-demand `yt-dlp` JSON extraction.
#[derive(Debug, Default, Clone)]
pub struct YtDlpResolver;

impl AudioSourceResolver for YtDlpResolver {
    fn resolve(&self, video_id: &str, prefer_aac: bool) -> Result<ResolvedAudioStream, String> {
        let format_sel = if prefer_aac {
            "bestaudio[acodec^=mp4a][protocol=https]/bestaudio[ext=m4a][protocol=https]/bestaudio[protocol=https]/bestaudio"
        } else {
            "bestaudio[acodec=opus][protocol=https]/bestaudio[acodec=opus]/bestaudio[protocol=https]/bestaudio"
        };
        let watch_url = format!("https://music.youtube.com/watch?v={}", video_id);

        let output = Command::new("yt-dlp")
            .args(["-f", format_sel, "--no-playlist", "-j", &watch_url])
            .output()
            .map_err(|e| format!("Failed to execute yt-dlp: {}", e))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "yt-dlp failed ({}): {}",
                output.status,
                stderr.trim()
            ));
        }

        let parsed: YtDlpOutput = serde_json::from_slice(&output.stdout)
            .map_err(|e| format!("Failed to parse yt-dlp JSON: {}", e))?;
        let fallback_fmt = parsed
            .requested_formats
            .as_ref()
            .and_then(|fmts| fmts.last());

        let url = parsed
            .url
            .or_else(|| fallback_fmt.and_then(|f| f.url.clone()))
            .ok_or_else(|| "yt-dlp JSON did not contain a stream url".to_string())?;
        let protocol = parsed
            .protocol
            .or_else(|| fallback_fmt.and_then(|f| f.protocol.clone()))
            .unwrap_or_default();

        if protocol.to_ascii_lowercase().contains("m3u8")
            || url.split('?').next().unwrap_or("").ends_with(".m3u8")
        {
            return Err(format!(
                "yt-dlp returned HLS manifest (protocol={}): {}",
                protocol, url
            ));
        }

        let acodec = parsed
            .acodec
            .or_else(|| fallback_fmt.and_then(|f| f.acodec.clone()))
            .unwrap_or_else(|| "unknown".to_string());
        let ext = parsed
            .ext
            .or_else(|| fallback_fmt.and_then(|f| f.ext.clone()))
            .unwrap_or_else(|| "webm".to_string());
        let bitrate_kbps = parsed
            .abr
            .or(parsed.tbr)
            .or_else(|| fallback_fmt.and_then(|f| f.abr.or(f.tbr)))
            .unwrap_or(0.0);
        let size = parsed
            .filesize
            .or(parsed.filesize_approx)
            .or_else(|| fallback_fmt.and_then(|f| f.filesize.or(f.filesize_approx)));
        let raw_headers = parsed
            .http_headers
            .or_else(|| fallback_fmt.and_then(|f| f.http_headers.clone()))
            .unwrap_or_default();

        let headers = raw_headers
            .into_iter()
            .filter(|(k, _)| {
                let lower = k.to_ascii_lowercase();
                lower != "accept-encoding" && lower != "range"
            })
            .collect();

        let is_opus = acodec.to_ascii_lowercase().contains("opus");
        let ext_hint = if is_opus {
            "webm".to_string()
        } else {
            "mp4".to_string()
        };
        let codec_label = format!("{} ({}, {:.0} kbps)", acodec, ext, bitrate_kbps);

        Ok(ResolvedAudioStream {
            url,
            is_opus,
            ext_hint,
            codec_label,
            size,
            headers,
            source_label: "yt-dlp".to_string(),
        })
    }
}

/// YouTube Music metadata & search client backed by `rustypipe`.
#[derive(Clone)]
pub struct YtmClient {
    rp: RustyPipe,
}

impl YtmClient {
    /// Creates a new `YtmClient` with botguard disabled and temp storage.
    pub fn new() -> Result<Self, String> {
        let storage_dir = env::temp_dir().join("lunar-light-music-rp");
        let _ = std::fs::create_dir_all(&storage_dir);
        let rp = RustyPipe::builder()
            .no_botguard()
            .storage_dir(&storage_dir)
            .build()
            .map_err(|e| format!("Failed to build RustyPipe client: {}", e))?;
        Ok(Self { rp })
    }

    /// Searches YouTube Music tracks for the given query string.
    pub async fn search_tracks(&self, query: &str) -> Result<Vec<Track>, String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }

        let res = self
            .rp
            .query()
            .music_search_tracks(trimmed)
            .await
            .map_err(|e| format!("YouTube Music search failed: {}", e))?;

        let tracks = res
            .items
            .items
            .into_iter()
            .map(|item| {
                let thumbnail_url = item
                    .cover
                    .iter()
                    .max_by_key(|t| t.width)
                    .map(|t| t.url.clone());
                Track {
                    id: item.id,
                    title: item.name,
                    artists: item.artists.into_iter().map(|a| a.name).collect(),
                    album: item.album.map(|a| a.name),
                    duration_secs: item.duration.map(|d| d as u64),
                    thumbnail_url,
                }
            })
            .collect();

        Ok(tracks)
    }
}
