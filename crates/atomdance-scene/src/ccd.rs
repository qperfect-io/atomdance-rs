// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Image formation for the fluorescence camera ([`DrawMode::Ccd`](crate::DrawMode::Ccd)).
//!
//! [`CcdImager`] turns a list of [`Emitter`]s into a [`CcdFrame`] of
//! photoelectron counts on a window of the sensor, following the model
//! described on [`CcdParams`]. It is pure CPU code with no rendering, so it
//! can also produce frames for analysis — expected counts with
//! [`CcdImager::mean_counts`], one noisy exposure with [`CcdImager::expose`].
//!
//! ```
//! use atomdance_scene::ccd::{CcdImager, Emitter, SensorWindow};
//! use atomdance_scene::CcdParams;
//! use glam::{Vec2, Vec3};
//!
//! let params = CcdParams { seed: 7, ..CcdParams::default() };
//! let mut imager = CcdImager::new(&params);
//!
//! // Two atoms 4 µm apart, imaged on the sensor pixels covering a 12 µm box.
//! let atoms = [
//!     Emitter { position: Vec3::new(-2.0, 0.0, 0.0), brightness: 1.0 },
//!     Emitter { position: Vec3::new(2.0, 0.0, 0.0), brightness: 1.0 },
//! ];
//! let window = SensorWindow::covering(&params, Vec2::splat(-6.0), Vec2::splat(6.0), 0.0, 1 << 20);
//! let frame = imager.expose(&atoms, &window, 7);
//!
//! // Summing the frame recovers the detected light plus the background.
//! let total: f32 = frame.counts.iter().sum();
//! let expected = 2.0 * params.photoelectrons_per_atom()
//!     + params.background_level * frame.counts.len() as f32;
//! assert!((total - expected).abs() < 0.1 * expected);
//! ```

use std::collections::HashMap;
use std::f64::consts::PI;
use std::sync::Arc;

use glam::{Vec2, Vec3};
use rand_distr::{Distribution, Gamma, Poisson, StandardNormal};
use rand_xoshiro::SplitMix64;
use rand_xoshiro::rand_core::SeedableRng;

use crate::draw_mode::{CcdBackground, CcdParams, Psf, Sensor};

/// A point light source on the camera: an atom's position and its relative
/// brightness (`1.0` = the full [`CcdParams::photoelectrons_per_atom`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Emitter {
    /// World position. `z` sets the defocus relative to [`CcdParams::focus_z`].
    pub position: Vec3,
    /// Relative brightness, `0..=1` for a dimmed or fading atom.
    pub brightness: f32,
}

/// A rectangle of the sensor grid, possibly binned.
///
/// The grid is anchored to the world origin: pixel `(i, j)` of the window
/// covers world `x ∈ [(x0 + i)·s, (x0 + i + 1)·s)` and likewise in `y`,
/// where `s = binning · CcdParams::pixel_size()`. Because the anchor is
/// fixed, the same sensor pixel keeps its position and its noise as the
/// window moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SensorWindow {
    /// Index of the first column, in binned pixels.
    pub x0: i64,
    /// Index of the first row (lowest `y`), in binned pixels.
    pub y0: i64,
    /// Number of columns.
    pub width: u32,
    /// Number of rows.
    pub height: u32,
    /// Sensor pixels per window pixel along each axis (`1` = unbinned).
    pub binning: u32,
}

impl SensorWindow {
    /// Smallest window covering the world rectangle `min..max`.
    ///
    /// Pixels are binned until a window pixel is at least `min_pixel` world
    /// units wide (pass the size of one screen pixel to avoid drawing more
    /// sensor pixels than the screen can show) and the window holds at most
    /// `max_pixels` pixels.
    pub fn covering(params: &CcdParams, min: Vec2, max: Vec2, min_pixel: f32, max_pixels: u64) -> Self {
        let p = params.sanitized().pixel_size();
        let mut binning = ((min_pixel / p).ceil().max(1.0) as u32).max(1);
        loop {
            let s = p * binning as f32;
            let x0 = (min.x / s).floor() as i64;
            let y0 = (min.y / s).floor() as i64;
            let width = ((max.x / s).ceil() as i64 - x0).max(1) as u64;
            let height = ((max.y / s).ceil() as i64 - y0).max(1) as u64;
            if width * height <= max_pixels.max(1) || binning >= 1 << 16 {
                return Self { x0, y0, width: width as u32, height: height as u32, binning };
            }
            binning *= 2;
        }
    }

    /// Side of one window pixel in world units.
    pub fn pixel_size(&self, params: &CcdParams) -> f32 {
        params.sanitized().pixel_size() * self.binning as f32
    }

    /// World position of the window's lower-left corner.
    pub fn origin(&self, params: &CcdParams) -> Vec2 {
        let s = self.pixel_size(params);
        Vec2::new(self.x0 as f32 * s, self.y0 as f32 * s)
    }
}

/// Photoelectron counts on a [`SensorWindow`].
#[derive(Debug, Clone, PartialEq)]
pub struct CcdFrame {
    /// The window these counts cover.
    pub window: SensorWindow,
    /// World position of the lower-left corner.
    pub origin: Vec2,
    /// Side of one pixel in world units (binning included).
    pub pixel_size: f32,
    /// Counts in e⁻ per sensor pixel, row-major with row 0 at the lowest
    /// `y`. A binned pixel holds the average over its sensor pixels.
    pub counts: Vec<f32>,
}

impl CcdFrame {
    /// Count at window pixel `(i, j)`.
    pub fn at(&self, i: u32, j: u32) -> f32 {
        self.counts[(j * self.window.width + i) as usize]
    }

    /// Map the counts to display colours: `counts ÷ white_level`, clamped
    /// to `0..=1`, linearly to 8-bit RGBA. Rows are emitted top (highest
    /// `y`) first, the usual image order.
    pub fn to_rgba8(&self, params: &CcdParams, white_level: f32) -> Vec<u8> {
        let (w, h) = (self.window.width as usize, self.window.height as usize);
        let white = white_level.max(1e-6);
        let mut out = Vec::with_capacity(w * h * 4);
        for j in (0..h).rev() {
            for &c in &self.counts[j * w..(j + 1) * w] {
                let rgb = display_color(params, c / white);
                out.extend(rgb.map(|v| (v * 255.0).round() as u8));
                out.push(255);
            }
        }
        out
    }
}

/// Display colour of the normalised count `v` (`0` = black level, `1` =
/// white level) under the display settings of `params`.
pub fn display_color(params: &CcdParams, v: f32) -> [f32; 3] {
    let v = v.clamp(0.0, 1.0);
    let mask = params.foreground.rgb_mask();
    let rgb = match params.background {
        CcdBackground::Black => mask.map(|m| m * v),
        // Signal desaturates a white field towards the foreground hue.
        CcdBackground::White => mask.map(|m| 1.0 - (1.0 - m) * v),
    };
    if params.invert_colors { rgb.map(|c| 1.0 - c) } else { rgb }
}

/// Computes camera frames for one set of [`CcdParams`].
///
/// PSF kernels are computed on demand per defocus and cached; the cache is
/// dropped whenever the optics change.
#[derive(Debug, Clone)]
pub struct CcdImager {
    params: CcdParams,
    kernels: HashMap<i32, Arc<Kernel>>,
}

impl CcdImager {
    /// Imager for `params` (sanitized).
    pub fn new(params: &CcdParams) -> Self {
        Self { params: params.sanitized(), kernels: HashMap::new() }
    }

    /// The sanitized parameters in use.
    pub fn params(&self) -> &CcdParams {
        &self.params
    }

    /// Switch to new parameters, keeping cached kernels if the optics did
    /// not change.
    pub fn set_params(&mut self, params: &CcdParams) {
        let p = params.sanitized();
        let optics = |q: &CcdParams| (q.wavelength, q.numerical_aperture, q.psf, q.aberrations);
        if optics(&p) != optics(&self.params) {
            self.kernels.clear();
        }
        self.params = p;
    }

    /// Expected counts (no noise) on `window`: atom light plus background.
    pub fn mean_counts(&mut self, emitters: &[Emitter], window: &SensorWindow) -> CcdFrame {
        let mut frame = self.signal(emitters, window);
        let b2 = (window.binning as f32).powi(2);
        let bg = self.params.background_level * b2;
        for c in &mut frame.counts {
            *c = (*c + bg) / b2;
        }
        frame
    }

    /// One exposure on `window`: the expected counts sampled through the
    /// shot noise and the sensor. `frame_seed` selects the noise
    /// realisation; equal seeds give identical frames, and every sensor
    /// pixel draws its noise from its own position and the seed only, so a
    /// pixel shared by two windows reads the same value in both.
    pub fn expose(&mut self, emitters: &[Emitter], window: &SensorWindow, frame_seed: u64) -> CcdFrame {
        let mut frame = self.signal(emitters, window);
        let p = &self.params;
        let b = window.binning as f64;
        let b2 = b * b;
        // A binned pixel sums b² sensor pixels: their Poisson means add, the
        // EMCCD gain stays Gamma (shapes add), and the read noise adds in
        // quadrature. Sampling the sum directly is exact.
        let bg = p.background_level as f64 * b2;
        let read = p.effective_read_noise() as f64 * b;
        let full_well = p.well_depth as f64 * b2;
        let w = window.width as i64;
        for (idx, c) in frame.counts.iter_mut().enumerate() {
            let gx = window.x0 + idx as i64 % w;
            let gy = window.y0 + idx as i64 / w;
            let mut rng = pixel_rng(frame_seed, gx, gy, window.binning);
            // `new` rejects a zero mean or shape, which samples as 0.
            let n = Poisson::new(*c as f64 + bg).map_or(0.0, |d| d.sample(&mut rng));
            let electrons = match p.sensor {
                Sensor::Cmos => n,
                // Gamma(n, g) / g, referred back to the input.
                Sensor::Emccd { .. } => Gamma::new(n, 1.0).map_or(0.0, |d| d.sample(&mut rng)),
            };
            let noise: f64 = StandardNormal.sample(&mut rng);
            let value = electrons + read * noise;
            *c = (value.min(full_well) / b2) as f32;
        }
        frame
    }

    /// Display white level: the explicit [`CcdParams::white_level`], or the
    /// expected peak pixel of an in-focus atom centred on a pixel plus four
    /// noise σ, capped at the well depth.
    pub fn white_level(&mut self) -> f32 {
        let p = self.params;
        if p.white_level > 0.0 {
            return p.white_level;
        }
        let kernel = self.kernel(0.0);
        let h = p.pixel_size() / 2.0;
        let fraction = kernel.integral(-h, -h, h, h) as f32;
        let peak = p.photoelectrons_per_atom() * fraction + p.background_level;
        let excess = if matches!(p.sensor, Sensor::Emccd { .. }) { 2.0 } else { 1.0 };
        let sigma = (excess * peak + p.effective_read_noise().powi(2)).sqrt();
        (peak + 4.0 * sigma).min(p.well_depth).max(1.0)
    }

    /// Mean atom photoelectrons per window pixel (summed over binning), no
    /// background.
    fn signal(&mut self, emitters: &[Emitter], window: &SensorWindow) -> CcdFrame {
        let s = window.pixel_size(&self.params);
        let origin = window.origin(&self.params);
        let (w, h) = (window.width as usize, window.height as usize);
        let mut counts = vec![0.0f32; w * h];
        let per_atom = self.params.photoelectrons_per_atom() as f64;
        let mut corners: Vec<f64> = Vec::new();
        for e in emitters {
            let amp = per_atom * e.brightness.max(0.0) as f64;
            if amp <= 0.0 {
                continue;
            }
            let kernel = self.kernel(e.position.z - self.params.focus_z);
            let (ax, ay) = (e.position.x, e.position.y);
            let r = kernel.radius;
            let span = |a: f32, o: f32, n: usize| {
                let lo = ((a - r - o) / s).floor().clamp(0.0, n as f32) as usize;
                let hi = ((a + r - o) / s).ceil().clamp(0.0, n as f32) as usize;
                (lo, hi)
            };
            let (i_lo, i_hi) = span(ax, origin.x, w);
            let (j_lo, j_hi) = span(ay, origin.y, h);
            if i_lo >= i_hi || j_lo >= j_hi {
                continue;
            }
            // Cumulative PSF at every pixel corner the atom reaches; each
            // pixel's share is then four corner lookups.
            let cw = i_hi - i_lo + 1;
            corners.clear();
            for j in j_lo..=j_hi {
                let y = origin.y + j as f32 * s - ay;
                for i in i_lo..=i_hi {
                    corners.push(kernel.cumulative(origin.x + i as f32 * s - ax, y));
                }
            }
            for j in 0..(j_hi - j_lo) {
                for i in 0..(i_hi - i_lo) {
                    let c = |di: usize, dj: usize| corners[(j + dj) * cw + i + di];
                    let share = c(1, 1) - c(0, 1) - c(1, 0) + c(0, 0);
                    counts[(j_lo + j) * w + i_lo + i] += (amp * share) as f32;
                }
            }
        }
        CcdFrame { window: *window, origin, pixel_size: s, counts }
    }

    fn kernel(&mut self, defocus: f32) -> Arc<Kernel> {
        let p = &self.params;
        // Defocus is quantised to 1/40 of the depth of field λ/NA²; finer
        // steps are invisible.
        let (key, dz) = match p.psf {
            Psf::Gaussian { .. } => (0, 0.0),
            Psf::Diffraction => {
                let step = 0.025 * p.wavelength / p.numerical_aperture.powi(2);
                let key = (defocus / step).round().clamp(-1e6, 1e6) as i32;
                (key, key as f32 * step)
            }
        };
        if self.kernels.len() > 64 {
            self.kernels.clear();
        }
        let params = *p;
        self.kernels.entry(key).or_insert_with(|| Arc::new(Kernel::new(&params, dz))).clone()
    }
}

/// `C = A · B` for row-major complex matrices stored as `[re, im]`: `A` is
/// `rows × inner`, `B` is `inner × cols` (each read through its `(row, col)`
/// strides), `C` is `rows × cols` and contiguous.
#[allow(clippy::too_many_arguments)]
fn complex_gemm(
    rows: usize,
    inner: usize,
    cols: usize,
    a: &[[f64; 2]],
    (rsa, csa): (usize, usize),
    b: &[[f64; 2]],
    (rsb, csb): (usize, usize),
    c: &mut [[f64; 2]],
) {
    let last = |r: usize, c: usize, rs: usize, cs: usize| (r - 1) * rs + (c - 1) * cs;
    if rows == 0 || inner == 0 || cols == 0 {
        return;
    }
    assert!(last(rows, inner, rsa, csa) < a.len());
    assert!(last(inner, cols, rsb, csb) < b.len());
    assert!(rows * cols <= c.len());
    use matrixmultiply::CGemmOption::Standard;
    // SAFETY: the asserts keep every strided read inside `a` and `b`, and
    // `c` is a distinct, contiguous `rows × cols` buffer, so no two output
    // elements alias.
    unsafe {
        matrixmultiply::zgemm(
            Standard, Standard, rows, inner, cols, [1.0, 0.0],
            a.as_ptr(), rsa as isize, csa as isize,
            b.as_ptr(), rsb as isize, csb as isize,
            [0.0, 0.0],
            c.as_mut_ptr(), cols as isize, 1,
        );
    }
}

/// A PSF sampled on a fine square grid, stored as its summed-area table so
/// the integral over any rectangle is four lookups.
#[derive(Debug)]
struct Kernel {
    /// Grid spacing (world units).
    h: f32,
    /// Cells per side, `2n + 1`, centred on the emitter.
    cells: usize,
    /// Summed-area table on the `(cells + 1)²` cell corners.
    sat: Vec<f64>,
    /// Beyond this distance the kernel is zero.
    radius: f32,
}

impl Kernel {
    fn new(p: &CcdParams, defocus: f32) -> Self {
        match p.psf {
            Psf::Gaussian { sigma } => {
                let h = sigma / 3.0;
                let n = 15;
                let s2 = (sigma as f64).powi(2);
                let density = Self::grid(n, h, |x, y| (-(x * x + y * y) / (2.0 * s2)).exp() / (2.0 * PI * s2));
                Self::from_density(density, n, h)
            }
            Psf::Diffraction => Self::diffraction(p, defocus),
        }
    }

    fn grid(n: usize, h: f32, f: impl Fn(f64, f64) -> f64) -> Vec<f64> {
        let cells = 2 * n + 1;
        let mut d = Vec::with_capacity(cells * cells);
        for iy in 0..cells {
            for ix in 0..cells {
                let x = (ix as f64 - n as f64) * h as f64;
                let y = (iy as f64 - n as f64) * h as f64;
                d.push(f(x, y));
            }
        }
        d
    }

    /// Scalar Fourier optics: the image of a point source is
    /// `|FT{P(ρ) e^{iΦ(ρ)}}|²`, with `P` the circular pupil of radius NA/λ
    /// and `Φ` the aberration plus defocus phase. The transform is a direct
    /// (matrix) Fourier transform onto the kernel grid, separable in x and y.
    fn diffraction(p: &CcdParams, defocus: f32) -> Self {
        let lam = p.wavelength as f64;
        let na = p.numerical_aperture as f64;
        let dz = defocus as f64;
        let ab_sum: f64 = p.aberrations.iter().map(|c| c.abs() as f64).sum();
        // Geometric blur of a defocused point plus room for aberrations, on
        // top of 4 λ/NA, which holds ≈ 97.5 % of an Airy pattern.
        let blur = dz.abs() * na / (1.0 - na * na).sqrt();
        let radius = 4.0 * lam / na + blur + 2.0 * ab_sum * lam / na;
        let mut h = lam / (10.0 * na);
        let mut n = (radius / h).ceil() as usize;
        if n > 300 {
            n = 300;
            h = radius / n as f64;
        }
        let cells = 2 * n + 1;

        // Pupil samples: enough to resolve the phase (8 per wave) and to
        // push the transform's periodic replicas past the kernel radius.
        let defocus_waves = dz.abs() / lam * (1.0 - (1.0 - na * na).sqrt());
        let waves = defocus_waves + 3.0 * ab_sum;
        let m = (64.0f64)
            .max((5.0 * radius * na / lam).ceil())
            .max((8.0 * waves).ceil() + 32.0)
            .min(512.0) as usize;
        let dr = 2.0 / m as f64;
        let rho = |u: usize| -1.0 + (u as f64 + 0.5) * dr;

        let c = p.aberrations.map(|v| v as f64);
        let (s3, s5, s6, s8) = (3f64.sqrt(), 5f64.sqrt(), 6f64.sqrt(), 8f64.sqrt());
        let mut pupil = vec![[0.0; 2]; m * m];
        let mut energy = 0.0;
        for v in 0..m {
            for u in 0..m {
                let (px, py) = (rho(u), rho(v));
                let r2 = px * px + py * py;
                if r2 > 1.0 {
                    continue;
                }
                let r = r2.sqrt();
                let t = py.atan2(px);
                // Zernike polynomials, Noll 4–11, normalised to unit RMS.
                let zern = c[0] * s3 * (2.0 * r2 - 1.0)
                    + c[1] * s6 * r2 * (2.0 * t).sin()
                    + c[2] * s6 * r2 * (2.0 * t).cos()
                    + c[3] * s8 * (3.0 * r2 * r - 2.0 * r) * t.sin()
                    + c[4] * s8 * (3.0 * r2 * r - 2.0 * r) * t.cos()
                    + c[5] * s8 * r2 * r * (3.0 * t).sin()
                    + c[6] * s8 * r2 * r * (3.0 * t).cos()
                    + c[7] * s5 * (6.0 * r2 * r2 - 6.0 * r2 + 1.0);
                // Exact (non-paraxial) defocus: a point dz from focus adds
                // the path dz·cos θ, with sin θ = NA·ρ.
                let phase = 2.0 * PI * (zern + dz / lam * (1.0 - na * na * r2).sqrt());
                pupil[v * m + u] = [phase.cos(), phase.sin()];
                energy += 1.0;
            }
        }
        energy *= dr * dr;

        // ex[k][u] = e^{iκρ_u x_k} for every grid position and pupil coordinate.
        let kappa = 2.0 * PI * na / lam;
        let mut ex = vec![[0.0; 2]; cells * m];
        for k in 0..cells {
            let x = (k as f64 - n as f64) * h;
            for u in 0..m {
                let a = kappa * rho(u) * x;
                ex[k * m + u] = [a.cos(), a.sin()];
            }
        }
        // T[v][k] = Σ_u pupil[v][u] · ex[k][u]   (T = pupil · exᵀ)
        let mut t = vec![[0.0; 2]; m * cells];
        complex_gemm(m, m, cells, &pupil, (m, 1), &ex, (1, m), &mut t);
        // E[l][k] = Σ_v ex[l][v] · T[v][k]   (E = ex · T)
        let mut e = vec![[0.0; 2]; cells * cells];
        complex_gemm(cells, m, cells, &ex, (m, 1), &t, (cells, 1), &mut e);
        // Intensity, normalised so the full (untruncated) PSF integrates to 1
        // (Parseval).
        let norm = (dr * dr).powi(2) / ((lam / na).powi(2) * energy);
        let density = e.iter().map(|[re, im]| (re * re + im * im) * norm).collect();
        Self::from_density(density, n, h as f32)
    }

    fn from_density(density: Vec<f64>, n: usize, h: f32) -> Self {
        let cells = 2 * n + 1;
        let stride = cells + 1;
        let area = (h as f64).powi(2);
        let mut sat = vec![0.0; stride * stride];
        for j in 0..cells {
            let mut row = 0.0;
            for i in 0..cells {
                row += density[j * cells + i] * area;
                sat[(j + 1) * stride + i + 1] = sat[j * stride + i + 1] + row;
            }
        }
        Self { h, cells, sat, radius: (n as f32 + 0.5) * h }
    }

    /// Integral of the PSF over `(-∞, x] × (-∞, y]`, treating each grid
    /// cell as uniform (bilinear in the summed-area table).
    fn cumulative(&self, x: f32, y: f32) -> f64 {
        let half = self.cells as f32 / 2.0;
        let idx = |v: f32| {
            let u = (v / self.h + half).clamp(0.0, self.cells as f32);
            let i = (u.floor() as usize).min(self.cells - 1);
            (i, (u - i as f32) as f64)
        };
        let (i, fx) = idx(x);
        let (j, fy) = idx(y);
        let stride = self.cells + 1;
        let s = |a: usize, b: usize| self.sat[b * stride + a];
        let bottom = s(i, j) * (1.0 - fx) + s(i + 1, j) * fx;
        let top = s(i, j + 1) * (1.0 - fx) + s(i + 1, j + 1) * fx;
        bottom * (1.0 - fy) + top * fy
    }

    fn integral(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> f64 {
        self.cumulative(x1, y1) - self.cumulative(x0, y1) - self.cumulative(x1, y0) + self.cumulative(x0, y0)
    }
}

/// The noise stream of one sensor pixel, seeded from its position and the
/// frame seed only.
fn pixel_rng(seed: u64, x: i64, y: i64, binning: u32) -> SplitMix64 {
    SplitMix64::seed_from_u64(
        seed.wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ (x as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
            ^ (y as u64).wrapping_mul(0x1656_67B1_9E37_79F9)
            ^ (binning as u64).wrapping_mul(0x27D4_EB2F_1656_67C5),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atom(x: f32, y: f32, z: f32) -> Emitter {
        Emitter { position: Vec3::new(x, y, z), brightness: 1.0 }
    }

    fn window(p: &CcdParams, half: f32) -> SensorWindow {
        SensorWindow::covering(p, Vec2::splat(-half), Vec2::splat(half), 0.0, 1 << 22)
    }

    fn quiet() -> CcdParams {
        CcdParams { background_level: 0.0, ..CcdParams::default() }
    }

    #[test]
    fn airy_peak_and_first_zero_match_theory() {
        let p = CcdParams::default();
        let k = Kernel::new(&p, 0.0);
        let (lam, na) = (p.wavelength, p.numerical_aperture);
        let e = 0.002;
        let density = |x: f32| (k.integral(x - e, -e, x + e, e) / (4.0 * e as f64 * e as f64)) as f32;
        // Peak of a unit-energy Airy pattern: π NA² / λ².
        let peak = std::f32::consts::PI * na * na / (lam * lam);
        assert!((density(0.0) / peak - 1.0).abs() < 0.03, "{} vs {peak}", density(0.0));
        // First dark ring at 0.61 λ/NA.
        assert!(density(0.61 * lam / na) < 0.01 * peak);
        // 4 λ/NA holds ≈ 97.5 % of the energy.
        let total = k.integral(-1e3, -1e3, 1e3, 1e3);
        assert!((0.96..0.985).contains(&total), "{total}");
    }

    #[test]
    fn gaussian_kernel_holds_all_energy() {
        let p = CcdParams { psf: Psf::Gaussian { sigma: 0.4 }, ..CcdParams::default() };
        let total = Kernel::new(&p, 0.0).integral(-10.0, -10.0, 10.0, 10.0);
        assert!((total - 1.0).abs() < 1e-3, "{total}");
    }

    #[test]
    fn mean_image_conserves_photons() {
        let p = CcdParams { background_level: 2.0, ..CcdParams::default() };
        let mut im = CcdImager::new(&p);
        let w = window(&p, 8.0);
        let frame = im.mean_counts(&[atom(0.13, -0.07, 0.0)], &w);
        let total: f32 = frame.counts.iter().sum();
        let bg = 2.0 * frame.counts.len() as f32;
        let atom_light = total - bg;
        let ratio = atom_light / p.photoelectrons_per_atom();
        assert!((0.96..0.985).contains(&ratio), "{ratio}");
    }

    #[test]
    fn centroid_follows_sub_pixel_motion() {
        let p = quiet();
        let mut im = CcdImager::new(&p);
        let w = window(&p, 10.0);
        let centroid = |im: &mut CcdImager, x: f32| {
            let f = im.mean_counts(&[atom(x, 0.0, 0.0)], &w);
            let (mut sx, mut s) = (0.0, 0.0);
            for j in 0..w.height {
                for i in 0..w.width {
                    let c = f.at(i, j);
                    sx += c * (f.origin.x + (i as f32 + 0.5) * f.pixel_size);
                    s += c;
                }
            }
            sx / s
        };
        let px = p.pixel_size();
        for step in [0.1, 0.25, 0.5] {
            let dx = centroid(&mut im, step * px) - centroid(&mut im, 0.0);
            assert!((dx / (step * px) - 1.0).abs() < 0.02, "step {step}: moved {dx}");
        }
    }

    #[test]
    fn defocus_spreads_the_spot() {
        let p = quiet();
        let mut im = CcdImager::new(&p);
        let w = window(&p, 6.0);
        let peak = |im: &mut CcdImager, z: f32| {
            im.mean_counts(&[atom(0.0, 0.0, z)], &w).counts.iter().cloned().fold(0.0, f32::max)
        };
        let focused = peak(&mut im, 0.0);
        let near = peak(&mut im, 1.5);
        let far = peak(&mut im, 4.0);
        assert!(focused > near && near > far, "{focused} {near} {far}");
        // Without aberrations defocus is symmetric about the focal plane.
        let below = peak(&mut im, -1.5);
        assert!((below / near - 1.0).abs() < 0.02);
        // Moving the focal plane is equivalent to moving the atom.
        im.set_params(&CcdParams { focus_z: 1.5, ..p });
        assert!((peak(&mut im, 3.0) / near - 1.0).abs() < 1e-3);
    }

    #[test]
    fn astigmatism_elongates_the_spot() {
        let p = CcdParams { aberrations: [0.0, 0.0, 0.25, 0.0, 0.0, 0.0, 0.0, 0.0], ..quiet() };
        let mut im = CcdImager::new(&p);
        let w = window(&p, 8.0);
        let moments = |im: &mut CcdImager, z: f32| {
            let f = im.mean_counts(&[atom(0.0, 0.0, z)], &w);
            let (mut xx, mut yy, mut s) = (0.0, 0.0, 0.0);
            for j in 0..w.height {
                for i in 0..w.width {
                    let c = f.at(i, j);
                    let x = f.origin.x + (i as f32 + 0.5) * f.pixel_size;
                    let y = f.origin.y + (j as f32 + 0.5) * f.pixel_size;
                    xx += c * x * x;
                    yy += c * y * y;
                    s += c;
                }
            }
            (xx / s) / (yy / s)
        };
        // At best focus an astigmatic spot stays round; on either side it
        // stretches along one axis, then the other.
        let (above, below) = (moments(&mut im, 1.0), moments(&mut im, -1.0));
        assert!((above - 1.0) * (below - 1.0) < 0.0, "{above} {below}");
        assert!(!(0.8..1.25).contains(&above), "second-moment ratio {above}");
    }

    fn noise_stats(p: CcdParams, lam: f32) -> (f64, f64) {
        let p = CcdParams { background_level: lam, seed: 1, ..p };
        let mut im = CcdImager::new(&p);
        let w = window(&p, 60.0);
        let f = im.expose(&[], &w, 3);
        let n = f.counts.len() as f64;
        let mean = f.counts.iter().map(|&c| c as f64).sum::<f64>() / n;
        let var = f.counts.iter().map(|&c| (c as f64 - mean).powi(2)).sum::<f64>() / n;
        (mean, var)
    }

    #[test]
    fn cmos_noise_is_poisson_plus_read_noise() {
        for lam in [0.5, 4.0, 30.0, 400.0] {
            let p = CcdParams { read_noise: 1.5, ..CcdParams::default() };
            let (mean, var) = noise_stats(p, lam);
            let want = lam as f64 + 1.5 * 1.5;
            assert!((mean / lam as f64 - 1.0).abs() < 0.02, "λ={lam}: mean {mean}");
            assert!((var / want - 1.0).abs() < 0.04, "λ={lam}: var {var} vs {want}");
        }
    }

    #[test]
    fn emccd_doubles_shot_noise_at_every_level() {
        for lam in [0.5, 4.0, 30.0, 400.0] {
            let p = CcdParams::emccd();
            let (mean, var) = noise_stats(p, lam);
            let r = p.effective_read_noise() as f64;
            let want = 2.0 * lam as f64 + r * r;
            assert!((mean / lam as f64 - 1.0).abs() < 0.02, "λ={lam}: mean {mean}");
            assert!((var / want - 1.0).abs() < 0.05, "λ={lam}: var {var} vs {want}");
        }
    }

    #[test]
    fn saturation_clips_at_well_depth() {
        let p = CcdParams { well_depth: 20.0, ..CcdParams::default() };
        let mut im = CcdImager::new(&p);
        let w = window(&p, 3.0);
        let f = im.expose(&[atom(0.0, 0.0, 0.0)], &w, 1);
        let max = f.counts.iter().cloned().fold(0.0, f32::max);
        assert_eq!(max, 20.0);
    }

    #[test]
    fn noise_is_anchored_to_sensor_pixels() {
        let p = CcdParams::default();
        let mut im = CcdImager::new(&p);
        let a = SensorWindow { x0: -10, y0: -10, width: 20, height: 20, binning: 1 };
        let b = SensorWindow { x0: -5, y0: -8, width: 20, height: 20, binning: 1 };
        let atoms = [atom(0.1, 0.2, 0.0)];
        let fa = im.expose(&atoms, &a, 9);
        let fb = im.expose(&atoms, &b, 9);
        // Pixel (gx, gy) = (0, 0) in both windows.
        assert_eq!(fa.at(10, 10), fb.at(5, 8));
        assert_eq!(fa, im.expose(&atoms, &a, 9));
        assert_ne!(fa, im.expose(&atoms, &a, 10));
    }

    #[test]
    fn binning_preserves_mean_counts() {
        let p = quiet();
        let mut im = CcdImager::new(&p);
        let fine = SensorWindow { x0: -16, y0: -16, width: 32, height: 32, binning: 1 };
        let coarse = SensorWindow { x0: -4, y0: -4, width: 8, height: 8, binning: 4 };
        let atoms = [atom(0.3, -0.2, 0.0)];
        let f = im.mean_counts(&atoms, &fine);
        let c = im.mean_counts(&atoms, &coarse);
        // A binned pixel is the average of its 4×4 sensor pixels.
        let mut avg = 0.0;
        for j in 16..20 {
            for i in 16..20 {
                avg += f.at(i, j) / 16.0;
            }
        }
        assert!((c.at(4, 4) - avg).abs() < 1e-3 * avg.max(1.0), "{} vs {avg}", c.at(4, 4));
    }

    #[test]
    fn covering_bins_down_to_the_screen_resolution() {
        let p = CcdParams::default();
        let w = SensorWindow::covering(&p, Vec2::splat(-500.0), Vec2::splat(500.0), 1.0, 1 << 22);
        assert!(w.pixel_size(&p) >= 1.0);
        let capped = SensorWindow::covering(&p, Vec2::splat(-500.0), Vec2::splat(500.0), 0.0, 10_000);
        assert!(capped.width as u64 * capped.height as u64 <= 10_000);
    }

    #[test]
    fn auto_white_level_sits_above_the_peak() {
        let p = quiet();
        let mut im = CcdImager::new(&p);
        let w = window(&p, 4.0);
        let peak = im
            .mean_counts(&[atom(0.0, 0.0, 0.0)], &w)
            .counts
            .iter()
            .cloned()
            .fold(0.0, f32::max);
        let white = im.white_level();
        assert!(white > peak && white < 2.0 * peak, "white {white}, peak {peak}");
        im.set_params(&CcdParams { white_level: 42.0, ..p });
        assert_eq!(im.white_level(), 42.0);
    }

    #[test]
    fn display_maps_counts_linearly() {
        let p = CcdParams::default();
        assert_eq!(display_color(&p, 0.5), [0.0, 0.5, 0.0]);
        let on_white = CcdParams { background: CcdBackground::White, ..p };
        assert_eq!(display_color(&on_white, 0.0), [1.0, 1.0, 1.0]);
        assert_eq!(display_color(&on_white, 1.0), [0.0, 1.0, 0.0]);
        let negative = CcdParams { invert_colors: true, ..p };
        assert_eq!(display_color(&negative, 0.0), [1.0, 1.0, 1.0]);
    }
}
