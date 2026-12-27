//! Effects Studio inspector with `scrollEdgeEffect` list gliding cleanly behind frosted header/footer glass.

use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Instant;

use ajazz_rgb::color::{Color, PaletteColor};
use ajazz_rgb::effects::{Direction, EffectMode, EffectSettings};
use ajazz_rgb::factory::FactoryPreview;

use crate::engine::math::{pos2, vec2, Align2, Pos2, Rect};
use crate::engine::motion::Id;
use crate::engine::paint::SurfaceKind;
use crate::engine::text::FontSpec;
use crate::engine::widgets::{taffy_row, TaffyItem, UiContext};
use crate::ipc::HardwareCoordinator;
use crate::theme::{self, tr};

const BUILTIN_MODES: [EffectMode; 15] = [
    EffectMode::Static,
    EffectMode::Off,
    EffectMode::Breathing,
    EffectMode::Spectrum,
    EffectMode::Rain,
    EffectMode::Starry,
    EffectMode::RetroSnake,
    EffectMode::SineWave,
    EffectMode::Scroll,
    EffectMode::Windmill,
    EffectMode::TopBottom,
    EffectMode::Cross,
    EffectMode::Galloping,
    EffectMode::NeonStream,
    EffectMode::Kaleidoscope,
];

const TYPING_MODES: [EffectMode; 11] = [
    EffectMode::KeyBreathing,
    EffectMode::Ejection,
    EffectMode::Ripple,
    EffectMode::TypingSplash,
    EffectMode::TypingRoulette,
    EffectMode::TypingShockwave,
    EffectMode::TypingHeatmap,
    EffectMode::TypingMatrix,
    EffectMode::TypingLaser,
    EffectMode::TypingSparks,
    EffectMode::TypingAurora,
];

#[derive(Default)]
pub struct EffectsState {
    pub current_settings: EffectSettings,
    pub preview: FactoryPreview,
    pub status_message: Option<(String, bool)>,
    typing_tab: bool,
    pending_apply: Option<(Instant, Receiver<Result<(), String>>)>,
}

impl EffectsState {
    pub fn cycle(&mut self, dir: i32, hw: &HardwareCoordinator) {
        let pool: &[EffectMode] = if self.current_settings.mode.is_typing_reactive() {
            &TYPING_MODES
        } else {
            &BUILTIN_MODES
        };
        let pos = pool
            .iter()
            .position(|&m| m == self.current_settings.mode)
            .unwrap_or(0);
        let next = ((pos as i32 + dir).rem_euclid(pool.len() as i32)) as usize;
        self.current_settings.mode = pool[next];
        self.typing_tab = self.current_settings.mode.is_typing_reactive();
        let rx = hw.set_effect(&self.current_settings);
        self.pending_apply = Some((Instant::now(), rx));
    }

    pub fn poll_apply(&mut self) {
        if let Some((_, rx)) = &self.pending_apply {
            match rx.try_recv() {
                Ok(Ok(())) => {
                    self.status_message = Some(("Applied to keyboard.".into(), true));
                    self.pending_apply = None;
                }
                Ok(Err(e)) => {
                    self.status_message = Some((e, false));
                    self.pending_apply = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(_) => {
                    self.status_message = Some(("Apply worker cancelled.".into(), false));
                    self.pending_apply = None;
                }
            }
        }
    }
}

pub fn effect_name(m: EffectMode) -> &'static str {
    match m {
        EffectMode::Static => "Static",
        EffectMode::Off => "Off",
        EffectMode::Breathing => "Breathe",
        EffectMode::Spectrum => "Rainbow wave",
        EffectMode::Ejection => "Flash away",
        EffectMode::Rain => "Rain",
        EffectMode::Kaleidoscope => "Kaleidoscope",
        EffectMode::Ripple => "Ripple",
        EffectMode::Starry => "Starlight",
        EffectMode::RetroSnake => "Snake",
        EffectMode::KeyBreathing => "Reactive",
        EffectMode::SineWave => "Sine",
        EffectMode::Scroll => "Shadow",
        EffectMode::Windmill => "Windmill",
        EffectMode::TopBottom => "Waterfall",
        EffectMode::Cross => "Blossom",
        EffectMode::Galloping => "Storm",
        EffectMode::NeonStream => "Neon",
        EffectMode::TypingSplash => "Gradient splash",
        EffectMode::TypingRoulette => "Chaos roulette",
        EffectMode::TypingShockwave => "Shockwave",
        EffectMode::TypingHeatmap => "Heatmap",
        EffectMode::TypingMatrix => "Matrix rain",
        EffectMode::TypingLaser => "Crossfire",
        EffectMode::TypingSparks => "Sparks",
        EffectMode::TypingAurora => "Aurora",
        _ => "Effect",
    }
}

/// Render Effects Studio inside `rect` with true `scrollEdgeEffect` where the preset list glides
/// directly under translucent frosted top category pill & bottom parameter/CTA glass panel.
pub fn render_effects_studio(
    ui: &mut UiContext,
    rect: Rect,
    state: &mut EffectsState,
    hw: &mut HardwareCoordinator,
) {
    let header_h = 74.0;
    let mode = state.current_settings.mode;
    let shows_params = !matches!(mode, EffectMode::Off);
    let has_speed = !matches!(mode, EffectMode::Static | EffectMode::Off);
    let is_rainbow = state.current_settings.palette_color == PaletteColor::Rainbow
        && state.current_settings.custom_color.is_none();
    let has_color = mode.supports_solid() && (!is_rainbow || matches!(mode, EffectMode::Static));
    let footer_h = if !shows_params {
        86.0
    } else if has_speed && has_color {
        232.0
    } else {
        172.0
    };

    let list_modes: &[EffectMode] = if state.typing_tab {
        &TYPING_MODES
    } else {
        &BUILTIN_MODES
    };
    // 1) Scroll list stays strictly above bottom parameter controls so text never collides,
    // while allowing top items to tuck gently underneath the translucent top bar (`scrollEdgeEffect`).
    let row_h = 36.0;
    let gap = 4.0;
    let list_viewport = Rect::from_min_max(
        pos2(rect.min.x, rect.min.y + header_h - 6.0),
        pos2(
            rect.max.x,
            (rect.max.y - footer_h - 6.0).max(rect.min.y + header_h),
        ),
    );
    let content_h = list_modes.len() as f32 * (row_h + gap) + 16.0;
    let scroll_off = ui.begin_scroll_area(
        Id::new(("effects_scroll", state.typing_tab)),
        list_viewport,
        content_h,
    );
    let mut item_y = list_viewport.min.y + 10.0 - scroll_off;
    for &m in list_modes {
        let item_r = Rect::from_min_size(
            pos2(list_viewport.min.x + 2.0, item_y),
            vec2(list_viewport.width() - 10.0, row_h),
        );
        if item_r.max.y >= list_viewport.min.y && item_r.min.y <= list_viewport.max.y {
            let preview_cfg = EffectSettings {
                mode: m,
                brightness: state.current_settings.brightness.max(3),
                ..state.current_settings.clone()
            };
            let sample = state.preview.frame(&preview_cfg, 1.2);
            let sel = state.current_settings.mode == m;
            if super::keycaps::preset(
                ui,
                Id::new(("eff_mode", effect_name(m))),
                item_r,
                effect_name(m),
                &sample,
                sel,
            )
            .clicked
            {
                state.current_settings.mode = m;
                state.status_message = None;
            }
        }
        item_y += row_h + gap;
    }
    ui.end_scroll_area(Id::new(("effects_scroll", state.typing_tab)), list_viewport);

    // 2) Top floating translucent frosted header (`Effects` + `Built-in | Typing`) refracting list behind!
    let top_rect = Rect::from_min_size(rect.min, vec2(rect.width(), header_h));
    ui.glass_surface(top_rect, 14.0, SurfaceKind::Card, 0.15, None);
    ui.draw.text(
        pos2(top_rect.min.x + 12.0, top_rect.min.y + 10.0),
        Align2::LEFT_TOP,
        tr("Effects"),
        FontSpec::title(18.0),
        ui.palette.text_primary,
    );
    let mut tab_idx = usize::from(state.typing_tab);
    let seg_r = Rect::from_min_size(
        pos2(top_rect.min.x + 10.0, top_rect.min.y + 38.0),
        vec2(top_rect.width() - 20.0, 30.0),
    );
    if ui
        .segmented(
            Id::new("eff_category"),
            seg_r,
            &[tr("Built-in"), tr("Typing")],
            &mut tab_idx,
        )
        .changed
    {
        state.typing_tab = tab_idx == 1;
        state.current_settings.mode = if state.typing_tab {
            EffectMode::TypingMatrix
        } else {
            EffectMode::Spectrum
        };
    }

    // 3) Bottom floating translucent glass parameter cluster (`scrollEdgeEffect` bottom bar)
    let bot_rect = Rect::from_min_size(
        pos2(rect.min.x, rect.max.y - footer_h),
        vec2(rect.width(), footer_h),
    );
    ui.glass_surface(bot_rect, 14.0, SurfaceKind::Card, 0.18, None);
    let inner = bot_rect.shrink2(vec2(12.0, 10.0));
    let mut fy = inner.min.y;

    if shows_params {
        let row = taffy_row(
            Rect::from_min_size(pos2(inner.min.x, fy), vec2(inner.width(), 20.0)),
            &[TaffyItem::Grow(1.0), TaffyItem::Fixed(34.0)],
            6.0,
        );
        ui.draw.text(
            row[0].left_center(),
            Align2::LEFT_CENTER,
            tr("Brightness"),
            FontSpec::body(12.5),
            ui.palette.text_secondary,
        );
        ui.draw.text(
            row[1].right_center(),
            Align2::RIGHT_CENTER,
            format!("{}", state.current_settings.brightness),
            FontSpec::tabular(12.5),
            ui.palette.text_primary,
        );
        fy += 18.0;
        let mut br = state.current_settings.brightness as f32;
        if ui
            .slider(
                Id::new("eff_bright"),
                Rect::from_min_size(pos2(inner.min.x + 4.0, fy), vec2(inner.width() - 8.0, 20.0)),
                &mut br,
                1.0..=5.0,
                Some(1.0),
            )
            .changed
        {
            state.current_settings.brightness = br.round() as u8;
        }
        fy += 24.0;
    }

    if has_speed {
        let row = taffy_row(
            Rect::from_min_size(pos2(inner.min.x, fy), vec2(inner.width(), 20.0)),
            &[TaffyItem::Grow(1.0), TaffyItem::Fixed(34.0)],
            6.0,
        );
        ui.draw.text(
            row[0].left_center(),
            Align2::LEFT_CENTER,
            tr("Speed"),
            FontSpec::body(12.5),
            ui.palette.text_secondary,
        );
        ui.draw.text(
            row[1].right_center(),
            Align2::RIGHT_CENTER,
            format!("{}", state.current_settings.speed),
            FontSpec::tabular(12.5),
            ui.palette.text_primary,
        );
        fy += 18.0;
        let mut sp = state.current_settings.speed as f32;
        if ui
            .slider(
                Id::new("eff_speed"),
                Rect::from_min_size(pos2(inner.min.x + 4.0, fy), vec2(inner.width() - 8.0, 20.0)),
                &mut sp,
                1.0..=5.0,
                Some(1.0),
            )
            .changed
        {
            state.current_settings.speed = sp.round() as u8;
        }
        fy += 24.0;

        let mut dir_idx = usize::from(state.current_settings.direction == Direction::Left);
        if ui
            .segmented(
                Id::new("eff_dir"),
                Rect::from_min_size(pos2(inner.min.x, fy), vec2(inner.width(), 26.0)),
                &[tr("Left to right"), tr("Right to left")],
                &mut dir_idx,
            )
            .changed
        {
            state.current_settings.direction = if dir_idx == 1 {
                Direction::Left
            } else {
                Direction::Right
            };
        }
        fy += 30.0;
    }

    if mode.supports_solid() && !matches!(mode, EffectMode::Static) {
        let mut rb = is_rainbow;
        ui.draw.text(
            pos2(inner.min.x, fy + 13.0),
            Align2::LEFT_CENTER,
            tr("Rainbow"),
            FontSpec::body(12.5),
            ui.palette.text_secondary,
        );
        if ui
            .toggle(
                Id::new("eff_rainbow"),
                Rect::from_min_size(pos2(inner.max.x - 44.0, fy), vec2(44.0, 26.0)),
                &mut rb,
            )
            .changed
        {
            if rb {
                state.current_settings.palette_color = PaletteColor::Rainbow;
                state.current_settings.custom_color = None;
            } else {
                state.current_settings.custom_color = Some(Color::new(0, 175, 255));
                state.current_settings.palette_color = PaletteColor::Blue;
            }
        }
        fy += 30.0;
    }

    if has_color && !matches!(mode, EffectMode::Off) {
        let c_row = taffy_row(
            Rect::from_min_size(pos2(inner.min.x, fy), vec2(inner.width(), 24.0)),
            &[TaffyItem::Grow(1.0), TaffyItem::Fixed(40.0)],
            8.0,
        );
        ui.draw.text(
            c_row[0].left_center(),
            Align2::LEFT_CENTER,
            tr("Color"),
            FontSpec::body(12.5),
            ui.palette.text_secondary,
        );
        let cur = state
            .current_settings
            .custom_color
            .unwrap_or(Color::new(0, 175, 255));
        let mut rgb = [cur.r, cur.g, cur.b];
        if ui
            .color_swatch(Id::new("eff_color"), c_row[1], &mut rgb)
            .changed
        {
            let chosen = Color::new(rgb[0], rgb[1], rgb[2]);
            state.current_settings.custom_color = Some(chosen);
            state.current_settings.palette_color = PaletteColor::closest(chosen);
        }
    }

    let apply_r = Rect::from_min_size(
        pos2(inner.min.x, inner.max.y - 34.0),
        vec2(inner.width(), 34.0),
    );
    if ui
        .primary_button(Id::new("eff_apply"), apply_r, tr("Apply to Keyboard"))
        .clicked
    {
        state.pending_apply = Some((Instant::now(), hw.set_effect(&state.current_settings)));
    }

    if let Some((msg, ok)) = &state.status_message {
        ui.draw.text(
            pos2(inner.min.x, apply_r.min.y - 12.0),
            Align2::LEFT_CENTER,
            msg.as_str(),
            FontSpec::caption(11.0),
            if *ok {
                theme::success_ink(ui.palette.dark)
            } else {
                theme::danger_ink(ui.palette.dark)
            },
        );
    }
}

pub fn saved_swatches(ui: &mut UiContext, pos: Pos2, width: f32, current: Color) -> Option<Color> {
    super::keyboard_canvas::quick_swatches(ui, pos, width, current)
}
