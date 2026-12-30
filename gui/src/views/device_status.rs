use crate::ipc::{ConnectionMode, HardwareCoordinator};
use crate::theme::*;
use ajazz_hid::HardwareConnection;
use egui::Ui;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Mutex, OnceLock,
};
use std::time::{Duration, Instant};

const VISUALIZER_UUID: &str = "ak820-visualizer@ajazz-linux.org";

fn probe_visualizer_status() -> String {
    let home_ext = std::env::var_os("HOME")
        .map(|h| {
            std::path::PathBuf::from(h)
                .join(".local/share/gnome-shell/extensions")
                .join(VISUALIZER_UUID)
                .join("metadata.json")
        })
        .is_some_and(|p| p.exists());
    let system_ext = [
        "/usr/share/gnome-shell/extensions",
        "/usr/local/share/gnome-shell/extensions",
    ]
    .iter()
    .any(|root| {
        std::path::Path::new(root)
            .join(VISUALIZER_UUID)
            .join("metadata.json")
            .exists()
    });
    let installed = home_ext || system_ext;
    if !installed {
        return "Not Installed".into();
    }
    let enabled = std::process::Command::new("gsettings")
        .args(["get", "org.gnome.shell", "enabled-extensions"])
        .output()
        .ok()
        .is_some_and(|o| String::from_utf8_lossy(&o.stdout).contains(VISUALIZER_UUID));
    if !enabled {
        return "Off".into();
    }
    let shell_active = std::process::Command::new("gnome-extensions")
        .args(["info", VISUALIZER_UUID])
        .output()
        .ok()
        .is_some_and(|o| String::from_utf8_lossy(&o.stdout).contains("State: ACTIVE"));
    if !shell_active {
        return "Disconnected".into();
    }
    #[cfg(unix)]
    let socket_state = {
        use std::io::{BufRead, BufReader, Write};
        let path = std::env::var_os("XDG_RUNTIME_DIR")
            .map(|dir| std::path::PathBuf::from(dir).join("ajazz-ak820.sock"))
            .unwrap_or_else(|| {
                std::path::PathBuf::from(format!("/tmp/ajazz-ak820-{}.sock", unsafe {
                    libc::getuid()
                }))
            });
        match std::os::unix::net::UnixStream::connect(path) {
            Ok(mut stream) => {
                let _ = stream.set_read_timeout(Some(Duration::from_millis(180)));
                let _ = stream.set_write_timeout(Some(Duration::from_millis(180)));
                if stream.write_all(b"{\"type\":\"GetLightingState\"}\n").is_ok() {
                    let mut line = String::new();
                    let mut reader = BufReader::new(stream);
                    if reader.read_line(&mut line).is_ok() {
                        if let Ok(json) = serde_json::from_str::<serde_json::Value>(&line) {
                            let panel_enabled = json["data"]["panel_enabled"]
                                .as_bool()
                                .unwrap_or(true);
                            Some(panel_enabled)
                        } else {
                            Some(true)
                        }
                    } else {
                        Some(true)
                    }
                } else {
                    None
                }
            }
            Err(_) => None,
        }
    };
    #[cfg(not(unix))]
    let socket_state: Option<bool> = None;

    match socket_state {
        Some(true) => "Enabled".into(),
        Some(false) => "Paused".into(),
        None => "Disconnected".into(),
    }
}

static STATUS_CACHE: OnceLock<Mutex<(Instant, String)>> = OnceLock::new();

pub fn visualizer_status() -> String {
    static IN_FLIGHT: AtomicBool = AtomicBool::new(false);
    let cache = STATUS_CACHE
        .get_or_init(|| Mutex::new((Instant::now() - Duration::from_secs(10), "Checking".into())));
    let (stale, current) = {
        let cached = cache.lock().unwrap_or_else(|e| e.into_inner());
        (cached.0.elapsed() > Duration::from_secs(3), cached.1.clone())
    };
    if stale && !IN_FLIGHT.swap(true, Ordering::AcqRel) {
        std::thread::spawn(move || {
            let status = probe_visualizer_status();
            let mut cached = cache.lock().unwrap_or_else(|e| e.into_inner());
            cached.1 = status;
            cached.0 = Instant::now();
            IN_FLIGHT.store(false, Ordering::Release);
        });
    }
    current
}

fn set_cached_visualizer_enabled(enabled: bool) {
    if let Some(cache) = STATUS_CACHE.get() {
        let mut cached = cache.lock().unwrap_or_else(|e| e.into_inner());
        cached.1 = if enabled { "Enabled" } else { "Paused" }.into();
        cached.0 = Instant::now();
    }
}

pub fn connection(hw: &HardwareCoordinator) -> &'static str {
    match hw.mode {
        ConnectionMode::Disconnected => "Not connected",
        _ => hw
            .device_info
            .as_ref()
            .map_or("Connected", |d| d.connection_mode.as_str()),
    }
}

fn row(ui: &mut Ui, key: &str, val: impl Into<String>) {
    ui.horizontal(|ui| {
        caption(ui, key);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(val.into());
        });
    });
}
pub fn details(ui: &mut Ui, hw: &HardwareCoordinator) {
    if let Some(d) = &hw.device_info {
        inset(ui, |ui| {
            row(ui, "Model", &d.device_name);
            ui.separator();
            row(ui, "Connection", connection(hw));
            ui.separator();
            row(
                ui,
                "Driver",
                match hw.mode {
                    ConnectionMode::ConnectedDaemon => "Background daemon",
                    ConnectionMode::ConnectedDirectHid => "Direct HID",
                    ConnectionMode::Disconnected => "Offline",
                },
            );
            ui.separator();
            row(
                ui,
                "Hardware ID",
                format!("{:04X}:{:04X}", d.vendor_id, d.product_id),
            );
            ui.separator();
            row(ui, "Protocol", format!("{:?}", d.protocol));
            if let Some(v) = d.firmware {
                ui.separator();
                row(ui, "Firmware", format!("0x{v:04X}"));
            }
        });
        ui.collapsing("Device path", |ui| {
            ui.label(&d.devnode);
            caption(ui, format!("Bus {}", d.bus_type));
        });
    }
    if hw.mode == ConnectionMode::Disconnected {
        ui.label(tr(
            "Connect the keyboard with a USB cable or receiver, then choose Refresh.",
        ));
        if let Some(e) = &hw.last_error {
            ui.collapsing("Connection details", |ui| caption(ui, e));
        }
    }
}

pub fn controls(
    ui: &mut Ui,
    hw: &mut HardwareCoordinator,
    seconds: &mut u16,
    reduce: &mut bool,
    msg: &mut Option<(String, bool)>,
) {
    title(ui, "Device");
    let mut pref = hw.preferred_connection;
    if picker(
        ui,
        "Connection",
        &mut pref,
        &[
            (None, "Automatic"),
            (Some(HardwareConnection::Wired), "USB"),
            (Some(HardwareConnection::Wireless24G), "2.4 GHz wireless"),
            (Some(HardwareConnection::Bluetooth), "Bluetooth"),
        ],
    ) {
        hw.set_hardware_mode(pref);
    }
    if action(ui, "Refresh", false) {
        hw.refresh();
    }
    divider(ui);
    ui.label(tr("Power"));
    if let Some(status) = &hw.status {
        let battery = status
            .battery_percentage
            .map_or("Unavailable".into(), |x| format!("{x}%"));
        row(ui, "Battery", battery);
        row(
            ui,
            "State",
            match status.power_state {
                ajazz_hid::PowerState::Charging => "Charging",
                ajazz_hid::PowerState::OnBattery => "On battery",
                ajazz_hid::PowerState::FullyCharged => "Fully charged",
                ajazz_hid::PowerState::Unknown => "Unavailable",
            },
        );
    }
    let mut choice = *seconds;
    let custom = format!("After {} seconds", *seconds);
    let mut presets = vec![
        (300, "After 5 minutes"),
        (900, "After 15 minutes"),
        (1800, "After 30 minutes"),
        (0, "Never"),
    ];
    if !presets.iter().any(|&(s, _)| s == choice) {
        presets.push((choice, custom.as_str()));
    }
    if picker(ui, "Wireless sleep", &mut choice, &presets) {
        match hw.set_sleep_timeout((choice / 60) as u8) {
            Ok(()) => {
                *seconds = choice;
                *msg = None;
            }
            Err(e) => *msg = Some((e, false)),
        }
    }
    notice(ui, msg);
    divider(ui);
    let panel_status = visualizer_status();
    ui.horizontal(|ui| {
        ui.label("GNOME Top Bar Visualizer");
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(&panel_status);
        });
    });
    if matches!(panel_status.as_str(), "Enabled" | "Paused") {
        let mut bar_enabled = panel_status == "Enabled";
        if toggle(ui, "Top Bar Visualizer", &mut bar_enabled) {
            hw.set_visualizer_enabled(bar_enabled);
            set_cached_visualizer_enabled(bar_enabled);
        }
    }
    if action(ui, "Open GNOME Extensions", false) {
        let _ = std::process::Command::new("extension-manager")
            .spawn()
            .or_else(|_| std::process::Command::new("gnome-extensions-app").spawn())
            .or_else(|_| {
                std::process::Command::new("gnome-extensions")
                    .args(["prefs", VISUALIZER_UUID])
                    .spawn()
            });
    }
    divider(ui);
    if toggle(ui, "Reduce Motion", reduce) {
        reduce_motion(ui.ctx(), *reduce);
    }
    caption(
        ui,
        "Limits interface transitions. Audio and lighting previews stay live.",
    );
    divider(ui);
    caption(ui, concat!("AK820 Max Studio  ", env!("CARGO_PKG_VERSION")));
}
