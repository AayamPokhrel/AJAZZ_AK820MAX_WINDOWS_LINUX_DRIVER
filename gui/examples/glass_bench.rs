//! GPU + CPU frame time benchmark across Effects, Music, and Hardware tabs in Glass & Solid modes.

use std::time::Instant;

use glow::HasContext;

use ak820_gui::app::Ak820App;
use ak820_gui::engine::backdrop::{BackdropBackend, BackdropState};
use ak820_gui::engine::runner::{GlassApp, OffscreenGl};
use ak820_gui::theme;
use ak820_gui::views::shell::AppTab;

fn main() {
    let bench_dir = std::env::current_dir()
        .unwrap()
        .join("target/glass-frames/bench");
    std::fs::create_dir_all(&bench_dir).unwrap();
    std::env::set_var("APPDATA", &bench_dir);

    let mut offscreen = OffscreenGl::new(1120, 740, 1.0).expect("init offscreen GL");
    let mut app = Ak820App::new(Some(AppTab::Music), false);

    let tabs = [AppTab::Effects, AppTab::Music, AppTab::Hardware];
    for step in 0..6 {
        let tab = tabs[step / 2];
        let solid = step % 2 == 1;
        app.current_tab = tab;
        app.preferences.reduce_transparency = solid;

        let bd = BackdropState {
            backend: if solid {
                BackdropBackend::None
            } else {
                BackdropBackend::DwmHost
            },
            prefers_dark: true,
            reduce_transparency: solid,
            reduce_motion: false,
            high_contrast: false,
        };
        let pal = theme::build_palette(true, solid, false);
        let clear = app.clear_color(true, solid, false);
        let win_ptr: *const winit::window::Window = &offscreen.window;

        let mut times = Vec::with_capacity(76);
        for tick in 0..90 {
            let t0 = Instant::now();
            let _ = offscreen.renderer;
            let viewport = ak820_gui::engine::math::vec2(1120.0, 740.0);
            offscreen
                .ui
                .begin_frame(viewport, 1.0, 1.0 / 60.0, tick as f64 * 0.016, pal.clone());
            let win = unsafe { &*win_ptr };
            app.update_headless(&mut offscreen.ui, win, bd, true);
            offscreen.ui.end_frame();
            offscreen.ui.draw.finish();
            offscreen.renderer.render(
                &offscreen.gl,
                1120,
                740,
                1.0,
                clear,
                &offscreen.ui.draw,
                &mut offscreen.ui.text,
            );
            unsafe {
                offscreen.gl.finish();
                assert_eq!(offscreen.gl.get_error(), 0);
            }
            if tick >= 14 {
                times.push(t0.elapsed().as_secs_f64() * 1000.0);
            }
        }
        times.sort_by(|a, b| a.total_cmp(b));
        println!(
            "mode={:?} solid={solid} n={} median={:.2}ms p95={:.2}ms",
            tab,
            times.len(),
            times[times.len() / 2],
            times[times.len() * 95 / 100]
        );
    }
}
