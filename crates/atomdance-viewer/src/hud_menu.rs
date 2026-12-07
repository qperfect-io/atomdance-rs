// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

use atomdance_scene::{Hud, HudClock, HudCorner, HudGantt, HudMinimap, HudProgress};

/// An egui menu that turns the HUD parts (clock, progress bar, minimap, Gantt
/// strip) on and off and places them. Returns true when `hud` changed, so the
/// caller can write it back with [`Scene::set_hud`](atomdance_scene::Scene::set_hud).
///
/// ```no_run
/// # fn ui(ui: &mut atomdance_viewer::egui::Ui, scene: &mut atomdance_scene::Scene) {
/// let mut hud = scene.hud().clone();
/// ui.menu_button("Overlays", |ui| {
///     if atomdance_viewer::hud_menu(ui, &mut hud) {
///         scene.set_hud(hud.clone());
///     }
/// });
/// # }
/// ```
pub fn hud_menu(ui: &mut egui::Ui, hud: &mut Hud) -> bool {
    let mut changed = false;

    let mut on = hud.clock.is_some();
    if ui.checkbox(&mut on, "Clock").changed() {
        hud.clock = on.then(HudClock::default);
        changed = true;
    }
    if let Some(clock) = hud.clock.as_mut() {
        ui.indent("hud_clock", |ui| {
            changed |= corner_menu(ui, &mut clock.corner);
            changed |= ui.checkbox(&mut clock.show_total, "show total").changed();
        });
    }

    let mut on = hud.progress.is_some();
    if ui.checkbox(&mut on, "Progress bar").changed() {
        hud.progress = on.then(HudProgress::default);
        changed = true;
    }
    if let Some(progress) = hud.progress.as_mut() {
        ui.indent("hud_progress", |ui| {
            changed |= ui.checkbox(&mut progress.top, "along the top").changed();
        });
    }

    let mut on = hud.minimap.is_some();
    if ui.checkbox(&mut on, "Minimap").changed() {
        hud.minimap = on.then(HudMinimap::default);
        changed = true;
    }
    if let Some(minimap) = hud.minimap.as_mut() {
        ui.indent("hud_minimap", |ui| {
            changed |= corner_menu(ui, &mut minimap.corner);
        });
    }

    let mut on = hud.gantt.is_some();
    if ui.checkbox(&mut on, "Gantt strip").on_hover_text("The scene's Gantt chart, drawn into exports").changed() {
        hud.gantt = on.then(HudGantt::default);
        changed = true;
    }
    if let Some(gantt) = hud.gantt.as_mut() {
        ui.indent("hud_gantt", |ui| {
            changed |= ui.checkbox(&mut gantt.top, "along the top").changed();
        });
    }

    changed
}

fn corner_menu(ui: &mut egui::Ui, corner: &mut HudCorner) -> bool {
    let mut changed = false;
    ui.menu_button(format!("corner: {}", corner_label(*corner)), |ui| {
        for c in [HudCorner::TopLeft, HudCorner::TopRight, HudCorner::BottomLeft, HudCorner::BottomRight] {
            changed |= ui.selectable_value(corner, c, corner_label(c)).clicked();
        }
    });
    changed
}

fn corner_label(c: HudCorner) -> &'static str {
    match c {
        HudCorner::TopLeft => "top left",
        HudCorner::TopRight => "top right",
        HudCorner::BottomLeft => "bottom left",
        HudCorner::BottomRight => "bottom right",
    }
}
