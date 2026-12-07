// Copyright (c) 2025-2026 QPerfect SAS
// SPDX-License-Identifier: Apache-2.0

//! Standalone viewer window for atomdance scenes.
//!
//! Sits on top of `atomdance-render` (which draws) and `atomdance-scene` (what
//! is drawn). The viewer is the playback driver: it owns a
//! [`Transport`](atomdance_scene::Transport) (play/pause, speed) and advances
//! the scene's cursor each frame. `atomdance-ffi` wraps it for Python and
//! Julia.
//!
//! Opens a winit + wgpu window on a background thread and renders the scene in
//! real-time.  The caller keeps mutating the [`Scene`] through a shared
//! `Arc<Mutex<Scene>>`; changes appear on the next frame.
//!
//! The window is docked around the scene: a context line on top (scene
//! counts, the view, and what is under the cursor), an inspector dock on the
//! right (the selection, the operations running now and next, and display
//! settings), and at the bottom the transport (step, play, time, scrub bar,
//! speed) over the scene's Gantt chart lanes, when it has one. Click an entity
//! or a lane bar to inspect it. The chrome turns dark or light with the
//! scene's background.
//!
//! Keyboard shortcuts: Space (play/pause), Left/Right (seek half a second of
//! playback; with Shift, 5 % of the timeline), `,`/`.` or PageUp/PageDown
//! (play quickly to the previous/next instruction), Up/Down (play at double or
//! half speed), R (rewind to the start), C (drop the timeline and return to the
//! base frame), H (show/hide the HUD), G (show/hide the lanes), I (show/hide
//! the inspector), V (switch between the 2D and 3D views), A (cycle the
//! anti-aliasing level), `?` (list the shortcuts), Escape (close an open dialog, then clear the selection, then
//! the window). Click an entity to select it, again to reach the one
//! beneath it. Click the mark
//! at the start of the context line for the About dialog.
//!
//! The 3D view ([`ViewerConfig::view_3d`], or V) draws entities at their real
//! `z` over a floor grid, navigated like Blender's viewport: middle drag
//! orbits, Shift + middle drag pans, the wheel zooms (left and right drag
//! also orbit and pan); numpad 1/3/7 look from the front, right and top (Ctrl
//! for the opposite side), 5 switches perspective and orthographic, 0 returns
//! to the scene camera, Home frames the scene. A navigation gizmo in the
//! top-right corner shows the axes and snaps to one when clicked. See
//! [`OrbitCamera`].
//!
//! The event loop is created once per process and reused across viewer sessions.
//! Calling [`Viewer::open`] multiple times is safe — each call closes any
//! existing viewer window and opens a fresh one.
//!
//! ```rust,no_run
//! use std::sync::{Arc, Mutex};
//! use atomdance_scene::{Atom, Scene, Sequence};
//! use atomdance_viewer::Viewer;
//! use glam::Vec3;
//!
//! let scene = Arc::new(Mutex::new(Scene::new()));
//! let viewer = Viewer::open(scene.clone());
//!
//! // Edit the scene through the shared handle; the window shows the change on
//! // its next frame. The viewer owns the clock and advances the cursor, so
//! // there is no need to call `advance` here.
//! {
//!     let mut scene = scene.lock().unwrap();
//!     let atom = scene.add_atom(Atom::new(Vec3::ZERO));
//!     let mut seq = Sequence::new(5.0);
//!     seq.move_atom(atom, Vec3::new(10.0, 0.0, 0.0));
//!     scene.append(&seq).unwrap();
//! }
//!
//! viewer.wait(); // blocks until the window is closed
//! ```
#![doc(
    html_logo_url = "https://raw.githubusercontent.com/qperfect-io/atomdance-rs/main/guide/src/logo.svg",
    html_favicon_url = "https://raw.githubusercontent.com/qperfect-io/atomdance-rs/main/guide/src/logo.svg"
)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock};

mod free_camera;
mod orbit_camera;
mod pick3d;
mod chrome;
mod gantt_panel;
mod hud_menu;
mod inspector;
pub use free_camera::FreeCamera;
pub use hud_menu::hud_menu;
pub use orbit_camera::{OrbitCamera, View};

use atomdance_render::scene3d::{Camera3d, RenderData3d, Renderer3d};
use atomdance_render::{RenderData, SceneRenderer};
use atomdance_scene::ticks::{decimals_for_step, format_tick, nice_step, Round};
use atomdance_scene::{CameraMode, EntityRef, Scene};

use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, KeyCode, NamedKey, PhysicalKey};
use winit::window::{Window, WindowId};

// Public types

/// High-level interaction events emitted by the viewer.
#[derive(Debug, Clone)]
pub enum ViewerEvent {
    /// A visible entity was clicked.
    EntityClicked(EntityRef),
    /// The background (no entity) was clicked.
    BackgroundClicked {
        /// Click position, world x.
        world_x: f32,
        /// Click position, world y.
        world_y: f32,
    },
    /// The cursor is hovering over an entity.
    EntityHovered(EntityRef),
    /// The cursor left all entities.
    HoverCleared,
}

/// Handle returned by [`Viewer::open`].  Drop it to request the window to close.
pub struct Viewer {
    alive: Arc<AtomicBool>,
    event_rx: mpsc::Receiver<ViewerEvent>,
    done_rx: mpsc::Receiver<()>,
    /// The scene this viewer drives, so transport controls can seek it.
    scene: Arc<Mutex<Scene>>,
    /// Playback transport, shared with the background session: this handle and
    /// the window's keyboard both steer the one clock.
    transport: Arc<Mutex<atomdance_scene::Transport>>,
}

impl Viewer {
    /// Open a viewer window on a background thread (default draw mode).
    pub fn open(scene: Arc<Mutex<Scene>>) -> Self {
        Self::open_with_mode(scene, atomdance_scene::DrawMode::Default)
    }

    /// Open with a specific draw mode.
    pub fn open_with_mode(
        scene: Arc<Mutex<Scene>>,
        draw_mode: atomdance_scene::DrawMode,
    ) -> Self {
        Self::open_full(scene, ViewerConfig::default(), draw_mode)
    }

    /// Open with custom configuration and draw mode.
    pub fn open_full(
        scene: Arc<Mutex<Scene>>,
        config: ViewerConfig,
        draw_mode: atomdance_scene::DrawMode,
    ) -> Self {
        let alive = Arc::new(AtomicBool::new(true));
        let (event_tx, event_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let transport = Arc::new(Mutex::new(atomdance_scene::Transport::default()));

        ensure_event_loop();

        let proxy = LOOP_PROXY.get().expect("event loop not initialized");
        if proxy
            .send_event(LoopEvent::OpenViewer {
                scene: scene.clone(),
                config,
                draw_mode,
                alive: alive.clone(),
                event_tx,
                done_tx,
                transport: transport.clone(),
            })
            .is_err()
        {
            log::error!("viewer event loop is closed");
            alive.store(false, Ordering::Relaxed);
        }

        Self {
            alive,
            event_rx,
            done_rx,
            scene,
            transport,
        }
    }

    /// Start (or resume) playback. Starting from the end replays from `t = 0`.
    pub fn resume(&self) {
        if let (Ok(mut scene), Ok(mut t)) = (self.scene.lock(), self.transport.lock()) {
            t.play(&mut scene);
        }
    }

    /// Pause playback, holding the cursor where it is.
    pub fn pause(&self) {
        if let Ok(mut t) = self.transport.lock() {
            t.playing = false;
        }
    }

    /// Whether the clock is running.
    pub fn is_playing(&self) -> bool {
        self.transport.lock().map(|t| t.playing).unwrap_or(false)
    }

    /// Set the playback speed (scene time-units per time-scaled wall second).
    pub fn set_speed(&self, speed: f32) {
        if let Ok(mut t) = self.transport.lock() {
            t.speed = speed;
        }
    }

    /// Move the cursor to `time` and pause there (an explicit scrub).
    pub fn seek(&self, time: f32) {
        if let Ok(mut t) = self.transport.lock() {
            t.playing = false;
        }
        if let Ok(mut scene) = self.scene.lock() {
            scene.seek(time);
        }
    }

    /// Whether the window is still open.
    pub fn is_open(&self) -> bool {
        self.alive.load(Ordering::Relaxed)
    }

    /// Close the window and block until it is gone. Does nothing if it is
    /// already closed.
    pub fn close(&mut self) {
        if self.alive.swap(false, Ordering::Relaxed) {
            let _ = self.done_rx.recv();
        }
    }

    /// Block until the user closes the window.
    pub fn wait(self) {
        if self.alive.load(Ordering::Relaxed) {
            let _ = self.done_rx.recv();
        }
    }

    /// Try to receive the next viewer event without blocking.
    pub fn poll_event(&self) -> Option<ViewerEvent> {
        self.event_rx.try_recv().ok()
    }

    /// Drain all pending viewer events.
    pub fn drain_events(&self) -> Vec<ViewerEvent> {
        let mut events = Vec::new();
        while let Ok(e) = self.event_rx.try_recv() {
            events.push(e);
        }
        events
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Relaxed);
    }
}

/// Configuration for the viewer window.
pub struct ViewerConfig {
    /// Window title.
    pub title: String,
    /// Initial window width in logical pixels.
    pub width: u32,
    /// Initial window height in logical pixels.
    pub height: u32,
    /// Not read: the window clears to the scene's own background colour.
    pub background: [f64; 4],
    /// Optional custom egui UI drawn once per frame.  Use this to add
    /// menus, info panels, or any other application-specific widgets;
    /// the callback can open its own `TopBottomPanel`, `SidePanel`, or
    /// modal `Window`.  The callback receives the egui context and a
    /// mutable scene reference, and is invoked before the built-in
    /// timeline scrubber.
    pub ui_hook: Option<ViewerUiHook>,
    /// Draw world-unit rulers around the scene viewport.  Orthographic
    /// cameras only — perspective mode hides them.
    pub show_rulers: bool,
    /// Draw the context line across the top of the view: scene counts, the
    /// view, the entity under the cursor and the world coordinates under it.
    pub show_status_bar: bool,
    /// Open with the inspector dock on the right. Off by default; `I` shows
    /// or hides it.
    pub show_inspector: bool,
    /// Show the small AtomDance mark at the start of the context line;
    /// clicking it opens the About dialog. Turn it off when embedding the
    /// viewer under your own name.
    pub show_mark: bool,
    /// Open in the 3D view: entities at their real `z`, an orbit camera and an
    /// axes indicator. `V` switches between 2D and 3D at any time.
    pub view_3d: bool,
}

/// Custom-UI callback installed via [`ViewerConfig::ui_hook`].
///
/// `Arc` lets the caller keep a reference (e.g. to share state that the
/// hook reads and writes) while the viewer's background thread also
/// holds one.
pub type ViewerUiHook = std::sync::Arc<dyn Fn(&egui::Context, &mut Scene) + Send + Sync + 'static>;

impl Default for ViewerConfig {
    fn default() -> Self {
        Self {
            title: "atomdance".into(),
            width: 1024,
            height: 768,
            background: [0.15, 0.15, 0.18, 1.0],
            ui_hook: None,
            show_rulers: true,
            show_status_bar: true,
            show_inspector: false,
            show_mark: true,
            view_3d: false,
        }
    }
}

/// Re-export of egui pinned to the version the viewer was built against.
/// Use this from external crates that build UI hooks to avoid
/// accidentally pulling in a different egui version.
pub use egui;

// Persistent event loop
//
// winit allows only one EventLoop per process.  We create it once on a
// background thread and keep it alive.  Each Viewer::open sends an OpenViewer
// command through the EventLoopProxy; the handler creates a new window.

enum LoopEvent {
    OpenViewer {
        scene: Arc<Mutex<Scene>>,
        config: ViewerConfig,
        draw_mode: atomdance_scene::DrawMode,
        alive: Arc<AtomicBool>,
        event_tx: mpsc::Sender<ViewerEvent>,
        done_tx: mpsc::Sender<()>,
        transport: Arc<Mutex<atomdance_scene::Transport>>,
    },
}

static LOOP_PROXY: OnceLock<EventLoopProxy<LoopEvent>> = OnceLock::new();

fn ensure_event_loop() {
    use std::sync::Once;
    static INIT: Once = Once::new();

    INIT.call_once(|| {
        let (proxy_tx, proxy_rx) = mpsc::sync_channel::<EventLoopProxy<LoopEvent>>(1);

        std::thread::Builder::new()
            .name("atomdance-viewer".into())
            .spawn(move || {
                let event_loop = {
                    let mut builder = EventLoop::<LoopEvent>::with_user_event();
                    #[cfg(target_os = "linux")]
                    {
                        use winit::platform::wayland::EventLoopBuilderExtWayland;
                        builder.with_any_thread(true);
                    }
                    builder.build().expect("failed to create event loop")
                };
                event_loop.set_control_flow(ControlFlow::Wait);

                let proxy = event_loop.create_proxy();
                let _ = proxy_tx.send(proxy);

                let mut app = ViewerApp { session: None };
                let _ = event_loop.run_app(&mut app);
            })
            .expect("failed to spawn viewer thread");

        let proxy = proxy_rx.recv().expect("failed to receive event loop proxy");
        LOOP_PROXY.set(proxy).expect("proxy already set");
    });
}

/// Blender's numpad view keys in the 3D view; the top-row digits do the same
/// for keyboards without a numpad. Returns whether the key was one of them.
fn view_3d_key(orbit: &mut OrbitCamera, key: &PhysicalKey, ctrl: bool) -> bool {
    use orbit_camera::View;
    let PhysicalKey::Code(code) = key else { return false };
    let pick = |view: View, opposite: View| if ctrl { opposite } else { view };
    match code {
        KeyCode::Numpad1 | KeyCode::Digit1 => orbit.snap(pick(View::Front, View::Back)),
        KeyCode::Numpad3 | KeyCode::Digit3 => orbit.snap(pick(View::Right, View::Left)),
        KeyCode::Numpad7 | KeyCode::Digit7 => orbit.snap(pick(View::Top, View::Bottom)),
        KeyCode::Numpad5 | KeyCode::Digit5 => orbit.toggle_ortho(),
        KeyCode::Numpad0 | KeyCode::Digit0 => orbit.follow_scene(),
        KeyCode::Home => orbit.frame_all(),
        _ => return false,
    }
    true
}

// Internal state

/// What one frame draws: the 2D scene, or the 3D one with its camera and the
/// HUD to draw over it. Built once per frame and moved, so the size gap
/// between the variants doesn't matter.
#[allow(clippy::large_enum_variant)]
enum FrameData {
    Flat(RenderData),
    Solid(RenderData3d, Camera3d, RenderData),
}

struct GpuState {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: SceneRenderer,
    /// Created the first time the 3D view is shown.
    renderer_3d: Option<Renderer3d>,
    /// Single-sample 2D renderer drawing the HUD over the 3D view.
    hud_renderer: Option<SceneRenderer>,
    egui_ctx: egui::Context,
    egui_renderer: egui_wgpu::Renderer,
    egui_state: egui_winit::State,
}

#[derive(Default)]
struct Interaction {
    dragging: bool,
    last_cursor: Option<(f64, f64)>,
    /// Screen position where mouse was pressed (for click vs drag detection).
    press_pos: Option<(f64, f64)>,
    /// A click waiting for the next frame, which resolves it with the camera
    /// that frame draws (the free camera's, after a pan or zoom).
    click: Option<(f64, f64)>,
}

struct ViewerSession {
    scene: Arc<Mutex<Scene>>,
    alive: Arc<AtomicBool>,
    draw_mode: atomdance_scene::DrawMode,
    event_tx: mpsc::Sender<ViewerEvent>,
    done_tx: Option<mpsc::Sender<()>>,
    gpu: GpuState,
    interaction: Interaction,
    freecam: FreeCamera,
    /// Whether the 3D view is shown (`V` toggles).
    view_3d: bool,
    orbit: OrbitCamera,
    /// The 3D view's camera on the last frame, for picking; `None` in 2D.
    camera_3d: Option<Camera3d>,
    last_hovered: Option<EntityRef>,
    last_frame: std::time::Instant,
    ui_hook: Option<ViewerUiHook>,
    show_rulers: bool,
    show_status_bar: bool,
    show_inspector: bool,
    show_mark: bool,
    inspector_tab: inspector::Tab,
    /// What the user clicked: an entity in the view or a bar in the lanes.
    selected: Option<inspector::Selection>,
    /// The keyboard shortcut list is open (`?`).
    help_open: bool,
    about_open: bool,
    /// The part of the window left visible by the panels (rulers, scrubber,
    /// status bar, host panels) on the previous frame, in physical pixels. The
    /// HUD is laid out inside it so the chrome does not cover it.
    hud_area: Option<(glam::Vec2, glam::Vec2)>,
    /// The HUD the `H` key hid, restored on the next press.
    hidden_hud: Option<atomdance_scene::Hud>,
    /// The scene's Gantt chart panel; `G` shows or hides it.
    gantt: gantt_panel::GanttPanel,
    /// An instruction step being played out (`,`/`.`, PageUp/PageDown).
    jump: Option<Jump>,
    /// The viewer owns the playback clock; the scene is just the document it
    /// drives. Each frame it advances the scene's cursor by this transport.
    /// Shared with the [`Viewer`] handle so host code can steer the same clock.
    transport: Arc<Mutex<atomdance_scene::Transport>>,
}

struct ViewerApp {
    session: Option<ViewerSession>,
}

impl ViewerApp {
    fn open_session(&mut self, event_loop: &ActiveEventLoop, event: LoopEvent) {
        let LoopEvent::OpenViewer {
            scene,
            config,
            draw_mode,
            alive,
            event_tx,
            done_tx,
            transport,
        } = event;

        self.close_session();

        let attrs = Window::default_attributes()
            .with_title(&config.title)
            .with_inner_size(LogicalSize::new(config.width, config.height))
            // Small enough for a corner of the screen, large enough for the bars.
            .with_min_inner_size(LogicalSize::new(560, 360));
        let window =
            Arc::new(event_loop.create_window(attrs).expect("failed to create window"));

        atomdance_render::add_platform_vulkan_icds();
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let surface = instance
            .create_surface(window.clone())
            .expect("failed to create wgpu surface");

        let gpu = pollster::block_on(atomdance_render::request_gpu(&instance, Some(&surface)));
        let (adapter, device, queue) = match gpu {
            Ok(gpu) => gpu,
            Err(e) => {
                // Close the viewer instead of panicking on the event-loop thread.
                log::error!("viewer: {e}");
                alive.store(false, Ordering::Relaxed);
                let _ = done_tx.send(());
                return;
            }
        };
        let caps = surface.get_capabilities(&adapter);
        let Some(format) = atomdance_render::pick_surface_format(&caps) else {
            log::error!("viewer: the GPU cannot present to this window");
            alive.store(false, Ordering::Relaxed);
            let _ = done_tx.send(());
            return;
        };
        let (surface_config, msaa_mask) = {
            let size = window.inner_size();

            let config = wgpu::SurfaceConfiguration {
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                format,
                width: size.width.max(1),
                height: size.height.max(1),
                present_mode: wgpu::PresentMode::AutoVsync,
                desired_maximum_frame_latency: 2,
                alpha_mode: caps.alpha_modes[0],
                color_space: wgpu::SurfaceColorSpace::Auto,
                view_formats: vec![],
            };
            surface.configure(&device, &config);
            let mask = atomdance_render::usable_msaa_mask(&adapter, &device, format);
            (config, mask)
        };

        // Anti-alias by default; press `a` to cycle supported MSAA levels.
        let renderer = SceneRenderer::with_caps(&device, surface_config.format, 4, msaa_mask);

        // The chrome style follows the scene's background; see `chrome`.
        // Ctrl +/- scales the whole UI.
        let egui_ctx = egui::Context::default();
        if let Ok(s) = scene.lock() {
            chrome::follow_background(&egui_ctx, s.background());
        }
        let egui_renderer = egui_wgpu::Renderer::new(
            &device,
            surface_config.format,
            egui_wgpu::RendererOptions {
                msaa_samples: 1,
                depth_stencil_format: None,
                dithering: false,
                ..Default::default()
            },
        );
        let egui_state = egui_winit::State::new(
            egui_ctx.clone(),
            egui::ViewportId::ROOT,
            &*window,
            Some(window.scale_factor() as f32),
            None,
            None,
        );

        if let Ok(mut s) = scene.lock() {
            s.fit_to_content_in(1.0, surface_config.width as f32, surface_config.height as f32);
        }

        let gpu = GpuState {
            window: window.clone(),
            surface,
            surface_config,
            device,
            queue,
            renderer,
            renderer_3d: None,
            hud_renderer: None,
            egui_ctx,
            egui_renderer,
            egui_state,
        };

        self.session = Some(ViewerSession {
            scene,
            alive,
            draw_mode,
            event_tx,
            done_tx: Some(done_tx),
            gpu,
            interaction: Interaction::default(),
            freecam: FreeCamera::default(),
            view_3d: config.view_3d,
            orbit: OrbitCamera::default(),
            camera_3d: None,
            last_hovered: None,
            last_frame: std::time::Instant::now(),
            ui_hook: config.ui_hook,
            show_rulers: config.show_rulers,
            show_status_bar: config.show_status_bar,
            show_inspector: config.show_inspector,
            show_mark: config.show_mark,
            inspector_tab: inspector::Tab::default(),
            selected: None,
            help_open: false,
            about_open: false,
            hud_area: None,
            hidden_hud: None,
            gantt: gantt_panel::GanttPanel::default(),
            jump: None,
            transport,
        });

        window.request_redraw();
        event_loop.set_control_flow(ControlFlow::Poll);
    }

    fn close_session(&mut self) {
        if let Some(mut session) = self.session.take() {
            session.alive.store(false, Ordering::Relaxed);
            let _ = session.gpu.device.poll(wgpu::PollType::wait_indefinitely());
            if let Some(done) = session.done_tx.take() {
                let _ = done.send(());
            }
        }
    }
}

impl ApplicationHandler<LoopEvent> for ViewerApp {
    fn resumed(&mut self, _event_loop: &ActiveEventLoop) {
        // Window creation happens in user_event/open_session.
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: LoopEvent) {
        self.open_session(event_loop, event);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        // Check alive flag before borrowing session.
        let alive = self
            .session
            .as_ref()
            .is_some_and(|s| s.alive.load(Ordering::Relaxed));
        if !alive {
            if self.session.is_some() {
                self.close_session();
                event_loop.set_control_flow(ControlFlow::Wait);
            }
            return;
        }

        let mut close_requested = false;

        {
            let Some(session) = self.session.as_mut() else {
                return;
            };
            let gpu = &mut session.gpu;

            let egui_response = gpu.egui_state.on_window_event(&gpu.window, &event);
            let egui_wants_input = egui_response.consumed;

            match event {
                WindowEvent::CloseRequested => {
                    close_requested = true;
                }

                WindowEvent::Resized(size) => {
                    if size.width > 0 && size.height > 0 {
                        gpu.surface_config.width = size.width;
                        gpu.surface_config.height = size.height;
                        gpu.surface.configure(&gpu.device, &gpu.surface_config);
                        gpu.window.request_redraw();
                    }
                }

                WindowEvent::KeyboardInput {
                    event: key_event, ..
                } if key_event.state == ElementState::Pressed && !egui_wants_input => {
                    let ctrl = gpu.egui_ctx.input(|i| i.modifiers.ctrl);
                    match key_event.logical_key {
                        // Handled inside the guard; matched first so the digits
                        // never fall through to other shortcuts.
                        _ if session.view_3d
                            && view_3d_key(&mut session.orbit, &key_event.physical_key, ctrl) => {}
                        Key::Named(NamedKey::Space) => {
                            // Transport lives on the viewer, not the scene. Toggle
                            // the clock; starting from the end replays from t=0.
                            if let (Ok(mut scene), Ok(mut t)) = (session.scene.lock(), session.transport.lock()) {
                                t.play_pause(&mut scene);
                            }
                        }
                        Key::Named(NamedKey::ArrowLeft) | Key::Named(NamedKey::ArrowRight) => {
                            let forward = key_event.logical_key == Key::Named(NamedKey::ArrowRight);
                            let coarse = gpu.egui_ctx.input(|i| i.modifiers.shift);
                            session.jump = None;
                            if let Ok(mut scene) = session.scene.lock() {
                                let step = scene.seek_step(coarse);
                                let t = scene.cursor() + if forward { step } else { -step };
                                scene.seek(t);
                            }
                        }
                        // Step one instruction back or forward, playing the
                        // motion in between fast. Stepping pauses, so the frame
                        // comes to rest on the instruction boundary.
                        Key::Named(NamedKey::PageUp) | Key::Named(NamedKey::PageDown) => {
                            let forward = key_event.logical_key == Key::Named(NamedKey::PageDown);
                            step_instruction(session, forward);
                        }
                        Key::Character(ref c) if c == "," || c == "." => {
                            step_instruction(session, c == ".");
                        }
                        Key::Named(NamedKey::ArrowUp) => {
                            if let Ok(mut t) = session.transport.lock() {
                                t.speed = 2.0;
                            }
                        }
                        Key::Named(NamedKey::ArrowDown) => {
                            if let Ok(mut t) = session.transport.lock() {
                                t.speed = 0.5;
                            }
                        }
                        Key::Character(ref c) if c == "r" => {
                            if let Ok(mut scene) = session.scene.lock() {
                                scene.seek(0.0);
                            }
                        }
                        Key::Character(ref c) if c == "c" => {
                            if let Ok(mut scene) = session.scene.lock() {
                                scene.reset_playback();
                            }
                        }
                        Key::Character(ref c) if c == "v" => {
                            session.view_3d = !session.view_3d;
                        }
                        Key::Character(ref c) if c == "g" => {
                            session.gantt.visible = !session.gantt.visible;
                        }
                        Key::Character(ref c) if c == "i" => {
                            session.show_inspector = !session.show_inspector;
                        }
                        Key::Character(ref c) if c == "?" => {
                            session.help_open = !session.help_open;
                        }
                        Key::Character(ref c) if c == "h" => {
                            if let Ok(mut scene) = session.scene.lock() {
                                toggle_hud(&mut scene, &mut session.hidden_hud);
                            }
                        }
                        Key::Character(ref c) if c == "a" => {
                            // Cycle to the next MSAA level this GPU supports,
                            // wrapping back to off (1×) past the maximum.
                            let mask = gpu.renderer.supported_msaa_mask();
                            let cur = gpu.renderer.sample_count();
                            let next = [1u32, 2, 4, 8, 16]
                                .into_iter()
                                .find(|&n| mask & n != 0 && n > cur)
                                .unwrap_or(1);
                            gpu.renderer = SceneRenderer::with_caps(
                                &gpu.device,
                                gpu.surface_config.format,
                                next,
                                mask,
                            );
                        }
                        Key::Named(NamedKey::Escape) if session.help_open || session.about_open => {
                            session.help_open = false;
                            session.about_open = false;
                        }
                        Key::Named(NamedKey::Escape) if session.selected.is_some() => {
                            session.selected = None;
                        }
                        Key::Named(NamedKey::Escape) => {
                            close_requested = true;
                        }
                        _ => {}
                    }
                }

                WindowEvent::MouseInput { state, button, .. }
                    if !egui_wants_input =>
                {
                    if button == MouseButton::Left {
                        if state == ElementState::Pressed {
                            session.interaction.dragging = true;
                            session.interaction.press_pos =
                                session.interaction.last_cursor;
                        } else {
                            session.interaction.dragging = false;
                            if let (Some((px, py)), Some((cx, cy))) = (
                                session.interaction.press_pos,
                                session.interaction.last_cursor,
                            ) {
                                let dx = (cx - px).abs();
                                let dy = (cy - py).abs();
                                if dx < 5.0 && dy < 5.0 {
                                    session.interaction.click = Some((cx, cy));
                                }
                            }
                            session.interaction.press_pos = None;
                        }
                    }
                }

                WindowEvent::CursorMoved { position, .. } => {
                    session.interaction.last_cursor =
                        Some((position.x, position.y));
                }

                WindowEvent::CursorLeft { .. } => {
                    session.interaction.last_cursor = None;
                    if session.last_hovered.is_some() {
                        let _ = session
                            .event_tx
                            .send(ViewerEvent::HoverCleared);
                        session.last_hovered = None;
                    }
                }


                WindowEvent::RedrawRequested => {
                    let now = std::time::Instant::now();
                    let dt =
                        now.duration_since(session.last_frame).as_secs_f32();
                    session.last_frame = now;
                    // Drive the scene's cursor from the viewer's transport: the
                    // viewer owns the clock, the scene is the document it plays.
                    let playing =
                        session.transport.lock().map(|t| t.playing).unwrap_or(false);
                    if playing {
                        session.jump = None;
                    }
                    if let Some(jump) = session.jump {
                        if let Ok(mut scene) = session.scene.lock() {
                            let cur = scene.cursor();
                            let next = jump.step(cur, dt);
                            // Seeking backward is silent; forward fires the
                            // events crossed, as playback would.
                            if next >= cur { scene.advance_to(next) } else { scene.seek(next) }
                            if next == jump.target {
                                session.jump = None;
                            }
                        }
                    } else if playing
                        && let Ok(mut scene) = session.scene.lock() {
                            let dur = scene.timeline_duration();
                            let step = dt * scene.time_scale();
                            let cur = scene.cursor();
                            let next = session
                                .transport
                                .lock()
                                .map(|mut t| t.advance(cur, step, dur))
                                .unwrap_or(cur);
                            scene.advance_to(next);
                        }

                    let w = gpu.surface_config.width as f32;
                    let h = gpu.surface_config.height as f32;
                    // Physical pixels per egui point: the window's scale
                    // factor times the UI zoom.
                    let scale = gpu.egui_ctx.pixels_per_point();

                    let egui_input =
                        gpu.egui_state.take_egui_input(&gpu.window);
                    gpu.egui_ctx.begin_pass(egui_input);
                    let screen_rect = gpu.egui_ctx.content_rect();

                    // Free camera: left-drag pans, wheel zooms, entering free
                    // mode. The override is applied before extraction so the
                    // scene renders the free view; end() restores the scripted
                    // camera below. Skip input over egui widgets (scrubber etc.).
                    let scripted = if session.view_3d {
                        None
                    } else if let Ok(mut scene) = session.scene.lock() {
                        if !gpu.egui_ctx.is_pointer_over_egui() {
                            session.freecam.input_egui(
                                &gpu.egui_ctx,
                                screen_rect,
                                egui::PointerButton::Primary,
                                &scene,
                            );
                        }
                        session.freecam.begin(&mut scene)
                    } else {
                        None
                    };

                    let Ok(guard) = session.scene.lock() else {
                        // Poisoned mutex: mark the session dead and bail out of
                        // rendering. The next event will see !alive and
                        // close_session() via the check at the top of this fn.
                        log::error!("viewer: scene mutex poisoned, closing window");
                        session.alive.store(false, Ordering::Relaxed);
                        gpu.window.request_redraw();
                        return;
                    };
                    let scene_bg = *guard.background();
                    let frame_data = if session.view_3d {
                        // The orbit takes its input here, before the panels,
                        // like the 2D free camera above.
                        let mut data = RenderData3d::extract(&guard);
                        if !gpu.egui_ctx.is_pointer_over_egui() {
                            session.orbit.input_egui(&gpu.egui_ctx, screen_rect);
                        }
                        let aspect = w / h.max(1.0);
                        let camera = session.orbit.frame(&guard, &data, aspect);
                        data.lines.extend(session.orbit.guides(&camera, scene_bg, aspect));
                        session.camera_3d = Some(camera);
                        let full = (glam::Vec2::ZERO, glam::Vec2::new(w, h));
                        let hud = RenderData::hud_only(&guard, w, h, session.hud_area.unwrap_or(full));
                        FrameData::Solid(data, camera, hud)
                    } else {
                        session.camera_3d = None;
                        let full = (glam::Vec2::ZERO, glam::Vec2::new(w, h));
                        let area = session.hud_area.unwrap_or(full);
                        FrameData::Flat(RenderData::extract_with_hud_area(&guard, w, h, area))
                    };
                    drop(guard);

                    // The scene lock is released between widgets so a
                    // contended frame still draws whatever it can; the
                    // next frame retries what was skipped.
                    if let Some(hook) = session.ui_hook.as_ref()
                        && let Ok(mut scene) = session.scene.lock() {
                            hook(&gpu.egui_ctx, &mut scene);
                        }
                    let (playing, speed) =
                        session.transport.lock().map(|t| (t.playing, t.speed)).unwrap_or((false, 1.0));
                    if let Ok(mut scene) = session.scene.lock() {
                        chrome::follow_background(&gpu.egui_ctx, scene.background());
                        let cursor_physical =
                            session.interaction.last_cursor;
                        let mut actions = Vec::new();

                        // Pick once per frame with the camera this frame
                        // draws, so what is hovered, ringed and clicked is
                        // what is on screen.
                        let slop = PICK_SLOP * scale;
                        let pick_at = |(x, y): (f64, f64)| {
                            hits_under(&scene, session.camera_3d.as_ref(), (x as f32, y as f32), (w, h), slop)
                        };
                        let picked = cursor_physical.map(pick_at);
                        let under = picked
                            .as_ref()
                            .filter(|_| !gpu.egui_ctx.is_pointer_over_egui())
                            .map_or(&[][..], |(_, hits)| hits.as_slice());
                        let hovered = under.first().copied().filter(|_| !session.interaction.dragging);
                        let selection_under = matches!(
                            session.selected,
                            Some(inspector::Selection::Entity(e)) if under.contains(&e)
                        );
                        if hovered != session.last_hovered {
                            let _ = session.event_tx.send(match hovered {
                                Some(entity) => ViewerEvent::EntityHovered(entity),
                                None => ViewerEvent::HoverCleared,
                            });
                            session.last_hovered = hovered;
                        }
                        if let Some(at) = session.interaction.click.take() {
                            let (world, hits) = pick_at(at);
                            // Clicking the selection again takes the next
                            // entity under the pointer: the trap beneath an
                            // atom, the atom behind another in 3D.
                            let current = match session.selected {
                                Some(inspector::Selection::Entity(e)) => hits.iter().position(|h| *h == e),
                                _ => None,
                            };
                            let hit = current.map_or(hits.first(), |k| hits.get((k + 1) % hits.len())).copied();
                            session.selected = hit.map(inspector::Selection::Entity);
                            let event = match (hit, world) {
                                (Some(hit), _) => Some(ViewerEvent::EntityClicked(hit)),
                                (None, Some(w)) => Some(ViewerEvent::BackgroundClicked { world_x: w.x, world_y: w.y }),
                                (None, None) => None,
                            };
                            if let Some(event) = event {
                                let _ = session.event_tx.send(event);
                            }
                        }

                        // Outer-first, like the web player's grid: the lanes
                        // span the bottom, the transport sits over them, the
                        // inspector takes the right of what is left, and the
                        // context line and the rulers hug the view.
                        let mut op = match session.selected {
                            Some(inspector::Selection::Op(l, j)) => Some((l, j)),
                            _ => None,
                        };
                        let before = op;
                        gpu.egui_ctx.root_ui(|root| {
                            if let Some(t) = session.gantt.show(root, &scene, playing, &mut op) {
                                actions.push(Action::Seek(t));
                            }
                        });
                        if op != before {
                            actions.push(Action::Select(op.map(|(l, j)| inspector::Selection::Op(l, j))));
                        }
                        if scene.has_timeline() {
                            gpu.egui_ctx.root_ui(|root| {
                                actions.extend(draw_transport(root, &scene, playing, speed));
                            });
                        }
                        if session.show_inspector {
                            let hud = !scene.hud().is_empty();
                            let action = gpu.egui_ctx.root_ui(|root| {
                                inspector::show(
                                    root,
                                    &scene,
                                    &mut session.inspector_tab,
                                    session.selected,
                                    inspector::Display {
                                        hud,
                                        lanes: &mut session.gantt.visible,
                                        rulers: &mut session.show_rulers,
                                        context_line: &mut session.show_status_bar,
                                        view_3d: &mut session.view_3d,
                                    },
                                )
                            });
                            actions.extend(action.map(|a| match a {
                                inspector::Action::Seek(t) => Action::Seek(t),
                                inspector::Action::Select(s) => Action::Select(s),
                                inspector::Action::ToggleHud => Action::ToggleHud,
                            }));
                        }
                        if session.show_status_bar {
                            let cursor = picked.as_ref().map(|(world, _)| (*world, hovered));
                            let toggles = Toggles {
                                view_3d: session.view_3d,
                                lanes: (!scene.gantt().is_empty()).then_some(session.gantt.visible),
                                inspector: session.show_inspector,
                                help: session.help_open,
                            };
                            gpu.egui_ctx.root_ui(|root| {
                                actions.extend(draw_context_line(root, &scene, cursor, toggles, session.show_mark));
                            });
                        }
                        if session.show_rulers
                            && !session.view_3d
                            && matches!(
                                scene.camera().mode,
                                CameraMode::Orthographic { .. }
                            )
                        {
                            gpu.egui_ctx.root_ui(|root| {
                                draw_rulers(
                                    root,
                                    &scene,
                                    cursor_physical,
                                    w,
                                    h,
                                    scale,
                                );
                            });
                        }
                        let selected = match session.selected {
                            Some(inspector::Selection::Entity(e)) => Some(e),
                            _ => None,
                        };
                        draw_marks(
                            &gpu.egui_ctx,
                            &scene,
                            session.camera_3d.as_ref(),
                            screen_rect,
                            Marks { hovered, selection_under, selected, tag: !session.show_inspector },
                        );
                        // Hold Alt to name every element beside it.
                        draw_entity_labels(&gpu.egui_ctx, &scene, screen_rect);
                        if session.help_open {
                            session.help_open = draw_shortcuts(&gpu.egui_ctx);
                        }
                        if session.about_open {
                            session.about_open = draw_about(&gpu.egui_ctx);
                        }

                        for action in actions {
                            match action {
                                Action::TogglePlay => {
                                    if let Ok(mut tr) = session.transport.lock() {
                                        tr.play_pause(&mut scene);
                                    }
                                }
                                Action::Seek(t) => {
                                    session.jump = None;
                                    if let Ok(mut tr) = session.transport.lock() {
                                        tr.playing = false;
                                    }
                                    scene.seek(t);
                                }
                                Action::Step(forward) => {
                                    if let Some(jump) = step_target(&scene, session.jump, forward) {
                                        session.jump = Some(jump);
                                        if let Ok(mut tr) = session.transport.lock() {
                                            tr.playing = false;
                                        }
                                    }
                                }
                                Action::Speed(v) => {
                                    if let Ok(mut tr) = session.transport.lock() {
                                        tr.speed = v;
                                    }
                                }
                                Action::Select(s) => session.selected = s,
                                Action::ToggleHud => toggle_hud(&mut scene, &mut session.hidden_hud),
                                Action::ToggleView => session.view_3d = !session.view_3d,
                                Action::ToggleLanes => session.gantt.visible = !session.gantt.visible,
                                Action::ToggleInspector => session.show_inspector = !session.show_inspector,
                                Action::ToggleHelp => session.help_open = !session.help_open,
                                Action::ToggleAbout => session.about_open = !session.about_open,
                            }
                        }
                    }

                    // What the panels left uncovered, for next frame's HUD. The
                    // panels keep their size, so a frame of lag is invisible.
                    let visible = gpu
                        .egui_ctx
                        .root_ui(|ui| ui.available_rect_before_wrap());
                    session.hud_area = Some((
                        glam::Vec2::new(visible.min.x, visible.min.y) * scale,
                        glam::Vec2::new(visible.max.x, visible.max.y) * scale,
                    ));

                    // Not gated on `view_3d`: a 3D toggle from the chrome
                    // flips it mid-frame, after `begin` swapped the free camera in.
                    if let Ok(mut scene) = session.scene.lock() {
                        session.freecam.end_clipped(
                            &gpu.egui_ctx,
                            screen_rect,
                            visible,
                            &mut scene,
                            scripted,
                        );
                    }
                    match &frame_data {
                        FrameData::Flat(_) => session.freecam.floating_return(&gpu.egui_ctx, visible),
                        FrameData::Solid(_, camera, _) => {
                            session.orbit.gizmo(&gpu.egui_ctx, visible, camera);
                        }
                    }

                    let mut egui_output = gpu.egui_ctx.end_pass();
                    gpu.egui_state.handle_platform_output(
                        &gpu.window,
                        egui_output.platform_output,
                    );
                    let egui_prims = gpu.egui_ctx.tessellate(
                        egui_output.shapes,
                        gpu.egui_ctx.pixels_per_point(),
                    );
                    let screen = egui_wgpu::ScreenDescriptor {
                        size_in_pixels: [
                            gpu.surface_config.width,
                            gpu.surface_config.height,
                        ],
                        pixels_per_point: gpu.egui_ctx.pixels_per_point(),
                    };

                    // Drain the deltas: egui asserts that none are dropped
                    // unapplied. Textures to free wait until after this frame
                    // renders, since its shapes may still use them.
                    let to_free = std::mem::take(&mut egui_output.textures_delta.free);
                    for (id, deltas) in egui_output.textures_delta.set.drain() {
                        for delta in &deltas {
                            gpu.egui_renderer.update_texture(
                                &gpu.device,
                                &gpu.queue,
                                id,
                                delta,
                            );
                        }
                    }
                    {
                        let mut enc = gpu
                            .device
                            .create_command_encoder(&Default::default());
                        gpu.egui_renderer.update_buffers(
                            &gpu.device,
                            &gpu.queue,
                            &mut enc,
                            &egui_prims,
                            &screen,
                        );
                        gpu.queue.submit([enc.finish()]);
                    }

                    let frame = match gpu.surface.get_current_texture() {
                        wgpu::CurrentSurfaceTexture::Success(f)
                        | wgpu::CurrentSurfaceTexture::Suboptimal(f) => f,
                        wgpu::CurrentSurfaceTexture::Outdated
                        | wgpu::CurrentSurfaceTexture::Lost => {
                            gpu.surface.configure(
                                &gpu.device,
                                &gpu.surface_config,
                            );
                            for id in &to_free {
                                gpu.egui_renderer.free_texture(id);
                            }
                            gpu.window.request_redraw();
                            return;
                        }
                        other => {
                            log::error!("surface error: {other:?}");
                            for id in &to_free {
                                gpu.egui_renderer.free_texture(id);
                            }
                            return;
                        }
                    };

                    let view = frame.texture.create_view(
                        &wgpu::TextureViewDescriptor::default(),
                    );

                    let clear = atomdance_render::clear_color(scene_bg);

                    match &frame_data {
                        FrameData::Flat(data) => gpu.renderer.render_frame(
                            &gpu.device,
                            &gpu.queue,
                            data,
                            &session.draw_mode,
                            &view,
                            clear,
                        ),
                        FrameData::Solid(data, camera, hud) => {
                            let renderer = gpu.renderer_3d.get_or_insert_with(|| {
                                Renderer3d::new(&gpu.device, gpu.surface_config.format, 4)
                            });
                            renderer.render(
                                &gpu.device,
                                &gpu.queue,
                                data,
                                camera,
                                &view,
                                gpu.surface_config.width,
                                gpu.surface_config.height,
                            );
                            // The HUD is laid out on the screen through the 2D
                            // camera, so the 2D renderer draws it on top.
                            gpu.hud_renderer
                                .get_or_insert_with(|| SceneRenderer::new(&gpu.device, gpu.surface_config.format))
                                .render_over(&gpu.device, &gpu.queue, hud, &view);
                        }
                    }

                    // egui-wgpu requires RenderPass<'static>; boxed encoder satisfies the lifetime.
                    let encoder = gpu
                        .device
                        .create_command_encoder(&Default::default());
                    let mut encoder = Box::new(encoder);
                    let encoder_ptr: *mut wgpu::CommandEncoder = &raw mut *encoder;
                    let encoder_ref: &'static mut wgpu::CommandEncoder =
                        unsafe { &mut *encoder_ptr };
                    let mut pass = encoder_ref.begin_render_pass(
                        &wgpu::RenderPassDescriptor {
                            label: Some("egui"),
                            color_attachments: &[Some(
                                wgpu::RenderPassColorAttachment {
                                    view: &view,
                                    depth_slice: None,
                                    resolve_target: None,
                                    ops: wgpu::Operations {
                                        load: wgpu::LoadOp::Load,
                                        store: wgpu::StoreOp::Store,
                                    },
                                },
                            )],
                            depth_stencil_attachment: None,
                            timestamp_writes: None,
                            occlusion_query_set: None,
                            multiview_mask: None,
                        },
                    );
                    gpu.egui_renderer
                        .render(&mut pass, &egui_prims, &screen);
                    drop(pass);
                    gpu.queue.submit([(*encoder).finish()]);

                    for id in &to_free {
                        gpu.egui_renderer.free_texture(id);
                    }

                    gpu.queue.present(frame);
                    gpu.window.request_redraw();
                }

                _ => {}
            }
        }

        if close_requested {
            self.close_session();
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

// Fast playback of an instruction step: the cursor moves toward `target` at
// `rate` scene units per wall-clock second, then stops there.
#[derive(Debug, Clone, Copy)]
struct Jump {
    target: f32,
    rate: f32,
}

// A step plays at this multiple of normal speed…
const JUMP_SPEED: f32 = 5.0;
// …but never takes longer than this many seconds, so long gaps stay quick.
const JUMP_MAX_SECS: f32 = 1.0;

impl Jump {
    fn new(from: f32, target: f32, time_scale: f32) -> Self {
        let rate = (JUMP_SPEED * time_scale).max((target - from).abs() / JUMP_MAX_SECS);
        Self { target, rate }
    }

    // The cursor after `dt` wall-clock seconds, landing exactly on `target`.
    fn step(&self, cursor: f32, dt: f32) -> f32 {
        let d = self.rate * dt;
        if cursor < self.target {
            (cursor + d).min(self.target)
        } else {
            (cursor - d).max(self.target)
        }
    }
}

// Pause and play out to the previous or next instruction start. A press during
// a step continues from that step's target, so repeated presses chain.
fn step_instruction(session: &mut ViewerSession, forward: bool) {
    let Ok(scene) = session.scene.lock() else { return };
    if let Some(jump) = step_target(&scene, session.jump, forward) {
        drop(scene);
        session.jump = Some(jump);
        if let Ok(mut transport) = session.transport.lock() {
            transport.playing = false;
        }
    }
}

// The step to the previous or next instruction from `jump`'s target, or from
// the cursor when no step is under way.
fn step_target(scene: &Scene, jump: Option<Jump>, forward: bool) -> Option<Jump> {
    let from = jump.map_or(scene.cursor(), |j| j.target);
    let target = if forward { scene.next_instruction(from) } else { scene.prev_instruction(from) }?;
    Some(Jump::new(scene.cursor(), target, scene.time_scale()))
}

// What the chrome asks the viewer to do this frame. Collected while the scene
// is locked and applied once the panels are drawn.
enum Action {
    TogglePlay,
    Seek(f32),
    Step(bool),
    Speed(f32),
    Select(Option<inspector::Selection>),
    ToggleHud,
    ToggleView,
    ToggleLanes,
    ToggleInspector,
    ToggleHelp,
    ToggleAbout,
}

const SPEEDS: [f32; 5] = [0.25, 0.5, 1.0, 2.0, 4.0];

// Instruction starts, as ticks on the scrub bar. Capped: past a few hundred
// they merge into a solid band anyway.
fn instruction_marks(scene: &Scene) -> Vec<f32> {
    let mut marks = scene.instruction_starts();
    marks.retain(|&t| t > 0.0);
    marks.truncate(400);
    marks
}

// The transport row: step back, play, step forward, the time, the scrub bar
// and the speed presets.
fn draw_transport(root: &mut egui::Ui, scene: &Scene, playing: bool, speed: f32) -> Vec<Action> {
    use chrome::Icon;
    let p = chrome::palette(root.ctx());
    let mut out = Vec::new();
    egui::Panel::bottom("transport")
        .exact_size(44.0)
        .resizable(false)
        .frame(egui::Frame::NONE.fill(p.panel).inner_margin(egui::Margin::symmetric(12, 0)))
        .show(root, |ui| {
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if chrome::icon_button(ui, Icon::StepBack, false, "Previous instruction  ( , )", 28.0).clicked() {
                    out.push(Action::Step(false));
                }
                if chrome::play_button(ui, playing, "Play / pause  (Space)").clicked() {
                    out.push(Action::TogglePlay);
                }
                if chrome::icon_button(ui, Icon::StepForward, false, "Next instruction  ( . )", 28.0).clicked() {
                    out.push(Action::Step(true));
                }
                ui.add_space(10.0);
                let (t, duration) = (scene.cursor(), scene.timeline_duration());
                // Monospace, so the row does not shift as the digits change.
                ui.label(egui::RichText::new(scene.format_time(t, 2)).monospace().size(13.0).color(p.text));
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(format!("/ {}", scene.format_time(duration, 2)))
                        .monospace()
                        .size(12.0)
                        .color(p.text3),
                );
                ui.add_space(12.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let active = SPEEDS.iter().position(|v| (v - speed).abs() < 1e-3);
                    let labels = ["0.25×", "0.5×", "1×", "2×", "4×"];
                    if let Some(i) = chrome::segments(ui, &labels, active, "Playback speed  (↑ ↓)") {
                        out.push(Action::Speed(SPEEDS[i]));
                    }
                    ui.add_space(12.0);
                    let marks = instruction_marks(scene);
                    let width = ui.available_width();
                    if let Some(t) = chrome::scrub(ui, t, duration, &marks, width) {
                        out.push(Action::Seek(t));
                    }
                });
            });
        });
    out
}
/// How far from an entity's edge, in points, a click or hover still finds it.
const PICK_SLOP: f32 = 6.0;

/// What is under the cursor at physical pixel `at` of a `size` view: the
/// point on the scene's plane (`z = 0` in 3D, where the ray may miss it) and
/// the entities there, best match first. 2D picks within `slop` physical
/// pixels of an entity's edge, whatever the zoom; 3D picks what the ray hits,
/// nearest the eye first. `camera_3d` is the 3D view's camera, `None` in 2D.
fn hits_under(
    scene: &Scene,
    camera_3d: Option<&Camera3d>,
    at: (f32, f32),
    size: (f32, f32),
    slop: f32,
) -> (Option<glam::Vec2>, Vec<EntityRef>) {
    match camera_3d {
        Some(camera) => match pick3d::Ray::through(camera, at.0, at.1, size.0, size.1) {
            Some(ray) => (ray.on_plane(0.0).map(|p| p.truncate()), pick3d::pick(scene, &ray)),
            None => (None, Vec::new()),
        },
        None => {
            let world = scene.screen_to_world(at.0, at.1, size.0, size.1);
            let radius = scene.screen_to_world(at.0 + slop, at.1, size.0, size.1).distance(world);
            (Some(world), scene.pick(world, radius).into_iter().map(|h| h.entity).collect())
        }
    }
}

// Which view toggles are on, for the context line's buttons. `lanes` is
// `None` when the scene has no chart.
#[derive(Clone, Copy)]
struct Toggles {
    view_3d: bool,
    lanes: Option<bool>,
    inspector: bool,
    help: bool,
}

/// The context line across the top of the view: the mark, scene counts and
/// the view on the left; on the right the entity and world coordinates under
/// the cursor, then the view toggles. `cursor` is [`hits_under`]'s answer,
/// `None` when the cursor is outside the window.
fn draw_context_line(
    root: &mut egui::Ui,
    scene: &Scene,
    cursor: Option<(Option<glam::Vec2>, Option<EntityRef>)>,
    toggles: Toggles,
    show_mark: bool,
) -> Vec<Action> {
    use chrome::Icon;
    let p = chrome::palette(root.ctx());
    let mut out = Vec::new();
    let margin = egui::Margin { left: 12, right: 4, top: 0, bottom: 0 };
    egui::Panel::top("context_line")
        .exact_size(28.0)
        .resizable(false)
        .frame(egui::Frame::NONE.fill(p.panel).inner_margin(margin))
        .show(root, |ui| {
            ui.horizontal_centered(|ui| {
                if show_mark {
                    let (rect, resp) = ui.allocate_exact_size(egui::Vec2::splat(16.0), egui::Sense::click());
                    chrome::paint_mark(ui.painter(), rect);
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("About AtomDance").clicked() {
                        out.push(Action::ToggleAbout);
                    }
                    ui.add_space(2.0);
                }
                let small = |text: String, color| egui::RichText::new(text).size(12.0).color(color);
                // The right side first; the counts then shorten into what is
                // left rather than run under it.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if chrome::icon_button(ui, Icon::Help, toggles.help, "Keyboard shortcuts  (?)", 24.0).clicked() {
                        out.push(Action::ToggleHelp);
                    }
                    if chrome::icon_button(ui, Icon::Inspector, toggles.inspector, "Inspector  (I)", 24.0).clicked() {
                        out.push(Action::ToggleInspector);
                    }
                    if let Some(on) = toggles.lanes
                        && chrome::icon_button(ui, Icon::Lanes, on, "Lanes  (G)", 24.0).clicked()
                    {
                        out.push(Action::ToggleLanes);
                    }
                    if chrome::icon_button(ui, Icon::Cube, toggles.view_3d, "3D view  (V)", 24.0).clicked() {
                        out.push(Action::ToggleView);
                    }
                    ui.add_space(10.0);
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if let Some((world, hit)) = cursor {
                        // In 3D the coordinates are where the cursor's ray
                        // meets the z = 0 plane.
                        let plane = if toggles.view_3d { "  (z = 0)" } else { "" };
                        let coords = match world {
                            Some(w) => format!("x {:+.3}  y {:+.3}{plane}", w.x, w.y),
                            None => "x –  y –".to_string(),
                        };
                        ui.label(egui::RichText::new(coords).monospace().size(11.0).color(p.text2));
                        if let Some(hit) = hit {
                            ui.add(egui::Label::new(small(describe_entity(scene, hit), p.text)).truncate());
                        }
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let view = if toggles.view_3d { "3D view" } else { "2D view" };
                        let counts = format!(
                            "{} atoms  ·  {} traps  ·  {} shapes  ·  {view}",
                            scene.atom_count(),
                            scene.trap_count(),
                            scene.shape_count(),
                        );
                        ui.add(egui::Label::new(small(counts, p.text2)).truncate());
                    });
                });
            });
        });
    out
}

/// What [`draw_marks`] outlines in the view.
struct Marks {
    hovered: Option<EntityRef>,
    /// The selection is among the entities under the pointer; the hovered
    /// one then gets no brackets of its own, only the pointing cursor.
    selection_under: bool,
    selected: Option<EntityRef>,
    /// Name the selection beside its ring, for when the inspector is hidden.
    tag: bool,
}

// An entity's outline on screen: a circle for atoms, traps and circles, a
// rectangle for rectangles.
enum Outline {
    Circle(egui::Pos2, f32),
    Rect(egui::Rect),
}

impl Outline {
    fn of(scene: &Scene, camera_3d: Option<&Camera3d>, entity: EntityRef, rect: egui::Rect) -> Option<Self> {
        let to_screen = |w: glam::Vec3| -> Option<egui::Pos2> {
            let s = match camera_3d {
                Some(camera) => {
                    let clip = camera.proj * camera.view * w.extend(1.0);
                    if clip.w <= 1e-6 {
                        return None;
                    }
                    let ndc = clip.truncate() / clip.w;
                    glam::Vec2::new((ndc.x + 1.0) * 0.5 * rect.width(), (1.0 - ndc.y) * 0.5 * rect.height())
                }
                None => scene.world_to_screen(w.truncate(), rect.width(), rect.height()),
            };
            Some(egui::pos2(rect.left() + s.x, rect.top() + s.y))
        };
        // Screen right, so a radius measured along it stays round in 3D.
        let right = camera_3d.map_or(glam::Vec3::X, |c| {
            let v = c.view;
            glam::Vec3::new(v.x_axis.x, v.y_axis.x, v.z_axis.x).normalize_or(glam::Vec3::X)
        });
        let circle = |pos: glam::Vec3, radius: f32| {
            let centre = to_screen(pos)?;
            let edge = to_screen(pos + right * radius)?;
            Some(Outline::Circle(centre, (edge - centre).length().max(4.0)))
        };
        match entity {
            EntityRef::Atom(id) => {
                let a = scene.atom(id).filter(|a| a.visible)?;
                // Frame the trap holding the atom too, so the marks clear its
                // ring instead of crossing it.
                let radius = scene
                    .traps()
                    .filter(|(_, t)| t.visible)
                    .map(|(_, t)| (scene.resolve_trap_style(t).radius, t.position.distance(a.position)))
                    .filter(|&(r, d)| d < r)
                    .map(|(r, d)| r + d)
                    .fold(scene.resolve_atom_style(a).radius, f32::max);
                circle(a.position, radius)
            }
            EntityRef::Trap(id) => scene.trap(id).filter(|t| t.visible).and_then(|t| circle(t.position, scene.resolve_trap_style(t).radius)),
            EntityRef::Shape(id) => {
                let s = scene.shape(id).filter(|s| s.visible && camera_3d.is_none())?;
                match &s.kind {
                    atomdance_scene::ShapeKind::Circle { center, radius } => circle(*center, *radius),
                    atomdance_scene::ShapeKind::Rect { min, max, .. } => {
                        Some(Outline::Rect(egui::Rect::from_two_pos(to_screen(*min)?, to_screen(*max)?)))
                    }
                    _ => None,
                }
            }
        }
    }

    // The box the corner brackets frame, `gap` points clear of the outline.
    fn frame(&self, gap: f32) -> egui::Rect {
        match *self {
            Outline::Circle(c, r) => egui::Rect::from_center_size(c, egui::Vec2::splat(2.0 * (r + gap))),
            Outline::Rect(r) => r.expand(gap),
        }
    }

    // Corner brackets around the outline, over a dark underlay so they read on
    // any scene colour. Brackets rather than a ring: a ring around an atom
    // lands on its trap's ring, while the corners stay clear of both.
    fn brackets(&self, painter: &egui::Painter, gap: f32, width: f32, color: egui::Color32, halo: egui::Color32) {
        let r = self.frame(gap);
        let len = (0.35 * r.width().min(r.height())).clamp(5.0, 14.0);
        let corners = [
            (r.left_top(), egui::vec2(1.0, 0.0), egui::vec2(0.0, 1.0)),
            (r.right_top(), egui::vec2(-1.0, 0.0), egui::vec2(0.0, 1.0)),
            (r.left_bottom(), egui::vec2(1.0, 0.0), egui::vec2(0.0, -1.0)),
            (r.right_bottom(), egui::vec2(-1.0, 0.0), egui::vec2(0.0, -1.0)),
        ];
        for (w, c) in [(width + 3.0, halo), (width, color)] {
            for (corner, h, v) in corners {
                painter.add(egui::Shape::line(vec![corner + h * len, corner, corner + v * len], egui::Stroke::new(w, c)));
            }
        }
    }

    // Where a tag beside the outline starts: right of it, centred.
    fn tag_anchor(&self) -> egui::Pos2 {
        match *self {
            Outline::Circle(..) | Outline::Rect(_) => self.frame(5.0).right_center() + egui::vec2(6.0, 0.0),
        }
    }
}

// Frame the hovered entity in quiet brackets and the selected one in the
// accent, clipped to the view, and point the cursor at anything clickable.
fn draw_marks(ctx: &egui::Context, scene: &Scene, camera_3d: Option<&Camera3d>, rect: egui::Rect, marks: Marks) {
    use atomdance_scene::{AtomRef, TrackId, TrapRef};
    let p = chrome::palette(ctx);
    let visible = ctx.root_ui(|ui| ui.available_rect_before_wrap());
    let painter = ctx.layer_painter(egui::LayerId::background()).with_clip_rect(visible);
    let halo = egui::Color32::from_black_alpha(if ctx.global_style().visuals.dark_mode { 140 } else { 60 });
    if let Some(entity) = marks.hovered {
        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        if !marks.selection_under
            && let Some(outline) = Outline::of(scene, camera_3d, entity, rect)
        {
            outline.brackets(&painter, 5.0, 1.5, p.text2, halo);
        }
    }
    let Some(entity) = marks.selected else { return };
    let Some(outline) = Outline::of(scene, camera_3d, entity, rect) else { return };
    outline.brackets(&painter, 5.0, 2.0, p.accent, halo);
    if marks.tag {
        let label = match entity {
            EntityRef::Atom(id) => scene.track_label(TrackId::Atom(AtomRef::Scene(id))),
            EntityRef::Trap(id) => scene.track_label(TrackId::Trap(TrapRef::Scene(id))),
            EntityRef::Shape(_) => return,
        };
        let galley = painter.layout_no_wrap(label, egui::FontId::proportional(11.0), chrome::ON_ACCENT);
        let tag = egui::Rect::from_min_size(
            outline.tag_anchor() - egui::vec2(0.0, 0.5 * galley.size().y + 2.0),
            galley.size() + egui::vec2(12.0, 4.0),
        );
        painter.rect_filled(tag, 3.0, p.accent_fill);
        painter.galley(tag.min + egui::vec2(6.0, 2.0), galley, chrome::ON_ACCENT);
    }
}

// Keyboard and mouse help, in groups of (keys, action).
const SHORTCUTS: [(&str, &[(&str, &str)]); 3] = [
    (
        "Playback",
        &[
            ("Space", "Play / pause"),
            ("← →", "Seek (Shift: 5 %)"),
            (", .", "Previous / next instruction"),
            ("↑ ↓", "Speed 2× / 0.5×"),
            ("R", "Rewind"),
            ("C", "Clear the timeline"),
        ],
    ),
    (
        "View",
        &[
            ("I", "Inspector"),
            ("G", "Lanes"),
            ("H", "HUD"),
            ("V", "2D / 3D view"),
            ("Alt", "Hold to name every element"),
            ("A", "Cycle anti-aliasing"),
            ("Ctrl + −", "UI size"),
            ("?", "This list"),
            ("Click", "Select; again for what lies beneath"),
            ("Esc", "Close a dialog, clear the selection, then close"),
        ],
    ),
    (
        "3D view",
        &[
            ("Middle drag", "Orbit (left drag too)"),
            ("Shift + middle", "Pan (right drag too)"),
            ("Wheel", "Zoom"),
            ("1 3 7", "Front / right / top (Ctrl: opposite)"),
            ("5", "Perspective / orthographic"),
            ("0", "Scene camera"),
            ("Home", "Frame all"),
        ],
    ),
];

// The shortcut list as a dialog. Returns whether it is still open.
fn draw_shortcuts(ctx: &egui::Context) -> bool {
    let p = chrome::palette(ctx);
    let mut open = true;
    egui::Window::new("Keyboard shortcuts")
        .id(egui::Id::unique("ad_viewer_shortcuts"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            ui.set_width(520.0);
            ui.columns(2, |cols| {
                for (i, (group, rows)) in SHORTCUTS.iter().enumerate() {
                    let ui = &mut cols[if i == 0 { 0 } else { 1 }];
                    chrome::section(ui, group);
                    for (keys, what) in rows.iter() {
                        ui.horizontal(|ui| {
                            let cap = egui::Frame::NONE
                                .fill(p.panel)
                                .stroke(egui::Stroke::new(1.0, p.border_strong))
                                .corner_radius(4)
                                .inner_margin(egui::Margin::symmetric(5, 1));
                            ui.add_sized([96.0, 18.0], |ui: &mut egui::Ui| {
                                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                                    cap.show(ui, |ui| ui.label(egui::RichText::new(*keys).size(11.0).color(p.text2)));
                                })
                                .response
                            });
                            ui.label(egui::RichText::new(*what).size(12.0));
                        });
                    }
                    ui.add_space(10.0);
                }
            });
        });
    open
}

// The About dialog, opened from the mark. Returns whether it is still open.
fn draw_about(ctx: &egui::Context) -> bool {
    let p = chrome::palette(ctx);
    let mut open = true;
    egui::Window::new("About")
        .id(egui::Id::unique("ad_viewer_about"))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            ui.set_width(360.0);
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(56.0), egui::Sense::hover());
                chrome::paint_mark(ui.painter(), rect);
                ui.add_space(6.0);
                ui.vertical(|ui| {
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("AtomDance Viewer").size(16.0).strong().color(p.text));
                    ui.label(egui::RichText::new(concat!("Version ", env!("CARGO_PKG_VERSION"))).size(12.0).color(p.text3));
                });
            });
            ui.add_space(10.0);
            ui.label("Plays and inspects AtomDance scenes: traps, atoms, shapes and their schedule, drawn by the AtomDance renderer.");
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Developed by").size(12.0).color(p.text3));
                ui.hyperlink_to("QPerfect", "https://qperfect.io");
            });
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new("© 2026 QPerfect. The QPerfect name and logo are trademarks of QPerfect.")
                    .size(11.0)
                    .color(p.text3),
            );
        });
    open
}

fn describe_entity(scene: &Scene, entity: EntityRef) -> String {
    use atomdance_scene::{ShapeKind, TrapKind};
    match entity {
        EntityRef::Atom(id) => {
            let Some(a) = scene.atom(id) else {
                return "atom: <gone>".into();
            };
            let p = a.position;
            match a.style.label.as_ref() {
                Some(l) => format!(
                    "atom '{}' @ ({:+.3}, {:+.3}, {:+.3})",
                    l.text, p.x, p.y, p.z
                ),
                None => format!(
                    "atom @ ({:+.3}, {:+.3}, {:+.3})",
                    p.x, p.y, p.z
                ),
            }
        }
        EntityRef::Trap(id) => {
            let Some(t) = scene.trap(id) else {
                return "trap: <gone>".into();
            };
            let p = t.position;
            let kind = match t.kind {
                TrapKind::Static => "static",
                TrapKind::Dynamic => "dynamic",
            };
            match t.style.label.as_ref() {
                Some(l) => format!(
                    "trap '{}' ({kind}) @ ({:+.3}, {:+.3}, {:+.3})",
                    l.text, p.x, p.y, p.z
                ),
                None => format!(
                    "trap ({kind}) @ ({:+.3}, {:+.3}, {:+.3})",
                    p.x, p.y, p.z
                ),
            }
        }
        EntityRef::Shape(id) => {
            let Some(s) = scene.shape(id) else {
                return "shape: <gone>".into();
            };
            let kind = match &s.kind {
                ShapeKind::Rect { .. } => "rect",
                ShapeKind::Circle { .. } => "circle",
                ShapeKind::Polygon { .. } => "polygon",
                ShapeKind::Line { .. } => "line",
                ShapeKind::Text { .. } => "text",
                ShapeKind::Arrow { .. } => "arrow",
            };
            match s.style.label.as_ref() {
                Some(l) => format!("shape ({kind}) '{l}'"),
                None => format!("shape ({kind})"),
            }
        }
    }
}

// Hold Alt to name every visible element beside it — atoms, traps/tweezers, AOD
// spots, and waypoints — the same quick read the composer offers (labels come
// from `Scene::track_label`, so a named entity shows its name, otherwise its
// "type id"). Chips are laid out to avoid overprinting when elements share a
// spot.
fn draw_entity_labels(ctx: &egui::Context, scene: &Scene, rect: egui::Rect) {
    use atomdance_scene::{AtomRef, SceneObject, TrackId, TrapRef};
    if !ctx.input(|i| i.modifiers.alt) {
        return;
    }
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("ad_viewer_alt_labels"),
    ));
    let font = egui::FontId::proportional(11.0);
    let white = egui::Color32::WHITE;
    let to_screen = |w: glam::Vec2| {
        let s = scene.world_to_screen(w, rect.width(), rect.height());
        egui::pos2(rect.left() + s.x, rect.top() + s.y)
    };

    // (screen position, laid-out text) for every label to place.
    let mut labels: Vec<(egui::Pos2, std::sync::Arc<egui::Galley>)> = Vec::new();
    for (id, atom) in scene.atoms() {
        if atom.visible {
            let g = painter.layout_no_wrap(scene.track_label(TrackId::Atom(AtomRef::Scene(id))), font.clone(), white);
            labels.push((to_screen(atom.position.truncate()), g));
        }
    }
    for (id, trap) in scene.traps() {
        if trap.visible {
            let g = painter.layout_no_wrap(scene.track_label(TrackId::Trap(TrapRef::Scene(id))), font.clone(), white);
            labels.push((to_screen(trap.position.truncate()), g));
        }
    }
    // AOD spots: array name + [x,y] tone indices. spot_positions runs x-outer,
    // y-inner, so spot k is tone (k / rows, k % rows).
    for (id, aod) in scene.aods() {
        if !aod.visible {
            continue;
        }
        let name = scene.track_label(TrackId::Aod(id));
        let rows = aod.y_tones.len();
        for (k, pos) in aod.spot_positions().iter().enumerate() {
            let g = painter.layout_no_wrap(format!("{name} [{},{}]", k / rows, k % rows), font.clone(), white);
            labels.push((to_screen(pos.truncate()), g));
        }
    }
    for (_, wp) in scene.waypoints() {
        let g = painter.layout_no_wrap(wp.label(), font.clone(), white);
        labels.push((to_screen(wp.position.truncate()), g));
    }

    // Resolve overlaps, then draw each chip at its placed rect.
    let pad = egui::vec2(4.0, 2.0);
    let chips: Vec<(egui::Pos2, egui::Vec2)> = labels.iter().map(|(a, g)| (*a, g.size() + pad * 2.0)).collect();
    for ((_, galley), bubble) in labels.into_iter().zip(place_label_chips(&chips)) {
        painter.rect_filled(bubble, 3.0, egui::Color32::from_rgba_unmultiplied(20, 20, 25, 210));
        painter.galley(bubble.min + pad, galley, white);
    }
}

// Greedy placement for the hold-Alt name chips: each starts up-right of its
// element and slides down until it clears every chip already placed, so
// co-located elements stack instead of overprinting. Topmost anchors first.
// ponytail: O(n²) overlap scan, fine for viewer scenes; a spatial index would
// only matter in the thousands.
fn place_label_chips(chips: &[(egui::Pos2, egui::Vec2)]) -> Vec<egui::Rect> {
    let mut order: Vec<usize> = (0..chips.len()).collect();
    order.sort_by(|&a, &b| chips[a].0.y.total_cmp(&chips[b].0.y));
    let gap = 2.0;
    let mut out = vec![egui::Rect::NOTHING; chips.len()];
    let mut placed: Vec<egui::Rect> = Vec::new();
    for i in order {
        let (anchor, size) = chips[i];
        let mut min = egui::pos2(anchor.x + 8.0, anchor.y - 8.0 - size.y);
        while let Some(hit) = placed.iter().find(|r| r.intersects(egui::Rect::from_min_size(min, size))) {
            min.y = hit.max.y + gap;
        }
        let r = egui::Rect::from_min_size(min, size);
        out[i] = r;
        placed.push(r);
    }
    out
}

// Rulers
//
// Four thin egui panels hugging the scene viewport.  Side rulers are added
// first so they span the full vertical height; top and bottom rulers slot
// in between them.  The ruler position → world conversion uses
// `screen_to_world` against the full wgpu surface (since the scene is
// rendered to the full window regardless of overlay panels).

const X_RULER_THICKNESS: f32 = 22.0;
// Side rulers are wider than top/bottom because their labels are rotated
// 90° to read along the axis, so the (originally) text-width direction now
// occupies the ruler's perpendicular dimension.
const Y_RULER_THICKNESS: f32 = 34.0;
const RULER_MAJOR_LEN: f32 = 7.0;
const RULER_MINOR_LEN: f32 = 3.0;
const RULER_MINOR_DIVS: u32 = 5;
const RULER_LABEL_PAD: f32 = 4.0;

fn draw_rulers(
    root: &mut egui::Ui,
    scene: &Scene,
    cursor_physical: Option<(f64, f64)>,
    surface_w: f32,
    surface_h: f32,
    scale: f32,
) {
    // Zero-margin frame so `ui.max_rect()` covers the full panel and
    // `painter_at(rect)` doesn't clip our rotated labels.  The panel fill
    // still comes from the ruler-bg rect we paint ourselves.
    let p = chrome::palette(root.ctx());
    let ruler_frame = egui::Frame::NONE
        .fill(p.panel)
        .inner_margin(egui::Margin::ZERO);

    // (panel, vertical ruler, on the side nearest the origin)
    let panels = [
        (egui::Panel::left("ruler_left"), true, true),
        (egui::Panel::right("ruler_right"), true, false),
        (egui::Panel::top("ruler_top"), false, true),
        (egui::Panel::bottom("ruler_bottom"), false, false),
    ];
    for (panel, vertical, near) in panels {
        panel
            .exact_size(if vertical { Y_RULER_THICKNESS } else { X_RULER_THICKNESS })
            .resizable(false)
            .show_separator_line(false)
            .frame(ruler_frame)
            .show(root, |ui| {
                draw_ruler(ui, scene, surface_w, surface_h, scale, cursor_physical, vertical, near);
            });
    }
}

/// One ruler: world x along the top or bottom edge, world y (`vertical`) along
/// the left or right; `near` picks the top or left one. Ticks grow from the
/// edge that faces the scene.
#[allow(clippy::too_many_arguments)]
fn draw_ruler(
    ui: &mut egui::Ui,
    scene: &Scene,
    surface_w: f32,
    surface_h: f32,
    scale: f32,
    cursor_physical: Option<(f64, f64)>,
    vertical: bool,
    near: bool,
) {
    let rect = ui.max_rect();
    let p = chrome::palette(ui.ctx());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, p.panel);

    // Work in (along, across) the ruler and map back to screen x/y.
    let pt = |along: f32, across: f32| if vertical { egui::pos2(across, along) } else { egui::pos2(along, across) };
    let along = |v: egui::Vec2| if vertical { v.y } else { v.x };
    let world_along = |w: glam::Vec2| if vertical { w.y } else { w.x };
    let (lo, hi) = if vertical { (rect.min.y, rect.max.y) } else { (rect.min.x, rect.max.x) };
    let (across_min, across_max) = if vertical { (rect.min.x, rect.max.x) } else { (rect.min.y, rect.max.y) };

    // Ticks project from the line through the camera centre; perspective
    // cameras get no ticks.
    if let CameraMode::Orthographic { center, .. } = scene.camera().mode {
        // World coordinate under a ruler position, across the middle of the view.
        let world_at = |a: f32| {
            let (x, y) = if vertical { (surface_w * 0.5, a * scale) } else { (a * scale, surface_h * 0.5) };
            world_along(scene.screen_to_world(x, y, surface_w, surface_h))
        };
        let (a, b) = (world_at(lo), world_at(hi));
        let (w_min, w_max) = (a.min(b), a.max(b));
        let span = w_max - w_min;
        if span.is_finite() && span > 0.0 {
            let to_px = |w: f32| {
                let world = if vertical { glam::Vec2::new(center.x, w) } else { glam::Vec2::new(w, center.y) };
                let s = scene.world_to_screen(world, surface_w, surface_h) / scale;
                along(egui::vec2(s.x, s.y))
            };
            let major_step = nice_step(span / 8.0, Round::Nearest);
            let minor_step = major_step / RULER_MINOR_DIVS as f32;
            let decimals = decimals_for_step(major_step);
            let baseline = if near { across_max } else { across_min };
            // Into the ruler, away from the scene.
            let inward: f32 = if near { -1.0 } else { 1.0 };

            for (step, len, width, color, cap, labels) in [
                (minor_step, RULER_MINOR_LEN, 1.0, p.text3, 2000, false),
                (major_step, RULER_MAJOR_LEN, 1.2, p.text2, 500, true),
            ] {
                let first = (w_min / step).ceil() * step;
                for w in (0..cap).map(|i| first + i as f32 * step).take_while(|&w| w <= w_max) {
                    let px = to_px(w);
                    if !(lo..=hi).contains(&px) {
                        continue;
                    }
                    painter.line_segment([pt(px, baseline), pt(px, baseline + inward * len)], egui::Stroke::new(width, color));
                    if !labels {
                        continue;
                    }
                    let label = format_tick(w, decimals);
                    let font = egui::FontId::proportional(10.0);
                    if vertical {
                        // Rotated 90° CCW to read bottom-to-top along the
                        // ruler, pivoting on the text's centre.
                        let galley = painter.layout_no_wrap(label, font, p.text2);
                        let offset = RULER_MAJOR_LEN + RULER_LABEL_PAD + galley.size().y * 0.5;
                        let center_x = if near { rect.max.x - offset } else { rect.min.x + offset };
                        let shape = egui::epaint::TextShape::new(egui::pos2(center_x, px), galley, p.text2)
                            .with_angle_and_anchor(-std::f32::consts::FRAC_PI_2, egui::Align2::CENTER_CENTER);
                        painter.add(shape);
                    } else {
                        let (y, anchor) = if near {
                            (rect.min.y + RULER_LABEL_PAD * 0.5, egui::Align2::CENTER_TOP)
                        } else {
                            (rect.max.y - RULER_LABEL_PAD * 0.5, egui::Align2::CENTER_BOTTOM)
                        };
                        painter.text(egui::pos2(px, y), anchor, label, font, p.text2);
                    }
                }
            }
        }
    }

    // Cursor indicator
    if let Some((cx, cy)) = cursor_physical {
        let px = if vertical { cy } else { cx } as f32 / scale;
        if (lo..=hi).contains(&px) {
            painter.line_segment([pt(px, across_min), pt(px, across_max)], egui::Stroke::new(1.0, p.accent));
        }
    }
}

// Hide the scene's HUD, or bring back the one hidden earlier. A scene without
// a HUD gets the full default one (clock, progress bar, minimap).
fn toggle_hud(scene: &mut Scene, hidden: &mut Option<atomdance_scene::Hud>) {
    use atomdance_scene::{Hud, HudClock, HudMinimap, HudProgress};
    if scene.hud().is_empty() {
        let hud = hidden.take().unwrap_or_else(|| Hud {
            clock: Some(HudClock::default()),
            progress: Some(HudProgress::default()),
            minimap: Some(HudMinimap::default()),
            gantt: None,
        });
        scene.set_hud(hud);
    } else {
        *hidden = Some(scene.hud().clone());
        scene.set_hud(Hud::default());
    }
}

#[cfg(test)]
mod hud_toggle_tests {
    use super::*;
    use atomdance_scene::{Hud, HudClock};

    #[test]
    fn toggle_shows_default_then_round_trips_custom() {
        let mut scene = Scene::new();
        let mut hidden = None;
        toggle_hud(&mut scene, &mut hidden);
        assert!(scene.hud().clock.is_some() && scene.hud().minimap.is_some());

        let custom = Hud { clock: Some(HudClock { decimals: 4, ..Default::default() }), ..Default::default() };
        scene.set_hud(custom.clone());
        toggle_hud(&mut scene, &mut hidden);
        assert!(scene.hud().is_empty());
        toggle_hud(&mut scene, &mut hidden);
        assert_eq!(scene.hud(), &custom);
    }
}

#[cfg(test)]
mod seek_tests {
    use super::*;

    #[test]
    fn a_jump_plays_out_and_lands_on_its_target() {
        // 5x speed at time_scale 1: 5 units per second, so 2 units take 0.4 s.
        let j = Jump::new(0.0, 2.0, 1.0);
        assert_eq!(j.step(0.0, 0.2), 1.0);
        assert_eq!(j.step(1.0, 0.5), 2.0);
        // A long gap is capped at one second.
        let long = Jump::new(0.0, 100.0, 1.0);
        assert_eq!(long.step(0.0, 0.5), 50.0);
        // Backward too.
        assert_eq!(Jump::new(2.0, 0.0, 1.0).step(2.0, 1.0), 0.0);
    }
}
