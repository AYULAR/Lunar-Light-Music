pub mod cookies;
pub mod download;
pub mod sponsorblock;

use std::collections::{HashMap, HashSet};
use std::env;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use llm_core::{
    parse_lrc, AlbumDetail, AlbumSummary, ArtistDetail, ArtistSummary, AudioSourceResolver,
    HomeFeed, LyricsData, PlaylistDetail, PlaylistSummary, ResolvedAudioStream, SearchFilter,
    SearchGroups, SearchResultItem, SearchResults, Track,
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
    duration: Option<f64>,
    filesize: Option<u64>,
    filesize_approx: Option<u64>,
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

impl AudioSourceResolver for YtDlpResolver {
    fn resolve(&self, video_id: &str, prefer_aac: bool) -> Result<ResolvedAudioStream, String> {
        let format_sel = if prefer_aac {
            "bestaudio[acodec^=mp4a][protocol=https]/bestaudio[ext=m4a][protocol=https]/bestaudio[protocol=https]/bestaudio"
        } else {
            "bestaudio[acodec=opus][protocol=https]/bestaudio[acodec=opus]/bestaudio[protocol=https]/bestaudio"
        };
        let watch_url = format!("https://music.youtube.com/watch?v={}", video_id);
        let cookie_path = self.current_cookie_path();

        let run_ytdlp = |with_cookies: bool| {
            let mut cmd = Command::new(resolve_bundled_tool("yt-dlp"));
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

        let mut output = match run_ytdlp(true) {
            Ok(o) => o,
            Err(e) => {
                // Timed out / failed to spawn with cookies: retry unauthenticated.
                if cookie_path.as_ref().is_some_and(|p| p.exists()) {
                    match run_ytdlp(false) {
                        Ok(o) => o,
                        Err(_) => return Err(format!("Failed to execute yt-dlp: {}", e)),
                    }
                } else {
                    return Err(format!("Failed to execute yt-dlp: {}", e));
                }
            }
        };
        if !output.status.success() && cookie_path.as_ref().is_some_and(|p| p.exists()) {
            // Fallback to unauthenticated yt-dlp if cookie-backed resolution fails
            if let Ok(fallback) = run_ytdlp(false) {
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

/// YouTube Music metadata & search client backed by `rustypipe`.
#[derive(Clone)]
pub struct YtmClient {
    rp: RustyPipe,
    http: reqwest::Client,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrcLibResponse {
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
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

fn convert_music_item(item: MusicItem) -> Option<SearchResultItem> {
    match item {
        MusicItem::Track(t) => Some(SearchResultItem::Track(convert_track(t))),
        MusicItem::Album(a) => Some(SearchResultItem::Album(convert_album(a))),
        MusicItem::Artist(a) => Some(SearchResultItem::Artist(convert_artist(a))),
        MusicItem::Playlist(p) => Some(SearchResultItem::Playlist(convert_playlist(p))),
        MusicItem::User(_) => None,
    }
}

/// Continuation pages fetched per category search (first page + N-1).
const SEARCH_PAGES: usize = 3;

/// Minimum score for a track to be promoted to the top card.
const PROMOTE_MIN_SCORE: u32 = 3;

fn normalize_match(s: &str) -> String {
    s.to_lowercase().split_whitespace().collect::<String>()
}

/// Scores how well a track matches the query, mirroring the predecessor's
/// promoteExactMatch: exact title +3, prefix +2, substring +1, plus +1 when
/// the leading query word equals an artist segment.
fn track_match_score(query: &str, title: &str, artists: &[String]) -> u32 {
    let tokens: Vec<&str> = query.split_whitespace().collect();
    let mut interps: Vec<(String, String)> = vec![(normalize_match(query), String::new())];
    if tokens.len() >= 2 {
        interps.push((
            normalize_match(&tokens[1..].join(" ")),
            normalize_match(tokens[0]),
        ));
    }
    let t = normalize_match(title);
    let mut best = 0u32;
    for (tp, ap) in &interps {
        if tp.is_empty() {
            continue;
        }
        let mut s = 0u32;
        if t == *tp {
            s += 3;
        } else if t.starts_with(tp.as_str()) {
            s += 2;
        } else if t.contains(tp.as_str()) {
            s += 1;
        }
        if !ap.is_empty() && artists.iter().any(|a| &normalize_match(a) == ap) {
            s += 1;
        }
        if s > best {
            best = s;
        }
    }
    best
}

/// Promotes the best-matching track to the top card, removing it from `items`.
fn promote_best_in_flat(
    query: &str,
    items: &mut Vec<SearchResultItem>,
) -> Option<SearchResultItem> {
    let mut best: Option<(u32, usize)> = None;
    for (i, item) in items.iter().enumerate() {
        if let SearchResultItem::Track(t) = item {
            let s = track_match_score(query, &t.title, &t.artists);
            if s >= PROMOTE_MIN_SCORE && best.is_none_or(|(bs, _)| s > bs) {
                best = Some((s, i));
            }
        }
    }
    let (_, idx) = best?;
    Some(items.remove(idx))
}

/// Promotes the best-matching track across the song/video groups of a
/// composed All search to the top card.
fn promote_best_match(query: &str, groups: &mut SearchGroups) {
    let mut best: Option<(u32, bool, usize)> = None;
    for (i, t) in groups.songs.iter().enumerate() {
        let s = track_match_score(query, &t.title, &t.artists);
        if s >= PROMOTE_MIN_SCORE && best.is_none_or(|(bs, _, _)| s > bs) {
            best = Some((s, false, i));
        }
    }
    for (i, t) in groups.videos.iter().enumerate() {
        let s = track_match_score(query, &t.title, &t.artists);
        if s >= PROMOTE_MIN_SCORE && best.is_none_or(|(bs, _, _)| s > bs) {
            best = Some((s, true, i));
        }
    }
    let Some((_, is_video, idx)) = best else {
        return;
    };
    let track = if is_video {
        groups.videos.remove(idx)
    } else {
        groups.songs.remove(idx)
    };
    groups.top_result = Some(SearchResultItem::Track(track));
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
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(6))
            .user_agent("LunarLightMusic/0.1 (unofficial desktop client)")
            .build()
            .map_err(|e| format!("Failed to build HTTP client: {}", e))?;
        Ok(Self { rp, http })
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

        Ok(res.items.items.into_iter().map(convert_track).collect())
    }

    /// Searches YouTube Music with a category filter (`All`, `Tracks`, `Videos`, `Albums`, `Artists`, `Playlists`).
    /// Fetches up to `max_pages` pages of a track/video search, deduplicating by id.
    async fn search_tracks_paged(
        &self,
        query: &str,
        videos: bool,
        max_pages: usize,
    ) -> Result<Vec<Track>, String> {
        let q = self.rp.query();
        let mut res = if videos {
            q.music_search_videos(query).await
        } else {
            q.music_search_tracks(query).await
        }
        .map_err(|e| format!("YouTube Music search failed: {}", e))?;
        let mut out: Vec<Track> = Vec::new();
        for t in res.items.items.drain(..) {
            if !out.iter().any(|x| x.id == t.id) {
                out.push(convert_track(t));
            }
        }
        let mut ctoken = res.items.ctoken.clone();
        let visitor_data = res.items.visitor_data.clone();
        let endpoint = res.items.endpoint;
        let mut page = 1;
        while page < max_pages {
            let Some(ct) = ctoken.clone() else { break };
            let more = q
                .continuation::<TrackItem, _>(&ct, endpoint, visitor_data.as_deref())
                .await
                .map_err(|e| format!("YouTube Music search failed: {}", e))?;
            for t in more.items {
                if !out.iter().any(|x| x.id == t.id) {
                    out.push(convert_track(t));
                }
            }
            ctoken = more.ctoken;
            page += 1;
        }
        Ok(out)
    }

    async fn search_albums_paged(
        &self,
        query: &str,
        max_pages: usize,
    ) -> Result<Vec<AlbumSummary>, String> {
        let q = self.rp.query();
        let mut res = q
            .music_search_albums(query)
            .await
            .map_err(|e| format!("YouTube Music search failed: {}", e))?;
        let mut out: Vec<AlbumSummary> = Vec::new();
        for a in res.items.items.drain(..) {
            if !out.iter().any(|x| x.id == a.id) {
                out.push(convert_album(a));
            }
        }
        let mut ctoken = res.items.ctoken.clone();
        let visitor_data = res.items.visitor_data.clone();
        let endpoint = res.items.endpoint;
        let mut page = 1;
        while page < max_pages {
            let Some(ct) = ctoken.clone() else { break };
            let more = q
                .continuation::<AlbumItem, _>(&ct, endpoint, visitor_data.as_deref())
                .await
                .map_err(|e| format!("YouTube Music search failed: {}", e))?;
            for a in more.items {
                if !out.iter().any(|x| x.id == a.id) {
                    out.push(convert_album(a));
                }
            }
            ctoken = more.ctoken;
            page += 1;
        }
        Ok(out)
    }

    /// User/community playlists (what the YouTube Music playlist filter shows).
    async fn search_playlists_paged(
        &self,
        query: &str,
        max_pages: usize,
    ) -> Result<Vec<PlaylistSummary>, String> {
        let q = self.rp.query();
        let mut res = q
            .music_search_playlists(query, true)
            .await
            .map_err(|e| format!("YouTube Music search failed: {}", e))?;
        let mut out: Vec<PlaylistSummary> = Vec::new();
        for p in res.items.items.drain(..) {
            if !out.iter().any(|x| x.id == p.id) {
                out.push(convert_playlist(p));
            }
        }
        let mut ctoken = res.items.ctoken.clone();
        let visitor_data = res.items.visitor_data.clone();
        let endpoint = res.items.endpoint;
        let mut page = 1;
        while page < max_pages {
            let Some(ct) = ctoken.clone() else { break };
            let more = q
                .continuation::<MusicPlaylistItem, _>(&ct, endpoint, visitor_data.as_deref())
                .await
                .map_err(|e| format!("YouTube Music search failed: {}", e))?;
            for p in more.items {
                if !out.iter().any(|x| x.id == p.id) {
                    out.push(convert_playlist(p));
                }
            }
            ctoken = more.ctoken;
            page += 1;
        }
        Ok(out)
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
            .rp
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

    /// Composed "All" search: full result sets per category, fetched in
    /// parallel. The YouTube Music main search page only returns small
    /// shelf previews, so the All view is built from category searches.
    /// The best title match is promoted to the top card.
    pub async fn search_all_groups(&self, query: &str) -> Result<SearchGroups, String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(SearchGroups::default());
        }
        let songs_f = self.search_tracks_paged(trimmed, false, SEARCH_PAGES);
        let videos_f = self.search_tracks_paged(trimmed, true, 2);
        let albums_f = self.search_albums_paged(trimmed, 2);
        let artists_f = async {
            self.rp
                .query()
                .music_search_artists(trimmed)
                .await
                .map(|r| r.items.items.into_iter().map(convert_artist).collect())
                .map_err(|e| format!("YouTube Music search failed: {}", e))
        };
        let playlists_f = self.search_playlists_paged(trimmed, 2);
        let (songs, videos, albums, artists, playlists) =
            tokio::join!(songs_f, videos_f, albums_f, artists_f, playlists_f);
        // A failing category only loses its own group, not the whole page.
        let mut groups = SearchGroups {
            top_result: None,
            songs: songs.unwrap_or_default(),
            videos: videos.unwrap_or_default(),
            albums: albums.unwrap_or_default(),
            artists: artists.unwrap_or_default(),
            playlists: playlists.unwrap_or_default(),
        };
        promote_best_match(trimmed, &mut groups);
        Ok(groups)
    }

    pub async fn search_filtered(
        &self,
        query: &str,
        filter: SearchFilter,
    ) -> Result<SearchResults, String> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Ok(SearchResults {
                filter,
                top_result: None,
                items: Vec::new(),
            });
        }

        let q = self.rp.query();
        match filter {
            SearchFilter::All => {
                let res = q
                    .music_search_main(trimmed)
                    .await
                    .map_err(|e| format!("YouTube Music search failed: {}", e))?;
                let mut converted: Vec<SearchResultItem> = res
                    .items
                    .items
                    .into_iter()
                    .filter_map(convert_music_item)
                    .collect();
                let top_result = if !converted.is_empty() {
                    Some(converted.remove(0))
                } else {
                    None
                };
                Ok(SearchResults {
                    filter,
                    top_result,
                    items: converted,
                })
            }
            SearchFilter::Tracks => {
                let tracks = self
                    .search_tracks_paged(trimmed, false, SEARCH_PAGES)
                    .await?;
                let mut items: Vec<SearchResultItem> =
                    tracks.into_iter().map(SearchResultItem::Track).collect();
                let top_result = promote_best_in_flat(trimmed, &mut items);
                Ok(SearchResults {
                    filter,
                    top_result,
                    items,
                })
            }
            SearchFilter::Videos => {
                let videos = self.search_tracks_paged(trimmed, true, 2).await?;
                let mut items: Vec<SearchResultItem> =
                    videos.into_iter().map(SearchResultItem::Track).collect();
                let top_result = promote_best_in_flat(trimmed, &mut items);
                Ok(SearchResults {
                    filter,
                    top_result,
                    items,
                })
            }
            SearchFilter::Albums => {
                let albums = self.search_albums_paged(trimmed, 2).await?;
                Ok(SearchResults {
                    filter,
                    top_result: None,
                    items: albums.into_iter().map(SearchResultItem::Album).collect(),
                })
            }
            SearchFilter::Artists => {
                let res = q
                    .music_search_artists(trimmed)
                    .await
                    .map_err(|e| format!("YouTube Music search failed: {}", e))?;
                Ok(SearchResults {
                    filter,
                    top_result: None,
                    items: res
                        .items
                        .items
                        .into_iter()
                        .map(|a| SearchResultItem::Artist(convert_artist(a)))
                        .collect(),
                })
            }
            SearchFilter::Playlists => {
                let playlists = self.search_playlists_paged(trimmed, 2).await?;
                Ok(SearchResults {
                    filter,
                    top_result: None,
                    items: playlists
                        .into_iter()
                        .map(SearchResultItem::Playlist)
                        .collect(),
                })
            }
        }
    }

    /// Fetches the Home explore feed (Quick Picks, New Albums, Top Artists, Trending Tracks).
    pub async fn fetch_home_feed(&self) -> Result<HomeFeed, String> {
        let q_charts = self.rp.query();
        let q_albums = self.rp.query();
        let q_videos = self.rp.query();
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
            if let Ok(res) = self.rp.query().music_search_tracks("top hits").await {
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
            .rp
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
        let a = self
            .rp
            .query()
            .music_album(album_id)
            .await
            .map_err(|e| format!("Failed to load album {}: {}", album_id, e))?;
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
            .rp
            .query()
            .music_playlist(playlist_id)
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
                if let Ok(res) = self.rp.query().music_search_artists(artist_name).await {
                    if let Some(a) = res.items.items.iter().find(|a| a.id == id) {
                        if let Some(url) = best_thumbnail(&a.avatar) {
                            return Some((Some(a.id.clone()), url));
                        }
                    }
                }
            }
            // Fall back to direct artist lookup by channel ID.
            if let Ok(detail) = self.rp.query().music_artist(id, false).await {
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
        if let Ok(res) = self.rp.query().music_search_artists(artist_name).await {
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
    pub async fn fetch_lyrics(
        &self,
        video_id: &str,
        title: &str,
        artist: &str,
        duration_secs: Option<u64>,
    ) -> Result<LyricsData, String> {
        let mut data = LyricsData::default();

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
                if let Ok(lrc) = resp.json::<LrcLibResponse>().await {
                    Self::apply_lrclib(&mut data, lrc);
                }
            }
        }

        // 2. If exact match returned nothing, try LRCLIB search
        if data.synced.is_empty() && data.plain.is_empty() && !title.trim().is_empty() {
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
                    if let Ok(list) = resp.json::<Vec<LrcLibResponse>>().await {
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

        // 3. Fallback to YouTube Music plain lyrics if needed
        if data.synced.is_empty() && data.plain.is_empty() {
            if let Ok(details) = self.rp.query().music_details(video_id).await {
                if let Some(lyrics_id) = details.lyrics_id {
                    if let Ok(ytm_lyrics) = self.rp.query().music_lyrics(lyrics_id).await {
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
        }

        Ok(data)
    }

    fn apply_lrclib(data: &mut LyricsData, lrc: LrcLibResponse) {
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
}

#[cfg(test)]
mod search_promote_tests {
    use super::*;

    fn track(id: &str, title: &str, artists: &[&str]) -> Track {
        Track {
            id: id.to_string(),
            title: title.to_string(),
            artists: artists.iter().map(|s| s.to_string()).collect(),
            artist_id: None,
            album: None,
            album_id: None,
            duration_secs: None,
            thumbnail_url: None,
        }
    }

    #[test]
    fn promotes_exact_title_with_artist_to_top() {
        let mut groups = SearchGroups {
            songs: vec![
                track("a", "Some Other Song", &["Yorushika"]),
                track("b", "Matasaburo", &["Yorushika"]),
            ],
            ..Default::default()
        };
        promote_best_match("yorushika matasaburo", &mut groups);
        match &groups.top_result {
            Some(SearchResultItem::Track(t)) => assert_eq!(t.id, "b"),
            other => panic!("expected promoted track, got {other:?}"),
        }
        assert_eq!(groups.songs.len(), 1);
        assert_eq!(groups.songs[0].id, "a");
    }

    #[test]
    fn promotes_exact_video_over_nonmatching_song() {
        let mut groups = SearchGroups {
            songs: vec![track("a", "Live at Somewhere", &["Yorushika"])],
            videos: vec![track("v", "Matasaburo", &["Yorushika"])],
            ..Default::default()
        };
        promote_best_match("matasaburo", &mut groups);
        match &groups.top_result {
            Some(SearchResultItem::Track(t)) => assert_eq!(t.id, "v"),
            other => panic!("expected promoted video, got {other:?}"),
        }
        assert!(groups.videos.is_empty());
    }

    #[test]
    fn prefix_only_match_does_not_promote() {
        let mut groups = SearchGroups {
            videos: vec![track("v", "Matasaburo Live", &["Yorushika"])],
            ..Default::default()
        };
        promote_best_match("matasaburo", &mut groups);
        assert!(groups.top_result.is_none());
        assert_eq!(groups.videos.len(), 1);
    }

    #[test]
    fn no_promotion_below_threshold() {
        let mut groups = SearchGroups {
            songs: vec![track("a", "Yesterday Medley Mix", &["Someone"])],
            ..Default::default()
        };
        promote_best_match("yorushika matasaburo", &mut groups);
        assert!(groups.top_result.is_none());
        assert_eq!(groups.songs.len(), 1);
    }

    #[test]
    fn flat_promote_removes_item() {
        let mut items = vec![
            SearchResultItem::Track(track("a", "Alpha", &["X"])),
            SearchResultItem::Track(track("b", "Beta", &["X"])),
        ];
        let top = promote_best_in_flat("beta", &mut items);
        match top {
            Some(SearchResultItem::Track(t)) => assert_eq!(t.id, "b"),
            other => panic!("expected promoted track, got {other:?}"),
        }
        assert_eq!(items.len(), 1);
        assert_eq!(
            items[0],
            SearchResultItem::Track(track("a", "Alpha", &["X"]))
        );
    }
}
