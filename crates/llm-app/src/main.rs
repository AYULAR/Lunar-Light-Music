mod fonts;
mod ui;

use std::sync::Arc;

use egui::Vec2;
use llm_audio::AudioEngine;
use llm_ytm::{YtDlpResolver, YtmClient};
use ui::LunarApp;

fn main() -> eframe::Result<()> {
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Failed to create tokio runtime");

    let rt_handle = rt.handle().clone();
    let ytm = YtmClient::new().expect("Failed to initialize RustyPipe client");
    let resolver = Arc::new(YtDlpResolver);
    let engine = AudioEngine::new(rt_handle.clone(), resolver);

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("lunar-light-music")
            .with_inner_size(Vec2::new(1100.0, 720.0))
            .with_min_inner_size(Vec2::new(760.0, 520.0)),
        ..Default::default()
    };

    eframe::run_native(
        "Lunar Light Music",
        native_options,
        Box::new(move |_cc| Ok(Box::new(LunarApp::new(rt_handle, ytm, engine)))),
    )
}
