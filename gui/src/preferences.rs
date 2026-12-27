//! User preferences persistence, OS appearance & accessibility sync, update checks, and Windows system tray.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use serde::{Deserialize, Serialize};
use winit::window::Window;

use crate::engine::backdrop::BackdropState;
use crate::engine::math::{pos2, vec2, Align2, Rect};
use crate::engine::motion::Id;
use crate::engine::text::FontSpec;
use crate::engine::widgets::UiContext;
use crate::theme::{self, tr};

const GITHUB_RELEASE_API: &str =
    "https://api.github.com/repos/Aayam12/AJAZZ_AK820MAX_LINUX_DRIVER/releases/latest";
const RELEASES_URL: &str = "https://github.com/Aayam12/AJAZZ_AK820MAX_LINUX_DRIVER/releases/latest";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    Dark,
    Light,
    System,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub reduce: bool,
    pub reduce_transparency: bool,
    pub appearance: Appearance,
    pub chinese: bool,
    pub tray: bool,
    pub auto_update: bool,
    pub launch_at_login: bool,

    #[serde(skip)]
    pub update_status: Arc<Mutex<UpdateState>>,
    #[serde(skip)]
    checked_startup: bool,
    #[serde(skip)]
    tray_installed: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(String),
    Failed(String),
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            reduce: false,
            reduce_transparency: false,
            appearance: Appearance::System,
            chinese: false,
            tray: cfg!(windows),
            auto_update: false,
            launch_at_login: false,
            update_status: Arc::new(Mutex::new(UpdateState::Idle)),
            checked_startup: false,
            tray_installed: false,
        }
    }
}

impl Preferences {
    pub fn config_path() -> Option<PathBuf> {
        let dir = dirs_config_root()?;
        Some(dir.join("ajazz-ak820").join("preferences.json"))
    }

    pub fn load() -> Self {
        let mut prefs = Self::config_path()
            .and_then(|p| fs::read(p).ok())
            .and_then(|b| serde_json::from_slice::<Preferences>(&b).ok())
            .unwrap_or_default();
        theme::set_chinese(prefs.chinese);
        if !prefs.checked_startup {
            prefs.checked_startup = true;
            if prefs.auto_update {
                prefs.spawn_update_check();
            }
        }
        prefs
    }

    pub fn save(&self) {
        let Some(path) = Self::config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_vec_pretty(self) {
            let _ = fs::write(path, json);
        }
    }

    pub fn resolve_dark(&self, system_dark: bool) -> bool {
        match self.appearance {
            Appearance::Dark => true,
            Appearance::Light => false,
            Appearance::System => system_dark,
        }
    }

    pub fn toggle_appearance(&mut self, system_dark: bool) {
        let next_dark = !self.resolve_dark(system_dark);
        self.appearance = if next_dark {
            Appearance::Dark
        } else {
            Appearance::Light
        };
        self.save();
    }

    pub fn effective_reduce_motion(&self, os_reduce: bool) -> bool {
        self.reduce || os_reduce
    }

    pub fn effective_solid(&self, backdrop: BackdropState) -> bool {
        self.reduce_transparency || backdrop.reduce_transparency || backdrop.high_contrast
    }

    pub fn init_tray(&mut self, window: &Window) {
        if self.tray && !self.tray_installed {
            self.tray_installed = tray::install(window);
        }
    }

    pub fn sync_tray(&mut self, window: &Window) {
        if self.tray && !self.tray_installed {
            self.tray_installed = tray::install(window);
        } else if !self.tray && self.tray_installed {
            tray::remove(window);
            self.tray_installed = false;
        }
    }

    pub fn handle_close(&mut self, window: &Window) -> bool {
        if self.tray && tray::is_supported() && !tray::take_quit_requested() {
            if !self.tray_installed {
                self.tray_installed = tray::install(window);
            }
            tray::hide_window(window);
            false
        } else {
            if self.tray_installed {
                tray::remove(window);
                self.tray_installed = false;
            }
            true
        }
    }

    pub fn poll_tray_quit(&mut self, window: &Window) -> bool {
        if tray::take_show_requested() {
            tray::show_window(window);
        }
        if tray::take_quit_requested() {
            if self.tray_installed {
                tray::remove(window);
                self.tray_installed = false;
            }
            return true;
        }
        false
    }

    pub fn spawn_update_check(&self) {
        let st = Arc::clone(&self.update_status);
        {
            if let Ok(mut g) = st.lock() {
                if *g == UpdateState::Checking {
                    return;
                }
                *g = UpdateState::Checking;
            }
        }
        thread::spawn(move || {
            let current = env!("CARGO_PKG_VERSION");
            let res = check_github_latest();
            if let Ok(mut g) = st.lock() {
                *g = match res {
                    Ok(tag) => {
                        if is_newer_version(&tag, current) {
                            UpdateState::Available(tag)
                        } else {
                            UpdateState::UpToDate
                        }
                    }
                    Err(e) => UpdateState::Failed(e),
                };
            }
        });
    }

    /// Render Preferences controls inside a vertically stacked inspector column. Returns height used.
    pub fn controls(
        &mut self,
        ui: &mut UiContext,
        origin: crate::engine::math::Pos2,
        width: f32,
        window: &Window,
        backdrop: BackdropState,
    ) -> f32 {
        let mut y = origin.y;
        y += theme::section_heading(ui, pos2(origin.x, y), width, "Preferences");
        y += 6.0;

        // Appearance selector (System | Dark | Light)
        ui.draw.text(
            pos2(origin.x, y + 6.0),
            Align2::LEFT_CENTER,
            tr("Appearance"),
            FontSpec::body(13.0),
            ui.palette.text_secondary,
        );
        y += 20.0;
        let mut app_idx = match self.appearance {
            Appearance::System => 0,
            Appearance::Dark => 1,
            Appearance::Light => 2,
        };
        let seg_r = Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0));
        if ui
            .segmented(
                Id::new("pref_appearance"),
                seg_r,
                &[tr("System"), tr("Dark"), tr("Light")],
                &mut app_idx,
            )
            .changed
        {
            self.appearance = match app_idx {
                1 => Appearance::Dark,
                2 => Appearance::Light,
                _ => Appearance::System,
            };
            self.save();
        }
        y += 42.0;

        // Language selector
        ui.draw.text(
            pos2(origin.x, y + 6.0),
            Align2::LEFT_CENTER,
            tr("Language"),
            FontSpec::body(13.0),
            ui.palette.text_secondary,
        );
        y += 20.0;
        let mut lang_idx = usize::from(self.chinese);
        if ui
            .segmented(
                Id::new("pref_lang"),
                Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0)),
                &["English", "中文"],
                &mut lang_idx,
            )
            .changed
        {
            self.chinese = lang_idx == 1;
            theme::set_chinese(self.chinese);
            self.save();
        }
        y += 44.0;

        // Toggles helper
        if toggle_row(
            ui,
            &mut y,
            origin.x,
            width,
            "pref_reduce_motion",
            "Reduce motion",
            &mut self.reduce,
        ) {
            self.save();
        }
        if backdrop.reduce_motion && !self.reduce {
            y += theme::hint_label(
                ui,
                pos2(origin.x, y - 4.0),
                "OS reduce motion active",
                width,
            );
        }

        if toggle_row(
            ui,
            &mut y,
            origin.x,
            width,
            "pref_reduce_trans",
            "Reduce transparency",
            &mut self.reduce_transparency,
        ) {
            self.save();
        }
        if cfg!(windows) {
            if toggle_row(
                ui,
                &mut y,
                origin.x,
                width,
                "pref_tray",
                "Close to tray",
                &mut self.tray,
            ) {
                self.sync_tray(window);
                self.save();
            }
            if toggle_row(
                ui,
                &mut y,
                origin.x,
                width,
                "pref_startup",
                "Launch at login",
                &mut self.launch_at_login,
            ) {
                apply_launch_at_login(self.launch_at_login);
                self.save();
            }
        }
        if toggle_row(
            ui,
            &mut y,
            origin.x,
            width,
            "pref_auto_upd",
            "Check for updates",
            &mut self.auto_update,
        ) {
            self.save();
            if self.auto_update {
                self.spawn_update_check();
            }
        }

        y += 4.0;
        let upd_state = self
            .update_status
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        let btn_r = Rect::from_min_size(pos2(origin.x, y), vec2(width, 32.0));
        let label = match &upd_state {
            UpdateState::Checking => tr("Checking..."),
            UpdateState::Available(_) => tr("Open Release Page"),
            _ => tr("Check now"),
        };
        let clicked = if matches!(upd_state, UpdateState::Available(_)) {
            ui.primary_button(Id::new("pref_upd_btn"), btn_r, label)
                .clicked
        } else {
            ui.capsule_button(Id::new("pref_upd_btn"), btn_r, label, false)
                .clicked
        };
        if clicked {
            if let UpdateState::Available(_) = upd_state {
                let _ = webbrowser::open(RELEASES_URL);
            } else {
                self.spawn_update_check();
            }
        }
        y += 38.0;

        let status_line = match &upd_state {
            UpdateState::Idle => format!("v{}", env!("CARGO_PKG_VERSION")),
            UpdateState::Checking => format!("v{} · checking...", env!("CARGO_PKG_VERSION")),
            UpdateState::UpToDate => format!("v{} · Up to date", env!("CARGO_PKG_VERSION")),
            UpdateState::Available(v) => format!("Update available: {v}"),
            UpdateState::Failed(e) => format!("Update check failed: {e}"),
        };
        ui.draw.text(
            pos2(origin.x, y),
            Align2::LEFT_TOP,
            status_line,
            FontSpec::caption(12.0),
            ui.palette.text_muted,
        );
        y += 22.0;
        y - origin.y
    }
}

fn toggle_row(
    ui: &mut UiContext,
    y: &mut f32,
    origin_x: f32,
    width: f32,
    key: &str,
    label: &str,
    val: &mut bool,
) -> bool {
    let row_r = Rect::from_min_size(pos2(origin_x, *y), vec2(width, 28.0));
    ui.draw.text(
        pos2(row_r.min.x, row_r.center().y),
        Align2::LEFT_CENTER,
        tr(label),
        FontSpec::body(13.0),
        ui.palette.text_primary,
    );
    let tog_r = Rect::from_min_size(
        pos2(row_r.max.x - 44.0, row_r.min.y + 1.0),
        vec2(44.0, 26.0),
    );
    let changed = ui.toggle(Id::new(key), tog_r, val).changed;
    *y += 34.0;
    changed
}

fn dirs_config_root() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA").map(PathBuf::from)
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    }
}

fn check_github_latest() -> Result<String, String> {
    let out = std::process::Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "8",
            "-H",
            "Accept: application/vnd.github+json",
            "-H",
            "User-Agent: ajazz-ak820-max-gui",
            GITHUB_RELEASE_API,
        ])
        .output()
        .map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("HTTP {}", out.status));
    }
    let val: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())?;
    val.get("tag_name")
        .and_then(|t| t.as_str())
        .map(|s| s.trim_start_matches('v').to_string())
        .ok_or_else(|| "Missing tag_name".to_string())
}

pub fn is_newer_version(latest: &str, current: &str) -> bool {
    let parse = |s: &str| -> Vec<u64> {
        s.trim_start_matches('v')
            .split('.')
            .filter_map(|p| p.parse::<u64>().ok())
            .collect()
    };
    let a = parse(latest);
    let b = parse(current);
    for i in 0..a.len().max(b.len()) {
        let va = *a.get(i).unwrap_or(&0);
        let vb = *b.get(i).unwrap_or(&0);
        if va != vb {
            return va > vb;
        }
    }
    false
}

#[cfg(windows)]
fn apply_launch_at_login(enabled: bool) {
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegDeleteValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER,
        KEY_SET_VALUE, REG_SZ,
    };
    let subkey: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Run\0"
        .encode_utf16()
        .collect();
    let name: Vec<u16> = "AjazzAK820Max\0".encode_utf16().collect();
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            subkey.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        ) == 0
        {
            if enabled {
                if let Ok(exe) = std::env::current_exe() {
                    let cmd = format!("\"{}\" --minimized\0", exe.display());
                    let wide: Vec<u16> = cmd.encode_utf16().collect();
                    let _ = RegSetValueExW(
                        hkey,
                        name.as_ptr(),
                        0,
                        REG_SZ,
                        wide.as_ptr().cast(),
                        (wide.len() * 2) as u32,
                    );
                }
            } else {
                let _ = RegDeleteValueW(hkey, name.as_ptr());
            }
            let _ = RegCloseKey(hkey);
        }
    }
}

#[cfg(not(windows))]
fn apply_launch_at_login(_enabled: bool) {}

static TRAY_SHOW_REQUESTED: AtomicBool = AtomicBool::new(false);
static TRAY_QUIT_REQUESTED: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
mod tray {
    use super::*;
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::mem::{size_of, zeroed};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
    use windows_sys::Win32::UI::Shell::{
        DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass, Shell_NotifyIconW, NIF_ICON,
        NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, DestroyIcon, DestroyMenu,
        GetCursorPos, SetForegroundWindow, ShowWindow, TrackPopupMenu, LR_DEFAULTCOLOR, MF_STRING,
        SW_HIDE, SW_SHOW, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD, TPM_RIGHTBUTTON,
        WM_CONTEXTMENU, WM_LBUTTONDBLCLK, WM_RBUTTONUP, WM_USER,
    };

    const TRAY_UID: u32 = 0x820;
    const SUBCLASS_ID: usize = 0xA820;
    const WM_TRAY: u32 = WM_USER + 42;
    const ID_SHOW: u32 = 1001;
    const ID_QUIT: u32 = 1002;
    const ICON_PNG: &[u8] = include_bytes!("../../assets/icons/ajazz-ak820-max.png");

    static TRAY_HICON: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

    pub fn is_supported() -> bool {
        true
    }

    pub fn take_show_requested() -> bool {
        TRAY_SHOW_REQUESTED.swap(false, Ordering::SeqCst)
    }

    pub fn take_quit_requested() -> bool {
        TRAY_QUIT_REQUESTED.swap(false, Ordering::SeqCst)
    }

    fn hwnd(w: &Window) -> Option<HWND> {
        let h = w.window_handle().ok()?;
        match h.as_raw() {
            RawWindowHandle::Win32(win) => Some(win.hwnd.get() as HWND),
            _ => None,
        }
    }

    pub fn install(w: &Window) -> bool {
        let Some(hw) = hwnd(w) else { return false };
        unsafe {
            let hicon = CreateIconFromResourceEx(
                ICON_PNG.as_ptr(),
                ICON_PNG.len() as u32,
                1,
                0x0003_0000,
                32,
                32,
                LR_DEFAULTCOLOR,
            );
            TRAY_HICON.store(hicon as isize, Ordering::SeqCst);

            let mut nid: NOTIFYICONDATAW = zeroed();
            nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
            nid.hWnd = hw;
            nid.uID = TRAY_UID;
            nid.uFlags = NIF_MESSAGE | NIF_TIP | if !hicon.is_null() { NIF_ICON } else { 0 };
            nid.uCallbackMessage = WM_TRAY;
            nid.hIcon = hicon;
            let tip = "Ajazz AK820 Max\0".encode_utf16().collect::<Vec<u16>>();
            for (i, ch) in tip.iter().take(nid.szTip.len()).enumerate() {
                nid.szTip[i] = *ch;
            }
            let added = Shell_NotifyIconW(NIM_ADD, &nid) != 0;
            if added {
                let _ = SetWindowSubclass(hw, Some(tray_proc), SUBCLASS_ID, 0);
            }
            added
        }
    }

    pub fn remove(w: &Window) {
        if let Some(hw) = hwnd(w) {
            unsafe {
                let mut nid: NOTIFYICONDATAW = zeroed();
                nid.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
                nid.hWnd = hw;
                nid.uID = TRAY_UID;
                let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
                let _ = RemoveWindowSubclass(hw, Some(tray_proc), SUBCLASS_ID);
            }
        }
        let prev = TRAY_HICON.swap(0, Ordering::SeqCst);
        if prev != 0 {
            unsafe {
                let _ = DestroyIcon(prev as _);
            }
        }
    }

    pub fn hide_window(w: &Window) {
        if let Some(hw) = hwnd(w) {
            unsafe {
                let _ = ShowWindow(hw, SW_HIDE);
            }
        }
    }

    pub fn show_window(w: &Window) {
        if let Some(hw) = hwnd(w) {
            unsafe {
                let _ = ShowWindow(hw, SW_SHOW);
                let _ = SetForegroundWindow(hw);
            }
        }
    }

    unsafe extern "system" fn tray_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        _uid_subclass: usize,
        _ref_data: usize,
    ) -> LRESULT {
        if msg == WM_TRAY {
            let ev = (lparam as u32) & 0xFFFF;
            if ev == WM_LBUTTONDBLCLK {
                TRAY_SHOW_REQUESTED.store(true, Ordering::SeqCst);
                let _ = ShowWindow(hwnd, SW_SHOW);
                let _ = SetForegroundWindow(hwnd);
                return 0;
            }
            if ev == WM_RBUTTONUP || ev == WM_CONTEXTMENU {
                let menu = CreatePopupMenu();
                let show_w: Vec<u16> = format!("{}\0", tr("Show")).encode_utf16().collect();
                let quit_w: Vec<u16> = format!("{}\0", tr("Quit")).encode_utf16().collect();
                let _ = AppendMenuW(menu, MF_STRING, ID_SHOW as usize, show_w.as_ptr());
                let _ = AppendMenuW(menu, MF_STRING, ID_QUIT as usize, quit_w.as_ptr());
                let mut pt = POINT { x: 0, y: 0 };
                let _ = GetCursorPos(&mut pt);
                let _ = SetForegroundWindow(hwnd);
                let chosen = TrackPopupMenu(
                    menu,
                    TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD,
                    pt.x,
                    pt.y,
                    0,
                    hwnd,
                    std::ptr::null(),
                );
                let _ = DestroyMenu(menu);
                if chosen == ID_SHOW as i32 {
                    TRAY_SHOW_REQUESTED.store(true, Ordering::SeqCst);
                    let _ = ShowWindow(hwnd, SW_SHOW);
                    let _ = SetForegroundWindow(hwnd);
                } else if chosen == ID_QUIT as i32 {
                    TRAY_QUIT_REQUESTED.store(true, Ordering::SeqCst);
                }
                return 0;
            }
        }
        DefSubclassProc(hwnd, msg, wparam, lparam)
    }
}

#[cfg(not(windows))]
mod tray {
    use super::*;

    pub fn is_supported() -> bool {
        false
    }
    pub fn take_show_requested() -> bool {
        TRAY_SHOW_REQUESTED.swap(false, Ordering::SeqCst)
    }
    pub fn take_quit_requested() -> bool {
        TRAY_QUIT_REQUESTED.swap(false, Ordering::SeqCst)
    }
    pub fn install(_w: &Window) -> bool {
        false
    }
    pub fn remove(_w: &Window) {}
    pub fn hide_window(_w: &Window) {}
    pub fn show_window(w: &Window) {
        w.set_visible(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preferences_deserialize_existing_user_schema() {
        let json = r#"{"reduce":false,"reduce_transparency":false,"appearance":"dark","chinese":false,"tray":true,"auto_update":false}"#;
        let parsed: Preferences = serde_json::from_str(json).expect("parse existing schema");
        assert!(!parsed.reduce);
        assert!(!parsed.reduce_transparency);
        assert_eq!(parsed.appearance, Appearance::Dark);
        assert!(!parsed.chinese);
        assert!(parsed.tray);
        assert!(!parsed.auto_update);
        assert!(!parsed.launch_at_login);
    }

    #[test]
    fn semver_compare_detects_newer_releases() {
        assert!(is_newer_version("v2.5.0", "2.4.0"));
        assert!(is_newer_version("2.4.1", "2.4.0"));
        assert!(!is_newer_version("v2.4.0", "2.4.0"));
        assert!(!is_newer_version("2.3.9", "2.4.0"));
    }

    #[test]
    fn appearance_resolves_system_and_explicit_modes() {
        let mut p = Preferences {
            appearance: Appearance::System,
            ..Default::default()
        };
        assert!(p.resolve_dark(true));
        assert!(!p.resolve_dark(false));
        p.appearance = Appearance::Light;
        assert!(!p.resolve_dark(true));
    }
}
