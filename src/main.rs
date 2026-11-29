fn main() -> eframe::Result<()> {
    env_logger::init();
    let options = eframe::NativeOptions::default();
    eframe::run_native(
        "PdfMate",
        options,
        Box::new(|_cc| Box::new(pdfmate::app::PdfMateApp::new())),
    )
}
