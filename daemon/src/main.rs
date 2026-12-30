#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

mod ipc;

use ajazz_audio::capture::AudioSource;
use ajazz_audio::reaction::ReactionAnalyzer;
use ajazz_audio::visualizer::{ColorMode, ColorPalette, VisualizerConfig, VisualizerStyle};
use ajazz_audio::{AudioCapture, FFT_SIZE, MusicRenderer, SpectrumAnalyzer};
use ajazz_hid::{AjazzDevice, DeviceError, DeviceStatus, HardwareConnection, PowerState};
use ajazz_rgb::factory::{stream_clock, FactoryPreview};
use ajazz_rgb::color::{Color, PaletteColor};
use ajazz_rgb::effects::{Direction, EffectMode, EffectSettings};
#[cfg(not(target_os = "windows"))]
use ajazz_rgb::layout::find_key_by_evdev_code;
#[cfg(target_os = "windows")]
use ajazz_rgb::layout::find_key_by_windows_scancode;
use ajazz_rgb::layout::{find_key_by_name, KeyDef, KEYS, TOTAL_LEDS};
use ajazz_rgb::storage::PersistentConfig;
use ajazz_rgb::typing::{TypingEngine, TypingMode};
use clap::Parser;
#[cfg(unix)]
use ipc::default_socket_path;
#[cfg(windows)]
use ipc::default_pipe_name;
use ipc::{DaemonRequest, DaemonResponse};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
#[cfg(unix)]
use tokio::net::UnixListener;
use tokio::sync::Mutex;
use tracing::{error, info, warn};

#[derive(Parser, Debug)]
#[command(name = "ak820d", version = env!("CARGO_PKG_VERSION"), about = "Ajazz AK820 Max cross-platform background driver daemon")]
struct Args {
    #[arg(short, long, help = "Custom IPC socket path (Unix) or named pipe path (Windows)")]
    socket: Option<PathBuf>,

    #[arg(short, long, help = "Preferred connection mode: wired, 2.4g, bluetooth, auto")]
    mode: Option<String>,

    #[arg(short, long, help = "Enable verbose debug logging")]
    verbose: bool,
}

#[cfg(not(target_os = "windows"))]
#[repr(C)]
#[derive(Debug, Copy, Clone)]
struct LinuxInputEvent {
    tv_sec: libc::time_t,
    tv_usec: libc::suseconds_t,
    type_: u16,
    code: u16,
    value: i32,
}

#[cfg(not(target_os = "windows"))]
fn find_keyboard_evdev_path() -> Option<PathBuf> {
    let direct_candidates = [
        "/dev/input/by-id/usb-BY_Tech_Gaming_Keyboard-event-kbd",
        "/dev/input/by-id/usb-BY_Tech_Gaming_Keyboard-if01-event-kbd",
    ];
    for p in direct_candidates {
        let path = PathBuf::from(p);
        if path.exists() {
            return Some(path);
        }
    }

    if let Ok(entries) = std::fs::read_dir("/dev/input/by-id") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.contains("event-kbd") && (name.contains("BY_Tech") || name.contains("Gaming_Keyboard") || name.contains("AK820")) {
                return Some(entry.path());
            }
        }
    }

    if let Ok(entries) = std::fs::read_dir("/dev/input") {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with("event") {
                let path = entry.path();
                if let Ok(file) = std::fs::File::open(&path) {
                    use std::os::unix::io::AsRawFd;
                    let fd = file.as_raw_fd();
                    let mut name_buf = [0u8; 256];
                    const EVIOCGNAME_256: libc::c_ulong = 0x81004506;
                    let res = unsafe { libc::ioctl(fd, EVIOCGNAME_256, name_buf.as_mut_ptr()) };
                    if res > 0 {
                        let dev_name = String::from_utf8_lossy(&name_buf[..res as usize]);
                        if dev_name.contains("Gaming Keyboard") || dev_name.contains("AK820") || dev_name.contains("BY Tech") {
                            return Some(path);
                        }
                    }
                }
            }
        }
    }

    None
}

#[cfg(target_os = "windows")]
mod win_input {
    use super::*;
    use std::cell::RefCell;
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::UI::Input::{
        GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE,
        RAWINPUTHEADER, RIDEV_INPUTSINK, RID_INPUT, RIM_TYPEKEYBOARD,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetMessageW,
        PostMessageW, PostQuitMessage, RegisterClassW, TranslateMessage, HWND_MESSAGE, MSG,
        RI_KEY_BREAK, RI_KEY_E0, WM_CLOSE, WM_DESTROY, WM_INPUT, WNDCLASSW,
    };

    thread_local! {
        static ENGINE_TLS: RefCell<Option<Arc<parking_lot::Mutex<TypingEngine>>>> = const { RefCell::new(None) };
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_INPUT => {
                let mut size = std::mem::size_of::<RAWINPUT>() as u32;
                let mut raw: RAWINPUT = std::mem::zeroed();
                let header_size = std::mem::size_of::<RAWINPUTHEADER>() as u32;
                let res = GetRawInputData(
                    lparam as HRAWINPUT,
                    RID_INPUT,
                    (&mut raw as *mut RAWINPUT).cast(),
                    &mut size,
                    header_size,
                );
                if res != u32::MAX && raw.header.dwType == RIM_TYPEKEYBOARD {
                    let kb = raw.data.keyboard;
                    let is_break = (kb.Flags & RI_KEY_BREAK as u16) != 0;
                    if !is_break {
                        let is_e0 = (kb.Flags & RI_KEY_E0 as u16) != 0;
                        if let Some(key) = find_key_by_windows_scancode(kb.MakeCode, is_e0, kb.VKey) {
                            ENGINE_TLS.with(|cell| {
                                if let Some(ref eng) = *cell.borrow() {
                                    eng.lock().on_key_down(
                                        key.hw_idx,
                                        key.row,
                                        key.col,
                                        key.rect.center_x(),
                                        key.rect.center_y(),
                                    );
                                }
                            });
                        }
                    }
                }
                DefWindowProcW(hwnd, msg, wparam, lparam)
            }
            WM_CLOSE => {
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    pub fn run_raw_input_loop(
        active_input: Arc<AtomicBool>,
        engine_input: Arc<parking_lot::Mutex<TypingEngine>>,
        hwnd_store: Arc<AtomicIsize>,
        ready: std::sync::mpsc::Sender<std::io::Result<()>>,
    ) {
        info!("Daemon Windows Raw Input keyboard listener thread started");
        ENGINE_TLS.with(|cell| {
            *cell.borrow_mut() = Some(engine_input);
        });

        let class_name: Vec<u16> = "AjazzAk820RawInputSink\0".encode_utf16().collect();
        let hinstance = unsafe { GetModuleHandleW(null()) };

        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinstance,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: class_name.as_ptr(),
        };
        unsafe {
            RegisterClassW(&wc);
        }

        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                class_name.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                hinstance,
                null(),
            )
        };

        if hwnd.is_null() {
            let _ = ready.send(Err(std::io::Error::last_os_error()));
            ENGINE_TLS.with(|cell| {
                *cell.borrow_mut() = None;
            });
            return;
        }

        let rid = RAWINPUTDEVICE {
            usUsagePage: 0x01,
            usUsage: 0x06,
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        };
        if unsafe { RegisterRawInputDevices(&rid, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32) } == 0 {
            let _ = ready.send(Err(std::io::Error::last_os_error()));
            unsafe {
                DestroyWindow(hwnd);
            }
            return;
        }
        hwnd_store.store(hwnd as isize, Ordering::SeqCst);
        let _ = ready.send(Ok(()));
        info!("Registered global Windows Raw Input keyboard sink (RIDEV_INPUTSINK)");

        let mut msg: MSG = unsafe { std::mem::zeroed() };
        while active_input.load(Ordering::SeqCst) {
            let ret = unsafe { GetMessageW(&mut msg, null_mut(), 0, 0) };
            if ret <= 0 {
                break;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        hwnd_store.store(0, Ordering::SeqCst);
        ENGINE_TLS.with(|cell| {
            *cell.borrow_mut() = None;
        });
        info!("Daemon Windows Raw Input keyboard listener thread exited");
    }

    pub fn stop_raw_input_loop(hwnd_store: &AtomicIsize) {
        let raw = hwnd_store.swap(0, Ordering::SeqCst);
        if raw != 0 {
            unsafe {
                PostMessageW(raw as HWND, WM_CLOSE, 0, 0);
            }
        }
    }
}

struct MusicFrame {
    dynamics: ajazz_audio::spectrum::Dynamics,
    colors: [Color; TOTAL_LEDS],
    levels: [f32; ajazz_audio::AUDIO_BANDS],
    bass: f32,
    beat: bool,
}

const LIGHTING_STATE_COLOR_SAMPLES: usize = 64;

fn canvas_colors_to_frame(colors: &[String]) -> [Color; TOTAL_LEDS] {
    let mut frame = [Color::BLACK; TOTAL_LEDS];
    for (i, hex) in colors.iter().enumerate() {
        if i < TOTAL_LEDS {
            if let Ok(c) = Color::from_str(hex) {
                frame[i] = c;
            }
        }
    }
    frame
}

fn frame_peak_intensity(colors: &[Color]) -> f32 {
    colors
        .iter()
        .map(|c| c.r.max(c.g).max(c.b) as f32 / 255.0)
        .fold(0.0, f32::max)
        .clamp(0.0, 1.0)
}

fn sample_lighting_frame(frame: &[Color; TOTAL_LEDS]) -> Vec<Color> {
    let (min_x, max_x) = KEYS
        .iter()
        .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), key| {
            let cx = key.rect.center_x();
            (lo.min(cx), hi.max(cx))
        });
    let span = (max_x - min_x).max(1.0);
    let sigma = 22.0f32;
    (0..LIGHTING_STATE_COLOR_SAMPLES)
        .map(|index| {
            let target_x =
                min_x + span * (index as f32 / (LIGHTING_STATE_COLOR_SAMPLES - 1) as f32);
            let mut sum_r = 0.0f32;
            let mut sum_g = 0.0f32;
            let mut sum_b = 0.0f32;
            let mut sum_w = 0.0f32;
            for key in KEYS {
                let color = frame.get(key.hw_idx).copied().unwrap_or(Color::BLACK);
                let dx = (key.rect.center_x() - target_x) / sigma;
                let spatial_w = (-dx * dx).exp();
                if spatial_w < 0.01 {
                    continue;
                }
                let peak = color.r.max(color.g).max(color.b) as f32 / 255.0;
                let weight = spatial_w * (0.08 + peak);
                sum_r += color.r as f32 * weight;
                sum_g += color.g as f32 * weight;
                sum_b += color.b as f32 * weight;
                sum_w += weight;
            }
            if sum_w <= f32::EPSILON {
                Color::BLACK
            } else {
                Color::new(
                    (sum_r / sum_w).round().clamp(0.0, 255.0) as u8,
                    (sum_g / sum_w).round().clamp(0.0, 255.0) as u8,
                    (sum_b / sum_w).round().clamp(0.0, 255.0) as u8,
                )
            }
        })
        .collect()
}

#[cfg(not(target_os = "windows"))]
fn spawn_evdev_listener(
    active_input: Arc<AtomicBool>,
    mut on_key: impl FnMut(&'static KeyDef) + Send + 'static,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        info!("Daemon evdev keyboard input listener thread started");
        let mut last_open_error_path: Option<PathBuf> = None;
        while active_input.load(Ordering::SeqCst) {
            let path = match find_keyboard_evdev_path() {
                Some(p) => p,
                None => {
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                }
            };

            let cpath = match std::ffi::CString::new(path.to_string_lossy().as_bytes()) {
                Ok(c) => c,
                Err(_) => {
                    std::thread::sleep(Duration::from_millis(500));
                    continue;
                }
            };

            let fd = unsafe { libc::open(cpath.as_ptr(), libc::O_RDONLY | libc::O_NONBLOCK) };
            if fd < 0 {
                if last_open_error_path.as_ref() != Some(&path) {
                    warn!(
                        "Cannot read keyboard input {}: {}. Check the installed udev input access rule.",
                        path.display(),
                        std::io::Error::last_os_error()
                    );
                    last_open_error_path = Some(path);
                }
                std::thread::sleep(Duration::from_millis(500));
                continue;
            }

            last_open_error_path = None;
            info!("Connected evdev input stream to {}", path.display());

            let mut pollfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };

            let event_size = std::mem::size_of::<LinuxInputEvent>();
            let mut ev_buf = [0u8; 24];

            while active_input.load(Ordering::SeqCst) {
                let poll_res = unsafe { libc::poll(&mut pollfd, 1, 100) };
                if poll_res > 0 && (pollfd.revents & libc::POLLIN) != 0 {
                    loop {
                        let n = unsafe {
                            libc::read(fd, ev_buf.as_mut_ptr() as *mut libc::c_void, event_size)
                        };
                        if n as usize == event_size {
                            let ev: LinuxInputEvent = unsafe {
                                std::ptr::read_unaligned(ev_buf.as_ptr() as *const LinuxInputEvent)
                            };
                            if ev.type_ == 1 && (ev.value == 1 || ev.value == 2) {
                                if let Some(key) = find_key_by_evdev_code(ev.code) {
                                    on_key(key);
                                }
                            }
                        } else {
                            break;
                        }
                    }
                } else if poll_res < 0 {
                    break;
                }
            }

            unsafe {
                libc::close(fd);
            }
        }
        info!("Daemon evdev keyboard input listener thread exited");
    })
}

// Keep the USB live mode open across slider changes and Storm/Scroll switches.
// Dropping the sender wakes the renderer and joins it before any other mode writes.
struct FactoryStream {
    settings: std::sync::mpsc::Sender<EffectSettings>,
    worker: std::thread::JoinHandle<()>,
}

impl FactoryStream {
    fn start(dev: Arc<AjazzDevice>, mut settings: EffectSettings, snapshot: Arc<parking_lot::RwLock<[Color; TOTAL_LEDS]>>) -> anyhow::Result<Self> {
        let mut renderer = FactoryPreview::default();
        dev.enter_live_music_mode()?;
        dev.send_live_frame(&renderer.frame(&settings, stream_clock()))?;

        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            let mut last_sent: Option<[Color; TOTAL_LEDS]> = None;
            let mut last_hid_send = Instant::now();
            loop {
                match rx.recv_timeout(Duration::from_millis(16)) {
                    Ok(next) => settings = rx.try_iter().last().unwrap_or(next),
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                }
                let frame = renderer.frame(&settings, stream_clock());
                *snapshot.write() = frame;
                if last_sent.as_ref() != Some(&frame) || last_hid_send.elapsed() >= Duration::from_millis(500) {
                    if let Err(e) = dev.send_live_frame(&frame) {
                        warn!("Stopped {} lighting stream: {e}", settings.mode.name());
                        break;
                    }
                    last_sent = Some(frame);
                    last_hid_send = Instant::now();
                }
            }
        });
        Ok(Self { settings: tx, worker })
    }
}

struct DaemonState {
    factory_stream: Option<FactoryStream>,
    lighting_preview: Arc<parking_lot::Mutex<FactoryPreview>>,
    reactive_preview_active: Arc<AtomicBool>,
    reactive_preview_handle: Option<std::thread::JoinHandle<()>>,
    music_frame: Arc<parking_lot::RwLock<Option<MusicFrame>>>,
    device: Option<Arc<AjazzDevice>>,
    preferred_mode: Option<HardwareConnection>,
    devnode_override: Option<String>,
    music_active: Arc<AtomicBool>,
    music_handle: Option<std::thread::JoinHandle<()>>,
    music_hid_handle: Option<std::thread::JoinHandle<()>>,
    music_config: Arc<parking_lot::RwLock<VisualizerConfig>>,
    music_source: Arc<parking_lot::RwLock<AudioSource>>,
    music_action_trigger: Arc<std::sync::atomic::AtomicUsize>,
    custom_active: Arc<AtomicBool>,
    custom_hid_handle: Option<std::thread::JoinHandle<()>>,
    custom_matrix: Arc<parking_lot::RwLock<[Color; TOTAL_LEDS]>>,
    custom_brightness: Arc<std::sync::atomic::AtomicU8>,
    custom_notify: Arc<parking_lot::Condvar>,
    custom_lock: Arc<parking_lot::Mutex<()>>,
    typing_active: Arc<AtomicBool>,
    typing_handle: Option<std::thread::JoinHandle<()>>,
    typing_input_handle: Option<std::thread::JoinHandle<()>>,
    typing_engine: Arc<parking_lot::Mutex<TypingEngine>>,
    typing_brightness: Arc<std::sync::atomic::AtomicU8>,
    typing_notify: Arc<(parking_lot::Mutex<()>, parking_lot::Condvar)>,
    typing_hwnd: Arc<AtomicIsize>,
    cached_canvas: Option<(Vec<String>, [Color; TOTAL_LEDS])>,
    last_settings: EffectSettings,
    persistent_config: PersistentConfig,
    lighting_frame: Arc<parking_lot::RwLock<[Color; TOTAL_LEDS]>>,
    visualizer_client: Arc<AtomicBool>,
    visualizer_mode: String,
    panel_enabled: bool,
    persist: bool,
}

impl DaemonState {
    fn new(preferred_mode: Option<HardwareConnection>) -> Self {
        Self::with_config(preferred_mode, PersistentConfig::load(), true)
    }

    #[cfg(test)]
    fn for_test() -> Self {
        Self::with_config(None, PersistentConfig::default(), false)
    }

    fn with_config(
        preferred_mode: Option<HardwareConnection>,
        cfg: PersistentConfig,
        persist: bool,
    ) -> Self {
        let last_settings = EffectSettings::from(cfg.lighting.clone());
        let custom_mat = canvas_colors_to_frame(&cfg.canvas.colors);
        let custom_bri = cfg.canvas.brightness;
        let visualizer_mode = cfg.panel_visualizer_mode.clone();
        let panel_enabled = cfg.panel_visualizer_enabled;

        Self {
            device: None,
            factory_stream: None,
            lighting_preview: Arc::new(parking_lot::Mutex::new(FactoryPreview::default())),
            reactive_preview_active: Arc::new(AtomicBool::new(false)),
            reactive_preview_handle: None,
            preferred_mode,
            devnode_override: None,
            music_active: Arc::new(AtomicBool::new(false)),
            music_frame: Arc::new(parking_lot::RwLock::new(None)),
            music_handle: None,
            music_hid_handle: None,
            music_config: Arc::new(parking_lot::RwLock::new(VisualizerConfig::default())),
            music_source: Arc::new(parking_lot::RwLock::new(AudioSource::SystemLoopback)),
            music_action_trigger: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            custom_active: Arc::new(AtomicBool::new(false)),
            custom_hid_handle: None,
            custom_matrix: Arc::new(parking_lot::RwLock::new(custom_mat)),
            custom_brightness: Arc::new(std::sync::atomic::AtomicU8::new(custom_bri)),
            custom_notify: Arc::new(parking_lot::Condvar::new()),
            custom_lock: Arc::new(parking_lot::Mutex::new(())),
            typing_active: Arc::new(AtomicBool::new(false)),
            typing_handle: None,
            typing_input_handle: None,
            typing_engine: Arc::new(parking_lot::Mutex::new(TypingEngine::new(TypingMode::RandomGradientSplash))),
            typing_brightness: Arc::new(std::sync::atomic::AtomicU8::new(5)),
            typing_notify: Arc::new((parking_lot::Mutex::new(()), parking_lot::Condvar::new())),
            typing_hwnd: Arc::new(AtomicIsize::new(0)),
            cached_canvas: None,
            last_settings,
            persistent_config: cfg,
            lighting_frame: Arc::new(parking_lot::RwLock::new([Color::BLACK; TOTAL_LEDS])),
            visualizer_client: Arc::new(AtomicBool::new(false)),
            visualizer_mode,
            panel_enabled,
            persist,
        }
    }

    fn save_config(&self) {
        if self.persist {
            let _ = self.persistent_config.save();
        }
    }

    fn ensure_device(&mut self) -> Result<Arc<AjazzDevice>, DeviceError> {
        // If device exists, check if still alive
        if let Some(ref dev) = self.device {
            if dev.status().is_ok() {
                return Ok(Arc::clone(dev));
            }
            warn!("Current device link unresponsive; re-probing connection modes...");
            self.device = None;
        }

        let dev = Arc::new(AjazzDevice::open_with_preference(
            self.preferred_mode,
            self.devnode_override.as_deref(),
        )?);
        info!(
            "Active keyboard connected: {} ({}, mode: {:?})",
            dev.info().device_name,
            dev.info().devnode,
            dev.connection_mode()
        );
        self.device = Some(Arc::clone(&dev));
        Ok(dev)
    }

    fn set_mode_preference(&mut self, mode_str: &str, dev_override: Option<String>) {
        self.devnode_override = dev_override;
        self.preferred_mode = match mode_str.to_lowercase().as_str() {
            "auto" => None,
            s => HardwareConnection::from_str_case(s),
        };
        // Invalidate current device to reconnect under new preference
        self.device = None;
    }

    fn stop_music(&mut self) {
        if self.music_active.swap(false, Ordering::SeqCst) {
            info!("Stopping background music visualization");
            if let Some(handle) = self.music_handle.take() {
                let _ = handle.join();
            }
            if let Some(hid_handle) = self.music_hid_handle.take() {
                let _ = hid_handle.join();
            }
        }
    }

    fn stop_custom(&mut self) {
        if self.custom_active.swap(false, Ordering::SeqCst) {
            info!("Stopping background custom matrix live stream");
            self.custom_notify.notify_all();
            if let Some(h) = self.custom_hid_handle.take() {
                let _ = h.join();
            }
        }
    }

    fn canvas_frame(&mut self) -> [Color; TOTAL_LEDS] {
        let colors = &self.persistent_config.canvas.colors;
        if let Some((ref cached_src, ref cached_frame)) = self.cached_canvas {
            if cached_src == colors {
                return *cached_frame;
            }
        }
        let parsed = canvas_colors_to_frame(colors);
        self.cached_canvas = Some((colors.clone(), parsed));
        parsed
    }

    fn stop_typing(&mut self) {
        if self.typing_active.swap(false, Ordering::SeqCst) {
            info!("Stopping background interactive typing stream");
            #[cfg(target_os = "windows")]
            win_input::stop_raw_input_loop(&self.typing_hwnd);
            self.typing_notify.1.notify_all();
            if let Some(h) = self.typing_handle.take() {
                let _ = h.join();
            }
            if let Some(ih) = self.typing_input_handle.take() {
                let _ = ih.join();
            }
        }
    }

    fn stop_factory_stream(&mut self) {
        if let Some(stream) = self.factory_stream.take() {
            drop(stream.settings);
            let _ = stream.worker.join();
        }
    }

    fn stop_reactive_preview(&mut self) {
        if self.reactive_preview_active.swap(false, Ordering::SeqCst) {
            if let Some(handle) = self.reactive_preview_handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn stop_all_streaming(&mut self) {
        self.stop_factory_stream();
        self.stop_music();
        self.stop_custom();
        self.stop_typing();
        self.stop_reactive_preview();
    }

    fn ensure_reactive_preview_listener(&mut self, mode: EffectMode) {
        #[cfg(not(target_os = "windows"))]
        {
            if !mode.is_typing_reactive() || mode.to_typing_mode().is_some() {
                self.stop_reactive_preview();
                return;
            }
            if self.reactive_preview_active.load(Ordering::SeqCst) {
                return;
            }
            self.reactive_preview_active.store(true, Ordering::SeqCst);
            let active = Arc::clone(&self.reactive_preview_active);
            let preview = Arc::clone(&self.lighting_preview);
            let current_mode = mode;
            self.reactive_preview_handle = Some(spawn_evdev_listener(active, move |key| {
                preview.lock().press(current_mode, key, stream_clock());
            }));
        }
        #[cfg(target_os = "windows")]
        let _ = mode;
    }

    fn apply_effect(&mut self, settings: &EffectSettings) -> anyhow::Result<()> {
        if let Some(mode) = settings.mode.to_typing_mode() {
            return self.start_typing_stream(mode, settings.brightness);
        }
        if settings.mode.needs_factory_stream() {
            if let Some(stream) = &self.factory_stream {
                if stream.settings.send(settings.clone()).is_ok() {
                    return Ok(());
                }
            }
            self.stop_all_streaming();
            let dev = self.ensure_device()?;
            self.factory_stream = Some(FactoryStream::start(dev, settings.clone(), Arc::clone(&self.lighting_frame))?);
            return Ok(());
        }
        self.stop_all_streaming();
        self.ensure_device()?.set_lighting(settings)?;
        self.ensure_reactive_preview_listener(settings.mode);
        Ok(())
    }

    fn start_typing_stream(&mut self, mode: TypingMode, brightness: u8) -> anyhow::Result<()> {
        if self.typing_active.load(Ordering::SeqCst) {
            self.typing_engine.lock().set_mode(mode);
            self.typing_brightness.store(brightness, Ordering::Relaxed);
            self.typing_notify.1.notify_all();
            return Ok(());
        }

        self.stop_all_streaming();

        let dev = self.ensure_device()?;
        dev.enter_live_music_mode()?;
        dev.send_live_frame(&[Color::BLACK; TOTAL_LEDS])?;

        self.typing_engine.lock().set_mode(mode);
        self.typing_brightness.store(brightness, Ordering::Relaxed);
        self.typing_active.store(true, Ordering::SeqCst);

        let active_render = Arc::clone(&self.typing_active);
        let active_input = Arc::clone(&self.typing_active);
        let engine_render = Arc::clone(&self.typing_engine);
        let engine_input = Arc::clone(&self.typing_engine);
        let bri_arc = Arc::clone(&self.typing_brightness);
        let frame_snapshot = Arc::clone(&self.lighting_frame);
        let dev_clone = Arc::clone(&dev);

        // 1. OS keyboard input listener thread (evdev on Linux, Raw Input on Windows)
        let hwnd_store = Arc::clone(&self.typing_hwnd);
        #[cfg(target_os = "windows")]
        let input_handle = {
            let (ready, rx) = std::sync::mpsc::channel();
            let handle = std::thread::spawn(move || {
                win_input::run_raw_input_loop(active_input, engine_input, hwnd_store, ready);
            });
            if let Err(e) = rx
                .recv()
                .unwrap_or_else(|_| Err(std::io::Error::other("Input thread exited")))
            {
                self.typing_active.store(false, Ordering::SeqCst);
                let _ = handle.join();
                anyhow::bail!("Could not start Windows keyboard input: {e}");
            }
            handle
        };

        #[cfg(not(target_os = "windows"))]
        let input_handle = {
            let _ = hwnd_store;
            let notify_input = Arc::clone(&self.typing_notify);
            spawn_evdev_listener(active_input, move |key| {
                engine_input.lock().on_key_down(
                    key.hw_idx,
                    key.row,
                    key.col,
                    key.rect.center_x(),
                    key.rect.center_y(),
                );
                notify_input.1.notify_all();
            })
        };

        // 2. High-speed 60 FPS live frame renderer thread (sleeps efficiently when idle)
        let notify_render = Arc::clone(&self.typing_notify);
        let render_handle = std::thread::spawn(move || {
            info!("Daemon Interactive Typing live stream thread active (60 FPS)");
            let mut last_instant = Instant::now();
            let mut last_sent: Option<[Color; TOTAL_LEDS]> = None;
            let mut last_hid_send = Instant::now();

            while active_render.load(Ordering::SeqCst) {
                let now = Instant::now();
                let dt = now.duration_since(last_instant).as_secs_f32().clamp(0.001, 0.05);
                last_instant = now;

                let (frame, is_idle) = {
                    let mut eng = engine_render.lock();
                    let rendered = eng.update(dt);
                    let bri = bri_arc.load(Ordering::Relaxed).clamp(1, 5) as f32 / 5.0;
                    let mut scaled = [Color::BLACK; TOTAL_LEDS];
                    for i in 0..TOTAL_LEDS {
                        scaled[i] = rendered[i].scale(bri);
                    }
                    (scaled, eng.is_idle())
                };

                let changed = last_sent.as_ref() != Some(&frame);
                if changed {
                    *frame_snapshot.write() = frame;
                }
                if changed || last_hid_send.elapsed() >= Duration::from_millis(500) {
                    let _ = dev_clone.send_live_frame(&frame);
                    last_sent = Some(frame);
                    last_hid_send = Instant::now();
                }

                if is_idle && cfg!(not(target_os = "windows")) {
                    let mut guard = notify_render.0.lock();
                    notify_render.1.wait_for(&mut guard, Duration::from_millis(250));
                    last_instant = Instant::now() - Duration::from_millis(16);
                } else {
                    let frame_dur = Duration::from_millis(16);
                    let elapsed = now.elapsed();
                    if elapsed < frame_dur {
                        let mut guard = notify_render.0.lock();
                        notify_render.1.wait_for(&mut guard, frame_dur - elapsed);
                    }
                }
            }
            info!("Daemon Interactive Typing live stream thread stopped cleanly");
        });

        self.typing_handle = Some(render_handle);
        self.typing_input_handle = Some(input_handle);
        Ok(())
    }

    fn start_custom_stream(&mut self) {
        if self.custom_active.load(Ordering::SeqCst) {
            return;
        }
        self.stop_factory_stream();
        self.stop_music();
        self.stop_typing();

        let dev = match self.ensure_device() {
            Ok(d) => d,
            Err(e) => {
                warn!("Cannot start custom stream without active device: {}", e);
                return;
            }
        };

        if let Err(e) = dev.enter_live_music_mode() {
            warn!("Warning initializing live frame mode for custom canvas: {}", e);
        }

        self.custom_active.store(true, Ordering::SeqCst);
        let active = Arc::clone(&self.custom_active);
        let matrix_arc = Arc::clone(&self.custom_matrix);
        let bri_arc = Arc::clone(&self.custom_brightness);
        let frame_snapshot = Arc::clone(&self.lighting_frame);
        let notify = Arc::clone(&self.custom_notify);
        let lock = Arc::clone(&self.custom_lock);
        let dev_clone = Arc::clone(&dev);

        let handle = std::thread::spawn(move || {
            info!("Daemon Custom Canvas live stream thread active");
            let mut last_sent: Option<[Color; TOTAL_LEDS]> = None;
            let mut last_hid_send = Instant::now();
            while active.load(Ordering::SeqCst) {
                let frame = {
                    let m = matrix_arc.read();
                    let bri = bri_arc.load(Ordering::Relaxed).clamp(1, 5) as f32 / 5.0;
                    let mut scaled = [Color::BLACK; TOTAL_LEDS];
                    for i in 0..TOTAL_LEDS {
                        scaled[i] = m[i].scale(bri);
                    }
                    scaled
                };

                let changed = last_sent.as_ref() != Some(&frame);
                if changed {
                    *frame_snapshot.write() = frame;
                }
                if changed || last_hid_send.elapsed() >= Duration::from_millis(500) {
                    let _ = dev_clone.send_live_frame(&frame);
                    last_sent = Some(frame);
                    last_hid_send = Instant::now();
                }

                // Wake immediately on matrix edits, or send periodic keepalive every 500ms
                let mut guard = lock.lock();
                notify.wait_for(&mut guard, Duration::from_millis(500));
            }
            info!("Daemon Custom Canvas live stream thread stopped cleanly");
        });

        self.custom_hid_handle = Some(handle);
    }

    fn restore_lighting(&mut self) -> anyhow::Result<()> {
        self.apply_effect(&self.last_settings.clone())
    }

    fn apply_saved_state(&mut self) {
        let cat = self.persistent_config.active_category.clone();
        if cat == "canvas" || self.persistent_config.canvas.is_active {
            info!("Restoring saved Custom Canvas lighting on hardware...");
            *self.custom_matrix.write() = canvas_colors_to_frame(&self.persistent_config.canvas.colors);
            self.custom_brightness.store(self.persistent_config.canvas.brightness, Ordering::Relaxed);
            self.start_custom_stream();
        } else {
            // Use the last lighting effect until audio is explicitly started.
            if let Err(e) = self.restore_lighting() {
                warn!("Could not restore lighting: {e}");
            }
        }

    }
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    #[cfg(target_os = "windows")]
    unsafe {
        windows_sys::Win32::System::Console::AttachConsole(
            windows_sys::Win32::System::Console::ATTACH_PARENT_PROCESS,
        );
    }

    let args = Args::parse();

    let env_filter = if args.verbose { "debug" } else { "info" };
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new(env_filter)),
        )
        .init();

    info!("Starting Ajazz AK820 Max userspace driver daemon");

    let pref_mode = args.mode.as_deref().and_then(HardwareConnection::from_str_case);
    let state = Arc::new(Mutex::new(DaemonState::new(pref_mode)));

    #[cfg(unix)]
    let socket_path = args.socket.unwrap_or_else(default_socket_path);
    #[cfg(unix)]
    if socket_path.exists() {
        let _ = std::fs::remove_file(&socket_path);
    }
    #[cfg(unix)]
    if let Some(parent) = socket_path.parent() {
        std::fs::create_dir_all(parent)?;
    }

    #[cfg(unix)]
    let listener = {
        let l = UnixListener::bind(&socket_path)?;
        info!("Daemon listening on Unix socket: {}", socket_path.display());
        l
    };

    #[cfg(windows)]
    let pipe_name = args
        .socket
        .as_ref()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(default_pipe_name);
    #[cfg(windows)]
    let mut server = {
        use tokio::net::windows::named_pipe::ServerOptions;
        let s = ServerOptions::new().first_pipe_instance(true).create(&pipe_name)?;
        info!("Daemon listening on Windows Named Pipe: {}", pipe_name);
        s
    };

    // Try initial connection
    {
        let mut st = state.lock().await;
        match st.ensure_device() {
            Ok(dev) => {
                info!(
                    "Connected to device: {} ({:?})",
                    dev.info().device_name,
                    dev.connection_mode()
                );
                st.apply_saved_state();
            }
            Err(e) => warn!("Initial device connection failed: {}. Will retry on demand.", e),
        }
    }

    let state_clone = Arc::clone(&state);

    tokio::select! {
        _ = tokio::signal::ctrl_c() => {
            info!("Received shutdown signal (Ctrl+C)");
        }
        _ = async {
            #[cfg(unix)]
            loop {
                match listener.accept().await {
                    Ok((stream, _)) => {
                        let st_ref = Arc::clone(&state_clone);
                        tokio::spawn(async move {
                            if let Err(e) = handle_client(stream, st_ref).await {
                                error!("Error handling client request: {}", e);
                            }
                        });
                    }
                    Err(e) => {
                        error!("Accept error: {}", e);
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            }
            #[cfg(windows)]
            loop {
                use tokio::net::windows::named_pipe::ServerOptions;
                match server.connect().await {
                    Ok(()) => {
                        let next = match ServerOptions::new().create(&pipe_name) {
                            Ok(n) => n,
                            Err(e) => {
                                error!("Named pipe re-create error: {}", e);
                                tokio::time::sleep(Duration::from_millis(100)).await;
                                break;
                            }
                        };
                        let connected = std::mem::replace(&mut server, next);
                        let st_ref = Arc::clone(&state_clone);
                        tokio::spawn(async move {
                            if let Err(e) = handle_client(connected, st_ref).await {
                                error!("Error handling client request: {}", e);
                            }
                        });
                    }
                    Err(e) => {
                        error!("Named pipe accept error: {}", e);
                        tokio::time::sleep(Duration::from_millis(100)).await;
                    }
                }
            }
        } => {}
    }

    info!("Cleaning up daemon resources");
    let mut st = state.lock().await;
    st.stop_all_streaming();
    #[cfg(unix)]
    let _ = std::fs::remove_file(&socket_path);
    info!("Daemon terminated gracefully");

    Ok(())
}

async fn handle_client<S>(
    stream: S,
    state: Arc<Mutex<DaemonState>>,
) -> anyhow::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let (reader, mut writer) = tokio::io::split(stream);
    let mut lines = BufReader::new(reader).lines();
    let mut write_buf = Vec::with_capacity(2048);

    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }

        let resp = match serde_json::from_str::<DaemonRequest>(&line) {
            Ok(req) => process_request(req, &state).await,
            Err(e) => DaemonResponse::Error {
                message: format!("Malformed JSON request: {}", e),
            },
        };

        write_buf.clear();
        serde_json::to_writer(&mut write_buf, &resp)?;
        write_buf.push(b'\n');
        writer.write_all(&write_buf).await?;
    }

    Ok(())
}

async fn process_request(req: DaemonRequest, state: &Arc<Mutex<DaemonState>>) -> DaemonResponse {
    let mut st = state.lock().await;

    match req {
        DaemonRequest::Ping => DaemonResponse::Pong,

        DaemonRequest::GetMusicFrame => {
            if st.music_active.load(Ordering::SeqCst) {
                if let Some(frame) = st.music_frame.read().as_ref() {
                    return DaemonResponse::MusicFrame {
                        colors: frame.colors.to_vec(),
                        levels: frame.levels,
                        bass: frame.bass,
                        beat: frame.beat,
                        dynamics: frame.dynamics,
                    };
                }
            }
            DaemonResponse::Error { message: "No active music frame".into() }
        }

        DaemonRequest::GetLightingState => {
            let music_active = st.music_active.load(Ordering::SeqCst);
            let custom_active = st.custom_active.load(Ordering::SeqCst);
            let typing_active = st.typing_active.load(Ordering::SeqCst);
            let factory_active = st
                .factory_stream
                .as_ref()
                .is_some_and(|stream| !stream.worker.is_finished());
            let streamed = music_active || custom_active || typing_active || factory_active;
            let mut frame_colors = Vec::with_capacity(LIGHTING_STATE_COLOR_SAMPLES);
            let mut audio_levels = vec![0.0; ajazz_audio::AUDIO_BANDS];
            let mut intensity = 0.0f32;
            let mut beat = false;
            let visualizer = if st.visualizer_mode.is_empty() {
                "Chaos".to_string()
            } else {
                st.visualizer_mode.clone()
            };
            let effect = if music_active {
                if let Some(frame) = st.music_frame.read().as_ref() {
                    intensity = frame.levels.iter().copied().fold(0.0, f32::max).clamp(0.0, 1.0);
                    beat = frame.beat;
                    audio_levels.copy_from_slice(&frame.levels);
                    frame_colors = sample_lighting_frame(&frame.colors);
                }
                "music".to_string()
            } else {
                let mode = st.persistent_config.lighting.mode;
                if streamed {
                    let frame = st.lighting_frame.read();
                    frame_colors = sample_lighting_frame(&frame);
                    intensity = frame_peak_intensity(&frame_colors);
                } else if st.persistent_config.active_category == "canvas" {
                    let frame = st.canvas_frame();
                    frame_colors = sample_lighting_frame(&frame);
                    intensity = frame_peak_intensity(&frame_colors);
                } else if mode == EffectMode::Off {
                    frame_colors.resize(LIGHTING_STATE_COLOR_SAMPLES, Color::BLACK);
                } else if mode != EffectMode::Custom {
                    // Firmware-owned effect modes have source renderers in
                    // ajazz_rgb::factory. Sample that same renderer here so
                    // the panel follows their RGB palette and motion without
                    // sending a competing frame to the keyboard.
                    let settings = st.last_settings.clone();
                    let frame = st.lighting_preview.lock().frame(&settings, stream_clock());
                    frame_colors = sample_lighting_frame(&frame);
                    intensity = frame_peak_intensity(&frame_colors);
                } else if let Some(color) = st
                    .persistent_config
                    .lighting
                    .custom_color
                    .or_else(|| st.persistent_config.lighting.palette_color.to_color())
                {
                    frame_colors.resize(LIGHTING_STATE_COLOR_SAMPLES, color);
                    intensity = frame_peak_intensity(&frame_colors);
                } else {
                    for i in 0..LIGHTING_STATE_COLOR_SAMPLES {
                        frame_colors.push(Color::from_hsv(
                            i as f32 / LIGHTING_STATE_COLOR_SAMPLES as f32,
                            0.9,
                            1.0,
                        ));
                    }
                    intensity = 1.0;
                }
                mode.name().to_string()
            };
            if frame_colors.is_empty() {
                frame_colors.resize(LIGHTING_STATE_COLOR_SAMPLES, Color::BLACK);
            }
            let category = if music_active {
                "music".into()
            } else if custom_active || st.persistent_config.active_category == "canvas" {
                "canvas".into()
            } else {
                "effect".into()
            };
            let enabled = music_active
                || custom_active
                || typing_active
                || factory_active
                || (category == "canvas")
                || st.persistent_config.lighting.mode != EffectMode::Off;
            DaemonResponse::LightingState {
                version: 1,
                category,
                effect,
                visualizer,
                enabled,
                colors: frame_colors,
                audio_levels,
                intensity,
                beat,
                client_enabled: st.visualizer_client.load(Ordering::Relaxed),
                panel_enabled: st.panel_enabled,
            }
        }

        DaemonRequest::VisualizerClient { enabled } => {
            st.visualizer_client.store(enabled, Ordering::Relaxed);
            DaemonResponse::Ok { message: if enabled { "GNOME visualizer connected" } else { "GNOME visualizer disconnected" }.into() }
        }

        DaemonRequest::SetVisualizerMode { mode } => {
            let canonical = match mode.trim().to_lowercase().as_str() {
                "chaos" => Some("Chaos"),
                "chaos2" => Some("Chaos2"),
                "silk" => Some("Silk"),
                "horizon" => Some("Horizon"),
                "warp" => Some("Warp"),
                _ => None,
            };
            if let Some(canonical) = canonical {
                st.visualizer_mode = canonical.to_string();
                st.persistent_config.panel_visualizer_mode = canonical.to_string();
                st.save_config();
                DaemonResponse::Ok { message: format!("Visualizer mode set to {canonical}") }
            } else {
                DaemonResponse::Error { message: format!("Unknown visualizer mode: {mode}") }
            }
        }

        DaemonRequest::SetVisualizerEnabled { enabled } => {
            st.panel_enabled = enabled;
            st.persistent_config.panel_visualizer_enabled = enabled;
            st.save_config();
            DaemonResponse::Ok {
                message: if enabled {
                    "GNOME bar visualizer enabled"
                } else {
                    "GNOME bar visualizer paused"
                }
                .into(),
            }
        }

        DaemonRequest::GetStatus => {
            if st.music_active.load(Ordering::SeqCst)
                || st.custom_active.load(Ordering::SeqCst)
                || st.typing_active.load(Ordering::SeqCst)
                || st.factory_stream.as_ref().is_some_and(|stream| !stream.worker.is_finished())
            {
                // Polling interrupts live RGB. No battery reading is available here.
                let unavailable = DeviceStatus {
                    battery_percentage: None,
                    power_state: PowerState::Unknown,
                    is_charging: false,
                    raw: vec![],
                };
                return DaemonResponse::Status(unavailable);
            }
            match st.ensure_device() {
                Ok(dev) => match dev.status() {
                    Ok(status) => DaemonResponse::Status(status),
                    Err(e) => {
                        st.device = None;
                        DaemonResponse::Error {
                            message: format!("Failed to read status: {}", e),
                        }
                    }
                },
                Err(e) => DaemonResponse::Error {
                    message: format!("Device not connected: {}", e),
                },
            }
        }

        DaemonRequest::GetDevices => {
            let devs = ajazz_hid::enumerate_devices();
            DaemonResponse::Devices(devs)
        }

        DaemonRequest::SetMode { mode, device } => {
            // The render thread owns the previous device handle.
            let resume_effect = st.typing_active.load(Ordering::SeqCst) || st.factory_stream.is_some();
            st.stop_factory_stream();
            st.stop_typing();
            st.set_mode_preference(&mode, device);
            if resume_effect {
                if let Err(e) = st.restore_lighting() {
                    return DaemonResponse::Error {
                        message: format!("Failed to resume lighting: {e}"),
                    };
                }
            }
            match st.ensure_device() {
                Ok(dev) => DaemonResponse::Ok {
                    message: format!(
                        "Switched to {} on {} (mode: {:?})",
                        dev.info().device_name,
                        dev.info().devnode,
                        dev.connection_mode()
                    ),
                },
                Err(e) => DaemonResponse::Error {
                    message: format!("Failed to connect under mode '{}': {}", mode, e),
                },
            }
        }

        DaemonRequest::SetEffect {
            mode,
            brightness,
            speed,
            direction,
            color,
        } => {
            let effect_mode = match EffectMode::from_name(&mode) {
                Some(m) => m,
                None => {
                    return DaemonResponse::Error {
                        message: format!("Unknown effect mode: {}", mode),
                    };
                }
            };

            let dir = match direction.as_deref() {
                Some("left") => Direction::Left,
                _ => Direction::Right,
            };

            let (palette, custom_c) = if let Some(c_str) = color {
                if let Ok(c) = Color::from_str(&c_str) {
                    (PaletteColor::Rainbow, Some(c))
                } else {
                    (PaletteColor::Rainbow, None)
                }
            } else {
                (PaletteColor::Rainbow, None)
            };

            let bri = brightness.unwrap_or(5);
            let spd = speed.unwrap_or(4);

            let settings = EffectSettings {
                mode: effect_mode,
                brightness: bri,
                speed: spd,
                direction: dir,
                palette_color: palette,
                custom_color: custom_c,
            };

            if let Err(e) = st.apply_effect(&settings) {
                st.device = None;
                return DaemonResponse::Error {
                    message: format!("Failed to set effect: {e}"),
                };
            }
            st.last_settings = settings.clone();
            st.persistent_config.active_category = "effect".to_string();
            st.persistent_config.canvas.is_active = false;
            st.persistent_config.lighting = settings.clone().into();
            let _ = st.persistent_config.save();

            DaemonResponse::Ok {
                message: match effect_mode.to_typing_mode() {
                    Some(mode) => format!("Activated interactive typing effect: {}", mode.name()),
                    None if effect_mode.needs_factory_stream() => {
                        format!("Streaming {} lighting", effect_mode.name())
                    }
                    None => format!("Set hardware effect to {:?}", effect_mode),
                },
            }
        }

        DaemonRequest::SetStatic { color } => {
            st.stop_all_streaming();
            let c = match Color::from_str(&color) {
                Ok(c) => c,
                Err(e) => {
                    return DaemonResponse::Error {
                        message: format!("Invalid color '{}': {}", color, e),
                    };
                }
            };

            let settings = EffectSettings {
                mode: EffectMode::Static,
                brightness: 5,
                speed: 4,
                direction: Direction::Right,
                palette_color: PaletteColor::Rainbow,
                custom_color: Some(c),
            };
            st.last_settings = settings.clone();
            st.persistent_config.active_category = "effect".to_string();
            st.persistent_config.canvas.is_active = false;
            st.persistent_config.lighting = settings.clone().into();
            let _ = st.persistent_config.save();

            match st.ensure_device() {
                Ok(dev) => match dev.set_lighting(&settings) {
                    Ok(_) => DaemonResponse::Ok {
                        message: format!("Set static color to {}", c),
                    },
                    Err(e) => {
                        st.device = None;
                        DaemonResponse::Error {
                            message: format!("Failed to set static color: {}", e),
                        }
                    }
                },
                Err(e) => DaemonResponse::Error {
                    message: format!("Device not connected: {}", e),
                },
            }
        }

        DaemonRequest::StartMusic {
            style,
            color,
            palette,
            color_mode,
            sensitivity,
            noise_gate,
            decay,
            peak_hold,
            source,
            fps,
            morph_speed,
        } => {
            let vis_style = VisualizerStyle::from_name(&style).unwrap_or(VisualizerStyle::Spectrum);
            let parsed_color_mode = if let Some(ref cm_str) = color_mode {
                ColorMode::from_name(cm_str).unwrap_or(ColorMode::Palette(ColorPalette::StockClassic))
            } else if let Some(ref p_str) = palette {
                ColorMode::Palette(ColorPalette::from_name(p_str).unwrap_or(ColorPalette::StockClassic))
            } else if let Some(ref c_str) = color {
                if let Ok(c) = Color::from_str(c_str) {
                    ColorMode::CustomGradient {
                        base: c.scale(0.3),
                        peak: c,
                    }
                } else {
                    ColorMode::Palette(ColorPalette::StockClassic)
                }
            } else {
                ColorMode::Palette(ColorPalette::StockClassic)
            };

            let sens = sensitivity.unwrap_or(1.2).clamp(0.1, 5.0);
            let gate = noise_gate.unwrap_or(0.04).clamp(0.0, 0.4);
            let decay_spd = decay.unwrap_or(2.8).clamp(1.0, 6.0);
            let pk_hold = peak_hold.unwrap_or(true);
            let target_fps = fps.unwrap_or(60).clamp(10, 90);
            let morph = morph_speed.unwrap_or(1.5).clamp(0.1, 5.0);

            let audio_src = match source.as_deref() {
                Some("mic") | Some("microphone") => AudioSource::Microphone,
                Some("system") | Some("loopback") | Some("desktop") => AudioSource::SystemLoopback,
                Some(name) => AudioSource::Custom(name.to_string()),
                None => AudioSource::SystemLoopback,
            };

            // Save persistent config
            st.persistent_config.active_category = "music".to_string();
            st.persistent_config.canvas.is_active = false;
            st.persistent_config.music.style = style.clone();
            if let Some(ref cm) = color_mode {
                st.persistent_config.music.color_mode = cm.clone();
            }
            st.persistent_config.music.sensitivity = sens;
            st.persistent_config.music.noise_gate = gate;
            st.persistent_config.music.decay_speed = decay_spd;
            st.persistent_config.music.peak_hold = pk_hold;
            st.persistent_config.music.target_fps = target_fps;
            st.persistent_config.music.morph_speed = morph;
            st.persistent_config.music.audio_source = audio_src.name().to_string();
            let _ = st.persistent_config.save();

            // HOT-RELOAD CHECK: If already active and source is identical, update config in-place immediately without stopping!
            if st.music_active.load(Ordering::SeqCst) && *st.music_source.read() == audio_src {
                {
                    let mut cfg = st.music_config.write();
                    cfg.style = vis_style;
                    cfg.color_mode = parsed_color_mode.clone();
                    cfg.sensitivity = sens;
                    cfg.noise_gate = gate;
                    cfg.decay_speed = decay_spd;
                    cfg.peak_hold = pk_hold;
                    cfg.fps = target_fps;
                    cfg.morph_speed = morph;
                }
                return DaemonResponse::Ok {
                    message: format!("Instant hot-reload: style {:?}, mode {}", vis_style, parsed_color_mode.name()),
                };
            }

            // Otherwise, start or restart capture stream
            st.stop_all_streaming();
            *st.music_source.write() = audio_src.clone();
            {
                let mut cfg = st.music_config.write();
                cfg.style = vis_style;
                cfg.color_mode = parsed_color_mode;
                cfg.sensitivity = sens;
                cfg.noise_gate = gate;
                cfg.decay_speed = decay_spd;
                cfg.peak_hold = pk_hold;
                cfg.fps = target_fps;
                cfg.morph_speed = morph;
            }

            let dev = match st.ensure_device() {
                Ok(d) => d,
                Err(e) => {
                    return DaemonResponse::Error {
                        message: format!("Device unavailable: {}", e),
                    };
                }
            };

            if let Err(e) = dev.enter_live_music_mode() {
                warn!("Device live mode initialization warning: {}", e);
            }

            *st.music_frame.write() = None;
            let music_frame = Arc::clone(&st.music_frame);
            let lighting_frame = Arc::clone(&st.lighting_frame);
            st.music_active.store(true, Ordering::SeqCst);
            let active_flag = Arc::clone(&st.music_active);
            let active_flag_hid = Arc::clone(&st.music_active);
            let dev_clone = Arc::clone(&dev);
            let config_clone = Arc::clone(&st.music_config);
            let trigger_clone = Arc::clone(&st.music_action_trigger);

            // Single-slot conflated frame buffer: audio thread overwrites latest, HID writer grabs freshest
            let latest_frame: Arc<(parking_lot::Mutex<Option<[Color; TOTAL_LEDS]>>, parking_lot::Condvar)> =
                Arc::new((parking_lot::Mutex::new(None), parking_lot::Condvar::new()));
            let latest_frame_producer = Arc::clone(&latest_frame);
            let latest_frame_consumer = Arc::clone(&latest_frame);

            // Dedicated Zero-Latency Hardware HID Writer Thread
            let hid_handle = std::thread::spawn(move || {
                info!("Hardware HID Writer thread active (Latest-Frame-Wins)");
                while active_flag_hid.load(Ordering::SeqCst) {
                    let frame_opt = {
                        let (lock, cvar) = &*latest_frame_consumer;
                        let mut slot = lock.lock();
                        while slot.is_none() && active_flag_hid.load(Ordering::SeqCst) {
                            cvar.wait_for(&mut slot, Duration::from_millis(25));
                        }
                        slot.take() // Grab newest frame, drop any backlog!
                    };

                    if let Some(frame) = frame_opt {
                        let _ = dev_clone.send_live_frame(&frame);
                    }
                }
                info!("Hardware HID Writer thread stopped cleanly");
            });

            // Audio Capture & Visualizer Loop Thread
            let handle = std::thread::spawn(move || {
                info!("Daemon Audio Capture & Visualizer Engine started");
                let capture = match AudioCapture::new(Some(audio_src)) {
                    Ok(c) => c,
                    Err(e) => {
                        error!("Failed to initialize audio capture: {}", e);
                        active_flag.store(false, Ordering::SeqCst);
                        latest_frame_producer.1.notify_all();
                        return;
                    }
                };

                let mut reaction_tap = capture.tap();
                let mut reaction_pcm = Vec::with_capacity(capture.sample_rate() as usize / 20);
                let mut fft_pcm = Vec::with_capacity(FFT_SIZE);
                let init_cfg = config_clone.read().clone();
                let mut reaction = ReactionAnalyzer::new(
                    capture.sample_rate(),
                    init_cfg.sensitivity,
                    init_cfg.noise_gate,
                );
                let mut analyzer = SpectrumAnalyzer::new(capture.sample_rate(), init_cfg.sensitivity);
                analyzer.set_noise_gate(init_cfg.noise_gate);
                analyzer.set_decay_speed(init_cfg.decay_speed);
                analyzer.set_peak_hold(init_cfg.peak_hold);

                let mut renderer = MusicRenderer::with_config(init_cfg);

                let mut last_instant = Instant::now();

                while active_flag.load(Ordering::SeqCst) {
                    let start = Instant::now();
                    let dt = last_instant.elapsed().as_secs_f32().max(0.001);
                    last_instant = start;

                    // Sync in-memory hot-reloaded config (<1ms response!)
                    let target_fps = {
                        let cfg = config_clone.read();
                        analyzer.set_sensitivity(cfg.sensitivity);
                        analyzer.set_noise_gate(cfg.noise_gate);
                        analyzer.set_decay_speed(cfg.decay_speed);
                        analyzer.set_peak_hold(cfg.peak_hold);
                        reaction.set_params(cfg.sensitivity, cfg.noise_gate);
                        renderer.config.style = cfg.style;
                        renderer.config.color_mode = cfg.color_mode.clone();
                        renderer.config.morph_speed = cfg.morph_speed;
                        cfg.fps
                    };

                    // Check action triggers
                    let action = trigger_clone.swap(0, Ordering::Relaxed);
                    if action == 1 {
                        renderer.shuffle_zone_gradient();
                    } else if action == 2 {
                        renderer.reroll_mosaic();
                    }

                    let features = match reaction_tap.read_new_status(&mut reaction_pcm) {
                        ajazz_audio::capture::TapStatus::Ok => {
                            if reaction_pcm.is_empty() {
                                reaction.advance_clock(dt)
                            } else {
                                reaction.process_features(&reaction_pcm)
                            }
                        }
                        ajazz_audio::capture::TapStatus::Silence => {
                            reaction.decay_silence(dt);
                            reaction.process_features(&[])
                        }
                        ajazz_audio::capture::TapStatus::Discontinuity => {
                            reaction.soft_reset();
                            reaction.process_features(&reaction_pcm)
                        }
                    };
                    analyzer.sync_features(features);

                    capture.read_latest_into(FFT_SIZE, &mut fft_pcm);
                    if !fft_pcm.is_empty() {
                        analyzer.update_with_dt(&fft_pcm, dt);
                    }

                    let frame = renderer.render(&analyzer, dt);
                    *music_frame.write() = Some(MusicFrame {
                        colors: frame,
                        levels: analyzer.levels(),
                        bass: analyzer.bass,
                        beat: analyzer.beat_detected,
                        dynamics: analyzer.dynamics,
                    });
                    *lighting_frame.write() = frame;

                    // Overwrite single-slot buffer for HID writer thread
                    {
                        let (lock, cvar) = &*latest_frame_producer;
                        let mut slot = lock.lock();
                        *slot = Some(frame);
                        cvar.notify_one();
                    }

                    let frame_dur = Duration::from_micros((1_000_000 / target_fps as u64).max(11_111));
                    let elapsed = start.elapsed();
                    if elapsed < frame_dur {
                        std::thread::sleep(frame_dur - elapsed);
                    }
                }

                latest_frame_producer.1.notify_all();
                info!("Daemon Audio Capture thread exited");
            });

            st.music_handle = Some(handle);
            st.music_hid_handle = Some(hid_handle);
            DaemonResponse::Ok {
                message: format!("Started music visualization (style: {:?})", vis_style),
            }
        }

        DaemonRequest::StopMusic => {
            st.stop_music();
            if let Err(e) = st.restore_lighting() {
                return DaemonResponse::Error {
                    message: format!("Failed to restore lighting: {e}"),
                };
            }
            st.persistent_config.active_category = "effect".to_string();
            let _ = st.persistent_config.save();
            DaemonResponse::Ok {
                message: "Music visualization stopped".to_string(),
            }
        }

        DaemonRequest::ShuffleMusicZones => {
            st.music_action_trigger.store(1, Ordering::Relaxed);
            DaemonResponse::Ok {
                message: "Shuffled zone gradients".into(),
            }
        }

        DaemonRequest::RerollMusicMosaic => {
            st.music_action_trigger.store(2, Ordering::Relaxed);
            DaemonResponse::Ok {
                message: "Re-rolled static mosaic colors".into(),
            }
        }

        DaemonRequest::SetCustomKey { key, color } => {
            let c = match Color::from_str(&color) {
                Ok(c) => c,
                Err(e) => {
                    return DaemonResponse::Error {
                        message: format!("Invalid color: {}", e),
                    };
                }
            };

            let key_opt = find_key_by_name(&key);
            match key_opt {
                Some(k) => {
                    {
                        let mut m = st.custom_matrix.write();
                        m[k.hw_idx] = c;
                    }
                    st.start_custom_stream();
                    st.custom_notify.notify_all();

                    st.persistent_config.active_category = "canvas".to_string();
                    st.persistent_config.canvas.is_active = true;
                    let current_colors: Vec<String> = st.custom_matrix.read().iter().map(|c| c.to_hex()).collect();
                    st.persistent_config.canvas.colors = current_colors;
                    let _ = st.persistent_config.save();

                    DaemonResponse::Ok {
                        message: format!("Set key '{}' to {}", k.label, c),
                    }
                }
                None => DaemonResponse::Error {
                    message: format!("Unknown key: '{}'", key),
                },
            }
        }

        DaemonRequest::SetCustomMatrix { colors, brightness } => {
            let bri = brightness.unwrap_or(5);
            st.custom_brightness.store(bri, Ordering::Relaxed);
            {
                let mut m = st.custom_matrix.write();
                for (i, c_str) in colors.iter().enumerate() {
                    if i < TOTAL_LEDS {
                        if let Ok(c) = Color::from_str(c_str) {
                            m[i] = c;
                        }
                    }
                }
            }
            st.start_custom_stream();
            st.custom_notify.notify_all();

            st.persistent_config.active_category = "canvas".to_string();
            st.persistent_config.canvas.is_active = true;
            st.persistent_config.canvas.brightness = bri;
            st.persistent_config.canvas.colors = colors;
            let _ = st.persistent_config.save();

            DaemonResponse::Ok {
                message: "Custom matrix saved and applied to hardware".to_string(),
            }
        }

        DaemonRequest::UpdateCustomLive { colors, brightness } => {
            let bri = brightness.unwrap_or(5);
            st.custom_brightness.store(bri, Ordering::Relaxed);
            {
                let mut m = st.custom_matrix.write();
                for (i, c_str) in colors.iter().enumerate() {
                    if i < TOTAL_LEDS {
                        if let Ok(c) = Color::from_str(c_str) {
                            m[i] = c;
                        }
                    }
                }
            }
            st.start_custom_stream();
            st.custom_notify.notify_all();

            st.persistent_config.active_category = "canvas".to_string();
            st.persistent_config.canvas.is_active = true;
            st.persistent_config.canvas.brightness = bri;
            st.persistent_config.canvas.colors = colors;
            let _ = st.persistent_config.save();

            DaemonResponse::Ok {
                message: "Live custom matrix updated (<1ms latency)".to_string(),
            }
        }

        DaemonRequest::Board(request) => {
            use ajazz_hid::board::BoardRequest;
            let show = matches!(request, BoardRequest::ShowPaint);
            let applying = matches!(request, BoardRequest::Apply { .. });
            if show { st.stop_all_streaming(); }
            match st.ensure_device().and_then(|dev| dev.board(request)) {
                Ok(board) => {
                    if applying {
                        st.persistent_config.device.sleep_minutes = (board.sleep_secs / 60) as u8;
                        st.persistent_config.device.sleep_extra_30s = board.sleep_secs % 60 == 30;
                        st.persistent_config.device.debounce_ms = board.debounce;
                        let _ = st.persistent_config.save();
                    }
                    DaemonResponse::Board(board)
                }
                Err(e) => DaemonResponse::Error { message: e.to_string() },
            }
        }
        DaemonRequest::GetConfig => {
            DaemonResponse::Config(st.persistent_config.clone())
        }

        DaemonRequest::SetSleep { minutes } => {
            match st.ensure_device() {
                Ok(dev) => match dev.set_sleep_timeout(minutes) {
                    Ok(_) => {
                        st.persistent_config.device.sleep_minutes = minutes;
                        st.persistent_config.device.sleep_extra_30s = false;
                        let _ = st.persistent_config.save();
                        DaemonResponse::Ok { message: format!("Set sleep timeout to {} min", minutes) }
                    }
                    Err(e) => {
                        st.device = None;
                        DaemonResponse::Error {
                            message: format!("Failed to set sleep timeout: {}", e),
                        }
                    }
                },
                Err(e) => DaemonResponse::Error {
                    message: format!("Device not connected: {}", e),
                },
            }
        }

        DaemonRequest::Shutdown => {
            st.stop_all_streaming();
            std::process::exit(0);
        }
    }
}

#[cfg(test)]
#[test]
fn restored_typing_effect_updates_the_live_engine() {
    let mut st = DaemonState::new(None);
    // Simulate an existing stream so no physical device or input listener is needed.
    st.typing_active.store(true, Ordering::SeqCst);
    st.last_settings.mode = EffectMode::TypingShockwave;
    st.last_settings.brightness = 3;
    st.restore_lighting().unwrap();
    assert_eq!(st.typing_brightness.load(Ordering::Relaxed), 3);
    let mut engine = st.typing_engine.lock();
    assert_eq!(engine.mode, TypingMode::ShockwaveRipple);
    let key = find_key_by_name("a").unwrap();
    engine.on_key_down(
        key.hw_idx,
        key.row,
        key.col,
        key.rect.center_x(),
        key.rect.center_y(),
    );
    assert_ne!(engine.update(0.016)[key.hw_idx], Color::BLACK);
}

#[cfg(test)]
#[tokio::test]
async fn missing_keyboard_does_not_acknowledge_or_save_typing_effect() {
    let mut st = DaemonState::new(None);
    st.devnode_override = Some("nonexistent-test-device".into());
    let saved = st.persistent_config.clone();
    let state = Arc::new(Mutex::new(st));
    let request = DaemonRequest::SetEffect {
        mode: "typing-splash".into(),
        brightness: Some(3),
        speed: None,
        direction: None,
        color: None,
    };
    assert!(matches!(
        process_request(request, &state).await,
        DaemonResponse::Error { .. }
    ));
    let st = state.lock().await;
    assert!(!st.typing_active.load(Ordering::SeqCst));
    assert_eq!(st.persistent_config, saved);
}

#[cfg(test)]
#[tokio::test]
async fn music_preview_exposes_only_the_active_stream() {
    let st = DaemonState::new(None);
    *st.music_frame.write() = Some(MusicFrame {
        colors: [Color::MAGENTA; TOTAL_LEDS],
        levels: [0.25; ajazz_audio::AUDIO_BANDS],
        bass: 0.75,
        beat: true,
        dynamics: ajazz_audio::spectrum::Dynamics { bands: [0.5; ajazz_audio::AUDIO_BANDS], hit: 0.9 },
    });
    let active = Arc::clone(&st.music_active);
    let state = Arc::new(Mutex::new(st));
    active.store(true, Ordering::SeqCst);
    let response = process_request(DaemonRequest::GetMusicFrame, &state).await;
    let json = serde_json::to_value(response).unwrap();
    assert_eq!(json["status"], "MusicFrame");
    assert_eq!(json["data"]["colors"], serde_json::json!(vec![Color::MAGENTA; TOTAL_LEDS]));
    assert_eq!(json["data"]["levels"][0], 0.25);
    assert_eq!(json["data"]["bass"], 0.75);
    assert_eq!(json["data"]["beat"], true);
    assert_eq!(json["data"]["dynamics"]["bands"][0], 0.5);

    active.store(false, Ordering::SeqCst);
    assert!(matches!(
        process_request(DaemonRequest::GetMusicFrame, &state).await,
        DaemonResponse::Error { .. }
    ));
}

#[cfg(test)]
#[tokio::test]
async fn lighting_state_exposes_full_source_rendered_rgb_samples() {
    let mut st = DaemonState::for_test();
    st.last_settings.mode = EffectMode::Spectrum;
    st.persistent_config.lighting.mode = EffectMode::Spectrum;
    st.persistent_config.active_category = "effect".into();
    st.visualizer_mode = "Silk".into();
    st.panel_enabled = true;
    let state = Arc::new(Mutex::new(st));

    let response = process_request(DaemonRequest::GetLightingState, &state).await;
    let json = serde_json::to_value(response).unwrap();
    assert_eq!(json["status"], "LightingState");
    assert_eq!(json["data"]["colors"].as_array().unwrap().len(), LIGHTING_STATE_COLOR_SAMPLES);
    assert_eq!(json["data"]["audio_levels"].as_array().unwrap().len(), ajazz_audio::AUDIO_BANDS);
    assert_eq!(json["data"]["category"], "effect");
    assert_eq!(json["data"]["visualizer"], "Silk");
    assert_eq!(json["data"]["enabled"], true);
    assert_eq!(json["data"]["panel_enabled"], true);
    // Spatial sampling must span the physical right edge without trailing black unused LED slots.
    let last = &json["data"]["colors"][LIGHTING_STATE_COLOR_SAMPLES - 1];
    assert!(
        last["r"].as_u64().unwrap() + last["g"].as_u64().unwrap() + last["b"].as_u64().unwrap() > 0,
        "rightmost spatial sample should be illuminated, got {last}"
    );
}

#[cfg(test)]
#[test]
fn spatial_lighting_sampler_maps_left_to_right_keys_without_dead_slots() {
    let mut frame = [Color::BLACK; TOTAL_LEDS];
    let left_key = find_key_by_name("esc").unwrap();
    let right_key = find_key_by_name("right").unwrap();
    frame[left_key.hw_idx] = Color::RED;
    frame[right_key.hw_idx] = Color::BLUE;

    let samples = sample_lighting_frame(&frame);
    assert_eq!(samples.len(), LIGHTING_STATE_COLOR_SAMPLES);
    assert!(samples[0].r > 120 && samples[0].b == 0);
    let last = samples[LIGHTING_STATE_COLOR_SAMPLES - 1];
    assert!(last.b > 120 && last.r == 0);
    assert_eq!(samples[LIGHTING_STATE_COLOR_SAMPLES / 2], Color::BLACK);
}

#[cfg(test)]
#[tokio::test]
async fn lighting_state_off_and_visualizer_controls_work() {
    let mut st = DaemonState::for_test();
    st.last_settings.mode = EffectMode::Off;
    st.persistent_config.lighting.mode = EffectMode::Off;
    st.persistent_config.active_category = "effect".into();
    let state = Arc::new(Mutex::new(st));

    let off = process_request(DaemonRequest::GetLightingState, &state).await;
    let json = serde_json::to_value(off).unwrap();
    assert_eq!(json["data"]["enabled"], false);
    assert!(json["data"]["colors"]
        .as_array()
        .unwrap()
        .iter()
        .all(|c| c["r"] == 0 && c["g"] == 0 && c["b"] == 0));

    let _ = process_request(
        DaemonRequest::SetVisualizerMode {
            mode: "horizon".into(),
        },
        &state,
    )
    .await;
    let _ = process_request(
        DaemonRequest::SetVisualizerEnabled { enabled: false },
        &state,
    )
    .await;
    let updated = process_request(DaemonRequest::GetLightingState, &state).await;
    let json2 = serde_json::to_value(updated).unwrap();
    assert_eq!(json2["data"]["visualizer"], "Horizon");
    assert_eq!(json2["data"]["panel_enabled"], false);
}
