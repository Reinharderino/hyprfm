//! Freedesktop.org trash (https://specifications.freedesktop.org/trash-spec/).
//!
//! Unlike `gio trash`, this also works on drives mounted from fstab under /mnt
//! (GLib refuses those as "system internal mounts"):
//! - files on the same filesystem as the home trash go to $XDG_DATA_HOME/Trash
//! - files on another filesystem go to that filesystem's own trash
//!   ($topdir/.Trash/$uid if a valid shared .Trash exists, else $topdir/.Trash-$uid),
//!   so nothing is copied across disks.

use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

fn uid() -> u32 {
    unsafe { libc::getuid() }
}

pub fn home_trash() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("Trash")
}

/// Walk up from `path` while the device stays the same: the mount point.
fn mount_root(path: &Path) -> std::io::Result<PathBuf> {
    let dev = fs::symlink_metadata(path)?.dev();
    let mut cur = path.to_path_buf();
    while let Some(parent) = cur.parent() {
        match fs::metadata(parent) {
            Ok(m) if m.dev() == dev => cur = parent.to_path_buf(),
            _ => break,
        }
    }
    Ok(cur)
}

fn mkdir_private(p: &Path) -> std::io::Result<()> {
    fs::DirBuilder::new().recursive(true).mode(0o700).create(p)
}

/// Pick the trash directory for `file` (already absolute, parent canonical).
fn trash_dir_for(file: &Path) -> Result<(PathBuf, Option<PathBuf>), String> {
    let home = home_trash();
    let file_dev = fs::symlink_metadata(file).map_err(|e| e.to_string())?.dev();
    let _ = mkdir_private(&home);
    let home_dev = fs::metadata(&home).map(|m| m.dev()).ok();
    if Some(file_dev) == home_dev {
        return Ok((home, None));
    }
    let top = mount_root(file).map_err(|e| e.to_string())?;
    // 1) shared $topdir/.Trash (must be a real dir with the sticky bit)
    let shared = top.join(".Trash");
    if let Ok(m) = fs::symlink_metadata(&shared) {
        if m.is_dir() && m.permissions().mode() & 0o1000 != 0 {
            let d = shared.join(uid().to_string());
            if mkdir_private(&d).is_ok() {
                return Ok((d, Some(top)));
            }
        }
    }
    // 2) per-user $topdir/.Trash-$uid
    let d = top.join(format!(".Trash-{}", uid()));
    match mkdir_private(&d) {
        Ok(()) => Ok((d, Some(top))),
        Err(e) => Err(format!(
            "cannot create {} ({e}); this drive has no usable trash — make the folder writable or delete with rm",
            d.display()
        )),
    }
}

fn percent_encode(p: &str) -> String {
    let mut out = String::new();
    for b in p.bytes() {
        if b.is_ascii_alphanumeric() || b"/-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn deletion_date() -> String {
    let t = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec
    )
}

/// Move one file/dir into `trash`. `rel_to`: topdir for drive trashes, so the
/// stored Path is relative (spec-allowed; keeps restores working if the drive
/// is mounted elsewhere). Returns the name used inside the trash.
pub fn trash_into(file: &Path, trash: &Path, rel_to: Option<&Path>) -> Result<String, String> {
    let files = trash.join("files");
    let info = trash.join("info");
    mkdir_private(&files).map_err(|e| format!("{}: {e}", files.display()))?;
    mkdir_private(&info).map_err(|e| format!("{}: {e}", info.display()))?;
    let base = file.file_name().ok_or("cannot trash /")?.to_string_lossy().into_owned();
    let stored = match rel_to.and_then(|t| file.strip_prefix(t).ok()) {
        Some(rel) => rel.to_string_lossy().into_owned(),
        None => file.to_string_lossy().into_owned(),
    };
    let body = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", percent_encode(&stored), deletion_date());
    for n in 1..10_000 {
        let name = if n == 1 { base.clone() } else { format!("{base}.{n}") };
        let info_path = info.join(format!("{name}.trashinfo"));
        // claim the name atomically via the .trashinfo file (O_EXCL), as the spec says
        let mut f = match fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&info_path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("{}: {e}", info_path.display())),
        };
        if files.join(&name).symlink_metadata().is_ok() {
            let _ = fs::remove_file(&info_path);
            continue;
        }
        f.write_all(body.as_bytes()).map_err(|e| e.to_string())?;
        drop(f);
        if let Err(e) = fs::rename(file, files.join(&name)) {
            let _ = fs::remove_file(&info_path);
            return Err(format!("{}: {e}", file.display()));
        }
        return Ok(name);
    }
    Err("too many files with the same name in the trash".into())
}

/// Journal of trashed items (for Ctrl+Z in the UI): "trashdir\tname\toriginal".
pub fn journal() -> PathBuf {
    std::env::var_os("HYPRFM_TRASH_JOURNAL").map(PathBuf::from).unwrap_or_else(|| {
        dirs::cache_dir().unwrap_or_else(|| PathBuf::from("/tmp")).join("hyprfm").join("trash.log")
    })
}

pub fn journal_len() -> usize {
    fs::read_to_string(journal()).map(|s| s.lines().count()).unwrap_or(0)
}

fn journal_append(dir: &Path, name: &str, original: &Path) {
    let j = journal();
    if let Some(d) = j.parent() {
        let _ = fs::create_dir_all(d);
    }
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&j) {
        let _ = writeln!(f, "{}\t{}\t{}", dir.display(), name, original.display());
    }
}

/// Undo: put back everything trashed after journal line `since` (newest first)
/// and cut the journal back to `since`. Returns (restored paths, errors).
pub fn restore_since(since: usize) -> (Vec<PathBuf>, Vec<String>) {
    let text = fs::read_to_string(journal()).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    let (keep, undo) = lines.split_at(since.min(lines.len()));
    let (mut ok, mut errs) = (vec![], vec![]);
    for l in undo.iter().rev() {
        let mut it = l.splitn(3, '\t');
        let (Some(dir), Some(name), Some(orig)) = (it.next(), it.next(), it.next()) else { continue };
        let (dir, orig) = (Path::new(dir), PathBuf::from(orig));
        if orig.symlink_metadata().is_ok() {
            errs.push(format!("{} already exists — left in the trash", orig.display()));
            continue;
        }
        match fs::rename(dir.join("files").join(name), &orig) {
            Ok(()) => {
                let _ = fs::remove_file(dir.join("info").join(format!("{name}.trashinfo")));
                ok.push(orig);
            }
            Err(e) => errs.push(format!("{}: {e}", orig.display())),
        }
    }
    let mut rest = keep.join("\n");
    if !rest.is_empty() {
        rest.push('\n');
    }
    let _ = fs::write(journal(), rest);
    (ok, errs)
}

/// Trash one path (relative paths are resolved against the cwd).
pub fn trash(path: &Path) -> Result<PathBuf, String> {
    let abs = if path.is_absolute() { path.to_path_buf() } else { std::env::current_dir().map_err(|e| e.to_string())?.join(path) };
    // canonicalize the parent only: a symlink is trashed itself, not its target
    let parent = abs.parent().ok_or("cannot trash /")?;
    let name = abs.file_name().ok_or("cannot trash this path")?;
    let abs = fs::canonicalize(parent).map_err(|e| format!("{}: {e}", parent.display()))?.join(name);
    if abs.symlink_metadata().is_err() {
        return Err(format!("{}: no such file or directory", abs.display()));
    }
    let (dir, top) = trash_dir_for(&abs)?;
    let name = trash_into(&abs, &dir, top.as_deref())?;
    journal_append(&dir, &name, &abs);
    Ok(dir)
}

/// `hyprfm --trash [--] FILE...` entry point. Returns the process exit code.
pub fn cli(args: &[String]) -> i32 {
    let files: Vec<&String> = args.iter().filter(|a| a.as_str() != "--").collect();
    if files.is_empty() {
        eprintln!("usage: hyprfm --trash [--] FILE...");
        return 2;
    }
    let mut code = 0;
    for f in files {
        match trash(Path::new(f)) {
            Ok(dir) => println!("trashed {f} → {}", dir.display()),
            Err(e) => {
                eprintln!("hyprfm --trash: {e}");
                code = 1;
            }
        }
    }
    code
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("hyprfm-trash-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn moves_file_and_writes_trashinfo_with_unique_names() {
        let d = tmp("unit");
        let trash = d.join("Trash");
        for _ in 0..2 {
            fs::write(d.join("my notes.txt"), "x").unwrap();
            trash_into(&d.join("my notes.txt"), &trash, None).unwrap();
        }
        assert!(!d.join("my notes.txt").exists());
        assert!(trash.join("files/my notes.txt").exists());
        assert!(trash.join("files/my notes.txt.2").exists());
        let info = fs::read_to_string(trash.join("info/my notes.txt.trashinfo")).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath="));
        assert!(info.contains("my%20notes.txt"));
        assert!(info.contains("DeletionDate=20"));
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn relative_path_for_drive_trash() {
        let d = tmp("rel");
        fs::create_dir_all(d.join("games/sub")).unwrap();
        fs::write(d.join("games/sub/a.txt"), "x").unwrap();
        let trash = d.join(".Trash-1000");
        trash_into(&d.join("games/sub/a.txt"), &trash, Some(&d)).unwrap();
        let info = fs::read_to_string(trash.join("info/a.txt.trashinfo")).unwrap();
        assert!(info.contains("Path=games/sub/a.txt\n"), "{info}");
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn home_trash_on_same_filesystem() {
        let d = tmp("home");
        unsafe { std::env::set_var("XDG_DATA_HOME", d.join("share")) };
        fs::write(d.join("doc.txt"), "x").unwrap();
        let dir = trash(&d.join("doc.txt")).unwrap();
        assert_eq!(dir, d.join("share/Trash"));
        assert!(d.join("share/Trash/files/doc.txt").exists());
        assert!(trash(&d.join("missing.txt")).is_err());
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn undo_restores_trashed_files() {
        let d = tmp("undo");
        unsafe { std::env::set_var("HYPRFM_TRASH_JOURNAL", d.join("trash.log")) };
        let tr = d.join("Trash");
        fs::write(d.join("a.txt"), "a").unwrap();
        fs::write(d.join("b.txt"), "b").unwrap();
        let since = journal_len();
        for f in ["a.txt", "b.txt"] {
            let n = trash_into(&d.join(f), &tr, None).unwrap();
            journal_append(&tr, &n, &d.join(f));
        }
        assert!(!d.join("a.txt").exists());
        let (ok, errs) = restore_since(since);
        assert_eq!(ok.len(), 2, "{errs:?}");
        assert!(d.join("a.txt").exists() && d.join("b.txt").exists());
        assert!(!tr.join("info/a.txt.trashinfo").exists());
        assert_eq!(journal_len(), since);
        fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn mount_root_of_root_is_root() {
        assert_eq!(mount_root(Path::new("/")).unwrap(), PathBuf::from("/"));
    }
}
