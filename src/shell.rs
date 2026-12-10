//! A persistent bash process behind the UI. State (cwd, env, aliases,
//! functions) survives between commands. Each command is followed by a
//! marker line that reports the exit code and `$PWD`, so the file list can
//! follow `cd` typed in the terminal.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;

use crate::fsx::sh_quote;

const MARK: &str = "\x1eHYPRFM\x1f";

pub type Notify = Arc<dyn Fn() + Send + Sync>;

enum Raw {
    Line(String),
    Mark(i32, PathBuf),
    Eof,
}

#[derive(Debug)]
pub enum ShellEvent {
    Output(String),
    Finished { code: i32, cwd: PathBuf, user: bool },
    Restarted,
}

struct Job {
    script: String,
    user: bool,
}

pub struct Shell {
    child: Child,
    stdin: ChildStdin,
    rx: Receiver<Raw>,
    queue: VecDeque<Job>,
    running: Option<bool>, // Some(user?) while a job runs
    pub cwd: PathBuf,
    source_bashrc: bool,
    notify: Notify,
}

fn init_script(cwd: &Path, source_bashrc: bool) -> String {
    let rc = if source_bashrc { "[ -f ~/.bashrc ] && source ~/.bashrc >/dev/null 2>&1\n" } else { "" };
    format!(
        "exec 2>&1\n\
         export TERM=xterm-256color COLORTERM=truecolor PAGER=cat GIT_PAGER=cat MANPAGER=cat CLICOLOR_FORCE=1 FORCE_COLOR=1 HYPRFM=1\n\
         {rc}\
         shopt -s expand_aliases\n\
         alias ls='ls --color=always' grep='grep --color=always' diff='diff --color=always'\n\
         PS1=''\n\
         builtin cd -- {} 2>/dev/null\n",
        sh_quote(&cwd.to_string_lossy())
    )
}

fn wrap(script: &str, user: bool) -> String {
    // user commands get stdin from /dev/null so they can't swallow our markers
    let body = if user { format!("{{\n{script}\n}} </dev/null") } else { script.to_string() };
    format!("{body}\n__hfm_e=$?\nprintf '\\036HYPRFM\\037%s\\037%s\\n' \"$__hfm_e\" \"$PWD\"\n")
}

fn start(notify: Notify) -> std::io::Result<(Child, ChildStdin, Receiver<Raw>)> {
    let mut child = Command::new("bash")
        .arg("--noprofile")
        .arg("--norc")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let stdin = child.stdin.take().expect("stdin");
    let stdout = child.stdout.take().expect("stdout");
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.split(b'\n') {
            let Ok(bytes) = line else { break };
            let mut s = String::from_utf8_lossy(&bytes).into_owned();
            if s.ends_with('\r') {
                s.pop();
            }
            if let Some(pos) = s.find(MARK) {
                let before = &s[..pos];
                if !before.is_empty() {
                    let _ = tx.send(Raw::Line(before.to_string()));
                }
                let rest = &s[pos + MARK.len()..];
                let mut parts = rest.splitn(2, '\x1f');
                let code = parts.next().and_then(|c| c.parse().ok()).unwrap_or(0);
                let cwd = PathBuf::from(parts.next().unwrap_or(""));
                let _ = tx.send(Raw::Mark(code, cwd));
            } else if tx.send(Raw::Line(s)).is_err() {
                break;
            }
            notify();
        }
        let _ = tx.send(Raw::Eof);
        notify();
    });
    Ok((child, stdin, rx))
}

impl Shell {
    pub fn spawn(cwd: &Path, source_bashrc: bool, notify: Notify) -> std::io::Result<Self> {
        let (child, stdin, rx) = start(notify.clone())?;
        let mut sh = Shell {
            child,
            stdin,
            rx,
            queue: VecDeque::new(),
            running: None,
            cwd: cwd.to_path_buf(),
            source_bashrc,
            notify,
        };
        sh.run_silent(&init_script(cwd, source_bashrc));
        Ok(sh)
    }

    pub fn pid(&self) -> u32 {
        self.child.id()
    }

    pub fn is_busy(&self) -> bool {
        self.running == Some(true) || self.queue.iter().any(|j| j.user)
    }

    /// Run a user command; its output is reported.
    pub fn run_user(&mut self, cmd: &str, prelude: &str) {
        let script = if prelude.is_empty() { cmd.to_string() } else { format!("{prelude}\n{cmd}") };
        self.queue.push_back(Job { script: wrap(&script, true), user: true });
        self.pump();
    }

    /// Run an internal command (e.g. a `cd` to follow the GUI); output is hidden.
    pub fn run_silent(&mut self, script: &str) {
        self.queue.push_back(Job { script: wrap(script, false), user: false });
        self.pump();
    }

    pub fn cd(&mut self, path: &Path) {
        // `builtin`: a cd alias/function from ~/.bashrc (zoxide, auto-ls…) must not break following the GUI
        self.run_silent(&format!("builtin cd -- {}", sh_quote(&path.to_string_lossy())));
    }

    /// Send SIGINT to the children of bash (the running command).
    pub fn interrupt(&self) {
        let _ = Command::new("pkill").args(["-INT", "-P", &self.pid().to_string()]).status();
    }

    fn pump(&mut self) {
        if self.running.is_some() {
            return;
        }
        if let Some(job) = self.queue.pop_front() {
            self.running = Some(job.user);
            if self.stdin.write_all(job.script.as_bytes()).and_then(|_| self.stdin.flush()).is_err() {
                // process died; poll() will notice EOF and restart
            }
        }
    }

    fn restart(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Ok((child, stdin, rx)) = start(self.notify.clone()) {
            self.child = child;
            self.stdin = stdin;
            self.rx = rx;
            self.running = None;
            let init = init_script(&self.cwd, self.source_bashrc);
            self.queue.push_front(Job { script: wrap(&init, false), user: false });
            self.pump();
        }
    }

    pub fn poll(&mut self) -> Vec<ShellEvent> {
        let mut out = Vec::new();
        while let Ok(raw) = self.rx.try_recv() {
            match raw {
                Raw::Line(l) => {
                    if self.running == Some(true) {
                        out.push(ShellEvent::Output(l));
                    }
                }
                Raw::Mark(code, cwd) => {
                    let user = self.running.take().unwrap_or(false);
                    if cwd.is_dir() {
                        self.cwd = cwd.clone();
                    }
                    out.push(ShellEvent::Finished { code, cwd, user });
                    self.pump();
                }
                Raw::Eof => {
                    out.push(ShellEvent::Restarted);
                    self.restart();
                    break;
                }
            }
        }
        out
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Check a command for syntax errors without running it.
pub fn syntax_check(cmd: &str) -> Result<(), String> {
    let out = Command::new("bash").arg("-n").arg("-c").arg(cmd).output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).replace("bash: -c: ", "").trim().to_string())
    }
}

/// Bash completion candidates for the last word of `line`.
pub fn complete(line: &str, cwd: &Path) -> Vec<String> {
    let word = line.rsplit(' ').next().unwrap_or("");
    let first = !line.trim_start().contains(' ');
    let script = if first {
        "compgen -A function -abck -- \"$1\" | sort -u | head -200; compgen -f -- \"$1\" | head -200"
    } else {
        "compgen -f -- \"$1\" | head -300"
    };
    let Ok(out) = Command::new("bash").arg("-c").arg(script).arg("_").arg(word).current_dir(cwd).output() else {
        return vec![];
    };
    let mut v: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|s| {
            let p = if Path::new(s).is_absolute() { PathBuf::from(s) } else { cwd.join(s) };
            if p.is_dir() && !s.ends_with('/') { format!("{s}/") } else { s.to_string() }
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

pub fn common_prefix(v: &[String]) -> String {
    let Some(first) = v.first() else { return String::new() };
    let mut end = first.len();
    for s in &v[1..] {
        end = end.min(first.bytes().zip(s.bytes()).take_while(|(a, b)| a == b).count());
    }
    while !first.is_char_boundary(end) {
        end -= 1;
    }
    first[..end].to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn wait_events(sh: &mut Shell, want_user_finish: usize) -> Vec<ShellEvent> {
        let mut all = Vec::new();
        let start = Instant::now();
        let mut done = 0;
        while start.elapsed() < Duration::from_secs(5) {
            for e in sh.poll() {
                if matches!(e, ShellEvent::Finished { user: true, .. }) {
                    done += 1;
                }
                all.push(e);
            }
            if done >= want_user_finish {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        all
    }

    #[test]
    fn persistent_state_and_cwd_tracking() {
        let notify: Notify = Arc::new(|| {});
        let mut sh = Shell::spawn(Path::new("/"), false, notify).unwrap();
        sh.run_user("X=42; cd /tmp", "");
        sh.run_user("echo \"value=$X\"; false", "");
        let ev = wait_events(&mut sh, 2);
        let outputs: Vec<&String> = ev.iter().filter_map(|e| if let ShellEvent::Output(s) = e { Some(s) } else { None }).collect();
        assert_eq!(outputs, vec!["value=42"]);
        let finishes: Vec<(i32, PathBuf)> = ev
            .iter()
            .filter_map(|e| if let ShellEvent::Finished { code, cwd, user: true } = e { Some((*code, cwd.clone())) } else { None })
            .collect();
        assert_eq!(finishes[0].1, std::fs::canonicalize("/tmp").unwrap());
        assert_eq!(finishes[1].0, 1);
        assert!(!sh.is_busy());
    }

    #[test]
    fn stdin_is_isolated_and_exit_restarts() {
        let notify: Notify = Arc::new(|| {});
        let mut sh = Shell::spawn(Path::new("/"), false, notify).unwrap();
        sh.run_user("cat", ""); // would hang if it read our pipe
        let ev = wait_events(&mut sh, 1);
        assert!(ev.iter().any(|e| matches!(e, ShellEvent::Finished { user: true, .. })));
        sh.run_user("exit", "");
        std::thread::sleep(Duration::from_millis(300));
        let ev = sh.poll();
        assert!(ev.iter().any(|e| matches!(e, ShellEvent::Restarted)));
        sh.run_user("echo alive", "");
        let ev = wait_events(&mut sh, 1);
        assert!(ev.iter().any(|e| matches!(e, ShellEvent::Output(s) if s == "alive")));
    }

    #[test]
    fn syntax_and_prefix() {
        assert!(syntax_check("echo ok").is_ok());
        assert!(syntax_check("echo \"unterminated").is_err());
        assert_eq!(common_prefix(&["Downloads/".into(), "Documents/".into()]), "Do");
    }
}
