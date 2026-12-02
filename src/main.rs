// Hide the console window on Windows release builds (GUI app packaging).
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

/// Set the Dock icon at runtime from the embedded asset. macOS takes the
/// running app's icon from LaunchServices, whose cache can flip freshly
/// launched ad-hoc apps to a generic icon - setting it explicitly keeps it
/// stable (also applies to `cargo run` dev sessions).
#[cfg(target_os = "macos")]
fn set_macos_app_icon() {
    use objc2::AllocAnyThread;
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::{MainThreadMarker, NSData};

    const ICON: &[u8] = include_bytes!("../assets/icon.png");
    unsafe {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let data = NSData::with_bytes(ICON);
        let Some(icon) = NSImage::initWithData(NSImage::alloc(), &data) else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        app.setApplicationIconImage(Some(&icon));
    }
}

fn main() -> eframe::Result<()> {
    env_logger::init();
    #[cfg(target_os = "macos")]
    set_macos_app_icon();
    let mut viewport = eframe::egui::ViewportBuilder::default();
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
