//! Music Studio visualizer inspector + 16-band Liquid Glass logarithmic frequency spectrum card.

use ajazz_audio::capture::AudioSource;
use ajazz_audio::spectrum::AUDIO_BANDS;
use ajazz_audio::visualizer::{
    ColorMode, ColorPalette, VisualizerConfig, VisualizerStyle, ZoneDirection,
};

use crate::audio_worker::{AudioVisualizerState, AudioVisualizerWorker};
use crate::engine::math::{pos2, vec2, Align2, Color32, Pos2, Rect, Stroke};
use crate::engine::motion::Id;
use crate::engine::text::FontSpec;
use crate::engine::widgets::{taffy_row, TaffyItem, UiContext};
use crate::ipc::HardwareCoordinator;
use crate::theme::{self, tr};
use crate::views::party::{Graphic, GRAPHICS};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AudioSourceChoice {
    #[default]
    DesktopAudio,
    Microphone,
}

impl AudioSourceChoice {
    pub fn name(self) -> &'static str {
        match self {
            Self::DesktopAudio => "Desktop audio",
            Self::Microphone => "Microphone",
        }
    }

    pub fn to_audio_source(self) -> AudioSource {
        match self {
            Self::DesktopAudio => AudioSource::SystemLoopback,
            Self::Microphone => AudioSource::Microphone,
        }
    }

    fn ipc_name(self) -> &'static str {
        match self {
            Self::DesktopAudio => "desktop",
            Self::Microphone => "mic",
        }
    }
}

pub struct MusicStudioState {
    pub audio_source: AudioSourceChoice,
    pub style: VisualizerStyle,
    pub color_mode: ColorMode,
    pub direction: ZoneDirection,
    pub morph_speed: f32,
    pub sensitivity: f32,
    pub noise_gate: f32,
    pub decay_speed: f32,
    pub peak_hold: bool,
    pub fps: u32,
    pub graphic: Graphic,
    pub advanced_open: bool,
}

impl Default for MusicStudioState {
    fn default() -> Self {
        Self {
            audio_source: AudioSourceChoice::DesktopAudio,
            style: VisualizerStyle::RippleTank,
            color_mode: ColorMode::RandomZoneGradient {
                direction: ZoneDirection::Horizontal,
            },
            direction: ZoneDirection::Horizontal,
            morph_speed: 4.0,
            sensitivity: 0.70,
            noise_gate: 0.02,
            decay_speed: 6.5,
            peak_hold: true,
            fps: 60,
            graphic: Graphic::Chaos,
            advanced_open: false,
        }
    }
}

impl MusicStudioState {
    pub fn to_config(&self) -> VisualizerConfig {
        let color_mode = match self.color_mode {
            ColorMode::RandomZoneGradient { .. } => ColorMode::RandomZoneGradient {
                direction: self.direction,
            },
            ref other => other.clone(),
        };
        VisualizerConfig {
            style: self.style,
            color_mode,
            sensitivity: self.sensitivity,
            noise_gate: self.noise_gate,
            decay_speed: self.decay_speed,
            peak_hold: self.peak_hold,
            fps: self.fps,
            morph_speed: self.morph_speed,
        }
    }
}

const STYLES: [(VisualizerStyle, &str); 16] = [
    (VisualizerStyle::RippleTank, "Ripple tank"),
    (VisualizerStyle::Spectrum, "Spectrum bars"),
    (VisualizerStyle::Pulse, "Pulse glow"),
    (VisualizerStyle::Wave, "Rainbow wave (Audio)"),
    (VisualizerStyle::Aurora, "Aurora"),
    (VisualizerStyle::Cymatics, "Cymatics"),
    (VisualizerStyle::Oscilloscope, "Oscilloscope"),
    (VisualizerStyle::Sonar, "Beat sonar"),
    (VisualizerStyle::Synapse, "Neural synapse"),
    (VisualizerStyle::Passion, "Passion fire"),
    (VisualizerStyle::Matrix, "Matrix rain"),
    (VisualizerStyle::Snow, "Snowfall"),
    (VisualizerStyle::Voice, "Vocal ribbons"),
    (VisualizerStyle::Stream, "Stream flow"),
    (VisualizerStyle::Pearls, "Pearls"),
    (VisualizerStyle::Mountains, "Mountains"),
];

pub fn style_name(s: VisualizerStyle) -> &'static str {
    STYLES
        .iter()
        .find(|(st, _)| *st == s)
        .map_or("Spectrum", |(_, name)| *name)
}

const BAND_LABELS: [&str; AUDIO_BANDS] = [
    "30", "60", "110", "180", "280", "450", "700", "1.1k", "1.8k", "2.8k", "4.2k", "6k", "8.5k",
    "11.5k", "14k", "18k",
];

/// Render translucent 16-band logarithmic LED frequency visualizer card beneath the keyboard.
pub fn spectrum(
    ui: &mut UiContext,
    origin: Pos2,
    width: f32,
    audio: &AudioVisualizerState,
    state: &MusicStudioState,
) -> f32 {
    let card_h = 122.0;
    let card = Rect::from_min_size(origin, vec2(width, card_h));
    ui.card(card, 16.0);

    let head_y = card.min.y + 18.0;
    ui.draw.text(
        pos2(card.min.x + 14.0, head_y),
        Align2::LEFT_CENTER,
        tr("Frequency spectrum"),
        FontSpec::label(13.0),
        ui.palette.text_primary,
    );
    ui.draw.text(
        pos2(card.max.x - 14.0, head_y),
        Align2::RIGHT_CENTER,
        "Hz",
        FontSpec::tabular(11.5),
        ui.palette.text_muted,
    );

    let plot = Rect::from_min_max(
        pos2(card.min.x + 14.0, card.min.y + 34.0),
        pos2(card.max.x - 14.0, card.max.y - 24.0),
    );
    let slot_w = plot.width() / AUDIO_BANDS as f32;
    let bar_w = (slot_w - 6.0).clamp(6.0, 26.0);

    // Subtle horizontal gridlines inside plot
    for frac in [0.25_f32, 0.55, 0.85] {
        let gy = plot.max.y - plot.height() * frac;
        ui.draw.hline(
            plot.min.x..=plot.max.x,
            gy,
            Stroke::new(1.0, theme::hairline(ui.palette.dark, ui.palette.solid)),
        );
    }

    for (i, label) in BAND_LABELS.iter().enumerate() {
        let raw_lvl = if audio.is_active {
            audio.levels[i]
        } else {
            0.0
        }
        .clamp(0.0, 1.0);
        let raw_pk = if audio.is_active { audio.peaks[i] } else { 0.0 }.clamp(0.0, 1.0);
        let lvl = ui.motion.snappy(Id::new(("spec_bar", i)), raw_lvl);
        let pk = ui.motion.snappy(Id::new(("spec_pk", i)), raw_pk);

        let cx = plot.min.x + (i as f32 + 0.5) * slot_w;
        let active_h = (plot.height() * lvl).max(2.0);
        let bar_r = Rect::from_min_size(
            pos2(cx - bar_w * 0.5, plot.max.y - active_h),
            vec2(bar_w, active_h),
        );

        let c = match &state.color_mode {
            ColorMode::Palette(p) => p.band_color(i, lvl),
            _ => ColorPalette::StockClassic.band_color(i, lvl),
        };
        let fill = if audio.is_active && raw_lvl > 0.02 {
            Color32::from_rgba_unmultiplied(c.r, c.g, c.b, 224)
        } else {
            ui.palette.surface_trough
        };
        ui.draw.rect_filled(bar_r, 3.0, fill);

        if audio.is_active && state.peak_hold && pk > 0.04 {
            let py = plot.max.y - plot.height() * pk;
            ui.draw.rect_filled(
                Rect::from_center_size(pos2(cx, py), vec2(bar_w, 2.5)),
                1.2,
                Color32::from_white_alpha(if audio.beat_detected { 245 } else { 190 }),
            );
        }

        if ui.input.pointer_pos.is_some_and(|p| {
            p.x >= cx - slot_w * 0.5
                && p.x <= cx + slot_w * 0.5
                && p.y >= plot.min.y
                && p.y <= card.max.y
        }) {
            ui.request_tooltip(bar_r, format!("{} Hz · {:.0}%", label, lvl * 100.0));
        }

        ui.draw.text(
            pos2(cx, card.max.y - 12.0),
            Align2::CENTER_CENTER,
            *label,
            FontSpec::tabular(10.0),
            ui.palette.text_muted,
        );
    }

    card_h
}

pub fn render_music_studio(
    ui: &mut UiContext,
    origin: Pos2,
    width: f32,
    s: &mut MusicStudioState,
    hw: &mut HardwareCoordinator,
    worker: &mut AudioVisualizerWorker,
    audio: &AudioVisualizerState,
) -> (f32, bool) {
    let mut y = origin.y;
    ui.draw.text(
        pos2(origin.x, y + 10.0),
        Align2::LEFT_CENTER,
        tr("Visualizer"),
        FontSpec::title(18.0),
        ui.palette.text_primary,
    );
    y += 32.0;

    // Input source
    ui.draw.text(
        pos2(origin.x, y),
        Align2::LEFT_TOP,
        tr("Input"),
        FontSpec::body(12.5),
        ui.palette.text_secondary,
    );
    y += 18.0;
    let src_opts = [(tr("Desktop audio"), 0usize), (tr("Microphone"), 1usize)];
    let mut src_idx = usize::from(s.audio_source == AudioSourceChoice::Microphone);
    if ui
        .picker(
            Id::new("mus_source"),
            Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0)),
            src_opts[src_idx].0,
            &src_opts,
            &mut src_idx,
        )
        .changed
    {
        s.audio_source = if src_idx == 1 {
            AudioSourceChoice::Microphone
        } else {
            AudioSourceChoice::DesktopAudio
        };
    }
    y += 40.0;

    // Start / Stop primary Liquid Glass capsule button
    let toggle_r = Rect::from_min_size(pos2(origin.x, y), vec2(width, 34.0));
    let toggle_resp = if audio.is_active {
        ui.danger_button(Id::new("mus_start_stop"), toggle_r, tr("Stop Visualizer"))
    } else {
        ui.primary_button(Id::new("mus_start_stop"), toggle_r, tr("Start Visualizer"))
    };
    if toggle_resp.clicked {
        if audio.is_active {
            worker.stop();
            let _ = hw.stop_music();
        } else {
            let cfg = s.to_config();
            worker.start(
                cfg.clone(),
                Some(s.audio_source.to_audio_source()),
                hw.direct_device(),
            );
            let _ = hw.start_music(
                cfg.style.name(),
                &cfg.color_mode,
                None,
                None,
                cfg.sensitivity,
                Some(cfg.noise_gate),
                Some(cfg.decay_speed),
                Some(cfg.peak_hold),
                Some(s.audio_source.ipc_name()),
                cfg.fps,
                Some(cfg.morph_speed),
            );
        }
    }
    y += 44.0;

    if let Some(err) = &audio.error {
        ui.draw.text_wrapped(
            pos2(origin.x, y),
            Align2::LEFT_TOP,
            err.as_str(),
            FontSpec::caption(12.0),
            theme::danger_ink(ui.palette.dark),
            width,
        );
        y += 28.0;
    }

    let before_cfg = s.to_config();

    // Keyboard style picker
    ui.draw.text(
        pos2(origin.x, y),
        Align2::LEFT_TOP,
        tr("Keyboard style"),
        FontSpec::body(12.5),
        ui.palette.text_secondary,
    );
    y += 18.0;
    let style_items: Vec<(&str, usize)> = STYLES
        .iter()
        .enumerate()
        .map(|(i, (_, lbl))| (tr(lbl), i))
        .collect();
    let mut style_idx = STYLES
        .iter()
        .position(|(st, _)| *st == s.style)
        .unwrap_or(0);
    if ui
        .picker(
            Id::new("mus_style"),
            Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0)),
            style_items[style_idx].0,
            &style_items,
            &mut style_idx,
        )
        .changed
    {
        s.style = STYLES[style_idx].0;
    }
    y += 40.0;

    // Color mode picker
    ui.draw.text(
        pos2(origin.x, y),
        Align2::LEFT_TOP,
        tr("Color"),
        FontSpec::body(12.5),
        ui.palette.text_secondary,
    );
    y += 18.0;
    let color_items = [
        (tr("Color zones"), 0usize),
        ("Rainbow spectrum", 1),
        ("Neon cyberpunk", 2),
        ("Thermal fire", 3),
        ("Oceanic ice", 4),
        ("Per-key beat", 5),
        ("Flowing keys", 6),
        ("Mosaic", 7),
    ];
    let mut cidx = match s.color_mode {
        ColorMode::RandomZoneGradient { .. } => 0,
        ColorMode::Palette(ColorPalette::StockClassic) => 1,
        ColorMode::Palette(ColorPalette::CyberpunkNeon) => 2,
        ColorMode::Palette(ColorPalette::ThermalFire) => 3,
        ColorMode::Palette(ColorPalette::OceanicIce) => 4,
        ColorMode::RandomPerKeyBeat => 5,
        ColorMode::RandomPerKeyCycle => 6,
        _ => 7,
    };
    if ui
        .picker(
            Id::new("mus_color_mode"),
            Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0)),
            color_items[cidx].0,
            &color_items,
            &mut cidx,
        )
        .changed
    {
        s.color_mode = match cidx {
            1 => ColorMode::Palette(ColorPalette::StockClassic),
            2 => ColorMode::Palette(ColorPalette::CyberpunkNeon),
            3 => ColorMode::Palette(ColorPalette::ThermalFire),
            4 => ColorMode::Palette(ColorPalette::OceanicIce),
            5 => ColorMode::RandomPerKeyBeat,
            6 => ColorMode::RandomPerKeyCycle,
            7 => ColorMode::RandomPerKeyStatic,
            _ => ColorMode::RandomZoneGradient {
                direction: s.direction,
            },
        };
    }
    y += 40.0;

    // Direction picker (relevant for Color zones)
    if matches!(s.color_mode, ColorMode::RandomZoneGradient { .. }) {
        ui.draw.text(
            pos2(origin.x, y),
            Align2::LEFT_TOP,
            tr("Direction"),
            FontSpec::body(12.5),
            ui.palette.text_secondary,
        );
        y += 18.0;
        let dir_items = [
            (tr("Horizontal"), 0usize),
            (tr("Vertical"), 1),
            (tr("Center Out"), 2),
            ("Diagonal", 3),
        ];
        let mut didx = match s.direction {
            ZoneDirection::Horizontal => 0,
            ZoneDirection::Vertical => 1,
            ZoneDirection::Radial => 2,
            ZoneDirection::Diagonal => 3,
        };
        if ui
            .picker(
                Id::new("mus_dir"),
                Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0)),
                dir_items[didx].0,
                &dir_items,
                &mut didx,
            )
            .changed
        {
            s.direction = match didx {
                1 => ZoneDirection::Vertical,
                2 => ZoneDirection::Radial,
                3 => ZoneDirection::Diagonal,
                _ => ZoneDirection::Horizontal,
            };
        }
        y += 40.0;
    }

    // Morph speed
    let m_row = taffy_row(
        Rect::from_min_size(pos2(origin.x, y), vec2(width, 20.0)),
        &[TaffyItem::Grow(1.0), TaffyItem::Fixed(48.0)],
        6.0,
    );
    ui.draw.text(
        m_row[0].left_center(),
        Align2::LEFT_CENTER,
        tr("Morph speed"),
        FontSpec::body(12.5),
        ui.palette.text_secondary,
    );
    ui.draw.text(
        m_row[1].right_center(),
        Align2::RIGHT_CENTER,
        format!("{:.2}", s.morph_speed),
        FontSpec::tabular(12.5),
        ui.palette.text_primary,
    );
    y += 20.0;
    ui.slider(
        Id::new("mus_morph"),
        Rect::from_min_size(pos2(origin.x, y), vec2(width, 22.0)),
        &mut s.morph_speed,
        0.5..=8.0,
        Some(0.25),
    );
    y += 28.0;

    if ui
        .capsule_button(
            Id::new("mus_shuffle"),
            Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0)),
            tr("Shuffle Gradient"),
            false,
        )
        .clicked
    {
        worker.shuffle_zones();
        hw.shuffle_music_zones();
    }
    y += 40.0;

    // Sensitivity
    let s_row = taffy_row(
        Rect::from_min_size(pos2(origin.x, y), vec2(width, 20.0)),
        &[TaffyItem::Grow(1.0), TaffyItem::Fixed(48.0)],
        6.0,
    );
    ui.draw.text(
        s_row[0].left_center(),
        Align2::LEFT_CENTER,
        tr("Sensitivity"),
        FontSpec::body(12.5),
        ui.palette.text_secondary,
    );
    ui.draw.text(
        s_row[1].right_center(),
        Align2::RIGHT_CENTER,
        format!("{:.2}", s.sensitivity),
        FontSpec::tabular(12.5),
        ui.palette.text_primary,
    );
    y += 20.0;
    ui.slider(
        Id::new("mus_sens"),
        Rect::from_min_size(pos2(origin.x, y), vec2(width, 22.0)),
        &mut s.sensitivity,
        0.25..=3.0,
        Some(0.05),
    );
    y += 28.0;

    // Animated Advanced accordion
    let mut adv_open = s.advanced_open;
    let adv_used = ui.accordion(
        Id::new("mus_adv"),
        pos2(origin.x, y),
        width,
        tr("Advanced"),
        &mut adv_open,
        132.0,
        |ui, body| {
            let mut ay = body.min.y + 4.0;
            ui.draw.text(
                pos2(body.min.x, ay + 13.0),
                Align2::LEFT_CENTER,
                "Peak hold",
                FontSpec::body(12.5),
                ui.palette.text_primary,
            );
            ui.toggle(
                Id::new("mus_peak_hold"),
                Rect::from_min_size(pos2(body.max.x - 44.0, ay), vec2(44.0, 26.0)),
                &mut s.peak_hold,
            );
            ay += 34.0;

            ui.draw.text(
                pos2(body.min.x, ay + 8.0),
                Align2::LEFT_CENTER,
                tr("Noise floor"),
                FontSpec::body(12.0),
                ui.palette.text_secondary,
            );
            ui.draw.text(
                pos2(body.max.x, ay + 8.0),
                Align2::RIGHT_CENTER,
                format!("{:.3}", s.noise_gate),
                FontSpec::tabular(12.0),
                ui.palette.text_primary,
            );
            ay += 18.0;
            ui.slider(
                Id::new("mus_gate"),
                Rect::from_min_size(pos2(body.min.x, ay), vec2(body.width(), 20.0)),
                &mut s.noise_gate,
                0.005..=0.15,
                Some(0.005),
            );
            ay += 26.0;

            ui.draw.text(
                pos2(body.min.x, ay + 8.0),
                Align2::LEFT_CENTER,
                "Decay speed",
                FontSpec::body(12.0),
                ui.palette.text_secondary,
            );
            ui.draw.text(
                pos2(body.max.x, ay + 8.0),
                Align2::RIGHT_CENTER,
                format!("{:.1}", s.decay_speed),
                FontSpec::tabular(12.0),
                ui.palette.text_primary,
            );
            ay += 18.0;
            ui.slider(
                Id::new("mus_decay"),
                Rect::from_min_size(pos2(body.min.x, ay), vec2(body.width(), 20.0)),
                &mut s.decay_speed,
                2.0..=16.0,
                Some(0.5),
            );
        },
    );
    s.advanced_open = adv_open;
    y += adv_used + 10.0;

    theme::hairline_divider(ui, y, origin.x, origin.x + width);
    y += 10.0;

    ui.draw.text(
        pos2(origin.x, y),
        Align2::LEFT_TOP,
        tr("Fullscreen graphic"),
        FontSpec::body(12.5),
        ui.palette.text_secondary,
    );
    y += 18.0;
    let gfx_items: Vec<(&str, usize)> = GRAPHICS
        .iter()
        .enumerate()
        .map(|(i, (lbl, _))| (*lbl, i))
        .collect();
    let mut gidx = GRAPHICS
        .iter()
        .position(|(_, g)| *g == s.graphic)
        .unwrap_or(0);
    if ui
        .picker(
            Id::new("mus_graphic"),
            Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0)),
            gfx_items[gidx].0,
            &gfx_items,
            &mut gidx,
        )
        .changed
    {
        s.graphic = GRAPHICS[gidx].1;
    }
    y += 40.0;

    let mut enter_party = false;
    let party_btn = Rect::from_min_size(pos2(origin.x, y), vec2(width, 34.0));
    if audio.is_active {
        if ui
            .primary_button(
                Id::new("mus_party"),
                party_btn,
                tr("Party Fullscreen · F11"),
            )
            .clicked
        {
            enter_party = true;
        }
    } else {
        ui.capsule_button(
            Id::new("mus_party_dim"),
            party_btn,
            tr("Party Fullscreen · F11"),
            false,
        );
    }
    y += 42.0;

    // Hot-reload live audio config changes to worker + daemon
    let after_cfg = s.to_config();
    if audio.is_active && after_cfg != before_cfg {
        worker.update_config(after_cfg.clone());
        hw.update_music_config(
            after_cfg.style.name(),
            &after_cfg.color_mode,
            None,
            None,
            after_cfg.sensitivity,
            Some(after_cfg.noise_gate),
            Some(after_cfg.decay_speed),
            Some(after_cfg.peak_hold),
            Some(s.audio_source.ipc_name()),
            after_cfg.fps,
            Some(after_cfg.morph_speed),
        );
    }

    (y - origin.y, enter_party)
}
