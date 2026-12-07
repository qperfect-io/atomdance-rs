// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

use crate::generated_enums::GateAnimation;
use crate::{
    AtomStyle, Border, Color, DrawMode, MarkerShape, ResolvedAtomStyle, ResolvedTrapStyle, Stroke,
};

/// Visual theme controlling the rendering aesthetic.
///
/// Twelve presets are available:
/// - [`Theme::dark`] — dark background, blue ring traps, red semi-transparent tweezer, green atoms
/// - [`Theme::light`] — cream background, same layout with darker colours
/// - [`Theme::high_contrast`] — vivid blue/red/green primaries on pure black
/// - [`Theme::high_contrast_light`] — deep primaries on pure white
/// - [`Theme::tight_dark`] — dark background, all entities same small size
/// - [`Theme::tight_light`] — cream background, all entities same small size
/// - [`Theme::ccd_fluorescence`] — bright atoms on a dark field, full CCD noise chain
/// - [`Theme::ccd_fluorescence_on_white`] — hue-preserving stylisation: green atoms on a white field
///   (same fluorescence physics, alternative display formula — *not* an RGB inversion)
/// - [`Theme::ccd_fluorescence_negative`] — fluorescence frame put through the RGB-inversion
///   filter: magenta atoms on a near-white field (the "scientific negative" look)
/// - [`Theme::ccd_emccd`], [`Theme::ccd_emccd_on_white`], [`Theme::ccd_emccd_negative`] —
///   the three looks above imaged by an EMCCD camera instead of the default qCMOS
///
/// Legacy aliases (kept for backcompat): `ccd_dark` → `ccd_fluorescence`,
/// `ccd_light` → `ccd_fluorescence_on_white`,
/// `ccd_fluorescence_inverted` → `ccd_fluorescence_on_white` (deprecated in 0.11).
///
/// A theme supplies the defaults for every style field an entity leaves as
/// `None`. [`Scene::set_theme`](crate::Scene::set_theme) swaps the theme and
/// keeps explicit per-entity overrides; [`Scene::apply_theme`](crate::Scene::apply_theme)
/// also clears them.
///
/// ```
/// use atomdance_scene::{Atom, AtomStyle, Color, Scene, Theme};
/// use glam::Vec3;
///
/// let mut scene = Scene::new();
/// // This atom follows the theme's atom colour.
/// let plain = scene.add_atom(Atom::new(Vec3::ZERO));
/// // This one overrides it.
/// let red = scene.add_atom(Atom::new(Vec3::X).with_style(AtomStyle {
///     color: Some(Color::RED),
///     ..AtomStyle::default()
/// }));
///
/// scene.set_theme(Theme::light());
/// assert_eq!(scene.resolve_atom_style(scene.atom(plain).unwrap()).color, Theme::light().atom_color);
/// assert_eq!(scene.resolve_atom_style(scene.atom(red).unwrap()).color, Color::RED);
/// ```
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Theme {
    /// Scene background colour.
    pub background: Color,

    /// Static trap colour.
    pub trap_color: Color,
    /// Static trap radius in world units.
    pub trap_radius: f32,
    /// Static trap opacity.
    pub trap_opacity: f32,
    /// Static trap glow sigma (0 draws a flat marker).
    pub trap_glow: f32,
    /// Bounding-quad expansion factor for a glowing static trap.
    pub trap_glow_radius: f32,
    /// Ring width of a static trap, as a fraction of its radius; above 0
    /// draws a ring, 0 a filled disc.
    pub trap_stroke_width: f32,

    /// Tweezer (dynamic trap) colour.
    pub tweezer_color: Color,
    /// Tweezer radius in world units.
    pub tweezer_radius: f32,
    /// Tweezer opacity.
    pub tweezer_opacity: f32,
    /// Tweezer glow sigma (0 draws a flat marker).
    pub tweezer_glow: f32,
    /// Bounding-quad expansion factor for a glowing tweezer.
    pub tweezer_glow_radius: f32,
    /// Outline width of a tweezer marker.
    pub tweezer_stroke_width: f32,

    /// Atom colour.
    pub atom_color: Color,
    /// Atom radius in world units.
    pub atom_radius: f32,
    /// Atom glow sigma (0 draws a flat disc).
    pub atom_glow: f32,
    /// Bounding-quad expansion factor for a glowing atom.
    pub atom_glow_radius: f32,

    /// Grid line colour (see [`Theme::grid_stroke`]).
    pub grid_color: Color,
    /// Grid line width in world units.
    pub grid_width: f32,

    /// Colours of the two player tweezers in the game demos.
    pub player_colors: [Color; 2],
    /// Player tweezer radius in world units.
    pub player_radius: f32,
    /// Player tweezer glow sigma.
    pub player_glow: f32,
    /// Bounding-quad expansion factor for a glowing player tweezer.
    pub player_glow_radius: f32,

    /// Fill colours of the two target zones in the game demos.
    pub zone_colors: [Color; 2],
    /// Border colour of the game demos' target zones.
    pub zone_border: Color,
    /// Ordered overlay colours assigned to successive zones created without an
    /// explicit colour. The live position is tracked by the scene — see
    /// [`Scene::next_zone_color`](crate::Scene::next_zone_color). Fill and
    /// stroke alpha are applied downstream by `ZoneStyle`, so these are opaque.
    #[cfg_attr(feature = "serde", serde(default = "default_zone_cycle"))]
    pub zone_cycle: Vec<Color>,

    /// Whether this theme uses CCD drawing mode.
    pub ccd: bool,
    /// Optional explicit override for the CCD display polarity
    /// ([`crate::CcdBackground`]). When `None`, [`Theme::draw_mode`]
    /// derives the polarity from the chrome [`background`](Self::background)
    /// luminance — a 0.5 cutoff that does the right thing for the
    /// presets but can surprise authors of custom themes (e.g. a
    /// green-tinted background where you want a Black foreground). Set
    /// this field to take direct control.
    #[cfg_attr(feature = "serde", serde(default, deserialize_with = "crate::document::decoding::late_v4_ccd_background"))]
    pub ccd_background_override: Option<crate::draw_mode::CcdBackground>,
    /// Whether the CCD postprocess should run an RGB-inversion filter
    /// (`rgb → 1 − rgb`) at the end of the pipeline — turning the
    /// theme's normal frame into its honest negative. Used by
    /// [`Theme::ccd_fluorescence_negative`]. Default `false`.
    ///
    /// **Naming asymmetry**: this is a plain `bool`, while
    /// [`ccd_background_override`](Self::ccd_background_override) is an
    /// `Option<_>`. The asymmetry is deliberate — there is no
    /// luminance-derived default for inversion, so the "auto / override"
    /// distinction has no useful semantics here.
    pub ccd_invert_colors: bool,
    /// Whether the theme's camera is an EMCCD ([`CcdParams::emccd`](crate::CcdParams::emccd))
    /// instead of the default qCMOS camera. Default `false`.
    #[cfg_attr(feature = "serde", serde(default, deserialize_with = "crate::document::decoding::late_v4"))]
    pub ccd_emccd: bool,

    /// How gate outlines move while a gate fires. Scenes saved before this
    /// field existed load as [`GateAnimation::None`].
    #[cfg_attr(feature = "serde", serde(default, deserialize_with = "crate::document::decoding::late_v4"))]
    pub gate_animation: GateAnimation,
    /// Strength of [`gate_animation`](Self::gate_animation), as a fraction of
    /// the outline's size.
    #[cfg_attr(feature = "serde", serde(default = "default_gate_animation_amplitude", deserialize_with = "crate::document::decoding::late_v4_gate_animation_amplitude"))]
    pub gate_animation_amplitude: f32,

    /// Ring flash for a successful herald.
    #[cfg_attr(feature = "serde", serde(default = "default_herald_success", deserialize_with = "crate::document::decoding::late_v4_herald_success"))]
    pub herald_success_color: Color,
    /// Ring flash for a failed herald, and the ghost left by a lost atom.
    #[cfg_attr(feature = "serde", serde(default = "default_herald_failure", deserialize_with = "crate::document::decoding::late_v4_herald_failure"))]
    pub herald_failure_color: Color,
}

#[cfg(feature = "serde")]
pub(crate) fn default_gate_animation_amplitude() -> f32 {
    0.25
}

const HERALD_SUCCESS: Color = Color::rgb(0.30, 0.90, 0.45);
const HERALD_FAILURE: Color = Color::rgb(1.0, 0.35, 0.35);
// Darker pair for light backgrounds.
const HERALD_SUCCESS_LIGHT: Color = Color::rgb(0.10, 0.55, 0.20);
const HERALD_FAILURE_LIGHT: Color = Color::rgb(0.80, 0.15, 0.15);

#[cfg(feature = "serde")]
pub(crate) fn default_herald_success() -> Color {
    HERALD_SUCCESS
}

#[cfg(feature = "serde")]
pub(crate) fn default_herald_failure() -> Color {
    HERALD_FAILURE
}

// Shared colour palettes

// Dark palette
// #2b2f34
const DARK_BG: Color = Color::rgb(43.0 / 255.0, 47.0 / 255.0, 52.0 / 255.0);
// Trap ring and tweezer disc are kept near-opaque and saturated so the
// schematic reads clearly against the dark background.
const DARK_TRAP: Color = Color::rgba(0.45, 0.70, 1.0, 0.95);
const DARK_TWEEZER: Color = Color::rgba(1.0, 0.40, 0.30, 0.72);
const DARK_ATOM: Color = Color::rgb(0.30, 0.98, 0.45);
const DARK_GRID: Color = Color::rgba(0.32, 0.32, 0.38, 0.22);
const DARK_PLAYER: [Color; 2] = [
    Color::rgb(0.25, 0.95, 0.40),
    Color::rgb(1.0, 0.85, 0.20),
];
const DARK_ZONE: [Color; 2] = [
    Color::rgba(0.20, 0.50, 1.0, 0.08),
    Color::rgba(1.0, 0.30, 0.30, 0.08),
];
const DARK_ZONE_BORDER: Color = Color::rgba(0.50, 0.50, 0.50, 0.30);

// Light palette — fully opaque, dark colours for contrast on cream
const LIGHT_BG: Color = Color::rgb(0.98, 0.97, 0.94);
const LIGHT_TRAP: Color = Color::rgba(0.12, 0.25, 0.70, 0.80);
const LIGHT_TWEEZER: Color = Color::rgba(0.75, 0.15, 0.10, 0.55);
const LIGHT_ATOM: Color = Color::rgb(0.08, 0.50, 0.18);
const LIGHT_GRID: Color = Color::rgba(0.55, 0.55, 0.52, 0.18);
const LIGHT_PLAYER: [Color; 2] = [
    Color::rgb(0.08, 0.50, 0.22),
    Color::rgb(0.65, 0.40, 0.10),
];
const LIGHT_ZONE: [Color; 2] = [
    Color::rgba(0.15, 0.40, 0.90, 0.06),
    Color::rgba(0.90, 0.25, 0.25, 0.06),
];
const LIGHT_ZONE_BORDER: Color = Color::rgba(0.40, 0.40, 0.38, 0.25);

// High-contrast palette — vivid primaries on pure black for maximum legibility.
const HC_BG: Color = Color::BLACK;
const HC_TRAP: Color = Color::rgba(0.25, 0.55, 1.0, 1.0);   // blue ring
const HC_TWEEZER: Color = Color::rgba(1.0, 0.20, 0.20, 0.85); // red disc
const HC_ATOM: Color = Color::rgb(0.20, 1.0, 0.35);          // green
const HC_GRID: Color = Color::rgba(1.0, 1.0, 1.0, 0.20);     // white
const HC_PLAYER: [Color; 2] = [
    Color::rgb(0.20, 1.0, 0.35),
    Color::rgb(1.0, 0.85, 0.15),
];
const HC_ZONE: [Color; 2] = [
    Color::rgba(0.25, 0.55, 1.0, 0.12),
    Color::rgba(1.0, 0.20, 0.20, 0.12),
];
const HC_ZONE_BORDER: Color = Color::rgba(1.0, 1.0, 1.0, 0.45);

// High-contrast palette on pure white — deep, fully-opaque primaries for
// maximum legibility on a light background (print, projectors, accessibility).
const HC_LIGHT_BG: Color = Color::WHITE;
const HC_LIGHT_TRAP: Color = Color::rgba(0.00, 0.30, 0.90, 1.0);   // deep blue ring
const HC_LIGHT_TWEEZER: Color = Color::rgba(0.85, 0.0, 0.0, 0.90); // deep red disc
const HC_LIGHT_ATOM: Color = Color::rgb(0.0, 0.60, 0.18);          // dark green
const HC_LIGHT_GRID: Color = Color::rgba(0.0, 0.0, 0.0, 0.22);     // black
const HC_LIGHT_PLAYER: [Color; 2] = [
    Color::rgb(0.0, 0.55, 0.18),
    Color::rgb(0.80, 0.45, 0.0),
];
const HC_LIGHT_ZONE: [Color; 2] = [
    Color::rgba(0.00, 0.30, 0.90, 0.10),
    Color::rgba(0.85, 0.0, 0.0, 0.10),
];
const HC_LIGHT_ZONE_BORDER: Color = Color::rgba(0.0, 0.0, 0.0, 0.45);
const HC_LIGHT_ZONE_CYCLE: [Color; 6] = [
    Color::rgb(0.00, 0.30, 0.90), // blue
    Color::rgb(0.85, 0.00, 0.00), // red
    Color::rgb(0.00, 0.55, 0.18), // green
    Color::rgb(0.80, 0.50, 0.00), // amber
    Color::rgb(0.55, 0.10, 0.80), // purple
    Color::rgb(0.00, 0.55, 0.65), // teal
];

// Zone overlay colour cycles. Successive zones created without an explicit
// colour step through these hues. Stored opaque; `ZoneStyle` applies alpha.
const ZONE_CYCLE: [Color; 6] = [
    Color::rgb(0.30, 0.55, 1.00), // blue
    Color::rgb(1.00, 0.35, 0.35), // red
    Color::rgb(0.30, 0.90, 0.45), // green
    Color::rgb(1.00, 0.75, 0.20), // amber
    Color::rgb(0.75, 0.45, 1.00), // purple
    Color::rgb(0.25, 0.85, 0.90), // cyan
];
const HC_ZONE_CYCLE: [Color; 6] = [
    Color::rgb(0.25, 0.55, 1.00), // blue
    Color::rgb(1.00, 0.20, 0.20), // red
    Color::rgb(0.20, 1.00, 0.35), // green
    Color::rgb(1.00, 0.85, 0.15), // yellow
    Color::rgb(0.85, 0.30, 1.00), // magenta
    Color::rgb(0.20, 0.95, 1.00), // cyan
];

/// Default zone cycle for themes deserialised before the field existed.
/// Only referenced by the serde `default` attribute on [`Theme::zone_cycle`].
#[cfg_attr(not(feature = "serde"), allow(dead_code))]
fn default_zone_cycle() -> Vec<Color> {
    ZONE_CYCLE.to_vec()
}

// Sizes (designed for default grid spacing of 2, half-step 1)
const TRAP_RADIUS: f32 = 0.30;    // outermost — largest
const TWEEZER_RADIUS: f32 = 0.25; // intermediate
// Smaller than the trap's inner opening (TRAP_RADIUS × (1 − trap_stroke_width) ≈ 0.26)
// so the ring stays visible as a halo around the atom.
const ATOM_RADIUS: f32 = 0.15;
const TIGHT_RADIUS: f32 = 0.20;   // all entities same size in tight/ccd modes

impl Default for Theme {
    fn default() -> Self {
        Self::dark()
    }
}

/// A bundled theme in [`Theme::PRESETS`].
#[derive(Debug, Clone, Copy)]
pub struct ThemePreset {
    /// Stable snake_case name, as [`Theme::by_name`] and the wrappers take it.
    pub name: &'static str,
    /// Menu label.
    pub label: &'static str,
    /// Builds the theme.
    pub make: fn() -> Theme,
}

impl Theme {
    // Standard presets

    /// Dark background, blue ring traps (largest), red semi-transparent tweezer
    /// disc, green solid atom sized to sit inside the trap ring's opening.
    pub fn dark() -> Self {
        Self {
            background: DARK_BG,

            // Traps: blue border-only ring (largest)
            trap_color: DARK_TRAP,
            trap_radius: TRAP_RADIUS,
            trap_opacity: 1.0,
            trap_glow: 0.0,
            trap_glow_radius: 1.08,
            trap_stroke_width: 0.12,

            // Tweezers: red semi-transparent disc
            tweezer_color: DARK_TWEEZER,
            tweezer_radius: TWEEZER_RADIUS,
            tweezer_opacity: 1.0,
            tweezer_glow: 0.0,
            tweezer_glow_radius: 1.08,
            tweezer_stroke_width: 0.0,

            // Atoms: green solid disc, smaller than the trap ring's opening
            atom_color: DARK_ATOM,
            atom_radius: ATOM_RADIUS,
            atom_glow: 0.0,
            atom_glow_radius: 1.08,

            grid_color: DARK_GRID,
            grid_width: 0.02,

            player_colors: DARK_PLAYER,
            player_radius: 0.24,
            player_glow: 0.0,
            player_glow_radius: 1.08,

            zone_colors: DARK_ZONE,
            zone_border: DARK_ZONE_BORDER,
            zone_cycle: ZONE_CYCLE.to_vec(),

            ccd: false,
            ccd_background_override: None,
            ccd_invert_colors: false,
            ccd_emccd: false,
            gate_animation: GateAnimation::None,
            gate_animation_amplitude: 0.25,
            herald_success_color: HERALD_SUCCESS,
            herald_failure_color: HERALD_FAILURE,
        }
    }

    /// Cream background, dark blue ring traps, dark red semi-transparent tweezer,
    /// dark green solid atom. Same sizes as [`Theme::dark`].
    pub fn light() -> Self {
        Self {
            background: LIGHT_BG,

            trap_color: LIGHT_TRAP,
            trap_radius: TRAP_RADIUS,
            trap_opacity: 1.0,
            trap_glow: 0.0,
            trap_glow_radius: 1.08,
            trap_stroke_width: 0.12,

            tweezer_color: LIGHT_TWEEZER,
            tweezer_radius: TWEEZER_RADIUS,
            tweezer_opacity: 1.0,
            tweezer_glow: 0.0,
            tweezer_glow_radius: 1.08,
            tweezer_stroke_width: 0.0,

            atom_color: LIGHT_ATOM,
            atom_radius: ATOM_RADIUS,
            atom_glow: 0.0,
            atom_glow_radius: 1.08,

            grid_color: LIGHT_GRID,
            grid_width: 0.02,

            player_colors: LIGHT_PLAYER,
            player_radius: 0.24,
            player_glow: 0.0,
            player_glow_radius: 1.08,

            zone_colors: LIGHT_ZONE,
            zone_border: LIGHT_ZONE_BORDER,
            zone_cycle: ZONE_CYCLE.to_vec(),

            ccd: false,
            ccd_background_override: None,
            ccd_invert_colors: false,
            ccd_emccd: false,
            gate_animation: GateAnimation::None,
            gate_animation_amplitude: 0.25,
            herald_success_color: HERALD_SUCCESS_LIGHT,
            herald_failure_color: HERALD_FAILURE_LIGHT,
        }
    }

    /// Pure-black background with vivid primaries — blue ring traps, red tweezer
    /// discs, green atoms, white grid and labels. Maximises legibility for
    /// presentations and accessibility; same layout and sizes as [`Theme::dark`].
    pub fn high_contrast() -> Self {
        Self {
            background: HC_BG,

            trap_color: HC_TRAP,
            trap_radius: TRAP_RADIUS,
            trap_opacity: 1.0,
            trap_glow: 0.0,
            trap_glow_radius: 1.08,
            trap_stroke_width: 0.12,

            tweezer_color: HC_TWEEZER,
            tweezer_radius: TWEEZER_RADIUS,
            tweezer_opacity: 1.0,
            tweezer_glow: 0.0,
            tweezer_glow_radius: 1.08,
            tweezer_stroke_width: 0.0,

            atom_color: HC_ATOM,
            atom_radius: ATOM_RADIUS,
            atom_glow: 0.0,
            atom_glow_radius: 1.08,

            grid_color: HC_GRID,
            grid_width: 0.02,

            player_colors: HC_PLAYER,
            player_radius: 0.24,
            player_glow: 0.0,
            player_glow_radius: 1.08,

            zone_colors: HC_ZONE,
            zone_border: HC_ZONE_BORDER,
            zone_cycle: HC_ZONE_CYCLE.to_vec(),

            ccd: false,
            ccd_background_override: None,
            ccd_invert_colors: false,
            ccd_emccd: false,
            gate_animation: GateAnimation::None,
            gate_animation_amplitude: 0.25,
            herald_success_color: HERALD_SUCCESS,
            herald_failure_color: HERALD_FAILURE,
        }
    }

    /// Pure-white background with deep, fully-opaque primaries — the light-mode
    /// counterpart to [`Theme::high_contrast`]. Same layout and sizes as
    /// [`Theme::dark`]; maximises legibility for print and projectors.
    pub fn high_contrast_light() -> Self {
        Self {
            background: HC_LIGHT_BG,

            trap_color: HC_LIGHT_TRAP,
            trap_radius: TRAP_RADIUS,
            trap_opacity: 1.0,
            trap_glow: 0.0,
            trap_glow_radius: 1.08,
            trap_stroke_width: 0.12,

            tweezer_color: HC_LIGHT_TWEEZER,
            tweezer_radius: TWEEZER_RADIUS,
            tweezer_opacity: 1.0,
            tweezer_glow: 0.0,
            tweezer_glow_radius: 1.08,
            tweezer_stroke_width: 0.0,

            atom_color: HC_LIGHT_ATOM,
            atom_radius: ATOM_RADIUS,
            atom_glow: 0.0,
            atom_glow_radius: 1.08,

            grid_color: HC_LIGHT_GRID,
            grid_width: 0.02,

            player_colors: HC_LIGHT_PLAYER,
            player_radius: 0.24,
            player_glow: 0.0,
            player_glow_radius: 1.08,

            zone_colors: HC_LIGHT_ZONE,
            zone_border: HC_LIGHT_ZONE_BORDER,
            zone_cycle: HC_LIGHT_ZONE_CYCLE.to_vec(),

            ccd: false,
            ccd_background_override: None,
            ccd_invert_colors: false,
            ccd_emccd: false,
            gate_animation: GateAnimation::None,
            gate_animation_amplitude: 0.25,
            herald_success_color: HERALD_SUCCESS_LIGHT,
            herald_failure_color: HERALD_FAILURE_LIGHT,
        }
    }

    // Tight presets

    /// Dark background, all entities the same small radius (atom-sized),
    /// semi-transparent discs for traps and tweezers. Same dark-palette colours.
    pub fn tight_dark() -> Self {
        Self {
            background: DARK_BG,

            trap_color: DARK_TRAP,
            trap_radius: TIGHT_RADIUS,
            trap_opacity: 1.0,
            trap_glow: 0.0,
            trap_glow_radius: 1.08,
            trap_stroke_width: 0.0, // disc, not ring

            tweezer_color: DARK_TWEEZER,
            tweezer_radius: TIGHT_RADIUS,
            tweezer_opacity: 1.0,
            tweezer_glow: 0.0,
            tweezer_glow_radius: 1.08,
            tweezer_stroke_width: 0.0,

            atom_color: DARK_ATOM,
            atom_radius: TIGHT_RADIUS,
            atom_glow: 0.0,
            atom_glow_radius: 1.08,

            grid_color: DARK_GRID,
            grid_width: 0.015,

            player_colors: DARK_PLAYER,
            player_radius: 0.20,
            player_glow: 0.0,
            player_glow_radius: 1.08,

            zone_colors: DARK_ZONE,
            zone_border: DARK_ZONE_BORDER,
            zone_cycle: ZONE_CYCLE.to_vec(),

            ccd: false,
            ccd_background_override: None,
            ccd_invert_colors: false,
            ccd_emccd: false,
            gate_animation: GateAnimation::None,
            gate_animation_amplitude: 0.25,
            herald_success_color: HERALD_SUCCESS,
            herald_failure_color: HERALD_FAILURE,
        }
    }

    /// Cream background, all entities the same small radius, semi-transparent
    /// discs. Same light-palette colours.
    pub fn tight_light() -> Self {
        Self {
            background: LIGHT_BG,

            trap_color: LIGHT_TRAP,
            trap_radius: TIGHT_RADIUS,
            trap_opacity: 1.0,
            trap_glow: 0.0,
            trap_glow_radius: 1.08,
            trap_stroke_width: 0.0,

            tweezer_color: LIGHT_TWEEZER,
            tweezer_radius: TIGHT_RADIUS,
            tweezer_opacity: 1.0,
            tweezer_glow: 0.0,
            tweezer_glow_radius: 1.08,
            tweezer_stroke_width: 0.0,

            atom_color: LIGHT_ATOM,
            atom_radius: TIGHT_RADIUS,
            atom_glow: 0.0,
            atom_glow_radius: 1.08,

            grid_color: LIGHT_GRID,
            grid_width: 0.015,

            player_colors: LIGHT_PLAYER,
            player_radius: 0.20,
            player_glow: 0.0,
            player_glow_radius: 1.08,

            zone_colors: LIGHT_ZONE,
            zone_border: LIGHT_ZONE_BORDER,
            zone_cycle: ZONE_CYCLE.to_vec(),

            ccd: false,
            ccd_background_override: None,
            ccd_invert_colors: false,
            ccd_emccd: false,
            gate_animation: GateAnimation::None,
            gate_animation_amplitude: 0.25,
            herald_success_color: HERALD_SUCCESS_LIGHT,
            herald_failure_color: HERALD_FAILURE_LIGHT,
        }
    }

    // CCD presets

    /// Fluorescence camera preset: dark background, atoms appear as bright
    /// green spots above a faint shot-noise floor (low background_level).
    pub fn ccd_fluorescence() -> Self {
        Self {
            background: DARK_BG,

            // Low-alpha stroke circles (visible but subtle when show_traps is on)
            trap_color: Color::rgba(0.45, 0.65, 1.0, 0.18),
            trap_radius: TIGHT_RADIUS,
            trap_opacity: 1.0,
            trap_glow: 0.0,
            trap_glow_radius: 1.08,
            trap_stroke_width: 0.12,

            tweezer_color: Color::rgba(1.0, 0.35, 0.25, 0.18),
            tweezer_radius: TIGHT_RADIUS,
            tweezer_opacity: 1.0,
            tweezer_glow: 0.0,
            tweezer_glow_radius: 1.08,
            tweezer_stroke_width: 0.12,

            // Atoms: green with subtle glow
            atom_color: DARK_ATOM,
            atom_radius: TIGHT_RADIUS,
            atom_glow: 0.25,
            atom_glow_radius: 1.3,

            grid_color: DARK_GRID,
            grid_width: 0.015,

            player_colors: DARK_PLAYER,
            player_radius: 0.20,
            player_glow: 0.0,
            player_glow_radius: 1.08,

            zone_colors: DARK_ZONE,
            zone_border: DARK_ZONE_BORDER,
            zone_cycle: ZONE_CYCLE.to_vec(),

            ccd: true,
            ccd_background_override: None,
            ccd_invert_colors: false,
            ccd_emccd: false,
            gate_animation: GateAnimation::None,
            gate_animation_amplitude: 0.25,
            herald_success_color: HERALD_SUCCESS,
            herald_failure_color: HERALD_FAILURE,
        }
    }

    /// Hue-preserving "fluorescence on white" preset: same physics as
    /// [`Self::ccd_fluorescence`] (atoms emit photons, Poisson + read noise),
    /// rendered through the alternative `rgb = 1 − inv_mask·v` display
    /// formula so atoms appear as desaturated green spots on a
    /// print-friendly white field. Useful for figures and papers;
    /// **not** a physical imaging modality (real fluorescence cameras
    /// record emission against a dark sea).
    ///
    /// Distinct from [`Self::ccd_fluorescence_negative`]: this preset
    /// preserves the foreground hue (green stays green); the negative
    /// preset RGB-inverts the frame (green becomes magenta).
    pub fn ccd_fluorescence_on_white() -> Self {
        Self {
            background: LIGHT_BG,

            trap_color: Color::rgba(0.12, 0.25, 0.70, 0.18),
            trap_radius: TIGHT_RADIUS,
            trap_opacity: 1.0,
            trap_glow: 0.0,
            trap_glow_radius: 1.08,
            trap_stroke_width: 0.12,

            tweezer_color: Color::rgba(0.75, 0.15, 0.10, 0.18),
            tweezer_radius: TIGHT_RADIUS,
            tweezer_opacity: 1.0,
            tweezer_glow: 0.0,
            tweezer_glow_radius: 1.08,
            tweezer_stroke_width: 0.12,

            // Schematic fallback only: in camera mode the foreground mask sets
            // the visible hue.
            atom_color: Color::rgb(0.16, 0.48, 0.22),
            atom_radius: TIGHT_RADIUS,
            atom_glow: 0.20,
            atom_glow_radius: 1.3,

            grid_color: LIGHT_GRID,
            grid_width: 0.015,

            player_colors: LIGHT_PLAYER,
            player_radius: 0.20,
            player_glow: 0.0,
            player_glow_radius: 1.08,

            zone_colors: LIGHT_ZONE,
            zone_border: LIGHT_ZONE_BORDER,
            zone_cycle: ZONE_CYCLE.to_vec(),

            ccd: true,
            ccd_background_override: None,
            ccd_invert_colors: false,
            ccd_emccd: false,
            gate_animation: GateAnimation::None,
            gate_animation_amplitude: 0.25,
            herald_success_color: HERALD_SUCCESS_LIGHT,
            herald_failure_color: HERALD_FAILURE_LIGHT,
        }
    }


    /// Deprecated alias for [`Self::ccd_fluorescence_on_white`].
    ///
    /// Renamed in 0.11 because "_inverted" and "_negative" were both
    /// English synonyms for "flipped" — the new name describes the
    /// *output* (atoms on a white field) rather than the operation.
    /// Will be removed in 0.13.
    #[deprecated(since = "0.11.0", note = "use `ccd_fluorescence_on_white` — 'inverted' was confusable with 'negative' (the RGB-invert filter); the new name describes the output instead")]
    pub fn ccd_fluorescence_inverted() -> Self {
        Self::ccd_fluorescence_on_white()
    }

    /// Negative-image fluorescence preset: same physics as
    /// [`Self::ccd_fluorescence`] (atoms emit photons on a near-black sea)
    /// but the rendered frame is run through the
    /// [`CcdParams::invert_colors`](crate::CcdParams::invert_colors) post-process filter, producing the
    /// honest "scientific negative" look.
    ///
    /// Visually distinct from [`Self::ccd_fluorescence_inverted`]: the
    /// inverted preset is a *hue-preserving* stylisation (green atoms
    /// stay green on a white field via a different display formula),
    /// while this preset is the *RGB negative* (green atoms become
    /// magenta on a near-white field; with `foreground = White` the
    /// neutral mask gives clean black-on-white). Use this for print
    /// figures and "Photoshop-invert" aesthetics.
    pub fn ccd_fluorescence_negative() -> Self {
        // Use the standard fluorescence chrome (dark background) — the
        // schematic fallback inherits it when CCD mode is off; the CCD
        // pipeline picks up the inversion via `ccd_invert_colors = true`.
        let mut t = Self::ccd_fluorescence();
        t.ccd_invert_colors = true;
        t
    }

    /// EMCCD camera preset: the [`Self::ccd_fluorescence`] look imaged with
    /// [`CcdParams::emccd`](crate::CcdParams::emccd) — an iXon-style
    /// electron-multiplying camera, whose gain noise roughens the spots and
    /// whose 0.4 µm pixels are coarser than the default qCMOS camera's.
    pub fn ccd_emccd() -> Self {
        let mut t = Self::ccd_fluorescence();
        t.ccd_emccd = true;
        t
    }

    /// [`Self::ccd_fluorescence_on_white`] imaged with the EMCCD camera
    /// ([`CcdParams::emccd`](crate::CcdParams::emccd)).
    pub fn ccd_emccd_on_white() -> Self {
        let mut t = Self::ccd_fluorescence_on_white();
        t.ccd_emccd = true;
        t
    }

    /// [`Self::ccd_fluorescence_negative`] imaged with the EMCCD camera
    /// ([`CcdParams::emccd`](crate::CcdParams::emccd)).
    pub fn ccd_emccd_negative() -> Self {
        let mut t = Self::ccd_fluorescence_negative();
        t.ccd_emccd = true;
        t
    }

    // Backwards-compatible aliases

    /// Alias for [`Theme::dark`].
    pub fn animation_dark() -> Self { Self::dark() }
    /// Alias for [`Theme::light`].
    pub fn animation_light() -> Self { Self::light() }
    /// Alias for [`Theme::ccd_fluorescence`].
    pub fn ccd() -> Self { Self::ccd_fluorescence() }
    /// Alias for [`Theme::dark`].
    pub fn classic() -> Self { Self::dark() }
    /// Alias for [`Theme::ccd_fluorescence`].
    pub fn fluorescence() -> Self { Self::ccd_fluorescence() }
    /// Alias for [`Theme::ccd_fluorescence`].
    pub fn ccd_dark() -> Self { Self::ccd_fluorescence() }
    /// Alias for [`Theme::ccd_fluorescence_on_white`].
    ///
    /// **Behaviour history**: in 0.9 this aliased to `ccd_absorption`; in
    /// 0.10 it was repointed to the new "fluorescence on white" preset
    /// (originally named `ccd_fluorescence_inverted`); in 0.11 the
    /// preset was renamed to `ccd_fluorescence_on_white`. The visual
    /// `ccd_light` produces is unchanged across 0.10 and 0.11.
    pub fn ccd_light() -> Self { Self::ccd_fluorescence_on_white() }

    /// The bundled presets, in menu order: schematic first, then CCD. Menus
    /// that only offer schematic themes filter on
    /// `(p.make)().draw_mode() == DrawMode::Default`.
    ///
    /// ```
    /// use atomdance_scene::{DrawMode, Theme};
    ///
    /// let schematic: Vec<&str> = Theme::PRESETS
    ///     .iter()
    ///     .filter(|p| (p.make)().draw_mode() == DrawMode::Default)
    ///     .map(|p| p.label)
    ///     .collect();
    /// assert_eq!(schematic[0], "Dark");
    /// ```
    pub const PRESETS: &'static [ThemePreset] = &[
        ThemePreset { name: "dark", label: "Dark", make: Self::dark },
        ThemePreset { name: "light", label: "Light", make: Self::light },
        ThemePreset { name: "high_contrast", label: "High contrast", make: Self::high_contrast },
        ThemePreset { name: "high_contrast_light", label: "High contrast (light)", make: Self::high_contrast_light },
        ThemePreset { name: "tight_dark", label: "Tight dark", make: Self::tight_dark },
        ThemePreset { name: "tight_light", label: "Tight light", make: Self::tight_light },
        ThemePreset { name: "ccd_fluorescence", label: "CCD fluorescence", make: Self::ccd_fluorescence },
        ThemePreset { name: "ccd_fluorescence_on_white", label: "CCD fluorescence on white", make: Self::ccd_fluorescence_on_white },
        ThemePreset { name: "ccd_fluorescence_negative", label: "CCD fluorescence negative", make: Self::ccd_fluorescence_negative },
        ThemePreset { name: "ccd_emccd", label: "EMCCD", make: Self::ccd_emccd },
        ThemePreset { name: "ccd_emccd_on_white", label: "EMCCD on white", make: Self::ccd_emccd_on_white },
        ThemePreset { name: "ccd_emccd_negative", label: "EMCCD negative", make: Self::ccd_emccd_negative },
    ];

    /// A preset by name: a [`Theme::PRESETS`] name or one of the aliases
    /// (`classic`, `ccd_dark`, `ccd_light`, …). Case-insensitive; `-` and `_`
    /// are interchangeable. `None` for an unknown name.
    ///
    /// ```
    /// use atomdance_scene::Theme;
    ///
    /// assert!(Theme::by_name("High-Contrast").is_some());
    /// assert!(Theme::by_name("ccd_light").is_some());
    /// assert!(Theme::by_name("sepia").is_none());
    /// ```
    pub fn by_name(name: &str) -> Option<Theme> {
        let key = name.to_ascii_lowercase().replace('-', "_");
        let canonical = match key.as_str() {
            "classic" | "animation_dark" => "dark",
            "high_contrast_dark" => "high_contrast",
            "animation_light" => "light",
            "ccd" | "ccd_dark" | "fluorescence" => "ccd_fluorescence",
            "ccd_light" | "ccd_fluorescence_inverted" => "ccd_fluorescence_on_white",
            k => k,
        };
        Self::PRESETS.iter().find(|p| p.name == canonical).map(|p| (p.make)())
    }

    /// Returns the [`DrawMode`] for this theme.
    ///
    /// Schematic themes return [`DrawMode::Default`]. CCD themes return
    /// [`DrawMode::Ccd`] with the [`CcdParams::default`](crate::CcdParams::default)
    /// camera, or [`CcdParams::emccd`](crate::CcdParams::emccd) when
    /// [`ccd_emccd`](Self::ccd_emccd) is set. The display polarity
    /// (`CcdParams::background`) comes from
    /// [`ccd_background_override`](Self::ccd_background_override) when set;
    /// otherwise it is derived from the theme's own background.
    pub fn draw_mode(&self) -> DrawMode {
        if !self.ccd {
            return DrawMode::Default;
        }
        let background = self.ccd_background_override.unwrap_or_else(|| {
            // Luminance-derived fallback: ITU-R BT.601 weighting at a 0.5
            // cutoff. Right thing for stock themes, can surprise authors of
            // mid-grey or tinted backgrounds — those should set
            // `ccd_background_override` explicitly.
            let bg_lum = self.background.r * 0.299
                + self.background.g * 0.587
                + self.background.b * 0.114;
            if bg_lum < 0.5 {
                crate::draw_mode::CcdBackground::Black
            } else {
                crate::draw_mode::CcdBackground::White
            }
        });
        let camera = if self.ccd_emccd {
            crate::draw_mode::CcdParams::emccd()
        } else {
            crate::draw_mode::CcdParams::default()
        };
        DrawMode::Ccd(crate::draw_mode::CcdParams {
            background,
            invert_colors: self.ccd_invert_colors,
            ..camera
        })
    }

    // Style helpers
    //
    // These produce [`ResolvedTrapStyle`] / [`ResolvedAtomStyle`] values —
    // fully-concrete styles with no `None` fields — suitable for rendering
    // or for seeding a resolve call. Entity-level `TrapStyle`/`AtomStyle`
    // structs are per-field `Option<T>` and pull their defaults from here.

    /// Fully-resolved style for a static trap (SLM / lattice) under this theme.
    pub fn trap_style(&self) -> ResolvedTrapStyle {
        ResolvedTrapStyle {
            color: self.trap_color,
            radius: self.trap_radius,
            opacity: self.trap_opacity,
            shape: if self.trap_stroke_width > 0.0 {
                MarkerShape::Ring
            } else {
                MarkerShape::Circle
            },
            stroke_width: self.trap_stroke_width,
            glow: self.trap_glow,
            glow_radius: self.trap_glow_radius,
            glow_core: 0.08,
            label: None,
        }
    }

    /// Fully-resolved style for a dynamic tweezer (AOD) under this theme.
    pub fn tweezer_style(&self) -> ResolvedTrapStyle {
        ResolvedTrapStyle {
            color: self.tweezer_color,
            radius: self.tweezer_radius,
            opacity: self.tweezer_opacity,
            // A filled disc reads distinctly from the static trap's ring (disc
            // vs ring, and a different colour). `MarkerShape::Cross` is still
            // available if a caller explicitly wants the crosshair glyph.
            shape: MarkerShape::Circle,
            stroke_width: self.tweezer_stroke_width,
            glow: self.tweezer_glow,
            glow_radius: self.tweezer_glow_radius,
            glow_core: 0.08,
            label: None,
        }
    }

    /// Fully-resolved style for a generic atom under this theme.
    pub fn atom_style(&self) -> ResolvedAtomStyle {
        ResolvedAtomStyle {
            color: self.atom_color,
            radius: self.atom_radius,
            shape: MarkerShape::Circle,
            opacity: 1.0,
            label: None,
            border: None,
            glow: self.atom_glow,
            glow_radius: self.atom_glow_radius,
            glow_core: 0.28,
            emission: 1.0,
        }
    }

    /// Style of player tweezer `idx` (0 or 1) while idle, for the game demos.
    pub fn player_idle_style(&self, idx: usize) -> AtomStyle {
        if self.player_glow > 0.0 {
            AtomStyle {
                color: Some(Color::rgba(1.0, 0.30, 0.15, 0.80)),
                radius: Some(0.14),
                glow: Some(0.50),
                glow_radius: Some(2.0),
                glow_core: Some(0.05),
                opacity: Some(0.80),
                ..Default::default()
            }
        } else {
            AtomStyle {
                color: Some(self.player_colors[idx.min(1)].with_alpha(0.40)),
                radius: Some(self.player_radius),
                opacity: Some(0.40),
                border: Some(Border::new(
                    self.player_colors[idx.min(1)].with_alpha(0.7),
                    0.25,
                )),
                ..Default::default()
            }
        }
    }

    /// Style of player tweezer `idx` (0 or 1) while carrying, for the game demos.
    pub fn player_active_style(&self, idx: usize) -> AtomStyle {
        if self.player_glow > 0.0 {
            AtomStyle {
                color: Some(self.player_colors[idx.min(1)].with_alpha(0.35)),
                radius: Some(self.atom_radius * 1.8),
                glow: Some(self.player_glow * 1.2),
                glow_radius: Some(self.player_glow_radius * 1.1),
                glow_core: Some(0.04),
                opacity: Some(0.35),
                ..Default::default()
            }
        } else {
            AtomStyle {
                color: Some(self.player_colors[idx.min(1)].with_alpha(0.30)),
                radius: Some(self.player_radius),
                opacity: Some(0.30),
                border: Some(Border::new(
                    self.player_colors[idx.min(1)].with_alpha(0.7),
                    0.18,
                )),
                ..Default::default()
            }
        }
    }

    /// Stroke for grid lines: [`grid_color`](Self::grid_color) at
    /// [`grid_width`](Self::grid_width).
    pub fn grid_stroke(&self) -> Stroke {
        Stroke::new(self.grid_color, self.grid_width)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_resolves_by_its_name() {
        for p in Theme::PRESETS {
            let t = Theme::by_name(p.name).unwrap_or_else(|| panic!("{}", p.name));
            assert_eq!(t.background, (p.make)().background, "{}", p.name);
        }
        assert_eq!(Theme::by_name("CCD-Light").unwrap().background, Theme::ccd_fluorescence_on_white().background);
    }

    #[test]
    fn dark_atom_fits_inside_trap_ring() {
        let t = Theme::dark();
        // The atom disc must be smaller than the trap ring's inner opening so
        // the ring reads as a halo around the atom.
        let inner = t.trap_radius - t.trap_stroke_width;
        assert!(t.atom_radius < inner, "atom {} >= ring opening {inner}", t.atom_radius);
    }

    #[test]
    fn high_contrast_is_black_with_cycle() {
        let t = Theme::high_contrast();
        assert_eq!(t.background, Color::BLACK);
        assert!(t.zone_cycle.len() >= 2);
    }

    #[test]
    fn high_contrast_light_is_white_with_cycle() {
        let t = Theme::high_contrast_light();
        assert_eq!(t.background, Color::WHITE);
        assert!(t.zone_cycle.len() >= 2);
    }

    #[test]
    fn tweezer_reads_distinctly_from_trap() {
        // AOD tweezers render as a filled disc, the static SLM trap as a ring —
        // distinct by shape (and colour) without a crosshair glyph.
        for t in [Theme::dark(), Theme::high_contrast(), Theme::ccd_fluorescence()] {
            assert_eq!(t.tweezer_style().shape, MarkerShape::Circle);
            assert_ne!(t.tweezer_style().shape, t.trap_style().shape);
        }
    }

    #[test]
    fn every_preset_has_a_zone_cycle() {
        for t in [
            Theme::dark(), Theme::light(), Theme::high_contrast(),
            Theme::high_contrast_light(),
            Theme::tight_dark(), Theme::tight_light(),
            Theme::ccd_fluorescence(), Theme::ccd_emccd(),
            Theme::ccd_emccd_on_white(), Theme::ccd_emccd_negative(),
        ] {
            assert!(!t.zone_cycle.is_empty());
        }
    }
}
