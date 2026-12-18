use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::cache::atomic_write;

const KEYRING_SERVICE: &str = "lunar-light-music";
const KEYRING_USER: &str = "ytm-cookies";

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AuthProvider {
    BrowserImport,
    CookiesFile,
    HeaderPaste,
    WebViewLogin,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum AuthStorageBackend {
    Keyring,
    PrivateFile,
}

/// Non-secret metadata persisted in `~/.config/lunar-light-music/auth-meta.json`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AuthMeta {
    pub provider: AuthProvider,
    pub browser: Option<String>,
    pub account_name: Option<String>,
    pub updated_at_epoch: u64,
    pub backend: AuthStorageBackend,
}

/// Unified credential store for YouTube Music cookies.
/// Prefers OS keyring (`Secret Service`) and falls back to `0600` private file storage.
/// Never stores auth cookies in `settings.json` and never logs cookie values.
#[derive(Debug, Clone)]
pub struct AuthStore {
    config_dir: PathBuf,
    use_keyring: bool,
}

impl AuthStore {
    pub fn new_default() -> Result<Self, String> {
        let base = dirs::config_dir()
            .ok_or_else(|| "Could not determine system config directory".to_string())?;
        Ok(Self::with_dir(base.join("lunar-light-music")))
    }

    pub fn with_dir(config_dir: PathBuf) -> Self {
        Self {
            config_dir,
            use_keyring: true,
        }
    }

    /// Creates a store that skips OS keyring (useful for isolated unit tests).
    pub fn with_dir_file_only(config_dir: PathBuf) -> Self {
        Self {
            config_dir,
            use_keyring: false,
        }
    }

    pub fn meta_path(&self) -> PathBuf {
        self.config_dir.join("auth-meta.json")
    }

    pub fn private_cookie_path(&self) -> PathBuf {
        self.config_dir.join("auth-cookies.txt")
    }

    pub fn legacy_cookie_path(&self) -> PathBuf {
        self.config_dir.join("cookies.txt")
    }

    pub fn ytdlp_runtime_cookie_path(&self) -> PathBuf {
        self.config_dir.join(".ytdlp-cookies.txt")
    }

    fn set_private_perms(path: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
    }

    fn write_private_file(&self, path: &Path, content: &str) -> Result<(), String> {
        fs::create_dir_all(&self.config_dir)
            .map_err(|e| format!("Failed to create config dir {:?}: {}", self.config_dir, e))?;
        atomic_write(path, content.as_bytes())?;
        Self::set_private_perms(path);
        Ok(())
    }

    pub fn save_netscape_cookies(
        &self,
        netscape_content: &str,
        provider: AuthProvider,
        browser: Option<String>,
        account_name: Option<String>,
    ) -> Result<AuthStorageBackend, String> {
        fs::create_dir_all(&self.config_dir)
            .map_err(|e| format!("Failed to create config dir {:?}: {}", self.config_dir, e))?;

        let mut backend = AuthStorageBackend::PrivateFile;
        let mut stored_in_keyring = false;

        if self.use_keyring {
            if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER) {
                if entry.set_password(netscape_content).is_ok() {
                    stored_in_keyring = true;
                    backend = AuthStorageBackend::Keyring;
                    // Remove plain fallback file when securely stored in keyring
                    let _ = fs::remove_file(self.private_cookie_path());
                }
            }
        }

        if !stored_in_keyring {
            self.write_private_file(&self.private_cookie_path(), netscape_content)?;
        }

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let meta = AuthMeta {
            provider,
            browser,
            account_name,
            updated_at_epoch: now,
            backend,
        };
        let meta_json = serde_json::to_vec_pretty(&meta)
            .map_err(|e| format!("Failed to serialize auth metadata: {}", e))?;
        atomic_write(&self.meta_path(), &meta_json)?;
        Self::set_private_perms(&self.meta_path());

        // Keep runtime yt-dlp cookie file in sync if it already exists
        if self.ytdlp_runtime_cookie_path().exists() {
            let _ = self.write_private_file(&self.ytdlp_runtime_cookie_path(), netscape_content);
        }

        Ok(backend)
    }

    pub fn load_netscape_cookies(&self) -> Option<String> {
        if self.use_keyring {
            if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER) {
                if let Ok(secret) = entry.get_password() {
                    if !secret.trim().is_empty() {
                        return Some(secret);
                    }
                }
            }
        }

        if let Ok(content) = fs::read_to_string(self.private_cookie_path()) {
            if !content.trim().is_empty() {
                return Some(content);
            }
        }

        // Migrate legacy `cookies.txt` if present
        if let Ok(legacy) = fs::read_to_string(self.legacy_cookie_path()) {
            if !legacy.trim().is_empty() {
                let _ = self.save_netscape_cookies(
                    &legacy,
                    AuthProvider::CookiesFile,
                    None,
                    None,
                );
                return Some(legacy);
            }
        }

        None
    }

    /// Materializes a `0600` runtime cookie file for `yt-dlp` when auth cookies exist.
    pub fn materialize_temp_cookie_file(&self) -> Result<Option<PathBuf>, String> {
        let Some(content) = self.load_netscape_cookies() else {
            return Ok(None);
        };
        let path = self.ytdlp_runtime_cookie_path();
        self.write_private_file(&path, &content)?;
        Ok(Some(path))
    }

    pub fn load_meta(&self) -> Option<AuthMeta> {
        let raw = fs::read_to_string(self.meta_path()).ok()?;
        serde_json::from_str(&raw).ok()
    }

    pub fn clear(&self) -> Result<(), String> {
        if self.use_keyring {
            if let Ok(entry) = keyring::Entry::new(KEYRING_SERVICE, KEYRING_USER) {
                let _ = entry.delete_credential();
            }
        }
        for path in [
            self.private_cookie_path(),
            self.legacy_cookie_path(),
            self.ytdlp_runtime_cookie_path(),
            self.meta_path(),
        ] {
            if path.exists() {
                let _ = fs::remove_file(path);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_store_file_fallback_roundtrip_and_clear() {
        let dir = std::env::temp_dir().join(format!("llm-auth-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let store = AuthStore::with_dir_file_only(dir.clone());

        let sample = "# Netscape HTTP Cookie File\n.youtube.com\tTRUE\t/\tTRUE\t1900000000\tSAPISID\tdummy\n";
        let backend = store
            .save_netscape_cookies(
                sample,
                AuthProvider::CookiesFile,
                None,
                Some("Test User".to_string()),
            )
            .unwrap();
        assert_eq!(backend, AuthStorageBackend::PrivateFile);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(store.private_cookie_path())
                .unwrap()
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o600);
        }

        assert_eq!(store.load_netscape_cookies().as_deref(), Some(sample));
        let meta = store.load_meta().unwrap();
        assert_eq!(meta.provider, AuthProvider::CookiesFile);
        assert_eq!(meta.account_name.as_deref(), Some("Test User"));

        let runtime = store.materialize_temp_cookie_file().unwrap().unwrap();
        assert!(runtime.exists());

        store.clear().unwrap();
        assert!(store.load_netscape_cookies().is_none());
        assert!(store.load_meta().is_none());
        assert!(!runtime.exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
