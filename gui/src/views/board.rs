//! Onboard 4-layer keymap editor, macro recorder, zoomable timeline, profiles, and automatic backups.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Instant;

use ajazz_hid::board::*;
use ajazz_rgb::{find_key_by_name, Color, KEYS, TOTAL_LEDS};

use crate::engine::math::{pos2, vec2, Align2, Pos2, Rect};
use crate::engine::motion::Id;
use crate::engine::text::FontSpec;
use crate::engine::widgets::{taffy_row, TaffyItem, UiContext};
use crate::ipc::HardwareCoordinator;
use crate::theme::{self, tr};

use super::keyboard_canvas::{draw_keyboard, Assignments, KeyboardCanvasState};

#[derive(Default)]
pub struct Editor {
    original: Option<Board>,
    draft: Board,
    drawing: KeyboardCanvasState,
    pending: Option<Receiver<Result<Board, String>>>,
    page: usize,
    layer: usize,
    slot: usize,
    category: usize,
    target: u8,
    extra: u8,
    mods: u8,
    action: u32,
    sequence: usize,
    repeat: u8,
    count: u8,
    event: usize,
    zoom: f32,
    playing: Option<Instant>,
    recording: Option<Instant>,
    held: Vec<u8>,
    folder: String,
    profile: String,
    path: String,
    confirm: Option<String>,
    review: bool,
    requested: bool,
    notice: Option<(String, bool)>,
    backups_open: bool,
    timeline_scroll_x: f32,
}

fn slot_name(i: usize) -> String {
    if i == KNOB {
        tr("Knob press").into()
    } else {
        KEYS.iter()
            .find(|k| k.hw_idx == i)
            .map_or_else(|| format!("Slot {i}"), |k| k.label.into())
    }
}

fn usage_name(c: u8) -> String {
    match c {
        0 => tr("None").into(),
        0xe0 => "Ctrl".into(),
        0xe1 => "Shift".into(),
        0xe2 => "Alt".into(),
        0xe3 => "Win".into(),
        0xe4 => "R Ctrl".into(),
        0xe5 => "R Shift".into(),
        0xe6 => "R Alt".into(),
        0xe7 => "R Win".into(),
        c => KEYS
            .iter()
            .find(|k| k.hid_code == c)
            .map_or_else(|| format!("Key {c:#04x}"), |k| k.label.into()),
    }
}

fn describe(value: u32, board: &Board) -> String {
    match value as u8 {
        0 => {
            let b = value.to_le_bytes();
            let mut parts: Vec<String> = [
                "Ctrl", "Shift", "Alt", "Win", "R Ctrl", "R Shift", "R Alt", "R Win",
            ]
            .into_iter()
            .enumerate()
            .filter(|(i, _)| b[1] & (1 << i) != 0)
            .map(|(_, s)| s.into())
            .collect();
            for &code in &b[2..4] {
                if code != 0 {
                    parts.push(usage_name(code));
                }
            }
            if parts.is_empty() {
                tr("Disabled").into()
            } else {
                parts.join(" + ")
            }
        }
        1 => MOUSE
            .iter()
            .find(|m| m.1 == value)
            .map_or("Mouse".into(), |m| tr(m.0).into()),
        2 => MEDIA
            .iter()
            .find(|m| m.1 == value)
            .map_or("Media".into(), |m| tr(m.0).into()),
        3 => {
            let idx = (value >> 24) as usize;
            board
                .macros
                .get(idx)
                .map_or_else(|| format!("Macro {}", idx + 1), |m| m.name.clone())
        }
        7..=13 => COMMANDS
            .iter()
            .find(|c| c.1 == value)
            .map_or_else(|| format!("Cmd {value:#x}"), |c| tr(c.0).into()),
        _ => format!("{value:#x}"),
    }
}

fn key_choices(allow_none: bool) -> Vec<(String, u8)> {
    let mut out = Vec::new();
    if allow_none {
        out.push((tr("None").to_string(), 0));
    }
    for k in KEYS {
        if !out.iter().any(|(_, c)| *c == k.hid_code) {
            out.push((k.label.to_string(), k.hid_code));
        }
    }
    for c in 0xe0..=0xe7 {
        out.push((usage_name(c), c));
    }
    out
}

fn base() -> Result<PathBuf, String> {
    let p = ajazz_rgb::storage::PersistentConfig::config_path()
        .ok_or("Missing settings folder")?
        .with_file_name("profiles");
    fs::create_dir_all(&p).map_err(|e| e.to_string())?;
    Ok(p)
}

fn save_new<T: serde::Serialize>(p: &Path, value: &T) -> Result<(), String> {
    use std::io::Write;
    let data = serde_json::to_vec_pretty(value).map_err(|e| e.to_string())?;
    let mut f = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(p)
        .map_err(|e| e.to_string())?;
    f.write_all(&data)
        .and_then(|_| f.sync_all())
        .map_err(|e| e.to_string())
}

fn load<T: serde::de::DeserializeOwned>(p: &Path) -> Result<T, String> {
    let len = fs::metadata(p).map_err(|e| e.to_string())?.len();
    if len > 1_000_000 {
        return Err("File exceeds 1 MB".into());
    }
    serde_json::from_slice(&fs::read(p).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}

fn profile_path(name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty()
        || name.len() > 100
        || !name
            .chars()
            .all(|c| c.is_alphanumeric() || " _-".contains(c))
    {
        return Err("Enter a name using letters, numbers, spaces, dashes or underscores.".into());
    }
    Ok(base()?.join(format!("{name}.json")))
}

impl Editor {
    fn result(&mut self, r: Result<&str, String>) {
        self.notice = Some(match r {
            Ok(s) => (s.to_owned(), true),
            Err(e) => (e, false),
        });
    }

    fn request(&mut self, hw: &HardwareCoordinator, req: BoardRequest) {
        self.requested = true;
        self.review = false;
        self.pending = Some(hw.board(req));
        self.notice = None;
    }

    pub fn poll(&mut self, hw: &HardwareCoordinator, seconds: &mut u16) {
        if !self.requested {
            self.target = 4;
            self.repeat = 1;
            self.count = 1;
            self.zoom = 1.0;
            self.profile = "My keyboard".into();
            self.path = base()
                .unwrap_or_default()
                .join("export.json")
                .display()
                .to_string();
            self.request(hw, BoardRequest::Read);
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(Ok(board)) => {
                    *seconds = board.sleep_secs;
                    self.original = Some(board.clone());
                    self.draft = board;
                    self.sequence = 0;
                    self.result(Ok("Keyboard data verified."));
                }
                Ok(Err(e)) => self.result(Err(e)),
                Err(TryRecvError::Empty) => return,
                Err(_) => self.result(Err("The device worker stopped.".into())),
            }
            self.pending = None;
        }
    }

    pub fn stop_recording(&mut self) {
        self.playing = None;
        if self.recording.take().is_some() {
            if let Some(m) = self.draft.macros.get_mut(self.sequence) {
                for c in self.held.drain(..).rev() {
                    m.steps.push(key_step(c, false));
                }
            }
        }
    }

    fn changes(&self) -> Vec<String> {
        let mut items = vec![];
        if let Some(b) = &self.original {
            for (i, layer) in LAYERS.iter().enumerate() {
                let n = slots()
                    .filter(|&slot| b.layers[i][slot] != self.draft.layers[i][slot])
                    .count();
                if n > 0 || (i == 1 && b.damaged_fn != self.draft.damaged_fn) {
                    items.push(format!("{layer} · {n} keys"));
                }
            }
            if b.macros != self.draft.macros {
                items.push(format!(
                    "Macro library · {} macros",
                    self.draft.macros.len()
                ));
            }
            if b.paint != self.draft.paint {
                items.push("Onboard colors".into());
            }
            if b.sleep_secs != self.draft.sleep_secs || b.debounce != self.draft.debounce {
                items.push(format!(
                    "Sleep {} → {} sec, debounce {} → {} ms",
                    b.sleep_secs, self.draft.sleep_secs, b.debounce, self.draft.debounce
                ));
            }
        }
        items
    }

    /// Render the right-side Onboard Memory inspector column. Returns height used.
    pub fn controls(
        &mut self,
        ui: &mut UiContext,
        origin: Pos2,
        width: f32,
        hw: &HardwareCoordinator,
    ) -> f32 {
        let mut y = origin.y;
        ui.draw.text(
            pos2(origin.x, y + 10.0),
            Align2::LEFT_CENTER,
            "Onboard memory",
            FontSpec::title(18.0),
            ui.palette.text_primary,
        );
        y += 32.0;

        if self.pending.is_some() {
            y += theme::hint_label(ui, pos2(origin.x, y), "Checking onboard memory…", width);
            return y - origin.y;
        }
        if self.recording.is_some() {
            y += theme::hint_label(
                ui,
                pos2(origin.x, y),
                "Stop recording before reading or applying keyboard settings.",
                width,
            );
            return y - origin.y;
        }
        if self.draft.damaged_fn {
            ui.draw.text(
                pos2(origin.x, y),
                Align2::LEFT_TOP,
                "Fn 1 needs repair",
                FontSpec::label(13.0),
                theme::danger_ink(ui.palette.dark),
            );
            y += 18.0;
            y += theme::hint_label(
                ui,
                pos2(origin.x, y),
                "An older sleep setting replaced the Fn layer. Restore defaults, then apply.",
                width,
            );
            if ui
                .capsule_button(
                    Id::new("bd_repair_fn"),
                    Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0)),
                    tr("Restore Fn 1"),
                    false,
                )
                .clicked
            {
                self.draft.reset_layer(1);
                self.layer = 1;
                self.review = false;
            }
            y += 40.0;
        }

        let changes = self.changes();
        if changes.is_empty() {
            if ui
                .capsule_button(
                    Id::new("bd_read"),
                    Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0)),
                    "Read keyboard",
                    false,
                )
                .clicked
            {
                self.request(hw, BoardRequest::Read);
            }
            y += 38.0;
            if self.original.is_some()
                && ui
                    .capsule_button(
                        Id::new("bd_show_paint"),
                        Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0)),
                        "Show onboard colors",
                        false,
                    )
                    .clicked
            {
                self.request(hw, BoardRequest::ShowPaint);
            }
            y += 38.0;
        } else {
            ui.draw.text(
                pos2(origin.x, y),
                Align2::LEFT_TOP,
                "Pending changes",
                FontSpec::label(12.5),
                ui.palette.text_secondary,
            );
            y += 18.0;
            for ch in &changes {
                ui.draw.text(
                    pos2(origin.x, y),
                    Align2::LEFT_TOP,
                    ch.as_str(),
                    FontSpec::body(12.5),
                    ui.palette.text_primary,
                );
                y += 18.0;
            }
            y += 4.0;
            if self.review {
                if ui
                    .primary_button(
                        Id::new("bd_apply"),
                        Rect::from_min_size(pos2(origin.x, y), vec2(width, 34.0)),
                        tr("Apply Onboard"),
                    )
                    .clicked
                {
                    self.stop_recording();
                    let original = self.original.clone().unwrap();
                    let saved = (|| {
                        self.draft.validate().map_err(|e| e.to_string())?;
                        let dir = base()?.join("backups");
                        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                        let id = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_millis();
                        save_new(&dir.join(format!("{id}.json")), &original)
                    })();
                    match saved {
                        Ok(()) => self.request(
                            hw,
                            BoardRequest::Apply {
                                original: Box::new(original),
                                updated: Box::new(self.draft.clone()),
                            },
                        ),
                        Err(e) => self.result(Err(e)),
                    }
                }
                y += 40.0;
                if ui
                    .capsule_button(
                        Id::new("bd_cancel_rev"),
                        Rect::from_min_size(pos2(origin.x, y), vec2(width, 30.0)),
                        "Cancel",
                        false,
                    )
                    .clicked
                {
                    self.review = false;
                }
                y += 36.0;
            } else if ui
                .primary_button(
                    Id::new("bd_review"),
                    Rect::from_min_size(pos2(origin.x, y), vec2(width, 34.0)),
                    "Review changes",
                )
                .clicked
            {
                self.review = true;
            } else {
                y += 0.0;
            }
            if !self.review {
                y += 40.0;
            }
            if ui
                .capsule_button(
                    Id::new("bd_discard"),
                    Rect::from_min_size(pos2(origin.x, y), vec2(width, 30.0)),
                    "Discard changes",
                    false,
                )
                .clicked
            {
                self.stop_recording();
                self.draft = self.original.clone().unwrap();
                self.review = false;
                self.sequence = 0;
            }
            y += 38.0;
        }

        if let Some((msg, ok)) = &self.notice {
            ui.draw.text_wrapped(
                pos2(origin.x, y),
                Align2::LEFT_TOP,
                msg.as_str(),
                FontSpec::caption(12.0),
                if *ok {
                    theme::success_ink(ui.palette.dark)
                } else {
                    theme::danger_ink(ui.palette.dark)
                },
                width,
            );
            y += 24.0;
        }

        theme::hairline_divider(ui, y, origin.x, origin.x + width);
        y += 10.0;
        y += theme::section_heading(ui, pos2(origin.x, y), width, "Timing");

        let sleep_opts: [(&str, usize); 6] = [
            ("Never", 0),
            ("1 minute", 60),
            ("3 minutes", 180),
            ("5 minutes", 300),
            ("15 minutes", 900),
            ("30 minutes", 1800),
        ];
        let mut s_val = usize::from(self.draft.sleep_secs);
        let s_lbl = sleep_opts
            .iter()
            .find(|(_, v)| *v == s_val)
            .map_or("Custom", |(n, _)| *n);
        if ui
            .picker(
                Id::new("bd_sleep"),
                Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0)),
                s_lbl,
                &sleep_opts,
                &mut s_val,
            )
            .changed
        {
            self.draft.sleep_secs = s_val as u16;
            self.review = false;
        }
        y += 40.0;

        let d_row = taffy_row(
            Rect::from_min_size(pos2(origin.x, y), vec2(width, 20.0)),
            &[TaffyItem::Grow(1.0), TaffyItem::Fixed(48.0)],
            6.0,
        );
        ui.draw.text(
            d_row[0].left_center(),
            Align2::LEFT_CENTER,
            "Debounce (ms)",
            FontSpec::body(12.5),
            ui.palette.text_secondary,
        );
        ui.draw.text(
            d_row[1].right_center(),
            Align2::RIGHT_CENTER,
            format!("{} ms", self.draft.debounce),
            FontSpec::tabular(12.5),
            ui.palette.text_primary,
        );
        y += 20.0;
        let mut deb = self.draft.debounce as f32;
        if ui
            .slider(
                Id::new("bd_deb"),
                Rect::from_min_size(pos2(origin.x, y), vec2(width, 22.0)),
                &mut deb,
                0.0..=4.0,
                Some(1.0),
            )
            .changed
        {
            self.draft.debounce = deb.round() as u8;
            self.review = false;
        }
        y += 30.0;

        theme::hairline_divider(ui, y, origin.x, origin.x + width);
        y += 10.0;
        if ui
            .capsule_button(
                Id::new("bd_reset_layer"),
                Rect::from_min_size(pos2(origin.x, y), vec2(width, 30.0)),
                "Reset selected layer",
                false,
            )
            .clicked
        {
            self.draft.reset_layer(self.layer);
            self.review = false;
        }
        y += 36.0;
        if ui
            .capsule_button(
                Id::new("bd_factory"),
                Rect::from_min_size(pos2(origin.x, y), vec2(width, 30.0)),
                "Load factory defaults",
                false,
            )
            .clicked
        {
            self.stop_recording();
            self.draft = Board::default();
            self.sequence = 0;
            self.review = false;
        }
        y += 38.0;
        y += theme::hint_label(
            ui,
            pos2(origin.x, y),
            "Changes stay in the editor until applied over USB.",
            width,
        );
        y - origin.y
    }

    /// Render the main stage Keys sub-pages (`Assignments`, `Macros`, `Profiles`, `Onboard paint`). Returns height used.
    pub fn stage(
        &mut self,
        ui: &mut UiContext,
        origin: Pos2,
        width: f32,
        canvas: &mut KeyboardCanvasState,
    ) -> f32 {
        let mut y = origin.y;
        if self.pending.is_some() {
            y += theme::hint_label(ui, pos2(origin.x, y), "Reading board configuration…", width);
            return y - origin.y;
        }

        let mut pg = self.page;
        if ui
            .segmented(
                Id::new("bd_stage_page"),
                Rect::from_min_size(pos2(origin.x, y), vec2(width.min(520.0), 34.0)),
                &["Assignments", "Macros", tr("Profiles"), "Onboard paint"],
                &mut pg,
            )
            .changed
        {
            self.page = pg;
            self.stop_recording();
            self.confirm = None;
        }
        y += 44.0;

        if self.original.is_none() {
            y += theme::hint_label(
                ui,
                pos2(origin.x, y),
                "Offline draft. Connect by USB and read the keyboard before editing onboard memory.",
                width,
            );
            y += 4.0;
        }

        let old = self.draft.clone();
        y += match self.page {
            0 => self.assignments(ui, pos2(origin.x, y), width),
            1 => self.macros(ui, pos2(origin.x, y), width),
            2 => self.profiles(ui, pos2(origin.x, y), width),
            _ => self.onboard_paint_page(ui, pos2(origin.x, y), width, canvas),
        };
        if self.draft != old {
            self.review = false;
        }
        y - origin.y
    }

    fn assignments(&mut self, ui: &mut UiContext, origin: Pos2, width: f32) -> f32 {
        let mut y = origin.y;
        ui.segmented(
            Id::new("bd_layer"),
            Rect::from_min_size(pos2(origin.x, y), vec2(width.min(360.0), 32.0)),
            &[tr("Default"), tr("Fn 1"), tr("Fn 2"), tr("Tap")],
            &mut self.layer,
        );
        y += 42.0;

        let mut colors = [Color::BLACK; TOTAL_LEDS];
        let mut modified = [false; TOTAL_LEDS];
        let map = &self.draft.layers[self.layer];
        for i in slots() {
            if map[i] != default_key(self.layer, i) {
                modified[i] = true;
                colors[i] = Color::new(70, 160, 255);
            } else if self.layer != 0 && map[i] != 0 {
                colors[i] = Color::new(85, 100, 116);
            }
        }
        let kb_w = width.min(720.0);
        let kb_h = kb_w * (240.0 / 568.0);
        let kb_r = Rect::from_min_size(pos2(origin.x, y), vec2(kb_w, kb_h));
        draw_keyboard(
            ui,
            &mut self.drawing,
            kb_r,
            &colors,
            false,
            Some(Assignments {
                slot: &mut self.slot,
                modified: &modified,
                describe: &|i| describe(map[i], &self.draft),
            }),
        );
        y += kb_h + 14.0;

        // Inspector card below keyboard for currently selected slot
        let card_r = Rect::from_min_size(pos2(origin.x, y), vec2(width, 210.0));
        ui.card(card_r, 16.0);
        let inner = card_r.shrink2(vec2(16.0, 14.0));
        let mut cy = inner.min.y;

        let current = self.draft.layers[self.layer][self.slot];
        let factory = default_key(self.layer, self.slot);
        let top_row = taffy_row(
            Rect::from_min_size(pos2(inner.min.x, cy), vec2(inner.width(), 30.0)),
            &[TaffyItem::Grow(1.0), TaffyItem::Fixed(110.0)],
            8.0,
        );
        ui.draw.text(
            top_row[0].left_center(),
            Align2::LEFT_CENTER,
            format!(
                "{}   →   {}",
                slot_name(self.slot),
                describe(current, &self.draft)
            ),
            FontSpec::section(15.0),
            ui.palette.text_primary,
        );
        if current != factory
            && ui
                .capsule_button(Id::new("bd_reset_slot"), top_row[1], "Reset key", false)
                .clicked
        {
            self.draft.layers[self.layer][self.slot] = factory;
        }
        cy += 38.0;

        if (self.slot == FN && self.layer == 0) || (self.layer == 1 && self.draft.damaged_fn) {
            ui.draw.text(
                pos2(inner.min.x, cy),
                Align2::LEFT_TOP,
                if self.slot == FN && self.layer == 0 {
                    "Fn is reserved for layer access."
                } else {
                    "Restore Fn 1 to edit this layer."
                },
                FontSpec::body(12.5),
                ui.palette.text_secondary,
            );
            return card_r.max.y + 8.0 - origin.y;
        }

        let cat_items = [
            ("Keyboard", 0usize),
            ("Key combination", 1),
            ("Multimedia", 2),
            ("Mouse", 3),
            ("Commands", 4),
            ("Macro", 5),
            ("Disable", 6),
        ];
        ui.picker(
            Id::new("bd_cat"),
            Rect::from_min_size(pos2(inner.min.x, cy), vec2(220.0, 32.0)),
            cat_items[self.category.min(6)].0,
            &cat_items,
            &mut self.category,
        );
        cy += 42.0;

        let choices = key_choices(false);
        let choice_refs: Vec<(&str, usize)> = choices
            .iter()
            .map(|(s, c)| (s.as_str(), usize::from(*c)))
            .collect();

        let value = match self.category {
            0 => {
                let mut t = usize::from(self.target);
                let cur_n = choices
                    .iter()
                    .find(|(_, c)| *c == self.target)
                    .map_or("A", |(s, _)| s.as_str());
                ui.picker(
                    Id::new("bd_send_key"),
                    Rect::from_min_size(pos2(inner.min.x, cy), vec2(220.0, 32.0)),
                    cur_n,
                    &choice_refs,
                    &mut t,
                );
                self.target = t as u8;
                shortcut(0, self.target, 0)
            }
            1 => {
                let mod_names = ["Ctrl", "Shift", "Alt", "Win"];
                for (i, m) in mod_names.iter().enumerate() {
                    let mut on = (self.mods & (1 << i)) != 0;
                    let r = Rect::from_min_size(
                        pos2(inner.min.x + i as f32 * 82.0, cy),
                        vec2(76.0, 28.0),
                    );
                    if ui.capsule_button(Id::new(("bd_mod", i)), r, m, on).clicked {
                        on = !on;
                        if on {
                            self.mods |= 1 << i;
                        } else {
                            self.mods &= !(1 << i);
                        }
                    }
                }
                cy += 36.0;
                let mut t = usize::from(self.target);
                let cur_n = choices
                    .iter()
                    .find(|(_, c)| *c == self.target)
                    .map_or("A", |(s, _)| s.as_str());
                ui.picker(
                    Id::new("bd_combo_k1"),
                    Rect::from_min_size(pos2(inner.min.x, cy), vec2(200.0, 32.0)),
                    cur_n,
                    &choice_refs,
                    &mut t,
                );
                self.target = t as u8;
                shortcut(self.mods, self.target, self.extra)
            }
            2..=4 => {
                let list: &[(&str, u32)] = match self.category {
                    2 => &MEDIA,
                    3 => &MOUSE,
                    _ => &COMMANDS,
                };
                if !list.iter().any(|(_, v)| *v == self.action) {
                    self.action = list[0].1;
                }
                let opts: Vec<(&str, usize)> = list.iter().map(|&(n, v)| (n, v as usize)).collect();
                let mut val_idx = self.action as usize;
                let lbl = list
                    .iter()
                    .find(|(_, v)| *v == self.action)
                    .map_or(list[0].0, |(n, _)| *n);
                ui.picker(
                    Id::new("bd_cmd_pick"),
                    Rect::from_min_size(pos2(inner.min.x, cy), vec2(240.0, 32.0)),
                    lbl,
                    &opts,
                    &mut val_idx,
                );
                self.action = val_idx as u32;
                self.action
            }
            5 => {
                if self.draft.macros.is_empty() {
                    ui.draw.text(
                        pos2(inner.min.x, cy),
                        Align2::LEFT_TOP,
                        "Create a macro in Macros first.",
                        FontSpec::body(12.5),
                        ui.palette.text_secondary,
                    );
                    return card_r.max.y + 8.0 - origin.y;
                }
                self.sequence = self.sequence.min(self.draft.macros.len() - 1);
                let opts: Vec<(&str, usize)> = self
                    .draft
                    .macros
                    .iter()
                    .enumerate()
                    .map(|(i, m)| (m.name.as_str(), i))
                    .collect();
                ui.picker(
                    Id::new("bd_mac_pick"),
                    Rect::from_min_size(pos2(inner.min.x, cy), vec2(220.0, 32.0)),
                    &self.draft.macros[self.sequence].name,
                    &opts,
                    &mut self.sequence,
                );
                u32::from_le_bytes([3, self.repeat, self.count.max(1), self.sequence as u8])
            }
            _ => 0,
        };
        cy += 42.0;

        if ui
            .primary_button(
                Id::new("bd_assign_btn"),
                Rect::from_min_size(pos2(inner.min.x, cy), vec2(190.0, 32.0)),
                &format!("Assign to {}", slot_name(self.slot)),
            )
            .clicked
        {
            self.draft.layers[self.layer][self.slot] = value;
            self.notice = None;
        }
        card_r.max.y + 10.0 - origin.y
    }

    fn macros(&mut self, ui: &mut UiContext, origin: Pos2, width: f32) -> f32 {
        let mut y = origin.y;
        if self.recording.is_some() {
            ui.draw.text(
                pos2(origin.x, y),
                Align2::LEFT_TOP,
                "Recording keys in this window",
                FontSpec::section(16.0),
                ui.palette.text_primary,
            );
            y += 24.0;
            y += theme::hint_label(
                ui,
                pos2(origin.x, y),
                "Press Esc to stop. Leaving the window also stops recording.",
                width,
            );
            let mut stop = !ui.input.focused_window
                || ui
                    .danger_button(
                        Id::new("bd_stop_rec"),
                        Rect::from_min_size(pos2(origin.x, y), vec2(150.0, 32.0)),
                        "Stop recording",
                    )
                    .clicked;
            y += 40.0;

            let m = &mut self.draft.macros[self.sequence];
            if !stop {
                for (name, pressed) in ui.input.physical_events.clone() {
                    if name == "esc" && pressed {
                        stop = true;
                        break;
                    }
                    let Some(code) = find_key_by_name(&name).map(|k| k.hid_code) else {
                        continue;
                    };
                    let mut add = Vec::new();
                    for (flag, c) in [
                        (ui.input.modifiers.ctrl, 0xe0_u8),
                        (ui.input.modifiers.shift, 0xe1),
                        (ui.input.modifiers.alt, 0xe2),
                    ] {
                        if flag != self.held.contains(&c) {
                            add.push((c, flag));
                        }
                    }
                    if pressed != self.held.contains(&code) {
                        add.push((code, pressed));
                    }
                    for (c, down) in add {
                        if m.steps.len() >= 990 {
                            stop = true;
                            break;
                        }
                        if down {
                            self.held.push(c);
                        } else {
                            self.held.retain(|v| *v != c);
                        }
                        let now = Instant::now();
                        if let Some(last) = m.steps.last_mut() {
                            last.delay =
                                (now - self.recording.unwrap()).as_millis().min(0xfffff) as u32;
                        }
                        self.recording = Some(now);
                        m.steps.push(key_step(c, down));
                    }
                }
            }
            ui.draw.text(
                pos2(origin.x, y),
                Align2::LEFT_TOP,
                format!("{} events", m.steps.len()),
                FontSpec::tabular(13.0),
                ui.palette.text_primary,
            );
            y += 24.0;
            if stop {
                self.stop_recording();
            }
            return y - origin.y;
        }

        let top_row = taffy_row(
            Rect::from_min_size(pos2(origin.x, y), vec2(width.min(540.0), 32.0)),
            &[TaffyItem::Grow(1.0), TaffyItem::Fixed(124.0)],
            8.0,
        );
        ui.text_input(
            Id::new("bd_mac_folder"),
            top_row[0],
            &mut self.folder,
            "Folder (Games / Work)",
        );
        if self.folder.len() > 16 {
            self.folder.truncate(16);
        }
        if self.draft.macros.len() < 100
            && ui
                .capsule_button(Id::new("bd_new_mac"), top_row[1], "New macro", false)
                .clicked
        {
            self.sequence = self.draft.macros.len();
            self.event = 0;
            let f = self.folder.trim();
            self.draft.macros.push(Sequence {
                name: format!(
                    "{}Macro {}",
                    if f.is_empty() {
                        String::new()
                    } else {
                        format!("{f}/")
                    },
                    self.sequence + 1
                ),
                steps: vec![],
            });
        }
        y += 40.0;

        if self.draft.macros.is_empty() {
            y += theme::hint_label(
                ui,
                pos2(origin.x, y),
                "Create a macro above to start recording or building events.",
                width,
            );
            return y - origin.y;
        }
        self.sequence = self.sequence.min(self.draft.macros.len() - 1);
        let opts: Vec<(&str, usize)> = self
            .draft
            .macros
            .iter()
            .enumerate()
            .map(|(i, m)| (m.name.as_str(), i))
            .collect();
        if ui
            .picker(
                Id::new("bd_mac_select"),
                Rect::from_min_size(pos2(origin.x, y), vec2(260.0, 32.0)),
                &self.draft.macros[self.sequence].name,
                &opts,
                &mut self.sequence,
            )
            .changed
        {
            self.playing = None;
            self.event = 0;
        }
        y += 40.0;

        let idx = self.sequence;
        let in_use = self
            .draft
            .layers
            .iter()
            .flatten()
            .any(|w| *w as u8 == 3 && (*w >> 24) as usize == idx);
        let name_row = taffy_row(
            Rect::from_min_size(pos2(origin.x, y), vec2(width.min(540.0), 32.0)),
            &[
                TaffyItem::Grow(1.0),
                TaffyItem::Fixed(96.0),
                TaffyItem::Fixed(86.0),
            ],
            8.0,
        );
        ui.text_input(
            Id::new("bd_mac_name"),
            name_row[0],
            &mut self.draft.macros[idx].name,
            "Macro name",
        );
        if self.draft.macros[idx].name.len() > 30 {
            self.draft.macros[idx].name.truncate(30);
        }
        if self.draft.macros.len() < 100
            && ui
                .capsule_button(Id::new("bd_dup_mac"), name_row[1], "Duplicate", false)
                .clicked
        {
            let mut m = self.draft.macros[idx].clone();
            m.name.push_str(" copy");
            self.sequence = self.draft.macros.len();
            self.draft.macros.push(m);
        }
        if !in_use
            && ui
                .capsule_button(Id::new("bd_del_mac"), name_row[2], tr("Delete"), false)
                .clicked
        {
            self.draft.macros.remove(idx);
            for w in self.draft.layers.iter_mut().flatten() {
                if *w as u8 == 3 && (*w >> 24) as usize > idx {
                    *w -= 1 << 24;
                }
            }
            self.sequence = 0;
            self.event = 0;
            return y + 40.0 - origin.y;
        }
        y += 42.0;

        let act_row = taffy_row(
            Rect::from_min_size(pos2(origin.x, y), vec2(width.min(480.0), 30.0)),
            &[
                TaffyItem::Grow(1.0),
                TaffyItem::Grow(1.0),
                TaffyItem::Grow(1.0),
            ],
            8.0,
        );
        if ui
            .primary_button(Id::new("bd_rec_btn"), act_row[0], "Record keys")
            .clicked
        {
            self.playing = None;
            self.recording = Some(Instant::now());
            ui.focused_id = None;
        }
        if ui
            .capsule_button(Id::new("bd_ins_key"), act_row[1], "Insert key pair", false)
            .clicked
        {
            let m = &mut self.draft.macros[self.sequence];
            let i = (self.event + 1).min(m.steps.len());
            self.event = i;
            m.steps.splice(
                i..i,
                [key_step(self.target, true), key_step(self.target, false)],
            );
        }
        if ui
            .capsule_button(Id::new("bd_ins_click"), act_row[2], "Insert click", false)
            .clicked
        {
            let m = &mut self.draft.macros[self.sequence];
            let i = (self.event + 1).min(m.steps.len());
            self.event = i;
            m.steps.splice(
                i..i,
                [true, false].map(|down| Step {
                    kind: 2,
                    code: 1,
                    down,
                    delay: 50,
                }),
            );
        }
        y += 38.0;

        let m = &mut self.draft.macros[self.sequence];
        if m.steps.is_empty() {
            y += theme::hint_label(
                ui,
                pos2(origin.x, y),
                "Record a sequence or insert events above.",
                width,
            );
            return y - origin.y;
        }
        self.event = self.event.min(m.steps.len() - 1);
        let total: u64 = m.steps.iter().map(|s| u64::from(s.delay)).sum();

        ui.draw.text(
            pos2(origin.x, y),
            Align2::LEFT_TOP,
            format!("{} events · {total} ms", m.steps.len()),
            FontSpec::tabular(12.5),
            ui.palette.text_secondary,
        );
        y += 22.0;

        // Horizontal timeline cards strip
        let tl_h = 56.0;
        let tl_r = Rect::from_min_size(pos2(origin.x, y), vec2(width, tl_h));
        ui.card(tl_r, 12.0);
        ui.draw.push_clip(tl_r.shrink(4.0));
        if ui.input.pointer_pos.is_some_and(|p| tl_r.contains(p))
            && ui.input.scroll_delta.y.abs() > 0.1
        {
            self.timeline_scroll_x = (self.timeline_scroll_x - ui.input.scroll_delta.y).max(0.0);
        }
        let mut sx = tl_r.min.x + 8.0 - self.timeline_scroll_x;
        for (i, st) in m.steps.iter().enumerate() {
            let sw = (st.delay as f32 * self.zoom * 0.65).clamp(84.0, 260.0);
            let sr = Rect::from_min_size(pos2(sx, tl_r.min.y + 6.0), vec2(sw, tl_h - 12.0));
            let label = match st.kind {
                0 | 1 => format!(
                    "{} {} · {}ms",
                    usage_name(st.code),
                    if st.down { "↓" } else { "↑" },
                    st.delay
                ),
                2 => format!(
                    "Mouse {} {} · {}ms",
                    st.code,
                    if st.down { "↓" } else { "↑" },
                    st.delay
                ),
                _ => format!("Axis {} · {}ms", st.code as i8, st.delay),
            };
            if sr.max.x >= tl_r.min.x
                && sr.min.x <= tl_r.max.x
                && ui
                    .capsule_button(Id::new(("tl_step", i)), sr, &label, i == self.event)
                    .clicked
            {
                self.event = i;
            }
            sx += sw + 6.0;
        }
        ui.draw.pop_clip();
        y += tl_h + 10.0;

        if let Some((start, hold)) = press_timing(&m.steps, self.event) {
            ui.draw.text(
                pos2(origin.x, y),
                Align2::LEFT_TOP,
                format!(
                    "Start {start} ms · Hold {hold} ms · End {} ms",
                    start + hold
                ),
                FontSpec::tabular(12.0),
                ui.palette.text_secondary,
            );
            y += 20.0;
        }

        let delay_row = taffy_row(
            Rect::from_min_size(pos2(origin.x, y), vec2(width.min(420.0), 30.0)),
            &[
                TaffyItem::Grow(1.0),
                TaffyItem::Fixed(86.0),
                TaffyItem::Fixed(80.0),
                TaffyItem::Fixed(80.0),
            ],
            6.0,
        );
        let mut delay_f = m.steps[self.event].delay as f32;
        if ui
            .drag_number(
                Id::new("bd_ev_delay"),
                delay_row[0],
                &mut delay_f,
                0.0..=60000.0,
                5.0,
                " ms",
            )
            .changed
        {
            m.steps[self.event].delay = delay_f.round() as u32;
        }
        if self.event > 0
            && ui
                .capsule_button(Id::new("bd_ev_prev"), delay_row[1], "Earlier", false)
                .clicked
        {
            let i = self.event;
            m.steps.swap(i, i - 1);
            self.event -= 1;
        }
        if self.event + 1 < m.steps.len()
            && ui
                .capsule_button(Id::new("bd_ev_next"), delay_row[2], "Later", false)
                .clicked
        {
            let i = self.event;
            m.steps.swap(i, i + 1);
            self.event += 1;
        }
        if ui
            .capsule_button(Id::new("bd_ev_del"), delay_row[3], "Remove", false)
            .clicked
        {
            m.steps.remove(self.event);
        }
        y += 38.0;
        y - origin.y
    }

    fn profiles(&mut self, ui: &mut UiContext, origin: Pos2, width: f32) -> f32 {
        let mut y = origin.y;
        y += theme::hint_label(
            ui,
            pos2(origin.x, y),
            "Profiles store all four key layers, macros, timing and onboard paint.",
            width,
        );
        y += 4.0;
        let save_row = taffy_row(
            Rect::from_min_size(pos2(origin.x, y), vec2(width.min(500.0), 32.0)),
            &[TaffyItem::Grow(1.0), TaffyItem::Fixed(120.0)],
            8.0,
        );
        ui.text_input(
            Id::new("bd_prof_name"),
            save_row[0],
            &mut self.profile,
            "Profile name",
        );
        if ui
            .primary_button(Id::new("bd_prof_save"), save_row[1], "Save as new")
            .clicked
        {
            self.result(
                profile_path(&self.profile)
                    .and_then(|p| save_new(&p, &self.draft))
                    .map(|_| "Profile saved."),
            );
        }
        y += 40.0;

        if let Ok(root) = base() {
            let mut files: Vec<_> = fs::read_dir(&root)
                .into_iter()
                .flatten()
                .flatten()
                .map(|f| f.path())
                .filter(|f| f.extension().is_some_and(|x| x == "json"))
                .collect();
            files.sort();
            for file in files {
                let name = file.file_stem().unwrap().to_string_lossy().to_string();
                let row = taffy_row(
                    Rect::from_min_size(pos2(origin.x, y), vec2(width.min(540.0), 30.0)),
                    &[
                        TaffyItem::Grow(1.0),
                        TaffyItem::Fixed(72.0),
                        TaffyItem::Fixed(72.0),
                        TaffyItem::Fixed(72.0),
                    ],
                    6.0,
                );
                ui.draw.text(
                    row[0].left_center(),
                    Align2::LEFT_CENTER,
                    &name,
                    FontSpec::body(13.0),
                    ui.palette.text_primary,
                );
                if ui
                    .capsule_button(Id::new(("prof_ld", &name)), row[1], tr("Load"), false)
                    .clicked
                {
                    self.load_profile(&file);
                }
                if ui
                    .capsule_button(Id::new(("prof_cp", &name)), row[2], "Copy", false)
                    .clicked
                {
                    self.result(
                        profile_path(&format!("{name} copy"))
                            .and_then(|p| save_new(&p, &load::<Board>(&file)?))
                            .map(|_| "Copied."),
                    );
                }
                if ui
                    .capsule_button(Id::new(("prof_dl", &name)), row[3], tr("Delete"), false)
                    .clicked
                {
                    self.result(
                        fs::remove_file(&file)
                            .map(|_| "Deleted.")
                            .map_err(|e| e.to_string()),
                    );
                }
                y += 34.0;
            }

            let mut bkp_files: Vec<_> = fs::read_dir(root.join("backups"))
                .into_iter()
                .flatten()
                .flatten()
                .map(|f| f.path())
                .collect();
            bkp_files.sort();
            bkp_files.reverse();
            let bkp_h = (bkp_files.len().min(6) as f32 * 34.0).max(28.0);
            let mut open = self.backups_open;
            let used = ui.accordion(
                Id::new("bd_backups"),
                pos2(origin.x, y),
                width,
                tr("Automatic backups"),
                &mut open,
                bkp_h,
                |ui, body| {
                    let mut by = body.min.y + 4.0;
                    for (i, bf) in bkp_files.iter().take(6).enumerate() {
                        let lbl = format!(
                            "{} {}",
                            tr("Load"),
                            bf.file_stem().unwrap().to_string_lossy()
                        );
                        if ui
                            .capsule_button(
                                Id::new(("bkp_load", i)),
                                Rect::from_min_size(pos2(body.min.x, by), vec2(260.0, 28.0)),
                                &lbl,
                                false,
                            )
                            .clicked
                        {
                            self.load_profile(bf);
                        }
                        by += 32.0;
                    }
                },
            );
            self.backups_open = open;
            y += used;
        }
        y - origin.y
    }

    fn onboard_paint_page(
        &mut self,
        ui: &mut UiContext,
        origin: Pos2,
        width: f32,
        canvas: &mut KeyboardCanvasState,
    ) -> f32 {
        let mut y = origin.y;
        let frame: [Color; TOTAL_LEDS] = self.draft.paint.as_slice().try_into().unwrap();
        let kb_w = width.min(720.0);
        let kb_h = kb_w * (240.0 / 568.0);
        super::keyboard_canvas::render_keyboard(
            ui,
            &mut self.drawing,
            Rect::from_min_size(pos2(origin.x, y), vec2(kb_w, kb_h)),
            &frame,
            false,
        );
        y += kb_h + 14.0;

        let card_r = Rect::from_min_size(pos2(origin.x, y), vec2(width, 84.0));
        ui.card(card_r, 14.0);
        let inner = card_r.shrink2(vec2(14.0, 12.0));
        ui.draw.text(
            inner.min,
            Align2::LEFT_TOP,
            "Store one layout for Fn + 1. Use Paint to edit keys and gradients.",
            FontSpec::caption(12.5),
            ui.palette.text_secondary,
        );
        let btns = taffy_row(
            Rect::from_min_size(
                pos2(inner.min.x, inner.max.y - 32.0),
                vec2(inner.width(), 32.0),
            ),
            &[
                TaffyItem::Grow(1.0),
                TaffyItem::Grow(1.0),
                TaffyItem::Grow(1.0),
            ],
            8.0,
        );
        if ui
            .capsule_button(Id::new("bd_imp_paint"), btns[0], "Import from Paint", false)
            .clicked
        {
            self.draft.paint = canvas.custom_colors.to_vec();
        }
        if ui
            .capsule_button(Id::new("bd_cpy_paint"), btns[1], "Copy to Paint", false)
            .clicked
        {
            canvas.custom_colors = frame;
            self.result(Ok("Copied to Paint."));
        }
        if ui
            .capsule_button(
                Id::new("bd_def_gaming"),
                btns[2],
                "Default gaming layout",
                false,
            )
            .clicked
        {
            self.draft.paint = Board::default().paint;
        }
        y = card_r.max.y + 8.0;
        y - origin.y
    }

    fn load_profile(&mut self, path: &Path) {
        match load::<Board>(path).and_then(|b| {
            b.validate().map_err(|e| e.to_string())?;
            Ok(b)
        }) {
            Ok(b) => {
                self.draft = b;
                self.sequence = 0;
                self.review = false;
                self.result(Ok("Profile loaded into draft."));
            }
            Err(e) => self.result(Err(e)),
        }
    }
}

fn key_step(code: u8, down: bool) -> Step {
    Step {
        kind: u8::from(code >= 0xe0),
        code,
        down,
        delay: 50,
    }
}

fn press_timing(steps: &[Step], index: usize) -> Option<(u64, u64)> {
    let step = steps.get(index)?;
    if step.kind >= 3 || !step.down {
        return None;
    }
    let span = steps[index + 1..]
        .iter()
        .position(|s| s.kind == step.kind && s.code == step.code && !s.down)?;
    let duration = |events: &[Step]| events.iter().map(|s| u64::from(s.delay)).sum();
    Some((
        duration(&steps[..index]),
        duration(&steps[index..=index + span]),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_counts_overlapping_keys_without_release_delay() {
        let steps = [
            key_step(0xe0, true),
            key_step(4, true),
            key_step(4, false),
            key_step(0xe0, false),
        ];
        assert_eq!(press_timing(&steps, 0), Some((0, 150)));
        assert_eq!(press_timing(&steps, 1), Some((50, 50)));
        assert_eq!(press_timing(&steps, 2), None);
        assert_eq!(press_timing(&steps[..3], 0), None);
    }

    #[test]
    fn stopping_recording_releases_held_keys_once() {
        let mut editor = Editor::default();
        editor.draft.macros.push(Sequence {
            name: "Test".into(),
            steps: vec![key_step(0xe0, true), key_step(4, true)],
        });
        editor.held = vec![0xe0, 4];
        editor.recording = Some(Instant::now());
        editor.stop_recording();
        editor.stop_recording();
        let steps = &editor.draft.macros[0].steps;
        assert_eq!(&steps[2..], &[key_step(4, false), key_step(0xe0, false)]);
        editor.draft.validate().unwrap();
    }
}
