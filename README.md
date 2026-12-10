# hyprfm

A file explorer for Hyprland, written in Rust: a polished, fully themeable GUI
on top of a **live bash session**.

```
┌ ⬅ ➡ ⬆  ~ › projects › hyprfm ─────────────── 🔍 filter   sort: name  .*  ☰ 👁 >_ ┐
│ PLACES      │ 📁 src                    │ 📝 main.rs                            │
│  Home       │ 📁 themes                 │ text/x-rust · via bat · 12 ms         │
│  Downloads  │ 📝 Cargo.toml   1.2 K  2h │  1  mod ansi;                         │
│ BOOKMARKS   │ 📕 README.md    4.1 K  1m │  2  mod app;  …                       │
│ DEVICES     │                           │                                       │
├─────────────┴───────────────────────────┴───────────────────────────────────────┤
│ ❯ cp -r -- 'src/main.rs' ../backup/                                             │
│ ~/projects/hyprfm ❯ █                                                           │
└──────────────────────────────────────────────────────────────────────────────────┘
```

## Idea

* **The GUI is a view over a real shell.** A persistent `bash` runs behind the
  window. `cd`, variables, aliases and functions persist between commands. When you `cd` in the prompt,
  the file list follows, and when you navigate in the list, the shell `cd`s with it.
* **Every GUI action is a visible bash command.** Reversible actions (trash, paste, drop) run right away
  (`behavior.auto_run`) and the command is logged in the bash history. Actions where you type something
  (rename, new file/folder) or that delete permanently (`rm`) wait in the prompt for Enter. If an action fails,
  the prompt opens and shows the error.
* **Previews come from your console tools.** The side panel runs whatever CLI
  fits the file (`bat`, `chafa`, `eza`, `jq`, `glow`, `pdftotext`, `mediainfo`,
  `tar`, `unzip`, `hexyl` …) and renders its ANSI output (truecolor included).
  Previewers are a list in the config; the first match whose program is installed wins.
* **Selection is available to the shell:** `$f` is the selected file, `$fs` an array of
  the marked files (or the selected one), and `$d` the current directory.
  For example: `du -sh "${fs[@]}"`, `ffmpeg -i "$f" out.mp4`, `git -C "$d" status`.

## Hyprland plugin

hyprfm has two parts:

| Part | What it is | Why |
|---|---|---|
| `plugin/` → `hyprfm.so` | A real **Hyprland plugin** (C++, loaded by `hyprpm`, Hyprland ≥ 0.57) | Compositor-level integration: dropdown, cwd awareness, window styling, `hyprctl hyprfm` |
| `src/` → `hyprfm` | The explorer UI (Rust, egui, Wayland client) | Fast, themeable UI. If the explorer crashes, it can't take down your session |

The plugin adds:

* `hl.plugin.hyprfm.toggle()`: a dropdown explorer on its own special workspace (it starts the app the first time and toggles it after that).
* `hl.plugin.hyprfm.open([path])`: opens the explorer at `path` or, by default, **in the working
  directory of the focused window**. It follows terminal → shell → program through `/proc`, so
  `SUPER+SHIFT+E` from a terminal opens the folder you're in.
* Automatic styling of explorer windows as they open (float, size as a fraction of the monitor,
  center), so no window rules are needed.
* `hyprctl hyprfm` for status. The functions return dispatchers just like `hl.dsp.*`, so they work in
  `hl.bind(...)` and in `hyprctl dispatch 'hl.plugin.hyprfm.toggle()'`.

Install with hyprpm (it builds the plugin and the explorer):

```bash
hyprpm add https://github.com/<you>/hyprfm      # or a local checkout path
hyprpm enable hyprfm
```

Then use `extras/hyprland.lua` (binds and options). Options go under `hl.config({ plugin = { hyprfm = { … } } })`:
`binary`, `app_id`, `special_workspace`, `style_windows`, `width`, `height`, `follow_cwd`.

## Build & install

```bash
# deps: rust toolchain (rustup), bash, file. Optional previewers:
sudo pacman -S bat chafa eza jq glow poppler mediainfo hexyl p7zip   # Arch
cargo build --release
install -Dm755 target/release/hyprfm ~/.local/bin/hyprfm
mkdir -p ~/.config/hyprfm/themes && cp themes/*.toml ~/.config/hyprfm/themes/
```

Or run `./install.sh` (explorer only, no plugin).

Launcher with an icon (app menu, wofi/anyrun, nwg-dock pin, taskbar icon, Waybar module): `./extras/install-launcher.sh`.

## Keys

| Key | Action |
|---|---|
| `j/k` `↑/↓` · `g/G` · PgUp/PgDn | move · top/bottom · page |
| `l` `Enter` `→` / `h` `Backspace` `←` | open / parent |
| `u` / `U` (Alt+←/→) | back / forward |
| `/` (Ctrl+F) | fuzzy filter (`dwn` → Downloads); ↑↓ and Enter work while typing |
| `` ` `` · `:` (Ctrl+L) | show the bash prompt. In overlay mode it floats over the list; Esc hides it again |
| click · Ctrl+click · Shift+click | select one · add/remove · range (Ctrl+Shift adds the range) |
| `Space` · Shift+↑/↓ · Ctrl+A | toggle · extend range · select all (Esc clears) |
| `c` `x` `p` (Ctrl+C/X/V) | copy / cut / paste (`cp`/`mv`). Also pastes files copied in Dolphin/Nautilus (`file://` on the clipboard) |
| | paste goes **into the selected folder** if you picked it (keys/click/filter), otherwise into the folder on screen |
| `z` (Ctrl+Z) | undo the last trash / paste / move |
| `r` F2 · `d` Del · `a` / `A` | rename · trash (`hyprfm --trash`, works on /mnt drives) · new file / folder |
| `y` · `o` · `e` · `t` | copy path · xdg-open · `$EDITOR` · terminal here |
| `.` (Ctrl+H) · `s` | hidden files · cycle sort |
| Ctrl+B / Ctrl+P / Ctrl+J | toggle places / preview / terminal |
| `F1` / `?` · `F5` · `q` | help · refresh · quit |
| prompt: Tab · ↑↓ · Ctrl+C · Ctrl+L | complete · history · interrupt · clear |

Right-click any entry for a context menu. Drop files from other apps onto the
window to get a `cp` command.

## Customization

`~/.config/hyprfm/config.toml` is created on first run and **hot‑reloaded**:
save it and the window updates instantly.

```toml
theme_file = "~/.config/hyprfm/themes/rose-pine.toml"   # or edit [theme] inline

[theme]
background = "#1e1e2ee6"   # alpha < ff → translucent → Hyprland blur
accent     = "#cba6f7"
rounding   = 14.0
row_height = 30.0
font_path      = "/usr/share/fonts/TTF/InterVariable.ttf"
mono_font_path = "/usr/share/fonts/TTF/JetBrainsMonoNerdFont-Regular.ttf"
ansi = [ … 16 colours used for every previewer and the terminal … ]

[layout]
terminal_mode = "overlay"  # "overlay": bash hidden, ` summons it floating over the list (Esc hides)
                           # "docked":  permanent panel at the bottom
show_places = true
preview_width = 520.0
terminal_height = 200.0

[behavior]
terminal      = "kitty --directory {cwd}"
terminal_exec = "kitty --directory {cwd} -e bash -c {cmd}"   # foot / alacritty / wezterm …
tui_commands  = ["nvim", "htop", "lazygit", …]   # these open in a real terminal
trash_cmd     = "hyprfm --trash --"   # built-in freedesktop trash; unlike gio it works on fstab drives in /mnt
source_bashrc = true

[icons]          # any glyph; with a Nerd Font in font_path you can use  etc.
dir = "📁"

[[bookmark]]
name = "Projects"
path = "~/code"
icon = "★"

[[previewer]]    # first match whose program exists wins
name = "bat"
mime = ["text/"]
extensions = ["rs", "toml"]
command = "bat --color=always --theme=ansi --style=numbers --paging=never --wrap=never {path}"
```

Bundled themes: `catppuccin-mocha` (default), `rose-pine`, `nord`, `gruvbox`, `latte-light`.

Previewer placeholders: `{path}` (shell-quoted), `{w}` `{h}` (panel size in
cells, which is useful for `chafa --size={w}x{h}`), `{mime}`, `{ext}`.

## Verification status

* **Explorer:** 20 Rust tests. It was also driven end to end under X11 (Xvfb): navigation, filter, mark/copy/paste,
  bash `cd` sync, previews with bat/chafa, theme hot-reload, and `--pick`.
* **Plugin:** compiled against Hyprland **v0.57.2** headers and built Hyprland v0.57.2 from source. All 157 dynamic
  symbols the `.so` needs resolve against that Hyprland binary. The shipped `extras/hyprland.lua`
  passes `Hyprland --verify-config`, and the `/proc` cwd helper has unit tests.
* **Live (Hyprland 0.57.2, real session):** `test-live.sh` built the plugin against the installed headers and loaded it with
  `hyprctl plugin load`. `toggle()` spawned the explorer floating on `special:hyprfm`, a second `toggle()` hid it,
  and `open("/tmp")` opened a second window. All of it was checked with `hyprctl clients/monitors` and screenshots.

## Notes and limits

* The embedded prompt is a pipe, not a PTY. Full-screen TUI programs (vim,
  htop, ssh, sudo …) are detected via `tui_commands` and opened in your terminal
  emulator with the same `$f`/`$fs`/`$d` variables set.
* Previews run with a timeout (`preview_timeout_ms`) and an output cap
  (`preview_max_bytes`), in their own process group, and are cached per file and mtime.
* The directory is watched by polling its mtime (≈1 s), with no inotify dependency.

## Architecture

```
plugin/
  main.cpp       Hyprland plugin: Lua functions, special-workspace dropdown, window styling, hyprctl cmd
  procutil.hpp   cwd discovery via /proc (terminal → shell → program), quoting; unit-tested
src/
  main.rs     CLI (--pick, --print-default-config), window setup (app-id, transparency)
  app.rs      egui UI: panels, keyboard map, actions → bash commands
  shell.rs    persistent bash: job queue, exit-code/$PWD markers, restart, completion
  preview.rs  previewer selection, sandboxed capture (timeout, cap, pgid kill), cache
  ansi.rs     ANSI/SGR → egui LayoutJob (16/256/truecolor, OSC/CSI stripping, \r redraw)
  fsx.rs      listing, natural sort, fuzzy match, formatting
  config.rs   TOML schema, defaults, theme files, hot reload
```

`cargo test` runs 20 Rust tests and `make -C plugin test` runs the plugin's `/proc` helper tests. Together they cover the ANSI parser, shell state and cwd tracking,
stdin isolation, auto-restart, previewer selection, timeout and cap, config and themes.
