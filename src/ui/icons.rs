//! Painter-drawn vector icons used across the UI.
//!
//! Icons are stroked with thin lines so they stay crisp at any DPI, unlike
//! emoji glyphs whose look depends on the platform font stack.

use eframe::egui;
use eframe::epaint::{PathShape, Shape, Stroke};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    FirstPage,
    PrevPage,
    NextPage,
    LastPage,
    ChevronUp,
    ChevronDown,
    ChevronLeft,
    ChevronRight,
    Retry,
    FitWidth,
    ZoomIn,
    ZoomOut,
    Close,
    Menu,
}

/// Standard icon button with hover/press feedback and a tooltip.
pub fn icon_button(ui: &mut egui::Ui, icon: Icon, tooltip: &str) -> egui::Response {
    sized_icon_button(ui, icon, egui::vec2(24.0, 22.0), tooltip)
}

/// Icon button with an explicit size (for compact spots like the tab bar).
pub fn sized_icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    size: egui::Vec2,
    tooltip: &str,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let style = ui.style().interact(&resp);
    if resp.is_pointer_button_down_on() {
        ui.painter().rect_filled(rect, 4.0, style.bg_fill);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, 4.0, style.weak_bg_fill);
    }
    draw(ui.painter(), icon, rect, style.fg_stroke.color);
    resp.on_hover_text(tooltip)
        .on_hover_cursor(egui::CursorIcon::Default)
}

/// Draw an icon centered in `rect`.
pub fn draw(painter: &egui::Painter, icon: Icon, rect: egui::Rect, color: egui::Color32) {
    let c = rect.center();
    let s = rect.width().min(rect.height());
    let stroke = Stroke::new((s * 0.085).clamp(1.2, 2.2), color);
    let p = move |dx: f32, dy: f32| egui::pos2(c.x + dx * s, c.y + dy * s);

    match icon {
        Icon::ChevronLeft => chevron(
            painter,
            stroke,
            p(0.02, -0.26),
            p(-0.24, 0.0),
            p(0.02, 0.26),
        ),
        Icon::ChevronRight => chevron(
            painter,
            stroke,
            p(-0.02, -0.26),
            p(0.24, 0.0),
            p(-0.02, 0.26),
        ),
        Icon::ChevronUp => chevron(
            painter,
            stroke,
            p(-0.26, 0.02),
            p(0.0, -0.24),
            p(0.26, 0.02),
        ),
        Icon::ChevronDown => chevron(
            painter,
            stroke,
            p(-0.26, -0.02),
            p(0.0, 0.24),
            p(0.26, -0.02),
        ),
        Icon::PrevPage => chevron(
            painter,
            stroke,
            p(0.02, -0.26),
            p(-0.24, 0.0),
            p(0.02, 0.26),
        ),
        Icon::NextPage => chevron(
            painter,
            stroke,
            p(-0.02, -0.26),
            p(0.24, 0.0),
            p(-0.02, 0.26),
        ),
        Icon::FirstPage => {
            painter.line_segment([p(-0.30, -0.26), p(-0.30, 0.26)], stroke);
            chevron(
                painter,
                stroke,
                p(0.24, -0.26),
                p(-0.06, 0.0),
                p(0.24, 0.26),
            );
        }
        Icon::LastPage => {
            painter.line_segment([p(0.30, -0.26), p(0.30, 0.26)], stroke);
            chevron(
                painter,
                stroke,
                p(-0.24, -0.26),
                p(0.06, 0.0),
                p(-0.24, 0.26),
            );
        }
        Icon::Retry => {
            let radius = 0.26 * s;
            let start = -0.25 * std::f32::consts::TAU;
            let end = 0.88 * std::f32::consts::TAU;
            let points: Vec<egui::Pos2> = (0..=24)
                .map(|i| {
                    let t = i as f32 / 24.0;
                    let angle = start + (end - start) * t;
                    egui::pos2(c.x + radius * angle.cos(), c.y + radius * angle.sin())
                })
                .collect();
            painter.add(Shape::Path(PathShape::line(points, stroke)));
            // Arrow head at the end of the arc, pointing along the rotation.
            let (hx, hy) = (end.cos(), end.sin());
            let tip = egui::pos2(c.x + radius * hx, c.y + radius * hy);
            let tangent = end + 0.5 * std::f32::consts::PI;
            arrow_head(painter, tip, tangent, 0.16 * s, stroke);
        }
        Icon::FitWidth => {
            painter.line_segment([p(-0.32, -0.24), p(-0.32, 0.24)], stroke);
            painter.line_segment([p(0.32, -0.24), p(0.32, 0.24)], stroke);
            painter.line_segment([p(-0.16, 0.0), p(0.16, 0.0)], stroke);
            arrow_head(
                painter,
                p(-0.16, 0.0),
                std::f32::consts::PI,
                0.12 * s,
                stroke,
            );
            arrow_head(painter, p(0.16, 0.0), 0.0, 0.12 * s, stroke);
        }
        Icon::ZoomIn | Icon::ZoomOut => {
            let lens = egui::pos2(c.x - 0.06 * s, c.y - 0.06 * s);
            painter.circle_stroke(lens, 0.20 * s, stroke);
            painter.line_segment(
                [
                    egui::pos2(lens.x + 0.15 * s, lens.y + 0.15 * s),
                    p(0.30, 0.30),
                ],
                stroke,
            );
            painter.line_segment(
                [
                    egui::pos2(lens.x - 0.09 * s, lens.y),
                    egui::pos2(lens.x + 0.09 * s, lens.y),
                ],
                stroke,
            );
            if icon == Icon::ZoomIn {
                painter.line_segment(
                    [
                        egui::pos2(lens.x, lens.y - 0.09 * s),
                        egui::pos2(lens.x, lens.y + 0.09 * s),
                    ],
                    stroke,
                );
            }
        }
        Icon::Close => {
            painter.line_segment([p(-0.20, -0.20), p(0.20, 0.20)], stroke);
            painter.line_segment([p(0.20, -0.20), p(-0.20, 0.20)], stroke);
        }
        Icon::Menu => {
            for dy in [-0.16f32, 0.0, 0.16] {
                painter.line_segment([p(-0.26, dy), p(0.26, dy)], stroke);
            }
        }
    }
}

fn chevron(painter: &egui::Painter, stroke: Stroke, a: egui::Pos2, b: egui::Pos2, c: egui::Pos2) {
    painter.add(Shape::Path(PathShape::line(vec![a, b, c], stroke)));
}

/// Two short lines forming a V whose tip sits on `tip`, pointing along
/// `direction` (radians).
fn arrow_head(painter: &egui::Painter, tip: egui::Pos2, direction: f32, size: f32, stroke: Stroke) {
    for delta in [2.35f32, -2.35] {
        let angle = direction + delta;
        painter.line_segment(
            [
                tip,
                egui::pos2(tip.x + size * angle.cos(), tip.y + size * angle.sin()),
            ],
            stroke,
        );
    }
}
