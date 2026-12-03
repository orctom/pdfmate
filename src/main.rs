// Hide the console window on Windows release builds (GUI app packaging).
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

fn main() -> eframe::Result<()> {
    env_logger::init();
    #[cfg(target_os = "macos")]
    pdfmate::macos_open_docs::queue_launch_argument_paths();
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
    let app_creator: eframe::AppCreator<'_> =
        Box::new(|cc| Ok(Box::new(pdfmate::app::PdfMateApp::new(cc))));

    #[cfg(target_os = "macos")]
    {
        // Build the event loop ourselves so the app delegate's open-document
        // handlers can be installed *before* the loop starts. A document
        // opened at launch (Finder double-click) is delivered while AppKit is
        // finishing launching, before the first `update` call.
        let event_loop =
            winit::event_loop::EventLoop::<eframe::UserEvent>::with_user_event().build()?;
        pdfmate::macos_open_docs::install_open_document_handlers();
        let mut app = eframe::create_native("PdfMate", options, app_creator, &event_loop);
        event_loop.run_app(&mut app)?;
        Ok(())
    }

    #[cfg(not(target_os = "macos"))]
    {
        eframe::run_native("PdfMate", options, app_creator)
    }
}
