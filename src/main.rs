fn main() -> eframe::Result<()> {
    env_logger::init();
    let options = eframe::NativeOptions {
        follow_system_theme: false,
        ..Default::default()
    };
    eframe::run_native(
        "PdfMate",
        options,
        Box::new(|cc| Box::new(pdfmate::app::PdfMateApp::new(cc))),
    )
}
