use egui::containers::scroll_area::ScrollBarVisibility;
use egui::scroll_area::State;
use std::cell::Cell;

#[test]
fn original_app_flow_no_reset() {
    let ctx = egui::Context::default();
    let top_in_viewport = Cell::new(f32::NAN);

    fn frame(ui: &mut egui::Ui, anchor: Option<(f32, f32)>, content_h: f32, out: &Cell<f32>) {
        // anchor = (old_zoom, new_zoom) -> emulate app: read probe state, compute new_y, pass offset
        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::horizontal()
                .id_salt(("doc_scroll_h", 1u64))
                .animated(false)
                .auto_shrink([false, false])
                .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    let mut v_offset = None;
                    if let Some((old_z, new_z)) = anchor {
                        // FIXED: double-hash the salt like egui 0.38 does internally
                        let v_id = ui
                            .scope_id()
                            .with_salt(egui::IdSalt::new(egui::IdSalt::new((
                                "doc_scroll_v",
                                1u64,
                            ))));
                        println!("    anchor probe id={} (before v.show)", v_id.value());
                        let v_state = State::load(ui.ctx(), v_id).unwrap_or_default();
                        let current_y = v_state.unclamped_offset().y;
                        let ratio = new_z / old_z;
                        let half = ui.clip_rect().height() / 2.0;
                        let new_y = ((current_y + half) * ratio - half).max(0.0);
                        println!(
                            "  anchor calc: current_y={current_y} ratio={ratio} new_y={new_y}"
                        );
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
                        out.set(rect.top() - ui.clip_rect().top());
                    });
                });
        });
    }

    // scroll phase (zoom 1.0, content 40000): warm via forced offsets
    for y in [10000.0f32, 33535.0] {
        let mut f = ctx.run_ui(egui::RawInput::default(), |ui| {
            // emulate a plain frame; use anchor-style forced offset path:
            egui::CentralPanel::default().show(ui, |ui| {
                egui::ScrollArea::horizontal()
                    .id_salt(("doc_scroll_h", 1u64))
                    .animated(false)
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        let probe = ui.make_persistent_id(("doc_scroll_v", 1u64));
                        let ystate = State::load(ui.ctx(), probe).map(|s| s.unclamped_offset().y);
                        println!("    warm load probe(before show): {ystate:?} id={}", probe.value());
                        let v_out = egui::ScrollArea::vertical()
                            .id_salt(("doc_scroll_v", 1u64))
                            .animated(false)
                            .auto_shrink([false, false])
                            .vertical_scroll_offset(y)
                            .show(ui, |ui| {
                                let (rect, _) = ui.allocate_exact_size(
                                    egui::Vec2::new(600.0, 40000.0),
                                    egui::Sense::hover(),
                                );
                                top_in_viewport.set(rect.top() - ui.clip_rect().top());
                            });
                        println!(
                            "    area real id={} probe={} equal={} area.state.y={:.1} closure_scope={}",
                            v_out.id.value(),
                            probe.value(),
                            v_out.id == probe,
                            v_out.state.unclamped_offset().y,
                            ui.scope_id().value()
                        );
                    });
            });
        });
        f.textures_delta.clear();
        println!(
            "scroll warm y={y}: top_in_viewport={}",
            top_in_viewport.get()
        );
    }

    // ZOOM frame (old app flow): content height scales 40000 -> 44000 (zoom 1.1)
    let mut f = ctx.run_ui(egui::RawInput::default(), |ui| {
        frame(ui, Some((1.0, 1.1)), 44000.0, &top_in_viewport)
    });
    f.textures_delta.clear();
    println!("zoom frame: top_in_viewport={}", top_in_viewport.get());

    let mut f = ctx.run_ui(egui::RawInput::default(), |ui| {
        frame(ui, None, 44000.0, &top_in_viewport)
    });
    f.textures_delta.clear();
    println!("next frame: top_in_viewport={}", top_in_viewport.get());
}
