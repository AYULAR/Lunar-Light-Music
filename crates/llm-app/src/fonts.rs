use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use egui::{FontData, FontDefinitions, FontFamily};

const FALLBACK_FONT_PATHS: &[&str] = &[
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-DemiLight.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Light.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto/NotoSansJP-Regular.ttf",
    "/usr/share/fonts/TTF/NotoSansCJK-Regular.ttc",
    "C:\\Windows\\Fonts\\meiryo.ttc",
    "C:\\Windows\\Fonts\\YuGothR.ttc",
    "/System/Library/Fonts/ヒラギノ角ゴシック W3.ttc",
];

fn find_japanese_font_path() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Ok(output) = Command::new("fc-match")
        .args(["-f", "%{file}\n", ":lang=ja:style=Regular"])
        .output()
    {
        if output.status.success() {
            let stdout = String::from_utf8_lossy(&output.stdout);
            if let Some(first_line) = stdout.lines().next() {
                let candidate = PathBuf::from(first_line.trim());
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    for raw in FALLBACK_FONT_PATHS {
        let p = PathBuf::from(raw);
        if p.is_file() {
            return Some(p);
        }
    }

    None
}

/// Detects a system Japanese font and registers it in `egui::Context`.
pub fn configure_japanese_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    if let Some(path) = find_japanese_font_path() {
        if let Ok(bytes) = std::fs::read(&path) {
            fonts
                .font_data
                .insert("jp_sans".to_owned(), Arc::new(FontData::from_owned(bytes)));

            if let Some(family) = fonts.families.get_mut(&FontFamily::Proportional) {
                family.insert(0, "jp_sans".to_owned());
            }
            if let Some(family) = fonts.families.get_mut(&FontFamily::Monospace) {
                family.push("jp_sans".to_owned());
            }
        }
    }

    ctx.set_fonts(fonts);
}
