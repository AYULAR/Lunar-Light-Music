use serde::{Deserialize, Serialize};

/// Represents a YouTube Music track.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub title: String,
    pub artists: Vec<String>,
    pub album: Option<String>,
    pub duration_secs: Option<u64>,
    pub thumbnail_url: Option<String>,
}

impl Track {
    /// Returns a comma-separated artist display string.
    pub fn artists_display(&self) -> String {
        if self.artists.is_empty() {
            "Unknown Artist".to_string()
        } else {
            self.artists.join(", ")
        }
    }
}

/// Current playback status of the audio engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaybackStatus {
    Idle,
    Loading,
    Playing,
    Paused,
    Error(String),
}

/// Point-in-time snapshot of playback state for UI rendering.
#[derive(Debug, Clone)]
pub struct PlaybackSnapshot {
    pub status: PlaybackStatus,
    pub current_track: Option<Track>,
    pub position_secs: f64,
    pub duration_secs: f64,
    pub volume: f32,
    pub muted: bool,
    pub codec_label: String,
    pub buffered_secs: f64,
    pub underrun_count: u64,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
}

impl Default for PlaybackSnapshot {
    fn default() -> Self {
        Self {
            status: PlaybackStatus::Idle,
            current_track: None,
            position_secs: 0.0,
            duration_secs: 0.0,
            volume: 1.0,
            muted: false,
            codec_label: String::new(),
            buffered_secs: 0.0,
            underrun_count: 0,
            downloaded_bytes: 0,
            total_bytes: None,
        }
    }
}

/// Resolved audio stream URL and HTTP headers required for Range streaming.
#[derive(Debug, Clone)]
pub struct ResolvedAudioStream {
    pub url: String,
    pub is_opus: bool,
    pub ext_hint: String,
    pub codec_label: String,
    pub size: Option<u64>,
    pub headers: Vec<(String, String)>,
    pub source_label: String,
}

/// Resolves a YouTube video ID to a direct playable audio stream URL.
pub trait AudioSourceResolver: Send + Sync {
    fn resolve(&self, video_id: &str, prefer_aac: bool) -> Result<ResolvedAudioStream, String>;
}

/// Formats seconds as `MM:SS` or `H:MM:SS`.
pub fn format_duration(secs: u64) -> String {
    let hours = secs / 3600;
    let mins = (secs % 3600) / 60;
    let rem = secs % 60;
    if hours > 0 {
        format!("{}:{:02}:{:02}", hours, mins, rem)
    } else {
        format!("{:02}:{:02}", mins, rem)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_duration_formats_minutes_and_hours() {
        assert_eq!(format_duration(0), "00:00");
        assert_eq!(format_duration(65), "01:05");
        assert_eq!(format_duration(3661), "1:01:01");
    }
}
