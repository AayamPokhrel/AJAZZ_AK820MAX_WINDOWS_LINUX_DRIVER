//! Entry point for `ak820-gui` — parses launch options and starts the pure-Rust Liquid Glass runner.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use clap::Parser;
use tracing_subscriber::EnvFilter;

use ak820_gui::app::Ak820App;
use ak820_gui::engine;
use ak820_gui::views::shell::AppTab;

#[derive(Parser, Debug)]
#[command(name = "ak820-gui", version, about = "Ajazz AK820 Max RGB Studio")]
struct Args {
    /// Start on a specific tab (effects, music, paint, keys, device)
    #[arg(long)]
    tab: Option<String>,

    /// Start minimized to the system tray when supported
    #[arg(long)]
    minimized: bool,
}

fn parse_tab(raw: Option<&str>) -> Option<AppTab> {
    match raw?.trim().to_ascii_lowercase().as_str() {
        "effects" | "lighting" => Some(AppTab::Effects),
        "music" | "audio" => Some(AppTab::Music),
        "paint" | "custom" | "canvas" => Some(AppTab::CustomCanvas),
        "keys" | "board" | "macros" => Some(AppTab::Keys),
        "device" | "hardware" | "settings" => Some(AppTab::Hardware),
        _ => None,
    }
}

fn main() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();

    let args = Args::parse();
    let app = Ak820App::new(parse_tab(args.tab.as_deref()), args.minimized);
    if let Err(err) = engine::runner::run(app) {
        eprintln!("ak820-gui exited with error: {err}");
        std::process::exit(1);
    }
}
