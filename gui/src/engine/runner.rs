//! `winit 0.30` + `glutin 0.32` + `glutin-winit 0.5` + `glow 0.14` application runner
//! plus headless offscreen renderer helper for deterministic screenshot/optical tests.

use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::{Duration, Instant};

use glutin::config::{Config, ConfigTemplateBuilder, GlConfig};
use glutin::context::{
    ContextApi, ContextAttributesBuilder, NotCurrentGlContext, PossiblyCurrentContext,
    PossiblyCurrentGlContext, Version,
};
use glutin::display::{GetGlDisplay, GlDisplay};
use glutin::surface::{GlSurface, Surface, SwapInterval, WindowSurface};
use glutin_winit::{DisplayBuilder, GlWindow};
use raw_window_handle::HasWindowHandle;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Fullscreen, Icon, Window, WindowAttributes, WindowId};

use crate::engine::backdrop::{BackdropController, BackdropState};
use crate::engine::gpu::GpuRenderer;
use crate::engine::math::{pos2, vec2, Vec2};
use crate::engine::widgets::{UiContext, UiPalette};

pub struct FrameCtx<'a> {
    pub ui: &'a mut UiContext,
    pub window: &'a Window,
    pub backdrop: BackdropState,
    pub scale: f32,
    pub viewport: Vec2,
    pub time_secs: f64,
    pub dark: bool,
    pub solid: bool,
    pub reduce_motion: bool,
    pub fullscreen: bool,
}

pub trait GlassApp {
    fn title(&self) -> &str;
    fn init(&mut self, _window: &Window) {}
    fn dark_mode(&self, system_dark: bool) -> bool {
        system_dark
    }
    fn solid_mode(&self, backdrop: BackdropState) -> bool {
        backdrop.high_contrast || backdrop.reduce_transparency
    }
    fn reduce_motion(&self, backdrop: BackdropState) -> bool {
        backdrop.reduce_motion
    }
    fn fullscreen(&self) -> bool {
        false
    }
    fn continuous_repaint(&self) -> bool {
        false
    }
    fn palette(&self, dark: bool, solid: bool, reduce_motion: bool) -> UiPalette {
        let mut p = if dark {
            UiPalette::glass_dark()
        } else {
            UiPalette::glass_light()
        };
        p.solid = solid;
        p.reduce_motion = reduce_motion;
        p
    }
    fn clear_color(&self, dark: bool, solid: bool, fullscreen: bool) -> [f32; 4] {
        if fullscreen {
            [0.02, 0.02, 0.04, 1.0]
        } else if solid {
            if dark {
                [0.07, 0.085, 0.115, 1.0]
            } else {
                [0.91, 0.935, 0.97, 1.0]
            }
        } else if dark {
            // Premultiplied luminous deep sapphire tint over native compositor blur
            let a = 0.72_f32;
            [0.024 * a, 0.040 * a, 0.082 * a, a]
        } else {
            // Premultiplied airy daylight tint over native compositor blur
            let a = 0.62_f32;
            [0.72 * a, 0.84 * a, 0.98 * a, a]
        }
    }
    fn update(&mut self, ctx: &mut FrameCtx<'_>);
    fn on_close_requested(&mut self, _window: &Window) -> bool {
        true
    }
    fn window_icon_rgba(&self) -> Option<(Vec<u8>, u32, u32)> {
        None
    }
    fn poll_tray_commands(&mut self, _window: &Window) {}
    fn should_exit(&self) -> bool {
        false
    }
}

struct GlState {
    window: Window,
    gl_surface: Surface<WindowSurface>,
    gl_ctx: PossiblyCurrentContext,
    gl: Rc<glow::Context>,
    renderer: GpuRenderer,
}

struct Runner<A: GlassApp> {
    app: A,
    // Drop the native composition target while its HWND is still alive.
    backdrop: BackdropController,
    gl_state: Option<GlState>,
    ui: UiContext,
    start_time: Instant,
    last_frame: Instant,
    last_fullscreen: bool,
    last_cursor: winit::window::CursorIcon,
    last_cursor_visible: bool,
}

impl<A: GlassApp> Runner<A> {
    fn new(app: A) -> Self {
        let now = Instant::now();
        Self {
            app,
            gl_state: None,
            ui: UiContext::new(),
            backdrop: BackdropController::default(),
            start_time: now,
            last_frame: now,
            last_fullscreen: false,
            last_cursor: winit::window::CursorIcon::Default,
            last_cursor_visible: true,
        }
    }
}

impl<A: GlassApp> ApplicationHandler for Runner<A> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gl_state.is_some() {
            return;
        }
        let icon = self
            .app
            .window_icon_rgba()
            .and_then(|(rgba, w, h)| Icon::from_rgba(rgba, w, h).ok());

        let wa = WindowAttributes::default()
            .with_title(self.app.title())
            .with_inner_size(LogicalSize::new(1160.0, 740.0))
            .with_min_inner_size(LogicalSize::new(660.0, 500.0))
            .with_transparent(true)
            .with_window_icon(icon);

        let template = ConfigTemplateBuilder::new()
            .with_alpha_size(8)
            .with_depth_size(0)
            .with_stencil_size(0);

        let (window_opt, gl_config) = DisplayBuilder::new()
            .with_window_attributes(Some(wa))
            .build(event_loop, template, pick_gl_config)
            .expect("create OpenGL display & window");

        let window = window_opt.expect("winit window built");
        let gl_display = gl_config.display();

        let raw_window_handle = window.window_handle().ok().map(|h| h.as_raw());
        let ctx_attrs = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
            .build(raw_window_handle);

        let not_current = unsafe {
            gl_display
                .create_context(&gl_config, &ctx_attrs)
                .expect("create OpenGL 3.3 Core context")
        };

        let surf_attrs = window
            .build_surface_attributes(Default::default())
            .expect("build GL surface attrs");
        let gl_surface = unsafe {
            gl_display
                .create_window_surface(&gl_config, &surf_attrs)
                .expect("create GL window surface")
        };
        let gl_ctx = not_current
            .make_current(&gl_surface)
            .expect("make GL context current");

        if let Some(one) = NonZeroU32::new(1) {
            let _ = gl_surface.set_swap_interval(&gl_ctx, SwapInterval::Wait(one));
        }

        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|s| gl_display.get_proc_address(s).cast())
        };
        let renderer = GpuRenderer::new(&gl).expect("compile Liquid Glass GLSL shaders");

        let bd = self.backdrop.install(&window, true, false);
        let dark = self.app.dark_mode(bd.prefers_dark);
        let solid = self.app.solid_mode(bd);
        self.backdrop.sync(&window, dark, solid);
        self.app.init(&window);
        window.request_redraw();

        self.gl_state = Some(GlState {
            window,
            gl_surface,
            gl_ctx,
            gl: Rc::new(gl),
            renderer,
        });
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        let Some(state) = &mut self.gl_state else {
            return;
        };
        let scale = state.window.scale_factor().max(1.0) as f32;

        match event {
            WindowEvent::CloseRequested => {
                if self.app.on_close_requested(&state.window) {
                    event_loop.exit();
                } else {
                    state.window.request_redraw();
                }
            }
            WindowEvent::Resized(size) => {
                if let (Some(w), Some(h)) =
                    (NonZeroU32::new(size.width), NonZeroU32::new(size.height))
                {
                    state.gl_surface.resize(&state.gl_ctx, w, h);
                }
                state.window.request_redraw();
            }
            WindowEvent::ScaleFactorChanged { .. } => {
                state.window.request_redraw();
            }
            WindowEvent::Focused(focused) => {
                self.ui.input.focused_window = focused;
                state.window.request_redraw();
            }
            WindowEvent::ThemeChanged(_) => {
                state.window.request_redraw();
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = pos2(position.x as f32 / scale, position.y as f32 / scale);
                self.ui.input.on_cursor_moved(p);
                state.window.request_redraw();
            }
            WindowEvent::CursorLeft { .. } => {
                self.ui.input.on_cursor_left();
                state.window.request_redraw();
            }
            WindowEvent::MouseInput {
                state: btn_state,
                button,
                ..
            } => {
                let down = btn_state == ElementState::Pressed;
                match button {
                    MouseButton::Left => {
                        if down && !self.ui.input.primary_down {
                            self.ui.input.primary_pressed = true;
                        }
                        if !down && self.ui.input.primary_down {
                            self.ui.input.primary_released = true;
                        }
                        self.ui.input.primary_down = down;
                    }
                    MouseButton::Right if !down => {
                        self.ui.input.right_released = true;
                    }
                    _ => {}
                }
                state.window.request_redraw();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                self.ui.input.on_wheel(delta);
                state.window.request_redraw();
            }
            WindowEvent::ModifiersChanged(mods) => {
                let m = mods.state();
                self.ui.input.modifiers.ctrl = m.control_key() || m.super_key();
                self.ui.input.modifiers.shift = m.shift_key();
                self.ui.input.modifiers.alt = m.alt_key();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                self.ui.input.on_winit_key(&event);
                state.window.request_redraw();
            }
            WindowEvent::RedrawRequested => {
                self.app.poll_tray_commands(&state.window);
                if self.app.should_exit() {
                    event_loop.exit();
                    return;
                }

                let now = Instant::now();
                let dt = (now - self.last_frame).as_secs_f32().clamp(0.001, 0.05);
                self.last_frame = now;
                let time_secs = (now - self.start_time).as_secs_f64();

                let phys = state.window.inner_size();
                let scale = state.window.scale_factor().max(1.0) as f32;
                let viewport = vec2(phys.width as f32 / scale, phys.height as f32 / scale);

                let bd_peek = self.backdrop.state();
                let dark = self.app.dark_mode(bd_peek.prefers_dark);
                let fullscreen = self.app.fullscreen();
                if fullscreen != self.last_fullscreen {
                    self.last_fullscreen = fullscreen;
                    state.window.set_fullscreen(if fullscreen {
                        Some(Fullscreen::Borderless(None))
                    } else {
                        None
                    });
                }
                let solid = self.app.solid_mode(bd_peek);
                let bd = self.backdrop.sync(&state.window, dark, solid || fullscreen);
                let dark = self.app.dark_mode(bd.prefers_dark);
                let solid = self.app.solid_mode(bd);
                let reduce_motion = self.app.reduce_motion(bd);
                let pal = self.app.palette(dark, solid, reduce_motion);

                self.ui.begin_frame(viewport, scale, dt, time_secs, pal);
                {
                    let mut fctx = FrameCtx {
                        ui: &mut self.ui,
                        window: &state.window,
                        backdrop: bd,
                        scale,
                        viewport,
                        time_secs,
                        dark,
                        solid,
                        reduce_motion,
                        fullscreen,
                    };
                    self.app.update(&mut fctx);
                }
                let springs_or_ui_active = self.ui.end_frame();
                let want_visible = !self.ui.hide_cursor;
                if want_visible != self.last_cursor_visible {
                    self.last_cursor_visible = want_visible;
                    state.window.set_cursor_visible(want_visible);
                }
                if self.ui.cursor_hint != self.last_cursor {
                    self.last_cursor = self.ui.cursor_hint;
                    state.window.set_cursor(self.ui.cursor_hint);
                }

                // A missing compositor must never expose a sharp desktop.
                // App-owned controls can still refract the solid client.
                let opaque = solid || bd.backend == super::backdrop::BackdropBackend::None;
                let clear_rgba = self.app.clear_color(dark, opaque, fullscreen);
                if phys.width > 0 && phys.height > 0 {
                    let _ = state.gl_ctx.make_current(&state.gl_surface);
                    self.ui.draw.finish();
                    state.renderer.render(
                        &state.gl,
                        phys.width as i32,
                        phys.height as i32,
                        scale,
                        clear_rgba,
                        &self.ui.draw,
                        &mut self.ui.text,
                    );
                    #[cfg(windows)]
                    let presented=self.backdrop.present_lenses(&state.gl,&state.renderer,&self.ui.draw,scale);
                    #[cfg(not(windows))]
                    let presented = false;
                    if !presented { let _ = state.gl_surface.swap_buffers(&state.gl_ctx); }
                }

                if self.app.continuous_repaint() || springs_or_ui_active {
                    let interval = if fullscreen {
                        Duration::from_millis(8)
                    } else {
                        Duration::from_millis(16)
                    };
                    event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + interval));
                    state.window.request_redraw();
                } else {
                    event_loop.set_control_flow(ControlFlow::Wait);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(state) = &self.gl_state {
            self.app.poll_tray_commands(&state.window);
            if self.app.should_exit() {
                event_loop.exit();
                return;
            }
            if self.app.continuous_repaint()
                || matches!(event_loop.control_flow(), ControlFlow::WaitUntil(_))
            {
                state.window.request_redraw();
            }
        }
    }
}

pub fn run<A: GlassApp + 'static>(app: A) -> Result<(), String> {
    let event_loop = EventLoop::new().map_err(|e| format!("EventLoop init failed: {e}"))?;
    let mut runner = Runner::new(app);
    event_loop
        .run_app(&mut runner)
        .map_err(|e| format!("EventLoop error: {e}"))
}

/// Offscreen GL renderer harness for deterministic automated visual capture examples (`glass_frames`, etc.).
pub struct OffscreenGl {
    _event_loop: EventLoop<()>,
    pub window: Window,
    gl_surface: Surface<WindowSurface>,
    gl_ctx: PossiblyCurrentContext,
    pub gl: Rc<glow::Context>,
    pub renderer: GpuRenderer,
    pub ui: UiContext,
    pub width: i32,
    pub height: i32,
    pub scale: f32,
}

impl OffscreenGl {
    pub fn new(width: u32, height: u32, scale: f32) -> Result<Self, String> {
        Self::create(width, height, scale, false, None)
    }

    pub fn visible(width: u32, height: u32, scale: f32, title: &str) -> Result<Self, String> {
        Self::create(width, height, scale, true, Some(title))
    }

    fn create(
        width: u32,
        height: u32,
        scale: f32,
        visible: bool,
        title: Option<&str>,
    ) -> Result<Self, String> {
        let event_loop = EventLoop::new().map_err(|e| e.to_string())?;
        #[allow(deprecated)]
        let mut wa = WindowAttributes::default()
            .with_inner_size(PhysicalSize::new(width, height))
            .with_transparent(true)
            .with_visible(visible);
        if let Some(t) = title {
            wa = wa.with_title(t);
        }
        if !visible {
            wa = wa.with_position(PhysicalPosition::new(-20000, -20000));
        }
        let template = ConfigTemplateBuilder::new()
            .with_alpha_size(8)
            .with_depth_size(0);
        let (win_opt, gl_config) = DisplayBuilder::new()
            .with_window_attributes(Some(wa))
            .build(&event_loop, template, pick_gl_config)
            .map_err(|e| e.to_string())?;
        let window = win_opt.ok_or("missing window")?;
        let gl_display = gl_config.display();
        let raw_window = window.window_handle().ok().map(|h| h.as_raw());
        let ctx_attrs = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
            .build(raw_window);
        let not_current = unsafe { gl_display.create_context(&gl_config, &ctx_attrs) }
            .map_err(|e| e.to_string())?;
        let surf_attrs = window
            .build_surface_attributes(Default::default())
            .map_err(|e| e.to_string())?;
        let gl_surface = unsafe { gl_display.create_window_surface(&gl_config, &surf_attrs) }
            .map_err(|e| e.to_string())?;
        let gl_ctx = not_current
            .make_current(&gl_surface)
            .map_err(|e| e.to_string())?;
        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|s| gl_display.get_proc_address(s).cast())
        };
        let renderer = GpuRenderer::new(&gl)?;
        Ok(Self {
            _event_loop: event_loop,
            window,
            gl_surface,
            gl_ctx,
            gl: Rc::new(gl),
            renderer,
            ui: UiContext::new(),
            width: width as i32,
            height: height as i32,
            scale,
        })
    }

    pub fn render_and_capture(
        &mut self,
        palette: UiPalette,
        clear_rgba: [f32; 4],
        draw_fn: impl FnOnce(&mut UiContext),
    ) -> Vec<u8> {
        let viewport = vec2(
            self.width as f32 / self.scale,
            self.height as f32 / self.scale,
        );
        self.ui
            .begin_frame(viewport, self.scale, 1.0 / 60.0, 0.25, palette);
        draw_fn(&mut self.ui);
        self.ui.end_frame();
        self.ui.draw.finish();
        let _ = self.gl_ctx.make_current(&self.gl_surface);
        self.renderer.render(
            &self.gl,
            self.width,
            self.height,
            self.scale,
            clear_rgba,
            &self.ui.draw,
            &mut self.ui.text,
        );
        let _ = self.gl_surface.swap_buffers(&self.gl_ctx);
        self.renderer.read_pixels(&self.gl, self.width, self.height)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.width = width as i32;
        self.height = height as i32;
        if let (Some(w), Some(h)) = (NonZeroU32::new(width), NonZeroU32::new(height)) {
            self.gl_surface.resize(&self.gl_ctx, w, h);
        }
    }
}

impl Drop for OffscreenGl {
    fn drop(&mut self) {
        let _ = self.gl_ctx.make_current(&self.gl_surface);
        self.renderer.destroy(&self.gl);
    }
}

fn pick_gl_config<'a>(configs: Box<dyn Iterator<Item = Config> + 'a>) -> Config {
    configs
        .reduce(|best, cfg| {
            let best_ok = best.alpha_size() >= 8 && best.num_samples() == 0;
            let cfg_ok = cfg.alpha_size() >= 8 && cfg.num_samples() == 0;
            if (cfg_ok && !best_ok) || (cfg_ok == best_ok && cfg.alpha_size() > best.alpha_size()) {
                cfg
            } else {
                best
            }
        })
        .expect("no suitable OpenGL config")
}
