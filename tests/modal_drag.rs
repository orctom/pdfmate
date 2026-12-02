//! Headless reproduction of the cert-info modal drag deadlock.

use eframe::egui::{self, Color32, Pos2, Rect, Vec2};

fn frame(ctx: &egui::Context, t: f64, pos: &mut Pos2, events: Vec<egui::Event>) {
    let modal_id = egui::Id::unique("stamp_info_modal");
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1024.0, 768.0))),
        time: Some(t),
        events,
        ..Default::default()
    };
    let mut out_pass = ctx.run_pass(input, |ctx| {
        let margins = egui::Frame::popup(&ctx.global_style())
            .total_margin()
            .sum()
            .x;
        egui::Modal::new(modal_id)
            .backdrop_color(Color32::from_black_alpha(96))
            .area(
                egui::Area::new(modal_id)
                    .kind(egui::UiKind::Modal)
                    .order(egui::Order::Foreground)
                    .sense(egui::Sense::hover())
                    .interactable(true)
                    .current_pos(*pos),
            )
            .show(ctx, |ui| {
                ui.set_min_width(680.0 - margins);
                // Title bar: title as a drag-sensed button + close button.
                let header = ui.horizontal(|ui| {
                    let avail = ui.available_width() - 44.0;
                    let title = ui.add(
                        egui::Button::new(egui::RichText::new("证书信息").heading().strong())
                            .frame(false)
                            .sense(egui::Sense::drag())
                            .min_size(egui::vec2(avail, 24.0)),
                    );
                    if title.dragged() {
                        *pos += title.drag_delta();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new("✕")
                                    .min_size(egui::vec2(24.0, 22.0))
                                    .sense(egui::Sense::click()),
                            )
                            .clicked()
                        {
                            // close flag would be set here
                        }
                    });
                });
                let _ = header;
                ui.separator();
            });
    });
    out_pass.textures_delta.clear();
}

fn pointer_event(pos: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::default(),
    }
}

#[test]
fn modal_open_idle_does_not_deadlock() {
    let ctx = egui::Context::default();
    let mut t = 0.0f64;
    let mut pos = Pos2::new(172.0, 184.0);
    for i in 0..12 {
        frame(&ctx, t, &mut pos, vec![]);
        t += 0.016;
        let _ = i;
    }
}

#[test]
fn modal_drag_does_not_crash() {
    let ctx = egui::Context::default();
    let mut t = 0.0f64;
    let mut pos = Pos2::new(172.0, 184.0);
    let default_pos = pos;

    // Idle frames to open the modal.
    for _ in 0..3 {
        frame(&ctx, t, &mut pos, vec![]);
        t += 0.016;
    }

    // Locate the modal and aim at its header.
    let modal_id = egui::Id::unique("stamp_info_modal");
    let rect = ctx
        .memory(|m| m.area_rect(modal_id))
        .expect("modal area should exist");
    let start = Pos2::new(rect.left() + 100.0, rect.top() + 15.0);

    // Hover over the header, then press once.
    frame(&ctx, t, &mut pos, vec![egui::Event::PointerMoved(start)]);
    t += 0.016;
    frame(&ctx, t, &mut pos, vec![pointer_event(start, true)]);
    t += 0.016;

    // Drag in several steps (button held: only move events).
    for i in 1..=5 {
        let p = Pos2::new(start.x + 20.0 * i as f32, start.y + 6.0 * i as f32);
        frame(&ctx, t, &mut pos, vec![egui::Event::PointerMoved(p)]);
        t += 0.016;
    }

    // Release.
    frame(
        &ctx,
        t,
        &mut pos,
        vec![pointer_event(start + egui::vec2(100.0, 30.0), false)],
    );
    t += 0.016;
    frame(&ctx, t, &mut pos, vec![]);

    // The modal must have followed the drag (position stored and moved).
    let delta = pos - default_pos;
    assert!(
        (delta.x - 100.0).abs() < 25.0 && (delta.y - 30.0).abs() < 25.0,
        "modal should have followed the drag: delta = {delta:?}"
    );
}
