//! Cross-platform native compositor backdrop & OS accessibility probing.
//!
//! Windows uses live host light and clipped native lenses. Wayland supplies
//! compositor blur through ext-background-effect-v1 or KWin. Accessibility
//! preferences take precedence over both.

use winit::window::Window;

#[cfg(target_os = "linux")]
mod wayland;
#[cfg(windows)]
mod contrast;
#[cfg(windows)]
mod frame;
#[cfg(windows)]
mod refraction;
#[cfg(target_os = "windows")]
mod windows;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BackdropBackend {
    #[default]
    None,
    DwmHost,
    WaylandExtBlur,
    WaylandKdeBlur,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BackdropState {
    pub backend: BackdropBackend,
    pub high_contrast: bool,
    pub reduce_transparency: bool,
    pub reduce_motion: bool,
    pub prefers_dark: bool,
}

#[cfg(windows)]
pub(super) struct Client<'a> {
    gl: &'a std::rc::Rc<glow::Context>,
    renderer: &'a super::gpu::GpuRenderer,
    list: &'a super::paint::DrawList,
    scale: f32,
    dark: bool,
    size: (u32,u32),
}

#[derive(Default)]
pub struct BackdropController {
    #[cfg(target_os = "windows")]
    platform: windows::PlatformBackdrop,
    #[cfg(target_os = "linux")]
    platform: wayland::PlatformBackdrop,
    last_dark: Option<bool>,
    last_solid: Option<bool>,
    last_size: (u32, u32),
    state: BackdropState,
}

impl BackdropController {
    /// Returns true if the composited frame has been presented and no
    /// additional WGL swap is needed.
    #[cfg(windows)]
    pub fn present_lenses(&mut self, gl:&std::rc::Rc<glow::Context>, renderer:&super::gpu::GpuRenderer, list:&super::paint::DrawList, scale:f32)->bool{
        let enabled = self.state.backend == BackdropBackend::DwmHost
            && !self.state.high_contrast && !self.state.reduce_transparency;
        let client=Client{gl,renderer,list,scale,size:self.last_size,dark:self.last_dark.unwrap_or(true)};
        if !self.platform.present_lenses(client, enabled) {
            self.state.backend = BackdropBackend::None;
            return false;
        }
        enabled
    }

    #[cfg(windows)]
    pub fn shared_framebuffer(&self)->bool{ self.platform.shared_framebuffer() }

    /// Attach native backdrop capabilities to the `winit` window.
    pub fn install(&mut self, window: &Window, dark: bool, solid: bool) -> BackdropState {
        self.last_dark = Some(dark);
        self.last_solid = Some(solid);
        let size = window.inner_size();
        self.last_size = (size.width, size.height);
        self.state = self.apply(window, dark, solid, (size.width, size.height));
        self.state
    }

    /// Synchronize native backdrop with updated theme, solid-fallback, or window size.
    pub fn sync(&mut self, window: &Window, dark: bool, solid: bool) -> BackdropState {
        let size = window.inner_size();
        let sz = (size.width, size.height);
        if self.last_dark == Some(dark) && self.last_solid == Some(solid) && self.last_size == sz {
            self.refresh_accessibility();
            return self.state;
        }
        self.last_dark = Some(dark);
        self.last_solid = Some(solid);
        self.last_size = sz;
        self.state = self.apply(window, dark, solid, sz);
        self.state
    }

    /// Current cached backdrop and accessibility flags.
    pub fn state(&self) -> BackdropState {
        self.state
    }

    /// Poll lightweight OS accessibility preferences without reapplying backdrop attributes.
    pub fn refresh_accessibility(&mut self) -> BackdropState {
        #[cfg(target_os = "windows")]
        {
            self.state.high_contrast = windows::system_high_contrast();
            self.state.reduce_transparency = windows::system_reduce_transparency();
            self.state.reduce_motion = windows::system_reduce_motion();
            self.state.prefers_dark = windows::system_prefers_dark();
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = &mut self.state;
        }
        self.state
    }

    fn apply(
        &mut self,
        window: &Window,
        dark: bool,
        solid: bool,
        size: (u32, u32),
    ) -> BackdropState {
        #[cfg(target_os = "windows")]
        {
            let _ = size;
            self.platform.apply(window, dark, solid)
        }
        #[cfg(target_os = "linux")]
        {
            self.platform.apply(window, dark, solid, size)
        }
        #[cfg(not(any(target_os = "windows", target_os = "linux")))]
        {
            let _ = (window, dark, solid, size);
            BackdropState::default()
        }
    }
}

/// Query OS "prefers dark" without needing a live window handle.
pub fn system_prefers_dark() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows::system_prefers_dark()
    }
    #[cfg(not(target_os = "windows"))]
    {
        true
    }
}

/// Query OS "high contrast" mode.
pub fn system_high_contrast() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows::system_high_contrast()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Query OS "reduce transparency" accessibility preference.
pub fn system_reduce_transparency() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows::system_reduce_transparency()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Query OS "reduce motion" / client-area animations preference.
pub fn system_reduce_motion() -> bool {
    #[cfg(target_os = "windows")]
    {
        windows::system_reduce_motion()
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}
