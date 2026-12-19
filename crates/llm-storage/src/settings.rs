use std::fs;
use std::path::PathBuf;

use llm_core::AppSettings;

use crate::cache::atomic_write;

/// JSON-backed settings persistence (`~/.config/lunar-light-music/settings.json`).
#[derive(Debug, Clone)]
pub struct SettingsStore {
    path: PathBuf,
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
        Self { path }
    }

    pub fn load(&self) -> AppSettings {
        let Ok(raw) = fs::read_to_string(&self.path) else {
            return AppSettings::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self, settings: &AppSettings) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create config dir {:?}: {}", parent, e))?;
        }
        let json = serde_json::to_vec_pretty(settings)
            .map_err(|e| format!("Failed to serialize settings: {}", e))?;
        atomic_write(&self.path, &json)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use llm_core::{AudioCodecPreference, ThemeMode};

    #[test]
    fn settings_store_roundtrip() {
        let path = std::env::temp_dir().join(format!(
            "llm-settings-test-{}.json",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);
        let store = SettingsStore::with_path(path.clone());

        assert_eq!(store.load(), AppSettings::default());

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
        store.save(&custom).unwrap();
        assert_eq!(store.load(), custom);

        let _ = fs::remove_file(path);
    }
}
