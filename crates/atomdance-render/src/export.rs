//! Offscreen export of a scene: a PNG of the current frame, or a video of the
//! timeline encoded by `ffmpeg`.
//!
//! Both render in the scene's own [`DrawMode`](atomdance_scene::DrawMode)
//! (schematic or CCD, as its theme says) with 4× MSAA where the GPU allows it.

use std::io::Write;
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};

use atomdance_scene::{Color, Scene};

use crate::{RenderData, SceneRenderer, OFFSCREEN_FORMAT};

/// Sample count for exported frames; the renderer clamps it to what the GPU
/// supports, and CCD mode ignores it.
const EXPORT_MSAA: u32 = 4;

/// `(width, height)` rounded down to even numbers, at least 2. H.264 with 4:2:0
/// chroma, which [`FfmpegSink`] writes, rejects odd sizes.
pub fn even_size(width: u32, height: u32) -> (u32, u32) {
    ((width & !1).max(2), (height & !1).max(2))
}

/// An `ffmpeg` process that encodes raw RGBA frames into a video file
/// (H.264, yuv420p, `+faststart` so it plays while downloading).
///
/// Frames must be [`FfmpegSink::size`], which is the requested size rounded
/// down to even ([`even_size`]). Call [`FfmpegSink::finish`] to close the
/// stream; dropping the sink without it kills ffmpeg.
///
/// Use it to encode frames you render yourself; [`export_video`] covers the
/// usual case.
///
/// ```no_run
/// use atomdance_render::FfmpegSink;
/// use std::path::Path;
///
/// // 101×75 is rounded down to 100×74.
/// let mut sink = FfmpegSink::spawn(Path::new("fade.mp4"), 101, 75, 30)?;
/// let (w, h) = sink.size();
/// for i in 0..30u8 {
///     // One second fading from black to grey.
///     let frame: Vec<u8> = (0..w * h).flat_map(|_| [i * 4, i * 4, i * 4, 255]).collect();
///     sink.write_frame(&frame)?;
/// }
/// sink.finish()?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct FfmpegSink {
    child: Child,
    stdin: Option<ChildStdin>,
    size: (u32, u32),
}

impl FfmpegSink {
    /// Start `ffmpeg` (which must be on `PATH`) writing `path`, fed frames of
    /// `width`×`height` (rounded down to even) at `fps`. Overwrites `path`.
    pub fn spawn(path: &Path, width: u32, height: u32, fps: u32) -> std::io::Result<Self> {
        let (w, h) = even_size(width, height);
        let mut child = Command::new("ffmpeg")
            .args([
                "-y", "-f", "rawvideo", "-pix_fmt", "rgba",
                "-s", &format!("{w}x{h}"),
                "-r", &fps.to_string(), "-i", "pipe:0",
                "-c:v", "libx264", "-pix_fmt", "yuv420p", "-movflags", "+faststart",
            ])
            .arg(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let stdin = child.stdin.take();
        Ok(Self { child, stdin, size: (w, h) })
    }

    /// The frame size ffmpeg expects: the requested size rounded down to even.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Pipe one RGBA frame of [`FfmpegSink::size`] to ffmpeg.
    pub fn write_frame(&mut self, rgba: &[u8]) -> std::io::Result<()> {
        match &mut self.stdin {
            Some(stdin) => stdin.write_all(rgba),
            None => Err(std::io::Error::other("ffmpeg stdin unavailable")),
        }
    }

    /// Close the stream and wait for ffmpeg; an error if it exits non-zero.
    pub fn finish(mut self) -> std::io::Result<()> {
        drop(self.stdin.take());
        let status = self.child.wait()?;
        if status.success() {
            Ok(())
        } else {
            Err(std::io::Error::other(format!("ffmpeg exited with {status}")))
        }
    }
}

impl Drop for FfmpegSink {
    fn drop(&mut self) {
        if self.stdin.take().is_some() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

/// A headless GPU device and renderer for exports.
struct Offscreen {
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: SceneRenderer,
}

/// How an export error caused by a missing GPU starts, so a caller can tell it
/// apart from an ffmpeg or file error.
pub const NO_GPU: &str = "no GPU device for offscreen render";

impl Offscreen {
    fn new() -> Result<Self, String> {
        let (device, queue, msaa_mask) = crate::try_create_headless_device_caps()
            .map_err(|e| format!("{NO_GPU}: {e}"))?;
        let renderer = SceneRenderer::with_caps(&device, OFFSCREEN_FORMAT, EXPORT_MSAA, msaa_mask);
        Ok(Self { device, queue, renderer })
    }

    /// The scene at its cursor, in its own draw mode, on `background` or the
    /// scene's own.
    fn frame(&mut self, scene: &Scene, width: u32, height: u32, background: Option<Color>) -> Vec<u8> {
        let bg = background.unwrap_or(*scene.background());
        let clear = crate::clear_color(bg);
        let data = RenderData::extract(scene, width as f32, height as f32);
        self.renderer
            .render_to_rgba(&self.device, &self.queue, &data, scene.draw_mode(), width, height, clear)
    }
}

/// Render the scene at its cursor to a `width`×`height` PNG file.
pub fn render_png(scene: &Scene, path: &Path, width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("width and height must be positive".into());
    }
    let rgba = Offscreen::new()?.frame(scene, width, height, None);
    let png = encode_png(&rgba, width, height)?;
    std::fs::write(path, png).map_err(|e| format!("writing {}: {e}", path.display()))
}

/// Encode a tightly packed 8-bit RGBA buffer (`width * height * 4` bytes,
/// rows top to bottom, as [`SceneRenderer::render_to_rgba`] returns) as a
/// PNG file in memory.
///
/// ```
/// let png = atomdance_render::encode_png(&[255, 0, 0, 255], 1, 1).unwrap();
/// assert_eq!(&png[1..4], b"PNG");
/// ```
pub fn encode_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .and_then(|mut w| w.write_image_data(rgba))
        .map_err(|e| format!("encoding PNG: {e}"))?;
    Ok(out)
}

/// Render the scene's timeline to a video file through `ffmpeg` (which must be
/// on `PATH`).
///
/// Plays from `t = 0` for `duration` scene time-units (`0` uses the
/// timeline's length) as the viewer would at `speed`, honouring the scene's
/// [`time_scale`](Scene::time_scale), sampled at `fps`, and restores the cursor
/// afterwards. Trails are recorded afresh, so the scene keeps the export's
/// trail samples and any timeline events it crossed. The frame size is rounded down to even ([`even_size`]).
/// `on_progress` gets `(frames_done, frames_total)` after each frame.
///
/// ```no_run
/// use atomdance_scene::Scene;
/// use std::path::Path;
///
/// let mut scene = Scene::new();
/// // … add entities and append a sequence …
/// // A still of the current frame:
/// atomdance_render::render_png(&scene, Path::new("frame.png"), 1280, 720)?;
/// // The whole timeline (duration 0) at 30 fps and normal speed, printing
/// // progress. The cursor is back where it was afterwards.
/// atomdance_render::export_video(&mut scene, Path::new("run.mp4"), 1280, 720, 30, 0.0, 1.0, |done, total| {
///     eprint!("\rframe {done}/{total}");
/// })?;
/// # Ok::<(), String>(())
/// ```
#[allow(clippy::too_many_arguments)]
pub fn export_video(
    scene: &mut Scene,
    path: &Path,
    width: u32,
    height: u32,
    fps: u32,
    duration: f32,
    speed: f32,
    on_progress: impl FnMut(u32, u32),
) -> Result<(), String> {
    export_video_on(scene, path, width, height, fps, duration, speed, None, on_progress)
}

/// [`export_video`] cleared to `background` instead of the scene's own
/// background colour (`None` keeps the scene's).
#[allow(clippy::too_many_arguments)]
pub fn export_video_on(
    scene: &mut Scene,
    path: &Path,
    width: u32,
    height: u32,
    fps: u32,
    duration: f32,
    speed: f32,
    background: Option<Color>,
    mut on_progress: impl FnMut(u32, u32),
) -> Result<(), String> {
    // Scene time-units per second of video, as the viewer plays it.
    let rate = speed * scene.time_scale();
    if width == 0 || height == 0 || fps == 0 || !rate.is_finite() || rate <= 0.0 {
        return Err("width, height and fps must be positive, speed and time scale positive and finite".into());
    }
    let total = if duration > 0.0 { duration } else { scene.timeline_duration() };
    if !total.is_finite() || total <= 0.0 {
        return Err("no timeline to render".into());
    }
    let mut gpu = Offscreen::new()?;
    let mut sink = FfmpegSink::spawn(path, width, height, fps)
        .map_err(|e| format!("failed to spawn ffmpeg (is it on PATH?): {e}"))?;
    let (w, h) = sink.size();
    let dt = speed / fps as f32;
    let n_frames = (total * fps as f32 / rate).ceil() as u32;

    let resume = scene.cursor();
    scene.seek(0.0);
    scene.clear_trajectories();
    let piped = (|| {
        for i in 0..n_frames {
            sink.write_frame(&gpu.frame(scene, w, h, background))
                .map_err(|e| format!("write to ffmpeg failed: {e}"))?;
            // `advance`, not `seek`: it samples the trajectory trails as playback does.
            scene.advance(dt);
            on_progress(i + 1, n_frames);
        }
        Ok::<(), String>(())
    })();
    scene.seek(resume);
    piped?;
    sink.finish().map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use atomdance_scene::{Atom, DrawMode, Theme};

    #[test]
    fn even_size_rounds_down() {
        assert_eq!(even_size(1279, 721), (1278, 720));
        assert_eq!(even_size(640, 480), (640, 480));
        assert_eq!(even_size(1, 0), (2, 2));
    }

    #[test]
    fn frames_use_the_scene_draw_mode() {
        let Ok(mut gpu) = Offscreen::new() else {
            eprintln!("no GPU adapter — skipping export draw-mode test");
            return;
        };
        let mut scene = Scene::new();
        scene.add_atom(Atom::new(glam::Vec3::ZERO));
        scene.apply_theme(Theme::ccd_fluorescence());
        assert!(matches!(scene.draw_mode(), DrawMode::Ccd(_)));
        let ccd = gpu.frame(&scene, 64, 64, None);
        let data = RenderData::extract(&scene, 64.0, 64.0);
        let bg = scene.background();
        let clear = crate::clear_color(*bg);
        let schematic = gpu.renderer.render_to_rgba(
            &gpu.device, &gpu.queue, &data, &DrawMode::Default, 64, 64, clear,
        );
        assert_ne!(ccd, schematic);
    }

    #[test]
    fn exports_an_odd_size_video() {
        if Command::new("ffmpeg").arg("-version").output().is_err() || Offscreen::new().is_err() {
            eprintln!("no ffmpeg or GPU — skipping video export test");
            return;
        }
        let mut scene = Scene::new();
        let a = scene.add_atom(Atom::new(glam::Vec3::ZERO));
        scene.move_atom_in(a, glam::Vec3::new(1.0, 0.0, 0.0), 0.2);
        let path = std::env::temp_dir().join(format!("atomdance-export-{}.mp4", std::process::id()));
        export_video(&mut scene, &path, 65, 33, 10, 0.0, 1.0, |_, _| {}).unwrap();
        assert!(std::fs::metadata(&path).unwrap().len() > 0);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn video_covers_the_timeline_at_any_time_scale() {
        if Command::new("ffmpeg").arg("-version").output().is_err() || Offscreen::new().is_err() {
            eprintln!("no ffmpeg or GPU — skipping video export test");
            return;
        }
        let path = std::env::temp_dir().join(format!("atomdance-export-ts-{}.mp4", std::process::id()));
        // A 2-unit move at 10 fps: 20 frames at time scale 1, 2 at 10, 200 at 0.1.
        for (scale, frames) in [(1.0, 20), (10.0, 2), (0.1, 200)] {
            let mut scene = Scene::new();
            let a = scene.add_atom(Atom::new(glam::Vec3::ZERO));
            scene.move_atom_in(a, glam::Vec3::new(1.0, 0.0, 0.0), 2.0);
            scene.set_time_scale(scale);
            scene.set_record_trajectories(true);
            let mut total = 0;
            export_video(&mut scene, &path, 32, 32, 10, 0.0, 1.0, |_, n| total = n).unwrap();
            assert_eq!(total, frames, "time scale {scale}");
            // The last frame reaches the end of the move, and trails were
            // sampled by advancing rather than seeking.
            let trail = scene.trajectories().get(&a).unwrap();
            assert_eq!(trail.len(), frames as usize);
            assert!((trail.last().unwrap().x - 1.0).abs() < 1e-3, "time scale {scale}");
        }
        let _ = std::fs::remove_file(&path);
    }
}
