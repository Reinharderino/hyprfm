//! Preview engine: picks a console previewer for the selected entry, runs it
//! on a worker thread with a timeout and output cap, and caches results.

use std::collections::HashMap;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime};

use crate::config::{Config, Previewer};
use crate::fsx::sh_quote;
use crate::shell::Notify;

#[derive(Clone)]
pub struct PreviewConfig {
    pub previewers: Vec<Previewer>,
    pub timeout: Duration,
    pub max_bytes: usize,
}

impl From<&Config> for PreviewConfig {
    fn from(c: &Config) -> Self {
        Self {
            previewers: c.previewers.clone(),
            timeout: Duration::from_millis(c.behavior.preview_timeout_ms),
            max_bytes: c.behavior.preview_max_bytes,
        }
    }
}

pub struct Request {
    pub id: u64,
    pub path: PathBuf,
    pub is_dir: bool,
    pub cols: usize,
    pub rows: usize,
}

#[derive(Clone)]
#[allow(dead_code)]
pub struct Output {
    pub id: u64,
    pub path: PathBuf,
    pub mime: String,
    pub previewer: String,
    pub text: String,
    pub elapsed: Duration,
}

enum Msg {
    Req(Request),
    Config(PreviewConfig),
}

pub struct PreviewEngine {
    tx: Sender<Msg>,
    rx: Receiver<Output>,
    next: u64,
    pub pending: Option<u64>,
}

impl PreviewEngine {
    pub fn new(cfg: PreviewConfig, notify: Notify) -> Self {
        let (tx, wrx) = channel::<Msg>();
        let (wtx, rx) = channel::<Output>();
        std::thread::spawn(move || worker(cfg, wrx, wtx, notify));
        Self { tx, rx, next: 1, pending: None }
    }

    pub fn request(&mut self, path: &Path, is_dir: bool, cols: usize, rows: usize) -> u64 {
        let id = self.next;
        self.next += 1;
        self.pending = Some(id);
        let _ = self.tx.send(Msg::Req(Request { id, path: path.to_path_buf(), is_dir, cols, rows }));
        id
    }

    pub fn set_config(&self, cfg: PreviewConfig) {
        let _ = self.tx.send(Msg::Config(cfg));
    }

    pub fn try_recv(&mut self) -> Option<Output> {
        self.rx.try_recv().ok()
    }
}

type CacheKey = (PathBuf, Option<SystemTime>, usize, usize);

fn worker(mut cfg: PreviewConfig, rx: Receiver<Msg>, tx: Sender<Output>, notify: Notify) {
    let mut have: HashMap<String, bool> = HashMap::new();
    let mut cache: HashMap<CacheKey, Output> = HashMap::new();
    while let Ok(first) = rx.recv() {
        // drain the queue: only the latest request matters
        let mut req = None;
        let mut handle = |m: Msg, req: &mut Option<Request>, cfg: &mut PreviewConfig| match m {
            Msg::Req(r) => *req = Some(r),
            Msg::Config(c) => {
                *cfg = c;
                cache.clear();
            }
        };
        handle(first, &mut req, &mut cfg);
        while let Ok(m) = rx.try_recv() {
            handle(m, &mut req, &mut cfg);
        }
        let Some(req) = req else { continue };

        let mtime = std::fs::metadata(&req.path).and_then(|m| m.modified()).ok();
        let key = (req.path.clone(), mtime, req.cols / 8, req.rows / 8);
        if let Some(hit) = cache.get(&key) {
            let mut o = hit.clone();
            o.id = req.id;
            let _ = tx.send(o);
            notify();
            continue;
        }

        let start = Instant::now();
        let mime = if req.is_dir { "inode/directory".to_string() } else { detect_mime(&req.path) };
        let mut has = |prog: &str| *have.entry(prog.to_string()).or_insert_with(|| which(prog));
        let chosen = select(&cfg.previewers, &req.path, req.is_dir, &mime, &mut has).cloned();
        let (name, text) = match chosen {
            Some(p) => {
                let cmd = expand(&p.command, &req.path, req.cols, req.rows, &mime);
                let cwd = req.path.parent().unwrap_or(Path::new("/"));
                (p.name.clone(), run_capture(&cmd, cwd, cfg.timeout, cfg.max_bytes, req.cols, req.rows))
            }
            None => {
                let q = sh_quote(&req.path.to_string_lossy());
                let cmd = format!("file -b {q}; echo; stat {q}");
                ("file".into(), run_capture(&cmd, Path::new("/"), cfg.timeout, cfg.max_bytes, req.cols, req.rows))
            }
        };
        let out = Output { id: req.id, path: req.path.clone(), mime, previewer: name, text, elapsed: start.elapsed() };
        if cache.len() > 256 {
            cache.clear();
        }
        cache.insert(key, out.clone());
        let _ = tx.send(out);
        notify();
    }
}

pub fn which(prog: &str) -> bool {
    if prog.contains('/') {
        return Path::new(prog).exists();
    }
    std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|d| d.join(prog).is_file()))
        .unwrap_or(false)
}

pub fn detect_mime(path: &Path) -> String {
    Command::new("file")
        .args(["--mime-type", "-b", "-L", "--"])
        .arg(path)
        .stderr(Stdio::null())
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}

/// First previewer that matches the entry and whose program is installed.
pub fn select<'a>(
    previewers: &'a [Previewer],
    path: &Path,
    is_dir: bool,
    mime: &str,
    has: &mut dyn FnMut(&str) -> bool,
) -> Option<&'a Previewer> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    previewers.iter().find(|p| {
        let matches = if is_dir {
            p.dirs
        } else {
            (!ext.is_empty() && p.extensions.iter().any(|e| e.eq_ignore_ascii_case(&ext)))
                || p.mime.iter().any(|m| !mime.is_empty() && mime.starts_with(m.as_str()))
        };
        matches && p.command.split_whitespace().next().map(|prog| has(prog)).unwrap_or(false)
    })
}

pub fn expand(cmd: &str, path: &Path, cols: usize, rows: usize, mime: &str) -> String {
    let ext = path.extension().map(|e| e.to_string_lossy().to_string()).unwrap_or_default();
    cmd.replace("{path}", &sh_quote(&path.to_string_lossy()))
        .replace("{w}", &cols.max(10).to_string())
        .replace("{h}", &rows.max(5).to_string())
        .replace("{mime}", &sh_quote(mime))
        .replace("{ext}", &sh_quote(&ext))
}

/// Run a shell snippet, capturing stdout+stderr, with a timeout and size cap.
pub fn run_capture(cmd: &str, cwd: &Path, timeout: Duration, max_bytes: usize, cols: usize, rows: usize) -> String {
    let child = Command::new("bash")
        .arg("-c")
        .arg(format!("{{ {cmd} ; }} 2>&1"))
        .current_dir(cwd)
        .env("COLUMNS", cols.to_string())
        .env("LINES", rows.to_string())
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .env("CLICOLOR_FORCE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return format!("failed to run previewer: {e}"),
    };
    let pgid = child.id();
    let stdout = child.stdout.take().expect("stdout");
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout.take(max_bytes as u64).read_to_end(&mut buf);
        buf
    });
    let start = Instant::now();
    let mut timed_out = false;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() > timeout => {
                timed_out = true;
                break;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(_) => break,
        }
    }
    // kill the whole group (also covers output-cap or lingering grandchildren)
    let _ = Command::new("kill").args(["-s", "KILL", "--", &format!("-{pgid}")]).stderr(Stdio::null()).status();
    let _ = child.wait();
    let buf = reader.join().unwrap_or_default();
    let mut s = String::from_utf8_lossy(&buf).into_owned();
    if timed_out {
        s.push_str("\n\x1b[33m… preview timed out\x1b[0m");
    }
    if buf.len() >= max_bytes {
        s.push_str("\n\x1b[33m… output truncated\x1b[0m");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::default_previewers;

    #[test]
    fn selection_respects_availability_and_order() {
        let pvs = default_previewers();
        let mut only_ls = |p: &str| p == "ls";
        let p = select(&pvs, Path::new("/tmp"), true, "inode/directory", &mut only_ls).unwrap();
        assert_eq!(p.name, "ls");
        let mut all = |_: &str| true;
        assert_eq!(select(&pvs, Path::new("/tmp"), true, "", &mut all).unwrap().name, "eza");
        assert_eq!(select(&pvs, Path::new("/x/a.png"), false, "image/png", &mut all).unwrap().name, "chafa");
        assert_eq!(select(&pvs, Path::new("/x/a.json"), false, "application/json", &mut all).unwrap().name, "jq");
        assert_eq!(select(&pvs, Path::new("/x/a.rs"), false, "text/x-rust", &mut all).unwrap().name, "bat");
        let mut no_bat = |p: &str| p != "bat" && p != "highlight";
        assert_eq!(select(&pvs, Path::new("/x/a.rs"), false, "text/x-rust", &mut no_bat).unwrap().name, "head");
    }

    #[test]
    fn expansion_quotes_paths() {
        let s = expand("cat {path} {w}x{h}", Path::new("/tmp/it's.txt"), 80, 24, "text/plain");
        assert_eq!(s, "cat '/tmp/it'\\''s.txt' 80x24");
    }

    #[test]
    fn capture_timeout_and_cap() {
        let out = run_capture("echo hi; echo err >&2", Path::new("/"), Duration::from_secs(2), 1024, 80, 24);
        assert_eq!(out, "hi\nerr\n");
        let t = Instant::now();
        let out = run_capture("sleep 10", Path::new("/"), Duration::from_millis(200), 1024, 80, 24);
        assert!(t.elapsed() < Duration::from_secs(2));
        assert!(out.contains("timed out"));
        let out = run_capture("yes", Path::new("/"), Duration::from_secs(2), 1000, 80, 24);
        assert!(out.contains("truncated"));
    }
}
