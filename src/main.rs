#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod app;
mod autostart;
mod config;
mod instance;
mod net_probe;
mod notify;
mod port_watch;
mod runner;
mod shell_detect;
mod tray;

#[cfg(test)]
mod tests;

use cpui::{Appearance, Bitmap, Options};

fn main() -> Result<(), cpui::Error> {
    // 单实例保护：防止开机自启或重复双击同时打开多个实例
    let _instance_guard = match instance::SingleInstanceGuard::acquire() {
        Some(g) => g,
        None => return Ok(()),
    };

    let is_autostart = std::env::args().any(|arg| arg == "--autostart");
    let app = app::ToolboxApp::new(is_autostart);

    let mut options = Options::default();
    options.title = "Volt".into();
    options.icon = Bitmap::from_rgba(32, 32, include_bytes!(concat!(env!("OUT_DIR"), "/icon_32.rgba")).to_vec());
    options.size = (1080.0, 720.0);
    options.min_size = Some((860.0, 560.0));
    options.appearance = Appearance::System;

    cpui::run(options, app)
}
