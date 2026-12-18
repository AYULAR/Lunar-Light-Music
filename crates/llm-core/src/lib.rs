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
    Ended,
    Error(String),
}

/// UI color theme mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

/// Queue repeat mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

impl RepeatMode {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::All,
            Self::All => Self::One,
            Self::One => Self::Off,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "OFF",
            Self::All => "ALL",
            Self::One => "1",
        }
    }
}

/// Persisted application settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub theme: ThemeMode,
    pub lightweight_mode: bool,
    pub volume: f32,
    pub audio_cache_max_mb: u64,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::Dark,
            lightweight_mode: false,
            volume: 0.85,
            audio_cache_max_mb: 512,
        }
    }
}

/// Play queue state with Play Next preservation, drag reorder, shuffle, and repeat.
#[derive(Debug, Clone, Default)]
pub struct QueueState {
    pub items: Vec<Track>,
    pub current_index: Option<usize>,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    rng_state: u64,
}

impl QueueState {
    pub fn new() -> Self {
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x9e37_79b9_7f4a_7c15);
        Self {
            items: Vec::new(),
            current_index: None,
            shuffle: false,
            repeat: RepeatMode::Off,
            rng_state: seed ^ 0x517c_c1b7_2722_0a95,
        }
    }

    fn next_rand_usize(&mut self, upper: usize) -> usize {
        if upper <= 1 {
            return 0;
        }
        // xorshift64*
        let mut x = self.rng_state;
        if x == 0 {
            x = 0x9e37_79b9_7f4a_7c15;
        }
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng_state = x;
        ((x.wrapping_mul(0x2545_f491_4f6c_dd1d)) >> 16) as usize % upper
    }

    pub fn current(&self) -> Option<&Track> {
        self.current_index.and_then(|i| self.items.get(i))
    }

    /// Returns the next track that will play when the current track finishes,
    /// used for background URL prefetching.
    pub fn peek_next(&self) -> Option<&Track> {
        if self.items.is_empty() {
            return None;
        }
        match self.repeat {
            RepeatMode::One => self.current(),
            RepeatMode::All => {
                let next_idx = match self.current_index {
                    Some(i) => (i + 1) % self.items.len(),
                    None => 0,
                };
                self.items.get(next_idx)
            }
            RepeatMode::Off => {
                let next_idx = match self.current_index {
                    Some(i) => i + 1,
                    None => 0,
                };
                self.items.get(next_idx)
            }
        }
    }

    /// Inserts `track` immediately after the current track (or at 0 if empty)
    /// and sets `current_index` to it, preserving any upcoming Play Next items.
    pub fn play_now_preserving_next(&mut self, track: Track) -> usize {
        let insert_idx = match self.current_index {
            Some(i) if i < self.items.len() => i + 1,
            _ => self.items.len(),
        };
        self.items.insert(insert_idx, track);
        self.current_index = Some(insert_idx);
        insert_idx
    }

    /// Inserts `track` right after the current track (or at 0 if empty).
    pub fn play_next(&mut self, track: Track) -> usize {
        let insert_idx = match self.current_index {
            Some(i) if i < self.items.len() => i + 1,
            _ => 0,
        };
        self.items.insert(insert_idx, track);
        insert_idx
    }

    /// Appends `track` to the end of the queue.
    pub fn enqueue_end(&mut self, track: Track) -> usize {
        self.items.push(track);
        self.items.len() - 1
    }

    /// Jumps `current_index` to `idx` if valid and returns the track.
    pub fn jump_to(&mut self, idx: usize) -> Option<&Track> {
        if idx < self.items.len() {
            self.current_index = Some(idx);
            self.items.get(idx)
        } else {
            None
        }
    }

    /// Moves an item from `from` to `to`, keeping `current_index` pointing to the same track.
    pub fn move_item(&mut self, from: usize, to: usize) -> bool {
        let len = self.items.len();
        if from >= len || to >= len || from == to {
            return false;
        }
        let item = self.items.remove(from);
        self.items.insert(to, item);

        if let Some(cur) = self.current_index {
            self.current_index = Some(if cur == from {
                to
            } else if from < cur && cur <= to {
                cur - 1
            } else if to <= cur && cur < from {
                cur + 1
            } else {
                cur
            });
        }
        true
    }

    /// Removes the item at `idx`.
    /// Returns `(removed_current, next_track_to_play)` and keeps `current_index` valid.
    pub fn remove(&mut self, idx: usize) -> (bool, Option<Track>) {
        if idx >= self.items.len() {
            return (false, None);
        }
        self.items.remove(idx);

        if self.items.is_empty() {
            let was_cur = self.current_index == Some(idx);
            self.current_index = None;
            return (was_cur, None);
        }

        match self.current_index {
            Some(cur) if cur == idx => {
                let next_idx = idx.min(self.items.len() - 1);
                self.current_index = Some(next_idx);
                (true, Some(self.items[next_idx].clone()))
            }
            Some(cur) if idx < cur => {
                self.current_index = Some(cur - 1);
                (false, None)
            }
            _ => (false, None),
        }
    }

    /// Clears all upcoming tracks while keeping the currently playing track (and history before it).
    pub fn clear_upcoming(&mut self) {
        if let Some(cur) = self.current_index {
            if cur < self.items.len() {
                self.items.truncate(cur + 1);
            }
        } else {
            self.items.clear();
        }
    }

    /// Clears the entire queue and resets `current_index`.
    pub fn clear_all(&mut self) {
        self.items.clear();
        self.current_index = None;
    }

    /// Advances to the next track according to `repeat` and `shuffle`.
    pub fn advance_next(&mut self) -> Option<&Track> {
        let len = self.items.len();
        if len == 0 {
            self.current_index = None;
            return None;
        }
        if self.repeat == RepeatMode::One {
            if self.current_index.is_none() {
                self.current_index = Some(0);
            }
            return self.current();
        }
        if self.shuffle && len > 1 {
            let cur = self.current_index.unwrap_or(0);
            let mut pick = self.next_rand_usize(len - 1);
            if pick >= cur {
                pick += 1;
            }
            self.current_index = Some(pick);
            return self.current();
        }
        let next_idx = match self.current_index {
            Some(i) => i + 1,
            None => 0,
        };
        if next_idx < len {
            self.current_index = Some(next_idx);
            self.current()
        } else if self.repeat == RepeatMode::All {
            self.current_index = Some(0);
            self.current()
        } else {
            None
        }
    }

    /// Goes to the previous track according to `repeat`.
    pub fn go_prev(&mut self) -> Option<&Track> {
        let len = self.items.len();
        if len == 0 {
            self.current_index = None;
            return None;
        }
        if self.repeat == RepeatMode::One {
            if self.current_index.is_none() {
                self.current_index = Some(0);
            }
            return self.current();
        }
        let prev_idx = match self.current_index {
            Some(0) => {
                if self.repeat == RepeatMode::All {
                    len - 1
                } else {
                    0
                }
            }
            Some(i) => i - 1,
            None => 0,
        };
        self.current_index = Some(prev_idx);
        self.current()
    }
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

    fn dummy_track(id: &str) -> Track {
        Track {
            id: id.to_string(),
            title: format!("Title {}", id),
            artists: vec!["Artist".to_string()],
            album: None,
            duration_secs: Some(180),
            thumbnail_url: None,
        }
    }

    #[test]
    fn queue_play_now_preserves_play_next_and_reorders() {
        let mut q = QueueState::new();
        q.play_now_preserving_next(dummy_track("a"));
        q.play_next(dummy_track("b"));
        q.enqueue_end(dummy_track("c"));
        assert_eq!(
            q.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["a", "b", "c"]
        );
        assert_eq!(q.current_index, Some(0));
        assert_eq!(q.peek_next().map(|t| t.id.as_str()), Some("b"));

        // Move "c" (2) to index 0 (before current "a")
        assert!(q.move_item(2, 0));
        assert_eq!(
            q.items.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            vec!["c", "a", "b"]
        );
        assert_eq!(q.current().map(|t| t.id.as_str()), Some("a"));

        // Move "a" (1) to 2
        assert!(q.move_item(1, 2));
        assert_eq!(q.current_index, Some(2));
        assert_eq!(q.current().map(|t| t.id.as_str()), Some("a"));
    }

    #[test]
    fn queue_remove_and_repeat_modes() {
        let mut q = QueueState::new();
        q.enqueue_end(dummy_track("a"));
        q.enqueue_end(dummy_track("b"));
        q.enqueue_end(dummy_track("c"));
        q.jump_to(1);

        // Removing before current shifts current_index left
        let (removed_cur, next) = q.remove(0);
        assert!(!removed_cur);
        assert!(next.is_none());
        assert_eq!(q.current().map(|t| t.id.as_str()), Some("b"));

        // Removing current advances to replacement at same index
        let (removed_cur, next) = q.remove(0);
        assert!(removed_cur);
        assert_eq!(next.as_ref().map(|t| t.id.as_str()), Some("c"));
        assert_eq!(q.current().map(|t| t.id.as_str()), Some("c"));

        // Repeat::Off at end returns None
        assert!(q.advance_next().is_none());
        assert!(q.peek_next().is_none());

        // Repeat::All wraps
        q.repeat = RepeatMode::All;
        assert_eq!(q.peek_next().map(|t| t.id.as_str()), Some("c"));
        assert_eq!(q.advance_next().map(|t| t.id.as_str()), Some("c"));

        // Repeat::One stays on current
        q.repeat = RepeatMode::One;
        assert_eq!(q.peek_next().map(|t| t.id.as_str()), Some("c"));
        assert_eq!(q.advance_next().map(|t| t.id.as_str()), Some("c"));

        // clear_upcoming keeps current
        q.enqueue_end(dummy_track("d"));
        q.clear_upcoming();
        assert_eq!(q.items.len(), 1);
    }
}
