// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

/// RGBA color with components in `[0.0, 1.0]`.
///
/// Components are plain floats; the renderer treats them as sRGB with straight
/// (not premultiplied) alpha.
///
/// ```
/// use atomdance_scene::Color;
///
/// // Three ways to make the same opaque orange.
/// let a = Color::rgb(1.0, 0.6, 0.0);
/// let b = Color::preset("orange").unwrap();
/// let c = Color::ORANGE;
/// assert_eq!(a, b);
/// assert_eq!(b, c);
///
/// // Hex values are `0xRRGGBBAA`; here a half-transparent red.
/// let red = Color::hex(0xFF000080);
/// assert!((red.a - 128.0 / 255.0).abs() < 1e-6);
/// assert_eq!(Color::RED.with_alpha(0.5).a, 0.5);
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Color {
    /// Red component.
    pub r: f32,
    /// Green component.
    pub g: f32,
    /// Blue component.
    pub b: f32,
    /// Alpha (0 transparent, 1 opaque) component.
    pub a: f32,
}

impl Color {
    /// Preset transparent: `Self::rgba(0.0, 0.0, 0.0, 0.0)`.
    pub const TRANSPARENT: Self = Self::rgba(0.0, 0.0, 0.0, 0.0);
    /// Preset white: `Self::rgb(1.0, 1.0, 1.0)`.
    pub const WHITE: Self = Self::rgb(1.0, 1.0, 1.0);
    /// Preset black: `Self::rgb(0.0, 0.0, 0.0)`.
    pub const BLACK: Self = Self::rgb(0.0, 0.0, 0.0);
    /// Preset red: `Self::rgb(1.0, 0.0, 0.0)`.
    pub const RED: Self = Self::rgb(1.0, 0.0, 0.0);
    /// Preset green: `Self::rgb(0.0, 0.8, 0.0)`.
    pub const GREEN: Self = Self::rgb(0.0, 0.8, 0.0);
    /// Preset blue: `Self::rgb(0.2, 0.4, 1.0)`.
    pub const BLUE: Self = Self::rgb(0.2, 0.4, 1.0);
    /// Preset yellow: `Self::rgb(1.0, 0.9, 0.0)`.
    pub const YELLOW: Self = Self::rgb(1.0, 0.9, 0.0);
    /// Preset cyan: `Self::rgb(0.0, 0.9, 0.9)`.
    pub const CYAN: Self = Self::rgb(0.0, 0.9, 0.9);
    /// Preset magenta: `Self::rgb(0.9, 0.0, 0.9)`.
    pub const MAGENTA: Self = Self::rgb(0.9, 0.0, 0.9);
    /// Preset orange: `Self::rgb(1.0, 0.6, 0.0)`.
    pub const ORANGE: Self = Self::rgb(1.0, 0.6, 0.0);
    /// Preset gray: `Self::rgb(0.5, 0.5, 0.5)`.
    pub const GRAY: Self = Self::rgb(0.5, 0.5, 0.5);
    /// Preset dark gray: `Self::rgb(0.25, 0.25, 0.25)`.
    pub const DARK_GRAY: Self = Self::rgb(0.25, 0.25, 0.25);
    /// Preset light gray: `Self::rgb(0.75, 0.75, 0.75)`.
    pub const LIGHT_GRAY: Self = Self::rgb(0.75, 0.75, 0.75);

    /// Color from red, green, blue and alpha components.
    pub const fn rgba(r: f32, g: f32, b: f32, a: f32) -> Self {
        Self { r, g, b, a }
    }

    /// Opaque color from red, green and blue components.
    pub const fn rgb(r: f32, g: f32, b: f32) -> Self {
        Self { r, g, b, a: 1.0 }
    }

    /// Create from a 32-bit hex value: `0xRRGGBBAA`.
    pub fn hex(hex: u32) -> Self {
        Self {
            r: ((hex >> 24) & 0xFF) as f32 / 255.0,
            g: ((hex >> 16) & 0xFF) as f32 / 255.0,
            b: ((hex >> 8) & 0xFF) as f32 / 255.0,
            a: (hex & 0xFF) as f32 / 255.0,
        }
    }

    /// The same color with alpha set to `a`.
    pub const fn with_alpha(self, a: f32) -> Self {
        Self { a, ..self }
    }

    /// Linearly interpolate toward `other` by factor `t` in `[0, 1]`.
    pub fn lerp(self, other: Self, t: f32) -> Self {
        Self {
            r: self.r + (other.r - self.r) * t,
            g: self.g + (other.g - self.g) * t,
            b: self.b + (other.b - self.b) * t,
            a: self.a + (other.a - self.a) * t,
        }
    }

    /// Black or white, whichever reads better on top of this colour.
    ///
    /// Uses the Rec. 709 luma of the RGB channels with a 0.5 cutoff; alpha is
    /// ignored.
    ///
    /// ```
    /// use atomdance_scene::Color;
    /// assert_eq!(Color::rgb(0.1, 0.1, 0.2).contrast_ink(), Color::WHITE);
    /// assert_eq!(Color::YELLOW.contrast_ink(), Color::BLACK);
    /// ```
    pub fn contrast_ink(self) -> Self {
        let luma = 0.2126 * self.r + 0.7152 * self.g + 0.0722 * self.b;
        if luma > 0.5 { Self::BLACK } else { Self::WHITE }
    }

    /// The components as `[r, g, b, a]`.
    pub fn to_array(self) -> [f32; 4] {
        [self.r, self.g, self.b, self.a]
    }

    /// Look up a named preset by name (case-insensitive).
    ///
    /// Accepts `"red"`, `"RED"`, `"dark_gray"`, etc. Returns `None` if the
    /// name is not recognised. The set of names matches the `Color::*`
    /// constants (`TRANSPARENT`, `WHITE`, `BLACK`, `RED`, `GREEN`, `BLUE`,
    /// `YELLOW`, `CYAN`, `MAGENTA`, `ORANGE`, `GRAY`, `DARK_GRAY`,
    /// `LIGHT_GRAY`).
    pub fn preset(name: &str) -> Option<Self> {
        // Accept both `DARK_GRAY` and `DARK GRAY` / `dark-gray`.
        let key = name
            .trim()
            .to_ascii_uppercase()
            .replace([' ', '-'], "_");
        Some(match key.as_str() {
            "TRANSPARENT" => Self::TRANSPARENT,
            "WHITE" => Self::WHITE,
            "BLACK" => Self::BLACK,
            "RED" => Self::RED,
            "GREEN" => Self::GREEN,
            "BLUE" => Self::BLUE,
            "YELLOW" => Self::YELLOW,
            "CYAN" => Self::CYAN,
            "MAGENTA" => Self::MAGENTA,
            "ORANGE" => Self::ORANGE,
            "GRAY" | "GREY" => Self::GRAY,
            "DARK_GRAY" | "DARK_GREY" => Self::DARK_GRAY,
            "LIGHT_GRAY" | "LIGHT_GREY" => Self::LIGHT_GRAY,
            _ => return None,
        })
    }

    /// Parse a hex colour string.
    ///
    /// Accepts `"#RRGGBB"`, `"#RRGGBBAA"`, or `"#RGB"` (shorthand where each
    /// digit is doubled). The leading `#` is optional. Case-insensitive.
    /// Returns `None` if the string does not match one of those forms.
    pub fn parse_hex(s: &str) -> Option<Self> {
        let hex = s.trim().trim_start_matches('#');
        fn byte_pair(s: &str, i: usize) -> Option<f32> {
            let slice = s.get(i..i + 2)?;
            u8::from_str_radix(slice, 16).ok().map(|v| v as f32 / 255.0)
        }
        fn byte_single(s: &str, i: usize) -> Option<f32> {
            let c = s.as_bytes().get(i).copied()?;
            // "f" → "ff" = 255, "a" → "aa" = 170. u8::from_str_radix on
            // the single digit gives the high nibble; doubled gives
            // high*16 + high = high * 17.
            let n = u8::from_str_radix(std::str::from_utf8(&[c]).ok()?, 16).ok()?;
            Some((n * 17) as f32 / 255.0)
        }
        match hex.len() {
            3 => Some(Self {
                r: byte_single(hex, 0)?,
                g: byte_single(hex, 1)?,
                b: byte_single(hex, 2)?,
                a: 1.0,
            }),
            6 => Some(Self {
                r: byte_pair(hex, 0)?,
                g: byte_pair(hex, 2)?,
                b: byte_pair(hex, 4)?,
                a: 1.0,
            }),
            8 => Some(Self {
                r: byte_pair(hex, 0)?,
                g: byte_pair(hex, 2)?,
                b: byte_pair(hex, 4)?,
                a: byte_pair(hex, 6)?,
            }),
            _ => None,
        }
    }

    /// Parse either a preset name or a hex string.
    ///
    /// Tries [`Color::preset`] first, then falls back to [`Color::parse_hex`].
    /// Returns `None` if neither recognises the input.
    pub fn parse(s: &str) -> Option<Self> {
        Self::preset(s).or_else(|| Self::parse_hex(s))
    }
}

impl Default for Color {
    fn default() -> Self {
        Self::WHITE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgba_constructor() {
        let c = Color::rgba(0.5, 0.6, 0.7, 0.8);
        assert!((c.r - 0.5).abs() < 0.01);
        assert!((c.g - 0.6).abs() < 0.01);
        assert!((c.b - 0.7).abs() < 0.01);
        assert!((c.a - 0.8).abs() < 0.01);
    }

    #[test]
    fn rgb_constructor_alpha_is_one() {
        let c = Color::rgb(1.0, 0.0, 0.0);
        assert!((c.r - 1.0).abs() < 0.01);
        assert!((c.g - 0.0).abs() < 0.01);
        assert!((c.b - 0.0).abs() < 0.01);
        assert!((c.a - 1.0).abs() < 0.01);
    }

    #[test]
    fn hex_parsing() {
        let c = Color::hex(0xFF0000FF);
        assert!((c.r - 1.0).abs() < 0.01);
        assert!((c.g - 0.0).abs() < 0.01);
        assert!((c.b - 0.0).abs() < 0.01);
        assert!((c.a - 1.0).abs() < 0.01);
    }

    #[test]
    fn hex_with_alpha() {
        let c = Color::hex(0x00FF0080);
        assert!((c.r - 0.0).abs() < 0.01);
        assert!((c.g - 1.0).abs() < 0.01);
        assert!((c.b - 0.0).abs() < 0.01);
        // 0x80 = 128, 128/255 ≈ 0.502
        assert!((c.a - 0.502).abs() < 0.01, "a = {}", c.a);
    }

    #[test]
    fn lerp_at_zero() {
        let result = Color::RED.lerp(Color::BLUE, 0.0);
        assert!((result.r - Color::RED.r).abs() < 0.01);
        assert!((result.g - Color::RED.g).abs() < 0.01);
        assert!((result.b - Color::RED.b).abs() < 0.01);
        assert!((result.a - Color::RED.a).abs() < 0.01);
    }

    #[test]
    fn lerp_at_one() {
        let result = Color::RED.lerp(Color::BLUE, 1.0);
        assert!((result.r - Color::BLUE.r).abs() < 0.01);
        assert!((result.g - Color::BLUE.g).abs() < 0.01);
        assert!((result.b - Color::BLUE.b).abs() < 0.01);
        assert!((result.a - Color::BLUE.a).abs() < 0.01);
    }

    #[test]
    fn lerp_midpoint() {
        let result = Color::BLACK.lerp(Color::WHITE, 0.5);
        assert!((result.r - 0.5).abs() < 0.01);
        assert!((result.g - 0.5).abs() < 0.01);
        assert!((result.b - 0.5).abs() < 0.01);
        assert!((result.a - 1.0).abs() < 0.01); // both BLACK and WHITE have a=1.0
    }

    #[test]
    fn with_alpha() {
        let c = Color::RED.with_alpha(0.5);
        assert!((c.r - 1.0).abs() < 0.01);
        assert!((c.a - 0.5).abs() < 0.01);
    }

    #[test]
    fn to_array() {
        let c = Color::rgba(0.1, 0.2, 0.3, 0.4);
        let arr = c.to_array();
        assert!((arr[0] - 0.1).abs() < 0.01);
        assert!((arr[1] - 0.2).abs() < 0.01);
        assert!((arr[2] - 0.3).abs() < 0.01);
        assert!((arr[3] - 0.4).abs() < 0.01);
    }

    #[test]
    fn default_is_white() {
        assert_eq!(Color::default(), Color::WHITE);
    }

    #[test]
    fn parse_hex_six_digits() {
        let c = Color::parse_hex("#4488FF").unwrap();
        assert!((c.r - 0x44 as f32 / 255.0).abs() < 1e-4);
        assert!((c.g - 0x88 as f32 / 255.0).abs() < 1e-4);
        assert!((c.b - 1.0).abs() < 1e-4);
        assert!((c.a - 1.0).abs() < 1e-4);
    }

    #[test]
    fn parse_hex_eight_digits_with_alpha() {
        let c = Color::parse_hex("00FF0080").unwrap();
        assert!(c.r.abs() < 1e-4);
        assert!((c.g - 1.0).abs() < 1e-4);
        assert!(c.b.abs() < 1e-4);
        assert!((c.a - 0x80 as f32 / 255.0).abs() < 1e-4);
    }

    #[test]
    fn parse_hex_three_digit_shorthand() {
        // "#f80" expands to "#ff8800".
        let c = Color::parse_hex("#f80").unwrap();
        assert!((c.r - 1.0).abs() < 1e-4);
        assert!((c.g - 0x88 as f32 / 255.0).abs() < 1e-4);
        assert!(c.b.abs() < 1e-4);
    }

    #[test]
    fn parse_hex_rejects_bad_input() {
        assert!(Color::parse_hex("#gg0000").is_none());
        assert!(Color::parse_hex("#12345").is_none());
        assert!(Color::parse_hex("").is_none());
        assert!(Color::parse_hex("nope").is_none());
    }

    #[test]
    fn preset_case_insensitive_and_separators() {
        assert_eq!(Color::preset("RED"), Some(Color::RED));
        assert_eq!(Color::preset("red"), Some(Color::RED));
        assert_eq!(Color::preset("Red"), Some(Color::RED));
        assert_eq!(Color::preset("DARK_GRAY"), Some(Color::DARK_GRAY));
        assert_eq!(Color::preset("dark gray"), Some(Color::DARK_GRAY));
        assert_eq!(Color::preset("dark-gray"), Some(Color::DARK_GRAY));
        // British spelling aliases.
        assert_eq!(Color::preset("grey"), Some(Color::GRAY));
        assert_eq!(Color::preset("light_grey"), Some(Color::LIGHT_GRAY));
        assert_eq!(Color::preset("unknown"), None);
    }

    #[test]
    fn parse_tries_preset_then_hex() {
        assert_eq!(Color::parse("red"), Some(Color::RED));
        assert_eq!(Color::parse("#4488ff"), Color::parse_hex("#4488ff"));
        assert_eq!(Color::parse("gibberish"), None);
    }

    #[test]
    fn predefined_colors_are_opaque() {
        // All named colors (except TRANSPARENT) should have a=1.0
        let opaque = [
            Color::RED,
            Color::GREEN,
            Color::BLUE,
            Color::WHITE,
            Color::BLACK,
            Color::YELLOW,
            Color::CYAN,
            Color::MAGENTA,
            Color::ORANGE,
            Color::GRAY,
            Color::DARK_GRAY,
            Color::LIGHT_GRAY,
        ];
        for c in &opaque {
            assert!(
                (c.a - 1.0).abs() < 0.01,
                "expected a=1.0, got a={} for {:?}",
                c.a,
                c
            );
        }
        // TRANSPARENT should have a=0.0
        assert!(
            (Color::TRANSPARENT.a - 0.0).abs() < 0.01,
            "TRANSPARENT.a = {}",
            Color::TRANSPARENT.a
        );
    }
}