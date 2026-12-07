# Camera simulation

`DrawMode::Ccd` replaces the schematic atoms with the image a fluorescence
camera would record: each atom becomes a diffraction-limited spot of
photoelectrons on a pixelated sensor, with shot noise and sensor noise. The
parameters are physical — wavelength, numerical aperture, magnification,
exposure, sensor — so a scene can be imaged the way a given experiment would
image it.

```rust
use atomdance_scene::{CcdParams, DrawMode, Scene};
use glam::Vec3;

let mut scene = Scene::new();
scene.add_atom(atomdance_scene::Atom::new(Vec3::ZERO));

// Default camera: ⁸⁷Rb at 780 nm, NA 0.5 objective, qCMOS at 15×.
scene.set_draw_mode(DrawMode::Ccd(CcdParams::default()));
```

The CCD themes (`Theme::ccd_fluorescence()` and friends) switch to this mode
with the default camera and a matching chrome.

## From atom to pixel

1 world unit is 1 µm. For every atom the camera follows the light:

1. **Emission.** The atom scatters `scattering_rate` photons per second for
   `exposure` seconds.
2. **Collection.** The objective collects the solid-angle fraction
   `(1 − √(1 − NA²)) / 2` — 6.7 % at NA 0.5, 12 % at NA 0.65. The imaging path
   transmits `transmission` of that, and the sensor converts
   `quantum_efficiency` of what arrives. `CcdParams::photoelectrons_per_atom()`
   is the product: the mean number of detected photoelectrons.
3. **Imaging.** The light is spread by the point spread function (PSF) and
   integrated exactly over each sensor pixel. A pixel covers
   `pixel_pitch / magnification` in the atom plane
   (`CcdParams::pixel_size()`). Atoms are never snapped to the grid: an atom
   moving by a tenth of a pixel moves its spot by a tenth of a pixel.
4. **Detection.** Each pixel's photoelectron count is drawn from a Poisson
   distribution around its mean — the atoms' light plus `background_level`.
   The sensor then adds its own noise, and the result saturates at
   `well_depth`. Counts are offset-subtracted photoelectrons, so empty pixels
   scatter around zero.
5. **Display.** `counts / white_level` maps linearly to the pixel value, the
   way `imshow` shows a raw frame. With `white_level = 0` the level is picked
   from the expected peak of an in-focus atom plus four noise σ.

The sensor grid is fixed to the atom plane, not to the screen. Panning,
zooming or rotating the view moves the camera image like a photograph, and a
given sensor pixel keeps its noise. When a sensor pixel is smaller than a
screen pixel, pixels are binned for display; binning is exact for the noise
model.

## Optics

### Diffraction PSF

With `psf: Psf::Diffraction` (the default) the spot is computed by scalar
Fourier optics: the image of a point is the squared Fourier transform of the
objective's circular pupil. In focus and without aberrations this is the Airy
pattern — a core of radius `0.61 λ/NA` with faint rings. Its best Gaussian fit
has `σ ≈ 0.21 λ/NA` (`CcdParams::psf_sigma()`), about 0.33 µm for Rb at NA 0.5.

### Focus and 3D arrays

An atom at height `z` is imaged with defocus `z − focus_z`. The defocus phase
is exact (not paraxial), so a defocused atom spreads into a ring of radius
`≈ |Δz| · NA / √(1 − NA²)`, and its light thins out accordingly. Image a
layered array by placing atoms at different `z` and moving `focus_z`
between the layers:

```rust
# use atomdance_scene::CcdParams;
let lower_plane = CcdParams { focus_z: 0.0, ..CcdParams::default() };
let upper_plane = CcdParams { focus_z: 6.0, ..CcdParams::default() };
```

### Aberrations

`aberrations` holds eight Zernike coefficients in waves RMS, Noll indices
4–11:

| Index | Term | Effect on the spot |
|---|---|---|
| 0 (Z4) | defocus | symmetric blur |
| 1 (Z5) | oblique astigmatism | stretches along ±45° on either side of focus |
| 2 (Z6) | vertical astigmatism | stretches along x or y on either side of focus |
| 3 (Z7) | vertical coma | comet tail along y |
| 4 (Z8) | horizontal coma | comet tail along x |
| 5 (Z9) | vertical trefoil | three-fold distortion |
| 6 (Z10) | oblique trefoil | three-fold distortion |
| 7 (Z11) | primary spherical | halo, focus shift |

A well-corrected objective has a total RMS wavefront error below 0.07 waves
(the Maréchal criterion); 0.1–0.3 waves of a single term is clearly visible.

```rust
# use atomdance_scene::CcdParams;
// A little coma and astigmatism.
let params = CcdParams {
    aberrations: [0.0, 0.0, 0.1, 0.0, 0.15, 0.0, 0.0, 0.0],
    ..CcdParams::default()
};
```

### Measured spot width

Real spots are often wider than the diffraction limit: the atom moves and
heats while it scatters thousands of photons, and the optics are never
perfect. To match a measured width, use a Gaussian PSF of that standard
deviation. It ignores `focus_z` and `aberrations`:

```rust
# use atomdance_scene::{CcdParams, Psf};
let params = CcdParams { psf: Psf::Gaussian { sigma: 0.77 }, ..CcdParams::default() };
```

## Sensors

`Sensor::Cmos` (sCMOS, qCMOS) adds Gaussian read noise of σ = `read_noise` to
the Poisson count. Modern qCMOS cameras reach 0.3 e⁻, so single photons are
resolved.

`Sensor::Emccd { em_gain }` models an electron-multiplying CCD. The `n`
photoelectrons of a pixel are amplified by an avalanche register whose output
is Gamma-distributed with mean `n · em_gain`. Two things follow, at every
signal level:

- the shot-noise variance doubles (excess noise factor F = √2), which costs
  as much as halving the quantum efficiency;
- the output amplifier's read noise (`read_noise`, tens of e⁻) is divided by
  the gain, so it all but disappears.

`CcdParams::emccd()` is an Andor iXon Ultra 897-style camera (16 µm pixels,
gain 300) at 40× magnification. The themes `Theme::ccd_emccd()`,
`Theme::ccd_emccd_on_white()` and `Theme::ccd_emccd_negative()` use it.

## Matching an experiment

Take the numbers from the paper's methods section. Manetsch et al., *A
tweezer array with 6100 highly coherent atomic qubits* (2024), image Cs at
852 nm through NA 0.55 at 5.1× magnification onto a Hamamatsu ORCA-Quest
qCMOS camera, for 80 ms. About 2.7 % of the scattered photons reach the camera
and 44 % of those are detected; their spots have a 1.7 px waist:

```rust
use atomdance_scene::{CcdForeground, CcdParams, Psf, Sensor};

let params = CcdParams {
    wavelength: 0.852,
    numerical_aperture: 0.55,
    magnification: 5.1,
    pixel_pitch: 4.6,
    // 2.7 % of all photons reach the camera, of which the objective
    // collects 8.25 % (NA 0.55): the rest of the path transmits 33 %.
    transmission: 0.027 / 0.0825,
    quantum_efficiency: 0.44,
    // Measured waist 1.7 px → σ = 0.85 px = 0.77 µm.
    psf: Psf::Gaussian { sigma: 0.85 * 4.6 / 5.1 },
    exposure: 0.08,
    // Not reported: chosen so the simulated detection fidelity matches the
    // published 99.994 %.
    scattering_rate: 36_000.0,
    sensor: Sensor::Cmos,
    read_noise: 0.27,
    background_level: 0.3,
    foreground: CcdForeground::White,
    ..CcdParams::default()
};
assert!((params.photoelectrons_per_atom() - 34.0).abs() < 1.0);
```

Two checks against published numbers:

- Covey et al. (2019) image ⁸⁸Sr at 461 nm with NA 0.5, transmission 0.47,
  quantum efficiency 0.76 and a 41 kHz scattering rate for 50 ms. The photon
  budget above gives 49 detected photons per atom, where their histogram
  peaks. The simulated detection fidelity, 99.997 %, is just above their
  measured 99.991 %; the difference is atom loss during imaging, which the
  camera does not model.
- With Manetsch's parameters, the scattering rate that reproduces their
  99.994 % fidelity at 80 ms corresponds to ≈ 35 detected photons per atom,
  and their 99.957 % at 20 ms to ≈ 28.

## Not modelled

The camera draws what it is told; it is not an imaging simulator for an
experiment's error budget. It leaves out the dipole emission pattern and
polarisation, atom motion, heating and loss during the exposure, hot pixels
and pixel-to-pixel gain and noise variations, stray-light structure, and the
vectorial (high-NA) corrections to the PSF.
