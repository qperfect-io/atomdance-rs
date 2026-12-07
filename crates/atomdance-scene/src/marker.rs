// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

use crate::Color;

// Cross-language enums are generated from `atomdance-rs/enums.toml`.
// Run `cargo xtask gen-enums` after editing the manifest.
pub use crate::generated_enums::{Anchor, Layer, MarkerShape};

impl Layer {
    /// Whether shapes on this layer draw before traps and atoms, so entities
    /// sit on top of them (atoms over AOD spots, say). Background and Default
    /// do; Foreground and Overlay draw after the entities.
    ///
    /// ```
    /// use atomdance_scene::Layer;
    /// assert!(Layer::Default.draws_under_entities());
    /// assert!(!Layer::Foreground.draws_under_entities());
    /// ```
    pub fn draws_under_entities(self) -> bool {
        self <= Layer::Default
    }
}

/// Border specification for atoms.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Border {
    /// Border color.
    pub color: Color,
    /// Border thickness in world units.
    pub width: f32,
}

impl Border {
    /// A border of `color` and `width` (world units).
    pub fn new(color: Color, width: f32) -> Self {
        Self { color, width }
    }
}

/// Dash pattern for stroked lines: alternating `dash` on and `gap` off,
/// measured along the line in world units.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DashPattern {
    /// Length of each drawn dash, in world units.
    pub dash: f32,
    /// Length of each gap between dashes, in world units.
    pub gap: f32,
}

impl DashPattern {
    /// A pattern of `dash` on, `gap` off.
    pub fn new(dash: f32, gap: f32) -> Self {
        Self { dash, gap }
    }

    /// Short dashes with wide gaps: 2 on, 4 off.
    pub fn dotted() -> Self {
        Self::new(2.0, 4.0)
    }

    /// Long dashes with short gaps: 8 on, 4 off.
    pub fn dashed() -> Self {
        Self::new(8.0, 4.0)
    }
}

/// Stroke style for shape outlines and lines. `width` is in world units,
/// like every other length, so it scales with the camera zoom.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Stroke {
    /// Line color.
    pub color: Color,
    /// Line width in world units.
    pub width: f32,
    /// Dash pattern; `None` draws a solid line.
    pub dash: Option<DashPattern>,
}

impl Stroke {
    /// A solid stroke.
    pub fn new(color: Color, width: f32) -> Self {
        Self {
            color,
            width,
            dash: None,
        }
    }

    /// A dashed stroke with the given pattern.
    pub fn dashed(color: Color, width: f32, pattern: DashPattern) -> Self {
        Self {
            color,
            width,
            dash: Some(pattern),
        }
    }
}

/// A styled text label attached to a trap or atom.
///
/// By default the label is centred on the entity.  Use `anchor` and `offset`
/// to reposition it (e.g. below the entity).
///
/// ```
/// use atomdance_scene::{Anchor, Atom, AtomStyle, Color, EntityLabel};
/// use glam::Vec3;
///
/// // A yellow "q0" label shifted just below the atom.
/// let label = EntityLabel::new("q0")
///     .with_color(Color::YELLOW)
///     .with_anchor(Anchor::Center)
///     .with_offset(0.0, -0.3);
/// let style = AtomStyle { label: Some(label), ..AtomStyle::default() };
/// let atom = Atom::new(Vec3::ZERO).with_style(style);
/// assert_eq!(atom.style.label.unwrap().text, "q0");
/// ```
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct EntityLabel {
    /// Label text.
    pub text: String,
    /// Text color.
    pub color: Color,
    /// Text height in world units.
    pub scale: f32,
    /// Anchor point relative to the entity centre.
    pub anchor: Anchor,
    /// Extra offset from the anchored position, in world units (x right, y up).
    pub offset: [f32; 2],
}

impl EntityLabel {
    /// Create a label with default styling (white, centred, scale 0.25).
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            color: Color::WHITE,
            scale: 0.25,
            anchor: Anchor::Center,
            offset: [0.0, 0.0],
        }
    }

    /// Set the text color.
    pub fn with_color(mut self, color: Color) -> Self {
        self.color = color;
        self
    }

    /// Set the text height in world units.
    pub fn with_scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    /// Set which point of the label sits on the entity centre.
    pub fn with_anchor(mut self, anchor: Anchor) -> Self {
        self.anchor = anchor;
        self
    }

    /// Set the extra offset in world units (x right, y up).
    pub fn with_offset(mut self, x: f32, y: f32) -> Self {
        self.offset = [x, y];
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stroke_new() {
        let s = Stroke::new(Color::RED, 2.0);
        assert_eq!(s.color, Color::RED);
        assert!((s.width - 2.0).abs() < 0.01);
        assert!(s.dash.is_none());
    }

    #[test]
    fn dash_pattern_dotted() {
        let d = DashPattern::dotted();
        assert!((d.dash - 2.0).abs() < 0.01);
        assert!((d.gap - 4.0).abs() < 0.01);
    }

    #[test]
    fn dash_pattern_dashed() {
        let d = DashPattern::dashed();
        assert!((d.dash - 8.0).abs() < 0.01);
        assert!((d.gap - 4.0).abs() < 0.01);
    }

    #[test]
    fn border_new() {
        let b = Border::new(Color::WHITE, 1.0);
        assert_eq!(b.color, Color::WHITE);
        assert!((b.width - 1.0).abs() < 0.01);
    }

    #[test]
    fn layer_ordering() {
        assert!(Layer::Background < Layer::Default);
        assert!(Layer::Default < Layer::Foreground);
        assert!(Layer::Foreground < Layer::Overlay);
    }

    #[test]
    fn marker_shape_default_is_circle() {
        assert_eq!(MarkerShape::default(), MarkerShape::Circle);
    }

    #[test]
    fn anchor_default_is_center() {
        assert_eq!(Anchor::default(), Anchor::Center);
    }
}