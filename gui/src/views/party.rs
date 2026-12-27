//! Fullscreen synchronized GPU visualizers (`Chaos`, `Chaos2`, `Silk`, `Horizon`, `Warp`) + floating glass HUD.

use std::f32::consts::TAU;
use std::sync::mpsc::{Receiver, TryRecvError};

use ajazz_audio::capture::AudioTap;
use ajazz_audio::reaction::{MusicalFeatures, Reaction, ReactionAnalyzer};
use ajazz_audio::spectrum::AUDIO_BANDS;
use ajazz_rgb::color::Color;
use ajazz_rgb::layout::KEYS;

use crate::audio_worker::AudioVisualizerState;
use crate::engine::input::LogicalKey;
use crate::engine::math::{pos2, vec2, Align2, Color32, Mesh, Pos2, Rect, Vec2};
use crate::engine::motion::Id;
use crate::engine::text::FontSpec;
use crate::engine::widgets::UiContext;
use crate::ipc::{ConnectionMode, DaemonResponse, HardwareCoordinator};

mod scenes;

const ZONES: usize = 10;
type Palette = [Color; ZONES];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Graphic {
    #[default]
    Chaos,
    Chaos2,
    Silk,
    Horizon,
    Warp,
}

pub const GRAPHICS: [(&str, Graphic); 5] = [
    ("Chaos", Graphic::Chaos),
    ("Chaos 2", Graphic::Chaos2),
    ("Silk", Graphic::Silk),
    ("Horizon", Graphic::Horizon),
    ("Warp", Graphic::Warp),
];

impl Graphic {
    pub fn shortcut(self, key: LogicalKey) -> Option<Self> {
        let idx = GRAPHICS.iter().position(|(_, g)| *g == self).unwrap_or(0);
        match key {
            LogicalKey::Char('1') => Some(Graphic::Chaos),
            LogicalKey::Char('2') => Some(Graphic::Chaos2),
            LogicalKey::Char('3') => Some(Graphic::Silk),
            LogicalKey::Char('4') => Some(Graphic::Horizon),
            LogicalKey::Char('5') => Some(Graphic::Warp),
            LogicalKey::Right => Some(GRAPHICS[(idx + 1) % GRAPHICS.len()].1),
            LogicalKey::Left => Some(GRAPHICS[(idx + GRAPHICS.len() - 1) % GRAPHICS.len()].1),
            _ => None,
        }
    }
}

struct VisualInput {
    tap: AudioTap,
    analyzer: ReactionAnalyzer,
    samples: Vec<f32>,
    sensitivity: f32,
    noise_gate: f32,
}

impl VisualInput {
    fn read(&mut self, sensitivity: f32, noise_gate: f32, dt: f32) -> MusicalFeatures {
        if (self.sensitivity - sensitivity).abs() > 1e-4
            || (self.noise_gate - noise_gate).abs() > 1e-4
        {
            self.sensitivity = sensitivity;
            self.noise_gate = noise_gate;
            self.analyzer.set_params(sensitivity, noise_gate);
        }
        match self.tap.read_new_status(&mut self.samples) {
            ajazz_audio::capture::TapStatus::Ok => {
                if self.samples.is_empty() {
                    self.analyzer.advance_clock(dt)
                } else {
                    self.analyzer.process_features(&self.samples)
                }
            }
            ajazz_audio::capture::TapStatus::Silence => {
                self.analyzer.decay_silence(dt);
                self.analyzer.process_features(&[])
            }
            ajazz_audio::capture::TapStatus::Discontinuity => {
                self.analyzer.soft_reset();
                self.analyzer.process_features(&self.samples)
            }
        }
    }
}

#[derive(Default)]
struct ClassicMotion {
    phase: f32,
    pulse: f32,
    energy: f32,
    kick: f32,
    levels: [f32; AUDIO_BANDS],
}

impl ClassicMotion {
    fn update_ball(&mut self, audio: &ajazz_audio::spectrum::ClassicMeters, dt: f32) {
        self.energy = audio.levels.iter().sum::<f32>() / AUDIO_BANDS as f32;
        self.phase += dt * (0.26 + self.energy * 1.8);
        self.pulse = if audio.bass_jump {
            1.0
        } else {
            self.pulse * (-7.0 * dt).exp()
        };
        self.kick = audio.bass * 0.72 + self.pulse * 0.28;
        self.levels = audio.levels;
    }

    fn update(&mut self, dynamics: ajazz_audio::spectrum::Dynamics, dt: f32) {
        let bands = dynamics.bands;
        let impact = dynamics.hit;
        let follow = 1. - (-42. * dt).exp();
        for (level, target) in self.levels.iter_mut().zip(bands) {
            *level += (target - *level) * follow;
        }
        self.pulse = if impact > self.pulse {
            self.pulse + (impact - self.pulse) * follow
        } else {
            impact.max(self.pulse * (-8. * dt).exp())
        };
        let bass = self.levels[..4].iter().copied().fold(0_f32, f32::max);
        let rms = (self.levels.iter().map(|x| x * x).sum::<f32>() / AUDIO_BANDS as f32).sqrt();
        self.energy = (1.45 * rms + 0.19 * self.pulse).min(1.);
        self.kick = (0.36 * bass + 1.12 * self.pulse).min(1.);
        self.phase += dt * (0.045 + 1.9 * self.energy + 3.4 * self.pulse);
    }
}

#[derive(Default)]
struct Motion {
    layers: Reaction,
    mid_phase: f32,
    high_phase: f32,
    guitar_phase: f32,
    vocal_phase: f32,
    phase: f32,
    energy: f32,
    kick: f32,
    guitar: f32,
    vocal: f32,
    guitar_trigger: f32,
}

impl Motion {
    fn react_features(&mut self, features: MusicalFeatures, dt: f32) {
        self.react_inner(
            features.reaction(),
            features.beat.max(features.kick),
            (features.guitar, features.vocal),
            features.guitar_hit,
            dt,
        );
    }

    fn react_inner(
        &mut self,
        input: Reaction,
        beat_drive: f32,
        (guitar_drive, vocal_drive): (f32, f32),
        guitar_hit: bool,
        dt: f32,
    ) {
        self.guitar_trigger = if guitar_hit {
            guitar_drive.max(0.65)
        } else {
            0.0
        };
        self.layers = input;
        self.kick = (0.10 * input.bass.powf(1.5) + 0.94 * beat_drive).min(1.0);
        let mid_body = input.bands[3..11].iter().copied().fold(0.0f32, f32::max);
        self.guitar = guitar_drive.max(mid_body * 0.65).clamp(0.0, 1.0);
        self.vocal = vocal_drive.clamp(0.0, 1.0);
        let spec_body = (0.45 * input.bass + 0.40 * input.mids + 0.15 * input.highs).powf(1.1);
        let body =
            (0.50 * self.kick + 0.34 * self.guitar + 0.16 * self.vocal).max(spec_body * 0.78);
        self.energy += (body - self.energy) * (1. - (-dt * 22.).exp());
        self.phase += dt * (0.06 + 1.25 * self.energy + 5.2 * self.kick);
        self.mid_phase += dt * (0.15 + 3.8 * self.guitar + 1.6 * input.snap);
        self.guitar_phase += dt * (0.12 + 3.6 * self.guitar + 2.2 * self.guitar_trigger);
        self.vocal_phase += dt * (0.08 + 2.8 * self.vocal);
        self.high_phase += dt * (0.28 + 3.6 * input.highs + 8.5 * input.sparkle);
    }

    fn update(&mut self, audio: &AudioVisualizerState, dt: f32) {
        let (bands, impact) = match audio.dynamics {
            Some(d) => (d.bands, d.hit),
            None => (audio.levels, if audio.beat_detected { 1. } else { 0. }),
        };
        let peak = |range: &[f32]| range.iter().copied().fold(0_f32, f32::max);
        self.react_inner(
            Reaction {
                bands,
                bass: peak(&bands[..3]),
                mids: peak(&bands[4..9]),
                highs: peak(&bands[11..]),
                kick: impact * peak(&bands[..3]),
                snap: impact * peak(&bands[8..12]),
                sparkle: impact * peak(&bands[12..]),
            },
            impact,
            (peak(&bands[4..9]), 0.0),
            false,
            dt,
        );
    }
}

pub struct PartyView {
    controls_until: f64,
    last_click_time: f64,
    motion: Motion,
    chaos2: ClassicMotion,
    classic: ClassicMotion,
    input: Option<VisualInput>,
    last_reply: f64,
    palette: Palette,
    chaos2_palette: Palette,
    classic_palette: Palette,
    pending: Option<Receiver<DaemonResponse>>,
    remote: Option<AudioVisualizerState>,
    retry_at: f64,
}

impl PartyView {
    pub fn enter(time_secs: f64, tap: Option<AudioTap>, sensitivity: f32, noise_gate: f32) -> Self {
        Self {
            controls_until: time_secs + 2.5,
            last_click_time: -10.0,
            motion: Motion::default(),
            chaos2: ClassicMotion::default(),
            classic: ClassicMotion::default(),
            input: tap.map(|tap| VisualInput {
                analyzer: ReactionAnalyzer::new(tap.sample_rate, sensitivity, noise_gate),
                samples: Vec::with_capacity(tap.sample_rate as usize / 20),
                tap,
                sensitivity,
                noise_gate,
            }),
            last_reply: 0.0,
            palette: [Color::BLACK; ZONES],
            chaos2_palette: [Color::BLACK; ZONES],
            classic_palette: [Color::BLACK; ZONES],
            pending: None,
            remote: None,
            retry_at: 0.0,
        }
    }

    fn poll_daemon(&mut self, coordinator: &HardwareCoordinator, now: f64) {
        if coordinator.mode != ConnectionMode::ConnectedDaemon {
            self.remote = None;
            self.pending = None;
            return;
        }
        if now < self.retry_at {
            return;
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Err(TryRecvError::Empty) => return,
                Ok(DaemonResponse::MusicFrame {
                    colors,
                    levels,
                    bass,
                    beat,
                    dynamics,
                }) => {
                    self.last_reply = now;
                    self.remote = colors.try_into().ok().map(|frame| AudioVisualizerState {
                        frame,
                        levels,
                        bass,
                        beat_detected: beat,
                        dynamics,
                        is_active: true,
                        ..Default::default()
                    });
                }
                _ => {
                    self.remote = None;
                    self.pending = None;
                    self.retry_at = now + 1.0;
                    return;
                }
            }
        }
        self.pending = Some(coordinator.request_music_frame());
    }

    /// Returns `true` when fullscreen PartyView should exit cleanly back to desktop studio.
    #[allow(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut UiContext,
        dt: f32,
        local: AudioVisualizerState,
        coordinator: &HardwareCoordinator,
        graphic: &mut Graphic,
        sensitivity: f32,
        noise_gate: f32,
    ) -> bool {
        let now = ui.time_secs;
        let rect = Rect::from_min_size(Pos2::ZERO, ui.viewport);

        let moved = ui.input.pointer_delta.length_sq() > 0.25 || ui.input.primary_pressed;
        let mut exit =
            ui.input.key_pressed(LogicalKey::Escape) || ui.input.key_pressed(LogicalKey::F11);

        let dock_w = (rect.width() - 40.0).clamp(320.0, 480.0);
        let dock_rect =
            Rect::from_center_size(pos2(rect.center().x, rect.max.y - 54.0), vec2(dock_w, 64.0));
        let exit_rect = Rect::from_min_size(pos2(rect.max.x - 178.0, 20.0), vec2(158.0, 36.0));
        let over_controls = ui.input.pointer_pos.is_some_and(|p| {
            now < self.controls_until && (dock_rect.contains(p) || exit_rect.contains(p))
        });

        if ui.input.primary_pressed && !over_controls {
            if now - self.last_click_time < 0.35 {
                exit = true;
            }
            self.last_click_time = now;
        }

        let mut switched = None;
        for &k in &ui.input.keys_pressed {
            if let Some(g) = graphic.shortcut(k) {
                switched = Some(g);
                break;
            }
        }
        if let Some(g) = switched {
            *graphic = g;
        }
        if moved || switched.is_some() {
            self.controls_until = now + 2.5;
        }

        self.poll_daemon(coordinator, now);
        let audio = self
            .remote
            .as_ref()
            .filter(|_| now - self.last_reply < 0.12)
            .unwrap_or(&local);
        if let Some(input) = &mut self.input {
            let features = input.read(sensitivity, noise_gate, dt);
            self.motion.react_features(features, dt);
        } else {
            self.motion.update(&local, dt);
        }
        self.chaos2.update_ball(&local.classic, dt);
        self.classic.update(local.classic.dynamics, dt);

        let colors = keyboard_palette(audio);
        let raw_colors = raw_keyboard_palette(audio);
        let classic_colors = extract_zone_palette(&local.classic_frame, false);
        let blend = 1.0 - (-48.0 * dt).exp();
        let classic_blend = 1.0 - (-24.0 * dt).exp();
        for (i, new_raw) in raw_colors.into_iter().enumerate() {
            self.palette[i] = self.palette[i].lerp(colors[i], blend);
            self.chaos2_palette[i] = self.chaos2_palette[i].lerp(new_raw, classic_blend);
            self.classic_palette[i] =
                self.classic_palette[i].lerp(classic_colors[i], classic_blend);
        }

        let (classic, classic_colors) = if *graphic == Graphic::Chaos2 {
            (&self.chaos2, &self.chaos2_palette)
        } else {
            (&self.classic, &self.classic_palette)
        };
        let scene = scenes::Scene {
            rect,
            colors: &self.palette,
            classic_colors,
            classic_hit: classic.pulse,
            phase: self.motion.phase,
            energy: self.motion.energy,
            kick: self.motion.kick,
            beat: self.motion.kick,
            guitar: self.motion.guitar,
            vocal: self.motion.vocal,
            guitar_phase: self.motion.guitar_phase,
            vocal_phase: self.motion.vocal_phase,
            layers: self.motion.layers,
            mid_phase: self.motion.mid_phase,
            high_phase: self.motion.high_phase,
            classic_phase: classic.phase,
            classic_energy: classic.energy,
            classic_kick: classic.kick,
            classic_levels: classic.levels,
        };
        scene.paint(&mut ui.draw, *graphic);

        if now < self.controls_until {
            ui.glass_surface(
                dock_rect,
                18.0,
                crate::engine::paint::SurfaceKind::Sheet,
                0.2,
                None,
            );
            let mut g_idx = GRAPHICS
                .iter()
                .position(|(_, g)| *g == *graphic)
                .unwrap_or(0);
            let labels: Vec<&str> = GRAPHICS.iter().map(|(l, _)| *l).collect();
            let seg_r = Rect::from_min_size(
                pos2(dock_rect.min.x + 8.0, dock_rect.min.y + 8.0),
                vec2(dock_rect.width() - 16.0, 32.0),
            );
            if ui
                .segmented(Id::new("party_graphic_seg"), seg_r, &labels, &mut g_idx)
                .changed
            {
                *graphic = GRAPHICS[g_idx].1;
            }
            ui.draw.text(
                pos2(dock_rect.center().x, dock_rect.max.y - 11.0),
                Align2::CENTER_CENTER,
                "Switch with arrow keys or 1–5",
                FontSpec::caption(11.5),
                Color32::from_gray(224),
            );

            if ui
                .capsule_button(
                    Id::new("party_exit_btn"),
                    exit_rect,
                    "Exit Fullscreen   Esc",
                    false,
                )
                .clicked
            {
                exit = true;
            }
        } else {
            ui.hide_cursor = true;
        }

        exit || !local.is_active
    }
}

fn extract_zone_palette(
    frame: &[Color; ajazz_rgb::layout::TOTAL_LEDS],
    normalize: bool,
) -> Palette {
    let mut colors = [Color::BLACK; ZONES];
    let mut scores = [0; ZONES];
    for key in KEYS {
        let c = frame[key.hw_idx];
        let max = c.r.max(c.g).max(c.b);
        let chroma = max - c.r.min(c.g).min(c.b);
        let score = u16::from(max) + 3 * u16::from(chroma);
        let zone = key.audio_band;
        if max > 8 && score > scores[zone] {
            scores[zone] = score;
            colors[zone] = if normalize {
                let norm = 255.0 / max as f32;
                Color::new(
                    (c.r as f32 * norm).round().min(255.0) as u8,
                    (c.g as f32 * norm).round().min(255.0) as u8,
                    (c.b as f32 * norm).round().min(255.0) as u8,
                )
            } else {
                c
            };
        }
    }
    std::array::from_fn(|i| {
        (0..ZONES)
            .filter(|&j| scores[j] > 0)
            .min_by_key(|&j| j.abs_diff(i))
            .map_or(Color::new(12, 20, 40), |j| colors[j])
    })
}

fn keyboard_palette(audio: &AudioVisualizerState) -> Palette {
    extract_zone_palette(&audio.frame, true)
}

fn raw_keyboard_palette(audio: &AudioVisualizerState) -> Palette {
    extract_zone_palette(&audio.frame, false)
}

fn sample(colors: &Palette, t: f32) -> Color {
    let x = t.clamp(0.0, 1.0) * (ZONES - 1) as f32;
    let i = (x as usize).min(ZONES - 2);
    colors[i].lerp(colors[i + 1], x - i as f32)
}

fn rgb(c: Color, gain: f32) -> Color32 {
    let scale = |v: u8| (v as f32 * gain).clamp(0.0, 255.0) as u8;
    Color32::from_rgb(scale(c.r), scale(c.g), scale(c.b))
}

fn level_at(levels: &[f32; AUDIO_BANDS], t: f32) -> f32 {
    let x = t * (AUDIO_BANDS - 1) as f32;
    let i = (x as usize).min(AUDIO_BANDS - 2);
    let a = levels[i];
    let b = levels[i + 1];
    (a + (b - a) * (x - i as f32)).clamp(0.0, 1.0)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_ball_mesh(
    mesh: &mut Mesh,
    rect: Rect,
    colors: &Palette,
    levels: &[f32; AUDIO_BANDS],
    kick: f32,
    base_ratio: f32,
    kick_ratio: f32,
    pixel: f32,
) {
    const BARS: usize = AUDIO_BANDS * 6;
    let center = rect.center();
    let size = rect.size().min_elem();
    let radius = size * (base_ratio + kick_ratio * kick);
    scenes::add_circle_fill(mesh, center, radius, Color32::from_black_alpha(218));
    let mut bars = Mesh::new_premultiplied();
    let mut glow = Mesh::new_premultiplied();
    for i in 0..BARS {
        let turn = i as f32 / BARS as f32;
        let t = 1.0 - (2.0 * turn - 1.0).abs();
        let dir = Vec2::angled(TAU * (turn + 0.25));
        let level = level_at(levels, t);
        let color = sample(colors, t);
        let start = center + dir * radius;
        let length = size * (0.018 + level * 0.227);
        let width = TAU * radius / BARS as f32 * 0.72;
        let bright = rgb(color, 1.65);
        let root = rgb(color.lerp(Color::WHITE, 0.45), 1.2);
        scenes::draw_bar(
            &mut glow,
            start,
            dir,
            length,
            width,
            width * 3.5,
            [bright.gamma_multiply(0.14); 2],
        );
        scenes::draw_bar(
            &mut bars,
            start,
            dir,
            length,
            (width - pixel).max(0.0),
            pixel,
            [root, bright],
        );
    }
    let g_base = mesh.vertices.len() as u32;
    mesh.vertices.extend_from_slice(&glow.vertices);
    mesh.indices
        .extend(glow.indices.iter().map(|&idx| idx + g_base));
    let b_base = mesh.vertices.len() as u32;
    mesh.vertices.extend_from_slice(&bars.vertices);
    mesh.indices
        .extend(bars.indices.iter().map(|&idx| idx + b_base));
    scenes::add_circle_ring(
        mesh,
        center,
        radius,
        size * 0.002,
        Color32::from_white_alpha(190),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::paint::DrawCmd;

    fn extract_mesh_vertices(
        draw: &mut crate::engine::paint::DrawList,
    ) -> Vec<crate::engine::math::Vertex> {
        draw.finish();
        let mut verts = Vec::new();
        for cmd in &draw.cmds {
            if let DrawCmd::Mesh(mesh) = cmd {
                assert!(mesh.is_valid());
                assert!(mesh
                    .vertices
                    .iter()
                    .all(|v| v.pos.x.is_finite() && v.pos.y.is_finite()));
                verts.extend(mesh.vertices.clone());
            }
        }
        verts
    }

    #[test]
    fn repeated_kicks_punch_through_sustained_audio_at_all_capture_rates() {
        use ajazz_audio::{SpectrumAnalyzer, FFT_SIZE};
        for fps in [30, 60, 90] {
            let mut analyzer = SpectrumAnalyzer::new(48000, 0.5);
            let mut motion = Motion::default();
            let mut meters = ajazz_audio::spectrum::ClassicMeters::default();
            let mut restored = ClassicMotion::default();
            let mut restored_peaks = [0_f32; 4];
            let mut restored_valley = 0_f32;
            let mut hits = 0;
            let mut peak = 0_f32;
            let mut valley = 0_f32;
            for frame in 0..fps * 3 {
                let time = frame as f32 / fps as f32;
                let pcm: [f32; FFT_SIZE] = std::array::from_fn(|i| {
                    let t = time - (FFT_SIZE - i) as f32 / 48000.;
                    let kick = if t >= 1. {
                        (-22. * (t % 0.5)).exp()
                    } else {
                        0.
                    };
                    0.22 * (TAU * 440. * t).sin() + (0.09 + kick * 0.55) * (TAU * 88. * t).sin()
                });
                let dt = 1. / fps as f32;
                analyzer.update_with_meters(&pcm, dt, Some(&mut meters));
                restored.update(meters.dynamics, dt);
                if frame >= fps {
                    let beat = ((frame - fps) * 2 / fps) as usize;
                    restored_peaks[beat] = restored_peaks[beat].max(restored.kick);
                    if time % 0.5 > 0.4 {
                        restored_valley = restored_valley.max(restored.kick);
                    }
                }
                let audio = AudioVisualizerState {
                    dynamics: Some(analyzer.dynamics),
                    ..Default::default()
                };
                motion.update(&audio, 1. / fps as f32);
                if time >= 0.5 && analyzer.beat_detected {
                    hits += 1;
                }
                if time >= 1. {
                    peak = peak.max(motion.kick);
                    if time % 0.5 > 0.4 {
                        valley = valley.max(motion.kick);
                    }
                }
            }
            assert_eq!(hits, 4, "{fps} fps");
            for peak in restored_peaks {
                assert!(
                    peak - restored_valley > 0.55,
                    "Silk/Horizon/Warp at {fps} fps, peak {peak}, valley {restored_valley}"
                );
            }
            assert!(
                peak - valley > 0.55,
                "{fps} fps, peak {peak}, valley {valley}"
            );
        }
    }

    #[test]
    fn chaos2_uses_only_the_original_meter_pulse() {
        let mut meters = ajazz_audio::spectrum::ClassicMeters::default();
        meters.levels = [0.5; AUDIO_BANDS];
        meters.bass_jump = true;
        meters.bass = 0.4;
        let mut motion = ClassicMotion::default();
        motion.update_ball(&meters, 0.02);
        assert_eq!(motion.energy, 0.5);
        assert_eq!(motion.levels, meters.levels);
        assert_eq!(motion.phase, 0.02 * (0.26 + 0.5 * 1.8));
        assert_eq!(motion.kick, 0.4 * 0.72 + 0.28);
        meters.bass_jump = false;
        motion.update_ball(&meters, 0.02);
        assert!((motion.pulse - (-0.14_f32).exp()).abs() < 1e-6);
    }

    #[test]
    fn fullscreen_shortcuts_follow_picker_order_and_wrap() {
        let mut selected = crate::views::music_studio::MusicStudioState::default().graphic;
        assert_eq!(selected, Graphic::Chaos);
        for (key, (_, graphic)) in [
            LogicalKey::Char('1'),
            LogicalKey::Char('2'),
            LogicalKey::Char('3'),
            LogicalKey::Char('4'),
            LogicalKey::Char('5'),
        ]
        .into_iter()
        .zip(GRAPHICS)
        {
            assert_eq!(selected, graphic);
            assert_eq!(selected.shortcut(key), Some(graphic));
            selected = selected.shortcut(LogicalKey::Right).unwrap();
        }
        assert_eq!(selected, Graphic::Chaos);
        assert_eq!(selected.shortcut(LogicalKey::Left), Some(Graphic::Warp));
        assert_eq!(selected.shortcut(LogicalKey::Escape), None);
    }

    #[test]
    fn every_graphic_responds_to_sound_and_keyboard_colors() {
        for size in [vec2(1280., 720.), vec2(720., 1280.)] {
            let rect = Rect::from_min_size(Pos2::ZERO, size);
            let render = |graphic, volume, tint| {
                let mut audio = AudioVisualizerState::default();
                audio.frame.fill(tint);
                let scene = scenes::Scene {
                    rect,
                    colors: &keyboard_palette(&audio),
                    classic_colors: &raw_keyboard_palette(&audio),
                    phase: 1.4,
                    energy: volume,
                    kick: volume,
                    beat: volume,
                    guitar: volume,
                    vocal: volume,
                    guitar_phase: 1.1,
                    vocal_phase: 0.8,
                    layers: Reaction {
                        bass: volume,
                        mids: volume,
                        highs: volume,
                        kick: volume,
                        snap: volume,
                        sparkle: volume,
                        bands: [volume; AUDIO_BANDS],
                    },
                    mid_phase: 1.1,
                    high_phase: 0.9,
                    classic_phase: 1.4,
                    classic_energy: volume,
                    classic_kick: volume,
                    classic_hit: volume,
                    classic_levels: [volume; AUDIO_BANDS],
                };
                let mut draw = crate::engine::paint::DrawList::new();
                scene.paint(&mut draw, graphic);
                let verts = extract_mesh_vertices(&mut draw);
                assert!(!verts.is_empty());
                verts
            };
            for &(name, graphic) in &GRAPHICS {
                let loud = render(graphic, 1., Color::RED);
                let silent = render(graphic, 0., Color::RED);
                assert!(
                    loud.iter().zip(&silent).any(|(a, b)| a.pos != b.pos),
                    "{name} has no motion"
                );
                let blue = render(graphic, 1., Color::BLUE);
                assert!(
                    loud.iter()
                        .zip(&blue)
                        .any(|(a, b)| a.color.r > b.color.r && a.color.b < b.color.b),
                    "{name} ignored the keyboard color"
                );
            }
        }
    }

    #[test]
    fn chaos_and_restored_scenes_drive_distinct_geometry() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(1280., 720.));
        let render = |graphic, beat: f32, guitar: f32, vocal: f32, snap: f32, sparkle: f32| {
            let layers = Reaction {
                kick: beat,
                mids: guitar,
                snap,
                sparkle,
                bands: [guitar.max(sparkle); AUDIO_BANDS],
                ..Default::default()
            };
            let scene = scenes::Scene {
                rect,
                colors: &[Color::CYAN; ZONES],
                classic_colors: &[Color::CYAN; ZONES],
                kick: beat,
                beat,
                guitar,
                vocal,
                guitar_phase: 0.7,
                vocal_phase: 0.5,
                energy: 0.4,
                phase: 0.9,
                mid_phase: 0.7,
                high_phase: 0.4,
                layers,
                classic_phase: 0.9,
                classic_energy: 0.4,
                classic_kick: beat,
                classic_hit: beat,
                classic_levels: [beat; AUDIO_BANDS],
            };
            let mut draw = crate::engine::paint::DrawList::new();
            scene.paint(&mut draw, graphic);
            extract_mesh_vertices(&mut draw)
                .into_iter()
                .map(|v| v.pos)
                .collect::<Vec<_>>()
        };

        let baseline = render(Graphic::Chaos, 0., 0., 0., 0., 0.);
        let mut moved = vec![];
        for (beat, guitar, vocal, snap, sparkle) in [
            (1., 0., 0., 0., 0.),
            (0., 1., 0., 0., 0.),
            (0., 0., 1., 0., 0.),
            (0., 0., 0., 1., 0.),
            (0., 0., 0., 0., 1.),
        ] {
            let positions = render(Graphic::Chaos, beat, guitar, vocal, snap, sparkle);
            let changed: Vec<_> = positions
                .iter()
                .enumerate()
                .filter_map(|(i, p)| {
                    (baseline.get(i).is_none_or(|b| p.distance(*b) > 0.5)).then_some(i)
                })
                .collect();
            assert!(
                changed.len() > 24,
                "Chaos failed to move for layer ({})",
                changed.len()
            );
            assert!(!moved.contains(&changed), "Chaos reused geometry");
            moved.push(changed);
        }

        for &(name, graphic) in &GRAPHICS[1..] {
            let base = render(graphic, 0., 0., 0., 0., 0.);
            assert!(
                base == render(graphic, 0., 1., 1., 1., 1.),
                "{name} picked up Chaos motion"
            );
            let on_beat = render(graphic, 1., 0., 0., 0., 0.);
            let beat_moved = on_beat
                .iter()
                .enumerate()
                .filter(|(i, p)| base.get(*i).is_none_or(|b| p.distance(*b) > 0.5))
                .count();
            assert!(
                beat_moved > 24,
                "{name} did not move on beat ({beat_moved})"
            );
        }
    }

    #[test]
    fn sparse_keyboard_preserves_zone_colors_and_ignores_white_peaks() {
        let mut audio = AudioVisualizerState::default();
        audio.frame.fill(Color::new(2, 4, 8));
        let mut left = KEYS.iter().filter(|k| k.audio_band == 0);
        audio.frame[left.next().unwrap().hw_idx] = Color::WHITE;
        audio.frame[left.next().unwrap().hw_idx] = Color::RED;
        let right = KEYS.iter().find(|k| k.audio_band == ZONES - 1).unwrap();
        audio.frame[right.hw_idx] = Color::BLUE;
        let colors = keyboard_palette(&audio);
        assert_eq!(sample(&colors, 0.0), Color::RED);
        assert_eq!(sample(&colors, 0.3), Color::RED);
        assert_eq!(sample(&colors, 0.7), Color::BLUE);
        assert_eq!(sample(&colors, 1.0), Color::BLUE);
    }

    #[test]
    fn spectrum_interpolates_between_bands_and_includes_both_ends() {
        let mut levels = [0.0; AUDIO_BANDS];
        levels[0] = 1.0;
        levels[AUDIO_BANDS - 1] = 0.75;
        assert_eq!(level_at(&levels, 0.0), 1.0);
        assert_eq!(level_at(&levels, 0.5 / (AUDIO_BANDS - 1) as f32), 0.5);
        assert_eq!(level_at(&levels, 0.5), 0.0);
        assert_eq!(level_at(&levels, 1.0), 0.75);
    }

    #[test]
    fn full_volume_circle_fits_portrait_and_landscape_screens() {
        for size in [vec2(1920., 1080.), vec2(720., 1280.)] {
            let rect = Rect::from_min_size(Pos2::ZERO, size);
            let mut mesh = Mesh::new_premultiplied();
            paint_ball_mesh(
                &mut mesh,
                rect,
                &[Color::CYAN; ZONES],
                &[1.0; AUDIO_BANDS],
                1.0,
                0.126,
                0.081,
                1.0,
            );
            assert!(mesh.is_valid());
            assert!(mesh.vertices.iter().all(|v| rect.contains(v.pos)));
        }
    }
}
