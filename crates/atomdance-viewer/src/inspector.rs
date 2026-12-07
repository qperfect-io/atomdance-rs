// Copyright (c) 2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! The inspector dock on the right of the view, in two tabs.
//!
//! Inspector answers "what is happening at time t": the selection (an entity
//! clicked in the view or a bar clicked in the lanes), the operations running
//! now and the next ones. Scene holds the document's facts and the display
//! toggles, each also on a key.

use atomdance_scene::{AtomRef, EntityRef, GanttOp, Scene, ShapeKind, TrackId, TrapKind, TrapRef};
use egui::{Color32, Pos2, Rect, Sense, Stroke, Vec2};

use crate::chrome::{self, property, section};
use crate::gantt_panel::lane_color;

pub(crate) const WIDTH: f32 = 300.0;

/// What the user picked, in the view or in the lanes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Selection {
    Entity(EntityRef),
    /// Lane index and operation index in the scene's Gantt chart.
    Op(usize, usize),
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum Tab {
    #[default]
    Inspector,
    Scene,
}

/// The display settings the Scene tab toggles.
pub(crate) struct Display<'a> {
    pub hud: bool,
    pub lanes: &'a mut bool,
    pub rulers: &'a mut bool,
    pub context_line: &'a mut bool,
    pub view_3d: &'a mut bool,
}

/// What the dock asks the viewer to do.
pub(crate) enum Action {
    Seek(f32),
    Select(Option<Selection>),
    ToggleHud,
}

pub(crate) fn show(
    root: &mut egui::Ui,
    scene: &Scene,
    tab: &mut Tab,
    selected: Option<Selection>,
    display: Display<'_>,
) -> Option<Action> {
    let p = chrome::palette(root.ctx());
    let mut action = None;
    egui::Panel::right("inspector")
        .resizable(false)
        .exact_size(WIDTH)
        .frame(egui::Frame::NONE.fill(p.panel))
        .show(root, |ui| {
            tabs(ui, tab);
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                egui::Frame::NONE.inner_margin(14).show(ui, |ui| {
                    ui.set_width(WIDTH - 28.0);
                    action = match tab {
                        Tab::Inspector => inspector_tab(ui, scene, selected),
                        Tab::Scene => scene_tab(ui, scene, display),
                    };
                });
            });
        });
    action
}

fn tabs(ui: &mut egui::Ui, tab: &mut Tab) {
    let p = chrome::palette(ui.ctx());
    let (row, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::hover());
    let painter = ui.painter();
    painter.line_segment(
        [Pos2::new(row.left(), row.bottom() - 0.5), Pos2::new(row.right(), row.bottom() - 0.5)],
        Stroke::new(1.0, p.border),
    );
    let font = egui::FontId::proportional(13.0);
    let mut x = row.left() + 8.0;
    for (label, which) in [("Inspector", Tab::Inspector), ("Scene", Tab::Scene)] {
        let w = painter.layout_no_wrap(label.into(), font.clone(), p.text).size().x + 16.0;
        let rect = Rect::from_min_size(Pos2::new(x, row.top()), Vec2::new(w, 36.0));
        let resp = ui.interact(rect, ui.scope_id().with(label), Sense::click());
        let on = *tab == which;
        let ink = if on || resp.hovered() { p.text } else { p.text2 };
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, label, font.clone(), ink);
        if on {
            let line = Rect::from_x_y_ranges(rect.left() + 4.0..=rect.right() - 4.0, rect.bottom() - 2.0..=rect.bottom());
            painter.rect_filled(line, 0, p.accent);
        }
        if resp.clicked() {
            *tab = which;
        }
        x += w;
    }
}

fn divider(ui: &mut egui::Ui) {
    ui.add_space(10.0);
    let p = chrome::palette(ui.ctx());
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().rect_filled(r, 0, p.border);
    ui.add_space(10.0);
}

fn muted(ui: &mut egui::Ui, text: &str) {
    let p = chrome::palette(ui.ctx());
    ui.label(egui::RichText::new(text).size(12.0).color(p.text3));
}

fn inspector_tab(ui: &mut egui::Ui, scene: &Scene, selected: Option<Selection>) -> Option<Action> {
    let mut action = None;
    let t = scene.cursor();
    let gantt = scene.gantt();

    section(ui, "Selection");
    match selected {
        None => muted(ui, "Click an entity in the view or a bar in the lanes. Click again to reach what lies beneath."),
        Some(Selection::Entity(entity)) => entity_properties(ui, scene, entity),
        Some(Selection::Op(lane, index)) => match gantt.lanes.get(lane).and_then(|l| l.ops.get(index)) {
            Some(op) => {
                property(ui, "Operation", op.title.as_str());
                property(ui, "Lane", gantt.lanes[lane].name.as_str());
                property(ui, "Start", scene.format_time(op.start, 3));
                property(ui, "End", scene.format_time(op.end, 3));
                property(ui, "Duration", scene.format_time(op.end - op.start, 3));
                if !op.description.is_empty() {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new(&op.description).size(12.0));
                }
                ui.add_space(6.0);
                if ui.button("Go to start").clicked() {
                    action = Some(Action::Seek(op.start));
                }
            }
            None => muted(ui, "The selected operation is no longer in the chart."),
        },
    }

    if gantt.is_empty() {
        return action;
    }
    let ops = || {
        gantt.lanes.iter().enumerate().flat_map(|(l, lane)| lane.ops.iter().enumerate().map(move |(j, op)| (l, j, op)))
    };

    divider(ui);
    section(ui, "Running now");
    let mut running: Vec<_> = ops().filter(|(_, _, op)| op.start <= t && t < op.end).collect();
    running.sort_by(|a, b| a.2.end.total_cmp(&b.2.end));
    if running.is_empty() {
        muted(ui, "Nothing at this time.");
    }
    for (l, j, op) in running {
        let note = format!("{} left", scene.format_time(op.end - t, 2));
        if op_row(ui, scene, l, op, &note, selected == Some(Selection::Op(l, j))) {
            action = Some(Action::Select(Some(Selection::Op(l, j))));
        }
    }

    divider(ui);
    section(ui, "Next");
    let mut next: Vec<_> = ops().filter(|(_, _, op)| op.start > t).collect();
    next.sort_by(|a, b| a.2.start.total_cmp(&b.2.start));
    if next.is_empty() {
        muted(ui, "Nothing after this time.");
    }
    for (l, j, op) in next.into_iter().take(5) {
        let note = format!("in {}", scene.format_time(op.start - t, 2));
        if op_row(ui, scene, l, op, &note, selected == Some(Selection::Op(l, j))) {
            action = Some(Action::Select(Some(Selection::Op(l, j))));
        }
    }
    action
}

// An operation as a two-line row: swatch and title, then lane and `note`.
// Returns whether it was clicked.
fn op_row(ui: &mut egui::Ui, scene: &Scene, lane: usize, op: &GanttOp, note: &str, selected: bool) -> bool {
    let p = chrome::palette(ui.ctx());
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
    let painter = ui.painter();
    if selected {
        painter.rect(rect, 4, p.accent_soft, Stroke::new(1.0, p.accent), egui::StrokeKind::Inside);
    } else if resp.hovered() {
        painter.rect_filled(rect, 4, p.hover);
    }
    let swatch = Rect::from_center_size(Pos2::new(rect.left() + 12.0, rect.top() + 12.0), Vec2::splat(8.0));
    let color = op.style.fill.map_or_else(|| lane_color(scene, lane, p.accent), |c| {
        chrome::away_from_accent(chrome::color32(c), p.accent)
    });
    painter.rect_filled(swatch, 2, color);
    let clip = painter.with_clip_rect(rect.shrink(4.0));
    let title = clip.layout_no_wrap(op.title.clone(), egui::FontId::proportional(12.0), p.text);
    clip.galley(Pos2::new(rect.left() + 24.0, rect.top() + 4.0), title, p.text);
    let lane_name = &scene.gantt().lanes[lane].name;
    let sub = clip.layout_no_wrap(format!("{lane_name}  ·  {note}"), egui::FontId::proportional(11.0), p.text3);
    clip.galley(Pos2::new(rect.left() + 24.0, rect.top() + 19.0), sub, Color32::PLACEHOLDER);
    ui.add_space(2.0);
    resp.clicked()
}

fn entity_properties(ui: &mut egui::Ui, scene: &Scene, entity: EntityRef) {
    let xyz = |v: glam::Vec3| format!("{:.3}, {:.3}, {:.3}", v.x, v.y, v.z);
    match entity {
        EntityRef::Atom(id) => match scene.atom(id) {
            Some(a) => {
                property(ui, "Atom", scene.track_label(TrackId::Atom(AtomRef::Scene(id))));
                property(ui, "Position", xyz(a.position));
                property(ui, "Visible", if a.visible { "yes" } else { "no" });
            }
            None => muted(ui, "The selected atom is gone."),
        },
        EntityRef::Trap(id) => match scene.trap(id) {
            Some(t) => {
                let kind = match t.kind {
                    TrapKind::Static => "Trap",
                    TrapKind::Dynamic => "Tweezer",
                };
                property(ui, kind, scene.track_label(TrackId::Trap(TrapRef::Scene(id))));
                property(ui, "Position", xyz(t.position));
                property(ui, "Intensity", format!("{:.2}", t.intensity));
                property(ui, "Visible", if t.visible { "yes" } else { "no" });
            }
            None => muted(ui, "The selected trap is gone."),
        },
        EntityRef::Shape(id) => match scene.shape(id) {
            Some(s) => {
                let kind = match &s.kind {
                    ShapeKind::Rect { .. } => "rectangle",
                    ShapeKind::Circle { .. } => "circle",
                    ShapeKind::Polygon { .. } => "polygon",
                    ShapeKind::Line { .. } => "line",
                    ShapeKind::Text { .. } => "text",
                    ShapeKind::Arrow { .. } => "arrow",
                };
                property(ui, "Shape", kind);
                if let Some(label) = &s.style.label {
                    property(ui, "Label", label.as_str());
                }
            }
            None => muted(ui, "The selected shape is gone."),
        },
    }
}

fn scene_tab(ui: &mut egui::Ui, scene: &Scene, display: Display<'_>) -> Option<Action> {
    let mut action = None;
    section(ui, "Document");
    property(ui, "Atoms", scene.atom_count().to_string());
    property(ui, "Traps", scene.trap_count().to_string());
    property(ui, "Shapes", scene.shape_count().to_string());
    if scene.has_timeline() {
        property(ui, "Duration", scene.format_time(scene.timeline_duration(), 3));
        let unit = scene.time_unit().map_or("s", |(label, _)| label);
        property(ui, "Playback", format!("{:.3} {unit} per second", scene.time_scale()));
    }
    if !scene.gantt().is_empty() {
        property(ui, "Lanes", scene.gantt().lanes.len().to_string());
    }

    divider(ui);
    section(ui, "Display");
    let mut hud = display.hud;
    if ui.checkbox(&mut hud, "HUD  (H)").changed() {
        action = Some(Action::ToggleHud);
    }
    if !scene.gantt().is_empty() {
        ui.checkbox(display.lanes, "Lanes  (G)");
    }
    ui.checkbox(display.rulers, "Rulers");
    ui.checkbox(display.context_line, "Context line");
    ui.checkbox(display.view_3d, "3D view  (V)");
    action
}
