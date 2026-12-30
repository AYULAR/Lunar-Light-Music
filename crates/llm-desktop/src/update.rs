//! Takes over a new version from inside the app. The files are the ones the versions before
//! 0.3 update from as well: `latest.json` of the newest release names one per system, and only
//! what is signed with the project's key is used.
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::Duration;

use base64::Engine;
use llm_api::updater::compare_versions;
use llm_api::UpdateStatus;
use serde_json::Value;

use crate::outside::VERSION;
use crate::App;

const LATEST: &str =
    "https://github.com/AYULAR/Lunar-Light-Music/releases/latest/download/latest.json";
const KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDQ5MzIwMzI2MkIwNDEwNUMKUldSY0VBUXJKZ015U1lzYzd4UlJKVTlrMStkVjh5RUZORkhmVk5SME55UXI2RzNvVHVOL2N1U1EK";

/// How this copy of the app was installed, as far as it can replace itself.
#[derive(Clone, Debug, PartialEq)]
pub enum Way {
    /// By the installer for Windows, which is run again.
    Installer,
    AppImage(PathBuf),
    /// The `.app` folder of macOS.
    Bundle(PathBuf),
}

fn way() -> Option<Way> {
    let exe = std::env::current_exe().ok()?;
    if cfg!(windows) {
        // Next to the portable version there is none.
        return exe
            .with_file_name("uninstall.exe")
            .is_file()
            .then_some(Way::Installer);
    }
    if cfg!(target_os = "macos") {
        let app = exe.ancestors().nth(3)?;
        return (app.extension()? == "app").then(|| Way::Bundle(app.into()));
    }
    image().map(Way::AppImage)
}

/// The AppImage this runs from, if it does.
pub fn image() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let image = PathBuf::from(std::env::var_os("APPIMAGE")?);
    // The variable is also there in what another AppImage has started.
    let inside = std::env::var_os("APPDIR").is_some_and(|d| exe.starts_with(d));
    (inside && image.is_file()).then_some(image)
}

pub fn possible() -> bool {
    way().is_some()
}

/// What to do by hand where this copy cannot replace itself.
pub fn by_hand() -> Option<&'static str> {
    if possible() {
        return None;
    }
    let exe = std::env::current_exe().unwrap_or_default();
    Some(steps(std::env::consts::OS, &exe))
}

fn steps(os: &str, exe: &Path) -> &'static str {
    match os {
        "windows" => "ポータブル版は自動で更新できません。GitHub Releases から新しい portable.zip をダウンロードし、中身を今のフォルダーと入れ替えてください。設定とログインは残ります。",
        "macos" => "この起動方法では自動で更新できません。GitHub Releases から新しい .dmg をダウンロードし、アプリを「アプリケーション」に入れてください。設定とログインは残ります。",
        // Where the .deb puts it.
        _ if exe.starts_with("/usr/bin") => ".deb で入れた版は自動で更新できません。GitHub Releases から新しい .deb をダウンロードし、入れ直してください。設定とログインは残ります。",
        _ => "この起動方法では自動で更新できません。GitHub Releases の AppImage から起動すると、次からアプリの中で更新できます。設定とログインは残ります。",
    }
}

fn platform() -> &'static str {
    match (cfg!(windows), cfg!(target_os = "macos")) {
        (true, _) => "windows-x86_64",
        (_, true) => "darwin-aarch64",
        _ => "linux-x86_64",
    }
}

fn plain(b64: &str) -> Result<String, String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(b64.trim())
        .map_err(|e| e.to_string())?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

/// Whether `data` was signed with the key.
fn check(key: &str, signature: &str, data: &[u8]) -> Result<(), String> {
    let key = minisign_verify::PublicKey::decode(&plain(key)?).map_err(|e| e.to_string())?;
    let signature =
        minisign_verify::Signature::decode(&plain(signature)?).map_err(|e| e.to_string())?;
    key.verify(data, &signature, true)
        .map_err(|e| format!("署名を確認できませんでした: {e}"))
}

/// The version, the address and the signature for this system, if it is a newer one.
fn newer(latest: &Value, now: &str) -> Option<(String, String, String)> {
    let version = latest["version"].as_str()?;
    let own = &latest["platforms"][platform()];
    (compare_versions(now, version) == std::cmp::Ordering::Less).then_some(())?;
    Some((
        version.into(),
        own["url"].as_str()?.into(),
        own["signature"].as_str()?.into(),
    ))
}

async fn fetch(
    way: &Way,
    mut progress: impl FnMut(u8),
) -> Result<(String, Option<PathBuf>), String> {
    let http = llm_core::web()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())?;
    // Another address is for trying it out; the signature is needed all the same.
    let at = std::env::var("LUNAR_UPDATE_URL").unwrap_or_else(|_| LATEST.into());
    let get = |url: String| {
        let http = http.clone();
        async move {
            http.get(url)
                .send()
                .await
                .and_then(|r| r.error_for_status())
                .map_err(|e| e.to_string())
        }
    };
    let list = get(at).await?.bytes().await.map_err(|e| e.to_string())?;
    let list: Value = serde_json::from_slice(&list).map_err(|e| e.to_string())?;
    let (version, url, signature) = newer(&list, VERSION).ok_or("この環境向けの自動更新パッケージが見つかりません。リリースページから手動で更新してください。")?;
    let mut answer = get(url).await?;
    let all = answer.content_length().unwrap_or(0);
    let mut data = Vec::with_capacity(all.min(512 << 20) as usize);
    while let Some(part) = answer.chunk().await.map_err(|e| e.to_string())? {
        data.extend_from_slice(&part);
        if let Some(done) = (data.len() as u64 * 100).checked_div(all) {
            progress(done.min(99) as u8);
        }
    }
    let way = way.clone();
    let made = tokio::task::spawn_blocking(move || {
        check(KEY, &signature, &data)?;
        put(&way, &data)
    });
    Ok((version, made.await.map_err(|e| e.to_string())??))
}

/// Puts the new version in place. On Windows that is left to the installer, which is given back.
fn put(way: &Way, data: &[u8]) -> Result<Option<PathBuf>, String> {
    let s = |e: std::io::Error| e.to_string();
    match way {
        Way::Installer => {
            let dir = std::env::temp_dir()
                .join(format!("lunar-light-music-update-{}", std::process::id()));
            std::fs::create_dir_all(&dir).map_err(s)?;
            let at = dir.join("Lunar-Light-Music-setup.exe");
            std::fs::write(&at, data).map_err(s)?;
            Ok(Some(at))
        }
        Way::AppImage(at) => {
            // Next to it, so that the last step is a rename: there is always a whole one.
            let new = beside(at);
            let done = std::fs::write(&new, data)
                .and_then(|_| std::fs::set_permissions(&new, std::fs::metadata(at)?.permissions()))
                .and_then(|_| std::fs::rename(&new, at));
            if done.is_err() {
                let _ = std::fs::remove_file(&new);
            }
            done.map_err(s)?;
            Ok(None)
        }
        Way::Bundle(at) => {
            let (new, old) = (beside(at), at.with_extension("old"));
            let _ = std::fs::remove_dir_all(&new);
            let done = unpack(data, &new).and_then(|app| {
                let _ = std::fs::remove_dir_all(&old);
                std::fs::rename(at, &old).map_err(s)?;
                std::fs::rename(&app, at).map_err(|e| {
                    let _ = std::fs::rename(&old, at);
                    e.to_string()
                })
            });
            let _ = std::fs::remove_dir_all(&new);
            done?;
            let _ = std::fs::remove_dir_all(&old);
            Ok(None)
        }
    }
}

fn beside(at: &Path) -> PathBuf {
    at.with_file_name(format!(
        ".{}.new",
        at.file_name().unwrap_or_default().to_string_lossy()
    ))
}

/// The `.app` folder out of an `.app.tar.gz`.
fn unpack(data: &[u8], to: &Path) -> Result<PathBuf, String> {
    let s = |e: std::io::Error| e.to_string();
    std::fs::create_dir_all(to).map_err(s)?;
    let packed = to.join("new.tar.gz");
    std::fs::write(&packed, data).map_err(s)?;
    let done = Command::new("tar")
        .arg("-xzf")
        .arg(&packed)
        .arg("-C")
        .arg(to)
        .status()
        .map_err(s)?;
    if !done.success() {
        return Err("更新を展開できませんでした".into());
    }
    let mut inside = std::fs::read_dir(to)
        .map_err(s)?
        .flatten()
        .map(|e| e.path());
    inside
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .ok_or("更新の中身が見つかりません".into())
}

/// Runs a program as soon as this one has ended, whose end of the pipe is closed then. To look
/// for the process instead would never end if nobody takes note that it is gone.
fn afterwards(what: &[&std::ffi::OsStr]) -> std::io::Result<std::process::Child> {
    let mut c = Command::new("sh");
    c.args(["-c", r#"read -r _; exec "$@" </dev/null"#, "sh"])
        .args(what)
        .stdin(Stdio::piped());
    // Not in the folder of the running AppImage, which goes away with it.
    c.current_dir(dirs::home_dir().unwrap_or_else(|| "/".into()));
    // Set by the running AppImage for its own libraries.
    let dir = std::env::var("APPDIR").unwrap_or_default();
    for (name, value) in std::env::vars_os() {
        let value = value.to_string_lossy();
        if matches!(name.to_str(), Some("APPIMAGE" | "APPDIR" | "ARGV0" | "OWD")) {
            c.env_remove(name);
        } else if !dir.is_empty() && value.contains(&dir) {
            let left: Vec<&str> = value
                .split(':')
                .filter(|p| !p.contains(&dir) && !p.is_empty())
                .collect();
            if left.is_empty() {
                c.env_remove(name);
            } else {
                c.env(name, left.join(":"));
            }
        }
    }
    c.spawn()
}

/// Starts the new version as soon as this one has ended.
fn follow(way: &Way, installer: Option<&PathBuf>) -> std::io::Result<()> {
    if let Some(setup) = installer {
        // Shows its progress, starts the app afterwards and leaves the settings alone.
        return Command::new(setup)
            .args(["/P", "/R", "/UPDATE"])
            .spawn()
            .map(drop);
    }
    let child = match way {
        Way::Bundle(app) => afterwards(&["open".as_ref(), "-n".as_ref(), app.as_ref()])?,
        Way::AppImage(at) => afterwards(&[at.as_ref()])?,
        Way::Installer => return Ok(()),
    };
    // Keeps the pipe open for as long as the app is there.
    std::mem::forget(child);
    Ok(())
}

impl App {
    pub fn update_now(self: &Rc<Self>) {
        let (Some(way), Some(u)) = (way(), self.outside.borrow().updates.clone()) else {
            return self.open_release();
        };
        if !u.begin_download() {
            return;
        }
        self.watch_states();
        let back = self.back.clone();
        self.back.rt.spawn(async move {
            let seen = u.clone();
            match fetch(&way, move |p| seen.download_progress(p)).await {
                Ok((version, setup)) => {
                    *back.update.lock().unwrap() = Some((way, setup));
                    u.finish_download(&version);
                    crate::on_ui(move |app| {
                        app.toast_with(
                            &format!("v{version} のダウンロードが完了しました"),
                            "クリックして再起動し、更新を適用します",
                            "",
                            crate::pages::ToastAction::RestartUpdate,
                            10_000,
                        )
                    });
                }
                Err(e) => u.fail_download(&format!("ダウンロード/インストールに失敗: {e}")),
            }
        });
    }

    pub fn update_restart(self: &Rc<Self>) {
        let ready = self.back.update.lock().unwrap().take();
        let Some((way, setup)) = ready else { return };
        match follow(&way, setup.as_ref()) {
            Ok(()) => drop(slint::quit_event_loop()),
            Err(e) => {
                self.toast_with(
                    "再起動できませんでした",
                    &e.to_string(),
                    "",
                    crate::pages::ToastAction::Settings("このアプリについて"),
                    6000,
                );
                *self.back.update.lock().unwrap() = Some((way, setup));
            }
        }
    }

    /// Says once that there is a new version, when the check after the start has found one.
    pub fn say_update(self: &Rc<Self>, tries: u32) {
        let me = self.clone();
        slint::Timer::single_shot(Duration::from_secs(1), move || {
            let state = me.outside.borrow().updates.as_ref().map(|u| u.state());
            match state {
                Some(s) if s.status == UpdateStatus::Available => me.toast_with(
                    &format!("新しいバージョン v{} が利用可能です", s.available_version),
                    "クリックして設定の「このアプリについて」を開く",
                    "",
                    crate::pages::ToastAction::Settings("このアプリについて"),
                    8000,
                ),
                Some(s) if s.status == UpdateStatus::Checking && tries > 0 => {
                    me.say_update(tries - 1)
                }
                _ => {}
            }
        });
    }
}

/// A version that is in place, or whose installer is, and waits for the restart.
pub type Ready = Option<(Way, Option<PathBuf>)>;

#[cfg(test)]
mod tests {
    use super::*;

    /// Made with `cargo tauri signer` for this test; the key is used nowhere else.
    const TEST_KEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDk0NUU1NzEwMUJCNjgzMzgKUldRNGc3WWJFRmRlbE1idlp6RnE5cnNhdkV5M3l0WjFyOWtrK2Y2UHRuUXEra0pEZm9XQ3ZWcnkK";
    const SIGNATURE: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVRNGc3WWJFRmRlbEE0NFBHYkJnMTBBU3FhWkkwUHVONGdwR2pqNHptVWhmV3J1YnJrSmtsVGo1VS9BNmNFM0lLSmgybWVKRm1iM3NhcHM4OXFKL2tTT0xLb0w3RFFIQUFBPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzk4NDQ3ODI0CWZpbGU6Zi5iaW4KQlBLalA4dHRVSURGU1R3YWVET0k0U2VzQVJuQmh6ZEVWWWJPVytqeHdybC9jMnIzUVljTnhqcldEV1dGdjgvb0YraC9ZMjB3eEZXbTZGR2pZV1RDRGc9PQo=";

    #[test]
    fn only_what_the_key_signed_is_taken() {
        assert_eq!(check(TEST_KEY, SIGNATURE, b"hello lunar"), Ok(()));
        assert!(check(TEST_KEY, SIGNATURE, b"hello lunaR").is_err());
        assert!(check(KEY, SIGNATURE, b"hello lunar").is_err());
        assert!(check(KEY, "", b"").is_err());
    }

    #[test]
    fn older_and_missing_ones_are_left() {
        let list = serde_json::json!({ "version": "0.4.0", "platforms": { platform(): { "url": "u", "signature": "s" } } });
        assert_eq!(newer(&list, "0.3.0").unwrap().0, "0.4.0");
        assert!(newer(&list, "0.4.0").is_none() && newer(&list, "0.10.0").is_none());
        assert!(newer(
            &serde_json::json!({ "version": "9.0.0", "platforms": {} }),
            "0.3.0"
        )
        .is_none());
    }

    #[test]
    fn each_way_of_installing_has_its_steps() {
        assert!(steps("linux", "/usr/bin/lunar-light-music-tauri".as_ref()).contains(".deb を"));
        assert!(steps("linux", "/home/a/lunar".as_ref()).contains("AppImage"));
        assert!(steps("windows", "C:\\a\\lunar.exe".as_ref()).contains("portable.zip"));
        assert!(steps("macos", "/a/lunar".as_ref()).contains(".dmg"));
    }

    #[cfg(unix)]
    #[test]
    fn the_next_one_starts_after_the_end() {
        let at = std::env::temp_dir().join(format!("lunar-follow-test-{}", std::process::id()));
        let mut child = afterwards(&["touch".as_ref(), at.as_ref()]).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(!at.exists() && child.try_wait().unwrap().is_none());
        drop(child.stdin.take());
        assert!(child.wait().unwrap().success() && at.exists());
        std::fs::remove_file(&at).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn the_image_is_replaced_whole() {
        let dir = std::env::temp_dir().join(format!("lunar-update-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let at = dir.join("Lunar.AppImage");
        std::fs::write(&at, "old").unwrap();
        std::fs::set_permissions(&at, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        put(&Way::AppImage(at.clone()), b"new").unwrap();
        assert_eq!(std::fs::read(&at).unwrap(), b"new");
        assert_eq!(
            std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&at).unwrap().permissions())
                & 0o777,
            0o755
        );
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
