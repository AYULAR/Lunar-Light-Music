mod album;
mod artist;
pub mod cookies;
pub mod download;
pub mod guest;
mod lyrics;
pub mod search_staged;
mod song_name;
pub mod sponsorblock;
mod visitor;

use std::collections::{HashMap, HashSet};
use std::env;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use llm_core::{
    parse_lrc, AlbumDetail, AlbumSummary, ArtistDetail, ArtistSummary, AudioSourceResolver,
    HomeFeed, LyricsData, PlaylistDetail, PlaylistSummary, ResolvedAudioStream, SearchResultItem,
    Track,
};
use rustypipe::client::RustyPipe;
use rustypipe::model::richtext::ToPlaintext;
use rustypipe::model::{
    AlbumItem, AlbumType, ArtistItem, MusicItem, MusicPlaylistItem, Thumbnail, TrackItem,
};
use serde::Deserialize;

#[derive(Deserialize)]
struct YtDlpFormat {
    url: Option<String>,
    acodec: Option<String>,
    ext: Option<String>,
    abr: Option<f64>,
    tbr: Option<f64>,
    filesize: Option<u64>,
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
    duration: Option<f64>,
    filesize: Option<u64>,
    protocol: Option<String>,
    http_headers: Option<HashMap<String, String>>,
    requested_formats: Option<Vec<YtDlpFormat>>,
}

/// Per-attempt timeout for one `yt-dlp` URL resolution run.
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(20);

/// Runs `cmd` capturing stdout/stderr, killing it once `timeout` elapses.
///
/// Returns `Err` on spawn failure or timeout so callers can apply their
/// existing fallback/retry logic instead of blocking forever on a hung child.
pub(crate) fn output_with_timeout(cmd: &mut Command, timeout: Duration) -> Result<Output, String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;

    let out_thread = child.stdout.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    });
    let err_thread = child.stderr.take().map(|mut pipe| {
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
            buf
        })
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Some(h) = out_thread {
                        let _ = h.join();
                    }
                    if let Some(h) = err_thread {
                        let _ = h.join();
                    }
                    return Err(format!("command timed out after {timeout:?}"));
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(e) => return Err(e.to_string()),
        }
    };

    let stdout = out_thread
        .map(|h| h.join().unwrap_or_default())
        .unwrap_or_default();
    let stderr = err_thread
        .map(|h| h.join().unwrap_or_default())
        .unwrap_or_default();
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

/// Resolves a bundled helper binary (`yt-dlp`, `ffmpeg`) next to the executable
/// across Windows, macOS, and Linux Tauri bundle layouts, falling back to `PATH`.
pub fn resolve_bundled_tool(name: &str) -> PathBuf {
    let bin_name = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    };

    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            let candidates = [
                exe_dir.join("resources").join("yt-dlp").join(&bin_name),
                exe_dir.join("yt-dlp").join(&bin_name),
                exe_dir
                    .join("../Resources/resources/yt-dlp")
                    .join(&bin_name),
                exe_dir.join("../Resources/yt-dlp").join(&bin_name),
                exe_dir
                    .join("../lib/Lunar Light Music/resources/yt-dlp")
                    .join(&bin_name),
                exe_dir
                    .join("../lib/lunar-light-music-tauri/resources/yt-dlp")
                    .join(&bin_name),
            ];
            for candidate in candidates {
                if candidate.is_file() {
                    return candidate;
                }
            }
        }
    }

    PathBuf::from(name)
}

/// Default `AudioSourceResolver` using on-demand `yt-dlp` JSON extraction.
#[derive(Debug, Default, Clone)]
pub struct YtDlpResolver {
    cookie_path: std::sync::Arc<std::sync::RwLock<Option<PathBuf>>>,
}

impl YtDlpResolver {
    pub fn with_cookies(cookie_path: Option<PathBuf>) -> Self {
        Self {
            cookie_path: std::sync::Arc::new(std::sync::RwLock::new(cookie_path)),
        }
    }

    pub fn set_cookie_path(&self, cookie_path: Option<PathBuf>) {
        if let Ok(mut w) = self.cookie_path.write() {
            *w = cookie_path;
        }
    }

    fn current_cookie_path(&self) -> Option<PathBuf> {
        self.cookie_path.read().ok().and_then(|r| r.clone())
    }
}

impl YtDlpResolver {
    fn resolve_inner(
        &self,
        video_id: &str,
        prefer_aac: bool,
        prefer_unauthenticated: bool,
    ) -> Result<ResolvedAudioStream, String> {
        let format_sel = if prefer_aac {
            "bestaudio[acodec^=mp4a][protocol=https]/bestaudio[ext=m4a][protocol=https]/bestaudio[protocol=https]/bestaudio[protocol!*=m3u8]"
        } else {
            "bestaudio[acodec=opus][protocol=https]/bestaudio[ext=webm][protocol=https]/bestaudio[protocol=https]/bestaudio[protocol!*=m3u8]"
        };
        let watch_url = format!("https://music.youtube.com/watch?v={}", video_id);
        let cookie_path = self.current_cookie_path();
        let has_cookies = cookie_path.as_ref().is_some_and(|p| p.exists());

        let run_ytdlp = |with_cookies: bool, prefer_visionos: bool| {
            let mut cmd = Command::new(resolve_bundled_tool("yt-dlp"));
            if prefer_visionos {
                cmd.args([
                    "--no-js-runtimes",
                    "--extractor-args",
                    "youtube:player_client=visionos",
                ]);
            } else {
                cmd.args([
                    "--js-runtimes",
                    "deno",
                    "--js-runtimes",
                    "node",
                    "--js-runtimes",
                    "bun",
                    "--js-runtimes",
                    "quickjs",
                    "--extractor-args",
                    "youtube:player_client=visionos,default",
                ]);
            }
            cmd.args(["-f", format_sel, "--no-playlist", "-j"]);
            if with_cookies {
                if let Some(ref cp) = cookie_path {
                    if cp.exists() {
                        cmd.args(["--cookies", &cp.to_string_lossy()]);
                    }
                }
            }
            cmd.arg(&watch_url);
            output_with_timeout(&mut cmd, RESOLVE_TIMEOUT)
        };

        let (first_with_cookies, first_visionos, second_with_cookies, second_visionos) =
            if prefer_unauthenticated {
                (false, true, has_cookies, false)
            } else {
                (has_cookies, false, false, true)
            };

        let mut output = match run_ytdlp(first_with_cookies, first_visionos) {
            Ok(o) => o,
            Err(e) => match run_ytdlp(second_with_cookies, second_visionos) {
                Ok(o) => o,
                Err(_) => return Err(format!("Failed to execute yt-dlp: {}", e)),
            },
        };
        if !output.status.success() {
            if let Ok(fallback) = run_ytdlp(second_with_cookies, second_visionos) {
                output = fallback;
            }
        }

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

        let protocol_lower = protocol.to_ascii_lowercase();
        if protocol_lower.contains("m3u8")
            || protocol_lower.contains("dash")
            || url.split('?').next().unwrap_or("").ends_with(".m3u8")
        {
            return Err(format!(
                "yt-dlp returned non-direct manifest (protocol={}): {}",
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
            .or_else(|| fallback_fmt.and_then(|f| f.filesize));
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
        let ext_hint = match ext.to_ascii_lowercase().as_str() {
            "webm" => "webm".to_string(),
            "m4a" | "mp4" => "mp4".to_string(),
            _ if is_opus => "webm".to_string(),
            _ => "mp4".to_string(),
        };
        let codec_label = format!("{} ({}, {:.0} kbps)", acodec, ext, bitrate_kbps);

        let duration_secs = parsed
            .duration
            .filter(|d| *d > 0.0)
            .map(|d| d.round() as u64);

        Ok(ResolvedAudioStream {
            url,
            is_opus,
            ext_hint,
            codec_label,
            size,
            headers,
            source_label: "yt-dlp".to_string(),
            duration_secs,
        })
    }
}

impl AudioSourceResolver for YtDlpResolver {
    fn resolve(&self, video_id: &str, prefer_aac: bool) -> Result<ResolvedAudioStream, String> {
        self.resolve_inner(video_id, prefer_aac, true)
    }

    fn resolve_for_retry(
        &self,
        video_id: &str,
        prefer_aac: bool,
    ) -> Result<ResolvedAudioStream, String> {
        self.resolve_inner(video_id, prefer_aac, true)
    }
}

/// YouTube Music metadata & search client backed by `rustypipe`.
#[derive(Clone)]
pub struct YtmClient {
    rp: RustyPipe,
    http: reqwest::Client,
    visitor: visitor::SavedVisitor,
}

/// One result of a lyrics search.
pub struct LyricsMatch {
    pub title: String,
    pub artist: String,
    pub duration_secs: f64,
    pub data: LyricsData,
}

fn best_thumbnail(thumbs: &[Thumbnail]) -> Option<String> {
    thumbs.iter().max_by_key(|t| t.width).map(|t| t.url.clone())
}

fn album_type_label(t: AlbumType) -> String {
    match t {
        AlbumType::Single => "シングル".to_string(),
        AlbumType::Ep => "EP".to_string(),
        AlbumType::Album => "アルバム".to_string(),
        AlbumType::Audiobook => "オーディオブック".to_string(),
        AlbumType::Show => "番組".to_string(),
        _ => "アルバム".to_string(),
    }
}

fn convert_track(item: TrackItem) -> Track {
    let thumbnail_url = best_thumbnail(&item.cover);
    let artist_id = item
        .artist_id
        .or_else(|| item.artists.iter().find_map(|a| a.id.clone()));
    let album_id = item.album.as_ref().map(|a| a.id.clone());
    Track {
        id: item.id,
        title: item.name,
        artists: item.artists.into_iter().map(|a| a.name).collect(),
        artist_id,
        album: item.album.map(|a| a.name),
        album_id,
        duration_secs: item.duration.map(|d| d as u64),
        thumbnail_url,
    }
}

fn convert_album(item: AlbumItem) -> AlbumSummary {
    let cover_url = best_thumbnail(&item.cover);
    let artist_id = item
        .artist_id
        .or_else(|| item.artists.iter().find_map(|a| a.id.clone()));
    AlbumSummary {
        id: item.id,
        name: item.name,
        artists: item.artists.into_iter().map(|a| a.name).collect(),
        artist_id,
        year: item.year,
        cover_url,
        album_type: album_type_label(item.album_type),
    }
}

fn convert_artist(item: ArtistItem) -> ArtistSummary {
    ArtistSummary {
        id: item.id,
        name: item.name,
        avatar_url: best_thumbnail(&item.avatar),
        subscriber_count: item.subscriber_count,
    }
}

fn convert_playlist(item: MusicPlaylistItem) -> PlaylistSummary {
    PlaylistSummary {
        id: item.id,
        name: item.name,
        author: item.channel.map(|c| c.name),
        track_count: item.track_count,
        thumbnail_url: best_thumbnail(&item.thumbnail),
    }
}

/// Continuation pages fetched per category search (first page + N-1).
const SEARCH_PAGES: usize = 3;

impl YtmClient {
    /// Creates a new `YtmClient` with botguard disabled and temp storage.
    pub fn new() -> Result<Self, String> {
        Self::with_storage_dir(env::temp_dir().join("lunar-light-music-rp"))
    }

    /// Creates a new `YtmClient` storing cache/reports under `storage_dir`.
    pub fn with_storage_dir(storage_dir: std::path::PathBuf) -> Result<Self, String> {
        let _ = std::fs::create_dir_all(&storage_dir);
        let rp = RustyPipe::builder()
            .no_botguard()
            .storage_dir(&storage_dir)
            .build()
            .map_err(|e| format!("Failed to build RustyPipe client: {}", e))?;
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(6))
            .user_agent("LunarLightMusic/0.1 (unofficial desktop client)")
            .build()
            .map_err(|e| format!("Failed to build HTTP client: {}", e))?;
        Ok(Self {
            rp,
            http,
            visitor: Default::default(),
        })
    }

    /// Returns a cloned handle to the underlying `RustyPipe` client so callers
    /// can share a single storage directory and HTTP/cipher state.
    pub fn rustypipe(&self) -> RustyPipe {
        self.rp.clone()
    }

    /// Searches YouTube Music tracks for the given query string.
    pub async fn search_tracks(&self, query: &str) -> Result<Vec<Track>, String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(Vec::new());
        }

        let res = self
            .query()
            .music_search_tracks(trimmed)
            .await
            .map_err(|e| format!("YouTube Music search failed: {}", e))?;

        Ok(res.items.items.into_iter().map(convert_track).collect())
    }

    /// Search suggestions for the query box: plain terms plus rich
    /// artist/track entries.
    pub async fn search_suggestions(
        &self,
        query: &str,
    ) -> Result<(Vec<String>, Vec<SearchResultItem>), String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let res = self
            .query()
            .music_search_suggestion(trimmed)
            .await
            .map_err(|e| format!("YouTube Music suggestion failed: {}", e))?;
        let items = res
            .items
            .into_iter()
            .filter_map(|mi| match mi {
                MusicItem::Track(t) => Some(SearchResultItem::Track(convert_track(t))),
                MusicItem::Artist(a) => Some(SearchResultItem::Artist(convert_artist(a))),
                _ => None,
            })
            .collect();
        Ok((res.terms, items))
    }

    /// Fetches the Home explore feed (Quick Picks, New Albums, Top Artists, Trending Tracks).
    pub async fn fetch_home_feed(&self) -> Result<HomeFeed, String> {
        let q_charts = self.query();
        let q_albums = self.query();
        let q_videos = self.query();
        let (charts_res, albums_res, videos_res) = tokio::join!(
            q_charts.music_charts(None),
            q_albums.music_new_albums(),
            q_videos.music_new_videos(),
        );

        let mut feed = HomeFeed::default();
        let mut any_ok = false;

        if let Ok(charts) = charts_res {
            any_ok = true;
            for t in charts.top_tracks {
                feed.quick_picks.push(convert_track(t));
            }
            for t in charts.trending_tracks {
                feed.trending_tracks.push(convert_track(t));
            }
            feed.top_artists = charts
                .artists
                .into_iter()
                .take(12)
                .map(convert_artist)
                .collect();
            feed.chart_playlists = charts
                .playlists
                .into_iter()
                .take(12)
                .map(convert_playlist)
                .collect();
        }

        if let Ok(albums) = albums_res {
            any_ok = true;
            feed.new_albums = albums.into_iter().take(16).map(convert_album).collect();
        }

        if let Ok(videos) = videos_res {
            any_ok = true;
            let mut seen: HashSet<String> = feed.quick_picks.iter().map(|t| t.id.clone()).collect();
            for v in videos {
                let tr = convert_track(v);
                if seen.insert(tr.id.clone()) && feed.quick_picks.len() < 12 {
                    feed.quick_picks.push(tr.clone());
                }
                if feed.trending_tracks.len() < 20 {
                    feed.trending_tracks.push(tr);
                }
            }
        }

        feed.quick_picks.truncate(12);

        if feed.quick_picks.is_empty() {
            if let Ok(res) = self.query().music_search_tracks("top hits").await {
                let mut seen: HashSet<String> =
                    feed.quick_picks.iter().map(|t| t.id.clone()).collect();
                for t in res.items.items.into_iter().take(12) {
                    let tr = convert_track(t);
                    if seen.insert(tr.id.clone()) {
                        feed.quick_picks.push(tr);
                    }
                }
                if !feed.quick_picks.is_empty() {
                    any_ok = true;
                }
            }
        }

        if !any_ok {
            return Err(
                "ホームフィードの取得に失敗しました（ネットワーク接続を確認してください）"
                    .to_string(),
            );
        }
        Ok(feed)
    }

    /// Fetches full artist detail page data.
    pub async fn fetch_artist_detail(&self, artist_id: &str) -> Result<ArtistDetail, String> {
        let a = self
            .query()
            .music_artist(artist_id, false)
            .await
            .map_err(|e| format!("Failed to load artist {}: {}", artist_id, e))?;
        Ok(ArtistDetail {
            id: a.id,
            name: a.name,
            header_image_url: best_thumbnail(&a.header_image),
            description: a.description,
            subscriber_count: a.subscriber_count,
            tracks: a.tracks.into_iter().map(convert_track).collect(),
            albums: a.albums.into_iter().map(convert_album).collect(),
            playlists: a.playlists.into_iter().map(convert_playlist).collect(),
            similar_artists: a.similar_artists.into_iter().map(convert_artist).collect(),
        })
    }

    /// Fetches full album detail page data.
    pub async fn fetch_album_detail(&self, album_id: &str) -> Result<AlbumDetail, String> {
        let a = match self.query().music_album(album_id).await {
            Ok(a) => a,
            Err(e) => {
                return self
                    .fetch_album_page(album_id)
                    .await
                    .map_err(|_| format!("Failed to load album {}: {}", album_id, e));
            }
        };
        let cover_url = best_thumbnail(&a.cover);
        let artist_id = a
            .artist_id
            .or_else(|| a.artists.iter().find_map(|ar| ar.id.clone()));
        let album_name = a.name.clone();
        let album_id_val = a.id.clone();
        let mut tracks: Vec<Track> = a.tracks.into_iter().map(convert_track).collect();
        for t in &mut tracks {
            if t.thumbnail_url.is_none() {
                t.thumbnail_url = cover_url.clone();
            }
            if t.album.is_none() {
                t.album = Some(album_name.clone());
            }
            if t.album_id.is_none() {
                t.album_id = Some(album_id_val.clone());
            }
        }
        Ok(AlbumDetail {
            id: a.id,
            name: a.name,
            artists: a.artists.into_iter().map(|ar| ar.name).collect(),
            artist_id,
            year: a.year,
            cover_url,
            description: a.description.map(|r| r.to_plaintext()),
            album_type: album_type_label(a.album_type),
            tracks,
        })
    }

    /// Fetches full playlist detail page data.
    pub async fn fetch_playlist_detail(&self, playlist_id: &str) -> Result<PlaylistDetail, String> {
        let p = self
            .query()
            .music_playlist(cookies::bare_playlist_id(playlist_id))
            .await
            .map_err(|e| format!("Failed to load playlist {}: {}", playlist_id, e))?;
        Ok(PlaylistDetail {
            id: p.id,
            name: p.name,
            author: p.channel.map(|c| c.name),
            description: p.description.map(|r| r.to_plaintext()),
            track_count: p.track_count,
            thumbnail_url: best_thumbnail(&p.thumbnail),
            tracks: p.tracks.items.into_iter().map(convert_track).collect(),
        })
    }

    /// Resolves an artist's profile avatar URL (never falls back to a track cover
    /// or an unrelated search result).
    pub async fn resolve_artist_avatar(
        &self,
        artist_name: &str,
        artist_id: Option<&str>,
    ) -> Option<(Option<String>, String)> {
        let trimmed_id = artist_id.map(str::trim).filter(|s| !s.is_empty());
        let norm_name = artist_name.trim().to_lowercase();

        if let Some(id) = trimmed_id {
            // Prefer exact artist_id match in search results to get a square avatar
            // rather than a wide header banner, without ever matching a different artist.
            if !norm_name.is_empty() {
                if let Ok(res) = self.query().music_search_artists(artist_name).await {
                    if let Some(a) = res.items.items.iter().find(|a| a.id == id) {
                        if let Some(url) = best_thumbnail(&a.avatar) {
                            return Some((Some(a.id.clone()), url));
                        }
                    }
                }
            }
            // Fall back to direct artist lookup by channel ID.
            if let Ok(detail) = self.query().music_artist(id, false).await {
                if let Some(url) = best_thumbnail(&detail.header_image) {
                    return Some((Some(detail.id), url));
                }
            }
            return None;
        }

        if norm_name.is_empty() {
            return None;
        }
        // Without an artist_id, require an exact normalized name match (never `items.first()`).
        if let Ok(res) = self.query().music_search_artists(artist_name).await {
            if let Some(a) = res
                .items
                .items
                .iter()
                .find(|a| a.name.trim().to_lowercase() == norm_name)
            {
                if let Some(url) = best_thumbnail(&a.avatar) {
                    return Some((Some(a.id.clone()), url));
                }
            }
        }
        None
    }

    /// Fetches synced lyrics from LRCLIB, falling back to YouTube Music plain lyrics.
    /// Timed lyrics from YouTube Music and KuGou are tried too, and plain text is
    /// settled for only when none of them has times.
    pub async fn fetch_lyrics(
        &self,
        video_id: &str,
        title: &str,
        artist: &str,
        duration_secs: Option<u64>,
    ) -> Result<LyricsData, String> {
        let mut data = LyricsData::default();
        let mut ytm_lyrics_id = None;

        // 1. Try LRCLIB exact match
        let mut params = vec![("track_name", title.to_string())];
        if !artist.trim().is_empty() {
            params.push(("artist_name", artist.to_string()));
        }
        if let Some(d) = duration_secs.filter(|&d| d > 0) {
            params.push(("duration", d.to_string()));
        }

        if let Ok(resp) = self
            .http
            .get("https://lrclib.net/api/get")
            .query(&params)
            .send()
            .await
        {
            if resp.status().is_success() {
                if let Ok(lrc) = resp.json::<lyrics::LrcLibSong>().await {
                    Self::apply_lrclib(&mut data, lrc);
                }
            }
        }

        // 2. YouTube Music's own timed lyrics, which are for this very video
        if data.synced.is_empty() {
            ytm_lyrics_id = self.ytm_lyrics_id(video_id).await;
            if let Some(ref id) = ytm_lyrics_id {
                if let Some(lines) = lyrics::fetch_ytm_timed(&self.http, id).await {
                    data.synced = lines;
                    data.source = Some("YouTube Music".to_string());
                }
            }
        }

        // 3. If exact match returned nothing, try LRCLIB search
        if data.synced.is_empty() && !title.trim().is_empty() {
            let search_q = if artist.trim().is_empty() {
                title.to_string()
            } else {
                format!("{} {}", title, artist)
            };
            if let Ok(resp) = self
                .http
                .get("https://lrclib.net/api/search")
                .query(&[("q", search_q)])
                .send()
                .await
            {
                if resp.status().is_success() {
                    if let Ok(list) = resp.json::<Vec<lyrics::LrcLibSong>>().await {
                        if let Some(best) = list
                            .into_iter()
                            .find(|r| r.synced_lyrics.as_ref().is_some_and(|s| !s.is_empty()))
                        {
                            Self::apply_lrclib(&mut data, best);
                        }
                    }
                }
            }
        }

        // 4. KuGou, checked against the track's length
        if data.synced.is_empty() && !title.trim().is_empty() {
            if let Some(d) = duration_secs.filter(|&d| d > 0) {
                if let Some(lines) = lyrics::fetch_kugou(&self.http, title, artist, d).await {
                    data.synced = lines;
                    data.source = Some("KuGou".to_string());
                }
            }
        }

        // 5. A cover or a video title: the original, by the song's own name
        if data.synced.is_empty() {
            if let Some(d) = duration_secs.filter(|&d| d > 0) {
                if let Some(song) = lyrics::fetch_by_song_name(&self.http, title, artist, d).await {
                    if data.plain.is_empty() || song.synced_lyrics.is_some() {
                        Self::apply_lrclib(&mut data, song);
                    }
                }
                let name = song_name::song_names(title, artist).into_iter().next();
                if let Some(name) = name.filter(|n| data.synced.is_empty() && n != title) {
                    if let Some(lines) = lyrics::fetch_kugou(&self.http, &name, "", d).await {
                        data.synced = lines;
                        data.source = Some("KuGou".to_string());
                    }
                }
            }
        }

        // 6. Fallback to YouTube Music plain lyrics if needed
        if data.synced.is_empty() && data.plain.is_empty() {
            if let Some(lyrics_id) = ytm_lyrics_id {
                if let Ok(ytm_lyrics) = self.query().music_lyrics(lyrics_id).await {
                    let lines: Vec<String> = ytm_lyrics
                        .body
                        .lines()
                        .map(|l| l.trim().to_string())
                        .filter(|l| !l.is_empty())
                        .collect();
                    if !lines.is_empty() {
                        data.plain = lines;
                        data.source = Some("YouTube Music".to_string());
                    }
                }
            }
        }

        Ok(data)
    }

    /// LRCLIB entries for what the user typed, or for the song's own name when that is
    /// empty. Returns the text searched for and the entries with their lyrics.
    pub async fn search_lyrics(
        &self,
        query: &str,
        title: &str,
        artist: &str,
    ) -> (String, Result<Vec<LyricsMatch>, String>) {
        let query = match query.trim() {
            "" => song_name::song_names(title, artist)
                .into_iter()
                .next()
                .unwrap_or_else(|| title.trim().to_string()),
            typed => typed.to_string(),
        };
        if query.is_empty() {
            return (query, Ok(Vec::new()));
        }
        let found = lyrics::search_lrclib(&self.http, "q", &query).await;
        let matches = found.map(|songs| {
            songs
                .into_iter()
                .filter_map(|song| {
                    let mut data = LyricsData::default();
                    let (title, artist) = (song.track_name.clone(), song.artist_name.clone());
                    let duration_secs = song.duration.unwrap_or(0.0);
                    Self::apply_lrclib(&mut data, song);
                    (!data.synced.is_empty() || !data.plain.is_empty()).then_some(LyricsMatch {
                        title,
                        artist,
                        duration_secs,
                        data,
                    })
                })
                .collect()
        });
        (query, matches)
    }

    async fn ytm_lyrics_id(&self, video_id: &str) -> Option<String> {
        let details = self.query().music_details(video_id).await.ok()?;
        details.lyrics_id
    }

    fn apply_lrclib(data: &mut LyricsData, lrc: lyrics::LrcLibSong) {
        if let Some(synced_raw) = lrc.synced_lyrics {
            let parsed = parse_lrc(&synced_raw);
            if !parsed.is_empty() {
                data.synced = parsed;
                data.source = Some("LRCLIB".to_string());
            }
        }
        if let Some(plain_raw) = lrc.plain_lyrics {
            let lines: Vec<String> = plain_raw
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
            if !lines.is_empty() {
                data.plain = lines;
                if data.source.is_none() {
                    data.source = Some("LRCLIB".to_string());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_bundled_tool_falls_back_to_path_when_not_bundled() {
        assert_eq!(resolve_bundled_tool("yt-dlp"), PathBuf::from("yt-dlp"));
    }

    #[cfg(unix)]
    #[test]
    fn output_with_timeout_captures_fast_command() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "printf hello; printf err >&2"]);
        let out = output_with_timeout(&mut cmd, Duration::from_secs(5)).unwrap();
        assert!(out.status.success());
        assert_eq!(out.stdout, b"hello");
        assert_eq!(out.stderr, b"err");
    }

    #[cfg(unix)]
    #[test]
    fn output_with_timeout_kills_hung_command() {
        let mut cmd = Command::new("sleep");
        cmd.arg("30");
        let started = Instant::now();
        let err = output_with_timeout(&mut cmd, Duration::from_millis(150)).unwrap_err();
        assert!(err.contains("timed out"), "unexpected error: {err}");
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    /// Needs the network: `cargo test -p llm-ytm live_cover -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_cover_lyrics() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let ytm = YtmClient::new().unwrap();
            for (title, artist, secs) in [
                ("プロポーズ/ なとり cover 9Lana", "9Lana", 180),
                ("モニタリング 歌ってみた --- Aokiro!", "Aokiro!", 178),
                ("ナンセンス文学 Cover/藪坂", "藪坂-Yabusaka", 212),
            ] {
                let found = lyrics::fetch_by_song_name(&ytm.http, title, artist, secs)
                    .await
                    .unwrap();
                println!(
                    "{title} -> {} / {} times: {}",
                    found.track_name,
                    found.artist_name,
                    found.synced_lyrics.is_some()
                );
            }
            let (query, found) = ytm
                .search_lyrics("", "気まぐれロマンティック Cover/藪坂", "藪坂-Yabusaka")
                .await;
            println!("{query}: {}", found.unwrap().len());
        });
    }

    /// Needs the network: `cargo test -p llm-ytm live_lyrics -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn live_lyrics_sources() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let ytm = YtmClient::new().unwrap();
            let id = ytm.ytm_lyrics_id("LgSLygQdHS4").await.unwrap();
            let timed = lyrics::fetch_ytm_timed(&ytm.http, &id).await.unwrap();
            println!("ytm {:?}", &timed[..3]);
            let kugou = lyrics::fetch_kugou(&ytm.http, "夜に駆ける", "YOASOBI", 261)
                .await
                .unwrap();
            println!("kugou {:?}", &kugou[..3]);
            // LRCLIB may answer first; what matters is that the chain ends with times.
            let all = ytm
                .fetch_lyrics("LgSLygQdHS4", "Lemon", "米津玄師", Some(256))
                .await
                .unwrap();
            println!("chain {:?} {}", all.source, all.synced.len());
            assert!(!all.synced.is_empty());
        });
    }
}
