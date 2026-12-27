//! Floating Apple Liquid Glass workspace chrome: collapsible sidebar, `sminGlass`-bridged toolbar pills, and transport dock.

use crate::engine::paint::SurfaceKind;
use crate::engine::math::{pos2, vec2, Align2, Color32, Pos2, Rect, Vec2};
use crate::engine::motion::Id;
use crate::engine::text::FontSpec;
use crate::engine::widgets::UiContext;
use crate::icons;
use crate::theme::{self, tr};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AppTab {
    #[default]
    Effects,
    Music,
    CustomCanvas,
    Keys,
    Hardware,
}

impl AppTab {
    pub const ALL: [Self; 5] = [
        Self::Effects,
        Self::Music,
        Self::CustomCanvas,
        Self::Keys,
        Self::Hardware,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Effects => "Lighting",
            Self::Music => "Audio",
            Self::CustomCanvas => "Paint",
            Self::Keys => "Keys",
            Self::Hardware => "Device",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playback {
    Previous,
    Toggle,
    Next,
}

pub struct WorkspacePanes {
    pub sidebar_open: bool,
    pub inspector_open: bool,
    pub inspector_only: bool,
    theme_toggle_pending: bool,
}

impl Default for WorkspacePanes {
    fn default() -> Self {
        Self {
            sidebar_open: true,
            inspector_open: true,
            inspector_only: false,
            theme_toggle_pending: false,
        }
    }
}

impl WorkspacePanes {
    pub fn take_theme_toggle(&mut self) -> bool {
        let v = self.theme_toggle_pending;
        self.theme_toggle_pending = false;
        v
    }

    /// Floating left Liquid Glass sidebar (`184pt <-> 64pt` spring transition + fading text + badge parity).
    /// Returns `(occupied_left_margin_with_gutter, tab_changed)`.
    pub fn sidebar(
        &mut self,
        ui: &mut UiContext,
        viewport: Vec2,
        tab: &mut AppTab,
        connected: bool,
        link_name: &str,
        battery: Option<u8>,
    ) -> (f32, bool) {
        let target_w = if self.sidebar_open { 184.0 } else { 64.0 };
        let cur_w = ui
            .motion
            .smooth(Id::new("shell_sidebar_w"), target_w)
            .clamp(64.0, 184.0);
        let inset = 10.0;
        let sheet = Rect::from_min_size(
            pos2(inset, inset),
            vec2(cur_w, (viewport.y - inset * 2.0).max(200.0)),
        );
        ui.sheet(sheet, 18.0);

        let text_alpha = ((cur_w - 86.0) / 56.0).clamp(0.0, 1.0);
        let badge_r = Rect::from_min_size(
            pos2(sheet.min.x + 14.0, sheet.min.y + 14.0),
            vec2(28.0, 28.0),
        );
        ui.badge_image(badge_r, Color32::WHITE);

        if text_alpha > 0.04 {
            ui.draw.text(
                pos2(badge_r.max.x + 10.0, badge_r.center().y),
                Align2::LEFT_CENTER,
                "AK820 Max",
                FontSpec::section(15.5),
                ui.palette.text_primary.gamma_multiply(text_alpha),
            );
        }

        let mut tab_changed = false;
        let row_h = 36.0;
        let mut y = sheet.min.y + 58.0;

        for candidate in AppTab::ALL {
            let active = *tab == candidate;
            let row = Rect::from_min_size(
                pos2(sheet.min.x + 10.0, y),
                vec2((sheet.width() - 20.0).max(40.0), row_h),
            );
            if ui
                .selection_row(Id::new(("nav_tab", candidate)), row, active)
                .clicked
                && *tab != candidate
            {
                *tab = candidate;
                tab_changed = true;
            }
            if !self.sidebar_open {
                ui.request_tooltip(row, tr(candidate.label()));
            }

            let icon_col = if active {
                ui.palette.text_on_accent
            } else {
                ui.palette.text_secondary
            };
            let icon_r =
                Rect::from_center_size(pos2(row.min.x + 22.0, row.center().y), vec2(18.0, 18.0));
            match candidate {
                AppTab::Effects => icons::lighting(&mut ui.draw, icon_r, icon_col),
                AppTab::Music => icons::audio_wave(&mut ui.draw, icon_r, icon_col),
                AppTab::CustomCanvas => icons::paint_brush(&mut ui.draw, icon_r, icon_col),
                AppTab::Keys => icons::keys_grid(&mut ui.draw, icon_r, icon_col),
                AppTab::Hardware => icons::device_sliders(&mut ui.draw, icon_r, icon_col),
            }

            if text_alpha > 0.04 {
                let txt_col = if active {
                    ui.palette.text_on_accent.gamma_multiply(text_alpha)
                } else {
                    ui.palette.text_primary.gamma_multiply(text_alpha)
                };
                ui.draw.text(
                    pos2(icon_r.max.x + 10.0, row.center().y),
                    Align2::LEFT_CENTER,
                    tr(candidate.label()),
                    if active { FontSpec::section(13.5) } else { FontSpec::label(13.5) },
                    txt_col,
                );
            }

            y += row_h + 6.0;
        }

        // Bottom hardware connection footer inside floating sidebar
        let footer_y = sheet.max.y - 24.0;
        let dot_col = if connected {
            theme::success_ink(ui.palette.dark)
        } else {
            ui.palette.text_muted
        };
        ui.draw
            .circle_filled(pos2(sheet.min.x + 22.0, footer_y), 4.0, dot_col);
        if text_alpha > 0.04 {
            let status_txt = match battery {
                Some(b) if connected => format!("{} · {b}%", tr(link_name)),
                _ => tr(link_name).to_string(),
            };
            ui.draw.text(
                pos2(sheet.min.x + 34.0, footer_y),
                Align2::LEFT_CENTER,
                status_txt,
                FontSpec::caption(12.0),
                ui.palette.text_secondary.gamma_multiply(text_alpha),
            );
        }

        (sheet.max.x + 10.0, tab_changed)
    }

    /// Animated floating right inspector sheet rect (`298pt` open <-> `0pt` hidden) on desktop width.
    pub fn inspector_sheet(
        &self,
        ui: &mut UiContext,
        viewport: Vec2,
        stacked: bool,
    ) -> Option<Rect> {
        if stacked {
            return None;
        }
        let target_w = if self.inspector_open { 296.0 } else { 0.0 };
        let w = ui.motion.smooth(Id::new("shell_insp_w"), target_w);
        if w < 12.0 {
            return None;
        }
        let inset = 10.0;
        let r = Rect::from_min_size(
            pos2(viewport.x - inset - w, inset),
            vec2(w, (viewport.y - inset * 2.0).max(200.0)),
        );
        ui.sheet(r, 18.0);
        Some(r)
    }

    /// Top floating toolbar pill cluster spanning `center_rect`'s header row:
    /// left `[Sidebar | Tab]` and `sminGlass`-bridged right `[Sun/Moon | Inspector]`.
    pub fn toolbar(
        &mut self,
        ui: &mut UiContext,
        top_bar: Rect,
        tab: AppTab,
        stacked: bool,
        dark: bool,
    ) {
        let btn_h = 34.0;
        let cy = top_bar.center().y;

        // Left floating sidebar button + active tab stadium badge (render glass BEFORE icons/text!)
        let sb_btn = Rect::from_min_size(pos2(top_bar.min.x, cy - btn_h * 0.5), vec2(36.0, btn_h));
        let lbl = tr(tab.label());
        let sb_r = ui.interact(Id::new("tb_sidebar"), sb_btn, true);
        if sb_r.hovered {
            ui.cursor_hint = winit::window::CursorIcon::Pointer;
        }
        if sb_r.clicked {
            self.sidebar_open = !self.sidebar_open;
        }
        ui.request_tooltip(sb_btn, tr("Toggle sidebar"));

        ui.glass_surface(sb_btn, 10., SurfaceKind::Button, if sb_r.hovered {0.8} else {0.}, None);
        let icon_s = 18.0;
        icons::sidebar_toggle(
            &mut ui.draw,
            Rect::from_center_size(sb_btn.center(), vec2(icon_s, icon_s)),
            ui.palette.text_primary,
            !self.sidebar_open,
        );
        if sb_r.focus_visible {
            ui.draw_focus_ring(sb_btn, 10.);
        }
        ui.draw.text(
            pos2(sb_btn.max.x + 14., cy),
            Align2::LEFT_CENTER,
            lbl,
            FontSpec::label(13.5),
            ui.palette.text_primary,
        );

        let insp_r = Rect::from_min_size(
            pos2(top_bar.max.x - 36.0, cy - btn_h * 0.5),
            vec2(36.0, btn_h),
        );
        let theme_r = Rect::from_min_size(
            pos2(insp_r.min.x - 42.0, cy - btn_h * 0.5),
            vec2(36.0, btn_h),
        );
        let dark_t = ui
            .motion
            .snappy(Id::new("tb_theme_morph"), if dark { 1.0 } else { 0.0 });

        let th_resp = ui.interact(Id::new("tb_theme"), theme_r, true);
        let in_resp = ui.interact(Id::new("tb_inspector"), insp_r, true);
        if th_resp.hovered || in_resp.hovered {
            ui.cursor_hint = winit::window::CursorIcon::Pointer;
        }
        if th_resp.clicked {
            self.theme_toggle_pending = true;
        }
        ui.request_tooltip(theme_r, tr("Toggle appearance"));

        let insp_active = if stacked {
            self.inspector_only
        } else {
            self.inspector_open
        };
        if in_resp.clicked {
            if stacked {
                self.inspector_only = !self.inspector_only;
            } else {
                self.inspector_open = !self.inspector_open;
            }
        }
        ui.request_tooltip(insp_r, tr("Toggle inspector"));

        ui.glass_surface(theme_r, 10., SurfaceKind::Button, if th_resp.hovered {0.8} else {0.}, None);
        ui.glass_surface(insp_r, 10., if insp_active {SurfaceKind::Selection} else {SurfaceKind::Button},
            if in_resp.hovered {0.8} else if insp_active {0.3} else {0.}, None);
        icons::appearance_sun_moon(
            &mut ui.draw,
            Rect::from_center_size(theme_r.center(), vec2(icon_s, icon_s)),
            ui.palette.text_primary,
            dark_t,
        );
        icons::inspector_toggle(
            &mut ui.draw,
            Rect::from_center_size(insp_r.center(), vec2(icon_s, icon_s)),
            if insp_active {
                ui.palette.text_on_accent
            } else {
                ui.palette.text_primary
            },
            insp_active,
        );
        if th_resp.focus_visible {
            ui.draw_focus_ring(theme_r, 10.);
        }
        if in_resp.focus_visible {
            ui.draw_focus_ring(insp_r, 10.);
        }
    }
}

/// Centered floating Apple Liquid Glass transport dock (`Prev | Play/Pause | Next`).
pub fn playback(
    ui: &mut UiContext,
    center: Pos2,
    paused: bool,
    can_pause: bool,
) -> Option<Playback> {
    let w = if can_pause { 118.0 } else { 84.0 };
    let h = 36.0;
    let dock = Rect::from_center_size(center, vec2(w, h));

    let prev_r = Rect::from_min_size(pos2(dock.min.x + 6.0, dock.min.y + 3.0), vec2(30.0, 30.0));
    let next_r = Rect::from_min_size(pos2(dock.max.x - 36.0, dock.min.y + 3.0), vec2(30.0, 30.0));

    let mut action = None;
    if ui
        .icon_pill_button(
            Id::new("pb_prev"),
            prev_r,
            false,
            None,
            icons::transport_prev,
        )
        .clicked
    {
        action = Some(Playback::Previous);
    }

    if can_pause {
        let mid_r = Rect::from_center_size(dock.center(), vec2(32.0, 30.0));
        if ui
            .icon_pill_button(Id::new("pb_toggle"), mid_r, !paused, None, |d, r, c| {
                icons::transport_play_pause(d, r, c, paused)
            })
            .clicked
        {
            action = Some(Playback::Toggle);
        }
    }

    if ui
        .icon_pill_button(
            Id::new("pb_next"),
            next_r,
            false,
            None,
            icons::transport_next,
        )
        .clicked
    {
        action = Some(Playback::Next);
    }

    action
}
