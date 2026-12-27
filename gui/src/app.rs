//! Main AK820 Max Studio application wiring hardware IPC, audio worker, preferences, and Liquid Glass workspace.

use std::time::{Duration, Instant};

use ajazz_rgb::color::Color;
use ajazz_rgb::effects::{EffectMode, FrameRenderer};
use ajazz_rgb::layout::{find_key_by_name, KeyDef, TOTAL_LEDS};
use winit::window::Window;

use crate::audio_worker::{AudioVisualizerState, AudioVisualizerWorker};
use crate::engine::backdrop::BackdropState;
use crate::engine::input::LogicalKey;
use crate::engine::math::{pos2, vec2, Align2, Rect};
use crate::engine::motion::Id;
use crate::engine::runner::{FrameCtx, GlassApp};
use crate::engine::text::FontSpec;
use crate::engine::widgets::UiPalette;
use crate::icons;
use crate::ipc::{ConnectionMode, HardwareCoordinator};
use crate::preferences::Preferences;
use crate::theme::{self, tr};
use crate::views::board::Editor;
use crate::views::device_status;
use crate::views::effects_studio::{effect_name, render_effects_studio, EffectsState};
use crate::views::keyboard_canvas::{self, KeyboardCanvasState};
use crate::views::music_studio::{self, render_music_studio, MusicStudioState};
use crate::views::party::PartyView;
use crate::views::shell::{self, AppTab, Playback, WorkspacePanes};

struct PausedPreview {
    mode: EffectMode,
    clock: f32,
    frame: [Color; TOTAL_LEDS],
}

pub struct Ak820App {
    pub coordinator: HardwareCoordinator,
    pub audio_worker: AudioVisualizerWorker,
    pub preferences: Preferences,
    pub panes: WorkspacePanes,
    pub current_tab: AppTab,
    pub effects_state: EffectsState,
    pub music_state: MusicStudioState,
    pub canvas_state: KeyboardCanvasState,
    pub board: Editor,
    party: Option<PartyView>,
    sleep_seconds: u16,
    status_message: Option<(String, bool)>,
    paused: Option<PausedPreview>,
    start_instant: Instant,
    last_status_poll: Instant,
    last_dt: f32,
    last_tick: Instant,
    tray_quit: bool,
    start_minimized: bool,
}

impl Ak820App {
    pub fn new(initial_tab: Option<AppTab>, start_minimized: bool) -> Self {
        let now = Instant::now();
        Self {
            coordinator: HardwareCoordinator::new(),
            audio_worker: AudioVisualizerWorker::new(),
            preferences: Preferences::load(),
            panes: WorkspacePanes::default(),
            current_tab: initial_tab.unwrap_or(AppTab::Effects),
            effects_state: EffectsState::default(),
            music_state: MusicStudioState::default(),
            canvas_state: KeyboardCanvasState::default(),
            board: Editor::default(),
            party: None,
            sleep_seconds: 300,
            status_message: None,
            paused: None,
            start_instant: now,
            last_status_poll: now,
            last_dt: 1.0 / 60.0,
            last_tick: now,
            tray_quit: false,
            start_minimized,
        }
    }

    fn enter_party(&mut self, time_secs: f64) {
        self.party = Some(PartyView::enter(
            time_secs,
            self.audio_worker.visual_input(),
            self.music_state.sensitivity,
            self.music_state.noise_gate,
        ));
    }

    fn inspector_content(
        &mut self,
        ui: &mut crate::engine::widgets::UiContext,
        inner: Rect,
        audio: &AudioVisualizerState,
        window: &Window,
        backdrop: BackdropState,
    ) {
        let tab = self.current_tab;
        if tab == AppTab::Effects {
            render_effects_studio(ui, inner, &mut self.effects_state, &mut self.coordinator);
            return;
        }

        let scroll_id = Id::new(("insp_scroll", tab));
        let prev_h_id = Id::new(("insp_content_h", tab));
        let est_h = ui
            .motion
            .smooth(prev_h_id, inner.height())
            .max(inner.height());
        let off = ui.begin_scroll_area(scroll_id, inner, est_h);
        let origin = pos2(inner.min.x, inner.min.y - off);
        let used = match tab {
            AppTab::Music => {
                let (h, enter) = render_music_studio(
                    ui,
                    origin,
                    inner.width() - 10.0,
                    &mut self.music_state,
                    &mut self.coordinator,
                    &mut self.audio_worker,
                    audio,
                );
                if enter {
                    self.enter_party(ui.time_secs);
                }
                h
            }
            AppTab::CustomCanvas => keyboard_canvas::paint_controls(
                ui,
                origin,
                inner.width() - 10.0,
                &mut self.canvas_state,
                &mut self.coordinator,
                &mut self.status_message,
            ),
            AppTab::Keys => {
                self.board
                    .controls(ui, origin, inner.width() - 10.0, &self.coordinator)
            }
            AppTab::Hardware => {
                let mut h = device_status::controls(
                    ui,
                    origin,
                    inner.width() - 10.0,
                    &mut self.coordinator,
                    &mut self.sleep_seconds,
                    &mut self.status_message,
                );
                h += self.preferences.controls(
                    ui,
                    pos2(origin.x, origin.y + h),
                    inner.width() - 10.0,
                    window,
                    backdrop,
                );
                h
            }
            AppTab::Effects => unreachable!(),
        };
        ui.motion.snap(prev_h_id, used + 12.0);
        ui.end_scroll_area(scroll_id, inner);
    }

    fn render_workspace(&mut self, ctx: &mut FrameCtx<'_>, audio: &AudioVisualizerState) {
        let ui = &mut *ctx.ui;
        let vp = ctx.viewport;
        let stacked = vp.x < 820.0;

        let link_str = self
            .coordinator
            .device_info
            .as_ref()
            .map(|d| d.connection_mode.as_str())
            .unwrap_or_else(|| {
                if self.coordinator.mode != ConnectionMode::Disconnected {
                    "Connected"
                } else {
                    "Disconnected"
                }
            });
        let batt = self
            .coordinator
            .status
            .as_ref()
            .and_then(|s| s.battery_percentage);
        let connected = self.coordinator.mode != ConnectionMode::Disconnected;

        // 1) Floating Left Sidebar Sheet (or slim icon strip)
        let (left_edge, sb_changed) =
            self.panes
                .sidebar(ui, vp, &mut self.current_tab, connected, link_str, batt);
        if sb_changed {
            self.board.stop_recording();
        }

        // 2) Right Inspector Width reservation (rendered AFTER center stage so right edge glass refracts desk LED aura!)
        let right_reserve = if stacked {
            10.0
        } else {
            let w = ui.motion.smooth(
                Id::new("shell_insp_w"),
                if self.panes.inspector_open {
                    296.0
                } else {
                    0.0
                },
            );
            if w > 12.0 {
                w + 20.0
            } else {
                10.0
            }
        };

        let stage_x0 = left_edge;
        let stage_x1 = (vp.x - right_reserve).max(stage_x0 + 240.0);
        let stage_rect = Rect::from_min_max(pos2(stage_x0, 10.0), pos2(stage_x1, vp.y - 10.0));

        // 3) Top Floating Toolbar Pills (`[Sidebar | Tab]` ... `[Sun/Moon | Inspector]`)
        let top_bar = Rect::from_min_size(stage_rect.min, vec2(stage_rect.width(), 38.0));
        self.panes
            .toolbar(ui, top_bar, self.current_tab, stacked, ctx.dark);
        if self.panes.take_theme_toggle() {
            self.preferences
                .toggle_appearance(ctx.backdrop.prefers_dark);
        }

        // 4) Center Workspace Scroll Area (gliding gently beneath top floating toolbar!)
        let center_view =
            Rect::from_min_max(pos2(stage_rect.min.x, top_bar.max.y + 8.0), stage_rect.max);
        let margin_x = if stacked { 10.0 } else { 22.0 };
        let inner_w = (center_view.width() - margin_x * 2.0).max(200.0);

        let est_key = Id::new(("stage_h", self.current_tab, stacked));
        let est_h = ui
            .motion
            .smooth(est_key, center_view.height())
            .max(center_view.height());
        let off = ui.begin_scroll_area(
            Id::new(("stage_scroll", self.current_tab)),
            center_view,
            est_h,
        );

        let mut cy = center_view.min.y - off;
        let sx = center_view.min.x + margin_x;

        if !stacked || !self.panes.inspector_only {
            if self.current_tab == AppTab::Keys {
                cy += self
                    .board
                    .stage(ui, pos2(sx, cy), inner_w, &mut self.canvas_state);
            } else {
                cy += self.preview_stage(
                    ui,
                    pos2(sx, cy),
                    inner_w,
                    center_view.height(),
                    stacked,
                    audio,
                );
            }
        }

        if stacked && (self.panes.inspector_only || inner_w > 220.0) {
            cy += 12.0;
            let card_h = if self.current_tab == AppTab::Effects {
                480.0
            } else {
                420.0
            };
            let card_r = Rect::from_min_size(pos2(sx, cy), vec2(inner_w, card_h));
            ui.card(card_r, 18.0);
            self.inspector_content(ui, card_r.shrink(14.0), audio, ctx.window, ctx.backdrop);
            cy += card_h + 12.0;
        }

        ui.motion
            .snap(est_key, cy - (center_view.min.y - off) + 16.0);
        ui.end_scroll_area(Id::new(("stage_scroll", self.current_tab)), center_view);

        // 5) Floating Right Inspector Sheet drawn OVER edge LED radiance & stage glow!
        if let Some(insp_rect) = self.panes.inspector_sheet(ui, vp, stacked) {
            self.inspector_content(
                ui,
                insp_rect.shrink2(vec2(14.0, 14.0)),
                audio,
                ctx.window,
                ctx.backdrop,
            );
        }
    }

    fn preview_stage(
        &mut self,
        ui: &mut crate::engine::widgets::UiContext,
        origin: crate::engine::math::Pos2,
        width: f32,
        avail_h: f32,
        stacked: bool,
        audio: &AudioVisualizerState,
    ) -> f32 {
        let s = &self.effects_state.current_settings;
        let paint = self.current_tab == AppTab::CustomCanvas;
        let music = self.current_tab == AppTab::Music;
        let device = self.current_tab == AppTab::Hardware;
        let mode = s.mode;
        if self.paused.as_ref().is_some_and(|p| p.mode != mode) {
            self.paused = None;
        }

        let (heading, description) = match self.current_tab {
            AppTab::Effects => (
                effect_name(s.mode),
                if self.paused.is_some() {
                    "Preview paused"
                } else if s.mode.is_typing_reactive() {
                    "Press any key to preview"
                } else {
                    "Lighting preview"
                },
            ),
            AppTab::Music => (
                music_studio::style_name(self.music_state.style),
                if audio.is_active {
                    self.music_state.audio_source.name()
                } else {
                    "Start the visualizer to see the spectrum"
                },
            ),
            AppTab::CustomCanvas => ("Key selection", "Click keys or drag to select a group"),
            AppTab::Hardware => ("AJAZZ AK820 Max", "75% mechanical keyboard"),
            AppTab::Keys => unreachable!(),
        };

        let bottom_extra = if music {
            160.0
        } else if device {
            150.0
        } else if paint {
            82.0
        } else {
            76.0
        };
        let max_kb_w =
            width.min(((avail_h - bottom_extra - 90.0) * (568.0 / 240.0)).clamp(380.0, 960.0));
        let kb_h = max_kb_w * (240.0 / 568.0);
        let pad_top = if stacked {
            4.0
        } else {
            ((avail_h - kb_h - bottom_extra - 70.0) * 0.36).max(6.0)
        };
        let mut y = origin.y + pad_top;
        let kb_x0 = origin.x + ((width - max_kb_w) * 0.5).max(0.0);

        ui.draw.text(
            pos2(kb_x0, y + 16.0),
            Align2::LEFT_CENTER,
            tr(heading),
            FontSpec::hero(19.0),
            ui.palette.text_primary,
        );
        ui.draw.text(
            pos2(kb_x0, y + 37.0),
            Align2::LEFT_CENTER,
            tr(description),
            FontSpec::caption(12.5),
            ui.palette.text_secondary,
        );
        y += 52.0 + if stacked { 10.0 } else { 18.0 };

        let clock = self.start_instant.elapsed().as_secs_f32();
        let frame = if (music || device) && audio.is_active {
            audio.frame
        } else if music || device || paint {
            [Color::BLACK; TOTAL_LEDS]
        } else if let Some(pause) = &self.paused {
            pause.frame
        } else if s.mode.to_typing_mode().is_some() {
            FrameRenderer::render(s.mode, clock, s.custom_color, s.brightness as f32 / 5.0)
        } else {
            self.effects_state.preview.frame(
                s,
                if s.mode.needs_factory_stream() {
                    ajazz_rgb::factory::stream_clock()
                } else {
                    clock
                },
            )
        };

        let kb_slot = Rect::from_min_size(pos2(kb_x0, y), vec2(max_kb_w, kb_h));
        keyboard_canvas::render_keyboard(ui, &mut self.canvas_state, kb_slot, &frame, paint);
        y += kb_h + if stacked { 10.0 } else { 20.0 };

        if paint {
            y += keyboard_canvas::selection(ui, pos2(kb_x0, y), max_kb_w, &mut self.canvas_state);
        } else if music {
            y += music_studio::spectrum(ui, pos2(kb_x0, y), max_kb_w, audio, &self.music_state);
        } else if device {
            y += device_status::details(ui, pos2(kb_x0, y), max_kb_w, &self.coordinator);
        } else {
            let can_pause = !matches!(s.mode, EffectMode::Off | EffectMode::Static);
            match shell::playback(
                ui,
                pos2(kb_x0 + max_kb_w * 0.5, y + 18.0),
                self.paused.is_some(),
                can_pause,
            ) {
                Some(Playback::Previous) => self.effects_state.cycle(-1, &self.coordinator),
                Some(Playback::Next) => self.effects_state.cycle(1, &self.coordinator),
                Some(Playback::Toggle) => {
                    if let Some(pause) = self.paused.take() {
                        self.start_instant = Instant::now() - Duration::from_secs_f32(pause.clock);
                    } else {
                        self.paused = Some(PausedPreview { mode, clock, frame });
                    }
                }
                None => {}
            }
            y += 40.0;
        }
        y - origin.y
    }
}

impl GlassApp for Ak820App {
    fn title(&self) -> &str {
        "Ajazz AK820 Max RGB Studio"
    }

    fn init(&mut self, window: &Window) {
        self.preferences.init_tray(window);
        if self.start_minimized {
            let _ = self.preferences.handle_close(window);
        }
    }

    fn dark_mode(&self, system_dark: bool) -> bool {
        self.preferences.resolve_dark(system_dark)
    }

    fn solid_mode(&self, backdrop: BackdropState) -> bool {
        self.preferences.effective_solid(backdrop)
    }

    fn reduce_motion(&self, backdrop: BackdropState) -> bool {
        self.preferences
            .effective_reduce_motion(backdrop.reduce_motion)
    }

    fn fullscreen(&self) -> bool {
        self.party.is_some()
    }

    fn continuous_repaint(&self) -> bool {
        self.party.is_some()
            || self.audio_worker.is_active()
            || (self.current_tab == AppTab::Effects
                && self.paused.is_none()
                && !matches!(
                    self.effects_state.current_settings.mode,
                    EffectMode::Off | EffectMode::Static
                ))
    }

    fn palette(&self, dark: bool, solid: bool, reduce_motion: bool) -> UiPalette {
        theme::build_palette(dark, solid, reduce_motion)
    }

    fn clear_color(&self, dark: bool, solid: bool, fullscreen: bool) -> [f32; 4] {
        if fullscreen {
            [0.012, 0.016, 0.04, 1.0]
        } else if solid {
            if dark {
                [0.063, 0.071, 0.090, 1.0]
            } else {
                [0.925, 0.937, 0.957, 1.0]
            }
        } else {
            // Let the host compositor supply the light behind the client.
            // the real user desktop & underlying windows in real time (zero mocked gradient!)
            [0.0, 0.0, 0.0, 0.0]
        }
    }

    fn window_icon_rgba(&self) -> Option<(Vec<u8>, u32, u32)> {
        icons::window_app_icon_rgba()
    }

    fn poll_tray_commands(&mut self, window: &Window) {
        if self.preferences.poll_tray_quit(window) {
            self.tray_quit = true;
        }
    }

    fn should_exit(&self) -> bool {
        self.tray_quit
    }

    fn on_close_requested(&mut self, window: &Window) -> bool {
        if self.tray_quit {
            return true;
        }
        self.preferences.handle_close(window)
    }

    fn update(&mut self, ctx: &mut FrameCtx<'_>) {
        if self.tray_quit {
            return;
        }
        let now = Instant::now();
        self.last_dt = (now - self.last_tick).as_secs_f32().clamp(0.001, 0.05);
        self.last_tick = now;

        self.coordinator.sync();
        let audio = self.audio_worker.state();

        if let Some(party) = &mut self.party {
            if party.show(
                ctx.ui,
                self.last_dt,
                audio,
                &self.coordinator,
                &mut self.music_state.graphic,
                self.music_state.sensitivity,
                self.music_state.noise_gate,
            ) {
                self.party = None;
            }
            return;
        }

        if !self.audio_worker.is_active() && self.last_status_poll.elapsed().as_secs() >= 5 {
            self.last_status_poll = now;
            self.coordinator.refresh();
        }

        if self.current_tab == AppTab::Effects
            && self.paused.is_none()
            && ctx.ui.focused_id.is_none()
        {
            let mode = self.effects_state.current_settings.mode;
            if mode.is_typing_reactive() {
                for (name, pressed) in &ctx.ui.input.physical_events {
                    if !*pressed {
                        continue;
                    }
                    let Some(k) = preview_key(name) else {
                        continue;
                    };
                    if mode.to_typing_mode().is_some() {
                        FrameRenderer::on_preview_key_press(
                            k.hw_idx,
                            k.row,
                            k.col,
                            k.rect.center_x(),
                            k.rect.center_y(),
                        );
                    } else {
                        self.effects_state.preview.press(
                            mode,
                            k,
                            self.start_instant.elapsed().as_secs_f32(),
                        );
                    }
                }
            }
        }

        if self.current_tab == AppTab::Keys {
            self.board.poll(&self.coordinator, &mut self.sleep_seconds);
        }
        self.effects_state.poll_apply();

        self.render_workspace(ctx, &audio);

        if self.current_tab == AppTab::Music
            && self.party.is_none()
            && ctx.ui.input.key_pressed(LogicalKey::F11)
            && self.audio_worker.state().is_active
        {
            self.enter_party(ctx.time_secs);
        }
    }
}

pub fn preview_key(name: &str) -> Option<&'static KeyDef> {
    find_key_by_name(name)
}

impl Ak820App {
    /// Drive workspace rendering directly inside an offscreen test or benchmark harness.
    pub fn update_headless(
        &mut self,
        ui: &mut crate::engine::widgets::UiContext,
        window: &Window,
        backdrop: BackdropState,
        dark: bool,
    ) {
        let viewport = ui.viewport;
        let time_secs = ui.time_secs;
        let solid = ui.palette.solid;
        let reduce_motion = ui.palette.reduce_motion;
        let mut fctx = FrameCtx {
            ui,
            window,
            backdrop,
            scale: 1.0,
            viewport,
            time_secs,
            dark,
            solid,
            reduce_motion,
            fullscreen: false,
        };
        self.update(&mut fctx);
    }
}

#[cfg(test)]
mod tests {
    use super::preview_key;

    #[test]
    fn reactive_preview_resolves_number_row_navigation_and_punctuation() {
        for name in [
            "1", "0", "left", "esc", "pgdn", "lbracket", "equal", "slash", "space", "w",
        ] {
            assert_eq!(preview_key(name).unwrap().name, name);
        }
        assert!(preview_key("insert").is_none());
    }
}
