mod app;
mod cache;
mod engine;
mod task;
mod ui;
mod util;

fn main() -> eframe::Result<()> {
    env_logger::init();
    let options = eframe::NativeOptions::default();
    eframe::run_native(
        "PdfMate",
        options,
        Box::new(|_cc| Box::new(app::PdfMateApp::new())),
    )
}
