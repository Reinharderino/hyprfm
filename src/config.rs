//! Configuration: theme, layout, behaviour, previewers. Loaded from
//! `~/.config/hyprfm/config.toml` and hot-reloaded while the app runs.

use eframe::egui::Color32;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::fsx::SortBy;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Optional external theme file (only its `[theme]` table is read).
    pub theme_file: Option<String>,
    pub theme: Theme,
    pub layout: Layout,
    pub behavior: Behavior,
    pub icons: Icons,
    #[serde(rename = "bookmark")]
    pub bookmarks: Vec<Bookmark>,
    #[serde(rename = "previewer")]
    pub previewers: Vec<Previewer>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme_file: None,
            theme: Theme::default(),
            layout: Layout::default(),
            behavior: Behavior::default(),
            icons: Icons::default(),
            bookmarks: vec![Bookmark {
                name: "Config".into(),
                path: "~/.config".into(),
                icon: Some("⚙".into()),
            }],
            previewers: default_previewers(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Theme {
    /// Colours are `#rrggbb` or `#rrggbbaa`. An alpha < ff on `background`
    /// makes the window translucent, so Hyprland's blur shows through.
    pub background: String,
    pub surface: String,
    pub text: String,
    pub muted: String,
    pub accent: String,
    pub selection: String,
    pub border: String,
    pub dir: String,
    pub exec: String,
    pub link: String,
    pub error: String,
    pub success: String,
    /// 16 ANSI colours used to render console output (previews + terminal).
    pub ansi: Vec<String>,
    pub font_size: f32,
    pub mono_size: f32,
    pub row_height: f32,
    pub rounding: f32,
    /// Path to a .ttf/.otf (e.g. a Nerd Font) used for the UI.
    pub font_path: Option<String>,
    /// Path to a monospace .ttf/.otf used for previews and the terminal.
    pub mono_font_path: Option<String>,
}

impl Default for Theme {
    fn default() -> Self {
        // Catppuccin Mocha
        Self {
            background: "#1e1e2ee6".into(),
            surface: "#181825f0".into(),
            text: "#cdd6f4".into(),
            muted: "#7f849c".into(),
            accent: "#cba6f7".into(),
            selection: "#45475a".into(),
            border: "#313244".into(),
            dir: "#89b4fa".into(),
            exec: "#a6e3a1".into(),
            link: "#94e2d5".into(),
            error: "#f38ba8".into(),
            success: "#a6e3a1".into(),
            ansi: [
                "#45475a", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7", "#94e2d5",
                "#bac2de", "#585b70", "#f38ba8", "#a6e3a1", "#f9e2af", "#89b4fa", "#f5c2e7",
                "#94e2d5", "#a6adc8",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            font_size: 14.0,
            mono_size: 13.0,
            row_height: 28.0,
            rounding: 10.0,
            font_path: None,
            mono_font_path: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub show_places: bool,
    pub show_preview: bool,
    pub show_terminal: bool,
    /// "overlay": bash is hidden and floats over the file list when summoned
    /// (` / : / Ctrl+J; Esc hides it). "docked": a permanent bottom panel.
    pub terminal_mode: String,
    pub places_width: f32,
    pub preview_width: f32,
    pub terminal_height: f32,
    pub window_width: f32,
    pub window_height: f32,
    /// Show the size / modified columns in the file list.
    pub show_size: bool,
    pub show_modified: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            show_places: true,
            show_preview: true,
            show_terminal: true,
            terminal_mode: "overlay".into(),
            places_width: 190.0,
            preview_width: 520.0,
            terminal_height: 200.0,
            window_width: 1400.0,
            window_height: 860.0,
            show_size: true,
            show_modified: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Behavior {
    pub show_hidden: bool,
    pub sort: SortBy,
    pub dirs_first: bool,
    /// Command used to open files (Enter / double click / `o`).
    pub opener: String,
    /// Open a terminal in the current dir (`t`). `{cwd}` is replaced.
    pub terminal: String,
    /// Run a command in an external terminal. `{cwd}` and `{cmd}` are replaced.
    pub terminal_exec: String,
    /// Commands that need a real TTY; they are sent to `terminal_exec`.
    pub tui_commands: Vec<String>,
    /// Command prefix used by the delete action (`Del`). "hyprfm --trash --" is
    /// the built-in freedesktop trash (works on /mnt drives, unlike gio).
    pub trash_cmd: String,
    /// Run reversible actions (trash, paste, drop) right away instead of
    /// leaving the command in the prompt for Enter. The command is still shown
    /// in the bash history; on failure the prompt opens with the error.
    pub auto_run: bool,
    /// Source ~/.bashrc in the embedded shell (aliases, functions, env).
    pub source_bashrc: bool,
    pub preview_timeout_ms: u64,
    pub preview_max_bytes: usize,
    pub terminal_scrollback: usize,
}

impl Default for Behavior {
    fn default() -> Self {
        Self {
            show_hidden: false,
            sort: SortBy::Name,
            dirs_first: true,
            opener: "xdg-open".into(),
            terminal: "kitty --directory {cwd}".into(),
            terminal_exec: "kitty --directory {cwd} -e bash -c {cmd}".into(),
            tui_commands: [
                "vim", "nvim", "vi", "nano", "micro", "helix", "hx", "emacs", "htop", "btop",
                "top", "less", "more", "man", "ssh", "lazygit", "tig", "ncdu", "yazi", "ranger",
                "nnn", "lf", "mc", "python", "python3", "ipython", "node", "irb", "sudo",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            trash_cmd: "hyprfm --trash --".into(),
            auto_run: true,
            source_bashrc: true,
            preview_timeout_ms: 3000,
            preview_max_bytes: 512 * 1024,
            terminal_scrollback: 3000,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Icons {
    pub dir: String,
    pub file: String,
    pub link: String,
    pub exec: String,
    pub image: String,
    pub video: String,
    pub audio: String,
    pub archive: String,
    pub code: String,
    pub doc: String,
}

impl Default for Icons {
    fn default() -> Self {
        Self {
            dir: "📁".into(),
            file: "📄".into(),
            link: "🔗".into(),
            exec: "⚙".into(),
            image: "🖼".into(),
            video: "🎬".into(),
            audio: "🎵".into(),
            archive: "📦".into(),
            code: "📝".into(),
            doc: "📕".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Bookmark {
    pub name: String,
    pub path: String,
    pub icon: Option<String>,
}

/// A previewer is any console command. The first matching previewer whose
/// program is installed wins. Placeholders: `{path}` (shell-quoted),
/// `{w}`/`{h}` (preview size in cells), `{mime}`, `{ext}`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Previewer {
    pub name: String,
    pub dirs: bool,
    pub extensions: Vec<String>,
    pub mime: Vec<String>,
    pub command: String,
}

impl Default for Previewer {
    fn default() -> Self {
        Self { name: String::new(), dirs: false, extensions: vec![], mime: vec![], command: String::new() }
    }
}

fn pv(name: &str, dirs: bool, ext: &[&str], mime: &[&str], cmd: &str) -> Previewer {
    Previewer {
        name: name.into(),
        dirs,
        extensions: ext.iter().map(|s| s.to_string()).collect(),
        mime: mime.iter().map(|s| s.to_string()).collect(),
        command: cmd.into(),
    }
}

pub fn default_previewers() -> Vec<Previewer> {
    let text_mime = [
        "text/", "application/json", "application/xml", "application/javascript",
        "application/x-shellscript", "application/toml", "application/x-yaml", "inode/x-empty",
    ];
    vec![
        pv("eza", true, &[], &[], "eza -la --color=always --icons=always --group-directories-first --git {path}"),
        pv("ls", true, &[], &[], "ls -lAh --color=always --group-directories-first {path}"),
        pv("chafa", false, &[], &["image/"], "chafa -f symbols --colors=full --animate=off --size={w}x{h} {path}"),
        pv("glow", false, &["md", "markdown"], &[], "glow -s dark -w {w} {path}"),
        pv("jq", false, &["json"], &[], "jq -C . {path}"),
        pv("pdftotext", false, &["pdf"], &["application/pdf"], "pdftotext -l 10 -layout {path} -"),
        pv("unzip", false, &["zip", "jar", "apk", "whl"], &["application/zip"], "unzip -l {path}"),
        pv("tar", false, &["tar", "gz", "tgz", "xz", "txz", "bz2", "zst"], &["application/x-tar", "application/gzip"], "tar tvf {path}"),
        pv("7z", false, &["7z", "rar"], &[], "7z l {path}"),
        pv("mediainfo", false, &[], &["video/", "audio/"], "mediainfo {path}"),
        pv("ffprobe", false, &[], &["video/", "audio/"], "ffprobe -hide_banner {path} 2>&1"),
        pv("bat", false, &[], &text_mime, "bat --color=always --theme=ansi --style=numbers,changes --paging=never --wrap=never {path}"),
        pv("highlight", false, &[], &text_mime, "highlight -O ansi --force {path}"),
        pv("head", false, &[], &text_mime, "head -c 200000 {path}"),
        pv("hexyl", false, &[], &["application/octet-stream"], "hexyl -n 4096 {path}"),
    ]
}

pub fn parse_color(s: &str) -> Color32 {
    let h = s.trim().trim_start_matches('#');
    let byte = |i: usize| u8::from_str_radix(h.get(i..i + 2).unwrap_or("ff"), 16).unwrap_or(255);
    match h.len() {
        6 => Color32::from_rgb(byte(0), byte(2), byte(4)),
        8 => Color32::from_rgba_unmultiplied(byte(0), byte(2), byte(4), byte(6)),
        _ => Color32::from_rgb(255, 0, 255),
    }
}

pub fn expand_tilde(p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/") {
        if let Some(h) = dirs::home_dir() {
            return h.join(rest);
        }
    } else if p == "~" {
        if let Some(h) = dirs::home_dir() {
            return h;
        }
    }
    PathBuf::from(p)
}

pub fn config_path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("hyprfm").join("config.toml")
}

pub fn default_config_text() -> String {
    let body = toml::to_string_pretty(&Config::default()).unwrap_or_default();
    format!(
        "# hyprfm configuration — edits are hot-reloaded while hyprfm runs.\n\
         # Colours: #rrggbb or #rrggbbaa (alpha on `background` = translucency for Hyprland blur).\n\
         # Previewers: first match whose program is installed wins. Placeholders: {{path}} {{w}} {{h}} {{mime}} {{ext}}\n\
         # theme_file = \"~/.config/hyprfm/themes/nord.toml\"   # optional: load [theme] from another file\n\n{body}"
    )
}

#[derive(Deserialize)]
struct ThemeFile {
    theme: Theme,
}

pub fn load_from(path: &Path) -> Result<Config, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut cfg: Config = toml::from_str(&text).map_err(|e| format!("config error: {e}"))?;
    if let Some(tf) = cfg.theme_file.clone() {
        let tp = expand_tilde(&tf);
        let t = std::fs::read_to_string(&tp).map_err(|e| format!("{}: {e}", tp.display()))?;
        let parsed: ThemeFile = toml::from_str(&t).map_err(|e| format!("theme error: {e}"))?;
        cfg.theme = parsed.theme;
    }
    if cfg.previewers.is_empty() {
        cfg.previewers = default_previewers();
    }
    Ok(cfg)
}

/// Load config, writing the default file on first run.
pub fn load() -> (Config, PathBuf, Option<String>) {
    let path = config_path();
    if !path.exists() {
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&path, default_config_text());
    }
    match load_from(&path) {
        Ok(c) => (c, path, None),
        Err(e) => (Config::default(), path, Some(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_roundtrips() {
        let text = default_config_text();
        let cfg: Config = toml::from_str(&text).expect("default config must parse");
        assert_eq!(cfg.previewers, default_previewers());
        assert_eq!(cfg.theme.ansi.len(), 16);
    }

    #[test]
    fn partial_config_uses_defaults() {
        let cfg: Config = toml::from_str("[theme]\naccent = \"#ff0000\"\n").unwrap();
        assert_eq!(cfg.theme.accent, "#ff0000");
        assert_eq!(cfg.theme.text, Theme::default().text);
        assert!(!cfg.previewers.is_empty());
    }

    #[test]
    fn bundled_themes_parse() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("themes");
        let mut n = 0;
        for f in std::fs::read_dir(dir).unwrap() {
            let t = std::fs::read_to_string(f.unwrap().path()).unwrap();
            let tf: ThemeFile = toml::from_str(&t).expect("theme must parse");
            assert_eq!(tf.theme.ansi.len(), 16);
            n += 1;
        }
        assert!(n >= 5);
    }

    #[test]
    fn colors_parse() {
        assert_eq!(parse_color("#ff0000"), Color32::from_rgb(255, 0, 0));
        assert_eq!(parse_color("00ff0080").a(), 0x80);
    }
}
