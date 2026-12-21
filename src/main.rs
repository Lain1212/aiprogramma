#![cfg_attr(windows, windows_subsystem = "windows")]
mod agent;
mod app;
mod chat;
mod computer;
mod engine;
mod memory;
mod model;
mod monitor;
mod projector;
mod runtime;
mod storage;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("LocalPC Agent")
            .with_inner_size([1280.0, 850.0])
            .with_min_inner_size([980.0, 680.0]),
        ..Default::default()
    };

    eframe::run_native(
        "LocalPC Agent",
        options,
        Box::new(|cc| Ok(Box::new(app::LocalPcAgent::new(cc)?))),
    )
}
