//! Crisp `24pt` optical UI symbol library + embedded unified Liquid Glass app badge loader.

use crate::engine::math::{pos2, vec2, Color32, Pos2, Rect, Stroke};
use crate::engine::paint::DrawList;

const APP_ICON_PNG: &[u8] = include_bytes!("../../assets/icons/ajazz-ak820-max.png");

/// Decode embedded PNG into RGBA8 pixels + `(width, height)` for `winit::window::Icon` so the
/// OS titlebar/taskbar icon matches the in-app header `AppBadge` identically.
pub fn window_app_icon_rgba() -> Option<(Vec<u8>, u32, u32)> {
    let img = image::load_from_memory(APP_ICON_PNG).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some((img.into_raw(), w, h))
}

#[inline]
fn stroke_w(r: Rect) -> f32 {
    (r.width() / 24.0 * 1.65).clamp(1.25, 2.2)
}

#[inline]
fn map(r: Rect, x: f32, y: f32) -> Pos2 {
    pos2(
        r.min.x + (x / 24.0) * r.width(),
        r.min.y + (y / 24.0) * r.height(),
    )
}

pub fn sidebar_toggle(draw: &mut DrawList, r: Rect, col: Color32, collapsed: bool) {
    let s = Stroke::new(stroke_w(r), col);
    draw.rect_stroke(
        Rect::from_min_max(map(r, 3.0, 4.5), map(r, 21.0, 19.5)),
        r.width() * 0.14,
        s,
    );
    let split_x = if collapsed { 8.0 } else { 10.0 };
    draw.line_segment([map(r, split_x, 4.8), map(r, split_x, 19.2)], s);
    draw.line_segment([map(r, 5.2, 8.8), map(r, 6.8, 8.8)], s);
    draw.line_segment([map(r, 5.2, 11.8), map(r, 6.8, 11.8)], s);
}

pub fn inspector_toggle(draw: &mut DrawList, r: Rect, col: Color32, open: bool) {
    let s = Stroke::new(stroke_w(r), col);
    draw.rect_stroke(
        Rect::from_min_max(map(r, 3.0, 4.5), map(r, 21.0, 19.5)),
        r.width() * 0.14,
        s,
    );
    let split_x = if open { 14.5 } else { 16.5 };
    draw.line_segment([map(r, split_x, 4.8), map(r, split_x, 19.2)], s);
}

pub fn lighting(draw: &mut DrawList, r: Rect, col: Color32) {
    let w = stroke_w(r);
    let s = Stroke::new(w, col);
    let c = r.center();
    draw.circle_stroke(c, r.width() * (4.0 / 24.0), s);
    for i in 0..8 {
        let a = (i as f32) * std::f32::consts::FRAC_PI_4;
        let dir = vec2(a.cos(), a.sin());
        let p0 = c + dir * (r.width() * (6.6 / 24.0));
        let p1 = c + dir * (r.width() * (9.2 / 24.0));
        draw.line_segment([p0, p1], s);
    }
}

pub fn audio_wave(draw: &mut DrawList, r: Rect, col: Color32) {
    let s = Stroke::new(stroke_w(r) * 1.1, col);
    let bars = [
        (5.0, 9.0, 15.0),
        (9.5, 5.0, 19.0),
        (14.5, 7.0, 17.0),
        (19.0, 10.0, 14.0),
    ];
    for (x, y0, y1) in bars {
        draw.line_segment([map(r, x, y0), map(r, x, y1)], s);
    }
}

pub fn paint_brush(draw: &mut DrawList, r: Rect, col: Color32) {
    let s = Stroke::new(stroke_w(r), col);
    draw.line_segment(
        [map(r, 17.8, 4.2), map(r, 9.8, 12.2)],
        Stroke::new(stroke_w(r) * 1.25, col),
    );
    draw.circle_filled(map(r, 7.4, 15.2), r.width() * 0.13, col);
    draw.polyline(
        &[map(r, 6.2, 16.4), map(r, 4.5, 19.5), map(r, 8.2, 18.2)],
        s,
    );
}

pub fn keys_grid(draw: &mut DrawList, r: Rect, col: Color32) {
    let s = Stroke::new(stroke_w(r), col);
    let rad = r.width() * 0.09;
    for (x0, y0) in [(4.2, 4.2), (13.4, 4.2), (4.2, 13.4), (13.4, 13.4)] {
        draw.rect_stroke(
            Rect::from_min_max(map(r, x0, y0), map(r, x0 + 6.4, y0 + 6.4)),
            rad,
            s,
        );
    }
}

pub fn device_sliders(draw: &mut DrawList, r: Rect, col: Color32) {
    let s = Stroke::new(stroke_w(r), col);
    draw.line_segment([map(r, 4.0, 8.0), map(r, 20.0, 8.0)], s);
    draw.circle_filled(map(r, 15.0, 8.0), r.width() * 0.11, col);
    draw.line_segment([map(r, 4.0, 16.0), map(r, 20.0, 16.0)], s);
    draw.circle_filled(map(r, 9.0, 16.0), r.width() * 0.11, col);
}

/// Morphing Sun / Crescent Moon glyph controlled smoothly by `dark_t` (`0.0 = Sun`, `1.0 = Moon`).
pub fn appearance_sun_moon(draw: &mut DrawList, r: Rect, col: Color32, dark_t: f32) {
    let s = Stroke::new(stroke_w(r), col);
    let c = r.center();
    if dark_t >= 0.5 {
        // Crisp geometric crescent moon rotated gently as it settles
        let moon_r = r.width() * 0.34;
        let arc_segs = 18;
        let mut pts = Vec::with_capacity(arc_segs + 1);
        for i in 0..=arc_segs {
            let a = -0.75 + (i as f32 / arc_segs as f32) * 4.25;
            pts.push(c + vec2(a.cos(), a.sin()) * moon_r);
        }
        draw.polyline(&pts, s);
        let mut inner = Vec::with_capacity(14);
        let shift = c + vec2(moon_r * 0.42, -moon_r * 0.34);
        for i in 0..=12 {
            let a = 0.65 + (i as f32 / 12.0) * 2.45;
            inner.push(shift + vec2(a.cos(), a.sin()) * (moon_r * 0.72));
        }
        draw.polyline(&inner, s);
    } else {
        draw.circle_stroke(c, r.width() * 0.19, s);
        let rot = dark_t * 0.8;
        for i in 0..8 {
            let a = rot + (i as f32) * std::f32::consts::FRAC_PI_4;
            let dir = vec2(a.cos(), a.sin());
            draw.line_segment(
                [c + dir * (r.width() * 0.29), c + dir * (r.width() * 0.40)],
                s,
            );
        }
    }
}

pub fn transport_prev(draw: &mut DrawList, r: Rect, col: Color32) {
    let s = Stroke::new(stroke_w(r), col);
    draw.line_segment([map(r, 6.2, 6.5), map(r, 6.2, 17.5)], s);
    draw.convex_polygon(
        &[map(r, 17.8, 6.8), map(r, 9.6, 12.0), map(r, 17.8, 17.2)],
        col,
        Stroke::NONE,
    );
}

pub fn transport_next(draw: &mut DrawList, r: Rect, col: Color32) {
    let s = Stroke::new(stroke_w(r), col);
    draw.convex_polygon(
        &[map(r, 6.2, 6.8), map(r, 14.4, 12.0), map(r, 6.2, 17.2)],
        col,
        Stroke::NONE,
    );
    draw.line_segment([map(r, 17.8, 6.5), map(r, 17.8, 17.5)], s);
}

/// Optically centered Play (`+7%` right centroid shift) / Pause (`pause = true`) glyph.
pub fn transport_play_pause(draw: &mut DrawList, r: Rect, col: Color32, paused: bool) {
    if paused {
        // Playing is paused -> show Play triangle (optically shifted right +7% width)
        let dx = 1.6_f32;
        draw.convex_polygon(
            &[
                map(r, 7.2 + dx, 6.2),
                map(r, 17.4 + dx, 12.0),
                map(r, 7.2 + dx, 17.8),
            ],
            col,
            Stroke::NONE,
        );
    } else {
        let s = Stroke::new(stroke_w(r) * 1.45, col);
        draw.line_segment([map(r, 9.0, 6.8), map(r, 9.0, 17.2)], s);
        draw.line_segment([map(r, 15.0, 6.8), map(r, 15.0, 17.2)], s);
    }
}

pub fn checkmark(draw: &mut DrawList, r: Rect, col: Color32) {
    draw.polyline(
        &[map(r, 5.2, 12.6), map(r, 10.0, 17.2), map(r, 18.8, 7.2)],
        Stroke::new(stroke_w(r) * 1.15, col),
    );
}
