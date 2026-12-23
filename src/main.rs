#![cfg_attr(windows, windows_subsystem = "windows")]
mod agenda;
mod agent;
mod archive;
mod app;
mod browser;
mod cage;
mod catalog;
mod chat;
mod computer;
mod desk;
mod diff;
mod download;
mod engine;
mod front;
mod host;
mod hub;
mod images;
mod jobs;
mod journal;
mod life;
mod mcp;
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

fn main() {
    platform::sharpen();
    update::finish();
    let data = paths::data();
    if !presence::alone(&data) {
        return presence::call(&data);
    }
    if let Err(e) = life::run() {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title(presence::TITLE)
            .set_description(format!("{e:#}"))
            .show();
    }
}
