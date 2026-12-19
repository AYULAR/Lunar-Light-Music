use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cache::atomic_write;

pub const HOME_CACHE_MAX_AGE_MS: u64 = 24 * 60 * 60 * 1000;

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Persisted snapshot of the home feed JSON for instant stale-while-revalidate startup.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CachedHomePayload {
    pub saved_at_ms: u64,
    #[serde(default)]
    pub authenticated: bool,
    pub page: Value,
}

/// JSON-backed disk cache for the home page (`~/.cache/lunar-light-music/home-cache.json`).
#[derive(Debug, Clone)]
pub struct HomeCacheStore {
    path: PathBuf,
}

impl HomeCacheStore {
    pub fn new_default() -> Result<Self, String> {
        if let Ok(override_path) = std::env::var("LLM_HOME_CACHE_PATH") {
            let trimmed = override_path.trim();
            if !trimmed.is_empty() {
                return Ok(Self::with_path(PathBuf::from(trimmed)));
            }
        }
        let base = dirs::cache_dir()
            .ok_or_else(|| "Could not determine system cache directory".to_string())?;
        Ok(Self::with_path(
            base.join("lunar-light-music").join("home-cache.json"),
        ))
    }

    pub fn with_path(path: PathBuf) -> Self {
        Self { path }
    }

    pub fn load(&self) -> Option<CachedHomePayload> {
        self.load_with_max_age(HOME_CACHE_MAX_AGE_MS)
    }

    pub fn load_with_max_age(&self, max_age_ms: u64) -> Option<CachedHomePayload> {
        let raw = fs::read_to_string(&self.path).ok()?;
        let payload: CachedHomePayload = serde_json::from_str(&raw).ok()?;
        if !payload.page.is_object() {
            return None;
        }
        let now = now_ms();
        if payload.saved_at_ms == 0 || now.saturating_sub(payload.saved_at_ms) > max_age_ms {
            let _ = fs::remove_file(&self.path);
            return None;
        }
        Some(payload)
    }

    pub fn save(&self, page: &Value, authenticated: bool) -> Result<(), String> {
        if !page.is_object() {
            return Err("Home cache page must be a JSON object".to_string());
        }
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Failed to create cache dir {:?}: {}", parent, e))?;
        }
        let payload = CachedHomePayload {
            saved_at_ms: now_ms(),
            authenticated,
            page: page.clone(),
        };
        let bytes = serde_json::to_vec(&payload)
            .map_err(|e| format!("Failed to serialize home cache: {}", e))?;
        atomic_write(&self.path, &bytes)
    }

    pub fn clear(&self) {
        let _ = fs::remove_file(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn round_trips_expires_and_clears_home_cache() {
        let dir = std::env::temp_dir().join(format!(
            "llm-home-cache-test-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let path = dir.join("home-cache.json");
        let store = HomeCacheStore::with_path(path.clone());

        assert!(store.load().is_none());

        let page = json!({
            "title": "ホーム",
            "kind": "home",
            "quickPicks": [{ "id": "abc", "title": "Track 1" }],
            "sections": []
        });
        store.save(&page, true).expect("save home cache");

        let loaded = store.load().expect("load home cache");
        assert!(loaded.authenticated);
        assert_eq!(loaded.page, page);

        store.clear();
        assert!(store.load().is_none());

        // Expired entry is discarded and removed
        let stale = CachedHomePayload {
            saved_at_ms: now_ms().saturating_sub(HOME_CACHE_MAX_AGE_MS + 1000),
            authenticated: false,
            page: page.clone(),
        };
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, serde_json::to_vec(&stale).unwrap()).unwrap();
        assert!(store.load().is_none());
        assert!(!path.exists());

        let _ = fs::remove_dir_all(&dir);
    }
}
