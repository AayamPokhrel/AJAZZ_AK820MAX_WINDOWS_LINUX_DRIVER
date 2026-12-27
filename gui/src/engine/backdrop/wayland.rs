//! Wayland compositor backdrop (`ext-background-effect-v1` with KDE `org_kde_kwin_blur` fallback).

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_region::WlRegion;
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, EventQueue, Proxy, QueueHandle};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1::{self, ExtBackgroundEffectManagerV1},
    ext_background_effect_surface_v1::{self, ExtBackgroundEffectSurfaceV1},
};
use wayland_protocols_plasma::blur::client::{
    org_kde_kwin_blur::{self, OrgKdeKwinBlur},
    org_kde_kwin_blur_manager::{self, OrgKdeKwinBlurManager},
};
use winit::window::Window;

use super::{BackdropBackend, BackdropState};

#[derive(Default)]
pub struct PlatformBackdrop {
    conn: Option<Connection>,
    queue: Option<EventQueue<WaylandGlobals>>,
    globals: WaylandGlobals,
    ext_surface: Option<ExtBackgroundEffectSurfaceV1>,
    kde_blur: Option<OrgKdeKwinBlur>,
    surface: Option<WlSurface>,
    initialized: bool,
}

#[derive(Default)]
struct WaylandGlobals {
    compositor: Option<WlCompositor>,
    ext_manager: Option<ExtBackgroundEffectManagerV1>,
    ext_supports_blur: bool,
    kde_manager: Option<OrgKdeKwinBlurManager>,
}

impl PlatformBackdrop {
    pub fn apply(
        &mut self,
        window: &Window,
        _dark: bool,
        solid: bool,
        size: (u32, u32),
    ) -> BackdropState {
        if !self.initialized {
            self.initialized = true;
            let _ = self.init_wayland(window);
        }

        let scale = window.scale_factor().max(1.0);
        let logical_w = ((size.0 as f64 / scale).round() as i32).max(1);
        let logical_h = ((size.1 as f64 / scale).round() as i32).max(1);

        let backend = self.update_region(solid, logical_w, logical_h);
        BackdropState {
            backend,
            high_contrast: false,
            reduce_transparency: solid,
            reduce_motion: false,
            prefers_dark: true,
        }
    }

    fn init_wayland(&mut self, window: &Window) -> Option<()> {
        let raw_display = window.display_handle().ok()?.as_raw();
        let raw_window = window.window_handle().ok()?.as_raw();
        let (display_ptr, surface_ptr) = match (raw_display, raw_window) {
            (RawDisplayHandle::Wayland(d), RawWindowHandle::Wayland(w)) => {
                (d.display.as_ptr(), w.surface.as_ptr())
            }
            _ => return None,
        };

        let backend = unsafe { Backend::from_foreign_display(display_ptr.cast()) };
        let conn = Connection::from_backend(backend);
        let surface_id =
            unsafe { ObjectId::from_ptr(WlSurface::interface(), surface_ptr.cast()) }.ok()?;
        let surface = WlSurface::from_id(&conn, surface_id).ok()?;

        let mut queue: EventQueue<WaylandGlobals> = conn.new_event_queue();
        let qh = queue.handle();
        let display = conn.display();
        let _registry = display.get_registry(&qh, ());
        let mut globals = WaylandGlobals::default();
        let _ = queue.roundtrip(&mut globals);
        if globals.ext_manager.is_some() {
            // Second roundtrip delivers the manager's `capabilities` event.
            let _ = queue.roundtrip(&mut globals);
        }

        if globals.ext_supports_blur {
            if let Some(mgr) = &globals.ext_manager {
                self.ext_surface = Some(mgr.get_background_effect(&surface, &qh, ()));
            }
        } else if let Some(mgr) = &globals.kde_manager {
            self.kde_blur = Some(mgr.create(&surface, &qh, ()));
        }

        self.conn = Some(conn);
        self.queue = Some(queue);
        self.globals = globals;
        self.surface = Some(surface);
        Some(())
    }

    fn update_region(&mut self, solid: bool, width: i32, height: i32) -> BackdropBackend {
        let (Some(queue), Some(compositor)) = (&mut self.queue, &self.globals.compositor) else {
            return BackdropBackend::None;
        };
        let qh = queue.handle();
        let region: Option<WlRegion> = if solid {
            None
        } else {
            let r = compositor.create_region(&qh, ());
            r.add(0, 0, width, height);
            Some(r)
        };

        let backend = if let Some(ext) = &self.ext_surface {
            ext.set_blur_region(region.as_ref());
            if solid {
                BackdropBackend::None
            } else {
                BackdropBackend::WaylandExtBlur
            }
        } else if let Some(kde) = &self.kde_blur {
            kde.set_region(region.as_ref());
            kde.commit();
            if solid {
                BackdropBackend::None
            } else {
                BackdropBackend::WaylandKdeBlur
            }
        } else {
            BackdropBackend::None
        };

        if let Some(r) = region {
            r.destroy();
        }
        if let Some(conn) = &self.conn {
            let _ = conn.flush();
        }
        backend
    }
}

impl Drop for PlatformBackdrop {
    fn drop(&mut self) {
        if let Some(ext) = self.ext_surface.take() {
            ext.destroy();
        }
        if let Some(kde) = self.kde_blur.take() {
            kde.release();
        }
        if let Some(conn) = &self.conn {
            let _ = conn.flush();
        }
    }
}

impl Dispatch<WlRegistry, ()> for WaylandGlobals {
    fn event(
        state: &mut Self,
        registry: &WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_compositor" => {
                    state.compositor =
                        Some(registry.bind::<WlCompositor, _, _>(name, version.min(6), qh, ()));
                }
                "ext_background_effect_manager_v1" => {
                    state.ext_manager = Some(registry.bind::<ExtBackgroundEffectManagerV1, _, _>(
                        name,
                        version.min(1),
                        qh,
                        (),
                    ));
                }
                "org_kde_kwin_blur_manager" => {
                    state.kde_manager = Some(registry.bind::<OrgKdeKwinBlurManager, _, _>(
                        name,
                        version.min(1),
                        qh,
                        (),
                    ));
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<ExtBackgroundEffectManagerV1, ()> for WaylandGlobals {
    fn event(
        state: &mut Self,
        _: &ExtBackgroundEffectManagerV1,
        event: ext_background_effect_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let ext_background_effect_manager_v1::Event::Capabilities {
            flags: wayland_client::WEnum::Value(caps),
        } = event {
            state.ext_supports_blur =
                caps.contains(ext_background_effect_manager_v1::Capability::Blur);
        }
    }
}

impl Dispatch<WlCompositor, ()> for WaylandGlobals {
    fn event(
        _: &mut Self,
        _: &WlCompositor,
        _: wayland_client::protocol::wl_compositor::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlRegion, ()> for WaylandGlobals {
    fn event(
        _: &mut Self,
        _: &WlRegion,
        _: wayland_client::protocol::wl_region::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtBackgroundEffectSurfaceV1, ()> for WaylandGlobals {
    fn event(
        _: &mut Self,
        _: &ExtBackgroundEffectSurfaceV1,
        _: ext_background_effect_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<OrgKdeKwinBlurManager, ()> for WaylandGlobals {
    fn event(
        _: &mut Self,
        _: &OrgKdeKwinBlurManager,
        _: org_kde_kwin_blur_manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<OrgKdeKwinBlur, ()> for WaylandGlobals {
    fn event(
        _: &mut Self,
        _: &OrgKdeKwinBlur,
        _: org_kde_kwin_blur::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
