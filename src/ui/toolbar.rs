use eframe::egui;

pub struct ToolbarAction {
    pub open: bool,
    pub zoom_in: bool,
    pub zoom_out: bool,
    pub fit_width: bool,
    pub retry_failed: bool,
    pub toggle_toc: bool,
}

pub fn show_toolbar(
    ui: &mut egui::Ui,
    page_info: Option<(usize, usize)>,
    zoom: f32,
    has_failed: bool,
) -> ToolbarAction {
    let mut action = ToolbarAction {
        open: false,
        zoom_in: false,
        zoom_out: false,
        fit_width: false,
        retry_failed: false,
        toggle_toc: false,
    };

    ui.horizontal(|ui| {
        if ui.button("Open PDF").clicked() {
            action.open = true;
        }
        if ui.button("TOC").clicked() {
            action.toggle_toc = true;
        }
        ui.separator();
        if ui.button("-").clicked() {
            action.zoom_out = true;
        }
        ui.label(format!("{:.0}%", zoom * 100.0));
        if ui.button("+").clicked() {
            action.zoom_in = true;
        }
        if ui.button("Fit Width").clicked() {
            action.fit_width = true;
        }
        if has_failed && ui.button("Retry failed").clicked() {
            action.retry_failed = true;
        }
        ui.separator();
        if let Some((current, total)) = page_info {
            ui.label(format!("Page {current} / {total}"));
        } else {
            ui.label("No document");
        }
    });

    action
}
