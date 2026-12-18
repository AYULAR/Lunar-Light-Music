mod artwork;
mod fonts;
mod icons;
mod theme;
mod ui;
mod views_explore;
mod views_library;
mod views_lyrics;
mod views_stats;
mod visualizer;

use std::sync::Arc;

use egui::Vec2;
use llm_audio::AudioEngine;
use llm_storage::{DiskLruCache, ImageDiskCache, SettingsStore, SqliteStore};
use llm_ytm::{YtDlpResolver, YtmClient};
use ui::LunarApp;

fn main() -> eframe::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Failed to create tokio runtime");

    let rt_handle = rt.handle().clone();
    let settings_store = SettingsStore::new_default().ok();
    let sqlite_store = SqliteStore::new_default().ok().map(Arc::new);
    let initial_settings = settings_store
        .as_ref()
        .map(|s| s.load())
        .unwrap_or_default();

    let max_cache_bytes = initial_settings.audio_cache_max_mb.saturating_mul(1024 * 1024);
    let audio_cache = DiskLruCache::new_default(max_cache_bytes).ok().map(Arc::new);
    let image_cache = Arc::new(
        ImageDiskCache::new_default(64 * 1024 * 1024).unwrap_or_else(|_| {
            ImageDiskCache::with_dir(
                std::env::temp_dir().join("lunar-light-music-thumbs"),
                64 * 1024 * 1024,
            )
            .expect("Failed to initialize fallback image cache")
        }),
    );

    let ytm = YtmClient::new().expect("Failed to initialize RustyPipe client");
    let cookie_path = llm_ytm::cookies::default_cookie_path();
    let resolver = Arc::new(YtDlpResolver::with_cookies(Some(cookie_path)));
    let engine = match audio_cache {
        Some(ref cache) => AudioEngine::with_cache(rt_handle.clone(), resolver, Arc::clone(cache)),
        None => AudioEngine::new(rt_handle.clone(), resolver),
    };
    engine.set_volume(initial_settings.volume);
    engine.apply_dsp_settings(initial_settings.dsp_settings());

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("lunar-light-music")
            .with_inner_size(Vec2::new(1180.0, 760.0))
            .with_min_inner_size(Vec2::new(820.0, 560.0)),
        ..Default::default()
    };

    eframe::run_native(
        "Lunar Light Music",
        native_options,
        Box::new(move |_cc| {
            Ok(Box::new(LunarApp::new(
                rt_handle,
                ytm,
                engine,
                audio_cache,
                image_cache,
                settings_store,
                sqlite_store,
                initial_settings,
            )))
        }),
    )
}
