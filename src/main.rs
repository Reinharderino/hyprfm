mod ansi;
mod app;
mod config;
mod fsx;
mod preview;
mod shell;
mod trash;

use std::path::PathBuf;

const HELP: &str = "hyprfm — a themeable file explorer that wraps a live bash session

USAGE:
    hyprfm [OPTIONS] [PATH]

OPTIONS:
    --trash [--] FILE...      Move files to the freedesktop trash (also on /mnt drives) and exit
    --pick                    File-picker mode: Enter prints the chosen path(s) to stdout and exits
    --print-default-config    Print the default config.toml and exit
    -h, --help                Show this help

Config: ~/.config/hyprfm/config.toml (created on first run, hot-reloaded)
Window class / app-id: hyprfm   (use it in Hyprland windowrules)";

fn main() -> eframe::Result<()> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    if argv.first().map(String::as_str) == Some("--trash") {
        std::process::exit(trash::cli(&argv[1..]));
    }
    let mut pick = false;
    let mut start: Option<PathBuf> = None;
    for a in std::env::args().skip(1) {
        match a.as_str() {
            "--pick" => pick = true,
            "--print-default-config" => {
                println!("{}", config::default_config_text());
                return Ok(());
            }
            "-h" | "--help" => {
                println!("{HELP}");
                return Ok(());
            }
            p => start = Some(config::expand_tilde(p)),
        }
    }

    let (cfg, cfg_path, cfg_err) = config::load();
    let opts = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_app_id("hyprfm")
            .with_title("hyprfm")
            .with_transparent(true)
            .with_inner_size([cfg.layout.window_width, cfg.layout.window_height])
            .with_min_inner_size([520.0, 340.0]),
        ..Default::default()
    };
    eframe::run_native(
        "hyprfm",
        opts,
        Box::new(move |cc| Ok(Box::new(app::HyprFm::new(cc, cfg, cfg_path, cfg_err, start, pick)))),
    )
}
