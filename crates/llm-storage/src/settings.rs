use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use llm_core::AppSettings;

use crate::auth::{AppSecrets, AuthStore};
use crate::cache::atomic_write_private;

/// JSON-backed settings persistence (`~/.config/lunar-light-music/settings.json`).
/// Secret fields (API token, Last.fm credentials) are never written here:
/// [`SettingsStore::save`] routes them to [`AuthStore`] and strips them from the
/// file, which is additionally locked down to `0600` on Unix.
#[derive(Debug, Clone)]
pub struct SettingsStore {
    path: PathBuf,
    save_lock: Arc<Mutex<()>>,
}

impl SettingsStore {
    pub fn new_default() -> Result<Self, String> {
        let base = dirs::config_dir()
            .ok_or_else(|| "Could not determine system config directory".to_string())?;
        Ok(Self::with_path(
            base.join("lunar-light-music").join("settings.json"),
        ))
    }

    pub fn with_path(path: PathBuf) -> Self {
        Self {
            path,
            save_lock: Arc::new(Mutex::new(())),
        }
    }

    /// Loads settings exactly as stored in the file (secrets, if a legacy file
    /// still contains them, are returned as-is). Prefer [`Self::load_with_secrets`].
    pub fn load(&self) -> AppSettings {
        let Ok(raw) = fs::read_to_string(&self.path) else {
            return AppSettings::default();
        };
        match serde_json::from_str::<AppSettings>(&raw) {
            Ok(settings) => settings,
            Err(e) => {
                // Preserve the corrupt file for manual recovery instead of
                // silently discarding it on the next save.
                eprintln!(
                    "[llm-storage] failed to parse {:?} ({}); backing up to .bak and using defaults",
                    self.path, e
                );
                let bak = self.path.with_extension("json.bak");
                if fs::write(&bak, &raw).is_ok() {
                    Self::set_private_perms(&bak);
                }
                AppSettings::default()
            }
        }
    }

    /// Loads settings and overlays secret fields from `auth`.
    ///
    /// Legacy migration: when the file still contains secret fields, any values
    /// not already present in `auth` are moved into it and the file is rewritten
    /// without the secrets.
    pub fn load_with_secrets(&self, auth: &AuthStore) -> AppSettings {
        let mut settings = self.load();
        let legacy = AppSecrets::from_settings(&settings);
        let mut merged = auth.load_secrets();
        if legacy.has_any() {
            merged.fill_missing_from(&legacy);
            if auth.save_secrets(&merged).is_ok() {
                let sanitized = Self::sanitized(&settings);
                let _ = self.write_settings(&sanitized);
            }
        }
        merged.apply_to(&mut settings);
        settings
    }

    /// Persists `settings`, routing secret fields to `auth` and writing the
    /// remaining fields with the secrets stripped (file mode `0600` on Unix).
    pub fn save(&self, settings: &AppSettings, auth: &AuthStore) -> Result<(), String> {
        let _guard = self.save_lock.lock().unwrap_or_else(|e| e.into_inner());
        auth.save_secrets(&AppSecrets::from_settings(settings))?;
        self.write_settings(&Self::sanitized(settings))
    }

    fn sanitized(settings: &AppSettings) -> AppSettings {
        let mut clean = settings.clone();
        AppSecrets::default().apply_to(&mut clean);
        clean
    }

    fn write_settings(&self, settings: &AppSettings) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create config dir {:?}: {}", parent, e))?;
        }
        let json = serde_json::to_vec_pretty(settings)
            .map_err(|e| format!("Failed to serialize settings: {}", e))?;
        atomic_write_private(&self.path, &json)?;
        Self::set_private_perms(&self.path);
        Ok(())
    }

    fn set_private_perms(path: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use llm_core::{AudioCodecPreference, ThemeMode};

    fn test_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("llm-settings-{}-{}", label, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn settings_store_roundtrip() {
        let dir = test_dir("roundtrip");
        let path = dir.join("settings.json");
        let store = SettingsStore::with_path(path.clone());
        let auth = AuthStore::with_dir_file_only(dir.clone());

        let custom = AppSettings {
            theme: ThemeMode::System,
            preferred_codec: AudioCodecPreference::Aac,
            lightweight_mode: true,
            volume: 0.42,
            audio_cache_max_mb: 256,
            eq_enabled: true,
            eq_gains_db: [4.0, 2.0, 0.0, -1.0, 3.0],
            crossfade_secs: 4,
            pitch_semitones: -2,
            reduce_motion: true,
            start_view: "player".to_string(),
            accent_color: "#c05f8e".to_string(),
            ..AppSettings::default()
        };
        store.save(&custom, &auth).unwrap();
        assert_eq!(store.load_with_secrets(&auth), custom);

        let _ = fs::remove_file(path);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_secrets_stay_out_of_file_and_file_is_private() {
        let dir = test_dir("secrets");
        let path = dir.join("settings.json");
        let store = SettingsStore::with_path(path.clone());
        let auth = AuthStore::with_dir_file_only(dir.clone());

        let mut custom = AppSettings {
            api_token: "api-tok-secret".to_string(),
            lastfm_api_key: "lf-key-secret".to_string(),
            lastfm_api_secret: "lf-shared-secret".to_string(),
            lastfm_session_key: "lf-session-secret".to_string(),
            ..AppSettings::default()
        };
        store.save(&custom, &auth).unwrap();

        let raw = fs::read_to_string(&path).unwrap();
        for secret in [
            "api-tok-secret",
            "lf-key-secret",
            "lf-shared-secret",
            "lf-session-secret",
        ] {
            assert!(!raw.contains(secret), "settings.json leaked {secret}");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        // Secrets round-trip through AuthStore instead.
        assert_eq!(store.load_with_secrets(&auth), custom);

        // Clearing a secret persists the clearing.
        custom.api_token.clear();
        store.save(&custom, &auth).unwrap();
        let loaded = store.load_with_secrets(&auth);
        assert!(loaded.api_token.is_empty());
        assert_eq!(loaded.lastfm_session_key, "lf-session-secret");

        let _ = fs::remove_file(path);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn media_keys_are_on_until_switched_off() {
        let dir = test_dir("media-keys");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let store = SettingsStore::with_path(path.clone());
        let auth = AuthStore::with_dir_file_only(dir.clone());

        fs::write(&path, r#"{ "media_keys": false, "volume": 0.5 }"#).unwrap();
        let mut s = store.load_with_secrets(&auth);
        assert!(s.media_keys);
        assert_eq!(s.volume, 0.5);

        s.media_keys = false;
        store.save(&s, &auth).unwrap();
        assert!(!store.load_with_secrets(&auth).media_keys);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_corrupt_file_is_backed_up_and_defaults_used() {
        let dir = test_dir("corrupt");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let store = SettingsStore::with_path(path.clone());
        let auth = AuthStore::with_dir_file_only(dir.clone());

        fs::write(&path, "{ this is not json !!").unwrap();
        let loaded = store.load_with_secrets(&auth);
        assert_eq!(loaded, AppSettings::default());

        let bak = path.with_extension("json.bak");
        assert_eq!(fs::read_to_string(&bak).unwrap(), "{ this is not json !!");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(&bak).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let _ = fs::remove_file(path);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_legacy_file_secrets_are_migrated_and_sanitized() {
        let dir = test_dir("legacy");
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        let store = SettingsStore::with_path(path.clone());
        let auth = AuthStore::with_dir_file_only(dir.clone());

        // Pre-secrets-split file: secrets still embedded in settings.json.
        let legacy = AppSettings {
            api_token: "legacy-tok".to_string(),
            lastfm_session_key: "legacy-session".to_string(),
            volume: 0.33,
            ..AppSettings::default()
        };
        fs::write(&path, serde_json::to_vec_pretty(&legacy).unwrap()).unwrap();

        let loaded = store.load_with_secrets(&auth);
        assert_eq!(loaded.api_token, "legacy-tok");
        assert_eq!(loaded.lastfm_session_key, "legacy-session");
        assert_eq!(loaded.volume, 0.33);

        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("legacy-tok"));
        assert!(!raw.contains("legacy-session"));

        // Migrated values now live in AuthStore.
        let secrets = auth.load_secrets();
        assert_eq!(secrets.api_token, "legacy-tok");
        assert_eq!(secrets.lastfm_session_key, "legacy-session");

        let _ = fs::remove_file(path);
        let _ = fs::remove_dir_all(&dir);
    }
}
