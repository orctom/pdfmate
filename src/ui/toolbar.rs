use crate::state::ThemePreference;
use eframe::egui;

pub struct BottomBarAction {
    pub zoom_in: bool,
    pub zoom_out: bool,
    pub fit_width: bool,
    pub retry_failed: bool,
    pub search_prev: bool,
    pub search_next: bool,
    pub jump_to_page: Option<usize>,
    pub first_page: bool,
    pub prev_page: bool,
    pub next_page: bool,
    pub last_page: bool,
    pub theme_selected: Option<ThemePreference>,
}

fn icon_btn(ui: &mut egui::Ui, icon: &str, tooltip: &str) -> egui::Response {
    ui.add(egui::Button::new(icon))
        .on_hover_text(tooltip)
        .on_hover_cursor(egui::CursorIcon::Default)
}

#[allow(clippy::too_many_arguments)]
pub fn show_bottom_bar(
    ui: &mut egui::Ui,
    page_info: Option<(usize, usize)>,
    zoom: f32,
    has_failed: bool,
    search_input: &mut String,
    search_status: &str,
    page_input: &mut String,
    theme: ThemePreference,
) -> BottomBarAction {
    let mut action = BottomBarAction {
        zoom_in: false,
        zoom_out: false,
        fit_width: false,
        retry_failed: false,
        search_prev: false,
        search_next: false,
        jump_to_page: None,
        first_page: false,
        prev_page: false,
        next_page: false,
        last_page: false,
        theme_selected: None,
    };

    let full_width = ui.available_width();
    let bar_rect = ui.max_rect();
    ui.horizontal(|ui| {
        ui.set_min_width(full_width);

        let theme_label = match theme {
            ThemePreference::System => "跟随系统",
            ThemePreference::Light => "日间",
            ThemePreference::Dark => "夜间",
        };
        egui::ComboBox::from_id_source("status_theme_combo")
            .selected_text(theme_label)
            .width(90.0)
            .show_ui(ui, |ui| {
                for (label, pref) in [
                    ("跟随系统", ThemePreference::System),
                    ("日间", ThemePreference::Light),
                    ("夜间", ThemePreference::Dark),
                ] {
                    if ui
                        .selectable_label(theme == pref, label)
                        .on_hover_cursor(egui::CursorIcon::Default)
                        .clicked()
                    {
                        action.theme_selected = Some(pref);
                    }
                }
            });

        // Right side: zoom controls + search (right-aligned)
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // Search: next/prev buttons at rightmost, search box left of them (fix 3)
            if icon_btn(ui, "▼", "下一条").clicked() {
                action.search_next = true;
            }
            if icon_btn(ui, "▲", "上一条").clicked() {
                action.search_prev = true;
            }
            let response = ui.add(
                egui::TextEdit::singleline(search_input)
                    .hint_text("搜索")
                    .desired_width(200.0),
            );
            let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if enter {
                if ui.input(|i| i.modifiers.shift) {
                    action.search_prev = true;
                } else {
                    action.search_next = true;
                }
            }
            if !search_status.is_empty() {
                ui.label(search_status);
            }

            ui.add_space(16.0);

            if has_failed && icon_btn(ui, "⟳", "重试失败页").clicked() {
                action.retry_failed = true;
            }
            if icon_btn(ui, "⤢", "适应宽度").clicked() {
                action.fit_width = true;
            }
            if icon_btn(ui, "＋", "放大").clicked() {
                action.zoom_in = true;
            }
            ui.label(format!("{:.0}%", zoom * 100.0));
            if icon_btn(ui, "－", "缩小").clicked() {
                action.zoom_out = true;
            }
        });
    });

    // Center page controls (fix 4)
    let center_rect = egui::Rect::from_center_size(
        egui::pos2(bar_rect.center().x, bar_rect.center().y),
        egui::vec2(320.0, bar_rect.height()),
    );
    ui.allocate_ui_at_rect(center_rect, |ui| {
        ui.with_layout(
            egui::Layout::from_main_dir_and_cross_align(
                egui::Direction::LeftToRight,
                egui::Align::Center,
            )
            .with_main_align(egui::Align::Center),
            |ui| {
                if let Some((current, total_pages)) = page_info {
                    if icon_btn(ui, "⏮", "第一页").clicked() {
                        action.first_page = true;
                    }
                    if icon_btn(ui, "◀", "上一页").clicked() {
                        action.prev_page = true;
                    }

                    let dark = ui.visuals().dark_mode;
                    let old_extreme_bg = ui.visuals().extreme_bg_color;
                    let old_text = ui.visuals().override_text_color;
                    if dark {
                        ui.visuals_mut().extreme_bg_color = egui::Color32::from_rgb(255, 245, 200);
                        ui.visuals_mut().override_text_color =
                            Some(egui::Color32::from_rgb(30, 30, 30));
                    }
                    let resp = ui.add(
                        egui::TextEdit::singleline(page_input)
                            .desired_width(56.0)
                            .horizontal_align(egui::Align::Center),
                    );
                    if dark {
                        ui.visuals_mut().extreme_bg_color = old_extreme_bg;
                        ui.visuals_mut().override_text_color = old_text;
                    }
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

                    if icon_btn(ui, "▶", "下一页").clicked() {
                        action.next_page = true;
                    }
                    if icon_btn(ui, "⏭", "最后一页").clicked() {
                        action.last_page = true;
                    }
                } else {
                    ui.label("无文档");
                }
            },
        );
    });

    action
}
