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
mod usage;
mod worker;

use std::path::PathBuf;

use anyhow::{Context, Result};
use directories::ProjectDirs;
use eframe::egui;

fn main() -> Result<()> {
    let root = match std::env::var_os("ZHEYE_DATA_DIR") {
        Some(path) => PathBuf::from(path),
        None => ProjectDirs::from("io", "Zheye", "折页")
            .context("找不到本地应用数据目录")?
            .data_local_dir()
            .to_owned(),
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_app_id("io.zheye.desktop")
            .with_inner_size([1000.0, app::PANEL_HEIGHT])
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false),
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
