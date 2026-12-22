#![cfg_attr(windows, windows_subsystem = "windows")]
mod agent;
mod app;
mod browser;
mod catalog;
mod chat;
mod computer;
mod desk;
mod diff;
mod download;
mod engine;
mod host;
mod images;
mod model;
mod monitor;
mod paths;
mod phone;
mod platform;
mod plugins;
mod pointer;
mod presence;
mod progress;
mod projector;
mod runtime;
mod storage;
mod text;
mod update;
mod voice;
mod web;

fn main() -> eframe::Result<()> {
    update::finish();
    if !presence::alone(&paths::data()) {
        presence::show();
        return Ok(());
    }
    app::run()
}
