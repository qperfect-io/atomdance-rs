// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

/// How the scene is drawn. Themes provide a default via [`Theme::draw_mode()`](crate::Theme::draw_mode).
#[derive(Debug, Clone, PartialEq)]
pub enum DrawMode {
    /// Schematic rendering — traps as rings/circles, atoms as circles.
    /// All styling comes from the [`Theme`](crate::Theme) applied to the scene.
    Default,

    /// Fluorescence camera simulation.
    ///
    /// Each atom is imaged through a microscope onto a pixelated sensor:
    /// the light it emits is collected by the objective, spread by the
    /// point spread function (PSF), integrated over each pixel, and then
    /// read out with shot noise, sensor noise and saturation. Traps are
    /// optionally drawn as a low-alpha schematic overlay on top. See
    /// [`CcdParams`] for the model and [`crate::ccd`] for the image formation.
    Ccd(CcdParams),
}

impl DrawMode {
    /// Camera mode with default parameters (see [`CcdParams::default`]).
    pub fn ccd() -> Self {
        Self::Ccd(CcdParams::default())
    }
}

/// Point spread function model of the imaging objective.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Psf {
    /// Scalar diffraction through a circular pupil of the objective's
    /// numerical aperture. With no aberrations and the atom in focus this is
    /// the Airy pattern; [`CcdParams::aberrations`] and the atom's distance
    /// from [`CcdParams::focus_z`] add the corresponding pupil phase, so
    /// defocused atoms blur and aberrated optics distort the spot. Default.
    Diffraction,
    /// Gaussian spot of standard deviation `sigma` (world units), ignoring
    /// focus and aberrations. Use it to match a measured spot width, which
    /// in real experiments is often wider than the diffraction limit
    /// because the atom moves and heats during the exposure.
    Gaussian {
        /// Standard deviation in world units (µm).
        sigma: f32,
    },
}

/// Camera sensor technology. Decides how photoelectrons turn into counts.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sensor {
    /// sCMOS / qCMOS: each pixel reads its photoelectrons with Gaussian read
    /// noise of σ = [`CcdParams::read_noise`]. Default.
    Cmos,
    /// Electron-multiplying CCD. The photoelectrons of a pixel pass through
    /// an avalanche gain register before readout: `n` electrons leave it as
    /// a Gamma(n, `em_gain`) distributed charge, which doubles the shot-noise
    /// variance (excess noise factor F = √2) at every signal level. The
    /// output amplifier's read noise [`CcdParams::read_noise`] is divided by
    /// `em_gain`, which is what makes EMCCDs nearly read-noise free.
    Emccd {
        /// Mean gain of the electron-multiplying register (typically 100–1000).
        em_gain: f32,
    },
}

/// Fluorescence camera simulation parameters.
///
/// The model follows the light from the atom to the displayed pixel, in
/// physical units (world unit = µm):
///
/// 1. **Emission.** Each atom scatters
///    [`scattering_rate`](Self::scattering_rate) photons per second for
///    [`exposure`](Self::exposure) seconds, isotropically.
/// 2. **Collection.** The objective collects the fraction
///    `(1 − √(1 − NA²)) / 2` of them; the optics transmit
///    [`transmission`](Self::transmission); the sensor converts them with
///    [`quantum_efficiency`](Self::quantum_efficiency). The product is the
///    mean number of detected photoelectrons per atom,
///    [`photoelectrons_per_atom`](Self::photoelectrons_per_atom).
/// 3. **Imaging.** The light lands on the sensor spread by the [`Psf`],
///    magnified so one pixel of pitch [`pixel_pitch`](Self::pixel_pitch)
///    covers [`pixel_size`](Self::pixel_size) = pitch / magnification in
///    the atom plane. The PSF is integrated exactly over each pixel, and
///    atom positions are never snapped to the pixel grid, so an atom
///    drifting by a fraction of a pixel changes the image smoothly.
/// 4. **Detection.** Each pixel's photoelectron count is drawn from a
///    Poisson distribution around its mean: atom light plus
///    [`background_level`](Self::background_level). The [`Sensor`] then
///    adds its noise (Gaussian read noise for CMOS, avalanche gain noise
///    for EMCCD), and the result saturates at
///    [`well_depth`](Self::well_depth). Counts are reported in
///    photoelectrons, offset-subtracted, so dark pixels scatter around zero.
/// 5. **Display.** Counts ÷ [`white_level`](Self::white_level) map linearly
///    to the display value, as an image viewer such as matplotlib's
///    `imshow` would show the raw frame.
///
/// The sensor grid is fixed to the atom plane (the world), not the screen:
/// panning, zooming or rotating the view moves the camera image like a
/// photograph. When a sensor pixel is smaller than a screen pixel, pixels
/// are binned (summed) for display, which is exact for the noise model.
///
/// Not modelled: the dipole emission pattern and polarisation, atom motion
/// and loss during the exposure, hot pixels and pixel-to-pixel variations,
/// stray-light structure.
///
/// Defaults describe ⁸⁷Rb imaged at 780 nm through an NA 0.5 objective onto
/// a qCMOS camera (4.6 µm pixels, 0.3 e⁻ read noise): ≈ 370 photoelectrons
/// per atom in a 20 ms exposure, ≈ 0.3 µm pixels.
///
/// ```
/// use atomdance_scene::{CcdParams, DrawMode, Scene};
///
/// // A Cs experiment imaged at 852 nm on an EMCCD, slightly out of focus.
/// let params = CcdParams {
///     wavelength: 0.852,
///     numerical_aperture: 0.55,
///     magnification: 40.0,
///     focus_z: 1.0, // focal plane 1 µm above the atoms
///     ..CcdParams::emccd()
/// };
/// assert!((params.pixel_size() - 0.4).abs() < 1e-6);
///
/// let mut scene = Scene::new();
/// scene.set_draw_mode(DrawMode::Ccd(params));
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CcdParams {
    // Optics
    /// Emission wavelength in world units (µm). Default `0.780` (Rb D2).
    pub wavelength: f32,
    /// Numerical aperture of the imaging objective. Sets both the collected
    /// fraction of light and the diffraction-limited spot size. Default `0.5`.
    pub numerical_aperture: f32,
    /// Magnification from the atom plane to the sensor. Default `15`.
    pub magnification: f32,
    /// Transmission of the imaging path between objective and sensor
    /// (filters, mirrors, lenses), `0..=1`. Default `0.5`.
    pub transmission: f32,
    /// Point spread function model. Default [`Psf::Diffraction`].
    pub psf: Psf,
    /// Wavefront aberrations as Zernike coefficients in waves RMS, Noll
    /// indices 4–11: defocus, oblique astigmatism, vertical astigmatism,
    /// vertical coma, horizontal coma, vertical trefoil, oblique trefoil,
    /// primary spherical. Used by [`Psf::Diffraction`]. Default all zero.
    pub aberrations: [f32; 8],
    /// Height (world z) of the focal plane. An atom at height `z` is imaged
    /// with defocus `z − focus_z`. Used by [`Psf::Diffraction`]. Default `0`.
    pub focus_z: f32,

    // Emission
    /// Photons scattered per atom per second during the exposure.
    /// Default `1e6` (well below the ≈ 2·10⁷ s⁻¹ saturated rate of Rb).
    pub scattering_rate: f32,
    /// Exposure time in seconds. Default `0.02`.
    pub exposure: f32,

    // Sensor
    /// Sensor technology. Default [`Sensor::Cmos`].
    pub sensor: Sensor,
    /// Physical pixel pitch on the sensor in µm. Default `4.6`.
    pub pixel_pitch: f32,
    /// Fraction of photons converted to photoelectrons at
    /// [`wavelength`](Self::wavelength), `0..=1`. Default `0.55`.
    pub quantum_efficiency: f32,
    /// Read noise σ in e⁻ RMS. For [`Sensor::Emccd`] this is the output
    /// amplifier's noise before dividing by the gain (typically tens of
    /// e⁻). Default `0.3`.
    pub read_noise: f32,
    /// Mean background photoelectrons per pixel per exposure: stray light,
    /// dark current and, for EMCCDs, clock-induced charge. Default `1.0`.
    pub background_level: f32,
    /// Saturation level in e⁻ per pixel (input-referred for EMCCDs).
    /// Default `7000`.
    pub well_depth: f32,

    // Display
    /// Counts (e⁻ per pixel) shown at full intensity. `0.0` picks a value
    /// from the expected peak of an in-focus atom plus four noise σ.
    /// Default `0.0` (auto).
    pub white_level: f32,
    /// Noise seed. `0` draws new noise every frame (a live camera); any
    /// other value freezes it, for reproducible screenshots and tests.
    /// Default `0`.
    pub seed: u32,
    /// Display background. Default [`CcdBackground::Black`].
    pub background: CcdBackground,
    /// Display colour channel of the signal. Default [`CcdForeground::Green`].
    pub foreground: CcdForeground,
    /// Draw traps and tweezers as low-alpha schematic outlines on top of the
    /// camera image. Default `false`.
    pub show_traps: bool,
    /// Invert the displayed colours (`rgb → 1 − rgb`) as the last display
    /// step. A black-background frame becomes its negative: with the green
    /// foreground, magenta atoms on a white field. Default `false`.
    pub invert_colors: bool,
}

impl Default for CcdParams {
    fn default() -> Self {
        Self {
            wavelength: 0.780,
            numerical_aperture: 0.5,
            magnification: 15.0,
            transmission: 0.5,
            psf: Psf::Diffraction,
            aberrations: [0.0; 8],
            focus_z: 0.0,
            scattering_rate: 1.0e6,
            exposure: 0.02,
            sensor: Sensor::Cmos,
            pixel_pitch: 4.6,
            quantum_efficiency: 0.55,
            read_noise: 0.3,
            background_level: 1.0,
            well_depth: 7000.0,
            white_level: 0.0,
            seed: 0,
            background: CcdBackground::Black,
            foreground: CcdForeground::Green,
            show_traps: false,
            invert_colors: false,
        }
    }
}

impl CcdParams {
    /// EMCCD camera in the style of an Andor iXon Ultra 897 (16 µm pixels,
    /// gain 300, 50 e⁻ output read noise) behind 40× magnification
    /// (0.4 µm pixels), with the default Rb optics and emission.
    pub fn emccd() -> Self {
        Self {
            magnification: 40.0,
            sensor: Sensor::Emccd { em_gain: 300.0 },
            pixel_pitch: 16.0,
            quantum_efficiency: 0.6,
            read_noise: 50.0,
            background_level: 2.0,
            well_depth: 2500.0,
            ..Self::default()
        }
    }

    /// Pixel size in the atom plane: [`pixel_pitch`](Self::pixel_pitch) ÷
    /// [`magnification`](Self::magnification), in world units.
    pub fn pixel_size(&self) -> f32 {
        self.pixel_pitch / self.magnification
    }

    /// Fraction of isotropically emitted photons that enter the objective:
    /// the solid angle of its acceptance cone, `(1 − √(1 − NA²)) / 2`.
    pub fn collection_efficiency(&self) -> f32 {
        let na = self.numerical_aperture.clamp(0.0, 1.0);
        (1.0 - (1.0 - na * na).sqrt()) / 2.0
    }

    /// Mean detected photoelectrons per atom per exposure: scattered photons
    /// × collection efficiency × transmission × quantum efficiency.
    pub fn photoelectrons_per_atom(&self) -> f32 {
        self.scattering_rate
            * self.exposure
            * self.collection_efficiency()
            * self.transmission
            * self.quantum_efficiency
    }

    /// Standard deviation of the in-focus spot: the Gaussian's `sigma`, or
    /// for diffraction the best Gaussian fit to the Airy pattern,
    /// `0.21 · λ / NA`.
    pub fn psf_sigma(&self) -> f32 {
        match self.psf {
            Psf::Gaussian { sigma } => sigma,
            Psf::Diffraction => 0.21 * self.wavelength / self.numerical_aperture,
        }
    }

    /// Read noise referred to the sensor input, in e⁻: the read noise
    /// divided by the EM gain for an EMCCD.
    pub fn effective_read_noise(&self) -> f32 {
        match self.sensor {
            Sensor::Cmos => self.read_noise,
            Sensor::Emccd { em_gain } => self.read_noise / em_gain,
        }
    }

    /// Return a copy with every numeric field clamped to a physically valid
    /// range, so the image formation never divides by zero or samples a
    /// negative mean.
    pub fn sanitized(&self) -> Self {
        let psf = match self.psf {
            Psf::Gaussian { sigma } => Psf::Gaussian { sigma: sigma.max(1e-4) },
            Psf::Diffraction => Psf::Diffraction,
        };
        let sensor = match self.sensor {
            Sensor::Cmos => Sensor::Cmos,
            Sensor::Emccd { em_gain } => Sensor::Emccd { em_gain: em_gain.max(1.0) },
        };
        let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
        Self {
            wavelength: self.wavelength.max(1e-3),
            numerical_aperture: self.numerical_aperture.clamp(1e-3, 0.99),
            magnification: self.magnification.max(1e-3),
            transmission: self.transmission.clamp(0.0, 1.0),
            psf,
            aberrations: self.aberrations.map(finite),
            focus_z: finite(self.focus_z),
            scattering_rate: self.scattering_rate.max(0.0),
            exposure: self.exposure.max(0.0),
            sensor,
            pixel_pitch: self.pixel_pitch.max(1e-3),
            quantum_efficiency: self.quantum_efficiency.clamp(0.0, 1.0),
            read_noise: self.read_noise.max(0.0),
            background_level: self.background_level.max(0.0),
            well_depth: self.well_depth.max(1.0),
            // Anything not positive means "auto".
            white_level: if self.white_level > 0.0 { self.white_level } else { 0.0 },
            ..*self
        }
    }
}

pub use crate::generated_enums::{CcdBackground, CcdForeground};

impl CcdForeground {
    /// RGB mask for this foreground channel.
    pub fn rgb_mask(&self) -> [f32; 3] {
        match self {
            Self::Red     => [1.0, 0.0, 0.0],
            Self::Green   => [0.0, 1.0, 0.0],
            Self::Blue    => [0.0, 0.0, 1.0],
            Self::Yellow  => [1.0, 1.0, 0.0],
            Self::Cyan    => [0.0, 1.0, 1.0],
            Self::Magenta => [1.0, 0.0, 1.0],
            Self::Black   => [1.0, 1.0, 1.0],
            Self::White   => [1.0, 1.0, 1.0],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_photon_budget_matches_hand_calculation() {
        let p = CcdParams::default();
        // NA 0.5 → (1 − cos 30°)/2 = 0.0670
        assert!((p.collection_efficiency() - 0.066_987).abs() < 1e-5);
        // 1e6 s⁻¹ · 20 ms · 0.067 · 0.5 · 0.55
        assert!((p.photoelectrons_per_atom() - 368.4).abs() < 0.5);
        assert!((p.pixel_size() - 4.6 / 15.0).abs() < 1e-6);
    }

    #[test]
    fn diffraction_sigma_uses_airy_fit() {
        let p = CcdParams::default();
        assert!((p.psf_sigma() - 0.21 * 0.78 / 0.5).abs() < 1e-6);
        let g = CcdParams { psf: Psf::Gaussian { sigma: 0.7 }, ..p };
        assert_eq!(g.psf_sigma(), 0.7);
    }

    #[test]
    fn emccd_read_noise_is_divided_by_gain() {
        let p = CcdParams::emccd();
        assert!((p.effective_read_noise() - 50.0 / 300.0).abs() < 1e-6);
        assert_eq!(CcdParams::default().effective_read_noise(), 0.3);
    }

    #[test]
    fn sanitized_clamps_out_of_range_values() {
        let raw = CcdParams {
            numerical_aperture: 1.5,
            transmission: 2.0,
            quantum_efficiency: -1.0,
            read_noise: -1.0,
            background_level: -5.0,
            well_depth: 0.0,
            white_level: -10.0,
            magnification: 0.0,
            sensor: Sensor::Emccd { em_gain: 0.0 },
            psf: Psf::Gaussian { sigma: 0.0 },
            aberrations: [f32::NAN; 8],
            ..Default::default()
        };
        let s = raw.sanitized();
        assert!(s.numerical_aperture < 1.0);
        assert_eq!(s.transmission, 1.0);
        assert_eq!(s.quantum_efficiency, 0.0);
        assert_eq!(s.read_noise, 0.0);
        assert_eq!(s.background_level, 0.0);
        assert!(s.well_depth >= 1.0);
        assert_eq!(s.white_level, 0.0);
        assert!(s.magnification > 0.0);
        assert_eq!(s.sensor, Sensor::Emccd { em_gain: 1.0 });
        assert!(matches!(s.psf, Psf::Gaussian { sigma } if sigma > 0.0));
        assert_eq!(s.aberrations, [0.0; 8]);
    }

    #[test]
    fn sanitized_preserves_valid_values() {
        let p = CcdParams::emccd();
        assert_eq!(p.sanitized(), p);
    }
}
