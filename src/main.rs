// Hide the console window on Windows release builds (GUI app packaging).
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

fn main() -> eframe::Result<()> {
    env_logger::init();
    let mut viewport = eframe::egui::ViewportBuilder::default();
    #[cfg(target_os = "macos")]
    {
        viewport = viewport
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false);
    }
    let options = eframe::NativeOptions {
        follow_system_theme: false,
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "PdfMate",
        options,
        Box::new(|cc| Box::new(pdfmate::app::PdfMateApp::new(cc))),
    )
}
