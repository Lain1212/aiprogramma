#![cfg_attr(windows, windows_subsystem = "windows")]
mod agent;
mod app;
mod catalog;
mod chat;
mod computer;
mod download;
mod engine;
mod host;
mod images;
mod model;
mod monitor;
mod paths;
mod platform;
mod projector;
mod runtime;
mod storage;
mod text;
mod update;
mod web;

fn main() -> eframe::Result<()> {
    app::run()
}
