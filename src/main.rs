#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod app;
mod memory;
mod monitor;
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
        Box::new(|cc| Ok(Box::new(app::LocalPcAgent::new(cc)))),
    )
}
