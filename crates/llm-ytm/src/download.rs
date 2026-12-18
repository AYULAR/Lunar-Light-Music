use std::fs;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use llm_core::{is_valid_video_id, DownloadState};
use tokio::runtime::Handle;

pub fn default_download_dir() -> PathBuf {
    dirs::audio_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("LunarLightMusic")
}

/// Manages `yt-dlp` MP3 track downloads with concurrency guard and progress state.
pub struct DownloadManager {
    downloading: Arc<AtomicBool>,
    state: Arc<Mutex<DownloadState>>,
    cancel_flag: Arc<AtomicBool>,
}

impl Default for DownloadManager {
    fn default() -> Self {
        Self::new()
    }
}

impl DownloadManager {
    pub fn new() -> Self {
        Self {
            downloading: Arc::new(AtomicBool::new(false)),
            state: Arc::new(Mutex::new(DownloadState::Idle)),
            cancel_flag: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn state(&self) -> DownloadState {
        self.state.lock().unwrap().clone()
    }

    pub fn clear_finished(&self) {
        if !self.downloading.load(Ordering::Relaxed) {
            *self.state.lock().unwrap() = DownloadState::Idle;
        }
    }

    pub fn cancel(&self) {
        self.cancel_flag.store(true, Ordering::Relaxed);
    }

    pub fn start_download(
        &self,
        rt: &Handle,
        video_id: String,
        title: String,
        custom_dir: &str,
        cookie_path: Option<PathBuf>,
    ) -> Result<(), String> {
        if !is_valid_video_id(&video_id) {
            return Err("無効な動画 ID です".to_string());
        }
        if self
            .downloading
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err("別のダウンロードが進行中です".to_string());
        }

        self.cancel_flag.store(false, Ordering::Relaxed);
        let out_dir = if custom_dir.trim().is_empty() {
            default_download_dir()
        } else {
            PathBuf::from(custom_dir.trim())
        };
        let _ = fs::create_dir_all(&out_dir);

        *self.state.lock().unwrap() = DownloadState::Downloading {
            video_id: video_id.clone(),
            title: title.clone(),
            progress_pct: 0.0,
        };

        let downloading_ref = Arc::clone(&self.downloading);
        let state_ref = Arc::clone(&self.state);
        let cancel_ref = Arc::clone(&self.cancel_flag);

        rt.spawn_blocking(move || {
            let template = out_dir.join("%(artist)s - %(title)s.%(ext)s");
            let url = format!("https://music.youtube.com/watch?v={}", video_id);
            let mut cmd = Command::new(crate::resolve_bundled_tool("yt-dlp"));
            cmd.args([
                "-x",
                "--audio-format",
                "mp3",
                "--audio-quality",
                "0",
                "--embed-metadata",
                "--embed-thumbnail",
                "--restrict-filenames",
                "--newline",
            ]);
            let ffmpeg = crate::resolve_bundled_tool("ffmpeg");
            if ffmpeg.is_file() {
                cmd.args(["--ffmpeg-location", &ffmpeg.to_string_lossy()]);
            }
            if let Some(ref cp) = cookie_path {
                if cp.exists() {
                    cmd.args(["--cookies", &cp.to_string_lossy()]);
                }
            }
            cmd.args(["-o", &template.to_string_lossy(), &url])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            let res = match cmd.spawn() {
                Ok(mut child) => {
                    let stdout = child.stdout.take();
                    let state_c = Arc::clone(&state_ref);
                    let vid_c = video_id.clone();
                    let title_c = title.clone();
                    let cancel_c = Arc::clone(&cancel_ref);

                    let reader_handle = stdout.map(|out| {
                        std::thread::spawn(move || {
                            let reader = BufReader::new(out);
                            for line in reader.lines().map_while(Result::ok) {
                                if cancel_c.load(Ordering::Relaxed) {
                                    break;
                                }
                                if let Some(pct) = parse_ytdlp_progress(&line) {
                                    *state_c.lock().unwrap() = DownloadState::Downloading {
                                        video_id: vid_c.clone(),
                                        title: title_c.clone(),
                                        progress_pct: pct,
                                    };
                                }
                            }
                        })
                    });

                    loop {
                        if cancel_ref.load(Ordering::Relaxed) {
                            let _ = child.kill();
                            let _ = child.wait();
                            break Err("ダウンロードをキャンセルしました".to_string());
                        }
                        match child.try_wait() {
                            Ok(Some(status)) => {
                                if let Some(h) = reader_handle {
                                    let _ = h.join();
                                }
                                if status.success() {
                                    break Ok(out_dir.to_string_lossy().to_string());
                                } else {
                                    break Err(format!("yt-dlp exited with {}", status));
                                }
                            }
                            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(120)),
                            Err(e) => break Err(format!("yt-dlp wait failed: {}", e)),
                        }
                    }
                }
                Err(e) => Err(format!("yt-dlp 起動失敗: {}", e)),
            };

            match res {
                Ok(dir) => {
                    *state_ref.lock().unwrap() = DownloadState::Completed {
                        title: title.clone(),
                        path: dir,
                    };
                }
                Err(err) => {
                    *state_ref.lock().unwrap() = DownloadState::Error(err);
                }
            }
            downloading_ref.store(false, Ordering::SeqCst);
        });

        Ok(())
    }
}

fn parse_ytdlp_progress(line: &str) -> Option<f32> {
    let pct_idx = line.find('%')?;
    let prefix = &line[..pct_idx];
    let num_str: String = prefix
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    if num_str.is_empty() {
        return None;
    }
    num_str.parse::<f32>().ok().map(|v| v.clamp(0.0, 100.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_ytdlp_progress_line() {
        assert_eq!(
            parse_ytdlp_progress("[download]  45.2% of 3.50MiB at 1.20MiB/s"),
            Some(45.2)
        );
        assert_eq!(parse_ytdlp_progress("[download] 100% of 3.50MiB"), Some(100.0));
        assert_eq!(parse_ytdlp_progress("[ExtractAudio] Destination: a.mp3"), None);
    }
}
