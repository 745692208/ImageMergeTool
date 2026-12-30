#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod app;
mod batch;
mod imaging;
mod psd;
mod settings;
#[cfg(test)]
mod tests;
mod ui;

use eframe::egui;
use settings::Settings;

const TITLE: &str = concat!("LS 图像小工具 v", env!("CARGO_PKG_VERSION"));
const ICON: &[u8] = include_bytes!("../res/ls-tools.ico");
const EXPAND_HEIGHT: f32 = 114.;

fn main() {
    let dir = settings::directory();
    let prefs = Settings::load(&dir);
    let rgba = image::load_from_memory_with_format(ICON, image::ImageFormat::Ico)
        .unwrap()
        .into_rgba8();
    let icon = egui::IconData {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    };
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(TITLE)
        .with_inner_size([prefs.compact_width as f32, prefs.compact_height as f32])
        .with_min_inner_size([390., 246.])
        .with_icon(icon.clone())
        .with_decorations(false)
        .with_drag_and_drop(true);
    if prefs.pinned {
        viewport = viewport.with_always_on_top();
    }
    let result = eframe::run_native(
        TITLE,
        eframe::NativeOptions {
            viewport,
            centered: true,
            ..Default::default()
        },
        Box::new(move |cc| Ok(Box::new(app::App::new(&cc.egui_ctx, dir, prefs, icon)))),
    );
    if let Err(e) = result {
        app::warn(&format!("窗口启动失败\n{e}"));
    }
}
