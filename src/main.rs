#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg(windows)]
mod win;
mod app;
mod backup;
mod clipboard;
mod credentials;
mod desktop;
mod generation;
mod icons;
mod json;
mod model;
mod native_ui;
mod screenshot;
mod scroll;
mod store;
mod theme;
mod updater;
mod usage;
mod worker;

use std::path::PathBuf;

use anyhow::{Context, Result};
use directories::ProjectDirs;
use eframe::egui;

#[cfg(windows)]
fn load_app_icon() -> Option<std::sync::Arc<egui::IconData>> {
    const ICNS: &[u8] = include_bytes!("../packaging/AppIcon.icns");
    const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";
    if ICNS.len() < 16 || &ICNS[0..4] != b"icns" {
        return None;
    }
    let mut best: Option<(u32, &[u8])> = None;
    let mut pos = 8usize;
    while pos + 8 <= ICNS.len() {
        let len =
            u32::from_be_bytes([ICNS[pos + 4], ICNS[pos + 5], ICNS[pos + 6], ICNS[pos + 7]])
                as usize;
        if len < 16 || pos + len > ICNS.len() {
            break;
        }
        let payload = &ICNS[pos + 8..pos + len];
        pos += len;
        if payload.len() >= 24 && &payload[0..8] == PNG_SIG && &payload[12..16] == b"IHDR" {
            let w = u32::from_be_bytes([payload[16], payload[17], payload[18], payload[19]]);
            if (64..=256).contains(&w) && best.is_none_or(|(bw, _)| w < bw) {
                best = Some((w, payload));
            }
        }
    }
    let (_, png_bytes) = best?;
    let rgba = model::decode_image(png_bytes).ok()?.into_rgba8();
    let (width, height) = (rgba.width(), rgba.height());
    Some(std::sync::Arc::new(egui::IconData {
        rgba: rgba.into_raw(),
        width,
        height,
    }))
}

fn main() -> Result<()> {
    updater::cleanup_old_executable();
    let root = match std::env::var_os("ZHEYE_DATA_DIR") {
        Some(path) => PathBuf::from(path),
        None => ProjectDirs::from("io", "Zheye", "折页")
            .context("找不到本地应用数据目录")?
            .data_local_dir()
            .to_owned(),
    };
    let viewport = egui::ViewportBuilder::default()
        .with_app_id("io.zheye.desktop")
        .with_inner_size([1000.0, app::PANEL_HEIGHT])
        .with_decorations(false)
        .with_transparent(true)
        .with_resizable(false);
    #[cfg(windows)]
    let viewport = if let Some(icon) = load_app_icon() {
        viewport.with_icon(icon)
    } else {
        viewport
    };
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "折页",
        options,
        Box::new(|cc| {
            app::App::new(&cc.egui_ctx, root)
                .map(|app| Box::new(app) as Box<dyn eframe::App>)
                .map_err(Into::into)
        }),
    )
    .map_err(|error| anyhow::anyhow!("{error}"))
}
