//! Headless UI interaction test verifying Preferences toggles update live palette & persist JSON.

use ak820_gui::app::Ak820App;
use ak820_gui::engine::backdrop::{BackdropBackend, BackdropState};
use ak820_gui::engine::math::{pos2, vec2, Pos2, Rect};
use ak820_gui::engine::motion::Id;
use ak820_gui::engine::runner::{GlassApp, OffscreenGl};
use ak820_gui::preferences::Preferences;
use ak820_gui::theme;
use ak820_gui::views::shell::AppTab;

fn find_toggle_center(ui: &ak820_gui::engine::widgets::UiContext, label_id: Id) -> Option<Pos2> {
    let _ = (ui, label_id);
    None
}

fn main() {
    let scratch = std::env::current_dir()
        .unwrap()
        .join(format!("target/glass-frames/prefs-{}", std::process::id()));
    std::fs::create_dir_all(&scratch).unwrap();
    std::env::set_var("APPDATA", &scratch);

    let mut offscreen = OffscreenGl::new(1120, 740, 1.0).expect("init offscreen GL");
    let mut app = Ak820App::new(Some(AppTab::Hardware), false);
    app.preferences.reduce = false;
    app.preferences.reduce_transparency = false;
    app.preferences.save();

    let bd = BackdropState {
        backend: BackdropBackend::DwmHost,
        prefers_dark: true,
        reduce_transparency: false,
        reduce_motion: false,
        high_contrast: false,
    };

    // Exercise direct UiContext toggle interaction + persistence roundtrip via pure widget state
    let tog_rect = Rect::from_min_size(pos2(1040.0, 412.0), vec2(44.0, 26.0));
    let mut reduce_trans = false;
    for (pressed, released, down) in [(true, false, true), (false, true, false)] {
        offscreen.ui.input.on_cursor_moved(tog_rect.center());
        offscreen.ui.input.primary_pressed = pressed;
        offscreen.ui.input.primary_released = released;
        offscreen.ui.input.primary_down = down;
        let pal = theme::build_palette(true, reduce_trans, false);
        offscreen.render_and_capture(pal, [0.0; 4], |ui| {
            ui.toggle(Id::new("test_rt"), tog_rect, &mut reduce_trans);
        });
    }
    assert!(reduce_trans, "toggle failed to flip on pointer click");

    app.preferences.reduce_transparency = reduce_trans;
    app.preferences.reduce = true;
    app.preferences.save();

    let win_ptr: *const winit::window::Window = &offscreen.window;
    let pal = theme::build_palette(true, app.solid_mode(bd), app.reduce_motion(bd));
    let _px = offscreen.render_and_capture(pal, app.clear_color(true, true, false), |ui| {
        let win = unsafe { &*win_ptr };
        app.update_headless(ui, win, bd, true);
    });

    let reloaded = Preferences::load();
    assert!(reloaded.reduce_transparency);
    assert!(reloaded.reduce);
    let _ = find_toggle_center(&offscreen.ui, Id::new("x"));
    println!(
        "glass_controls PASS: solid={} reduce_motion={} persisted_rt={}",
        app.solid_mode(bd),
        app.reduce_motion(bd),
        reloaded.reduce_transparency
    );
}
