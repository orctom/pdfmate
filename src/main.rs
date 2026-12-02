// Hide the console window on Windows release builds (GUI app packaging).
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

fn main() -> eframe::Result<()> {
    env_logger::init();
    #[cfg(target_os = "macos")]
    pdfmate::macos_open_docs::install_open_docs_handler();
    // Files passed as launch arguments (double-click when not yet running).
    for arg in std::env::args().skip(1) {
        let path = std::path::PathBuf::from(arg);
        if path.exists() {
            pdfmate::macos_open_docs::queue_open_doc(path);
        }
    }
    let mut viewport = eframe::egui::ViewportBuilder::default();
    // Give eframe our icon: its AppTitleIconSetter re-applies the app icon
    // every frame until it sticks, which overrides LaunchServices flipping
    // freshly launched ad-hoc apps to the generic egui icon.
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(icon);
    }
    #[cfg(target_os = "macos")]
    {
        viewport = viewport
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(false);
    }
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    eframe::run_native(
        "PdfMate",
        options,
        Box::new(|cc| Ok(Box::new(pdfmate::app::PdfMateApp::new(cc)))),
    )
}
