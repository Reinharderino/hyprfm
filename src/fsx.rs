//! Filesystem helpers: directory listing, natural sort, fuzzy filter, formatting.

use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SortBy {
    Name,
    Size,
    Modified,
    Extension,
}

impl SortBy {
    pub fn next(self) -> Self {
        match self {
            SortBy::Name => SortBy::Size,
            SortBy::Size => SortBy::Modified,
            SortBy::Modified => SortBy::Extension,
            SortBy::Extension => SortBy::Name,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            SortBy::Name => "name",
            SortBy::Size => "size",
            SortBy::Modified => "modified",
            SortBy::Extension => "type",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Dir,
    Link,
    Exec,
    Image,
    Video,
    Audio,
    Archive,
    Code,
    Doc,
    File,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_link: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    pub mode: u32,
}

impl Entry {
    pub fn hidden(&self) -> bool {
        self.name.starts_with('.')
    }
    pub fn ext(&self) -> String {
        Path::new(&self.name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
    }
    pub fn kind(&self) -> Kind {
        if self.is_dir {
            return Kind::Dir;
        }
        let ext = self.ext();
        let k = match ext.as_str() {
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "tiff" | "avif" | "heic" => Kind::Image,
            "mp4" | "mkv" | "webm" | "avi" | "mov" | "flv" | "wmv" | "m4v" => Kind::Video,
            "mp3" | "flac" | "ogg" | "wav" | "m4a" | "opus" | "aac" => Kind::Audio,
            "zip" | "tar" | "gz" | "tgz" | "xz" | "bz2" | "zst" | "7z" | "rar" | "jar" | "deb" | "rpm" => Kind::Archive,
            "rs" | "py" | "js" | "ts" | "tsx" | "jsx" | "c" | "h" | "cpp" | "hpp" | "go" | "java" | "kt"
            | "lua" | "sh" | "bash" | "zsh" | "fish" | "toml" | "yaml" | "yml" | "json" | "html" | "css"
            | "scss" | "nix" | "conf" | "ini" | "rb" | "php" | "zig" => Kind::Code,
            "pdf" | "md" | "txt" | "doc" | "docx" | "odt" | "epub" | "rtf" => Kind::Doc,
            _ => Kind::File,
        };
        if k == Kind::File && self.is_link {
            Kind::Link
        } else if k == Kind::File && self.mode & 0o111 != 0 {
            Kind::Exec
        } else {
            k
        }
    }
}

pub fn read_dir(path: &Path, show_hidden: bool, sort: SortBy, dirs_first: bool) -> std::io::Result<Vec<Entry>> {
    let mut out = Vec::new();
    for de in std::fs::read_dir(path)? {
        let Ok(de) = de else { continue };
        let name = de.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let p = de.path();
        let is_link = de.file_type().map(|t| t.is_symlink()).unwrap_or(false);
        // follow symlinks for dir/size, fall back to the link itself if broken
        let md = std::fs::metadata(&p).or_else(|_| std::fs::symlink_metadata(&p));
        let (is_dir, size, modified, mode) = match md {
            Ok(m) => (m.is_dir(), m.len(), m.modified().ok(), m.permissions().mode()),
            Err(_) => (false, 0, None, 0),
        };
        out.push(Entry { name, path: p, is_dir, is_link, size, modified, mode });
    }
    sort_entries(&mut out, sort, dirs_first);
    Ok(out)
}

pub fn sort_entries(v: &mut [Entry], sort: SortBy, dirs_first: bool) {
    v.sort_by(|a, b| {
        if dirs_first && a.is_dir != b.is_dir {
            return if a.is_dir { Ordering::Less } else { Ordering::Greater };
        }
        let o = match sort {
            SortBy::Name => Ordering::Equal,
            SortBy::Size => b.size.cmp(&a.size),
            SortBy::Modified => b.modified.cmp(&a.modified),
            SortBy::Extension => a.ext().cmp(&b.ext()),
        };
        o.then_with(|| natural_cmp(&a.name, &b.name))
    });
}

/// Case-insensitive natural compare: "file2" < "file10".
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let a = a.trim_start_matches('.').to_lowercase();
    let b = b.trim_start_matches('.').to_lowercase();
    let (mut ai, mut bi) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let mut na = String::new();
                while let Some(c) = ai.peek().copied().filter(|c| c.is_ascii_digit()) {
                    na.push(c);
                    ai.next();
                }
                let mut nb = String::new();
                while let Some(c) = bi.peek().copied().filter(|c| c.is_ascii_digit()) {
                    nb.push(c);
                    bi.next();
                }
                let (ta, tb) = (na.trim_start_matches('0'), nb.trim_start_matches('0'));
                let o = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(x), Some(y)) => {
                if x != y {
                    return x.cmp(&y);
                }
                ai.next();
                bi.next();
            }
        }
    }
}

/// Subsequence fuzzy match, case-insensitive ("dwn" matches "Downloads").
pub fn fuzzy_match(hay: &str, needle: &str) -> bool {
    let mut it = hay.chars().flat_map(|c| c.to_lowercase());
    needle.chars().flat_map(|c| c.to_lowercase()).all(|n| it.any(|h| h == n))
}

pub fn human_size(n: u64) -> String {
    const U: [&str; 6] = ["B", "K", "M", "G", "T", "P"];
    let mut f = n as f64;
    let mut i = 0;
    while f >= 1024.0 && i < U.len() - 1 {
        f /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{n} B")
    } else if f < 10.0 {
        format!("{f:.1} {}", U[i])
    } else {
        format!("{f:.0} {}", U[i])
    }
}

pub fn rel_time(t: Option<SystemTime>) -> String {
    let Some(t) = t else { return "—".into() };
    let secs = match SystemTime::now().duration_since(t) {
        Ok(d) => d.as_secs(),
        Err(_) => return "future".into(),
    };
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{}m ago", secs / 60),
        3600..=86_399 => format!("{}h ago", secs / 3600),
        86_400..=2_591_999 => format!("{}d ago", secs / 86_400),
        2_592_000..=31_535_999 => format!("{}mo ago", secs / 2_592_000),
        _ => format!("{}y ago", secs / 31_536_000),
    }
}

pub fn mode_string(mode: u32, is_dir: bool) -> String {
    let mut s = String::with_capacity(10);
    s.push(if is_dir { 'd' } else { '-' });
    for shift in [6, 3, 0] {
        let b = (mode >> shift) & 7;
        s.push(if b & 4 != 0 { 'r' } else { '-' });
        s.push(if b & 2 != 0 { 'w' } else { '-' });
        s.push(if b & 1 != 0 { 'x' } else { '-' });
    }
    s
}

/// Quote a string for bash using single quotes.
pub fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Replace $HOME with ~ for display.
pub fn tildify(p: &Path) -> String {
    if let Some(h) = dirs::home_dir() {
        if let Ok(rest) = p.strip_prefix(&h) {
            return if rest.as_os_str().is_empty() { "~".into() } else { format!("~/{}", rest.display()) };
        }
    }
    p.display().to_string()
}

/// Free name for duplicating `name` inside `dir`: "nota (copy).txt", "nota (copy 2).txt", …
/// Directories and dotfiles keep their whole name as the stem.
pub fn copy_name(dir: &Path, name: &str, is_dir: bool) -> String {
    let (stem, ext) = match name.rfind('.') {
        Some(i) if !is_dir && i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    };
    // pasting a copy of a copy: "nota (copy).txt" -> "nota (copy 2).txt", not "nota (copy) (copy).txt"
    let base = stem
        .strip_suffix(')')
        .and_then(|s| s.rsplit_once(" (copy").map(|(b, n)| (b, n)))
        .filter(|(_, n)| n.is_empty() || n.trim().parse::<u32>().is_ok())
        .map(|(b, _)| b)
        .unwrap_or(stem);
    for n in 1.. {
        let cand = if n == 1 { format!("{base} (copy){ext}") } else { format!("{base} (copy {n}){ext}") };
        if dir.join(&cand).symlink_metadata().is_err() {
            return cand;
        }
    }
    unreachable!()
}

/// Disk usage of the filesystem holding `path`, like `df`: (used, available, total) bytes.
pub fn disk_usage(path: &Path) -> Option<(u64, u64, u64)> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 {
        return None;
    }
    let fr = st.f_frsize as u64;
    let total = st.f_blocks as u64 * fr;
    let used = (st.f_blocks as u64).saturating_sub(st.f_bfree as u64) * fr;
    let avail = st.f_bavail as u64 * fr;
    if total == 0 { None } else { Some((used, avail, total)) }
}

/// Fraction used as `df` reports it: used / (used + available).
pub fn usage_fraction(used: u64, avail: u64) -> f32 {
    if used + avail == 0 { 0.0 } else { used as f32 / (used + avail) as f32 }
}

/// Paths from clipboard text: `file://` URIs (Dolphin/Nautilus) or absolute paths, one per line.
pub fn paths_from_clipboard(text: &str) -> Vec<PathBuf> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#') && l != &"copy" && l != &"cut")
        .filter_map(|l| {
            let raw = if let Some(rest) = l.strip_prefix("file://") {
                // file://host/path -> /path
                let rest = rest.find('/').map(|i| &rest[i..]).unwrap_or(rest);
                percent_decode(rest)
            } else {
                l.to_string()
            };
            let p = PathBuf::from(raw);
            (p.is_absolute() && p.symlink_metadata().is_ok()).then_some(p)
        })
        .collect()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Decode the octal escapes mountinfo uses for spaces etc. (`\040` = ' ').
fn unescape_mount(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 3 < b.len() && b[i + 1..i + 4].iter().all(|c| (b'0'..=b'7').contains(c)) {
            out.push(u8::from_str_radix(&s[i + 1..i + 4], 8).unwrap_or(b'?'));
            i += 4;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Real mount points (from /proc/self/mountinfo) directly under
/// /run/media/$USER, /media/$USER or /mnt. Empty leftover folders are ignored.
pub fn removable_mounts(mountinfo: &str, user: &str) -> Vec<(String, PathBuf)> {
    let bases = [format!("/run/media/{user}"), format!("/media/{user}"), "/mnt".to_string()];
    let mut out: Vec<(String, PathBuf)> = mountinfo
        .lines()
        .filter_map(|l| l.split_whitespace().nth(4))
        .map(unescape_mount)
        .filter_map(|mp| {
            let p = PathBuf::from(&mp);
            let parent = p.parent()?.to_string_lossy().into_owned();
            if bases.iter().any(|b| *b == parent) {
                Some((p.file_name()?.to_string_lossy().into_owned(), p))
            } else {
                None
            }
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_mounts_are_devices() {
        let mi = "\
22 1 0:21 / / rw - btrfs /dev/nvme0n1p2 rw
40 22 8:17 / /run/media/ana/USB\\040Stick rw - vfat /dev/sdb1 rw
41 22 7:3 / /mnt/backup rw - ext4 /dev/sdc1 rw
42 22 0:50 / /mnt/backup/inner rw - tmpfs tmpfs rw
43 22 0:51 / /run/media/otro/x rw - vfat /dev/sdd1 rw
44 22 0:52 / /home/ana rw - btrfs /dev/nvme0n1p2 rw";
        let v = removable_mounts(mi, "ana");
        let names: Vec<_> = v.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, vec!["USB Stick", "backup"]);
    }

    #[test]
    fn usage_of_root() {
        let (used, avail, total) = disk_usage(Path::new("/")).expect("statvfs /");
        assert!(total > 0 && used <= total && avail <= total);
        let f = usage_fraction(used, avail);
        assert!((0.0..=1.0).contains(&f));
        assert_eq!(usage_fraction(1, 3), 0.25);
        assert!(disk_usage(Path::new("/definitely/not/here")).is_none());
    }

    #[test]
    fn clipboard_paths() {
        let d = std::env::temp_dir().join(format!("hyprfm clip {}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let enc = d.to_string_lossy().replace(' ', "%20");
        let text = format!("copy\nfile://{enc}\n/definitely/missing\nnot a path\n{}", d.display());
        let v = paths_from_clipboard(&text);
        assert_eq!(v, vec![d.clone(), d.clone()]);
        assert_eq!(percent_decode("a%20b%C3%B1"), "a bñ");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn copy_names() {
        let d = std::env::temp_dir().join(format!("hyprfm-copyname-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(copy_name(&d, "nota.txt", false), "nota (copy).txt");
        std::fs::write(d.join("nota (copy).txt"), "").unwrap();
        assert_eq!(copy_name(&d, "nota.txt", false), "nota (copy 2).txt");
        assert_eq!(copy_name(&d, "nota (copy).txt", false), "nota (copy 2).txt");
        assert_eq!(copy_name(&d, "my.dir", true), "my.dir (copy)");
        assert_eq!(copy_name(&d, ".bashrc", false), ".bashrc (copy)");
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn natural_sort() {
        let mut v = vec!["file10", "file2", "File1", "a"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, vec!["a", "File1", "file2", "file10"]);
    }

    #[test]
    fn fuzzy() {
        assert!(fuzzy_match("Downloads", "dwn"));
        assert!(!fuzzy_match("Downloads", "dwz"));
        assert!(fuzzy_match("anything", ""));
    }

    #[test]
    fn quoting() {
        assert_eq!(sh_quote("it's"), "'it'\\''s'");
    }

    #[test]
    fn sizes() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 K");
        assert_eq!(mode_string(0o755, true), "drwxr-xr-x");
    }

    #[test]
    fn lists_dir() {
        let d = std::env::temp_dir().join(format!("hyprfm-test-{}", std::process::id()));
        std::fs::create_dir_all(d.join("sub")).unwrap();
        std::fs::write(d.join("b.txt"), "x").unwrap();
        std::fs::write(d.join(".hidden"), "x").unwrap();
        let v = read_dir(&d, false, SortBy::Name, true).unwrap();
        let names: Vec<_> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["sub", "b.txt"]);
        assert_eq!(read_dir(&d, true, SortBy::Name, true).unwrap().len(), 3);
        std::fs::remove_dir_all(&d).unwrap();
    }
}
