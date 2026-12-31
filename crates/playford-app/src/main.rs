//! Playford, the desktop app (DESIGN §10, M4): a window per score.
//!
//! `playford-app [FILE]` opens a score (PTF, or MusicXML to import), or a new one.

// A release build on Windows opens no console window beside its own.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod about;
mod ai;
mod app;
mod editor;
mod files;
mod help;
mod keys;
mod logo;
mod mesh;
mod props;
mod sidebar;
mod sound;
mod soundfonts;
mod theme;
mod updates;

use std::path::PathBuf;

use editor::Editor;
use eframe::egui;

fn main() -> eframe::Result {
    // Before the event loop starts, so the files a launch is asked to open
    // aren't missed.
    let opened = playford_macos::listen();
    let editor = match std::env::args_os().nth(1).map(PathBuf::from) {
        Some(path) => Editor::open(&path).unwrap_or_else(|e| {
            let mut ed = Editor::untitled();
            ed.fail(e);
            ed
        }),
        None => Editor::untitled(),
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Playford")
            .with_inner_size([1100.0, 700.0])
            .with_app_id(logo::APP_ID)
            .with_icon(
                eframe::icon_data::from_png_bytes(logo::ICON_PNG).expect("the icon is a PNG"),
            ),
        // Anti-aliased edges for the score, which is drawn as triangles: without
        // it a line thinner than a pixel (a stem when zoomed out to a page)
        // comes and goes with where it falls.
        multisampling: 4,
        ..Default::default()
    };
    eframe::run_native(
        "Playford",
        options,
        Box::new(move |cc| {
            // ⌘+ and ⌘- zoom the score, not the whole window.
            cc.egui_ctx.options_mut(|o| o.zoom_with_keyboard = false);
            let ctx = cc.egui_ctx.clone();
            playford_macos::set_waker(move || ctx.request_repaint());
            Ok(Box::new(app::App::new(editor).with_opened(opened)))
        }),
    )
}
