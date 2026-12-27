//! Physical 75% keyboard chassis, anodized knob, LED desk radiance, and keycap renderer.

use ajazz_rgb::color::Color;
use ajazz_rgb::layout::{KeyDef, TOTAL_LEDS};

use crate::engine::math::{pos2, vec2, Align2, Color32, Pos2, Rect, Stroke};
use crate::engine::motion::Id;
use crate::engine::paint::{DrawList, SurfaceKind};
use crate::engine::text::FontSpec;
use crate::engine::widgets::{UiContext, UiResponse};
use crate::icons;
use crate::theme;

#[derive(Clone, Copy, Debug)]
pub struct CapState {
    pub paint: bool,
    pub hover: bool,
    pub selected: bool,
}

#[inline]
fn to_c32(c: Color, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, a)
}

#[inline]
fn led_bright(c: Color) -> bool {
    (c.r as u16 + c.g as u16 + c.b as u16) > 36
}

/// Emit soft multi-zone RGB LED radiance across the desk beneath the keyboard so surrounding
/// floating Apple Liquid Glass sheets and toolbar/transport pills refract real live LED colors.
pub fn bounce(draw: &mut DrawList, rect: Rect, frame: &[Color; TOTAL_LEDS], dark: bool) {
    let zones = 5usize;
    let mut sum_rgb = [[0.0_f32; 3]; 5];
    let mut counts = [0.0_f32; 5];
    for (idx, c) in frame.iter().enumerate() {
        let z = (idx * zones) / TOTAL_LEDS.max(1);
        let z = z.min(zones - 1);
        sum_rgb[z][0] += c.r as f32;
        sum_rgb[z][1] += c.g as f32;
        sum_rgb[z][2] += c.b as f32;
        counts[z] += 1.0;
    }

    let zone_w = rect.width() / zones as f32;
    let alpha_scale = if dark { 0.34 } else { 0.20 };
    for z in 0..zones {
        let n = counts[z].max(1.0);
        let r = (sum_rgb[z][0] / n).clamp(0.0, 255.0) as u8;
        let g = (sum_rgb[z][1] / n).clamp(0.0, 255.0) as u8;
        let b = (sum_rgb[z][2] / n).clamp(0.0, 255.0) as u8;
        if r as u16 + g as u16 + b as u16 <= 28 {
            continue;
        }
        let zr = Rect::from_min_size(
            pos2(
                rect.min.x + z as f32 * zone_w - zone_w * 0.12,
                rect.min.y - 12.0,
            ),
            vec2(zone_w * 1.24, rect.height() + 36.0),
        );
        let a = ((255.0 * alpha_scale) as u8).max(16);
        draw.rect_blur(zr, 48.0, Color32::from_rgba_unmultiplied(r, g, b, a), 96.0);
    }
}

/// Draw extruded aluminum/graphite AK820 Max case, sunken matte plate, and CNC rotary volume knob.
pub fn case(draw: &mut DrawList, rect: Rect, scale: f32, knob: Pos2, dark: bool, solid: bool) {
    let rad = 16.0 * scale;
    // Soft ambient desk drop shadow
    draw.rect_blur(
        rect.translate(vec2(0.0, 7.0 * scale)),
        rad + 4.0 * scale,
        Color32::from_black_alpha(if dark { 115 } else { 42 }),
        24.0 * scale,
    );

    // Outer anodized chassis frame
    draw.rect(
        rect,
        rad,
        theme::keyboard_chassis_fill(dark, solid),
        Stroke::new(
            1.1 * scale,
            if dark {
                Color32::from_white_alpha(38)
            } else {
                Color32::from_black_alpha(28)
            },
        ),
    );

    // Inner chamfered plate well
    let well = rect.shrink(9.0 * scale);
    draw.rect(
        well,
        10.0 * scale,
        theme::keyboard_plate_fill(dark),
        Stroke::new(0.8 * scale, Color32::from_black_alpha(95)),
    );

    // Rotary encoder well & metallic knurled knob
    let kr = 16.5 * scale;
    draw.circle_filled(
        knob + vec2(0.0, 2.0 * scale),
        kr + 2.0 * scale,
        Color32::from_black_alpha(105),
    );
    draw.circle_filled(
        knob,
        kr,
        if dark {
            Color32::from_rgb(66, 72, 86)
        } else {
            Color32::from_rgb(208, 214, 224)
        },
    );
    draw.circle_filled(
        knob,
        kr * 0.78,
        if dark {
            Color32::from_rgb(44, 49, 60)
        } else {
            Color32::from_rgb(228, 232, 240)
        },
    );
    draw.circle_stroke(
        knob,
        kr,
        Stroke::new(
            1.2 * scale,
            if dark {
                Color32::from_white_alpha(86)
            } else {
                Color32::from_white_alpha(190)
            },
        ),
    );
    // Subtle positional indicator notch
    let notch = knob + vec2(kr * 0.45, -kr * 0.45);
    draw.circle_filled(
        notch,
        2.0 * scale,
        if dark {
            Color32::from_white_alpha(165)
        } else {
            Color32::from_black_alpha(120)
        },
    );
}

/// Draw a single keycap with diffuser switch glow, top sculpted legend dish, and crisp Inter legend.
#[allow(clippy::too_many_arguments)]
pub fn cap(
    draw: &mut DrawList,
    key: &KeyDef,
    cap: Rect,
    led: Color,
    scale: f32,
    dark: bool,
    solid: bool,
    state: CapState,
) {
    let rad = 5.2 * scale;
    let lit = led_bright(led);

    // Subtle diffuser LED glow halo under translucent switch skirt
    if lit {
        let glow_alpha = if dark { 150 } else { 118 };
        draw.rect_blur(
            cap.expand(1.5 * scale),
            rad + 2.0 * scale,
            to_c32(led, glow_alpha),
            7.0 * scale,
        );
    }

    // Keycap base skirt
    let base_fill = if lit {
        let tint = to_c32(led, if dark { 52 } else { 44 });
        theme::wcag_composite(
            tint,
            if dark { 0.24 } else { 0.20 },
            theme::keycap_frame_fill(dark, solid),
        )
    } else {
        theme::keycap_frame_fill(dark, solid)
    };
    draw.rect_filled(cap, rad, base_fill);

    // Inner sculpted keycap dish
    let dish = cap
        .shrink2(vec2(1.8 * scale, 1.8 * scale))
        .translate(vec2(0.0, -0.5 * scale));
    let dish_fill = if dark {
        if state.hover {
            Color32::from_rgb(54, 62, 78)
        } else {
            Color32::from_rgb(36, 42, 54)
        }
    } else if state.hover {
        Color32::from_rgb(255, 255, 255)
    } else {
        Color32::from_rgb(245, 248, 252)
    };
    draw.rect_filled(dish, (rad - 1.5 * scale).max(2.0), dish_fill);

    // Rim outline: lit LEDs illuminate the keycap bevel; Paint selection shows bright accent frame.
    let rim_col = if state.selected {
        theme::accent(dark)
    } else if state.hover && (state.paint || !dark) {
        if dark {
            Color32::WHITE
        } else {
            Color32::from_rgb(0, 102, 224)
        }
    } else if lit {
        to_c32(led, if dark { 205 } else { 145 })
    } else if dark {
        Color32::from_white_alpha(28)
    } else {
        Color32::from_black_alpha(38)
    };
    let rim_w = if state.selected {
        (2.0 * scale).clamp(1.6, 3.0)
    } else if lit {
        (1.25 * scale).clamp(1.0, 2.0)
    } else {
        (0.9 * scale).clamp(0.75, 1.3)
    };
    draw.rect_stroke(cap, rad, Stroke::new(rim_w, rim_col));

    // Crisp shine-through legend tinted toward active LED when brightly lit
    let legend_col = if lit {
        let base_txt = if dark {
            Color32::WHITE
        } else {
            Color32::from_rgb(16, 22, 34)
        };
        base_txt.lerp_to_gamma(
            Color32::from_rgb(led.r, led.g, led.b),
            if dark { 0.48 } else { 0.16 },
        )
    } else if dark {
        Color32::from_rgb(220, 228, 240)
    } else {
        Color32::from_rgb(28, 36, 48)
    };

    let base_pt = if key.label.len() > 4 {
        7.8
    } else if key.label.len() > 1 {
        8.6
    } else {
        10.2
    };
    let font_sz = (base_pt * scale).clamp(7.5, 14.5);
    draw.text(
        dish.center(),
        Align2::CENTER_CENTER,
        key.label,
        FontSpec::label(font_sz),
        legend_col,
    );
}

/// Full-capsule Apple Liquid Glass preset / theme row with mini keyboard LED swatch thumbnail.
pub fn preset(
    ui: &mut UiContext,
    id: Id,
    rect: Rect,
    name: &str,
    sample: &[Color; TOTAL_LEDS],
    selected: bool,
) -> UiResponse {
    let r = ui.selection_row(id, rect, selected);
    let thumb = Rect::from_min_size(
        pos2(rect.min.x + 10.0, rect.center().y - 9.0),
        vec2(44.0, 18.0),
    );
    ui.draw.rect(
        thumb,
        6.0,
        Color32::from_rgb(12, 16, 24),
        Stroke::new(
            0.8,
            if selected {
                Color32::from_white_alpha(120)
            } else {
                Color32::from_white_alpha(36)
            },
        ),
    );
    let cols = 12usize;
    let cw = (thumb.width() - 6.0) / cols as f32;
    let ch = 4.0;
    for row in 0..2 {
        for col in 0..cols {
            let idx = ((row * cols + col) * TOTAL_LEDS / 24).min(TOTAL_LEDS - 1);
            let c = sample[idx];
            let dot = Rect::from_min_size(
                pos2(
                    thumb.min.x + 3.0 + col as f32 * cw,
                    thumb.min.y + 4.0 + row as f32 * 6.0,
                ),
                vec2((cw - 1.2).max(1.5), ch),
            );
            ui.draw
                .rect_filled(dot, 1.2, Color32::from_rgb(c.r, c.g, c.b));
        }
    }

    let text_col = if selected {
        ui.palette.text_on_accent
    } else {
        ui.palette.text_primary
    };
    ui.draw.text(
        pos2(thumb.max.x + 10.0, rect.center().y),
        Align2::LEFT_CENTER,
        theme::tr(name),
        FontSpec::label(13.0),
        text_col,
    );
    if selected {
        let chk_r =
            Rect::from_center_size(pos2(rect.max.x - 16.0, rect.center().y), vec2(15.0, 15.0));
        icons::checkmark(&mut ui.draw, chk_r, ui.palette.text_on_accent);
    }
    let _ = SurfaceKind::Selection;
    r
}
