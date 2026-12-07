//! egui 0.38 regression: `ScrollArea` persists its `State` under a DOUBLE-hashed salt
//! (`scope.with_salt(IdSalt::new(IdSalt::new(salt)))`), because `begin()` passes the
//! already-hashed `IdSalt` through `make_persistent_id`. Reading the scroll state with
//! `ui.make_persistent_id(tuple)` therefore addresses a foreign id (offset always 0),
//! which made the zoom anchor compute `new_y` from 0 and jump to page 1.
//!
//! This test pins the correct id derivation: the state read on the zoom-anchor frame
//! must observe the offset written on previous frames.

use egui::containers::scroll_area::ScrollBarVisibility;
use egui::scroll_area::State;
use std::cell::Cell;

fn scroll_area_state_id(ui: &egui::Ui, salt: (&str, u64)) -> egui::Id {
    ui.scope_id()
        .with_salt(egui::IdSalt::new(egui::IdSalt::new(salt)))
}

#[test]
fn anchor_reads_previous_offset() {
    let ctx = egui::Context::default();
    let loaded_current_y = Cell::new(f32::NAN);
    let top_in_viewport = Cell::new(f32::NAN);

    fn frame(
        ui: &mut egui::Ui,
        anchor: Option<f32>,
        content_h: f32,
        loaded_current_y: &Cell<f32>,
        top_in_viewport: &Cell<f32>,
    ) {
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::horizontal()
                .id_salt(("doc_scroll_h", 1u64))
                .animated(false)
                .auto_shrink([false, false])
                .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    let mut v_offset = None;
                    if let Some(_new_y_hint) = anchor {
                        // The app reads the previous offset BEFORE creating the area:
                        let v_id = scroll_area_state_id(ui, ("doc_scroll_v", 1u64));
                        let current_y = State::load(ui.ctx(), v_id)
                            .map(|s| s.unclamped_offset().y)
                            .unwrap_or(0.0);
                        loaded_current_y.set(current_y);
                        // anchor math (center mode, ratio 1.1, viewport half=400):
                        let half = ui.clip_rect().height() / 2.0;
                        let new_y = ((current_y + half) * 1.1 - half).max(0.0);
                        v_offset = Some(new_y);
                    }
                    let mut v_scroll = egui::ScrollArea::vertical()
                        .id_salt(("doc_scroll_v", 1u64))
                        .animated(false)
                        .auto_shrink([false, false]);
                    if let Some(y) = v_offset {
                        v_scroll = v_scroll.vertical_scroll_offset(y);
                    }
                    v_scroll.show(ui, |ui| {
                        let (rect, _) = ui.allocate_exact_size(
                            egui::Vec2::new(600.0, content_h),
                            egui::Sense::hover(),
                        );
                        top_in_viewport.set(rect.top() - ui.clip_rect().top());
                    });
                });
        });
    }

    // Simulate the user having scrolled to 33535 (via forced offsets like the app's restore path).
    for y in [10_000.0f32, 33_535.0] {
        let mut f = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt(("doc_scroll_h", 1u64))
                    .animated(false)
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt(("doc_scroll_v", 1u64))
                            .animated(false)
                            .auto_shrink([false, false])
                            .vertical_scroll_offset(y)
                            .show(ui, |ui| {
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::Vec2::new(600.0, 40_000.0),
                                    egui::Sense::hover(),
                                );
                                top_in_viewport.set(rect.top() - ui.clip_rect().top());
                            });
                    });
            });
        });
        f.textures_delta.clear();
    }

    // Zoom-anchor frame at content height 44_000 (zoom 1.1x)
    let mut f = ctx.run_ui(egui::RawInput::default(), |ui| {
        frame(ui, Some(0.0), 44_000.0, &loaded_current_y, &top_in_viewport)
    });
    f.textures_delta.clear();
    let current_y_on_anchor = loaded_current_y.get();

    assert!(
        (current_y_on_anchor - 33_535.0).abs() < 50.0,
        "zoom anchor must read the real previous offset, got {current_y_on_anchor}"
    );
}
