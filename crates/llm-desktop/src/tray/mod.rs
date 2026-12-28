//! What the icon in the tray offers, the same on every system.
#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(not(target_os = "linux"))]
pub mod other;

use crate::on_ui;

/// Without words it is a line between the others.
pub const MENU: [(&str, &str); 7] = [
    ("show", "表示 / 隠す"),
    ("line1", ""),
    ("play", "再生 / 一時停止"),
    ("next", "次の曲"),
    ("prev", "前の曲"),
    ("line2", ""),
    ("quit", "終了"),
];

pub fn chosen(what: &str) {
    match what {
        "show" => on_ui(|a| a.flip_window()),
        "play" => on_ui(|a| a.toggle()),
        "next" => on_ui(|a| a.step_queue(true)),
        "prev" => on_ui(|a| a.s().invoke_prev()),
        "quit" => on_ui(|_| {
            let _ = slint::quit_event_loop();
        }),
        _ => {}
    }
}

fn icon() -> (u32, u32, Vec<u8>) {
    let img = image::load_from_memory(include_bytes!("../../ui/icons/app.png"))
        .expect("a picture")
        .to_rgba8();
    (img.width(), img.height(), img.into_raw())
}
