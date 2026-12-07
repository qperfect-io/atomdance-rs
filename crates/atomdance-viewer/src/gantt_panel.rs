// Copyright (c) 2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! The scene's Gantt chart as a panel under the view: one row per lane, a time
//! ruler, and the playback cursor across both.
//!
//! Click or drag anywhere to seek. Ctrl+wheel zooms the time axis around the
//! pointer, Shift+wheel pans it, and the wheel scrolls through lanes. A
//! double-click fits the whole program again. While zoomed in, playback keeps
//! the cursor in view. Hover a bar for its details.

use atomdance_scene::{GanttOp, Scene};
use egui::{Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, Vec2};

use crate::chrome::{self, away_from_accent, color32, ink_on};
use atomdance_scene::ticks::{decimals_for_step, format_tick, nice_step, Round};

const GUTTER_W: f32 = 148.0;
const RULER_H: f32 = 24.0;
const ROW_H: f32 = 22.0;

/// View state of the panel: shown or not, and the visible time range.
pub(crate) struct GanttPanel {
    pub(crate) visible: bool,
    // `None` fits the whole program; otherwise the visible `(start, span)`.
    range: Option<(f32, f32)>,
}

impl Default for GanttPanel {
    fn default() -> Self {
        Self {
            visible: true,
            range: None,
        }
    }
}

/// A lane's colour as the chrome draws it: the scene's, kept clear of the accent.
pub(crate) fn lane_color(scene: &Scene, lane: usize, accent: Color32) -> Color32 {
    away_from_accent(color32(scene.gantt_lane_color(lane)), accent)
}

impl GanttPanel {
    /// Draw the panel if the scene has a chart. Returns the time the user
    /// clicked or dragged to. A click on a bar makes it `selected` (lane,
    /// operation index).
    pub(crate) fn show(
        &mut self,
        root: &mut egui::Ui,
        scene: &Scene,
        playing: bool,
        selected: &mut Option<(usize, usize)>,
    ) -> Option<f32> {
        if !self.visible || scene.gantt().is_empty() {
            return None;
        }
        let mut seek = None;
        let frame = egui::Frame::NONE.fill(chrome::palette(root.ctx()).panel);
        egui::Panel::bottom("gantt")
            .resizable(true)
            // Fit the lanes, up to eight of them; drag the edge for more.
            .default_size(RULER_H + scene.gantt().lanes.len().min(8) as f32 * ROW_H + 6.0)
            .min_size(RULER_H + ROW_H)
            .frame(frame)
            .show(root, |ui| {
                seek = self.contents(ui, scene, playing, selected);
            });
        seek
    }

    fn contents(
        &mut self,
        ui: &mut egui::Ui,
        scene: &Scene,
        playing: bool,
        selected: &mut Option<(usize, usize)>,
    ) -> Option<f32> {
        let p = chrome::palette(ui.ctx());
        let gantt = scene.gantt();
        let t = scene.cursor();
        let total = gantt.end().max(scene.timeline_duration()).max(1e-6);
        let width = ui.available_width();
        let (x0, x1) = (
            ui.max_rect().left() + GUTTER_W,
            ui.max_rect().left() + width - 12.0,
        );
        let plot_w = (x1 - x0).max(1.0);

        // Keep the cursor on screen while playing a zoomed-in view.
        if let Some((start, span)) = self.range.as_mut()
            && playing
            && (t < *start || t > *start + *span)
        {
            *start = (t - 0.25 * *span).max(0.0);
        }
        let (start, span) = self.range.unwrap_or((0.0, total));
        let to_x = |time: f32| x0 + (time - start) / span * plot_w;
        let to_t = |x: f32| start + (x - x0) / plot_w * span;

        let font = FontId::proportional(12.0);
        let small = FontId::proportional(11.0);
        let mut seek = None;

        // Ruler, with the playhead's time flag; tick labels under the flag
        // give way to it.
        let (ruler, ruler_resp) =
            ui.allocate_exact_size(Vec2::new(width, RULER_H), Sense::click_and_drag());
        let painter = ui.painter_at(ruler);
        painter.line_segment(
            [Pos2::new(ruler.left(), ruler.bottom() - 0.5), Pos2::new(ruler.right(), ruler.bottom() - 0.5)],
            Stroke::new(1.0, p.border),
        );
        let step = nice_step(span / (plot_w / 90.0).max(1.0), Round::Nearest);
        let decimals = decimals_for_step(step);
        let unit = scene.time_unit().map_or("s", |(label, _)| label);
        let xc = to_x(t);
        let flag = (x0..=x1).contains(&xc).then(|| {
            let galley = painter.layout_no_wrap(format_tick(t, decimals.max(2)), small.clone(), Color32::WHITE);
            let w = galley.size().x + 10.0;
            let left = (xc - 0.5 * w).clamp(x0 - 4.0, x1 + 4.0 - w);
            (Rect::from_min_size(Pos2::new(left, ruler.top() + 3.0), Vec2::new(w, 15.0)), galley)
        });
        let mut tick = (start / step).ceil() * step;
        while tick <= start + span {
            let x = to_x(tick);
            painter.line_segment(
                [Pos2::new(x, ruler.bottom() - 5.0), Pos2::new(x, ruler.bottom())],
                Stroke::new(1.0, p.text3),
            );
            let label = painter.layout_no_wrap(format_tick(tick, decimals), small.clone(), p.text2);
            let at = Rect::from_min_size(Pos2::new(x + 3.0, ruler.top() + 4.0), label.size());
            if !flag.as_ref().is_some_and(|(r, _)| r.expand2(Vec2::new(4.0, 0.0)).intersects(at)) {
                painter.galley(at.min, label, p.text2);
            }
            tick += step;
        }
        painter.text(
            Pos2::new(ruler.left() + 12.0, ruler.center().y),
            Align2::LEFT_CENTER,
            unit,
            small.clone(),
            p.text3,
        );
        if ruler_resp.double_clicked() {
            self.range = None;
        } else if let Some(pos) = ruler_resp.interact_pointer_pos().filter(|pos| pos.x >= x0) {
            seek = Some(to_t(pos.x).clamp(0.0, total));
        }

        // Lanes
        let scroll = egui::scroll_area::ScrollSource {
            drag: egui::scroll_area::ScrollSource::NONE.drag,
            ..egui::scroll_area::ScrollSource::ALL
        };
        egui::ScrollArea::vertical()
            .id_salt("gantt_rows")
            .auto_shrink(false)
            .scroll_source(scroll)
            .show(ui, |ui| {
                let height = gantt.lanes.len() as f32 * ROW_H;
                let (rows, resp) =
                    ui.allocate_exact_size(Vec2::new(width, height), Sense::click_and_drag());
                let painter = ui.painter_at(rows);
                let plot = painter.with_clip_rect(
                    Rect::from_x_y_ranges(x0 - 3.0..=x1 + 3.0, rows.y_range()).intersect(painter.clip_rect()),
                );
                let mut hovered: Option<(usize, usize, &GanttOp)> = None;
                let mut ring = None;
                let mut hovered_bar = Rect::NOTHING;
                let pointer = resp.hover_pos();

                for (i, lane) in gantt.lanes.iter().enumerate() {
                    let y = rows.top() + i as f32 * ROW_H;
                    if i % 2 == 1 {
                        painter.rect_filled(
                            Rect::from_x_y_ranges(rows.x_range(), y..=y + ROW_H),
                            0.0,
                            p.row_alt,
                        );
                    }
                    let base = lane_color(scene, i, p.accent);
                    let swatch = Rect::from_center_size(Pos2::new(rows.left() + 16.0, y + 0.5 * ROW_H), Vec2::splat(8.0));
                    painter.rect_filled(swatch, 2, base);
                    let holds_selection = selected.is_some_and(|(l, _)| l == i);
                    let gutter = painter.with_clip_rect(Rect::from_x_y_ranges(
                        rows.left()..=x0 - 8.0,
                        y..=y + ROW_H,
                    ));
                    gutter.text(
                        Pos2::new(rows.left() + 26.0, y + 0.5 * ROW_H),
                        Align2::LEFT_CENTER,
                        &lane.name,
                        font.clone(),
                        if holds_selection { p.text } else { p.text2 },
                    );

                    let (top, bottom) = (y + 3.0, y + ROW_H - 3.0);
                    for (j, op) in lane.ops.iter().enumerate() {
                        let (s, e) = (to_x(op.start), to_x(op.end));
                        // A 1 px gap keeps back-to-back operations apart; instant
                        // ones still get a visible sliver.
                        let (s, e) = if e - s > 4.0 {
                            (s + 0.5, e - 0.5)
                        } else {
                            (s, e.max(s + 3.0))
                        };
                        if e < x0 || s > x1 {
                            continue;
                        }
                        let bar = Rect::from_x_y_ranges(s..=e, top..=bottom);
                        let color = op.style.fill.map_or(base, |c| away_from_accent(color32(c), p.accent));
                        // A running bar fills solid; an idle one is a tint
                        // with an edge in the full colour.
                        let running = op.start <= t && t < op.end;
                        let (fill, text) = if running {
                            (color, op.style.text.map_or_else(|| ink_on(color), color32))
                        } else {
                            (color.gamma_multiply(p.bar_tint), op.style.text.map_or(p.text, color32))
                        };
                        plot.rect_filled(bar, 3.0, fill);
                        let edge = op.style.stroke.map_or(color, color32);
                        plot.rect_stroke(bar, 3.0, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
                        if *selected == Some((i, j)) {
                            ring = Some(bar);
                        }
                        // Centre the title on the visible part, so it stays
                        // readable zoomed in.
                        let visible = bar.intersect(plot.clip_rect());
                        let galley = plot.layout_no_wrap(op.title.clone(), font.clone(), text);
                        if galley.size().x + 6.0 <= visible.width() {
                            plot.with_clip_rect(visible).galley(
                                visible.center() - 0.5 * galley.size(),
                                galley,
                                text,
                            );
                        }
                        if pointer.is_some_and(|pos| bar.contains(pos)) {
                            hovered = Some((i, j, op));
                            hovered_bar = bar.expand(1.0);
                        }
                    }
                }
                if let Some((i, j, _)) = hovered {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    if *selected != Some((i, j)) {
                        plot.rect_stroke(hovered_bar, 4.0, Stroke::new(1.0, p.text2), egui::StrokeKind::Outside);
                    }
                }
                if let Some(bar) = ring {
                    plot.rect_stroke(bar.expand(1.0), 4.0, Stroke::new(2.0, p.accent), egui::StrokeKind::Outside);
                }
                plot.line_segment(
                    [
                        Pos2::new(to_x(t), rows.top()),
                        Pos2::new(to_x(t), rows.bottom().max(ui.max_rect().bottom())),
                    ],
                    Stroke::new(1.5, p.accent),
                );

                if let Some((lane, _, op)) = hovered {
                    resp.clone().on_hover_ui_at_pointer(|ui| {
                        ui.strong(&op.title);
                        let d = decimals.max(2);
                        ui.label(format!(
                            "{}  ·  {} to {} {unit}  ({} {unit})",
                            gantt.lanes[lane].name,
                            format_tick(op.start, d),
                            format_tick(op.end, d),
                            format_tick(op.end - op.start, d)
                        ));
                        if !op.description.is_empty() {
                            ui.label(&op.description);
                        }
                    });
                }
                if resp.double_clicked() {
                    self.range = None;
                } else {
                    if resp.clicked() {
                        *selected = hovered.map(|(l, j, _)| (l, j));
                    }
                    if let Some(pos) = resp.interact_pointer_pos().filter(|pos| pos.x >= x0) {
                        seek = Some(to_t(pos.x).clamp(0.0, total));
                    }
                }
            });
        // The playhead's flag, drawn last so it sits over the ticks.
        if let Some((rect, galley)) = flag {
            let painter = ui.painter_at(ruler);
            painter.rect_filled(rect, 3.0, p.accent);
            painter.add(egui::Shape::convex_polygon(
                vec![
                    Pos2::new(xc - 4.0, rect.bottom()),
                    Pos2::new(xc + 4.0, rect.bottom()),
                    Pos2::new(xc, rect.bottom() + 4.0),
                ],
                p.accent,
                Stroke::NONE,
            ));
            painter.line_segment([Pos2::new(xc, rect.bottom()), Pos2::new(xc, ruler.bottom())], Stroke::new(1.5, p.accent));
            painter.galley(rect.center() - 0.5 * galley.size(), galley, Color32::WHITE);
        }

        // Ctrl+wheel zooms around the pointer, Shift+wheel / horizontal wheel pans.
        let over = ui.rect_contains_pointer(Rect::from_min_max(
            Pos2::new(x0, ruler.top()),
            Pos2::new(x1, ui.max_rect().bottom()),
        ));
        if over {
            let (zoom, pan, pointer) = ui.input(|i| {
                (
                    i.zoom_delta(),
                    i.smooth_scroll_delta().x,
                    i.pointer.hover_pos(),
                )
            });
            let (mut s, mut w) = (start, span);
            if zoom != 1.0 {
                let anchor = pointer.map_or(t, |p| to_t(p.x));
                w = (span / zoom).clamp(total * 1e-4, total);
                s = anchor - (anchor - start) * w / span;
            }
            if pan != 0.0 {
                s -= pan / plot_w * w;
            }
            if (s, w) != (start, span) {
                self.range = if w >= total {
                    None
                } else {
                    Some((s.clamp(0.0, total - w), w))
                };
            }
        }
        seek
    }
}
