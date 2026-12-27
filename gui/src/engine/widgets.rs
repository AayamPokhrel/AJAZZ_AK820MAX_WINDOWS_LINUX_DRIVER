//! Immediate-mode Apple Liquid Glass widgets, focus/overlay/scroll state, and Taffy flex layout helpers.

use std::collections::HashMap;
use std::ops::RangeInclusive;

use arboard::Clipboard;
use taffy::prelude::*;
use winit::window::CursorIcon;

use crate::engine::input::{InputState, LogicalKey};
use crate::engine::math::{pos2, vec2, Align2, Color32, Pos2, Rect, Stroke, Vec2};
use crate::engine::motion::{Id, MotionEngine};
use crate::engine::paint::{DrawList, GlassCmd, SurfaceKind, TextureAsset};
use crate::engine::text::{FontSpec, TextEngine};

#[derive(Clone, Debug)]
pub struct UiPalette {
    pub dark: bool,
    pub solid: bool,
    pub reduce_motion: bool,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub text_on_accent: Color32,
    pub accent: Color32,
    pub surface_trough: Color32,
    pub solid_sheet: Color32,
    pub solid_card: Color32,
    pub solid_button: Color32,
    pub solid_hairline: Color32,
    pub focus_ring: Color32,
    pub danger: Color32,
    pub success: Color32,
    pub warning: Color32,
}

impl Default for UiPalette {
    fn default() -> Self {
        Self::glass_dark()
    }
}

impl UiPalette {
    pub fn glass_dark() -> Self {
        Self {
            dark: true,
            solid: false,
            reduce_motion: false,
            text_primary: Color32::from_rgb(245, 248, 253),
            text_secondary: Color32::from_rgb(184, 198, 222),
            text_muted: Color32::from_rgb(142, 160, 190),
            text_on_accent: Color32::WHITE,
            accent: Color32::from_rgb(10, 132, 255),
            surface_trough: Color32::from_white_alpha(52),
            solid_sheet: Color32::from_rgb(26, 31, 42),
            solid_card: Color32::from_rgb(33, 39, 52),
            solid_button: Color32::from_rgb(44, 52, 68),
            solid_hairline: Color32::from_rgb(76, 88, 112),
            focus_ring: Color32::from_rgb(72, 168, 255),
            danger: Color32::from_rgb(255, 69, 58),
            success: Color32::from_rgb(48, 209, 88),
            warning: Color32::from_rgb(255, 179, 64),
        }
    }

    pub fn glass_light() -> Self {
        Self {
            dark: false,
            solid: false,
            reduce_motion: false,
            text_primary: Color32::from_rgb(14, 20, 31),
            text_secondary: Color32::from_rgb(56, 70, 92),
            text_muted: Color32::from_rgb(90, 106, 130),
            text_on_accent: Color32::from_rgb(12, 15, 20),
            accent: Color32::from_rgb(0, 102, 224),
            surface_trough: Color32::from_black_alpha(44),
            solid_sheet: Color32::from_rgb(240, 244, 250),
            solid_card: Color32::from_rgb(230, 236, 245),
            solid_button: Color32::from_rgb(218, 226, 238),
            solid_hairline: Color32::from_rgb(164, 176, 198),
            focus_ring: Color32::from_rgb(0, 102, 232),
            danger: Color32::from_rgb(215, 0, 21),
            success: Color32::from_rgb(24, 138, 60),
            warning: Color32::from_rgb(178, 94, 0),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct UiResponse {
    pub rect: Rect,
    pub hovered: bool,
    pub held: bool,
    pub clicked: bool,
    pub secondary_clicked: bool,
    pub changed: bool,
    pub drag_started: bool,
    pub dragged: bool,
    pub drag_stopped: bool,
    pub focused: bool,
    pub focus_visible: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ScrollState {
    pub offset: f32,
    pub content_h: f32,
    pub dragging_bar: bool,
    pub drag_start_y: f32,
    pub drag_start_off: f32,
}

#[derive(Clone, Debug)]
struct PickerPopup {
    id: Id,
    anchor: Rect,
    items: Vec<(String, usize)>,
    selected_idx: usize,
}

#[derive(Clone, Copy, Debug)]
struct ColorPopup {
    id: Id,
    anchor: Rect,
    hsv: [f32; 3],
    dragging_sv: bool,
    dragging_hue: bool,
}

#[derive(Clone, Debug, Default)]
struct TextCursor {
    byte_pos: usize,
    select_all: bool,
}

pub struct UiContext {
    pub draw: DrawList,
    pub text: TextEngine,
    pub motion: MotionEngine,
    pub input: InputState,
    pub palette: UiPalette,
    pub viewport: Vec2,
    pub scale: f32,
    pub time_secs: f64,
    pub active_id: Option<Id>,
    pub focused_id: Option<Id>,
    pub focus_via_keyboard: bool,
    pub cursor_hint: CursorIcon,
    pub hide_cursor: bool,
    pub wants_repaint: bool,
    pub copy_override: Option<String>,

    focus_order: Vec<Id>,
    scroll_states: HashMap<Id, ScrollState>,
    text_cursors: HashMap<Id, TextCursor>,
    active_picker: Option<PickerPopup>,
    picker_result: Option<(Id, usize)>,
    active_color: Option<ColorPopup>,
    color_result: Option<(Id, [u8; 3])>,
    tooltip_queue: Option<(Rect, String)>,
    popup_rect_this_frame: Option<Rect>,
    clipboard: Option<Clipboard>,
}

impl Default for UiContext {
    fn default() -> Self {
        Self::new()
    }
}

impl UiContext {
    pub fn new() -> Self {
        Self {
            draw: DrawList::new(),
            text: TextEngine::new(),
            motion: MotionEngine::default(),
            input: InputState::default(),
            palette: UiPalette::glass_dark(),
            viewport: vec2(1160.0, 740.0),
            scale: 1.0,
            time_secs: 0.0,
            active_id: None,
            focused_id: None,
            focus_via_keyboard: false,
            cursor_hint: CursorIcon::Default,
            hide_cursor: false,
            wants_repaint: false,
            copy_override: None,
            focus_order: Vec::with_capacity(64),
            scroll_states: HashMap::new(),
            text_cursors: HashMap::new(),
            active_picker: None,
            picker_result: None,
            active_color: None,
            color_result: None,
            tooltip_queue: None,
            popup_rect_this_frame: None,
            clipboard: Clipboard::new().ok(),
        }
    }

    pub fn begin_frame(
        &mut self,
        viewport: Vec2,
        scale: f32,
        dt: f32,
        time_secs: f64,
        palette: UiPalette,
    ) {
        self.viewport = viewport;
        self.scale = scale.max(0.5);
        self.time_secs = time_secs;
        let reduce_motion = palette.reduce_motion;
        self.palette = palette;
        self.draw.clear();
        self.text.begin_frame();
        self.motion.begin_frame(dt, reduce_motion);
        self.focus_order.clear();
        self.cursor_hint = CursorIcon::Default;
        self.hide_cursor = false;
        self.wants_repaint = false;
        self.tooltip_queue = None;

        // Precompute active popup rect so underlying controls yield pointer hit-testing cleanly.
        self.popup_rect_this_frame = if let Some(p) = &self.active_picker {
            Some(picker_popup_rect(p.anchor, p.items.len(), viewport))
        } else {
            self.active_color
                .as_ref()
                .map(|c| color_popup_rect(c.anchor, viewport))
        };

        if self.input.key_pressed(LogicalKey::Escape) {
            self.active_picker = None;
            self.active_color = None;
            self.active_id = None;
        }
    }

    pub fn end_frame(&mut self) -> bool {
        // Tab / Shift+Tab focus traversal over widgets registered this frame
        if self.input.key_pressed(LogicalKey::Tab) && !self.focus_order.is_empty() {
            self.focus_via_keyboard = true;
            let reverse = self.input.modifiers.shift;
            let next_idx = match self
                .focused_id
                .and_then(|f| self.focus_order.iter().position(|&id| id == f))
            {
                Some(i) => {
                    if reverse {
                        (i + self.focus_order.len() - 1) % self.focus_order.len()
                    } else {
                        (i + 1) % self.focus_order.len()
                    }
                }
                None => {
                    if reverse {
                        self.focus_order.len() - 1
                    } else {
                        0
                    }
                }
            };
            self.focused_id = Some(self.focus_order[next_idx]);
        }

        self.render_overlays();
        if self.input.primary_released {
            self.active_id = None;
        }
        self.draw.finish();
        let active = self.motion.any_active || self.wants_repaint || self.focused_id.is_some();
        self.input.end_frame();
        active
    }

    pub fn register_focusable(&mut self, id: Id) {
        self.focus_order.push(id);
    }

    pub fn pointer_blocked_by_popup(&self, pos: Pos2) -> bool {
        self.popup_rect_this_frame.is_some_and(|r| r.contains(pos))
    }

    pub fn pointer_blocked_outside_current(&self) -> bool {
        self.input
            .pointer_pos
            .is_some_and(|p| self.pointer_blocked_by_popup(p))
    }

    /// Hit-test a rectangular control safely (respecting clip rect and open overlay blocking).
    pub fn interact(&mut self, id: Id, rect: Rect, focusable: bool) -> UiResponse {
        if focusable {
            self.register_focusable(id);
        }
        let clip = self.draw.clip_rect();
        let hit_rect = rect.intersect(clip);
        let ptr = self.input.pointer_pos;
        let blocked = ptr.is_some_and(|p| self.pointer_blocked_by_popup(p));
        let hovered = !blocked
            && hit_rect.is_positive()
            && ptr.is_some_and(|p| hit_rect.contains(p))
            && (self.active_id.is_none() || self.active_id == Some(id));

        let mut drag_started = false;
        let mut drag_stopped = false;

        if hovered && self.input.primary_pressed {
            self.active_id = Some(id);
            drag_started = true;
            if focusable {
                self.focused_id = Some(id);
                self.focus_via_keyboard = false;
            } else {
                self.focused_id = None;
            }
        }

        let held = self.active_id == Some(id) && self.input.primary_down;
        let dragged = held && self.input.pointer_delta.length_sq() > 0.0;
        let clicked = (self.active_id == Some(id) && self.input.primary_released && hovered)
            || (self.focused_id == Some(id)
                && self.focus_via_keyboard
                && (self.input.key_pressed(LogicalKey::Space)
                    || self.input.key_pressed(LogicalKey::Enter)));
        if self.active_id == Some(id) && self.input.primary_released {
            drag_stopped = true;
        }
        let secondary_clicked = hovered && self.input.right_released;
        let focused = self.focused_id == Some(id);
        let focus_visible = focused && self.focus_via_keyboard;

        UiResponse {
            rect,
            hovered,
            held,
            clicked,
            secondary_clicked,
            changed: false,
            drag_started,
            dragged,
            drag_stopped,
            focused,
            focus_visible,
        }
    }

    pub fn draw_focus_ring(&mut self, rect: Rect, radius: f32) {
        self.draw.rect_stroke(
            rect.expand(2.0),
            radius + 2.0,
            Stroke::new(2.0, self.palette.focus_ring),
        );
    }

    pub fn request_tooltip(&mut self, anchor: Rect, text: impl Into<String>) {
        if self
            .input
            .pointer_pos
            .is_some_and(|p| anchor.contains(p) && !self.pointer_blocked_by_popup(p))
            && self.active_id.is_none()
        {
            self.tooltip_queue = Some((anchor, text.into()));
        }
    }

    // ---------- Optical Glass & Solid Fallback Primitives ----------

    pub fn glass_surface(
        &mut self,
        rect: Rect,
        radius: f32,
        kind: SurfaceKind,
        luster: f32,
        merge_neighbor: Option<(Rect, f32)>,
    ) {
        if !rect.is_positive() {
            return;
        }
        if self.palette.solid {
            let fill = match kind {
                SurfaceKind::Sheet | SurfaceKind::Pill => self.palette.solid_sheet,
                SurfaceKind::Card => self.palette.solid_card,
                SurfaceKind::Destructive => self.palette.danger,
                SurfaceKind::Selection => self.palette.accent,
                SurfaceKind::Button | SurfaceKind::Segment => self.palette.solid_button,
                SurfaceKind::Droplet => Color32::WHITE,
            };
            self.draw.rect(
                rect,
                radius,
                fill,
                Stroke::new(1.0, self.palette.solid_hairline),
            );
            return;
        }

        self.draw.glass(GlassCmd {
            rect,
            radius,
            squircle_exp: match kind {
                SurfaceKind::Sheet | SurfaceKind::Card => 2.5,
                _ => 2.0,
            },
            kind,
            dark: self.palette.dark,
            luster: luster.clamp(0.0, 1.0),
            pointer: self.input.pointer_pos.filter(|_| !self.palette.reduce_motion),
            merge_neighbor,
        });
    }

    pub fn sheet(&mut self, rect: Rect, radius: f32) {
        self.glass_surface(rect, radius, SurfaceKind::Sheet, 0.0, None);
    }

    pub fn pill(&mut self, rect: Rect, merge_neighbor: Option<(Rect, f32)>) {
        self.glass_surface(
            rect,
            rect.height() * 0.5,
            SurfaceKind::Pill,
            0.0,
            merge_neighbor,
        );
    }

    pub fn card(&mut self, rect: Rect, radius: f32) {
        self.glass_surface(rect, radius, SurfaceKind::Card, 0.0, None);
    }

    pub fn badge_image(&mut self, rect: Rect, tint: Color32) {
        self.draw.image(TextureAsset::AppBadge, rect, tint);
    }

    // ---------- Interactive Liquid Glass Controls ----------

    pub fn capsule_button(
        &mut self,
        id: Id,
        rect: Rect,
        label: &str,
        selected: bool,
    ) -> UiResponse {
        let r = self.interact(id, rect, true);
        if r.hovered {
            self.cursor_hint = CursorIcon::Pointer;
        }
        let press = self
            .motion
            .bouncy(id.with("press"), if r.held { 1.0 } else { 0.0 });
        let hover = self
            .motion
            .snappy(id.with("hover"), if r.hovered { 1.0 } else { 0.0 });
        let scale = 1.0 - 0.032 * press;
        let vis = scale_rect_center(rect, scale);
        let rad = (vis.height() * 0.32).min(11.);

        let kind = if selected { SurfaceKind::Selection } else { SurfaceKind::Button };
        self.glass_surface(
            vis,
            rad,
            kind,
            hover * 0.55 + press * 0.35,
            None,
        );
        if r.focus_visible {
            self.draw_focus_ring(vis, rad);
        }
        let col = if selected {
            self.palette.text_on_accent
        } else {
            self.palette.text_primary
        };
        self.draw.text(
            vis.center(),
            Align2::CENTER_CENTER,
            label,
            FontSpec::label((vis.height() * 0.40).clamp(11.5, 14.0)),
            col,
        );
        r
    }

    pub fn primary_button(&mut self, id: Id, rect: Rect, label: &str) -> UiResponse {
        self.capsule_button(id, rect, label, true)
    }

    pub fn danger_button(&mut self, id: Id, rect: Rect, label: &str) -> UiResponse {
        let r = self.interact(id, rect, true);
        if r.hovered {
            self.cursor_hint = CursorIcon::Pointer;
        }
        let press = self
            .motion
            .bouncy(id.with("press"), if r.held { 1.0 } else { 0.0 });
        let hover = self
            .motion
            .snappy(id.with("hover"), if r.hovered { 1.0 } else { 0.0 });
        let vis = scale_rect_center(rect, 1.0 - 0.032 * press);
        let rad = (vis.height() * 0.32).min(11.);
        self.glass_surface(
            vis,
            rad,
            SurfaceKind::Destructive,
            hover * 0.5 + press * 0.3,
            None,
        );
        if r.focus_visible {
            self.draw_focus_ring(vis, rad);
        }
        self.draw.text(
            vis.center(),
            Align2::CENTER_CENTER,
            label,
            FontSpec::label(13.0),
            if self.palette.solid { self.palette.text_on_accent } else { self.palette.danger },
        );
        r
    }

    pub fn icon_pill_button(
        &mut self,
        id: Id,
        rect: Rect,
        selected: bool,
        merge_neighbor: Option<(Rect, f32)>,
        draw_icon: impl FnOnce(&mut DrawList, Rect, Color32),
    ) -> UiResponse {
        let r = self.interact(id, rect, true);
        if r.hovered {
            self.cursor_hint = CursorIcon::Pointer;
        }
        let press = self
            .motion
            .bouncy(id.with("press"), if r.held { 1.0 } else { 0.0 });
        let hover = self
            .motion
            .snappy(id.with("hover"), if r.hovered { 1.0 } else { 0.0 });
        let vis = scale_rect_center(rect, 1.0 - 0.035 * press);
        let rad = vis.height() * 0.5;
        let kind = if selected { SurfaceKind::Selection } else { SurfaceKind::Button };
        self.glass_surface(
            vis,
            rad,
            kind,
            hover * 0.55 + press * 0.35,
            merge_neighbor,
        );
        if r.focus_visible {
            self.draw_focus_ring(vis, rad);
        }
        let col = if selected {
            self.palette.text_on_accent
        } else {
            self.palette.text_primary
        };
        let icon_s = (vis.height() * 0.54).clamp(14.0, 22.0);
        draw_icon(
            &mut self.draw,
            Rect::from_center_size(vis.center(), vec2(icon_s, icon_s)),
            col,
        );
        r
    }

    /// Keep the label and focus ring above the selected row's lens.
    pub fn selection_row(&mut self, id: Id, rect: Rect, selected: bool) -> UiResponse {
        let r = self.interact(id, rect, true);
        if r.hovered {
            self.cursor_hint = CursorIcon::Pointer;
        }
        let hover = self
            .motion
            .snappy(id.with("hover"), if r.hovered { 1.0 } else { 0.0 });
        let rad = (rect.height() * 0.30).min(11.);
        if selected {
            let press = self
                .motion
                .bouncy(id.with("press"), if r.held { 1.0 } else { 0.0 });
            let vis = scale_rect_center(rect, 1.0 - 0.018 * press);
            self.glass_surface(
                vis,
                rad,
                SurfaceKind::Selection,
                hover * 0.45,
                None,
            );
        } else if hover > 0.02 {
            let ink = self.palette.text_primary.gamma_multiply(0.32 * hover);
            self.draw.rect_stroke(rect, rad, Stroke::new(1.0, ink));
        }
        if r.focus_visible {
            self.draw_focus_ring(rect, rad);
        }
        r
    }

    /// Frosted concave segmented trough + critically damped crystal Liquid Glass gliding droplet.
    pub fn segmented(
        &mut self,
        id: Id,
        rect: Rect,
        items: &[&str],
        active: &mut usize,
    ) -> UiResponse {
        if items.is_empty() {
            return UiResponse {
                rect,
                ..Default::default()
            };
        }
        let mut r = self.interact(id, rect, true);
        if r.hovered {
            self.cursor_hint = CursorIcon::Pointer;
        }
        *active = (*active).min(items.len() - 1);
        let seg_w = rect.width() / items.len() as f32;

        if r.clicked {
            if let Some(p) = self.input.pointer_pos {
                if rect.contains(p) {
                    let clicked_idx = ((p.x - rect.min.x) / seg_w).floor() as usize;
                    let clicked_idx = clicked_idx.min(items.len() - 1);
                    if clicked_idx != *active {
                        *active = clicked_idx;
                        r.changed = true;
                    }
                }
            }
        }
        if r.focused {
            if self.input.key_pressed(LogicalKey::Left) && *active > 0 {
                *active -= 1;
                r.changed = true;
            } else if self.input.key_pressed(LogicalKey::Right) && *active + 1 < items.len() {
                *active += 1;
                r.changed = true;
            }
        }

        let rad = (rect.height() * 0.34).min(11.);
        if self.palette.solid {
            self.draw.rect(rect, rad, self.palette.solid_card, Stroke::new(1., self.palette.solid_hairline));
        } else {
            self.draw.rect_stroke(rect, rad, Stroke::new(1., self.palette.surface_trough));
        }

        let pad = 3.0;
        let thumb_w = (seg_w - pad * 2.0).max(16.0);
        let target_x = rect.min.x + pad + (*active as f32) * seg_w;
        let (glider_x, vel_x) = self.motion.droplet(id.with("glide"), target_x);
        let stretch = (vel_x.abs() * 0.00018).min(0.18);
        let cur_w = thumb_w * (1.0 + stretch);
        let cur_h = (rect.height() - pad * 2.0) * (1.0 - stretch * 0.35);
        let cx = (glider_x + thumb_w * 0.5).clamp(
            rect.min.x + cur_w * 0.5 + 2.0,
            rect.max.x - cur_w * 0.5 - 2.0,
        );
        let glider_rect = Rect::from_center_size(pos2(cx, rect.center().y), vec2(cur_w, cur_h));

        self.glass_surface(
            glider_rect,
            (rad - pad).max(3.),
            SurfaceKind::Segment,
            if r.hovered { 0.72 } else { 0.42 },
            None,
        );

        for (idx, label) in items.iter().enumerate() {
            let cell = Rect::from_min_size(
                pos2(rect.min.x + idx as f32 * seg_w, rect.min.y),
                vec2(seg_w, rect.height()),
            );
            let sel = idx == *active;
            let col = if sel && self.palette.solid && !self.palette.dark {
                Color32::from_rgb(14, 20, 31)
            } else if sel {
                self.palette.text_primary
            } else {
                self.palette.text_secondary
            };
            self.draw.text(
                cell.center(),
                Align2::CENTER_CENTER,
                *label,
                if sel {
                    FontSpec::label(12.5)
                } else {
                    FontSpec::body(12.5)
                },
                col,
            );
        }
        if r.focus_visible {
            self.draw_focus_ring(rect, rad);
        }
        r
    }

    /// Apple Liquid Glass pill toggle (`44 x 26 pt` default) with crystal stretchy droplet.
    pub fn toggle(&mut self, id: Id, rect: Rect, value: &mut bool) -> UiResponse {
        let mut r = self.interact(id, rect, true);
        if r.hovered {
            self.cursor_hint = CursorIcon::Pointer;
        }
        if r.clicked {
            *value = !*value;
            r.changed = true;
        }

        let (t, vel) = self
            .motion
            .droplet(id.with("state"), if *value { 1.0 } else { 0.0 });
        let press = self
            .motion
            .bouncy(id.with("press"), if r.held { 1.0 } else { 0.0 });

        let rad = rect.height() * 0.5;
        if self.palette.solid {
            let fill = self.palette.solid_card.lerp_to_gamma(self.palette.accent, t);
            self.draw.rect(rect, rad, fill, Stroke::new(1., self.palette.solid_hairline));
        } else {
            let ink = self.palette.text_primary.gamma_multiply(0.33 + 0.42 * t);
            self.draw.rect_stroke(rect, rad, Stroke::new(1.0 + 0.5 * t, ink));
            // The mark is uncovered by the thumb as the switch opens.
            let x = rect.left() + rect.height() * 0.39;
            self.draw.line_segment(
                [pos2(x, rect.center().y - 3.0), pos2(x, rect.center().y + 3.0)],
                Stroke::new(1.5, self.palette.text_primary.gamma_multiply(t.clamp(0.,1.))),
            );
        }

        let pad = 2.5;
        let thumb_h = (rect.height() - pad * 2.0).max(12.0);
        let thumb_base_w = thumb_h * 1.24;
        let travel = (rect.width() - pad * 2.0 - thumb_base_w).max(0.0);
        let stretch = (vel.abs() * 0.14 + press * 0.12).min(0.24);
        let thumb_w = thumb_base_w * (1.0 + stretch);
        let center_x = rect.min.x + pad + thumb_base_w * 0.5 + travel * t;
        let clamped_cx = center_x.clamp(
            rect.min.x + pad + thumb_w * 0.5,
            rect.max.x - pad - thumb_w * 0.5,
        );
        let thumb_rect = Rect::from_center_size(
            pos2(clamped_cx, rect.center().y),
            vec2(thumb_w, thumb_h * (1.0 + press * 0.06)),
        );
        self.glass_surface(
            thumb_rect,
            thumb_rect.height() * 0.5,
            SurfaceKind::Droplet,
            if r.hovered || r.held { 0.85 } else { 0.48 },
            None,
        );
        if r.focus_visible {
            self.draw_focus_ring(rect, rad);
        }
        r
    }

    /// 1:1 direct-tracking Liquid Glass slider with refractive oval droplet thumb & tabular readout support.
    pub fn slider(
        &mut self,
        id: Id,
        rect: Rect,
        value: &mut f32,
        range: RangeInclusive<f32>,
        step: Option<f32>,
    ) -> UiResponse {
        let mut r = self.interact(id, rect, true);
        if r.hovered || r.held {
            self.cursor_hint = CursorIcon::Pointer;
        }
        let min_v = *range.start();
        let max_v = *range.end();
        let span = (max_v - min_v).max(1e-6);

        let knob_w = 22.0_f32;
        let knob_h = 15.0_f32;
        let track_left = rect.min.x + knob_w * 0.5;
        let track_right = (rect.max.x - knob_w * 0.5).max(track_left + 1.0);
        let track_w = (track_right - track_left).max(1.0);

        if r.held {
            if let Some(p) = self.input.pointer_pos {
                let norm = ((p.x - track_left) / track_w).clamp(0.0, 1.0);
                let mut next = min_v + norm * span;
                if let Some(st) = step.filter(|s| *s > 0.0) {
                    next = ((next - min_v) / st).round() * st + min_v;
                }
                next = next.clamp(min_v, max_v);
                if (next - *value).abs() > 1e-5 {
                    *value = next;
                    r.changed = true;
                }
            }
        } else if r.focused {
            let delta = step.unwrap_or(span * 0.04);
            if self.input.key_pressed(LogicalKey::Left) {
                let next = (*value - delta).clamp(min_v, max_v);
                if (next - *value).abs() > 1e-5 {
                    *value = next;
                    r.changed = true;
                }
            } else if self.input.key_pressed(LogicalKey::Right) {
                let next = (*value + delta).clamp(min_v, max_v);
                if (next - *value).abs() > 1e-5 {
                    *value = next;
                    r.changed = true;
                }
            }
        }

        let norm = ((*value - min_v) / span).clamp(0.0, 1.0);
        let vis_norm = if r.held {
            self.motion.snap(id.with("norm"), norm);
            norm
        } else {
            self.motion.snappy(id.with("norm"), norm)
        };
        let vel = if r.held {
            (self.input.pointer_delta.x * 0.015).abs().min(0.18)
        } else {
            0.0
        };
        let press = self
            .motion
            .bouncy(id.with("press"), if r.held { 1.0 } else { 0.0 });

        let cy = rect.center().y;
        let track_h = if self.palette.solid {5.0} else {3.0};
        let track_rect = Rect::from_min_max(
            pos2(track_left - 2.0, cy - track_h * 0.5),
            pos2(track_right + 2.0, cy + track_h * 0.5),
        );
        self.draw
            .rect_filled(track_rect, track_h * 0.5, self.palette.surface_trough);

        let knob_cx = track_left + track_w * vis_norm;
        let active_rect = Rect::from_min_max(
            pos2(track_left - 2.0, cy - track_h * 0.5),
            pos2(knob_cx, cy + track_h * 0.5),
        );
        self.draw
            .rect_filled(active_rect, track_h * 0.5, if self.palette.solid { self.palette.accent } else { self.palette.text_primary.gamma_multiply(0.76) });

        let cur_kw = knob_w * (1.0 + vel + press * 0.08);
        let cur_kh = knob_h * (1.0 + press * 0.08);
        let thumb_rect = Rect::from_center_size(pos2(knob_cx, cy), vec2(cur_kw, cur_kh));
        self.glass_surface(
            thumb_rect,
            cur_kh * 0.5,
            SurfaceKind::Droplet,
            if r.hovered || r.held { 0.90 } else { 0.55 },
            None,
        );
        if r.focus_visible {
            self.draw_focus_ring(rect, rect.height() * 0.5);
        }
        r
    }

    /// Liquid Glass pill dropdown picker with viewport-aware floating popover overlay.
    pub fn picker(
        &mut self,
        id: Id,
        rect: Rect,
        current_label: &str,
        items: &[(&str, usize)],
        selected: &mut usize,
    ) -> UiResponse {
        let mut r = self.interact(id, rect, true);
        if r.hovered {
            self.cursor_hint = CursorIcon::Pointer;
        }
        if let Some((pid, chosen)) = self.picker_result {
            if pid == id && *selected != chosen {
                *selected = chosen;
                r.changed = true;
                self.picker_result = None;
            }
        }
        let is_open = self.active_picker.as_ref().is_some_and(|p| p.id == id);
        if r.clicked {
            if is_open {
                self.active_picker = None;
            } else {
                self.active_color = None;
                self.active_picker = Some(PickerPopup {
                    id,
                    anchor: rect,
                    items: items.iter().map(|(l, v)| ((*l).to_string(), *v)).collect(),
                    selected_idx: items.iter().position(|(_, v)| v == selected).unwrap_or(0),
                });
            }
        }

        let hover = self.motion.snappy(
            id.with("hover"),
            if r.hovered || is_open { 1.0 } else { 0.0 },
        );
        let rad = (rect.height() * 0.32).min(10.);
        self.glass_surface(
            rect,
            rad,
            SurfaceKind::Button,
            hover * 0.65,
            None,
        );
        if r.focus_visible {
            self.draw_focus_ring(rect, rad);
        }
        let inner = rect.shrink2(vec2(12.0, 0.0));
        let txt_w = self
            .text
            .measure(
                current_label,
                FontSpec::label(12.5),
                Some(inner.width() - 18.0),
            )
            .x;
        let _ = txt_w;
        self.draw.push_clip(Rect::from_min_max(
            pos2(inner.min.x, rect.min.y),
            pos2((inner.max.x - 16.0).max(inner.min.x), rect.max.y),
        ));
        self.draw.text(
            pos2(inner.min.x, rect.center().y),
            Align2::LEFT_CENTER,
            current_label,
            FontSpec::label(12.5),
            self.palette.text_primary,
        );
        self.draw.pop_clip();

        // Compact double chevron glyph on right
        let cx = inner.max.x - 5.0;
        let cy = rect.center().y;
        let chev = self.palette.text_secondary;
        let s = Stroke::new(1.5, chev);
        self.draw.polyline(
            &[
                pos2(cx - 3.5, cy - 2.0),
                pos2(cx, cy - 5.2),
                pos2(cx + 3.5, cy - 2.0),
            ],
            s,
        );
        self.draw.polyline(
            &[
                pos2(cx - 3.5, cy + 2.0),
                pos2(cx, cy + 5.2),
                pos2(cx + 3.5, cy + 2.0),
            ],
            s,
        );
        r
    }

    /// Circular/stadium swatch button launching an interactive Liquid Glass HSV popover.
    pub fn color_swatch(&mut self, id: Id, rect: Rect, rgb: &mut [u8; 3]) -> UiResponse {
        let mut r = self.interact(id, rect, true);
        if r.hovered {
            self.cursor_hint = CursorIcon::Pointer;
        }
        if let Some((cid, chosen)) = self.color_result {
            if cid == id && *rgb != chosen {
                *rgb = chosen;
                r.changed = true;
                self.color_result = None;
            }
        }
        if r.clicked {
            let is_open = self.active_color.as_ref().is_some_and(|c| c.id == id);
            if is_open {
                self.active_color = None;
            } else {
                self.active_picker = None;
                self.active_color = Some(ColorPopup {
                    id,
                    anchor: rect,
                    hsv: rgb_to_hsv(*rgb),
                    dragging_sv: false,
                    dragging_hue: false,
                });
            }
        }
        let rad = rect.height() * 0.5;
        self.draw.rect(
            rect,
            rad,
            Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
            Stroke::new(
                if r.hovered { 1.8 } else { 1.0 },
                if self.palette.dark {
                    Color32::from_white_alpha(if r.hovered { 180 } else { 96 })
                } else {
                    Color32::from_black_alpha(if r.hovered { 120 } else { 52 })
                },
            ),
        );
        if r.focus_visible {
            self.draw_focus_ring(rect, rad);
        }
        r
    }

    /// Tabular numeric pill editable by horizontal scrub or wheel step.
    pub fn drag_number(
        &mut self,
        id: Id,
        rect: Rect,
        value: &mut f32,
        range: RangeInclusive<f32>,
        speed: f32,
        suffix: &str,
    ) -> UiResponse {
        let mut r = self.interact(id, rect, true);
        if r.hovered || r.held {
            self.cursor_hint = CursorIcon::EwResize;
        }
        let min_v = *range.start();
        let max_v = *range.end();
        if r.held && self.input.pointer_delta.x.abs() > 0.01 {
            let next = (*value + self.input.pointer_delta.x * speed).clamp(min_v, max_v);
            if (next - *value).abs() > 1e-4 {
                *value = next;
                r.changed = true;
            }
        } else if r.hovered && self.input.scroll_delta.y.abs() > 0.01 {
            let step = (speed * 4.0).max(0.1);
            let next = (*value + self.input.scroll_delta.y.signum() * step).clamp(min_v, max_v);
            if (next - *value).abs() > 1e-4 {
                *value = next;
                r.changed = true;
            }
        }
        let hover = self.motion.snappy(
            id.with("hover"),
            if r.hovered || r.held { 1.0 } else { 0.0 },
        );
        let rad = (rect.height() * 0.32).min(10.);
        self.glass_surface(
            rect,
            rad,
            SurfaceKind::Button,
            hover * 0.55,
            None,
        );
        let text = if (*value - value.round()).abs() < 0.04 {
            format!("{:.0}{suffix}", value.round())
        } else {
            format!("{value:.1}{suffix}")
        };
        self.draw.text(
            rect.center(),
            Align2::CENTER_CENTER,
            text,
            FontSpec::tabular(12.5),
            self.palette.text_primary,
        );
        if r.focus_visible {
            self.draw_focus_ring(rect, rad);
        }
        r
    }

    /// Interactive single-line capsule text editor with clipboard paste/copy & cursor caret.
    pub fn text_input(
        &mut self,
        id: Id,
        rect: Rect,
        text: &mut String,
        placeholder: &str,
    ) -> UiResponse {
        let mut r = self.interact(id, rect, true);
        if r.hovered {
            self.cursor_hint = CursorIcon::Text;
        }
        let st = self.text_cursors.entry(id).or_insert_with(|| TextCursor {
            byte_pos: text.len(),
            select_all: false,
        });
        st.byte_pos = st.byte_pos.min(text.len());

        if r.clicked {
            st.byte_pos = text.len();
            st.select_all = false;
        }

        if r.focused {
            let mut st_local = st.clone();
            if self.input.modifiers.ctrl && self.input.key_pressed(LogicalKey::Char('a')) {
                st_local.select_all = true;
            }
            if self.input.modifiers.ctrl && self.input.key_pressed(LogicalKey::Char('c')) {
                self.copy_override = Some(text.clone());
                if let Some(cb) = &mut self.clipboard {
                    let _ = cb.set_text(text.clone());
                }
            }
            if self.input.modifiers.ctrl && self.input.key_pressed(LogicalKey::Char('v')) {
                if let Some(paste) = self.clipboard.as_mut().and_then(|c| c.get_text().ok()) {
                    let clean: String = paste.chars().filter(|c| !c.is_control()).collect();
                    if st_local.select_all {
                        text.clear();
                        st_local.byte_pos = 0;
                        st_local.select_all = false;
                    }
                    text.insert_str(st_local.byte_pos, &clean);
                    st_local.byte_pos += clean.len();
                    r.changed = true;
                }
            }
            if !self.input.text_chars.is_empty() {
                if st_local.select_all {
                    text.clear();
                    st_local.byte_pos = 0;
                    st_local.select_all = false;
                }
                text.insert_str(st_local.byte_pos, &self.input.text_chars);
                st_local.byte_pos += self.input.text_chars.len();
                r.changed = true;
            }
            if self.input.key_pressed(LogicalKey::Backspace) {
                if st_local.select_all {
                    text.clear();
                    st_local.byte_pos = 0;
                    st_local.select_all = false;
                    r.changed = true;
                } else if st_local.byte_pos > 0 {
                    let prev = prev_char_boundary(text, st_local.byte_pos);
                    text.drain(prev..st_local.byte_pos);
                    st_local.byte_pos = prev;
                    r.changed = true;
                }
            }
            if self.input.key_pressed(LogicalKey::Delete) && st_local.byte_pos < text.len() {
                let next = next_char_boundary(text, st_local.byte_pos);
                text.drain(st_local.byte_pos..next);
                r.changed = true;
            }
            if self.input.key_pressed(LogicalKey::Left) {
                st_local.byte_pos = prev_char_boundary(text, st_local.byte_pos);
                st_local.select_all = false;
            }
            if self.input.key_pressed(LogicalKey::Right) {
                st_local.byte_pos = next_char_boundary(text, st_local.byte_pos);
                st_local.select_all = false;
            }
            if self.input.key_pressed(LogicalKey::Home) {
                st_local.byte_pos = 0;
                st_local.select_all = false;
            }
            if self.input.key_pressed(LogicalKey::End) {
                st_local.byte_pos = text.len();
                st_local.select_all = false;
            }
            self.text_cursors.insert(id, st_local);
        }

        let rad = (rect.height() * 0.32).min(10.);
        self.glass_surface(rect, rad, SurfaceKind::Button, if r.focused {0.65} else {0.}, None);
        if r.focused { self.draw_focus_ring(rect, rad); }
        let st_read = self.text_cursors.get(&id).cloned().unwrap_or_default();
        let inner = rect.shrink2(vec2(12.0, 2.0));
        self.draw.push_clip(inner);
        if text.is_empty() && !r.focused {
            self.draw.text(
                pos2(inner.min.x, rect.center().y),
                Align2::LEFT_CENTER,
                placeholder,
                FontSpec::body(12.5),
                self.palette.text_muted,
            );
        } else {
            let prefix = &text[..st_read.byte_pos.min(text.len())];
            let caret_dx = self
                .text
                .measure(prefix, FontSpec::body(12.5), Some(4000.0))
                .x;
            let shift_x = (caret_dx - (inner.width() - 6.0)).max(0.0);
            if st_read.select_all && !text.is_empty() {
                let tw = self
                    .text
                    .measure(text, FontSpec::body(12.5), Some(4000.0))
                    .x;
                self.draw.rect_filled(
                    Rect::from_min_size(
                        pos2(inner.min.x - shift_x, rect.min.y + 4.0),
                        vec2(tw, rect.height() - 8.0),
                    ),
                    4.0,
                    self.palette.accent.gamma_multiply(0.35),
                );
            }
            self.draw.text(
                pos2(inner.min.x - shift_x, rect.center().y),
                Align2::LEFT_CENTER,
                text.as_str(),
                FontSpec::body(12.5),
                self.palette.text_primary,
            );
            if r.focused {
                let blink = ((self.time_secs * 2.0).fract()) < 0.55;
                if blink {
                    let cx = inner.min.x - shift_x + caret_dx;
                    self.draw.vline(
                        cx,
                        (rect.min.y + 5.0)..=(rect.max.y - 5.0),
                        Stroke::new(1.5, self.palette.accent),
                    );
                }
                self.wants_repaint = true;
            }
        }
        self.draw.pop_clip();
        r
    }

    /// Animated accordion disclosure (`Smooth` spring height clip + rotating chevron). Returns total height used.
    #[allow(clippy::too_many_arguments)]
    pub fn accordion(
        &mut self,
        id: Id,
        origin: Pos2,
        width: f32,
        title: &str,
        open: &mut bool,
        body_h: f32,
        body_fn: impl FnOnce(&mut UiContext, Rect),
    ) -> f32 {
        let header_h = 30.0;
        let header_rect = Rect::from_min_size(origin, vec2(width, header_h));
        let r = self.interact(id, header_rect, true);
        if r.hovered {
            self.cursor_hint = CursorIcon::Pointer;
        }
        if r.clicked {
            *open = !*open;
        }

        let frac = self
            .motion
            .smooth(id.with("open"), if *open { 1.0 } else { 0.0 });
        let angle = frac * std::f32::consts::FRAC_PI_2;
        let chev_c = pos2(header_rect.min.x + 8.0, header_rect.center().y);
        let pts = [vec2(-2.2, -4.0), vec2(2.6, 0.0), vec2(-2.2, 4.0)].map(|v| {
            let (s, c) = angle.sin_cos();
            chev_c + vec2(v.x * c - v.y * s, v.x * s + v.y * c)
        });
        self.draw.polyline(
            &pts,
            Stroke::new(
                1.6,
                if r.hovered {
                    self.palette.text_primary
                } else {
                    self.palette.text_secondary
                },
            ),
        );
        self.draw.text(
            pos2(header_rect.min.x + 20.0, header_rect.center().y),
            Align2::LEFT_CENTER,
            title,
            FontSpec::label(12.5),
            if r.hovered || *open {
                self.palette.text_primary
            } else {
                self.palette.text_secondary
            },
        );
        if r.focus_visible {
            self.draw_focus_ring(header_rect, 8.0);
        }

        let reveal_h = (body_h * frac).round();
        if reveal_h > 1.0 {
            let body_clip =
                Rect::from_min_size(pos2(origin.x, origin.y + header_h), vec2(width, reveal_h));
            let body_full =
                Rect::from_min_size(pos2(origin.x, origin.y + header_h), vec2(width, body_h));
            self.draw.push_clip(body_clip);
            body_fn(self, body_full);
            self.draw.pop_clip();
        }
        header_h + reveal_h
    }

    /// Scrollable vertical region returning the current scroll offset & drawable inner viewport.
    pub fn begin_scroll_area(&mut self, id: Id, viewport: Rect, content_h: f32) -> f32 {
        let max_scroll = (content_h - viewport.height()).max(0.0);
        let ptr = self.input.pointer_pos;
        let hovered =
            ptr.is_some_and(|p| viewport.contains(p) && !self.pointer_blocked_by_popup(p));
        let scroll_dy = if hovered {
            self.input.scroll_delta.y
        } else {
            0.0
        };

        let bar_rect = Rect::from_min_max(
            pos2(viewport.max.x - 8.0, viewport.min.y + 4.0),
            pos2(viewport.max.x - 3.0, viewport.max.y - 4.0),
        );
        let st = self.scroll_states.entry(id).or_default();
        st.content_h = content_h;
        if scroll_dy.abs() > 0.01 {
            st.offset = (st.offset - scroll_dy).clamp(0.0, max_scroll);
        }

        if max_scroll > 1.0 {
            let ratio = (viewport.height() / content_h).clamp(0.08, 1.0);
            let thumb_h = (bar_rect.height() * ratio).max(26.0);
            let track = (bar_rect.height() - thumb_h).max(1.0);
            let thumb_y = bar_rect.min.y + track * (st.offset / max_scroll);
            let thumb_rect = Rect::from_min_size(
                pos2(bar_rect.min.x, thumb_y),
                vec2(bar_rect.width(), thumb_h),
            );

            if self.input.primary_pressed && ptr.is_some_and(|p| thumb_rect.expand(4.0).contains(p))
            {
                st.dragging_bar = true;
                st.drag_start_y = ptr.unwrap().y;
                st.drag_start_off = st.offset;
                self.active_id = Some(id.with("scrollbar"));
            }
            if st.dragging_bar && self.input.primary_down {
                if let Some(p) = ptr {
                    let dy = p.y - st.drag_start_y;
                    st.offset =
                        (st.drag_start_off + (dy / track) * max_scroll).clamp(0.0, max_scroll);
                }
            }
            if !self.input.primary_down {
                st.dragging_bar = false;
            }
        } else {
            st.offset = 0.0;
            st.dragging_bar = false;
        }
        st.offset = st.offset.clamp(0.0, max_scroll);
        let off = st.offset;
        self.draw.push_clip(viewport);
        off
    }

    pub fn end_scroll_area(&mut self, id: Id, viewport: Rect) {
        self.draw.pop_clip();
        let Some(st) = self.scroll_states.get(&id).copied() else {
            return;
        };
        let max_scroll = (st.content_h - viewport.height()).max(0.0);
        if max_scroll <= 1.0 {
            return;
        }
        let ratio = (viewport.height() / st.content_h).clamp(0.08, 1.0);
        let bar_top = viewport.min.y + 4.0;
        let bar_h = (viewport.height() - 8.0).max(20.0);
        let thumb_h = (bar_h * ratio).max(26.0);
        let track = (bar_h - thumb_h).max(1.0);
        let thumb_y = bar_top + track * (st.offset / max_scroll);
        let thumb = Rect::from_min_size(pos2(viewport.max.x - 7.0, thumb_y), vec2(4.0, thumb_h));
        let col = if self.palette.dark {
            Color32::from_white_alpha(if st.dragging_bar { 145 } else { 78 })
        } else {
            Color32::from_black_alpha(if st.dragging_bar { 125 } else { 64 })
        };
        self.draw.rect_filled(thumb, 2.0, col);
    }

    // ---------- Deferred Overlays (Popovers, Color Picker, Tooltip) ----------

    fn render_overlays(&mut self) {
        if let Some(picker) = self.active_picker.clone() {
            let pop_rect = picker_popup_rect(picker.anchor, picker.items.len(), self.viewport);
            let clicked_inside = self.input.primary_pressed
                && pop_rect.contains(self.input.pointer_pos.unwrap_or(Pos2::ZERO));
            let clicked_outside = self.input.primary_pressed
                && !pop_rect.contains(self.input.pointer_pos.unwrap_or(Pos2::ZERO))
                && !picker
                    .anchor
                    .contains(self.input.pointer_pos.unwrap_or(Pos2::ZERO));

            self.glass_surface(pop_rect, 16.0, SurfaceKind::Sheet, 0.25, None);
            let row_h = 28.0;
            let mut close_now = clicked_outside;
            for (i, (label, val)) in picker.items.iter().enumerate() {
                let row_r = Rect::from_min_size(
                    pos2(
                        pop_rect.min.x + 6.0,
                        pop_rect.min.y + 6.0 + i as f32 * row_h,
                    ),
                    vec2(pop_rect.width() - 12.0, row_h - 2.0),
                );
                let hov = self.input.pointer_pos.is_some_and(|p| row_r.contains(p));
                let sel = i == picker.selected_idx;
                if sel {
                    self.glass_surface(
                        row_r,
                        (row_r.height() * 0.30).min(9.),
                        SurfaceKind::Selection,
                        0.4,
                        None,
                    );
                } else if hov {
                    self.draw.rect_stroke(row_r, (row_r.height() * 0.30).min(9.), Stroke::new(1., self.palette.surface_trough));
                }
                let col = if sel {
                    self.palette.text_on_accent
                } else {
                    self.palette.text_primary
                };
                if sel {
                    let cx = row_r.min.x + 12.0;
                    let cy = row_r.center().y;
                    self.draw.polyline(
                        &[
                            pos2(cx - 3.5, cy),
                            pos2(cx - 1.0, cy + 3.0),
                            pos2(cx + 4.5, cy - 3.0),
                        ],
                        Stroke::new(1.8, col),
                    );
                }
                self.draw.text(
                    pos2(row_r.min.x + 24.0, row_r.center().y),
                    Align2::LEFT_CENTER,
                    label.as_str(),
                    FontSpec::label(12.5),
                    col,
                );
                if hov && self.input.primary_pressed {
                    self.picker_result = Some((picker.id, *val));
                    close_now = true;
                }
            }
            if close_now && (!clicked_inside || self.picker_result.is_some()) {
                self.active_picker = None;
            }
        }

        if let Some(mut cp) = self.active_color {
            let pop_rect = color_popup_rect(cp.anchor, self.viewport);
            let sv_rect = Rect::from_min_size(
                pos2(pop_rect.min.x + 12.0, pop_rect.min.y + 12.0),
                vec2(172.0, 132.0),
            );
            let hue_rect =
                Rect::from_min_size(pos2(sv_rect.max.x + 10.0, sv_rect.min.y), vec2(18.0, 132.0));

            let ptr = self.input.pointer_pos;
            if self.input.primary_pressed {
                if ptr.is_some_and(|p| sv_rect.contains(p)) {
                    cp.dragging_sv = true;
                } else if ptr.is_some_and(|p| hue_rect.contains(p)) {
                    cp.dragging_hue = true;
                } else if ptr.is_some_and(|p| !pop_rect.contains(p) && !cp.anchor.contains(p)) {
                    self.active_color = None;
                    return;
                }
            }
            if !self.input.primary_down {
                cp.dragging_sv = false;
                cp.dragging_hue = false;
            }
            if let Some(p) = ptr {
                if cp.dragging_sv {
                    cp.hsv[1] = ((p.x - sv_rect.min.x) / sv_rect.width()).clamp(0.0, 1.0);
                    cp.hsv[2] = (1.0 - (p.y - sv_rect.min.y) / sv_rect.height()).clamp(0.0, 1.0);
                    self.color_result = Some((cp.id, hsv_to_rgb(cp.hsv)));
                } else if cp.dragging_hue {
                    cp.hsv[0] = ((p.y - hue_rect.min.y) / hue_rect.height()).clamp(0.0, 0.999);
                    self.color_result = Some((cp.id, hsv_to_rgb(cp.hsv)));
                }
            }
            self.active_color = Some(cp);

            self.glass_surface(pop_rect, 16.0, SurfaceKind::Sheet, 0.25, None);
            // Draw SV gradient grid cleanly
            let cols = 14usize;
            let rows = 12usize;
            let cw = sv_rect.width() / cols as f32;
            let ch = sv_rect.height() / rows as f32;
            for r_i in 0..rows {
                let v = 1.0 - (r_i as f32 + 0.5) / rows as f32;
                for c_i in 0..cols {
                    let s = (c_i as f32 + 0.5) / cols as f32;
                    let rgb = hsv_to_rgb([cp.hsv[0], s, v]);
                    self.draw.rect_filled(
                        Rect::from_min_size(
                            pos2(
                                sv_rect.min.x + c_i as f32 * cw,
                                sv_rect.min.y + r_i as f32 * ch,
                            ),
                            vec2(cw + 0.5, ch + 0.5),
                        ),
                        0.0,
                        Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
                    );
                }
            }
            self.draw
                .rect_stroke(sv_rect, 4.0, Stroke::new(1.0, self.palette.solid_hairline));
            let sv_knob = pos2(
                sv_rect.min.x + cp.hsv[1] * sv_rect.width(),
                sv_rect.min.y + (1.0 - cp.hsv[2]) * sv_rect.height(),
            );
            self.draw
                .circle_stroke(sv_knob, 5.5, Stroke::new(2.0, Color32::WHITE));
            self.draw
                .circle_stroke(sv_knob, 6.5, Stroke::new(1.0, Color32::BLACK));

            // Hue rainbow strip
            let h_steps = 24usize;
            let hh = hue_rect.height() / h_steps as f32;
            for i in 0..h_steps {
                let rgb = hsv_to_rgb([i as f32 / h_steps as f32, 1.0, 1.0]);
                self.draw.rect_filled(
                    Rect::from_min_size(
                        pos2(hue_rect.min.x, hue_rect.min.y + i as f32 * hh),
                        vec2(hue_rect.width(), hh + 0.5),
                    ),
                    0.0,
                    Color32::from_rgb(rgb[0], rgb[1], rgb[2]),
                );
            }
            let hy = hue_rect.min.y + cp.hsv[0] * hue_rect.height();
            self.draw.rect_stroke(
                Rect::from_center_size(
                    pos2(hue_rect.center().x, hy),
                    vec2(hue_rect.width() + 2.0, 5.0),
                ),
                2.5,
                Stroke::new(1.8, Color32::WHITE),
            );
            let chosen = hsv_to_rgb(cp.hsv);
            let hex = format!("#{:02X}{:02X}{:02X}", chosen[0], chosen[1], chosen[2]);
            let swatch_r =
                Rect::from_min_size(pos2(sv_rect.min.x, sv_rect.max.y + 10.0), vec2(32.0, 20.0));
            self.draw.rect_filled(
                swatch_r,
                10.0,
                Color32::from_rgb(chosen[0], chosen[1], chosen[2]),
            );
            self.draw.text(
                pos2(swatch_r.max.x + 10.0, swatch_r.center().y),
                Align2::LEFT_CENTER,
                hex,
                FontSpec::tabular(12.5),
                self.palette.text_primary,
            );
        }

        if let Some((anchor, msg)) = self.tooltip_queue.take() {
            if self.popup_rect_this_frame.is_none() {
                let sz = self
                    .text
                    .measure(&msg, FontSpec::caption(12.0), Some(260.0));
                let w = (sz.x + 20.0).min(280.0);
                let h = sz.y + 12.0;
                let x =
                    (anchor.center().x - w * 0.5).clamp(8.0, (self.viewport.x - w - 8.0).max(8.0));
                let y = if anchor.max.y + h + 10.0 <= self.viewport.y {
                    anchor.max.y + 6.0
                } else {
                    (anchor.min.y - h - 6.0).max(8.0)
                };
                let tip_r = Rect::from_min_size(pos2(x, y), vec2(w, h));
                self.glass_surface(tip_r, h * 0.5, SurfaceKind::Pill, 0.15, None);
                self.draw.text_wrapped(
                    pos2(tip_r.min.x + 10.0, tip_r.center().y),
                    Align2::LEFT_CENTER,
                    msg,
                    FontSpec::caption(12.0),
                    self.palette.text_primary,
                    260.0,
                );
            }
        }
    }
}

/// Taffy flex-row helper computing horizontal rects from explicit weights / fixed sizes cleanly.
pub fn taffy_row(container: Rect, specs: &[TaffyItem], gap: f32) -> Vec<Rect> {
    let mut tree: TaffyTree<()> = TaffyTree::new();
    let child_styles: Vec<NodeId> = specs
        .iter()
        .map(|s| {
            let style = match s {
                TaffyItem::Fixed(px) => Style {
                    size: Size {
                        width: length(*px),
                        height: percent(1.0),
                    },
                    flex_shrink: 0.0,
                    ..Default::default()
                },
                TaffyItem::Grow(w) => Style {
                    flex_grow: *w,
                    size: Size {
                        width: auto(),
                        height: percent(1.0),
                    },
                    ..Default::default()
                },
            };
            tree.new_leaf(style).unwrap()
        })
        .collect();
    let root = tree
        .new_with_children(
            Style {
                display: Display::Flex,
                flex_direction: FlexDirection::Row,
                gap: Size {
                    width: length(gap),
                    height: length(0.0),
                },
                size: Size {
                    width: length(container.width()),
                    height: length(container.height()),
                },
                ..Default::default()
            },
            &child_styles,
        )
        .unwrap();
    let _ = tree.compute_layout(
        root,
        Size {
            width: AvailableSpace::Definite(container.width()),
            height: AvailableSpace::Definite(container.height()),
        },
    );
    child_styles
        .into_iter()
        .map(|id| {
            let l = tree.layout(id).unwrap();
            Rect::from_min_size(
                pos2(
                    container.min.x + l.location.x,
                    container.min.y + l.location.y,
                ),
                vec2(l.size.width, l.size.height),
            )
        })
        .collect()
}

#[derive(Clone, Copy, Debug)]
pub enum TaffyItem {
    Fixed(f32),
    Grow(f32),
}

fn picker_popup_rect(anchor: Rect, item_count: usize, viewport: Vec2) -> Rect {
    let w = anchor.width().max(180.0);
    let h = (item_count.max(1) as f32 * 28.0 + 12.0).min(viewport.y - 24.0);
    let x = anchor.min.x.clamp(8.0, (viewport.x - w - 8.0).max(8.0));
    let below = anchor.max.y + 6.0;
    let y = if below + h <= viewport.y - 8.0 {
        below
    } else {
        (anchor.min.y - h - 6.0).max(8.0)
    };
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}

fn color_popup_rect(anchor: Rect, viewport: Vec2) -> Rect {
    let w = 224.0;
    let h = 186.0;
    let x = anchor.min.x.clamp(8.0, (viewport.x - w - 8.0).max(8.0));
    let below = anchor.max.y + 6.0;
    let y = if below + h <= viewport.y - 8.0 {
        below
    } else {
        (anchor.min.y - h - 6.0).max(8.0)
    };
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}

fn scale_rect_center(r: Rect, scale: f32) -> Rect {
    Rect::from_center_size(r.center(), r.size() * scale)
}

fn prev_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    if i == 0 {
        return 0;
    }
    i -= 1;
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn next_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    if i >= s.len() {
        return s.len();
    }
    i += 1;
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

pub fn rgb_to_hsv([r, g, b]: [u8; 3]) -> [f32; 3] {
    let (r, g, b) = (r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let h = if d < 1e-6 {
        0.0
    } else if (max - r).abs() < 1e-6 {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if (max - g).abs() < 1e-6 {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    let s = if max < 1e-6 { 0.0 } else { d / max };
    [h, s, max]
}

pub fn hsv_to_rgb([h, s, v]: [f32; 3]) -> [u8; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let i = h.floor() as i32;
    let f = h - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    let (r, g, b) = match i.rem_euclid(6) {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    [
        (r * 255.0).round().clamp(0.0, 255.0) as u8,
        (g * 255.0).round().clamp(0.0, 255.0) as u8,
        (b * 255.0).round().clamp(0.0, 255.0) as u8,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taffy_row_computes_exact_gap_and_flex_widths() {
        let rects = taffy_row(
            Rect::from_min_size(pos2(10.0, 20.0), vec2(220.0, 32.0)),
            &[
                TaffyItem::Fixed(40.0),
                TaffyItem::Grow(1.0),
                TaffyItem::Fixed(60.0),
            ],
            10.0,
        );
        assert_eq!(rects.len(), 3);
        assert!((rects[0].width() - 40.0).abs() < 0.1);
        assert!((rects[1].width() - 100.0).abs() < 0.1);
        assert!((rects[2].width() - 60.0).abs() < 0.1);
    }

    #[test]
    fn picker_popover_flips_above_anchor_near_bottom_edge() {
        let anchor = Rect::from_min_size(pos2(400.0, 690.0), vec2(180.0, 30.0));
        let pop = picker_popup_rect(anchor, 5, vec2(1160.0, 740.0));
        assert!(pop.max.y < anchor.min.y);
    }

    #[test]
    fn toggle_and_slider_respond_to_pointer_events() {
        let mut ui = UiContext::new();
        let mut flag = false;
        let r = Rect::from_min_size(pos2(20.0, 20.0), vec2(44.0, 26.0));
        ui.begin_frame(vec2(400.0, 300.0), 1.0, 0.016, 0.0, UiPalette::glass_dark());
        ui.input.on_cursor_moved(r.center());
        ui.input.primary_down = true;
        ui.input.primary_pressed = true;
        assert!(!ui.toggle(Id::new("tog"), r, &mut flag).changed);
        ui.end_frame();

        ui.begin_frame(
            vec2(400.0, 300.0),
            1.0,
            0.016,
            0.016,
            UiPalette::glass_dark(),
        );
        ui.input.on_cursor_moved(r.center());
        ui.input.primary_down = false;
        ui.input.primary_released = true;
        assert!(ui.toggle(Id::new("tog"), r, &mut flag).changed);
        assert!(flag);
        ui.end_frame();
    }
}
