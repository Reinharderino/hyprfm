//! The UI: places sidebar, file list, preview pane and an embedded bash
//! terminal. Every destructive GUI action is turned into a visible bash
//! command in the terminal prompt, so you always see (and can edit) what runs.

use std::collections::{HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{
    self, pos2, text::LayoutJob, vec2, Align, Align2, Button, Color32, Context, Event, FontData,
    FontDefinitions, FontFamily, FontId, Frame, Id, Key, Label, Layout, Margin, Modifiers, Rect,
    RichText, Rounding, ScrollArea, Sense, Stroke, TextEdit, TextStyle, Ui,
};

use crate::ansi::{self, Palette};
use crate::config::{self, expand_tilde, parse_color, Config};
use crate::fsx::{self, sh_quote, tildify, Entry, Kind};
use crate::preview::{self, Output, PreviewConfig, PreviewEngine};
use crate::shell::{self, Notify, Shell, ShellEvent};
use crate::trash;

const TERM_ID: &str = "hyprfm-term";
const FILTER_ID: &str = "hyprfm-filter";

#[derive(Clone, Copy)]
struct Colors {
    bg: Color32,
    surface: Color32,
    text: Color32,
    muted: Color32,
    accent: Color32,
    selection: Color32,
    border: Color32,
    dir: Color32,
    exec: Color32,
    link: Color32,
    error: Color32,
    success: Color32,
}

impl Colors {
    fn from(t: &config::Theme) -> Self {
        Self {
            bg: parse_color(&t.background),
            surface: parse_color(&t.surface),
            text: parse_color(&t.text),
            muted: parse_color(&t.muted),
            accent: parse_color(&t.accent),
            selection: parse_color(&t.selection),
            border: parse_color(&t.border),
            dir: parse_color(&t.dir),
            exec: parse_color(&t.exec),
            link: parse_color(&t.link),
            error: parse_color(&t.error),
            success: parse_color(&t.success),
        }
    }
}

enum Action {
    Select(usize),
    Move(isize),
    Top,
    Bottom,
    Open(usize),
    OpenWith(usize),
    Edit(usize),
    Navigate(PathBuf),
    Parent,
    Back,
    Forward,
    ToggleMark(usize),
    Copy(String),
    Run(String),
    TerminalHere,
    Refresh,
    ToggleHidden,
    CycleSort,
    Rename,
    Delete,
    NewDir,
    NewFile,
    Yank(bool),
    Paste,
    PasteText(String),
    Click { vi: usize, ctrl: bool, shift: bool },
    ExtendSel(isize),
    SelectAll,
    Undo,
    FocusTerm,
    FocusFilter,
    ClearFilter,
    ToggleHelp,
    TogglePlaces,
    TogglePreview,
    ToggleTerminal,
    Quit,
}

pub struct HyprFm {
    cfg: Config,
    cfg_path: PathBuf,
    cfg_mtime: Option<SystemTime>,
    cfg_error: Option<String>,
    c: Colors,
    pal: Palette,
    mono: FontId,
    applied_fonts: Option<(Option<String>, Option<String>)>,

    cwd: PathBuf,
    entries: Vec<Entry>,
    visible: Vec<usize>,
    selected: usize,
    marks: HashSet<PathBuf>,
    back: Vec<PathBuf>,
    fwd: Vec<PathBuf>,
    list_error: Option<String>,
    filter: String,
    devices: Vec<(String, PathBuf)>,
    usage: std::collections::HashMap<PathBuf, (u64, u64, u64)>,
    usage_at: Option<Instant>,

    preview: PreviewEngine,
    preview_lines: Vec<LayoutJob>,
    preview_meta: Option<Output>,
    preview_req: Option<(PathBuf, usize, usize)>,
    preview_size: (usize, usize),

    shell: Shell,
    term: VecDeque<LayoutJob>,
    cmd: String,
    history: Vec<String>,
    hist_pos: Option<usize>,
    yank: Option<(Vec<PathBuf>, bool)>,

    scroll_to_sel: bool,
    list_offset: f32,
    list_view_h: f32,
    last_poll: Instant,
    dir_mtime: Option<SystemTime>,
    show_help: bool,
    flash: Option<(String, Instant, bool)>,
    pick: bool,
    focus_term_next: bool,
    focus_filter_next: bool,
    term_cursor_end: bool,
    term_had_focus: bool,
    auto_pending: Option<String>,
    undo: Vec<UndoOp>,
    /// the user picked the current selection (keys, click, filter) since entering this folder
    sel_explicit: bool,
    /// start of a Shift range (visible index)
    sel_anchor: Option<usize>,
}

/// What Ctrl+Z can take back.
enum UndoOp {
    /// trash journal length before the trash command ran
    Trash { since: usize },
    /// files created by a copy (undo = move them to the trash)
    Copy { created: Vec<PathBuf> },
    /// (original, new location) of moved files (undo = move back)
    Move { pairs: Vec<(PathBuf, PathBuf)> },
}

fn spawn_detached(script: String) {
    std::thread::spawn(move || {
        let _ = std::process::Command::new("bash")
            .arg("-c")
            .arg(format!("( {script} ) >/dev/null 2>&1 &"))
            .stdin(std::process::Stdio::null())
            .status();
    });
}

fn first_program(cmd: &str) -> &str {
    cmd.split_whitespace().find(|t| !t.contains('=')).unwrap_or("")
}

impl HyprFm {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        cfg: Config,
        cfg_path: PathBuf,
        cfg_error: Option<String>,
        start: Option<PathBuf>,
        pick: bool,
    ) -> Self {
        let ctx = cc.egui_ctx.clone();
        let notify: Notify = {
            let c = ctx.clone();
            std::sync::Arc::new(move || c.request_repaint())
        };
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("/"));
        let cwd = start
            .or_else(|| std::env::current_dir().ok())
            .and_then(|p| std::fs::canonicalize(p).ok())
            .filter(|p| p.is_dir())
            .unwrap_or(home);
        let shell = Shell::spawn(&cwd, cfg.behavior.source_bashrc, notify.clone()).expect("failed to start bash");
        let preview = PreviewEngine::new(PreviewConfig::from(&cfg), notify);
        let cfg_mtime = std::fs::metadata(&cfg_path).and_then(|m| m.modified()).ok();
        let mut app = Self {
            c: Colors::from(&cfg.theme),
            pal: Palette { colors: [Color32::WHITE; 16], fg: Color32::WHITE },
            mono: FontId::monospace(cfg.theme.mono_size),
            applied_fonts: None,
            cfg,
            cfg_path,
            cfg_mtime,
            cfg_error,
            cwd,
            entries: vec![],
            visible: vec![],
            selected: 0,
            marks: HashSet::new(),
            back: vec![],
            fwd: vec![],
            list_error: None,
            filter: String::new(),
            devices: vec![],
            usage: Default::default(),
            usage_at: None,
            preview,
            preview_lines: vec![],
            preview_meta: None,
            preview_req: None,
            preview_size: (80, 40),
            shell,
            term: VecDeque::new(),
            cmd: String::new(),
            history: vec![],
            hist_pos: None,
            yank: None,
            scroll_to_sel: true,
            list_offset: 0.0,
            list_view_h: 0.0,
            last_poll: Instant::now(),
            dir_mtime: None,
            show_help: false,
            flash: None,
            pick,
            focus_term_next: false,
            focus_filter_next: false,
            term_cursor_end: false,
            term_had_focus: false,
            auto_pending: None,
            undo: vec![],
            sel_explicit: false,
            sel_anchor: None,
        };
        if app.overlay_terminal() {
            app.cfg.layout.show_terminal = false;
        }
        app.apply_theme(&ctx);
        app.refresh_devices();
        app.load_dir(None);
        let hint = if pick { "pick mode: Enter on a file (or marked files) prints the path and exits" } else { "F1 / ? for keys" };
        app.push_term(&format!("\x1b[2mhyprfm — live bash session · {hint}\x1b[0m"));
        app
    }

    // ───────────────────────── theme ─────────────────────────

    fn apply_theme(&mut self, ctx: &Context) {
        let t = self.cfg.theme.clone();
        self.c = Colors::from(&t);
        let mut colors = [self.c.text; 16];
        for (i, s) in t.ansi.iter().take(16).enumerate() {
            colors[i] = parse_color(s);
        }
        self.pal = Palette { colors, fg: self.c.text };
        self.mono = FontId::monospace(t.mono_size);

        let fonts_key = (t.font_path.clone(), t.mono_font_path.clone());
        if self.applied_fonts.as_ref() != Some(&fonts_key) {
            let mut fd = FontDefinitions::default();
            let mut add = |name: &str, path: &Option<String>, fam: FontFamily| {
                if let Some(p) = path {
                    match std::fs::read(expand_tilde(p)) {
                        Ok(bytes) => {
                            fd.font_data.insert(name.into(), FontData::from_owned(bytes));
                            fd.families.entry(fam).or_default().insert(0, name.into());
                        }
                        Err(e) => self.cfg_error = Some(format!("font {p}: {e}")),
                    }
                }
            };
            add("user-ui", &t.font_path, FontFamily::Proportional);
            add("user-mono", &t.mono_font_path, FontFamily::Monospace);
            ctx.set_fonts(fd);
            self.applied_fonts = Some(fonts_key);
        }

        let c = self.c;
        let lum = c.bg.r() as u32 + c.bg.g() as u32 + c.bg.b() as u32;
        let mut v = if lum < 384 { egui::Visuals::dark() } else { egui::Visuals::light() };
        let r = Rounding::same(t.rounding);
        let rs = Rounding::same(t.rounding * 0.6);
        v.panel_fill = c.bg;
        v.window_fill = c.surface;
        v.extreme_bg_color = c.bg;
        v.faint_bg_color = c.surface;
        v.code_bg_color = c.surface;
        v.override_text_color = Some(c.text);
        v.hyperlink_color = c.accent;
        v.selection.bg_fill = c.accent.gamma_multiply(0.35);
        v.selection.stroke = Stroke::new(1.0_f32, c.accent);
        v.window_rounding = r;
        v.menu_rounding = r;
        v.window_stroke = Stroke::new(1.0_f32, c.border);
        v.window_shadow = egui::epaint::Shadow { offset: vec2(0.0, 8.0), blur: 24.0, spread: 0.0, color: Color32::from_black_alpha(90) };
        v.popup_shadow = v.window_shadow;
        v.text_cursor.stroke = Stroke::new(2.0_f32, c.accent);
        for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
            w.rounding = rs;
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, c.border);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, c.text);
        v.widgets.inactive.bg_fill = c.surface;
        v.widgets.inactive.weak_bg_fill = c.surface;
        v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, c.text);
        v.widgets.hovered.bg_fill = c.selection;
        v.widgets.hovered.weak_bg_fill = c.selection;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, c.accent.gamma_multiply(0.6));
        v.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, c.text);
        v.widgets.active.bg_fill = c.accent.gamma_multiply(0.5);
        v.widgets.active.weak_bg_fill = c.accent.gamma_multiply(0.5);
        v.widgets.active.fg_stroke = Stroke::new(1.0_f32, c.text);
        v.widgets.open.weak_bg_fill = c.selection;

        let mut style = (*ctx.style()).clone();
        style.visuals = v;
        let fs = t.font_size;
        style.text_styles = [
            (TextStyle::Heading, FontId::proportional(fs * 1.3)),
            (TextStyle::Body, FontId::proportional(fs)),
            (TextStyle::Button, FontId::proportional(fs)),
            (TextStyle::Small, FontId::proportional(fs * 0.82)),
            (TextStyle::Monospace, FontId::monospace(t.mono_size)),
        ]
        .into();
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(8.0, 4.0);
        style.spacing.menu_margin = Margin::same(8.0);
        style.interaction.selectable_labels = false;
        ctx.set_style(style);
    }

    // ───────────────────────── state helpers ─────────────────────────

    fn current(&self) -> Option<&Entry> {
        self.visible.get(self.selected).map(|&i| &self.entries[i])
    }

    /// Marked entries, or the selected one.
    fn targets(&self) -> Vec<PathBuf> {
        if !self.marks.is_empty() {
            let mut v: Vec<_> = self.marks.iter().cloned().collect();
            v.sort();
            v
        } else {
            self.current().map(|e| vec![e.path.clone()]).unwrap_or_default()
        }
    }

    fn quoted_targets(&self, relative: bool) -> String {
        self.targets()
            .iter()
            .map(|p| {
                let s = if relative { p.strip_prefix(&self.cwd).unwrap_or(p) } else { p.as_path() };
                sh_quote(&s.to_string_lossy())
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn flash(&mut self, msg: impl Into<String>, error: bool) {
        self.flash = Some((msg.into(), Instant::now(), error));
    }

    fn push_term(&mut self, s: &str) {
        for job in ansi::parse_lines(s, &self.mono, &self.pal, 200) {
            self.term.push_back(job);
        }
        while self.term.len() > self.cfg.behavior.terminal_scrollback {
            self.term.pop_front();
        }
    }

    fn color_ansi(c: Color32) -> String {
        format!("\x1b[38;2;{};{};{}m", c.r(), c.g(), c.b())
    }

    fn load_dir(&mut self, keep: Option<String>) {
        let keep = keep.or_else(|| self.current().map(|e| e.name.clone()));
        let b = &self.cfg.behavior;
        match fsx::read_dir(&self.cwd, b.show_hidden, b.sort, b.dirs_first) {
            Ok(v) => {
                self.entries = v;
                self.list_error = None;
            }
            Err(e) => {
                self.entries.clear();
                self.list_error = Some(format!("{}: {e}", tildify(&self.cwd)));
            }
        }
        self.dir_mtime = std::fs::metadata(&self.cwd).and_then(|m| m.modified()).ok();
        self.marks.retain(|p| p.exists());
        self.refilter(keep);
    }

    fn refilter(&mut self, keep: Option<String>) {
        self.sel_anchor = None;
        let keep = keep.or_else(|| self.current().map(|e| e.name.clone()));
        self.visible = (0..self.entries.len())
            .filter(|&i| self.filter.is_empty() || fsx::fuzzy_match(&self.entries[i].name, &self.filter))
            .collect();
        self.selected = keep
            .and_then(|n| self.visible.iter().position(|&i| self.entries[i].name == n))
            .unwrap_or(0);
        self.scroll_to_sel = true;
        self.preview_req = None;
        self.request_preview();
    }

    fn set_selected(&mut self, i: usize) {
        if self.visible.is_empty() {
            return;
        }
        let i = i.min(self.visible.len() - 1);
        if i != self.selected {
            self.selected = i;
            self.request_preview();
        }
        self.scroll_to_sel = true;
    }

    fn request_preview(&mut self) {
        if !self.cfg.layout.show_preview {
            return;
        }
        let Some(e) = self.current() else {
            self.preview_lines.clear();
            self.preview_meta = None;
            return;
        };
        let (cols, rows) = self.preview_size;
        let key = (e.path.clone(), cols, rows);
        if self.preview_req.as_ref() == Some(&key) {
            return;
        }
        let (path, is_dir) = (e.path.clone(), e.is_dir);
        self.preview.request(&path, is_dir, cols, rows);
        self.preview_req = Some(key);
    }

    fn navigate(&mut self, p: PathBuf, sync_shell: bool) {
        let p = std::fs::canonicalize(&p).unwrap_or(p);
        if !p.is_dir() {
            self.flash(format!("not a directory: {}", p.display()), true);
            return;
        }
        if p == self.cwd {
            return;
        }
        self.back.push(self.cwd.clone());
        self.fwd.clear();
        self.set_cwd(p, sync_shell);
    }

    fn set_cwd(&mut self, p: PathBuf, sync_shell: bool) {
        // going up: keep the folder we came from selected
        let came_from = if self.cwd.parent() == Some(p.as_path()) {
            self.cwd.file_name().map(|n| n.to_string_lossy().into_owned())
        } else {
            None
        };
        self.cwd = p;
        self.filter.clear();
        self.marks.clear();
        self.sel_explicit = false;
        self.sel_anchor = None;
        if sync_shell {
            self.shell.cd(&self.cwd);
        }
        self.entries.clear();
        self.visible.clear();
        self.load_dir(came_from);
    }

    fn refresh_devices(&mut self) {
        let user = std::env::var("USER").unwrap_or_default();
        let mounts = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
        self.devices = fsx::removable_mounts(&mounts, &user);
        if self.usage_at.map_or(true, |t| t.elapsed() >= Duration::from_secs(5)) {
            self.usage_at = Some(Instant::now());
            let mut paths: Vec<PathBuf> = self.devices.iter().map(|(_, p)| p.clone()).collect();
            paths.push(PathBuf::from("/"));
            if let Some(h) = dirs::home_dir() {
                paths.push(h);
            }
            self.usage = paths.into_iter().filter_map(|p| fsx::disk_usage(&p).map(|u| (p, u))).collect();
        }
    }

    fn prelude(&self) -> String {
        let f = self.current().map(|e| sh_quote(&e.path.to_string_lossy())).unwrap_or_else(|| "''".into());
        let fs: Vec<String> = self.targets().iter().map(|p| sh_quote(&p.to_string_lossy())).collect();
        format!("f={f}; d={}; fs=({})", sh_quote(&self.cwd.to_string_lossy()), fs.join(" "))
    }

    fn expand_term(&self, template: &str, cmd: &str) -> String {
        template.replace("{cwd}", &sh_quote(&self.cwd.to_string_lossy())).replace("{cmd}", &sh_quote(cmd))
    }

    fn overlay_terminal(&self) -> bool {
        self.cfg.layout.terminal_mode != "docked"
    }

    /// Build the bash command for pasting `srcs` into the current folder and
    /// record its undo. Same-folder copies become "name (copy).ext"; same-folder
    /// moves and folders pasted into themselves are skipped.
    /// Returns (command, done-message, skipped-message).
    /// Where Ctrl+V / p pastes: into the selected folder when the user picked it,
    /// otherwise into the folder on screen.
    fn paste_target(&self, srcs: &[PathBuf]) -> PathBuf {
        match self.current() {
            Some(e) if self.sel_explicit && e.is_dir && !srcs.contains(&e.path) => {
                std::fs::canonicalize(&e.path).unwrap_or_else(|_| e.path.clone())
            }
            _ => self.cwd.clone(),
        }
    }

    fn plan_paste(&mut self, srcs: &[PathBuf], cut: bool, target: &Path) -> (Option<String>, String, Option<String>) {
        let cwd = target.to_path_buf();
        let (mut normal, mut parts, mut undo_pairs, mut created) = (vec![], vec![], vec![], vec![]);
        let (mut same, mut inside) = (0, 0);
        for src in srcs {
            let Some(name) = src.file_name().map(|n| n.to_string_lossy().into_owned()) else { continue };
            let parent_is_cwd = src.parent().map_or(false, |p| std::fs::canonicalize(p).ok().as_deref() == Some(cwd.as_path()));
            if src.is_dir() && cwd.starts_with(std::fs::canonicalize(src).unwrap_or_else(|_| src.clone())) {
                inside += 1; // would copy/move a folder into itself
            } else if parent_is_cwd && cut {
                same += 1; // already here
            } else if parent_is_cwd {
                let dup = fsx::copy_name(&cwd, &name, src.is_dir());
                parts.push(format!("cp -r -- {} {}", sh_quote(&src.to_string_lossy()), sh_quote(&cwd.join(&dup).to_string_lossy())));
                created.push(cwd.join(dup));
            } else {
                let dest = cwd.join(&name);
                if dest.symlink_metadata().is_err() {
                    undo_pairs.push((src.clone(), dest));
                }
                normal.push(sh_quote(&src.to_string_lossy()));
            }
        }
        if !normal.is_empty() {
            let verb = if cut { "mv --backup=numbered --" } else { "cp -r --backup=numbered --" };
            // explicit destination: never rely on bash's cwd matching the folder on screen
            parts.insert(0, format!("{verb} {} {}", normal.join(" "), sh_quote(&cwd.to_string_lossy())));
        }
        if self.cfg.behavior.auto_run {
            if cut && !undo_pairs.is_empty() {
                self.undo.push(UndoOp::Move { pairs: undo_pairs });
            } else if !cut {
                created.extend(undo_pairs.into_iter().map(|(_, d)| d));
                if !created.is_empty() {
                    self.undo.push(UndoOp::Copy { created });
                }
            }
            if self.undo.len() > 50 {
                self.undo.remove(0);
            }
        }
        let n = srcs.len() - same - inside;
        let into = if cwd == self.cwd { "here".to_string() } else { format!("into {}", cwd.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()) };
        let done = format!("{} {n} item(s) {into} — Ctrl+Z to undo", if cut { "moved" } else { "copied" });
        let mut skipped = vec![];
        if same > 0 {
            skipped.push(format!("{same} already in this folder"));
        }
        if inside > 0 {
            skipped.push(format!("{inside} folder(s) can't go inside themselves"));
        }
        let skipped = (!skipped.is_empty()).then(|| format!("skipped: {}", skipped.join(", ")));
        ((!parts.is_empty()).then(|| parts.join(" && ")), done, skipped)
    }

    fn undo_last(&mut self) {
        if self.shell.is_busy() {
            self.flash("wait for the running command to finish", true);
            return;
        }
        let Some(op) = self.undo.pop() else {
            self.flash("nothing to undo", true);
            return;
        };
        let (mut ok, mut errs): (Vec<String>, Vec<String>) = (vec![], vec![]);
        let what = match op {
            UndoOp::Trash { since } => {
                let (restored, e) = trash::restore_since(since);
                ok.extend(restored.iter().map(|p| p.display().to_string()));
                errs.extend(e);
                "restored from the trash"
            }
            UndoOp::Copy { created } => {
                for p in created.iter().filter(|p| p.symlink_metadata().is_ok()) {
                    match trash::trash(p) {
                        Ok(_) => ok.push(p.display().to_string()),
                        Err(e) => errs.push(e),
                    }
                }
                "copy undone (copies moved to the trash)"
            }
            UndoOp::Move { pairs } => {
                for (from, to) in pairs.iter().rev() {
                    if from.symlink_metadata().is_ok() {
                        errs.push(format!("{} already exists", from.display()));
                        continue;
                    }
                    let moved = std::fs::rename(to, from).is_ok()
                        || std::process::Command::new("mv").arg("--").arg(to).arg(from).status().map_or(false, |s| s.success());
                    if moved { ok.push(from.display().to_string()) } else { errs.push(format!("could not move {} back", to.display())) }
                }
                "move undone"
            }
        };
        let dim = "\x1b[2m";
        for p in &ok {
            self.push_term(&format!("{dim}↶ {p}\x1b[0m"));
        }
        if errs.is_empty() {
            self.flash(format!("{what}: {} item(s)", ok.len()), false);
        } else {
            for e in &errs {
                let red = Self::color_ansi(self.c.error);
                self.push_term(&format!("{red}↶ {e}\x1b[0m"));
            }
            self.cfg.layout.show_terminal = true;
            self.flash(format!("{what}: {} ok, {} failed", ok.len(), errs.len()), true);
        }
        self.preview_req = None;
        self.load_dir(None);
    }

    /// Run a GUI action's command now (auto_run) or leave it in the prompt.
    fn run_or_prefill(&mut self, cmd: String, ok_msg: String) {
        if !self.cfg.behavior.auto_run {
            self.prefill(cmd);
            return;
        }
        self.auto_pending = Some(ok_msg);
        if !self.submit(cmd) {
            self.auto_pending = None;
            self.cfg.layout.show_terminal = true;
            self.flash("command failed — see the prompt", true);
        }
    }

    fn prefill(&mut self, s: String) {
        self.cmd = s;
        self.cfg.layout.show_terminal = true;
        self.focus_term_next = true;
        self.term_cursor_end = true;
    }

    fn submit(&mut self, cmd: String) -> bool {
        let cmd = cmd.trim().to_string();
        if cmd.is_empty() {
            return false;
        }
        if self.history.last() != Some(&cmd) {
            self.history.push(cmd.clone());
        }
        self.hist_pos = None;
        let acc = Self::color_ansi(self.c.accent);
        self.push_term(&format!("{acc}❯\x1b[0m {cmd}"));
        if cmd == "clear" {
            self.term.clear();
            return false;
        }
        let prog = first_program(&cmd);
        if self.cfg.behavior.tui_commands.iter().any(|t| t == prog) {
            let full = format!("{}\n{cmd}", self.prelude());
            spawn_detached(self.expand_term(&self.cfg.behavior.terminal_exec, &full));
            self.push_term("\x1b[2m↗ interactive program — opened in your terminal (behavior.terminal_exec)\x1b[0m");
            return false;
        }
        if let Err(e) = shell::syntax_check(&cmd) {
            let red = Self::color_ansi(self.c.error);
            self.push_term(&format!("{red}{e}\x1b[0m"));
            return false;
        }
        let prelude = self.prelude();
        self.shell.run_user(&cmd, &prelude);
        true
    }

    fn complete(&mut self) {
        let cands = shell::complete(&self.cmd, &self.cwd);
        let word_start = self.cmd.rfind(' ').map(|i| i + 1).unwrap_or(0);
        match cands.len() {
            0 => {}
            1 => {
                self.cmd.truncate(word_start);
                self.cmd.push_str(&cands[0]);
                if !cands[0].ends_with('/') {
                    self.cmd.push(' ');
                }
            }
            _ => {
                let pre = shell::common_prefix(&cands);
                if pre.len() > self.cmd.len() - word_start {
                    self.cmd.truncate(word_start);
                    self.cmd.push_str(&pre);
                } else {
                    let shown: Vec<&str> = cands.iter().take(60).map(|s| s.as_str()).collect();
                    let more = if cands.len() > 60 { format!("  … +{}", cands.len() - 60) } else { String::new() };
                    self.push_term(&format!("\x1b[2m{}{more}\x1b[0m", shown.join("  ")));
                }
            }
        }
        self.term_cursor_end = true;
    }

    // ───────────────────────── background polling ─────────────────────────

    fn poll_background(&mut self, ctx: &Context) {
        while let Some(o) = self.preview.try_recv() {
            if Some(o.id) == self.preview.pending {
                self.preview_lines = ansi::parse_lines(&o.text, &self.mono, &self.pal, 5000);
                self.preview_meta = Some(o);
            }
        }
        for ev in self.shell.poll() {
            match ev {
                ShellEvent::Output(l) => self.push_term(&l),
                ShellEvent::Finished { code, cwd, user: true } => {
                    if code != 0 {
                        let red = Self::color_ansi(self.c.error);
                        self.push_term(&format!("{red}✗ exit {code}\x1b[0m"));
                    }
                    if let Some(msg) = self.auto_pending.take() {
                        if code == 0 {
                            self.flash(msg, false);
                        } else {
                            self.cfg.layout.show_terminal = true;
                            self.flash(format!("failed (exit {code}) — see the prompt"), true);
                        }
                    }
                    let cwd = std::fs::canonicalize(&cwd).unwrap_or(cwd);
                    if cwd != self.cwd && cwd.is_dir() {
                        self.navigate(cwd, false);
                    } else {
                        self.load_dir(None);
                    }
                }
                ShellEvent::Finished { .. } => {}
                ShellEvent::Restarted => self.push_term("\x1b[2m[bash exited — new session started]\x1b[0m"),
            }
        }
        if self.last_poll.elapsed() >= Duration::from_millis(900) {
            self.last_poll = Instant::now();
            // directory changed on disk?
            let m = std::fs::metadata(&self.cwd).and_then(|m| m.modified()).ok();
            if m != self.dir_mtime {
                self.load_dir(None);
            }
            // config hot reload
            let cm = std::fs::metadata(&self.cfg_path).and_then(|m| m.modified()).ok();
            if cm != self.cfg_mtime {
                self.cfg_mtime = cm;
                match config::load_from(&self.cfg_path) {
                    Ok(new) => {
                        let shown = self.cfg.layout.show_terminal;
                        self.cfg = new;
                        if self.overlay_terminal() {
                            self.cfg.layout.show_terminal = shown;
                        }
                        self.cfg_error = None;
                        self.apply_theme(ctx);
                        self.preview.set_config(PreviewConfig::from(&self.cfg));
                        self.load_dir(None);
                        self.flash("config reloaded", false);
                    }
                    Err(e) => self.cfg_error = Some(e),
                }
            }
            self.refresh_devices();
        }
        if let Some((_, t, _)) = &self.flash {
            if t.elapsed() > Duration::from_secs(4) {
                self.flash = None;
            }
        }
    }

    // ───────────────────────── keyboard ─────────────────────────

    fn handle_keys(&mut self, ctx: &Context) -> Vec<Action> {
        use Action::*;
        let mut a = Vec::new();
        let term_focus = ctx.memory(|m| m.has_focus(Id::new(TERM_ID)));
        let filter_focus = ctx.memory(|m| m.has_focus(Id::new(FILTER_ID)));
        ctx.input_mut(|i| {
            if i.consume_key(Modifiers::CTRL, Key::B) {
                a.push(TogglePlaces);
            }
            if i.consume_key(Modifiers::CTRL, Key::P) {
                a.push(TogglePreview);
            }
            if i.consume_key(Modifiers::CTRL, Key::J) {
                a.push(ToggleTerminal);
            }
            if i.consume_key(Modifiers::NONE, Key::F1) {
                a.push(ToggleHelp);
            }
            if i.consume_key(Modifiers::NONE, Key::F5) {
                a.push(Refresh);
            }
            if i.consume_key(Modifiers::ALT, Key::ArrowLeft) {
                a.push(Back);
            }
            if i.consume_key(Modifiers::ALT, Key::ArrowRight) {
                a.push(Forward);
            }
            if i.consume_key(Modifiers::ALT, Key::ArrowUp) {
                a.push(Parent);
            }
        });

        let esc = ctx.input(|i| i.key_pressed(Key::Escape));
        if (term_focus || self.term_had_focus) && esc && self.overlay_terminal() && self.cfg.layout.show_terminal {
            ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
            self.term_had_focus = false;
            self.cfg.layout.show_terminal = false;
            ctx.memory_mut(|m| m.surrender_focus(Id::new(TERM_ID)));
            return a;
        }
        if term_focus {
            let (mut tab, mut up, mut down, mut intr, mut clear) = (false, false, false, false, false);
            ctx.input_mut(|i| {
                tab = i.consume_key(Modifiers::NONE, Key::Tab);
                up = i.consume_key(Modifiers::NONE, Key::ArrowUp);
                down = i.consume_key(Modifiers::NONE, Key::ArrowDown);
                intr = i.consume_key(Modifiers::CTRL, Key::C);
                clear = i.consume_key(Modifiers::CTRL, Key::L);
            });
            if tab {
                self.complete();
            }
            if up && !self.history.is_empty() {
                let p = self.hist_pos.map(|p| p.saturating_sub(1)).unwrap_or(self.history.len() - 1);
                self.hist_pos = Some(p);
                self.cmd = self.history[p].clone();
                self.term_cursor_end = true;
            }
            if down {
                match self.hist_pos {
                    Some(p) if p + 1 < self.history.len() => {
                        self.hist_pos = Some(p + 1);
                        self.cmd = self.history[p + 1].clone();
                    }
                    _ => {
                        self.hist_pos = None;
                        self.cmd.clear();
                    }
                }
                self.term_cursor_end = true;
            }
            if intr {
                if self.shell.is_busy() {
                    self.shell.interrupt();
                    self.push_term("^C");
                } else {
                    self.cmd.clear();
                }
            }
            if clear {
                self.term.clear();
            }
            return a;
        }

        if filter_focus {
            ctx.input_mut(|i| {
                if i.consume_key(Modifiers::NONE, Key::ArrowDown) {
                    a.push(Move(1));
                }
                if i.consume_key(Modifiers::NONE, Key::ArrowUp) {
                    a.push(Move(-1));
                }
                if i.consume_key(Modifiers::NONE, Key::Escape) {
                    a.push(ClearFilter);
                }
            });
            return a;
        }

        if ctx.wants_keyboard_input() {
            return a;
        }

        let page = ((self.list_view_h / self.cfg.theme.row_height) as isize - 1).max(1);
        let sel = self.selected;
        ctx.input_mut(|i| {
            let mut k = |m: Modifiers, key: Key, act: Action| {
                if i.consume_key(m, key) {
                    a.push(act);
                }
            };
            k(Modifiers::SHIFT, Key::ArrowDown, ExtendSel(1));
            k(Modifiers::SHIFT, Key::ArrowUp, ExtendSel(-1));
            k(Modifiers::SHIFT, Key::End, ExtendSel(isize::MAX / 2));
            k(Modifiers::SHIFT, Key::Home, ExtendSel(isize::MIN / 2));
            k(Modifiers::CTRL, Key::A, SelectAll);
            k(Modifiers::NONE, Key::ArrowDown, Move(1));
            k(Modifiers::NONE, Key::ArrowUp, Move(-1));
            k(Modifiers::NONE, Key::PageDown, Move(page));
            k(Modifiers::NONE, Key::PageUp, Move(-page));
            k(Modifiers::NONE, Key::Home, Top);
            k(Modifiers::NONE, Key::End, Bottom);
            k(Modifiers::NONE, Key::Enter, Open(sel));
            k(Modifiers::NONE, Key::ArrowRight, Open(sel));
            k(Modifiers::NONE, Key::ArrowLeft, Parent);
            k(Modifiers::NONE, Key::Backspace, Parent);
            k(Modifiers::NONE, Key::Delete, Delete);
            k(Modifiers::NONE, Key::F2, Rename);
            k(Modifiers::NONE, Key::Escape, ClearFilter);
            k(Modifiers::CTRL, Key::C, Yank(false));
            k(Modifiers::CTRL, Key::X, Yank(true));
            k(Modifiers::CTRL, Key::V, Paste);
            k(Modifiers::CTRL, Key::Z, Undo);
            k(Modifiers::CTRL, Key::N, NewDir);
            k(Modifiers::CTRL, Key::H, ToggleHidden);
            k(Modifiers::CTRL, Key::L, FocusTerm);
            k(Modifiers::CTRL, Key::F, FocusFilter);
            // egui-winit turns Ctrl+C / Ctrl+X / Ctrl+V into clipboard events, not key presses
            for ev in &i.events {
                match ev {
                    Event::Copy => a.push(Yank(false)),
                    Event::Cut => a.push(Yank(true)),
                    Event::Paste(t) => a.push(PasteText(t.clone())),
                    _ => {}
                }
            }
            i.events.retain(|e| !matches!(e, Event::Copy | Event::Cut | Event::Paste(_)));
            let mut texts = vec![];
            for ev in &i.events {
                if let Event::Text(t) = ev {
                    texts.push(t.clone());
                }
            }
            for ch in texts.concat().chars() {
                a.push(match ch {
                    'j' => Move(1),
                    'k' => Move(-1),
                    'h' => Parent,
                    'l' => Open(sel),
                    'g' => Top,
                    'G' => Bottom,
                    '.' => ToggleHidden,
                    '/' => FocusFilter,
                    ':' => FocusTerm,
                    '~' => Navigate(dirs::home_dir().unwrap_or_default()),
                    ' ' => ToggleMark(usize::MAX),
                    'y' => Copy(String::new()),
                    'o' => OpenWith(sel),
                    't' => TerminalHere,
                    'e' => Edit(sel),
                    'r' => Rename,
                    'd' => Delete,
                    'a' => NewFile,
                    'A' => NewDir,
                    'c' => Yank(false),
                    'x' => Yank(true),
                    'p' => Paste,
                    's' => CycleSort,
                    'z' => Undo,
                    'u' => Back,
                    'U' => Forward,
                    '?' => ToggleHelp,
                    '`' => ToggleTerminal,
                    'q' => Quit,
                    _ => continue,
                });
            }
            i.events.retain(|e| !matches!(e, Event::Text(_)));
        });
        a
    }

    fn handle_drops(&mut self, ctx: &Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        if !dropped.is_empty() {
            let here = self.cwd.clone();
            let (cmd, done, skipped) = self.plan_paste(&dropped, false, &here);
            match cmd {
                Some(cmd) => self.run_or_prefill(cmd, done),
                None => self.flash(skipped.unwrap_or_else(|| "nothing to copy".into()), false),
            }
        }
    }

    // ───────────────────────── actions ─────────────────────────

    fn apply(&mut self, ctx: &Context, action: Action) {
        use Action::*;
        match action {
            Select(i) => {
                self.sel_explicit = true;
                self.set_selected(i);
            }
            Click { vi, ctrl, shift } => {
                self.sel_explicit = true;
                let path_of = |s: &Self, i: usize| s.visible.get(i).map(|&k| s.entries[k].path.clone());
                if shift {
                    let a = self.sel_anchor.unwrap_or(self.selected);
                    if !ctrl {
                        self.marks.clear();
                    }
                    for i in a.min(vi)..=a.max(vi) {
                        if let Some(p) = path_of(self, i) {
                            self.marks.insert(p);
                        }
                    }
                    self.sel_anchor = Some(a);
                } else if ctrl {
                    // like Dolphin: the item you had selected joins the selection
                    if self.marks.is_empty() && self.selected != vi {
                        if let Some(p) = path_of(self, self.selected) {
                            self.marks.insert(p);
                        }
                    }
                    if let Some(p) = path_of(self, vi) {
                        if !self.marks.remove(&p) {
                            self.marks.insert(p);
                        }
                    }
                    self.sel_anchor = Some(vi);
                } else {
                    self.marks.clear();
                    self.sel_anchor = Some(vi);
                }
                self.set_selected(vi);
            }
            ExtendSel(d) => {
                let n = self.visible.len() as isize;
                if n > 0 {
                    self.sel_explicit = true;
                    let a = *self.sel_anchor.get_or_insert(self.selected);
                    let to = (self.selected as isize).saturating_add(d).clamp(0, n - 1) as usize;
                    self.marks.clear();
                    for i in a.min(to)..=a.max(to) {
                        let p = self.entries[self.visible[i]].path.clone();
                        self.marks.insert(p);
                    }
                    self.set_selected(to);
                }
            }
            SelectAll => {
                self.marks = self.visible.iter().map(|&k| self.entries[k].path.clone()).collect();
                self.sel_explicit = true;
                self.flash(format!("{} item(s) selected", self.marks.len()), false);
            }
            Move(d) => {
                self.sel_explicit = true;
                let n = self.visible.len() as isize;
                if n > 0 {
                    self.set_selected((self.selected as isize + d).clamp(0, n - 1) as usize);
                }
            }
            Top => {
                self.sel_explicit = true;
                self.set_selected(0);
            }
            Bottom => {
                self.sel_explicit = true;
                self.set_selected(usize::MAX);
            }
            Open(i) => {
                let Some(e) = self.visible.get(i).map(|&k| self.entries[k].clone()) else { return };
                if e.is_dir {
                    self.navigate(e.path, true);
                } else if self.pick {
                    self.set_selected(i);
                    for p in self.targets() {
                        println!("{}", p.display());
                    }
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                } else {
                    spawn_detached(format!("{} {}", self.cfg.behavior.opener, sh_quote(&e.path.to_string_lossy())));
                    self.flash(format!("opened {}", e.name), false);
                }
            }
            OpenWith(i) => {
                if let Some(e) = self.visible.get(i).map(|&k| self.entries[k].clone()) {
                    spawn_detached(format!("{} {}", self.cfg.behavior.opener, sh_quote(&e.path.to_string_lossy())));
                    self.flash(format!("opened {}", e.name), false);
                }
            }
            Edit(i) => {
                if let Some(e) = self.visible.get(i).map(|&k| self.entries[k].clone()) {
                    let cmd = format!("${{EDITOR:-nvim}} {}", sh_quote(&e.path.to_string_lossy()));
                    spawn_detached(self.expand_term(&self.cfg.behavior.terminal_exec, &cmd));
                }
            }
            Navigate(p) => self.navigate(p, true),
            Parent => {
                if let Some(p) = self.cwd.parent().map(Path::to_path_buf) {
                    self.navigate(p, true);
                }
            }
            Back => {
                if let Some(p) = self.back.pop() {
                    self.fwd.push(self.cwd.clone());
                    self.set_cwd(p, true);
                }
            }
            Forward => {
                if let Some(p) = self.fwd.pop() {
                    self.back.push(self.cwd.clone());
                    self.set_cwd(p, true);
                }
            }
            ToggleMark(i) => {
                let (i, advance) = if i == usize::MAX { (self.selected, true) } else { (i, false) };
                if let Some(p) = self.visible.get(i).map(|&k| self.entries[k].path.clone()) {
                    if !self.marks.remove(&p) {
                        self.marks.insert(p);
                    }
                }
                if advance {
                    self.apply(ctx, Move(1));
                }
            }
            Copy(s) => {
                let s = if s.is_empty() {
                    self.targets().iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n")
                } else {
                    s
                };
                ctx.output_mut(|o| o.copied_text = s.clone());
                self.flash(format!("copied: {s}"), false);
            }
            PasteText(text) => {
                // our own Ctrl+C/X put the same paths on the clipboard: keep its cut/copy mode.
                // If the clipboard changed since (files copied in another app), it wins.
                let ours = self.yank.as_ref().map(|(p, _)| p.iter().map(|x| x.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n"));
                let paths = fsx::paths_from_clipboard(&text);
                if ours.as_deref() == Some(text.trim()) || (paths.is_empty() && self.yank.is_some()) {
                    self.apply(ctx, Paste);
                } else if paths.is_empty() {
                    self.flash("the clipboard has no files to paste", true);
                } else {
                    let saved = self.yank.replace((paths, false));
                    self.apply(ctx, Paste);
                    self.yank = saved;
                }
            }
            Undo => self.undo_last(),
            Run(cmd) => {
                self.submit(cmd);
            }
            TerminalHere => spawn_detached(self.expand_term(&self.cfg.behavior.terminal, "")),
            Refresh => {
                self.preview_req = None;
                self.load_dir(None);
                self.flash("refreshed", false);
            }
            ToggleHidden => {
                self.cfg.behavior.show_hidden = !self.cfg.behavior.show_hidden;
                self.load_dir(None);
            }
            CycleSort => {
                self.cfg.behavior.sort = self.cfg.behavior.sort.next();
                self.load_dir(None);
            }
            Rename => {
                if let Some(e) = self.current() {
                    let q = sh_quote(&e.name);
                    self.prefill(format!("mv -- {q} {q}"));
                }
            }
            Delete => {
                let t = self.quoted_targets(true);
                if !t.is_empty() {
                    let trash = self.cfg.behavior.trash_cmd.trim();
                    // "gio trash" (the old default) fails on fstab drives under /mnt: use the built-in trash
                    let cmd = if trash.is_empty() || trash == "gio trash --" || trash.starts_with("hyprfm --trash") {
                        let exe = std::env::current_exe().ok();
                        let on_path = preview::which("hyprfm") && exe.as_ref().map_or(false, |e| std::fs::canonicalize(e).ok() == std::env::var_os("PATH").and_then(|p| std::env::split_paths(&p).map(|d| d.join("hyprfm")).find(|c| c.is_file())).and_then(|c| std::fs::canonicalize(c).ok()));
                        let bin = if on_path { "hyprfm".to_string() } else { exe.map(|e| sh_quote(&e.to_string_lossy())).unwrap_or_else(|| "hyprfm".into()) };
                        format!("{bin} --trash --")
                    } else if preview::which(first_program(trash)) {
                        trash.to_string()
                    } else {
                        "rm -rI --".into()
                    };
                    let n = self.targets().len();
                    if cmd.starts_with("rm ") {
                        self.prefill(format!("{cmd} {t}")); // permanent: always confirm
                    } else {
                        self.marks.clear();
                        if cmd.contains("--trash") && self.cfg.behavior.auto_run {
                            self.undo.push(UndoOp::Trash { since: trash::journal_len() });
                        }
                        self.run_or_prefill(format!("{cmd} {t}"), format!("moved {n} item(s) to the trash — Ctrl+Z to undo"));
                    }
                }
            }
            NewDir => self.prefill("mkdir -p -- ".into()),
            NewFile => self.prefill("touch -- ".into()),
            Yank(cut) => {
                let t = self.targets();
                if !t.is_empty() {
                    let text = t.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n");
                    ctx.output_mut(|o| o.copied_text = text);
                    self.flash(format!("{} {} item(s) — paste with p / Ctrl+V", if cut { "cut" } else { "copied" }, t.len()), false);
                    self.yank = Some((t, cut));
                }
            }
            Paste => {
                if let Some((paths, cut)) = self.yank.clone() {
                    let target = self.paste_target(&paths);
                    let (cmd, done, skipped) = self.plan_paste(&paths, cut, &target);
                    match cmd {
                        Some(cmd) => {
                            let msg = match &skipped { Some(s) => format!("{done} ({s})"), None => done };
                            self.run_or_prefill(cmd, msg);
                        }
                        None => self.flash(skipped.unwrap_or_else(|| "nothing to paste".into()), false),
                    }
                    if cut {
                        self.yank = None;
                    }
                } else {
                    self.flash("nothing to paste (c / x to copy or cut)", true);
                }
            }
            FocusTerm => {
                self.cfg.layout.show_terminal = true;
                self.focus_term_next = true;
            }
            FocusFilter => self.focus_filter_next = true,
            ClearFilter => {
                if !self.filter.is_empty() {
                    self.filter.clear();
                    self.refilter(None);
                } else {
                    self.marks.clear();
                }
                ctx.memory_mut(|m| m.surrender_focus(Id::new(FILTER_ID)));
            }
            ToggleHelp => self.show_help = !self.show_help,
            TogglePlaces => self.cfg.layout.show_places = !self.cfg.layout.show_places,
            TogglePreview => {
                self.cfg.layout.show_preview = !self.cfg.layout.show_preview;
                self.preview_req = None;
                self.request_preview();
            }
            ToggleTerminal => {
                let show = !self.cfg.layout.show_terminal;
                self.cfg.layout.show_terminal = show;
                self.focus_term_next = show;
            }
            Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
        }
    }

    // ───────────────────────── panels ─────────────────────────

    fn icon_color(&self, e: &Entry) -> (String, Color32) {
        let i = &self.cfg.icons;
        let c = &self.c;
        match e.kind() {
            Kind::Dir => (i.dir.clone(), c.dir),
            Kind::Link => (i.link.clone(), c.link),
            Kind::Exec => (i.exec.clone(), c.exec),
            Kind::Image => (i.image.clone(), self.pal.colors[5]),
            Kind::Video => (i.video.clone(), self.pal.colors[1]),
            Kind::Audio => (i.audio.clone(), self.pal.colors[6]),
            Kind::Archive => (i.archive.clone(), self.pal.colors[3]),
            Kind::Code => (i.code.clone(), c.text),
            Kind::Doc => (i.doc.clone(), self.pal.colors[9]),
            Kind::File => (i.file.clone(), c.text),
        }
    }

    fn top_bar(&mut self, ctx: &Context, actions: &mut Vec<Action>) {
        let c = self.c;
        egui::TopBottomPanel::top("top")
            .frame(Frame::none().fill(c.bg).inner_margin(Margin::symmetric(12.0, 8.0)))
            .show_separator_line(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let nav = |ui: &mut Ui, enabled: bool, icon: &str, tip: &str| {
                        ui.add_enabled(enabled, Button::new(RichText::new(icon).size(16.0)).frame(false)).on_hover_text(tip).clicked()
                    };
                    if nav(ui, !self.back.is_empty(), "⬅", "Back (Alt+←, u)") {
                        actions.push(Action::Back);
                    }
                    if nav(ui, !self.fwd.is_empty(), "➡", "Forward (Alt+→, U)") {
                        actions.push(Action::Forward);
                    }
                    if nav(ui, self.cwd.parent().is_some(), "⬆", "Parent (h, Backspace)") {
                        actions.push(Action::Parent);
                    }
                    ui.add_space(8.0);

                    // breadcrumbs
                    let home = dirs::home_dir().unwrap_or_default();
                    let (mut acc, rest, root_label) = match self.cwd.strip_prefix(&home) {
                        Ok(r) => (home.clone(), r.to_path_buf(), "~"),
                        Err(_) => (PathBuf::from("/"), self.cwd.strip_prefix("/").unwrap_or(&self.cwd).to_path_buf(), "/"),
                    };
                    let comps: Vec<String> = rest.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
                    let crumb = |ui: &mut Ui, label: &str, last: bool| {
                        let t = RichText::new(label).color(if last { c.accent } else { c.muted });
                        ui.add(Button::new(if last { t.strong() } else { t }).frame(false)).clicked()
                    };
                    if crumb(ui, root_label, comps.is_empty()) {
                        actions.push(Action::Navigate(acc.clone()));
                    }
                    for (n, comp) in comps.iter().enumerate() {
                        ui.label(RichText::new("›").color(c.muted));
                        acc.push(comp);
                        if crumb(ui, comp, n + 1 == comps.len()) {
                            actions.push(Action::Navigate(acc.clone()));
                        }
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let toggle = |ui: &mut Ui, on: bool, label: &str, tip: &str| {
                            let t = RichText::new(label).color(if on { c.accent } else { c.muted });
                            ui.add(Button::new(t).frame(false)).on_hover_text(tip).clicked()
                        };
                        if toggle(ui, self.cfg.layout.show_terminal, ">_", "Terminal (Ctrl+J)") {
                            actions.push(Action::ToggleTerminal);
                        }
                        if toggle(ui, self.cfg.layout.show_preview, "👁", "Preview (Ctrl+P)") {
                            actions.push(Action::TogglePreview);
                        }
                        if toggle(ui, self.cfg.layout.show_places, "☰", "Places (Ctrl+B)") {
                            actions.push(Action::TogglePlaces);
                        }
                        if toggle(ui, self.cfg.behavior.show_hidden, ".*", "Hidden files (. / Ctrl+H)") {
                            actions.push(Action::ToggleHidden);
                        }
                        if toggle(ui, true, &format!("sort: {}", self.cfg.behavior.sort.label()), "Cycle sort (s)") {
                            actions.push(Action::CycleSort);
                        }
                        ui.add_space(6.0);
                        let resp = Frame::none()
                            .fill(c.surface)
                            .rounding(Rounding::same(self.cfg.theme.rounding))
                            .inner_margin(Margin::symmetric(10.0, 5.0))
                            .show(ui, |ui| {
                                ui.add(
                                    TextEdit::singleline(&mut self.filter)
                                        .id(Id::new(FILTER_ID))
                                        .frame(false)
                                        .desired_width(200.0)
                                        .hint_text(RichText::new("🔍  filter   /").color(c.muted)),
                                )
                            })
                            .inner;
                        if self.focus_filter_next {
                            resp.request_focus();
                            self.focus_filter_next = false;
                        }
                        if resp.changed() {
                            self.sel_explicit = !self.filter.is_empty();
                            self.refilter(None);
                        }
                        if resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                            actions.push(Action::Open(self.selected));
                        }
                    });
                });
            });
    }

    fn status_bar(&mut self, ctx: &Context) {
        let c = self.c;
        egui::TopBottomPanel::bottom("status")
            .frame(Frame::none().fill(c.bg).inner_margin(Margin::symmetric(12.0, 5.0)))
            .show_separator_line(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let small = |s: String, col: Color32| RichText::new(s).small().color(col);
                    ui.label(small(format!("{} items", self.visible.len()), c.muted));
                    if !self.filter.is_empty() {
                        ui.label(small(format!("of {} · filter “{}”", self.entries.len(), self.filter), c.muted));
                    }
                    if !self.marks.is_empty() {
                        ui.label(small(format!("• {} marked", self.marks.len()), c.accent));
                    }
                    if let Some((p, cut)) = &self.yank {
                        ui.label(small(format!("{} {} in clipboard", if *cut { "cut:" } else { "copied:" }, p.len()), c.muted));
                    }
                    if let Some(e) = self.current() {
                        ui.label(small(
                            format!("{}  {}  {}", fsx::mode_string(e.mode, e.is_dir), if e.is_dir { String::new() } else { fsx::human_size(e.size) }, e.name),
                            c.muted,
                        ));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let busy = self.shell.is_busy();
                        let label = match (busy, self.cfg.layout.show_terminal) {
                            (true, _) => "• bash running",
                            (false, true) => "• bash",
                            (false, false) => "• bash  ( ` to open )",
                        };
                        let col = if busy { self.pal.colors[3] } else { c.success };
                        let resp = ui.add(Button::new(small(label.into(), col)).frame(false)).on_hover_text("Show / hide the bash prompt (` · : · Ctrl+J, Esc hides)");
                        if resp.clicked() {
                            let show = !self.cfg.layout.show_terminal;
                            self.cfg.layout.show_terminal = show;
                            self.focus_term_next = show;
                        }
                        if let Some(e) = &self.cfg_error {
                            ui.label(small(format!("⚠ {e}"), c.error));
                        }
                        if let Some((m, _, err)) = &self.flash {
                            ui.label(small(m.clone(), if *err { c.error } else { c.accent }));
                        }
                    });
                });
            });
    }

    fn row_bg(&self, ui: &Ui, rect: Rect, selected: bool, hovered: bool) {
        let r = Rounding::same(self.cfg.theme.rounding * 0.6);
        if selected {
            ui.painter().rect_filled(rect, r, self.c.selection);
        } else if hovered {
            ui.painter().rect_filled(rect, r, self.c.selection.gamma_multiply(0.45));
        }
    }

    fn places_panel(&mut self, ctx: &Context, actions: &mut Vec<Action>) {
        let c = self.c;
        egui::SidePanel::left("places")
            .resizable(true)
            .default_width(self.cfg.layout.places_width)
            .width_range(120.0..=400.0)
            .frame(Frame::none().fill(c.surface).inner_margin(Margin::symmetric(8.0, 12.0)))
            .show_separator_line(false)
            .show(ctx, |ui| {
                ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let section = |ui: &mut Ui, s: &str| {
                        ui.add_space(6.0);
                        ui.label(RichText::new(s).small().strong().color(c.muted));
                        ui.add_space(2.0);
                    };
                    let mut place = |ui: &mut Ui, icon: &str, name: &str, path: &Path| {
                        let h = self.cfg.theme.row_height;
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
                        let active = self.cwd == path;
                        self.row_bg(ui, rect, active, resp.hovered());
                        let fs = self.cfg.theme.font_size;
                        let p = ui.painter();
                        p.text(pos2(rect.min.x + 10.0, rect.center().y), Align2::LEFT_CENTER, icon, FontId::proportional(fs), if active { c.accent } else { c.dir });
                        let usage = self.usage.get(path).copied();
                        let mut name_right = rect.max.x - 6.0;
                        let mut tip = path.display().to_string();
                        if let Some((used, avail, total)) = usage {
                            let f = fsx::usage_fraction(used, avail);
                            let col = if f >= 0.9 { c.error } else if f >= 0.75 { self.pal.colors[3] } else { c.accent };
                            let small = FontId::proportional(fs * 0.78);
                            p.text(pos2(rect.max.x - 8.0, rect.center().y - 2.0), Align2::RIGHT_CENTER, format!("{:.0}%", f * 100.0), small, if f >= 0.75 { col } else { c.muted });
                            name_right = rect.max.x - 8.0 - fs * 2.6;
                            let x0 = rect.min.x + 10.0 + fs * 1.8;
                            let x1 = rect.max.x - 8.0;
                            let y = rect.max.y - 4.0;
                            p.line_segment([pos2(x0, y), pos2(x1, y)], Stroke::new(2.0_f32, c.border));
                            p.line_segment([pos2(x0, y), pos2(x0 + (x1 - x0) * f, y)], Stroke::new(2.0_f32, col));
                            tip = format!("{tip}\n{} free of {} ({:.0}% used)", fsx::human_size(avail), fsx::human_size(total), f * 100.0);
                        }
                        let name_rect = Rect::from_min_max(rect.min, pos2(name_right, rect.max.y));
                        p.with_clip_rect(name_rect).text(
                            pos2(rect.min.x + 10.0 + fs * 1.8, rect.center().y - if usage.is_some() { 2.0 } else { 0.0 }),
                            Align2::LEFT_CENTER,
                            name,
                            FontId::proportional(fs),
                            if active { c.accent } else { c.text },
                        );
                        if resp.on_hover_text(tip).clicked() {
                            actions.push(Action::Navigate(path.to_path_buf()));
                        }
                    };
                    section(ui, "PLACES");
                    let std_dirs = [
                        ("🏠", "Home", dirs::home_dir()),
                        ("🖥", "Desktop", dirs::desktop_dir()),
                        ("📄", "Documents", dirs::document_dir()),
                        ("⬇", "Downloads", dirs::download_dir()),
                        ("🖼", "Pictures", dirs::picture_dir()),
                        ("🎵", "Music", dirs::audio_dir()),
                        ("🎬", "Videos", dirs::video_dir()),
                    ];
                    let home = dirs::home_dir();
                    for (icon, name, p) in std_dirs {
                        if let Some(p) = p.filter(|p| p.is_dir()) {
                            if name != "Home" && Some(&p) == home.as_ref() {
                                continue;
                            }
                            place(ui, icon, name, &p);
                        }
                    }
                    place(ui, "💻", "Root", Path::new("/"));
                    if let Some(t) = dirs::data_dir().map(|d| d.join("Trash/files")).filter(|p| p.is_dir()) {
                        place(ui, "🗑", "Trash", &t);
                    }
                    if !self.cfg.bookmarks.is_empty() {
                        section(ui, "BOOKMARKS");
                        for b in self.cfg.bookmarks.clone() {
                            place(ui, b.icon.as_deref().unwrap_or("★"), &b.name, &expand_tilde(&b.path));
                        }
                    }
                    if !self.devices.is_empty() {
                        section(ui, "DEVICES");
                        for (n, p) in self.devices.clone() {
                            place(ui, "💽", &n, &p);
                        }
                    }
                });
            });
    }

    fn preview_panel(&mut self, ctx: &Context) {
        let c = self.c;
        let mut new_size = None;
        egui::SidePanel::right("preview")
            .resizable(true)
            .default_width(self.cfg.layout.preview_width)
            .width_range(220.0..=1400.0)
            .frame(Frame::none().fill(c.surface).inner_margin(Margin::symmetric(14.0, 12.0)))
            .show_separator_line(false)
            .show(ctx, |ui| {
                let Some(e) = self.current().cloned() else {
                    ui.centered_and_justified(|ui| ui.label(RichText::new("nothing selected").color(c.muted)));
                    return;
                };
                let fs = self.cfg.theme.font_size;
                let (icon, col) = self.icon_color(&e);
                ui.horizontal(|ui| {
                    ui.label(RichText::new(icon).size(fs * 2.0).color(col));
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add(Label::new(RichText::new(&e.name).strong().size(fs * 1.12)).truncate());
                        let mut meta = vec![fsx::mode_string(e.mode, e.is_dir), fsx::rel_time(e.modified)];
                        if !e.is_dir {
                            meta.insert(0, fsx::human_size(e.size));
                        }
                        ui.label(RichText::new(meta.join("  ·  ")).small().color(c.muted));
                    });
                });
                let loading = self.preview.pending != self.preview_meta.as_ref().map(|m| m.id);
                ui.horizontal(|ui| {
                    if let Some(m) = &self.preview_meta {
                        ui.label(
                            RichText::new(format!("{}  ·  via {}  ·  {} ms", m.mime, m.previewer, m.elapsed.as_millis()))
                                .small()
                                .color(c.muted),
                        );
                    }
                    if loading {
                        ui.spinner();
                    }
                });
                ui.add_space(4.0);
                let r = ui.available_rect_before_wrap();
                ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0_f32, c.border));
                ui.add_space(8.0);

                let row_h = ui.fonts(|f| f.row_height(&self.mono));
                let char_w = ui.fonts(|f| f.glyph_width(&self.mono, 'M')).max(1.0);
                let avail = ui.available_size();
                new_size = Some(((avail.x / char_w) as usize, (avail.y / row_h) as usize));

                ui.spacing_mut().item_spacing.y = 0.0;
                ScrollArea::both()
                    .id_salt(("preview", &e.path))
                    .auto_shrink([false, false])
                    .show_rows(ui, row_h, self.preview_lines.len(), |ui, range| {
                        for i in range {
                            ui.add(Label::new(self.preview_lines[i].clone()).extend());
                        }
                    });
            });
        if let Some((w, h)) = new_size {
            let (ow, oh) = self.preview_size;
            if w.abs_diff(ow) >= 6 || h.abs_diff(oh) >= 4 {
                self.preview_size = (w.max(10), h.max(5));
                self.preview_req = None;
                self.request_preview();
            }
        }
    }

    fn terminal_panel(&mut self, ctx: &Context, actions: &mut Vec<Action>) {
        let c = self.c;
        egui::TopBottomPanel::bottom("terminal")
            .resizable(true)
            .default_height(self.cfg.layout.terminal_height)
            .height_range(80.0..=900.0)
            .frame(Frame::none().fill(c.surface).inner_margin(Margin::symmetric(12.0, 8.0)))
            .show_separator_line(false)
            .show(ctx, |ui| self.terminal_contents(ui, actions));
    }

    /// Quake-style bash dropdown floating over the file list.
    fn terminal_overlay(&mut self, ctx: &Context, actions: &mut Vec<Action>) {
        let c = self.c;
        let screen = ctx.screen_rect();
        let w = (screen.width() - 48.0).max(300.0);
        let h = self.cfg.layout.terminal_height.clamp(120.0, screen.height() * 0.7);
        egui::Area::new(Id::new("term-overlay"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_BOTTOM, [0.0, -34.0])
            .show(ctx, |ui| {
                Frame::none()
                    .fill(c.surface)
                    .stroke(Stroke::new(1.0_f32, c.accent.gamma_multiply(0.5)))
                    .rounding(Rounding::same(self.cfg.theme.rounding))
                    .shadow(egui::epaint::Shadow { offset: vec2(0.0, 10.0), blur: 30.0, spread: 0.0, color: Color32::from_black_alpha(120) })
                    .inner_margin(Margin::symmetric(12.0, 8.0))
                    .show(ui, |ui| {
                        ui.set_width(w - 24.0);
                        ui.set_height(h);
                        self.terminal_contents(ui, actions);
                    });
            });
    }

    fn terminal_contents(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let c = self.c;
        {
            {
                let row_h = ui.fonts(|f| f.row_height(&self.mono));
                let out_h = (ui.available_height() - row_h - 16.0).max(row_h);
                ui.spacing_mut().item_spacing.y = 0.0;
                ScrollArea::both()
                    .id_salt("term-out")
                    .max_height(out_h)
                    .auto_shrink([false, false])
                    .stick_to_bottom(true)
                    .show_rows(ui, row_h, self.term.len(), |ui, range| {
                        for i in range {
                            ui.add(Label::new(self.term[i].clone()).extend());
                        }
                    });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if self.shell.is_busy() {
                        ui.spinner();
                    }
                    ui.label(RichText::new(format!("{} ❯", tildify(&self.cwd))).font(self.mono.clone()).color(c.accent).strong());
                    let id = Id::new(TERM_ID);
                    let mut out = TextEdit::singleline(&mut self.cmd)
                        .id(id)
                        .font(self.mono.clone())
                        .frame(false)
                        .desired_width(f32::INFINITY)
                        .hint_text(RichText::new("type any bash command · Tab completes · ↑↓ history · $f selected · $fs marked · $d cwd").color(c.muted.gamma_multiply(0.7)))
                        .show(ui);
                    if self.term_cursor_end {
                        let n = self.cmd.chars().count();
                        out.state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(n))));
                        out.state.store(ui.ctx(), id);
                        self.term_cursor_end = false;
                    }
                    if self.focus_term_next {
                        out.response.request_focus();
                        self.focus_term_next = false;
                    }
                    self.term_had_focus = out.response.has_focus();
                    if out.response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                        actions.push(Action::Run(std::mem::take(&mut self.cmd)));
                        self.focus_term_next = true;
                    }
                });
            }
        }
    }

    fn file_list(&mut self, ctx: &Context, actions: &mut Vec<Action>) {
        let c = self.c;
        egui::CentralPanel::default()
            .frame(Frame::none().fill(c.bg).inner_margin(Margin::symmetric(8.0, 6.0)))
            .show(ctx, |ui| {
                if let Some(err) = &self.list_error {
                    ui.centered_and_justified(|ui| ui.label(RichText::new(format!("⚠ {err}")).color(c.error)));
                    return;
                }
                if self.visible.is_empty() {
                    let msg = if self.filter.is_empty() { "empty folder" } else { "no matches" };
                    ui.centered_and_justified(|ui| ui.label(RichText::new(msg).color(c.muted)));
                    return;
                }
                let row_h = self.cfg.theme.row_height;
                ui.spacing_mut().item_spacing.y = 0.0;
                let mut sa = ScrollArea::vertical().auto_shrink([false, false]);
                if self.scroll_to_sel && self.list_view_h > 0.0 {
                    let y = self.selected as f32 * row_h;
                    let mut off = self.list_offset;
                    if y < off {
                        off = y;
                    } else if y + row_h > off + self.list_view_h {
                        off = y + row_h - self.list_view_h;
                    }
                    if off != self.list_offset {
                        sa = sa.vertical_scroll_offset(off);
                    }
                }
                self.scroll_to_sel = false;
                let out = sa.show_rows(ui, row_h, self.visible.len(), |ui, range| {
                    for vi in range {
                        self.draw_row(ui, vi, actions);
                    }
                });
                self.list_offset = out.state.offset.y;
                self.list_view_h = out.inner_rect.height();
            });
    }

    fn draw_row(&self, ui: &mut Ui, vi: usize, actions: &mut Vec<Action>) {
        let e = &self.entries[self.visible[vi]];
        let c = self.c;
        let t = &self.cfg.theme;
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(vec2(w, t.row_height), Sense::click());
        let inner = rect.shrink2(vec2(2.0, 1.5));
        let sel = vi == self.selected;
        let marked = self.marks.contains(&e.path);
        if marked {
            let r = Rounding::same(self.cfg.theme.rounding * 0.6);
            ui.painter().rect_filled(inner, r, c.accent.gamma_multiply(if sel { 0.42 } else { 0.26 }));
            if resp.hovered() {
                ui.painter().rect_stroke(inner, r, Stroke::new(1.0_f32, c.accent.gamma_multiply(0.6)));
            }
        } else {
            self.row_bg(ui, inner, sel, resp.hovered());
        }
        if sel && !self.marks.is_empty() {
            // cursor inside a multi-selection: outline instead of a second fill
            ui.painter().rect_stroke(inner, Rounding::same(self.cfg.theme.rounding * 0.6), Stroke::new(1.5_f32, c.accent));
        }
        let p = ui.painter();
        if marked {
            p.rect_filled(Rect::from_min_size(inner.min + vec2(1.0, 5.0), vec2(3.0, inner.height() - 10.0)), 2.0, c.accent);
        }
        let (icon, col) = self.icon_color(e);
        let font = FontId::proportional(t.font_size);
        let small = FontId::proportional(t.font_size * 0.86);
        let cy = inner.center().y;
        let mut x = inner.min.x + 12.0;
        p.text(pos2(x, cy), Align2::LEFT_CENTER, icon, font.clone(), col);
        x += t.font_size * 1.9;
        let mut right = inner.max.x - 12.0;
        if self.cfg.layout.show_modified && w > 560.0 {
            p.text(pos2(right, cy), Align2::RIGHT_CENTER, fsx::rel_time(e.modified), small.clone(), c.muted);
            right -= 92.0;
        }
        if self.cfg.layout.show_size && w > 400.0 {
            if !e.is_dir {
                p.text(pos2(right, cy), Align2::RIGHT_CENTER, fsx::human_size(e.size), small.clone(), c.muted);
            }
            right -= 78.0;
        }
        let name_col = if marked {
            c.accent
        } else {
            let base = match e.kind() {
                Kind::Dir => c.dir,
                Kind::Exec => c.exec,
                Kind::Link => c.link,
                _ => c.text,
            };
            if e.hidden() { base.gamma_multiply(0.6) } else { base }
        };
        let name_rect = Rect::from_min_max(pos2(x, inner.min.y), pos2(right - 8.0, inner.max.y));
        let label = if e.is_link {
            let target = std::fs::read_link(&e.path).map(|t| t.display().to_string()).unwrap_or_default();
            format!("{}  →  {target}", e.name)
        } else {
            e.name.clone()
        };
        p.with_clip_rect(name_rect).text(pos2(x, cy), Align2::LEFT_CENTER, label, font, name_col);

        if resp.secondary_clicked() {
            if marked {
                actions.push(Action::Select(vi));
            } else {
                actions.push(Action::Click { vi, ctrl: false, shift: false });
            }
        }
        let mods = ui.input(|i| i.modifiers);
        if resp.double_clicked() && !mods.ctrl && !mods.shift {
            actions.push(Action::Open(vi));
        } else if resp.clicked() {
            actions.push(Action::Click { vi, ctrl: mods.ctrl || mods.command, shift: mods.shift });
        }
        resp.context_menu(|ui| {
            ui.set_min_width(220.0);
            let mut item = |ui: &mut Ui, label: &str, hint: &str, a: Action| {
                let b = Button::new(label).shortcut_text(hint).frame(false);
                if ui.add(b).clicked() {
                    actions.push(a);
                    ui.close_menu();
                }
            };
            item(ui, "Open", "Enter", Action::Open(vi));
            item(ui, "Open with default app", "o", Action::OpenWith(vi));
            item(ui, "Edit in $EDITOR", "e", Action::Edit(vi));
            ui.separator();
            item(ui, "Copy", "c", Action::Yank(false));
            item(ui, "Cut", "x", Action::Yank(true));
            if self.yank.is_some() {
                item(ui, if e.is_dir { "Paste into this folder" } else { "Paste here" }, "p", Action::Paste);
            }
            item(ui, "Copy path", "y", Action::Copy(String::new()));
            ui.separator();
            item(ui, "Rename…", "F2", Action::Rename);
            item(ui, "Move to trash…", "Del", Action::Delete);
            item(ui, if marked { "Unmark" } else { "Mark" }, "Space", Action::ToggleMark(vi));
            ui.separator();
            item(ui, "New file…", "a", Action::NewFile);
            item(ui, "New folder…", "A", Action::NewDir);
            item(ui, "Open terminal here", "t", Action::TerminalHere);
        });
    }

    fn help_window(&mut self, ctx: &Context) {
        let c = self.c;
        let keys: &[(&str, &str)] = &[
            ("j / k  ↑ / ↓", "move"),
            ("l / Enter / →", "open folder or file"),
            ("h / Backspace / ←", "parent folder"),
            ("u / U  Alt+← / →", "back / forward"),
            ("g / G", "top / bottom"),
            ("Ctrl+click · Space", "add / remove from the selection"),
            ("Shift+click · Shift+↑↓", "select a range (Ctrl+Shift+click adds it)"),
            ("Ctrl+A", "select all"),
            ("/  Ctrl+F", "fuzzy filter (Up/Down + Enter work while typing)"),
            (":  Ctrl+L", "focus bash prompt"),
            ("c / x / p  Ctrl+C/X/V", "copy / cut / paste (also files copied in Dolphin/Nautilus)"),
            ("z  Ctrl+Z", "undo: trash, paste, move"),
            ("r / F2", "rename (mv)"),
            ("d / Del", "trash (gio trash)"),
            ("a / A", "new file / folder"),
            ("y", "copy path to clipboard"),
            ("o / e / t", "xdg-open / $EDITOR / terminal here"),
            (". / Ctrl+H", "toggle hidden files"),
            ("s", "cycle sort"),
            ("Ctrl+B / P / J", "toggle places / preview / terminal"),
            ("`  (backtick)", "show / hide bash (Esc hides while typing)"),
            ("F5", "refresh"),
            ("q", "quit"),
            ("— in the prompt —", ""),
            ("Tab · ↑↓ · Ctrl+C · Ctrl+L", "complete · history · interrupt · clear"),
            ("$f  $fs  $d", "selected file · marked files (array) · cwd"),
        ];
        let mut open = self.show_help;
        egui::Window::new(RichText::new("Keys").strong())
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .frame(Frame::window(&ctx.style()).inner_margin(Margin::same(16.0)))
            .show(ctx, |ui| {
                egui::Grid::new("keys").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
                    for (k, d) in keys {
                        ui.label(RichText::new(*k).font(self.mono.clone()).color(c.accent));
                        ui.label(RichText::new(*d).color(c.text));
                        ui.end_row();
                    }
                });
                ui.add_space(8.0);
                ui.label(RichText::new(format!("config: {}", self.cfg_path.display())).small().color(c.muted));
            });
        self.show_help = open;
    }
}

impl eframe::App for HyprFm {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        self.poll_background(ctx);
        let mut actions = self.handle_keys(ctx);
        self.handle_drops(ctx);
        self.top_bar(ctx, &mut actions);
        self.status_bar(ctx);
        let overlay = self.overlay_terminal();
        if self.cfg.layout.show_terminal && !overlay {
            self.terminal_panel(ctx, &mut actions);
        }
        if self.cfg.layout.show_places {
            self.places_panel(ctx, &mut actions);
        }
        if self.cfg.layout.show_preview {
            self.preview_panel(ctx);
        }
        self.file_list(ctx, &mut actions);
        if self.cfg.layout.show_terminal && overlay {
            self.terminal_overlay(ctx, &mut actions);
        }
        if self.show_help {
            self.help_window(ctx);
        }
        for a in actions {
            self.apply(ctx, a);
        }
        ctx.request_repaint_after(Duration::from_millis(1000));
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }
}

#[cfg(test)]
mod tests {
    use super::first_program;

    #[test]
    fn first_program_skips_env_assignments() {
        assert_eq!(first_program("FOO=1 BAR=2 nvim x"), "nvim");
        assert_eq!(first_program("ls -la"), "ls");
    }
}
