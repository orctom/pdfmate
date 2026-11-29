use eframe::egui;

pub struct ToolbarAction {
    pub open: bool,
    pub zoom_in: bool,
    pub zoom_out: bool,
    pub fit_width: bool,
    pub retry_failed: bool,
    pub toggle_toc: bool,
    pub open_recent: Option<String>,
    pub clear_recent: bool,
    pub remove_missing_recent: bool,
    pub search_submit: bool,
    pub search_prev: bool,
    pub search_next: bool,
    pub print: bool,
}

pub fn show_toolbar(
    ui: &mut egui::Ui,
    page_info: Option<(usize, usize)>,
    zoom: f32,
    has_failed: bool,
    recent_files: &[String],
    search_input: &mut String,
    search_status: &str,
) -> ToolbarAction {
    let mut action = ToolbarAction {
        open: false,
        zoom_in: false,
        zoom_out: false,
        fit_width: false,
        retry_failed: false,
        toggle_toc: false,
        open_recent: None,
        clear_recent: false,
        remove_missing_recent: false,
        search_submit: false,
        search_prev: false,
        search_next: false,
        print: false,
    };

    ui.horizontal(|ui| {
        if ui.button("Open PDF").clicked() {
            action.open = true;
        }
        ui.menu_button("Recent", |ui| {
            if recent_files.is_empty() {
                ui.label("No recent files");
            } else {
                for path in recent_files {
                    let label = std::path::Path::new(path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(path);
                    let exists = std::path::Path::new(path).exists();
                    let text = if exists {
                        label.to_string()
                    } else {
                        format!("{label} (missing)")
                    };
                    if ui.add_enabled(exists, egui::Button::new(text)).clicked() {
                        action.open_recent = Some(path.clone());
                        ui.close_menu();
                    }
                }
                ui.separator();
                if ui.button("Remove missing").clicked() {
                    action.remove_missing_recent = true;
                    ui.close_menu();
                }
                if ui.button("Clear recent").clicked() {
                    action.clear_recent = true;
                    ui.close_menu();
                }
            }
        });
        if ui.button("TOC").clicked() {
            action.toggle_toc = true;
        }
        if ui
            .add_enabled(page_info.is_some(), egui::Button::new("Print"))
            .clicked()
        {
            action.print = true;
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
