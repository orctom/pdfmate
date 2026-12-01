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
    RotateCw,
    Close,
    Menu,
    Sun,
    Moon,
    Eye,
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
        Icon::RotateCw => {
            let r = 0.22 * s;
            let start = -std::f32::consts::FRAC_PI_2; // top
            let sweep = std::f32::consts::TAU * 0.78;
            let steps = 18;
            for i in 0..steps {
                let a0 = start + sweep * (i as f32 / steps as f32);
                let a1 = start + sweep * ((i + 1) as f32 / steps as f32);
                painter.line_segment(
                    [
                        egui::pos2(c.x + r * a0.cos(), c.y + r * a0.sin()),
                        egui::pos2(c.x + r * a1.cos(), c.y + r * a1.sin()),
                    ],
                    stroke,
                );
            }
            let end_a = start + sweep;
            let tip = egui::pos2(c.x + r * end_a.cos(), c.y + r * end_a.sin());
            let t = egui::vec2(end_a.cos(), end_a.sin());
            let n = egui::vec2(-end_a.sin(), end_a.cos());
            let ah = 0.10 * s;
            painter.line_segment([tip, tip - t * ah - n * ah * 0.7], stroke);
            painter.line_segment([tip, tip - t * ah + n * ah * 0.7], stroke);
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
        Icon::Sun => {
            painter.circle_stroke(c, 0.13 * s, stroke);
            for k in 0..8 {
                let angle = k as f32 * std::f32::consts::TAU / 8.0;
                let (ca, sa) = (angle.cos(), angle.sin());
                painter.line_segment(
                    [
                        egui::pos2(c.x + 0.20 * s * ca, c.y + 0.20 * s * sa),
                        egui::pos2(c.x + 0.29 * s * ca, c.y + 0.29 * s * sa),
                    ],
                    stroke,
                );
            }
        }
        Icon::Moon => {
            // Crescent outline: outer arc around the center + inner arc of an
            // offset circle, meeting at the two tips.
            let r_out = 0.27 * s;
            let tip_angle = 1.21; // radians (~69deg): where the crescent tips sit
            let steps = 20;
            let mut points: Vec<egui::Pos2> = Vec::new();
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let angle = tip_angle + (std::f32::consts::TAU - 2.0 * tip_angle) * t;
                points.push(egui::pos2(
                    c.x + r_out * angle.cos(),
                    c.y + r_out * angle.sin(),
                ));
            }
            let inner_center = egui::pos2(c.x + 0.217 * s, c.y);
            let r_in = 0.267 * s;
            let tip = points[0];
            let inner_tip = (tip.y - inner_center.y).atan2(tip.x - inner_center.x);
            // Walk the inner arc back from the lower tip to the upper tip so
            // the outline is a single continuous loop.
            let a0 = std::f32::consts::TAU - inner_tip;
            let a1 = inner_tip;
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let angle = a0 + (a1 - a0) * t;
                points.push(egui::pos2(
                    inner_center.x + r_in * angle.cos(),
                    inner_center.y + r_in * angle.sin(),
                ));
            }
            painter.add(Shape::Path(PathShape::line(points, stroke)));
        }
        Icon::Eye => {
            // Lens outline: two arcs meeting at the corners.
            let w = 0.30 * s;
            let bulge = 0.20 * s;
            let mut points: Vec<egui::Pos2> = Vec::new();
            let steps = 16;
            for i in 0..=steps {
                let t = i as f32 / steps as f32;
                let x = -w + 2.0 * w * t;
                let y = -bulge * (1.0 - (t * 2.0 - 1.0) * (t * 2.0 - 1.0));
                points.push(egui::pos2(c.x + x, c.y + y));
            }
            for i in (0..=steps).rev() {
                let t = i as f32 / steps as f32;
                let x = -w + 2.0 * w * t;
                let y = bulge * (1.0 - (t * 2.0 - 1.0) * (t * 2.0 - 1.0));
                points.push(egui::pos2(c.x + x, c.y + y));
            }
            painter.add(Shape::Path(PathShape::line(points, stroke)));
            painter.circle_stroke(c, 0.09 * s, stroke);
            painter.circle_filled(c, 0.045 * s, stroke.color);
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
