// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Zone-label placement: the label sits just outside the zone's top-left
//! corner (above the top edge) by default, drawn in the zone's border colour.

use glam::{Vec2, Vec3};

use crate::{Anchor, Color, Layer, Shape, ShapeKind, ShapeStyle};

/// Build a zone's text label [`Shape`].
///
/// Sits just **outside** the top-left corner of the zone's drawn outline
/// (`outline_min`..`outline_max`): above the top edge, left-aligned. `color` is
/// the label colour, by convention the zone's border colour (see
/// [`ZoneStyle::border_color`](crate::ZoneStyle::border_color)).
pub(crate) fn build_label_shape(
    text: &str,
    outline_min: Vec2,
    outline_max: Vec2,
    text_size: f32,
    color: Color,
) -> Shape {
    // Top-left corner: left = min x, top = max y (world Y is up). Anchoring the
    // text's bottom-left here places it just above the top edge.
    let pos = label_position(outline_min, outline_max);

    Shape {
        kind: ShapeKind::Text {
            position: Vec3::new(pos.x, pos.y, 0.0),
            text: text.to_string(),
            anchor: Anchor::BottomLeft,
            rotation: 0.0,
            scale: text_size,
            font: None,
            weight: crate::DEFAULT_FONT_WEIGHT,
        },
        style: ShapeStyle {
            fill: Some(color),
            stroke: None,
            opacity: 1.0,
            layer: Layer::Overlay,
            label: None,
        },
        visible: true,
    }
}

/// Where a zone label goes for an outline spanning `outline_min`..`outline_max`.
pub(crate) fn label_position(outline_min: Vec2, outline_max: Vec2) -> Vec2 {
    Vec2::new(outline_min.x, outline_max.y)
}
