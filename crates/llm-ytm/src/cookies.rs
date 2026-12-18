use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use llm_core::{LibraryData, PlaylistSummary, Track};
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use tokio::runtime::Handle;

const YTM_ORIGIN: &str = "https://music.youtube.com";
const WEB_REMIX_CLIENT_VERSION: &str = "1.20260101.01.00";
const BROWSER_USER_AGENT: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";

const TRACKED_AUTH_KEYS: &[&str] = &[
    "SAPISID",
    "__Secure-1PAPISID",
    "__Secure-3PAPISID",
    "SID",
    "HSID",
    "SSID",
    "APISID",
    "__Secure-1PSID",
    "__Secure-3PSID",
    "__Secure-1PSIDTS",
    "__Secure-3PSIDTS",
    "LOGIN_INFO",
];

/// Managed cookie file path (`~/.config/lunar-light-music/cookies.txt`).
pub fn default_cookie_path() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("lunar-light-music")
        .join("cookies.txt")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetscapeCookie {
    pub domain: String,
    pub http_only: bool,
    pub path: String,
    pub secure: bool,
    pub expires: u64,
    pub name: String,
    pub value: String,
}

/// Masked cookie diagnostics (never contains actual cookie values).
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CookieDiagnostic {
    pub total_youtube_cookies: usize,
    pub http_only_count: usize,
    pub present_keys: Vec<String>,
    pub missing_keys: Vec<String>,
    pub has_sapisid: bool,
    pub has_secure_psid: bool,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AccountInfo {
    pub signed_in: bool,
    pub account_name: Option<String>,
    pub channel_handle: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CookieJar {
    pub cookies: Vec<NetscapeCookie>,
}

fn domain_priority(domain: &str) -> u8 {
    let d = domain.trim().to_ascii_lowercase();
    if d == "music.youtube.com" {
        3
    } else if d == "www.youtube.com" {
        2
    } else if d == "youtube.com" || d == ".youtube.com" {
        1
    } else {
        0
    }
}

impl CookieJar {
    pub fn parse_netscape(content: &str) -> Self {
        let mut cookies = Vec::new();
        for raw_line in content.lines() {
            let trimmed = raw_line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let (http_only, line) = if trimmed.len() >= 10
                && trimmed[..10].eq_ignore_ascii_case("#HttpOnly_")
            {
                (true, &trimmed[10..])
            } else if trimmed.starts_with('#') {
                continue;
            } else {
                (false, trimmed)
            };

            let cols: Vec<&str> = line.split('\t').collect();
            if cols.len() < 7 {
                continue;
            }
            let domain = cols[0].trim().to_string();
            let path = cols[2].trim().to_string();
            let secure = cols[3].trim().eq_ignore_ascii_case("TRUE");
            let expires = cols[4].trim().parse::<u64>().unwrap_or(0);
            let name = cols[5].trim().to_string();
            let value = cols[6].trim().to_string();
            if !domain.is_empty() && !name.is_empty() {
                cookies.push(NetscapeCookie {
                    domain,
                    http_only,
                    path,
                    secure,
                    expires,
                    name,
                    value,
                });
            }
        }
        Self { cookies }
    }

    /// Parses a raw `Cookie:` header string (`name=val; name2=val2`) into `.youtube.com` cookies.
    pub fn parse_header(raw: &str) -> Self {
        let trimmed = raw.trim();
        let body = trimmed
            .strip_prefix("Cookie:")
            .or_else(|| trimmed.strip_prefix("cookie:"))
            .unwrap_or(trimmed);
        let mut cookies = Vec::new();
        for part in body.split(';') {
            let p = part.trim();
            if p.is_empty() {
                continue;
            }
            let Some((name, val)) = p.split_once('=') else {
                continue;
            };
            let name = name.trim();
            let value = val.trim();
            if name.is_empty() {
                continue;
            }
            let secure = name.starts_with("__Secure-") || name.starts_with("__Host-");
            cookies.push(NetscapeCookie {
                domain: ".youtube.com".to_string(),
                http_only: false,
                path: "/".to_string(),
                secure,
                expires: 0,
                name: name.to_string(),
                value: value.to_string(),
            });
        }
        Self { cookies }
    }

    /// Serializes cookies back to Netscape `cookies.txt` format (preserving `#HttpOnly_`).
    pub fn to_netscape(&self) -> String {
        let mut out = String::from("# Netscape HTTP Cookie File\n");
        for c in &self.cookies {
            let prefix = if c.http_only { "#HttpOnly_" } else { "" };
            let include_subdomains = if c.domain.starts_with('.') {
                "TRUE"
            } else {
                "FALSE"
            };
            let secure = if c.secure { "TRUE" } else { "FALSE" };
            out.push_str(&format!(
                "{}{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                prefix, c.domain, include_subdomains, c.path, secure, c.expires, c.name, c.value
            ));
        }
        out
    }

    pub fn load_from_file(path: &Path) -> Result<Self, String> {
        let content =
            fs::read_to_string(path).map_err(|e| format!("Cookie ファイル読込エラー: {}", e))?;
        Ok(Self::parse_netscape(&content))
    }

    pub fn youtube_cookies(&self) -> Vec<&NetscapeCookie> {
        self.cookies
            .iter()
            .filter(|c| {
                let d = c.domain.trim_start_matches('.').to_ascii_lowercase();
                d == "youtube.com" || d.ends_with(".youtube.com")
            })
            .collect()
    }

    fn youtube_cookie_map(&self) -> HashMap<&str, (&NetscapeCookie, u8)> {
        let mut map: HashMap<&str, (&NetscapeCookie, u8)> = HashMap::new();
        for c in self.youtube_cookies() {
            if c.value.is_empty() {
                continue;
            }
            let prio = domain_priority(&c.domain);
            match map.get(c.name.as_str()) {
                Some((_, existing_prio)) if *existing_prio > prio => {}
                _ => {
                    map.insert(c.name.as_str(), (c, prio));
                }
            }
        }
        map
    }

    pub fn get_cookie_value(&self, name: &str) -> Option<&str> {
        self.youtube_cookie_map()
            .get(name)
            .map(|(c, _)| c.value.as_str())
    }

    pub fn sapisid(&self) -> Option<&str> {
        for name in ["SAPISID", "__Secure-3PAPISID", "__Secure-1PAPISID"] {
            if let Some(val) = self.get_cookie_value(name) {
                return Some(val);
            }
        }
        None
    }

    pub fn is_authenticated(&self) -> bool {
        self.sapisid().is_some()
    }

    pub fn diagnostic(&self) -> CookieDiagnostic {
        let yt = self.youtube_cookies();
        let http_only_count = yt.iter().filter(|c| c.http_only).count();
        let map = self.youtube_cookie_map();
        let mut present_keys = Vec::new();
        let mut missing_keys = Vec::new();
        for &key in TRACKED_AUTH_KEYS {
            if map.contains_key(key) {
                present_keys.push(key.to_string());
            } else {
                missing_keys.push(key.to_string());
            }
        }
        let has_sapisid = map.contains_key("SAPISID")
            || map.contains_key("__Secure-1PAPISID")
            || map.contains_key("__Secure-3PAPISID");
        let has_secure_psid =
            map.contains_key("__Secure-1PSID") || map.contains_key("__Secure-3PSID");

        CookieDiagnostic {
            total_youtube_cookies: yt.len(),
            http_only_count,
            present_keys,
            missing_keys,
            has_sapisid,
            has_secure_psid,
        }
    }

    pub fn cookie_header(&self) -> String {
        let map = self.youtube_cookie_map();
        let mut pairs: Vec<(&str, &str)> = map
            .into_iter()
            .map(|(k, (c, _))| (k, c.value.as_str()))
            .collect();
        pairs.sort_by(|a, b| a.0.cmp(b.0));
        pairs
            .into_iter()
            .map(|(k, v)| format!("{}={}", k, v))
            .collect::<Vec<_>>()
            .join("; ")
    }
}

/// Computes `SAPISIDHASH <timestamp>_<sha1(ts + " " + sapisid + " " + origin)>`.
pub fn compute_sapisidhash(sapisid: &str, origin: &str, timestamp_secs: u64) -> String {
    compute_prefixed_sapisidhash("SAPISIDHASH", sapisid, origin, timestamp_secs)
}

fn compute_prefixed_sapisidhash(
    scheme: &str,
    sapisid: &str,
    origin: &str,
    timestamp_secs: u64,
) -> String {
    let mut hasher = Sha1::new();
    let input = format!("{} {} {}", timestamp_secs, sapisid, origin);
    hasher.update(input.as_bytes());
    let hex = format!("{:x}", hasher.finalize());
    format!("{} {}_{}", scheme, timestamp_secs, hex)
}

fn set_private_permissions(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
}

/// Imports browser cookies via Python `yt_dlp.cookies.extract_cookies_from_browser`
/// (writes Netscape `cookies.txt` with `#HttpOnly_` preserved, never logging cookie values).
pub fn import_cookies_from_browser(browser: &str, dest: &Path) -> Result<CookieJar, String> {
    let browser = browser.trim().to_ascii_lowercase();
    if browser.is_empty() {
        return Err("ブラウザを選択してください".to_string());
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("設定ディレクトリ作成エラー: {}", e))?;
    }
    let py_script = r##"
import sys
from yt_dlp.cookies import extract_cookies_from_browser

browser = sys.argv[1]
dest = sys.argv[2]
jar = extract_cookies_from_browser(browser)
count = 0
with open(dest, "w", encoding="utf-8") as f:
    f.write("# Netscape HTTP Cookie File\n")
    for c in jar:
        dom = (c.domain or "").lstrip(".").lower()
        if dom != "youtube.com" and not dom.endswith(".youtube.com"):
            continue
        is_http_only = bool(c._rest.get("HttpOnly") or c._rest.get("httponly") or c.has_nonstandard_attr("HttpOnly"))
        prefix = "#HttpOnly_" if is_http_only else ""
        sub = "TRUE" if (c.domain or "").startswith(".") else "FALSE"
        sec = "TRUE" if c.secure else "FALSE"
        exp = int(c.expires or 0)
        val = c.value or ""
        f.write(f"{prefix}{c.domain}\t{sub}\t{c.path or '/'}\t{sec}\t{exp}\t{c.name}\t{val}\n")
        count += 1
if count == 0:
    sys.stderr.write("No youtube.com cookies found in browser profile\n")
    sys.exit(2)
"##;

    let output = Command::new("python3")
        .args(["-c", py_script, &browser, &dest.to_string_lossy()])
        .output()
        .map_err(|e| format!("python3 / yt_dlp 実行エラー: {}", e))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let msg = stderr
            .lines()
            .last()
            .unwrap_or("unknown error")
            .trim();
        return Err(format!("Cookie 取得失敗 ({}): {}", browser, msg));
    }
    set_private_permissions(dest);
    let jar = CookieJar::load_from_file(dest)?;
    if !jar.is_authenticated() {
        return Err(format!(
            "{} に YouTube Music のログイン Cookie (SAPISID) が見つかりません",
            browser
        ));
    }
    Ok(jar)
}

/// Imports and validates a Netscape `cookies.txt` file into `dest`.
pub fn import_cookies_from_file(src: &Path, dest: &Path) -> Result<CookieJar, String> {
    let jar = CookieJar::load_from_file(src)?;
    if !jar.is_authenticated() {
        return Err("指定ファイルに YouTube 認証 Cookie (SAPISID) が含まれていません".to_string());
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("設定ディレクトリ作成エラー: {}", e))?;
    }
    if src != dest {
        fs::copy(src, dest).map_err(|e| format!("Cookie ファイル保存エラー: {}", e))?;
    }
    set_private_permissions(dest);
    Ok(jar)
}

/// Authenticated YouTube Music InnerTube client using imported browser cookies.
#[derive(Clone)]
pub struct AuthenticatedYtmClient {
    http: reqwest::Client,
    jar: CookieJar,
}

impl AuthenticatedYtmClient {
    pub fn new(jar: CookieJar) -> Self {
        Self {
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(12))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
            jar,
        }
    }

    fn auth_headers(&self) -> Result<(String, String), String> {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut schemes = Vec::new();
        if let Some(s) = self.jar.get_cookie_value("SAPISID") {
            schemes.push(compute_prefixed_sapisidhash("SAPISIDHASH", s, YTM_ORIGIN, ts));
        }
        if let Some(s1p) = self.jar.get_cookie_value("__Secure-1PAPISID") {
            schemes.push(compute_prefixed_sapisidhash("SAPISID1PHASH", s1p, YTM_ORIGIN, ts));
        }
        if let Some(s3p) = self.jar.get_cookie_value("__Secure-3PAPISID") {
            schemes.push(compute_prefixed_sapisidhash("SAPISID3PHASH", s3p, YTM_ORIGIN, ts));
        }
        if schemes.is_empty() {
            return Err("YouTube Music Cookie (SAPISID) が未設定です".to_string());
        }
        let auth = schemes.join(" ");
        let cookie = self.jar.cookie_header();
        Ok((auth, cookie))
    }

    async fn post_innertube(&self, endpoint: &str, body: Value) -> Result<Value, String> {
        let (auth, cookie) = self.auth_headers()?;
        let url = format!(
            "https://music.youtube.com/youtubei/v1/{}?prettyPrint=false",
            endpoint
        );
        let resp = self
            .http
            .post(&url)
            .header("User-Agent", BROWSER_USER_AGENT)
            .header("Authorization", auth)
            .header("Cookie", cookie)
            .header("Origin", YTM_ORIGIN)
            .header("X-Origin", YTM_ORIGIN)
            .header("Referer", "https://music.youtube.com/")
            .header("X-Goog-AuthUser", "0")
            .header("X-YouTube-Client-Name", "67")
            .header("X-YouTube-Client-Version", WEB_REMIX_CLIENT_VERSION)
            .header("Content-Type", "application/json")
            .body(body.to_string())
            .send()
            .await
            .map_err(|e| format!("InnerTube {} 通信エラー: {}", endpoint, e))?;
        let status = resp.status();
        let bytes = resp
            .bytes()
            .await
            .map_err(|e| format!("InnerTube {} 読込エラー: {}", endpoint, e))?;
        if !status.is_success() {
            return Err(format!("InnerTube {} HTTP {}", endpoint, status));
        }
        serde_json::from_slice(&bytes)
            .map_err(|e| format!("InnerTube {} JSON エラー: {}", endpoint, e))
    }

    /// Calls InnerTube `account/account_menu` to verify active signed-in status.
    pub async fn verify_account(&self) -> Result<AccountInfo, String> {
        let json = self
            .post_innertube(
                "account/account_menu",
                json!({ "context": Self::web_remix_context() }),
            )
            .await?;
        let account_name = find_first_string_at_key(&json, "accountName");
        let channel_handle = find_first_string_at_key(&json, "channelHandle");
        let signed_in = account_name.is_some();
        Ok(AccountInfo {
            signed_in,
            account_name,
            channel_handle,
        })
    }

    fn web_remix_context() -> Value {
        json!({
            "client": {
                "clientName": "WEB_REMIX",
                "clientVersion": WEB_REMIX_CLIENT_VERSION,
                "hl": "ja",
                "gl": "JP"
            }
        })
    }

    pub async fn fetch_library(&self) -> Result<LibraryData, String> {
        let account_req = self.verify_account();
        let liked_req = self.post_innertube(
            "browse",
            json!({ "context": Self::web_remix_context(), "browseId": "FEmusic_liked_videos" }),
        );
        let playlists_req = self.post_innertube(
            "browse",
            json!({ "context": Self::web_remix_context(), "browseId": "FEmusic_liked_playlists" }),
        );
        let history_req = self.post_innertube(
            "browse",
            json!({ "context": Self::web_remix_context(), "browseId": "FEmusic_history" }),
        );

        let (account_res, liked_res, playlists_res, history_res) =
            tokio::join!(account_req, liked_req, playlists_req, history_req);

        let mut liked_songs = Vec::new();
        if let Ok(ref v) = liked_res {
            collect_tracks_from_json(v, &mut liked_songs);
        }
        let mut playlists = Vec::new();
        if let Ok(ref v) = playlists_res {
            collect_playlists_from_json(v, &mut playlists);
        }
        let mut history = Vec::new();
        if let Ok(ref v) = history_res {
            collect_tracks_from_json(v, &mut history);
        }

        if liked_res.is_err() && playlists_res.is_err() && history_res.is_err() {
            return Err(liked_res.unwrap_err());
        }

        let account_name = match account_res {
            Ok(info) if info.signed_in => info.account_name,
            _ => None,
        };

        Ok(LibraryData {
            liked_songs,
            playlists,
            history,
            account_name,
        })
    }

    pub async fn rate_track(&self, video_id: &str, like: bool) -> Result<(), String> {
        let endpoint = if like {
            "like/like"
        } else {
            "like/removelike"
        };
        let _ = self
            .post_innertube(
                endpoint,
                json!({
                    "context": Self::web_remix_context(),
                    "target": { "videoId": video_id }
                }),
            )
            .await?;
        Ok(())
    }

    pub async fn add_track_to_playlist(
        &self,
        playlist_id: &str,
        video_id: &str,
    ) -> Result<(), String> {
        let _ = self
            .post_innertube(
                "browse/edit_playlist",
                json!({
                    "context": Self::web_remix_context(),
                    "playlistId": playlist_id.strip_prefix("VL").unwrap_or(playlist_id),
                    "actions": [{
                        "action": "ACTION_ADD_VIDEO",
                        "addedVideoId": video_id
                    }]
                }),
            )
            .await?;
        Ok(())
    }

    async fn fetch_tracking_urls(&self, video_id: &str) -> Result<(String, String), String> {
        let json = self
            .post_innertube(
                "player",
                json!({
                    "context": Self::web_remix_context(),
                    "videoId": video_id
                }),
            )
            .await?;
        let playback = json
            .pointer("/playbackTracking/videostatsPlaybackUrl/baseUrl")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let watchtime = json
            .pointer("/playbackTracking/videostatsWatchtimeUrl/baseUrl")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        if playback.is_empty() || watchtime.is_empty() {
            return Err("Playback tracking URLs unavailable".to_string());
        }
        Ok((playback, watchtime))
    }

    async fn send_stats_ping(&self, url: &str) -> Result<(), String> {
        let (auth, cookie) = self.auth_headers()?;
        let resp = self
            .http
            .post(url)
            .header("User-Agent", BROWSER_USER_AGENT)
            .header("Authorization", auth)
            .header("Cookie", cookie)
            .header("Origin", YTM_ORIGIN)
            .header("X-Origin", YTM_ORIGIN)
            .header("Referer", "https://music.youtube.com/")
            .header("X-Goog-AuthUser", "0")
            .header("X-YouTube-Client-Name", "67")
            .header("X-YouTube-Client-Version", WEB_REMIX_CLIENT_VERSION)
            .send()
            .await
            .map_err(|e| format!("YTM stats ping error: {}", e))?;
        if !resp.status().is_success() && resp.status().as_u16() != 204 {
            return Err(format!("YTM stats ping HTTP {}", resp.status()));
        }
        Ok(())
    }
}

/// Opt-in YouTube Music playback history sync (`api/stats/playback` + `api/stats/watchtime`).
pub struct YtmHistorySyncer {
    active_video_id: String,
    cpn: String,
    watchtime_url: Option<String>,
    started_at: Option<Instant>,
    last_ping_at: Option<Instant>,
    last_media_time: f64,
    fetching: bool,
}

impl Default for YtmHistorySyncer {
    fn default() -> Self {
        Self::new()
    }
}

impl YtmHistorySyncer {
    pub fn new() -> Self {
        Self {
            active_video_id: String::new(),
            cpn: String::new(),
            watchtime_url: None,
            started_at: None,
            last_ping_at: None,
            last_media_time: 0.0,
            fetching: false,
        }
    }

    pub fn reset(&mut self) {
        self.active_video_id.clear();
        self.watchtime_url = None;
        self.started_at = None;
        self.last_ping_at = None;
        self.last_media_time = 0.0;
        self.fetching = false;
    }

    pub fn on_tick(
        &mut self,
        rt: &Handle,
        client: Option<&AuthenticatedYtmClient>,
        enabled: bool,
        video_id: Option<&str>,
        paused: bool,
        current_time: f64,
        duration: f64,
    ) {
        let Some(client) = client else {
            self.reset();
            return;
        };
        if !enabled {
            self.reset();
            return;
        }
        let Some(vid) = video_id else {
            return;
        };
        if vid != self.active_video_id {
            self.active_video_id = vid.to_string();
            self.cpn = generate_cpn();
            self.watchtime_url = None;
            self.started_at = Some(Instant::now());
            self.last_ping_at = None;
            self.last_media_time = current_time.max(0.0);
            self.fetching = true;

            let c = client.clone();
            let v = vid.to_string();
            let cpn = self.cpn.clone();
            let pos = current_time.max(0.0);
            rt.spawn(async move {
                if let Ok((pb_base, _wt_base)) = c.fetch_tracking_urls(&v).await {
                    let sep = if pb_base.contains('?') { '&' } else { '?' };
                    let url = format!(
                        "{}{}ver=2&c=WEB_REMIX&cver={}&cpn={}&cmt={:.3}&len={:.3}",
                        pb_base, sep, WEB_REMIX_CLIENT_VERSION, cpn, pos, duration.max(0.0)
                    );
                    let _ = c.send_stats_ping(&url).await;
                }
            });
            return;
        }

        if paused {
            return;
        }
        let should_ping = self
            .last_ping_at
            .map(|t| t.elapsed() >= Duration::from_secs(30))
            .unwrap_or_else(|| {
                self.started_at
                    .map(|t| t.elapsed() >= Duration::from_secs(10))
                    .unwrap_or(false)
            });
        if !should_ping {
            return;
        }
        self.last_ping_at = Some(Instant::now());
        let st = self.last_media_time;
        let et = current_time.max(st + 0.1);
        self.last_media_time = et;
        let rt_sec = self
            .started_at
            .map(|t| t.elapsed().as_secs_f64().max(0.1))
            .unwrap_or(10.0);

        let c = client.clone();
        let v = vid.to_string();
        let cpn = self.cpn.clone();
        rt.spawn(async move {
            if let Ok((_pb_base, wt_base)) = c.fetch_tracking_urls(&v).await {
                let sep = if wt_base.contains('?') { '&' } else { '?' };
                let url = format!(
                    "{}{}ver=2&c=WEB_REMIX&cver={}&cpn={}&st={:.3}&et={:.3}&cmt={:.3}&rt={:.3}&state=playing&len={:.3}",
                    wt_base,
                    sep,
                    WEB_REMIX_CLIENT_VERSION,
                    cpn,
                    st,
                    et,
                    et,
                    rt_sec,
                    duration.max(0.0)
                );
                let _ = c.send_stats_ping(&url).await;
            }
        });
    }
}

fn find_first_string_at_key(val: &Value, key: &str) -> Option<String> {
    match val {
        Value::Object(map) => {
            if let Some(target) = map.get(key) {
                let s = extract_runs_text(Some(target));
                if !s.is_empty() {
                    return Some(s);
                }
            }
            for v in map.values() {
                if let Some(found) = find_first_string_at_key(v, key) {
                    return Some(found);
                }
            }
            None
        }
        Value::Array(arr) => {
            for v in arr {
                if let Some(found) = find_first_string_at_key(v, key) {
                    return Some(found);
                }
            }
            None
        }
        _ => None,
    }
}

fn generate_cpn() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x1234_5678_9abc_def0);
    format!("{:016x}", nanos)
}

fn extract_runs_text(val: Option<&Value>) -> String {
    let Some(v) = val else {
        return String::new();
    };
    if let Some(s) = v.get("simpleText").and_then(|x| x.as_str()) {
        return s.to_string();
    }
    if let Some(runs) = v.get("runs").and_then(|x| x.as_array()) {
        return runs
            .iter()
            .filter_map(|r| r.get("text").and_then(|t| t.as_str()))
            .collect::<Vec<_>>()
            .join("");
    }
    String::new()
}

fn extract_last_thumbnail(val: Option<&Value>) -> Option<String> {
    val?.pointer("/musicThumbnailRenderer/thumbnail/thumbnails")
        .or_else(|| val?.get("thumbnails"))
        .and_then(|v| v.as_array())
        .and_then(|arr| arr.last())
        .and_then(|t| t.get("url"))
        .and_then(|u| u.as_str())
        .map(|s| s.to_string())
}

fn collect_tracks_from_json(val: &Value, out: &mut Vec<Track>) {
    match val {
        Value::Object(map) => {
            if let Some(item) = map.get("musicResponsiveListItemRenderer") {
                if let Some(vid) = item
                    .pointer("/playlistItemData/videoId")
                    .and_then(|v| v.as_str())
                {
                    let cols = item.get("flexColumns").and_then(|v| v.as_array());
                    let title = cols
                        .and_then(|c| c.first())
                        .map(|c| {
                            extract_runs_text(c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
                        })
                        .unwrap_or_default();
                    let artist = cols
                        .and_then(|c| c.get(1))
                        .map(|c| {
                            extract_runs_text(c.pointer("/musicResponsiveListItemFlexColumnRenderer/text"))
                        })
                        .unwrap_or_default();
                    if !vid.is_empty() && !title.is_empty() && !out.iter().any(|t| t.id == vid) {
                        out.push(Track {
                            id: vid.to_string(),
                            title,
                            artists: if artist.is_empty() {
                                Vec::new()
                            } else {
                                vec![artist]
                            },
                            artist_id: None,
                            album: None,
                            album_id: None,
                            duration_secs: None,
                            thumbnail_url: extract_last_thumbnail(item.get("thumbnail")),
                        });
                    }
                }
            }
            for v in map.values() {
                collect_tracks_from_json(v, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_tracks_from_json(v, out);
            }
        }
        _ => {}
    }
}

fn collect_playlists_from_json(val: &Value, out: &mut Vec<PlaylistSummary>) {
    match val {
        Value::Object(map) => {
            if let Some(item) = map.get("musicTwoRowItemRenderer") {
                let browse_id = item
                    .pointer("/navigationEndpoint/browseEndpoint/browseId")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                if browse_id.starts_with("VL") || browse_id.starts_with("PL") {
                    let title = extract_runs_text(item.get("title"));
                    let subtitle = extract_runs_text(item.get("subtitle"));
                    if !title.is_empty() && !out.iter().any(|p| p.id == browse_id) {
                        out.push(PlaylistSummary {
                            id: browse_id.to_string(),
                            name: title,
                            author: if subtitle.is_empty() {
                                None
                            } else {
                                Some(subtitle)
                            },
                            track_count: None,
                            thumbnail_url: extract_last_thumbnail(item.get("thumbnailRenderer")),
                        });
                    }
                }
            }
            for v in map.values() {
                collect_playlists_from_json(v, out);
            }
        }
        Value::Array(arr) => {
            for v in arr {
                collect_playlists_from_json(v, out);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn netscape_cookie_parsing_httponly_and_sapisidhash() {
        let raw = "\
# Netscape HTTP Cookie File
.youtube.com\tTRUE\t/\tTRUE\t1900000000\tSAPISID\tsecret_sapisid_val
#HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t1900000000\t__Secure-1PSID\tsecret_1psid_val
.google.com\tTRUE\t/\tTRUE\t1900000000\tSAPISID\tgoogle_shadow_val
.example.com\tTRUE\t/\tFALSE\t1900000000\tOTHER\tzzz
";
        let jar = CookieJar::parse_netscape(raw);
        assert!(jar.is_authenticated());
        assert_eq!(jar.sapisid(), Some("secret_sapisid_val"));
        assert_eq!(jar.youtube_cookies().len(), 2);
        assert_eq!(
            jar.cookie_header(),
            "SAPISID=secret_sapisid_val; __Secure-1PSID=secret_1psid_val"
        );

        let diag = jar.diagnostic();
        assert_eq!(diag.total_youtube_cookies, 2);
        assert_eq!(diag.http_only_count, 1);
        assert!(diag.has_sapisid);
        assert!(diag.has_secure_psid);
        assert!(diag.present_keys.contains(&"__Secure-1PSID".to_string()));
        let diag_str = format!("{:?}", diag);
        assert!(!diag_str.contains("secret_sapisid_val"));
        assert!(!diag_str.contains("secret_1psid_val"));

        // Round-trip Netscape serialization preserves #HttpOnly_
        let serialized = jar.to_netscape();
        assert!(serialized.contains("#HttpOnly_.youtube.com"));
        let reparsed = CookieJar::parse_netscape(&serialized);
        assert_eq!(reparsed.youtube_cookies().len(), 2);

        // Header paste parsing
        let pasted = CookieJar::parse_header("Cookie: SAPISID=abc; __Secure-1PAPISID=def");
        assert!(pasted.is_authenticated());
        assert_eq!(pasted.get_cookie_value("__Secure-1PAPISID"), Some("def"));

        let hash = compute_sapisidhash("secret_sapisid_val", "https://music.youtube.com", 1700000000);
        assert!(hash.starts_with("SAPISIDHASH 1700000000_"));
        assert_eq!(hash.len(), "SAPISIDHASH 1700000000_".len() + 40);
    }
}
