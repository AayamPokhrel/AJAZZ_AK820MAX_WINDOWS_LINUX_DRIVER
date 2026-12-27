//! Offscreen multi-mode Liquid Glass frame & optical refraction chart capture tool.

use std::path::Path;

use glow::HasContext;

use ak820_gui::app::Ak820App;
use ak820_gui::engine::backdrop::{BackdropBackend, BackdropState};
use ak820_gui::engine::math::{pos2, vec2, Color32, Rect};
use ak820_gui::engine::paint::SurfaceKind;
use ak820_gui::engine::runner::{GlassApp, OffscreenGl};
use ak820_gui::preferences::Appearance;
use ak820_gui::theme;
use ak820_gui::views::shell::AppTab;

const STATES: &[(AppTab, bool, bool)] = &[
    (AppTab::Effects, true, false),
    (AppTab::Effects, false, false),
    (AppTab::Hardware, true, false),
    (AppTab::Hardware, false, false),
    (AppTab::Music, false, false),
    (AppTab::Music, true, false),
    (AppTab::Effects, true, true),
    (AppTab::Hardware, false, true),
    (AppTab::CustomCanvas, true, false),
    (AppTab::Keys, false, false),
    (AppTab::Music, true, false),
    (AppTab::Music, false, false),
];

fn draw_refraction_chart(ui: &mut ak820_gui::engine::widgets::UiContext, dark: bool) {
    let vp = ui.viewport;
    let full = Rect::from_min_size(pos2(0.0, 0.0), vp);
    ui.draw
        .rect_filled(full, 0.0, Color32::from_rgb(38, 42, 48));
    let center = full.center();
    for i in 0..120 {
        let cx = center.x + (i as f32 - 60.0) * 7.0;
        let r = Rect::from_center_size(pos2(cx, center.y), vec2(3.0, 300.0));
        let col = if i % 2 == 0 {
            Color32::from_rgb(255, 118, 47)
        } else {
            Color32::from_rgb(11, 189, 254)
        };
        ui.draw.rect_filled(r, 0.0, col);
    }
    let pill = Rect::from_center_size(center + vec2(0.0, -50.0), vec2(430.0, 62.0));
    ui.glass_surface(pill, 31.0, SurfaceKind::Pill, 0.25, None);
    let drop_r = Rect::from_center_size(center + vec2(0.0, 60.0), vec2(58.0, 36.0));
    ui.glass_surface(drop_r, 18.0, SurfaceKind::Droplet, 0.55, None);
    let _ = dark;
}

fn save_composited(
    folder: &Path,
    idx: usize,
    w: u32,
    h: u32,
    dark: bool,
    solid: bool,
    rgba: &[u8],
) {
    let translucent = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|px| px[3] < 255)
        .count();
    let min_alpha = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|px| px[3])
        .min()
        .unwrap_or(255);
    println!(
        "frame {idx} {w}x{h} dark={dark} solid={solid} translucent={}% min_alpha={min_alpha}",
        translucent * 100 / ((w * h) as usize).max(1)
    );

    let img = image::RgbImage::from_fn(w, h, |x, y| {
        let off = ((y * w + x) * 4) as usize;
        let [r, g, b, a] = [rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]];
        let u = x as f32 / w as f32;
        let v = y as f32 / h as f32;
        let wave = 0.5 + 0.5 * (u * 5.2 - v * 3.4).sin();
        let bg = if dark {
            [
                (38.0 + 54.0 * wave) as u16,
                (44.0 + 42.0 * (1.0 - wave) + 32.0 * v) as u16,
                (62.0 + 68.0 * (u * 0.6 + 0.4 * wave)) as u16,
            ]
        } else {
            [
                (182.0 + 48.0 * wave) as u16,
                (196.0 + 40.0 * (1.0 - v)) as u16,
                (212.0 + 34.0 * (u * 0.5 + 0.5 * wave)) as u16,
            ]
        };
        let comp = |fg: u8, back: u16| -> u8 {
            u8::try_from(fg as u16 + (back * (255 - a as u16) + 127) / 255).unwrap_or(255)
        };
        image::Rgb([comp(r, bg[0]), comp(g, bg[1]), comp(b, bg[2])])
    });
    img.save(folder.join(format!("view-{w}-{idx}.png")))
        .unwrap();
    if idx >= 10 {
        let cw = 750.min(w);
        let ch = 316.min(h);
        let cx = (w - cw) / 2;
        let cy = (h - ch) / 2;
        image::imageops::crop_imm(&img, cx, cy, cw, ch)
            .to_image()
            .save(folder.join(format!("chart-{w}-{idx}.png")))
            .unwrap();
    }
}

/// A clear center must preserve alpha. Two off-axis light strips sit well
/// inside each control, leaving the test pixels themselves transparent.
/// Only displaced scene reads can carry the strip colors to the outer rim.
fn verify_optics(gl: &mut OffscreenGl) {
    use SurfaceKind::*;
    let scale = gl.scale;
    let width = gl.width;
    if width as f32 / scale < 215. || gl.height as f32 / scale < 270. {
        return;
    }
    let cases = [Button, Selection, Segment, Droplet, Destructive];
    let bounds = |i: usize| Rect::from_min_size(
        pos2(24., 12.+50.*i as f32),
        match cases[i] {
            Droplet => vec2(48., 24.),
            Segment => vec2(138., 26.),
            _ => vec2(168., 36.),
        },
    );
    let pixel = |rgba: &[u8], x:f32, y:f32| {
        let index = 4*((y*scale) as i32 * width + (x*scale) as i32) as usize;
        <[u8;4]>::try_from(&rgba[index..index+4]).unwrap()
    };
    for dark in [true, false] {
        let palette=theme::build_palette(dark, false, true);
        let image=gl.render_and_capture(palette.clone(),[0.;4],|ui|{
            for (i, kind) in cases.iter().copied().enumerate(){
                let r=bounds(i);
                let red=Color32::from_rgb(255,0,0);
                let blue=Color32::from_rgb(0,0,255);
                let (left,right)=if dark {(red,blue)}else{(blue,red)};
                for (x,color) in [(r.left()+4.,left),(r.right()-18.,right)] {
                    ui.draw.rect_filled(Rect::from_min_size(pos2(x,r.top()),vec2(14.,r.height())),0.,color);
                }
                ui.glass_surface(r,10.,kind,0.,None);
            }
        });
        for (i,kind) in cases.iter().enumerate() {
            let r=bounds(i);
            let y=r.center().y;
            assert_eq!(pixel(&image,r.center().x,y),[0;4],"{kind:?} painted a tint");
            let a=pixel(&image,r.left()+1.,y);
            let b=pixel(&image,r.right()-1.,y);
            let diff=|p:[u8;4]| p[0] as i32-p[2] as i32;
            let shift=(diff(a)-diff(b))*if dark {1}else{-1};
            assert!(shift>170, "{kind:?} rim failed to bend the two lights: {a:?} {b:?}");
        }
        // Verify the panel material independently, including the frost pass.
        let clear=gl.render_and_capture(palette,[0.;4],|ui|{
            for (i,kind) in [Sheet, Card, Pill].into_iter().enumerate(){
                ui.glass_surface(bounds(i),10.,kind,0.,None);
            }
        });
        for i in 0..3 {
            let p=bounds(i).center();
            assert_eq!(pixel(&clear,p.x,p.y),[0;4],"panel tinted an empty backdrop");
        }
    }
    println!("Clear centers and opposing refracted light strips verified at {scale}x");
}

fn main() {
    let folder = std::env::current_dir().unwrap().join("target/glass-frames");
    std::fs::create_dir_all(&folder).unwrap();
    std::env::set_var("APPDATA", &folder);
    std::env::set_var("XDG_CONFIG_HOME", &folder);

    let width = std::env::args()
        .nth(1)
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(1120);
    let height = std::env::args()
        .nth(2)
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(740);

    let scale=std::env::args().nth(3).and_then(|s|s.parse::<f32>().ok()).unwrap_or(1.0);
    assert!(scale.is_finite() && scale >= 0.5);
    let mut offscreen = OffscreenGl::new(width, height, scale).expect("init offscreen GL");
    verify_optics(&mut offscreen);
    let mut app = Ak820App::new(Some(AppTab::Music), false);

    for (idx, &(tab, dark, solid)) in STATES.iter().enumerate() {
        app.current_tab = tab;
        app.preferences.appearance = if dark {
            Appearance::Dark
        } else {
            Appearance::Light
        };
        app.preferences.reduce_transparency = solid;
        app.preferences.reduce = true;

        let bd = BackdropState {
            backend: if solid {
                BackdropBackend::None
            } else {
                BackdropBackend::DwmHost
            },
            prefers_dark: dark,
            reduce_transparency: solid,
            reduce_motion: true,
            high_contrast: false,
        };
        let pal = theme::build_palette(dark, solid, true);
        let clear = app.clear_color(dark, solid, false);
        let win_ptr: *const winit::window::Window = &offscreen.window;
        // Let layout springs settle instantaneously under reduce_motion=true
        let rgba = offscreen.render_and_capture(pal, clear, |ui| {
            // SAFETY: window lives in `offscreen` for the duration of this closure
            let win = unsafe { &*win_ptr };
            if idx >= 10 {
                draw_refraction_chart(ui, dark);
            } else {
                app.update_headless(ui, win, bd, dark);
            }
        });
        unsafe {
            assert_eq!(offscreen.gl.get_error(), 0, "GL error at frame {idx}");
        }
        save_composited(&folder, idx, width, height, dark, solid, &rgba);
    }
}
