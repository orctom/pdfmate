use eframe::egui;

pub struct ToolbarAction {
    pub zoom_in: bool,
    pub zoom_out: bool,
    pub fit_width: bool,
    pub retry_failed: bool,
    pub toggle_toc: bool,
    pub search_prev: bool,
    pub search_next: bool,
}

pub fn show_toolbar(
    ui: &mut egui::Ui,
    page_info: Option<(usize, usize)>,
    zoom: f32,
    has_failed: bool,
    search_input: &mut String,
    search_status: &str,
) -> ToolbarAction {
    let mut action = ToolbarAction {
        zoom_in: false,
        zoom_out: false,
        fit_width: false,
        retry_failed: false,
        toggle_toc: false,
        search_prev: false,
        search_next: false,
    };

    ui.horizontal(|ui| {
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
        let response = ui.add(
            egui::TextEdit::singleline(search_input)
                .hint_text("Search")
                .desired_width(220.0),
        );
        if response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            if ui.input(|i| i.modifiers.shift) {
                action.search_prev = true;
            } else {
                action.search_next = true;
            }
        }
        if ui.button("Prev").clicked() {
            action.search_prev = true;
        }
        if ui.button("Next").clicked() {
            action.search_next = true;
        }
        if !search_status.is_empty() {
            ui.label(search_status);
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
