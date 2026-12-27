//! Interactive 75% keyboard canvas, marquee multi-selection, spatial gradients, and Paint controls.

use std::collections::HashSet;

use ajazz_rgb::color::Color;
use ajazz_rgb::layout::{KEYS, TOTAL_LEDS};
use winit::window::CursorIcon;

use crate::engine::input::LogicalKey;
use crate::engine::math::{pos2, vec2, Align2, Color32, Pos2, Rect, Stroke};
use crate::engine::motion::Id;
use crate::engine::text::FontSpec;
use crate::engine::widgets::{taffy_row, TaffyItem, UiContext};
use crate::ipc::HardwareCoordinator;
use crate::theme::{self, tr};

#[derive(Clone, Copy, PartialEq)]
pub enum GradientDirection {
    Horizontal,
    Vertical,
    Diagonal,
    Radial,
}

#[derive(Clone, Copy, PartialEq)]
pub enum PresetTheme {
    Cyberpunk,
    Synthwave,
    ThermalFlame,
    OceanicIce,
    MatrixTerminal,
    GamerWasd,
}

#[derive(Clone, Copy, PartialEq)]
pub enum PresetSelection {
    Wasd,
    Arrows,
    FunctionRow,
    NumberRow,
    Alphas,
    Modifiers,
    All,
}

pub struct KeyboardCanvasState {
    pub custom_colors: [Color; TOTAL_LEDS],
    pub selected_keys: HashSet<&'static str>,
    pub brush: Color,
    pub brush_hex: String,
    pub live_mirror: bool,
    pub gradient_c1: Color,
    pub gradient_c2: Color,
    pub gradient_c3: Option<Color>,
    pub gradient_dir: GradientDirection,
    pub gradient_selected_only: bool,
    rng_state: u32,
    tool: Tool,
    drag_start: Option<Pos2>,
    pub cursor: usize,
}

impl Default for KeyboardCanvasState {
    fn default() -> Self {
        let brush = Color::new(0, 175, 255);
        Self {
            custom_colors: [brush; TOTAL_LEDS],
            selected_keys: HashSet::new(),
            brush,
            brush_hex: brush.to_hex(),
            live_mirror: true,
            gradient_c1: Color::new(255, 0, 128),
            gradient_c2: Color::new(0, 220, 255),
            gradient_c3: None,
            gradient_dir: GradientDirection::Horizontal,
            gradient_selected_only: true,
            rng_state: 0x1337_DEAD,
            tool: Tool::Solid,
            drag_start: None,
            cursor: 0,
        }
    }
}

impl KeyboardCanvasState {
    fn next_rand(&mut self) -> f32 {
        let mut x = self.rng_state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng_state = x;
        (x as f32) / (u32::MAX as f32)
    }

    pub fn select_preset(&mut self, preset: PresetSelection) {
        self.selected_keys.clear();
        for k in KEYS {
            let match_preset = match preset {
                PresetSelection::Wasd => matches!(k.name, "w" | "a" | "s" | "d"),
                PresetSelection::Arrows => matches!(k.name, "up" | "down" | "left" | "right"),
                PresetSelection::FunctionRow => k.row == 0,
                PresetSelection::NumberRow => {
                    k.row == 1
                        && !matches!(k.name, "backspace" | "home" | "grave" | "minus" | "equal")
                }
                PresetSelection::Alphas => {
                    k.name.len() == 1 && k.name.chars().all(|c| c.is_ascii_alphabetic())
                }
                PresetSelection::Modifiers => matches!(
                    k.name,
                    "lctrl"
                        | "rctrl"
                        | "lshift"
                        | "rshift"
                        | "lalt"
                        | "ralt"
                        | "lwin"
                        | "fn"
                        | "tab"
                        | "capslock"
                        | "enter"
                        | "backspace"
                        | "esc"
                        | "del"
                ),
                PresetSelection::All => true,
            };
            if match_preset {
                self.selected_keys.insert(k.name);
            }
        }
    }

    pub fn clear_selection(&mut self) {
        self.selected_keys.clear();
    }

    pub fn paint_selected(&mut self, color: Color) {
        let has_selection = !self.selected_keys.is_empty();
        for key in KEYS {
            if (!has_selection || self.selected_keys.contains(key.name)) && key.hw_idx < TOTAL_LEDS
            {
                self.custom_colors[key.hw_idx] = color;
            }
        }
    }

    pub fn randomize_all(&mut self) {
        for key in KEYS {
            let h = self.next_rand();
            let s = 0.80 + self.next_rand() * 0.20;
            self.custom_colors[key.hw_idx] = Color::from_hsv(h, s, 0.95);
        }
    }

    pub fn randomize_selected(&mut self) {
        let has_selection = !self.selected_keys.is_empty();
        for key in KEYS {
            if !has_selection || self.selected_keys.contains(key.name) {
                let h = self.next_rand();
                let s = 0.80 + self.next_rand() * 0.20;
                self.custom_colors[key.hw_idx] = Color::from_hsv(h, s, 0.95);
            }
        }
    }

    pub fn apply_spatial_gradient(
        &mut self,
        c1: Color,
        c2: Color,
        c3_opt: Option<Color>,
        dir: GradientDirection,
        selected_only: bool,
    ) {
        let min_x = 20.0f32;
        let max_x = 570.0f32;
        let min_y = 30.0f32;
        let max_y = 230.0f32;
        let center_x = (min_x + max_x) * 0.5;
        let center_y = (min_y + max_y) * 0.5;
        let max_radius = ((max_x - center_x).powi(2) + (max_y - center_y).powi(2)).sqrt();

        for key in KEYS {
            if selected_only && !self.selected_keys.contains(key.name) {
                continue;
            }
            let kx = key.rect.center_x();
            let ky = key.rect.center_y();
            let factor = match dir {
                GradientDirection::Horizontal => ((kx - min_x) / (max_x - min_x)).clamp(0.0, 1.0),
                GradientDirection::Vertical => ((ky - min_y) / (max_y - min_y)).clamp(0.0, 1.0),
                GradientDirection::Radial => {
                    let dist = ((kx - center_x).powi(2) + (ky - center_y).powi(2)).sqrt();
                    (dist / max_radius).clamp(0.0, 1.0)
                }
                GradientDirection::Diagonal => {
                    let nx = ((kx - min_x) / (max_x - min_x)).clamp(0.0, 1.0);
                    let ny = ((ky - min_y) / (max_y - min_y)).clamp(0.0, 1.0);
                    ((nx + ny) * 0.5).clamp(0.0, 1.0)
                }
            };
            let color = match c3_opt {
                None => c1.lerp(c2, factor),
                Some(c3) => {
                    if factor < 0.5 {
                        c1.lerp(c2, factor * 2.0)
                    } else {
                        c2.lerp(c3, (factor - 0.5) * 2.0)
                    }
                }
            };
            if key.hw_idx < TOTAL_LEDS {
                self.custom_colors[key.hw_idx] = color;
            }
        }
    }

    pub fn randomize_gradient(&mut self, selected_only: bool) {
        let c1 = Color::from_hsv(self.next_rand(), 0.85, 1.0);
        let c2 = Color::from_hsv((self.next_rand() + 0.3) % 1.0, 0.85, 1.0);
        let c3 = if self.next_rand() > 0.5 {
            Some(Color::from_hsv((self.next_rand() + 0.6) % 1.0, 0.85, 1.0))
        } else {
            None
        };
        let dirs = [
            GradientDirection::Horizontal,
            GradientDirection::Vertical,
            GradientDirection::Radial,
            GradientDirection::Diagonal,
        ];
        let dir = dirs[(self.next_rand() * 4.0) as usize % 4];
        self.gradient_c1 = c1;
        self.gradient_c2 = c2;
        self.gradient_c3 = c3;
        self.gradient_dir = dir;
        self.apply_spatial_gradient(c1, c2, c3, dir, selected_only);
    }

    pub fn apply_preset_theme(&mut self, theme: PresetTheme) {
        let ([c1, c2, c3], dir) = theme.colors();
        if theme != PresetTheme::GamerWasd {
            self.apply_spatial_gradient(c1, c2, Some(c3), dir, false);
            return;
        }
        let alpha_cyan = Color::new(50, 150, 255);
        for key in KEYS {
            let col = if matches!(key.name, "w" | "a" | "s" | "d") {
                c1
            } else if matches!(key.name, "up" | "down" | "left" | "right") {
                c2
            } else if matches!(
                key.name,
                "lctrl"
                    | "rctrl"
                    | "lalt"
                    | "ralt"
                    | "lwin"
                    | "fn"
                    | "lshift"
                    | "rshift"
                    | "esc"
                    | "enter"
                    | "backspace"
                    | "tab"
                    | "capslock"
            ) {
                c3
            } else {
                alpha_cyan
            };
            self.custom_colors[key.hw_idx] = col;
        }
    }
}

impl PresetTheme {
    fn colors(self) -> ([Color; 3], GradientDirection) {
        match self {
            Self::Cyberpunk => (
                [
                    Color::new(0, 242, 254),
                    Color::new(255, 0, 127),
                    Color::new(168, 85, 247),
                ],
                GradientDirection::Diagonal,
            ),
            Self::Synthwave => (
                [
                    Color::new(255, 105, 180),
                    Color::new(147, 51, 234),
                    Color::new(59, 130, 246),
                ],
                GradientDirection::Vertical,
            ),
            Self::ThermalFlame => (
                [
                    Color::new(255, 220, 0),
                    Color::new(255, 69, 0),
                    Color::new(139, 0, 0),
                ],
                GradientDirection::Radial,
            ),
            Self::OceanicIce => (
                [
                    Color::new(125, 218, 196),
                    Color::new(56, 189, 248),
                    Color::new(30, 58, 138),
                ],
                GradientDirection::Horizontal,
            ),
            Self::MatrixTerminal => (
                [
                    Color::new(0, 255, 128),
                    Color::new(0, 128, 64),
                    Color::new(0, 40, 20),
                ],
                GradientDirection::Vertical,
            ),
            Self::GamerWasd => (
                [
                    Color::new(255, 50, 50),
                    Color::new(255, 200, 0),
                    Color::new(138, 43, 226),
                ],
                GradientDirection::Horizontal,
            ),
        }
    }
}

#[derive(Default, Clone, Copy, PartialEq)]
enum Tool {
    #[default]
    Solid,
    Gradient,
    Themes,
}

pub struct Assignments<'a> {
    pub slot: &'a mut usize,
    pub modified: &'a [bool; TOTAL_LEDS],
    pub describe: &'a dyn Fn(usize) -> String,
}

pub fn render_keyboard(
    ui: &mut UiContext,
    state: &mut KeyboardCanvasState,
    slot_rect: Rect,
    frame: &[Color; TOTAL_LEDS],
    custom: bool,
) -> Rect {
    draw_keyboard(ui, state, slot_rect, frame, custom, None)
}

fn neighbor(index: usize, direction: LogicalKey, knob: bool) -> usize {
    let positions = || {
        KEYS.iter()
            .map(|k| (k.hw_idx, k.row, k.rect.center_x()))
            .chain(knob.then_some((ajazz_hid::board::KNOB, 0, 553.)))
    };
    let Some((_, row, x)) = positions().find(|&(id, _, _)| id == index) else {
        return 0;
    };
    positions()
        .filter(|&(_, r, c)| match direction {
            LogicalKey::Left => r == row && c < x,
            LogicalKey::Right => r == row && c > x,
            LogicalKey::Up => r + 1 == row,
            LogicalKey::Down => r == row + 1,
            _ => false,
        })
        .min_by(|a, b| (a.2 - x).abs().total_cmp(&(b.2 - x).abs()))
        .map_or(index, |v| v.0)
}

pub fn draw_keyboard(
    ui: &mut UiContext,
    state: &mut KeyboardCanvasState,
    slot_rect: Rect,
    frame: &[Color; TOTAL_LEDS],
    custom: bool,
    mut assignment: Option<Assignments<'_>>,
) -> Rect {
    let scale = (slot_rect.width() / 568.0)
        .min(slot_rect.height() / 240.0)
        .clamp(0.45, 1.95);
    let size = vec2(568.0, 240.0) * scale;
    let rect = Rect::from_center_size(slot_rect.center(), size);
    let interactive = custom || assignment.is_some();

    let id = Id::new(if assignment.is_some() {
        "keyboard_assign_canvas"
    } else if custom {
        "keyboard_paint_canvas"
    } else {
        "keyboard_preview_canvas"
    });
    let resp = ui.interact(id, rect, interactive);
    if interactive && resp.hovered {
        ui.cursor_hint = CursorIcon::Pointer;
    }

    if let Some(editor) = &mut assignment {
        if resp.focused {
            for k in [
                LogicalKey::Left,
                LogicalKey::Right,
                LogicalKey::Up,
                LogicalKey::Down,
            ] {
                if ui.input.key_pressed(k) {
                    *editor.slot = neighbor(*editor.slot, k, true);
                }
            }
        }
    } else if custom && resp.focused {
        for k in [
            LogicalKey::Left,
            LogicalKey::Right,
            LogicalKey::Up,
            LogicalKey::Down,
        ] {
            if ui.input.key_pressed(k) {
                state.cursor = neighbor(state.cursor, k, false);
            }
        }
    }

    let point = |x: f32, y: f32| rect.min + vec2(x, y) * scale;
    let knob = point(537.0, 29.0);
    let dark = ui.palette.dark;
    let solid = ui.palette.solid;

    if !custom && assignment.is_none() {
        super::keycaps::bounce(&mut ui.draw, rect, frame, dark);
    }
    super::keycaps::case(&mut ui.draw, rect, scale, knob, dark, solid);
    if resp.focus_visible {
        ui.draw_focus_ring(rect, 14.0 * scale);
    }

    let ptr = ui.input.pointer_pos;
    if resp.drag_started {
        state.drag_start = ptr;
    }
    let marquee = state
        .drag_start
        .zip(ptr)
        .filter(|(a, b)| a.distance(*b) > 4.0)
        .map(|(a, b)| Rect::from_two_pos(a, b).intersect(rect));

    let click_ptr = resp.clicked && !ui.focus_via_keyboard && ptr.is_some_and(|p| rect.contains(p));
    let activate_kbd = resp.focused && ui.input.key_pressed(LogicalKey::Space);

    let marker = |draw: &mut crate::engine::paint::DrawList, pos: Pos2| {
        draw.circle_filled(pos, 2.5 * scale, Color32::WHITE);
        draw.circle_stroke(pos, 2.5 * scale, Stroke::new(scale, Color32::BLACK));
    };

    if let Some(editor) = &mut assignment {
        use ajazz_hid::board::KNOB;
        let over = ptr
            .is_some_and(|pt| pt.distance(knob) < 18.0 * scale && !ui.pointer_blocked_by_popup(pt));
        if over {
            ui.request_tooltip(
                Rect::from_center_size(knob, vec2(36.0, 36.0) * scale),
                format!("{} · {}", tr("Knob press"), (editor.describe)(KNOB)),
            );
            if click_ptr {
                *editor.slot = KNOB;
            }
        }
        if *editor.slot == KNOB || over {
            let stroke_w = if *editor.slot == KNOB { 2.0 } else { 1.0 };
            ui.draw
                .circle_stroke(knob, 18.0 * scale, Stroke::new(stroke_w, Color32::WHITE));
        }
        if editor.modified[KNOB] {
            marker(&mut ui.draw, knob + vec2(8.0, -8.0) * scale);
        }
    }

    for key in KEYS {
        let k = key.rect;
        let cap = Rect::from_min_size(point(k.x - 16.0, k.y - 28.0), vec2(k.w, k.h) * scale)
            .shrink(2.45 * scale);
        let over = interactive
            && ptr.is_some_and(|pos| cap.contains(pos) && !ui.pointer_blocked_by_popup(pos));
        if over && click_ptr {
            state.cursor = key.hw_idx;
            if let Some(editor) = &mut assignment {
                *editor.slot = key.hw_idx;
            }
        }
        if custom
            && marquee.is_none()
            && ((over && click_ptr) || (activate_kbd && state.cursor == key.hw_idx))
            && !state.selected_keys.remove(key.name)
        {
            state.selected_keys.insert(key.name);
        }
        if custom && resp.drag_stopped {
            if let Some(m) = marquee {
                if m.intersects(cap) {
                    state.selected_keys.insert(key.name);
                }
            }
        }
        let selected = (custom && state.selected_keys.contains(key.name))
            || assignment
                .as_ref()
                .is_some_and(|editor| *editor.slot == key.hw_idx);
        let led = if custom {
            state.custom_colors[key.hw_idx]
        } else {
            frame[key.hw_idx]
        };
        super::keycaps::cap(
            &mut ui.draw,
            key,
            cap,
            led,
            scale,
            dark,
            solid,
            super::keycaps::CapState {
                paint: custom,
                hover: over,
                selected,
            },
        );
        if assignment
            .as_ref()
            .is_some_and(|editor| editor.modified[key.hw_idx])
        {
            marker(&mut ui.draw, cap.right_top() + vec2(-5.0, 5.0) * scale);
        }
        if resp.focused && custom && state.cursor == key.hw_idx {
            ui.draw.rect_stroke(
                cap.shrink(2.5 * scale),
                3.0 * scale,
                Stroke::new(2.4, Color32::BLACK),
            );
            ui.draw.rect_stroke(
                cap.shrink(2.5 * scale),
                3.0 * scale,
                Stroke::new(1.4, Color32::WHITE),
            );
        }
        if over {
            let tip = if let Some(editor) = &assignment {
                format!("{} · {}", key.label, (editor.describe)(key.hw_idx))
            } else {
                format!("{} · {}", key.label, led.to_hex())
            };
            ui.request_tooltip(cap, tip);
        }
    }

    if resp.drag_stopped || !ui.input.primary_down {
        state.drag_start = None;
    }
    if ui.input.primary_down {
        if let Some(m) = marquee {
            ui.draw.rect(
                m,
                3.0,
                Color32::from_white_alpha(28),
                Stroke::new(1.0, Color32::WHITE),
            );
        }
    }
    rect
}

/// Quick-select full-capsule bar anchored beneath keyboard in Paint view.
pub fn selection(ui: &mut UiContext, origin: Pos2, width: f32, s: &mut KeyboardCanvasState) -> f32 {
    let presets = [
        ("WASD", PresetSelection::Wasd),
        ("Arrows", PresetSelection::Arrows),
        ("F keys", PresetSelection::FunctionRow),
        ("Numbers", PresetSelection::NumberRow),
        ("Letters", PresetSelection::Alphas),
        ("Modifiers", PresetSelection::Modifiers),
        ("All", PresetSelection::All),
    ];
    let h = 42.0;
    let tray = Rect::from_min_size(origin, vec2(width, h));
    ui.pill(tray, None);

    let inner = tray.shrink2(vec2(8.0, 6.0));
    let mut x = inner.min.x;
    for (name, preset) in presets {
        let lbl = tr(name);
        let tw = ui.text.measure(lbl, FontSpec::label(12.0), Some(140.0)).x + 20.0;
        if x + tw > inner.max.x - 76.0 {
            break;
        }
        let br = Rect::from_min_size(pos2(x, inner.min.y), vec2(tw, inner.height()));
        if ui
            .capsule_button(Id::new(("sel_preset", name)), br, lbl, false)
            .clicked
        {
            s.select_preset(preset);
        }
        x += tw + 5.0;
    }
    if !s.selected_keys.is_empty() {
        let des = tr("Deselect");
        let dw = (ui.text.measure(des, FontSpec::label(12.0), Some(120.0)).x + 20.0).min(88.0);
        let dr = Rect::from_min_size(
            pos2(inner.max.x - dw, inner.min.y),
            vec2(dw, inner.height()),
        );
        if ui
            .capsule_button(Id::new("sel_deselect"), dr, des, false)
            .clicked
        {
            s.clear_selection();
        }
    }
    h
}

const THEMES: [(PresetTheme, &str); 6] = [
    (PresetTheme::Cyberpunk, "Neon Twilight"),
    (PresetTheme::Synthwave, "Sunset Drift"),
    (PresetTheme::ThermalFlame, "Thermal Flame"),
    (PresetTheme::OceanicIce, "Arctic Ice"),
    (PresetTheme::MatrixTerminal, "Matrix Terminal"),
    (PresetTheme::GamerWasd, "WASD Highlight"),
];

fn theme_samples() -> &'static [[Color; TOTAL_LEDS]; THEMES.len()] {
    static FRAMES: std::sync::OnceLock<[[Color; TOTAL_LEDS]; THEMES.len()]> =
        std::sync::OnceLock::new();
    FRAMES.get_or_init(|| {
        let mut canvas = KeyboardCanvasState::default();
        THEMES.map(|(theme, _)| {
            canvas.apply_preset_theme(theme);
            canvas.custom_colors
        })
    })
}

pub fn paint_controls(
    ui: &mut UiContext,
    origin: Pos2,
    width: f32,
    s: &mut KeyboardCanvasState,
    hw: &mut HardwareCoordinator,
    msg: &mut Option<(String, bool)>,
) -> f32 {
    let mut y = origin.y;
    ui.draw.text(
        pos2(origin.x, y + 10.0),
        Align2::LEFT_CENTER,
        tr("Key colors"),
        FontSpec::title(18.0),
        ui.palette.text_primary,
    );
    y += 30.0;

    let mut tool_idx = match s.tool {
        Tool::Solid => 0,
        Tool::Gradient => 1,
        Tool::Themes => 2,
    };
    if ui
        .segmented(
            Id::new("paint_tool"),
            Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0)),
            &[tr("Solid"), tr("Gradient"), tr("Themes")],
            &mut tool_idx,
        )
        .changed
    {
        s.tool = match tool_idx {
            1 => Tool::Gradient,
            2 => Tool::Themes,
            _ => Tool::Solid,
        };
    }
    y += 44.0;

    let before = s.custom_colors;
    let n = s.selected_keys.len();
    let selected = n > 0;
    let scope = if selected {
        format!("{} {}", n, tr("selected"))
    } else {
        tr("All keys").to_string()
    };

    match s.tool {
        Tool::Solid => {
            y += theme::section_heading(ui, pos2(origin.x, y), width, &scope);
            let mut picked: Option<Color> = None;
            if let Some(c) = quick_swatches(ui, pos2(origin.x, y), width, s.brush) {
                picked = Some(c);
            }
            y += 34.0;

            let row = taffy_row(
                Rect::from_min_size(pos2(origin.x, y), vec2(width, 30.0)),
                &[
                    TaffyItem::Fixed(34.0),
                    TaffyItem::Grow(1.0),
                    TaffyItem::Fixed(72.0),
                ],
                8.0,
            );
            let mut well_rgb = {
                let c = parse_hex(&s.brush_hex).unwrap_or(s.brush);
                [c.r, c.g, c.b]
            };
            if ui
                .color_swatch(Id::new("paint_well"), row[0], &mut well_rgb)
                .changed
            {
                picked = Some(Color::new(well_rgb[0], well_rgb[1], well_rgb[2]));
            }
            let hex_resp = ui.text_input(Id::new("paint_hex"), row[1], &mut s.brush_hex, "#RRGGBB");
            if s.brush_hex.len() > 7 {
                s.brush_hex.truncate(7);
            }
            let parsed = parse_hex(&s.brush_hex);
            let paint_btn =
                ui.capsule_button(Id::new("paint_apply_hex"), row[2], tr("Paint"), false);
            if parsed.is_some()
                && (paint_btn.clicked
                    || (hex_resp.focused && ui.input.key_pressed(LogicalKey::Enter)))
            {
                picked = parsed;
            }
            y += 38.0;

            if let Some(c) = picked {
                s.brush = c;
                s.brush_hex = c.to_hex();
                s.paint_selected(c);
            }
            if parse_hex(&s.brush_hex).is_none() {
                y += theme::hint_label(
                    ui,
                    pos2(origin.x, y),
                    "Enter a hex color like #4080FF.",
                    width,
                );
            }

            y += 6.0;
            theme::hairline_divider(ui, y, origin.x, origin.x + width);
            y += 10.0;

            if selected {
                if ui
                    .capsule_button(
                        Id::new("paint_rand_sel"),
                        Rect::from_min_size(pos2(origin.x, y), vec2(width, 30.0)),
                        tr("Randomize Selection"),
                        false,
                    )
                    .clicked
                {
                    s.randomize_selected();
                }
                y += 36.0;
            }
            if ui
                .capsule_button(
                    Id::new("paint_rand_all"),
                    Rect::from_min_size(pos2(origin.x, y), vec2(width, 30.0)),
                    tr("Randomize All"),
                    false,
                )
                .clicked
            {
                s.randomize_all();
            }
            y += 36.0;
            if ui
                .capsule_button(
                    Id::new("paint_clear_off"),
                    Rect::from_min_size(pos2(origin.x, y), vec2(width, 30.0)),
                    tr("Turn All Keys Off"),
                    false,
                )
                .clicked
            {
                s.custom_colors = [Color::BLACK; TOTAL_LEDS];
            }
            y += 38.0;
        }
        Tool::Gradient => {
            ui.draw.text(
                pos2(origin.x, y),
                Align2::LEFT_TOP,
                tr("Direction"),
                FontSpec::body(12.5),
                ui.palette.text_secondary,
            );
            y += 18.0;
            let mut dir_idx = match s.gradient_dir {
                GradientDirection::Horizontal => 0,
                GradientDirection::Vertical => 1,
                GradientDirection::Diagonal => 2,
                GradientDirection::Radial => 3,
            };
            let dirs = [
                (tr("Horizontal"), 0usize),
                (tr("Vertical"), 1),
                (tr("Diagonal"), 2),
                (tr("Radial"), 3),
            ];
            if ui
                .picker(
                    Id::new("grad_dir"),
                    Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0)),
                    dirs[dir_idx].0,
                    &dirs,
                    &mut dir_idx,
                )
                .changed
            {
                s.gradient_dir = match dir_idx {
                    1 => GradientDirection::Vertical,
                    2 => GradientDirection::Diagonal,
                    3 => GradientDirection::Radial,
                    _ => GradientDirection::Horizontal,
                };
            }
            y += 42.0;

            ui.draw.text(
                pos2(origin.x, y),
                Align2::LEFT_TOP,
                tr("Colors"),
                FontSpec::body(12.5),
                ui.palette.text_secondary,
            );
            y += 20.0;

            // Live interactive gradient stop bar
            let stop_row = if s.gradient_c3.is_some() {
                taffy_row(
                    Rect::from_min_size(pos2(origin.x, y), vec2(width, 28.0)),
                    &[
                        TaffyItem::Fixed(34.0),
                        TaffyItem::Grow(1.0),
                        TaffyItem::Fixed(34.0),
                        TaffyItem::Grow(1.0),
                        TaffyItem::Fixed(34.0),
                    ],
                    6.0,
                )
            } else {
                taffy_row(
                    Rect::from_min_size(pos2(origin.x, y), vec2(width, 28.0)),
                    &[
                        TaffyItem::Fixed(34.0),
                        TaffyItem::Grow(1.0),
                        TaffyItem::Fixed(34.0),
                    ],
                    6.0,
                )
            };
            let mut rgb1 = [s.gradient_c1.r, s.gradient_c1.g, s.gradient_c1.b];
            if ui
                .color_swatch(Id::new("grad_c1"), stop_row[0], &mut rgb1)
                .changed
            {
                s.gradient_c1 = Color::new(rgb1[0], rgb1[1], rgb1[2]);
            }
            let mut rgb2 = [s.gradient_c2.r, s.gradient_c2.g, s.gradient_c2.b];
            if ui
                .color_swatch(Id::new("grad_c2"), stop_row[2], &mut rgb2)
                .changed
            {
                s.gradient_c2 = Color::new(rgb2[0], rgb2[1], rgb2[2]);
            }
            let c1_32 = Color32::from_rgb(s.gradient_c1.r, s.gradient_c1.g, s.gradient_c1.b);
            let c2_32 = Color32::from_rgb(s.gradient_c2.r, s.gradient_c2.g, s.gradient_c2.b);
            draw_grad_bar(&mut ui.draw, stop_row[1], c1_32, c2_32);
            if let Some(c3) = &mut s.gradient_c3 {
                let mut rgb3 = [c3.r, c3.g, c3.b];
                if ui
                    .color_swatch(Id::new("grad_c3"), stop_row[4], &mut rgb3)
                    .changed
                {
                    *c3 = Color::new(rgb3[0], rgb3[1], rgb3[2]);
                }
                let c3_32 = Color32::from_rgb(c3.r, c3.g, c3.b);
                draw_grad_bar(&mut ui.draw, stop_row[3], c2_32, c3_32);
            }
            y += 38.0;

            let mut third = s.gradient_c3.is_some();
            ui.draw.text(
                pos2(origin.x, y + 13.0),
                Align2::LEFT_CENTER,
                tr("Third color"),
                FontSpec::body(13.0),
                ui.palette.text_primary,
            );
            if ui
                .toggle(
                    Id::new("grad_third"),
                    Rect::from_min_size(pos2(origin.x + width - 44.0, y), vec2(44.0, 26.0)),
                    &mut third,
                )
                .changed
            {
                s.gradient_c3 = third.then_some(Color::ORANGE);
            }
            y += 34.0;

            if selected {
                ui.draw.text(
                    pos2(origin.x, y + 13.0),
                    Align2::LEFT_CENTER,
                    tr("Selected keys only"),
                    FontSpec::body(13.0),
                    ui.palette.text_primary,
                );
                ui.toggle(
                    Id::new("grad_sel_only"),
                    Rect::from_min_size(pos2(origin.x + width - 44.0, y), vec2(44.0, 26.0)),
                    &mut s.gradient_selected_only,
                );
                y += 34.0;
            }
            let only = selected && s.gradient_selected_only;
            if ui
                .capsule_button(
                    Id::new("grad_fill"),
                    Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0)),
                    tr(if only {
                        "Fill Selection"
                    } else {
                        "Fill Keyboard"
                    }),
                    false,
                )
                .clicked
            {
                s.apply_spatial_gradient(
                    s.gradient_c1,
                    s.gradient_c2,
                    s.gradient_c3,
                    s.gradient_dir,
                    only,
                );
            }
            y += 38.0;
            if ui
                .capsule_button(
                    Id::new("grad_random"),
                    Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0)),
                    tr("Random Gradient"),
                    false,
                )
                .clicked
            {
                s.randomize_gradient(only);
            }
            y += 42.0;
        }
        Tool::Themes => {
            y += theme::hint_label(ui, pos2(origin.x, y), "Applies to all keys", width);
            y += 4.0;
            for ((theme_id, name), frame) in THEMES.into_iter().zip(theme_samples()) {
                let selected_theme = KEYS.iter().all(|k| before[k.hw_idx] == frame[k.hw_idx]);
                let pr = Rect::from_min_size(pos2(origin.x, y), vec2(width, 34.0));
                if super::keycaps::preset(
                    ui,
                    Id::new(("paint_theme", name)),
                    pr,
                    name,
                    frame,
                    selected_theme,
                )
                .clicked
                {
                    s.apply_preset_theme(theme_id);
                }
                y += 38.0;
            }
            y += 4.0;
        }
    }

    theme::hairline_divider(ui, y, origin.x, origin.x + width);
    y += 10.0;

    let before_live = s.live_mirror;
    ui.draw.text(
        pos2(origin.x, y + 13.0),
        Align2::LEFT_CENTER,
        tr("Live preview on keyboard"),
        FontSpec::body(13.0),
        ui.palette.text_primary,
    );
    ui.toggle(
        Id::new("paint_live"),
        Rect::from_min_size(pos2(origin.x + width - 44.0, y), vec2(44.0, 26.0)),
        &mut s.live_mirror,
    );
    y += 36.0;

    if s.live_mirror != before_live || s.custom_colors != before {
        *msg = None;
        if s.live_mirror {
            hw.update_custom_live(&s.custom_colors, 5);
        }
    }

    if ui
        .primary_button(
            Id::new("paint_save_kb"),
            Rect::from_min_size(pos2(origin.x, y), vec2(width, 34.0)),
            tr("Save to Keyboard"),
        )
        .clicked
    {
        *msg = Some(match hw.upload_custom_matrix(&s.custom_colors, 5) {
            Ok(()) => ("Colors sent to keyboard.".into(), true),
            Err(e) => (e, false),
        });
    }
    y += 42.0;

    if let Some((text, ok)) = msg {
        let col = if *ok {
            theme::success_ink(ui.palette.dark)
        } else {
            theme::danger_ink(ui.palette.dark)
        };
        ui.draw.text_wrapped(
            pos2(origin.x, y),
            Align2::LEFT_TOP,
            text.as_str(),
            FontSpec::caption(12.0),
            col,
            width,
        );
        y += 22.0;
    }

    y - origin.y
}

fn draw_grad_bar(draw: &mut crate::engine::paint::DrawList, r: Rect, c1: Color32, c2: Color32) {
    let steps = 12usize;
    let bar = Rect::from_center_size(r.center(), vec2(r.width(), 10.0));
    let sw = bar.width() / steps as f32;
    for i in 0..steps {
        let t = i as f32 / (steps - 1) as f32;
        draw.rect_filled(
            Rect::from_min_size(
                pos2(bar.min.x + i as f32 * sw, bar.min.y),
                vec2(sw + 0.5, bar.height()),
            ),
            2.0,
            c1.lerp_to_gamma(c2, t),
        );
    }
}

pub fn quick_swatches(ui: &mut UiContext, pos: Pos2, width: f32, current: Color) -> Option<Color> {
    const SWATCHES: [Color; 8] = [
        Color::new(255, 69, 58),
        Color::new(255, 159, 10),
        Color::new(255, 214, 10),
        Color::new(48, 209, 88),
        Color::new(50, 210, 255),
        Color::new(10, 132, 255),
        Color::new(191, 90, 242),
        Color::WHITE,
    ];
    let step = (width / 8.0).min(30.0);
    let mut picked = None;
    for (i, c) in SWATCHES.into_iter().enumerate() {
        let sr = Rect::from_min_size(pos2(pos.x + i as f32 * step, pos.y), vec2(22.0, 22.0));
        let r = ui.interact(Id::new(("quick_swatch", i)), sr, false);
        let active = c == current;
        ui.draw.rect(
            sr,
            11.0,
            Color32::from_rgb(c.r, c.g, c.b),
            Stroke::new(
                if active { 2.2 } else { 1.0 },
                if active {
                    Color32::WHITE
                } else {
                    Color32::from_white_alpha(64)
                },
            ),
        );
        if r.clicked {
            picked = Some(c);
        }
    }
    picked
}

fn parse_hex(s: &str) -> Option<Color> {
    let hex = s.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(Color::new(r, g, b))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::widgets::UiPalette;

    #[test]
    fn every_theme_sample_matches_the_colors_applied_to_visible_keys() {
        let mut canvas = KeyboardCanvasState::default();
        canvas.select_preset(PresetSelection::Wasd);
        for ((theme, _), frame) in THEMES.into_iter().zip(theme_samples()) {
            canvas.custom_colors.fill(Color::BLACK);
            canvas.apply_preset_theme(theme);
            for k in KEYS {
                assert_eq!(canvas.custom_colors[k.hw_idx], frame[k.hw_idx]);
            }
        }
    }

    #[test]
    fn letters_select_only_letter_keys() {
        let mut state = KeyboardCanvasState::default();
        state.select_preset(PresetSelection::Alphas);
        assert_eq!(state.selected_keys.len(), 26);
    }

    #[test]
    fn marquee_commits_selection_on_release() {
        let mut state = KeyboardCanvasState::default();
        let mut ui = UiContext::new();
        let slot = Rect::from_min_size(Pos2::ZERO, vec2(568.0, 240.0));
        let start = pos2(18.0, 18.0);
        let end = pos2(112.0, 50.0);

        ui.begin_frame(vec2(584.0, 280.0), 1.0, 0.016, 0.0, UiPalette::glass_dark());
        ui.input.on_cursor_moved(start);
        ui.input.primary_down = true;
        ui.input.primary_pressed = true;
        render_keyboard(&mut ui, &mut state, slot, &[Color::BLACK; TOTAL_LEDS], true);
        ui.end_frame();

        ui.begin_frame(
            vec2(584.0, 280.0),
            1.0,
            0.016,
            0.016,
            UiPalette::glass_dark(),
        );
        ui.input.on_cursor_moved(end);
        ui.input.primary_down = true;
        render_keyboard(&mut ui, &mut state, slot, &[Color::BLACK; TOTAL_LEDS], true);
        ui.end_frame();

        ui.begin_frame(
            vec2(584.0, 280.0),
            1.0,
            0.016,
            0.032,
            UiPalette::glass_dark(),
        );
        ui.input.on_cursor_moved(end);
        ui.input.primary_down = false;
        ui.input.primary_released = true;
        render_keyboard(&mut ui, &mut state, slot, &[Color::BLACK; TOTAL_LEDS], true);
        ui.end_frame();

        assert!(state.selected_keys.contains("esc") && state.selected_keys.contains("f1"));
        assert!(!state.selected_keys.contains("tab"));
    }

    #[test]
    fn clicking_the_knob_selects_its_binding_without_painting_a_key() {
        let mut ui = UiContext::new();
        let mut state = KeyboardCanvasState::default();
        let mut slot_val = 0;
        let slot = Rect::from_min_size(Pos2::ZERO, vec2(568.0, 240.0));
        let pos = pos2(537.0, 29.0);

        for (pressed, released, down) in [(true, false, true), (false, true, false)] {
            ui.begin_frame(vec2(568.0, 240.0), 1.0, 0.016, 0.0, UiPalette::glass_dark());
            ui.input.on_cursor_moved(pos);
            ui.input.primary_pressed = pressed;
            ui.input.primary_released = released;
            ui.input.primary_down = down;
            draw_keyboard(
                &mut ui,
                &mut state,
                slot,
                &[Color::BLACK; TOTAL_LEDS],
                false,
                Some(Assignments {
                    slot: &mut slot_val,
                    modified: &[true; TOTAL_LEDS],
                    describe: &|i| i.to_string(),
                }),
            );
            ui.end_frame();
        }
        assert_eq!(slot_val, ajazz_hid::board::KNOB);
        assert!(state.selected_keys.is_empty());
    }

    #[test]
    fn cursor_reaches_every_physical_key_and_knob_only_when_assigning() {
        for knob in [false, true] {
            let mut reached = HashSet::from([0]);
            let mut todo = vec![0];
            while let Some(index) = todo.pop() {
                for direction in [
                    LogicalKey::Left,
                    LogicalKey::Right,
                    LogicalKey::Up,
                    LogicalKey::Down,
                ] {
                    let next = neighbor(index, direction, knob);
                    if reached.insert(next) {
                        todo.push(next);
                    }
                }
            }
            for key in KEYS {
                assert!(reached.contains(&key.hw_idx), "{}", key.name);
            }
            assert_eq!(reached.contains(&ajazz_hid::board::KNOB), knob);
        }
    }

    #[test]
    fn paint_keyboard_focus_uses_arrows_and_space_without_moving_pointer() {
        let mut ui = UiContext::new();
        let mut state = KeyboardCanvasState::default();
        let slot = Rect::from_min_size(Pos2::ZERO, vec2(568.0, 240.0));
        ui.begin_frame(vec2(620.0, 325.0), 1.0, 0.016, 0.0, UiPalette::glass_dark());
        render_keyboard(&mut ui, &mut state, slot, &[Color::BLACK; TOTAL_LEDS], true);
        ui.end_frame();

        for key in [LogicalKey::Tab, LogicalKey::Right, LogicalKey::Space] {
            ui.begin_frame(
                vec2(620.0, 325.0),
                1.0,
                0.016,
                0.016,
                UiPalette::glass_dark(),
            );
            ui.input.keys_pressed.push(key);
            render_keyboard(&mut ui, &mut state, slot, &[Color::BLACK; TOTAL_LEDS], true);
            ui.end_frame();
        }
        assert_eq!(state.selected_keys, HashSet::from(["f1"]));
    }
}
