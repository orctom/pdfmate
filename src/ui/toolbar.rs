use crate::state::ThemePreference;
use crate::ui::icons::{self, Icon};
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

fn icon_btn(ui: &mut egui::Ui, icon: Icon, tooltip: &str) -> egui::Response {
    icons::icon_button(ui, icon, tooltip)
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
            ThemePreference::Light => "日间",
            ThemePreference::Dark => "夜间",
            ThemePreference::EyeCare => "护眼",
        };
        let theme_icon = match theme {
            ThemePreference::Light => Icon::Sun,
            ThemePreference::Dark => Icon::Moon,
            ThemePreference::EyeCare => Icon::Eye,
        };
        let combo_resp = egui::ComboBox::from_id_source("status_theme_combo")
            .selected_text(format!("   {theme_label}"))
            .width(96.0)
            .show_ui(ui, |ui| {
                ui.set_min_width(232.0); // 3 cards (72) + 2 gaps (8)
                for (label, pref, icon) in [
                    ("日间", ThemePreference::Light, Icon::Sun),
                    ("夜间", ThemePreference::Dark, Icon::Moon),
                    ("护眼", ThemePreference::EyeCare, Icon::Eye),
                ] {
                    let selected = theme == pref;
                    // Option card: icon + label on one row, vertically
                    // centered; the icon slot (with side padding) plus the
                    // text slot span the full card width.
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(72.0, 30.0), egui::Sense::click());
                    let resp = resp.on_hover_cursor(egui::CursorIcon::Default);
                    let interact = ui.style().interact(&resp);
                    let bg = if selected {
                        ui.visuals().selection.bg_fill
                    } else if resp.hovered() {
                        interact.weak_bg_fill
                    } else {
                        egui::Color32::TRANSPARENT
                    };
                    ui.painter().rect_filled(rect, 4.0, bg);
                    let color = if selected {
                        ui.visuals().selection.stroke.color
                    } else {
                        ui.visuals().text_color()
                    };
                    let icon_w = 18.0;
                    let icon_pad = 8.0;
                    let icon_rect = egui::Rect::from_center_size(
                        egui::pos2(rect.left() + icon_pad + icon_w / 2.0, rect.center().y),
                        egui::vec2(icon_w, icon_w),
                    );
                    icons::draw(ui.painter(), icon, icon_rect, color);
                    let text_slot = egui::Rect::from_min_max(
                        egui::pos2(rect.left() + icon_pad + icon_w + icon_pad, rect.top()),
                        egui::pos2(rect.right(), rect.bottom()),
                    );
                    ui.painter().text(
                        egui::pos2(text_slot.center().x, rect.center().y),
                        egui::Align2::CENTER_CENTER,
                        label,
                        egui::FontId::proportional(13.0),
                        color,
                    );
                    if resp.clicked() {
                        action.theme_selected = Some(pref);
                    }
                }
            });
        // Icon next to the selected theme on the combobox button itself.
        {
            let button_rect = combo_resp.response.rect;
            let icon_rect = egui::Rect::from_center_size(
                egui::pos2(button_rect.left() + 11.0, button_rect.center().y),
                egui::vec2(14.0, 14.0),
            );
            icons::draw(
                ui.painter(),
                theme_icon,
                icon_rect,
                ui.visuals().text_color(),
            );
        }

        // Right side: zoom controls + search (right-aligned)
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            // Search: next/prev buttons at rightmost, search box left of them (fix 3)
            if icon_btn(ui, Icon::ChevronDown, "下一条").clicked() {
                action.search_next = true;
            }
            if icon_btn(ui, Icon::ChevronUp, "上一条").clicked() {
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

            if has_failed && icon_btn(ui, Icon::Retry, "重试失败页").clicked() {
                action.retry_failed = true;
            }
            if icon_btn(ui, Icon::FitWidth, "适应宽度").clicked() {
                action.fit_width = true;
            }
            if icon_btn(ui, Icon::ZoomIn, "放大").clicked() {
                action.zoom_in = true;
            }
            ui.label(format!("{:.0}%", zoom * 100.0));
            if icon_btn(ui, Icon::ZoomOut, "缩小").clicked() {
                action.zoom_out = true;
            }
        });
    });

    // Center page controls. Use an Area anchored at the exact bar center so the
    // group width can change without shifting away from the center line.
    egui::Area::new(egui::Id::new("status_page_nav"))
        .order(egui::Order::Middle)
        .fixed_pos(bar_rect.center())
        .pivot(egui::Align2::CENTER_CENTER)
        .interactable(true)
        .show(ui.ctx(), |ui| {
            ui.horizontal(|ui| {
                if let Some((current, total_pages)) = page_info {
                    if icon_btn(ui, Icon::FirstPage, "第一页").clicked() {
                        action.first_page = true;
                    }
                    if icon_btn(ui, Icon::PrevPage, "上一页").clicked() {
                        action.prev_page = true;
                    }

                    let resp = ui.add(
                        egui::TextEdit::singleline(page_input)
                            .desired_width(56.0)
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

                    if icon_btn(ui, Icon::NextPage, "下一页").clicked() {
                        action.next_page = true;
                    }
                    if icon_btn(ui, Icon::LastPage, "最后一页").clicked() {
                        action.last_page = true;
                    }
                } else {
                    ui.label("无文档");
                }
            });
        });

    action
}
