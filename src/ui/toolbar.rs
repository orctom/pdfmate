use eframe::egui;

pub struct BottomBarAction {
    pub zoom_in: bool,
    pub zoom_out: bool,
    pub fit_width: bool,
    pub retry_failed: bool,
    pub search_prev: bool,
    pub search_next: bool,
    pub jump_to_page: Option<usize>,
}

pub fn show_bottom_bar(
    ui: &mut egui::Ui,
    page_info: Option<(usize, usize)>,
    zoom: f32,
    has_failed: bool,
    search_input: &mut String,
    search_status: &str,
    page_input: &mut String,
) -> BottomBarAction {
    let mut action = BottomBarAction {
        zoom_in: false,
        zoom_out: false,
        fit_width: false,
        retry_failed: false,
        search_prev: false,
        search_next: false,
        jump_to_page: None,
    };

    let full_width = ui.available_width();
    let bar_rect = ui.max_rect();
    ui.horizontal(|ui| {
        ui.set_min_width(full_width);

        // Right side: zoom controls + search (right-aligned)
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let response = ui.add(
                egui::TextEdit::singleline(search_input)
                    .hint_text("Search")
                    .desired_width(220.0),
            );
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if enter {
                if ui.input(|i| i.modifiers.shift) {
                    action.search_prev = true;
                } else {
                    action.search_next = true;
                }
            }
            if ui.button("Next").clicked() {
                action.search_next = true;
            }
            if ui.button("Prev").clicked() {
                action.search_prev = true;
            }
            if !search_status.is_empty() {
                ui.label(search_status);
            }

            ui.add_space(16.0);

            if has_failed && ui.button("Retry failed").clicked() {
                action.retry_failed = true;
            }
            if ui.button("Fit Width").clicked() {
                action.fit_width = true;
            }
            if ui.button("+").clicked() {
                action.zoom_in = true;
            }
            ui.label(format!("{:.0}%", zoom * 100.0));
            if ui.button("-").clicked() {
                action.zoom_out = true;
            }
        });
    });

    // Center page indicator overlaid at true center of the bar
    let center_rect = egui::Rect::from_center_size(
        egui::pos2(bar_rect.center().x, bar_rect.center().y),
        egui::vec2(220.0, bar_rect.height()),
    );
    ui.allocate_ui_at_rect(center_rect, |ui| {
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add_space((ui.available_width() - 160.0).max(0.0) / 2.0);
            if let Some((current, total_pages)) = page_info {
                let resp = ui.add(
                    egui::TextEdit::singleline(page_input)
                        .desired_width(52.0)
                        .horizontal_align(egui::Align::Center),
                );
                if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    if let Ok(p) = page_input.trim().parse::<usize>() {
                        if p >= 1 && p <= total_pages {
                            action.jump_to_page = Some(p - 1);
                        }
                    }
                    page_input.clear();
                    page_input.push_str(&current.to_string());
                }
                if !resp.has_focus() && page_input != &current.to_string() {
                    page_input.clear();
                    page_input.push_str(&current.to_string());
                }
                ui.label(format!("/ {total_pages}"));
            } else {
                ui.label("No document");
            }
        });
    });

    action
}
