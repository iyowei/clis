//! Bounded file reads and symlink-safe private atomic writes (ADR 0042 §4.5.3).

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

static ATOMIC_SEQ: AtomicU64 = AtomicU64::new(0);

#[cfg(unix)]
fn check_dir_safe_for_chmod(dir: &Path) -> Result<(), String> {
    let meta =
        fs::symlink_metadata(dir).map_err(|e| format!("failed to stat {}: {e}", dir.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!(
            "refusing unsafe directory (symlink or non-dir): {}",
            dir.display()
        ));
    }
    Ok(())
}

#[must_use]
pub fn strip_windows_verbatim(path: std::path::PathBuf) -> std::path::PathBuf {
    #[cfg(windows)]
    {
        if let Some(s) = path.to_str() {
            if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
                return std::path::PathBuf::from(format!(r"\\{rest}"));
            }
            if let Some(rest) = s.strip_prefix(r"\\?\") {
                return std::path::PathBuf::from(rest);
            }
        }
        path
    }
    #[cfg(not(windows))]
    {
        path
    }
}

pub fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(dir) {
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(format!(
                "refusing unsafe directory (symlink or non-dir): {}",
                dir.display()
            ));
        }
    } else {
        fs::create_dir_all(dir)
            .map_err(|e| format!("failed to create directory {}: {e}", dir.display()))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        check_dir_safe_for_chmod(dir)?;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

pub fn read_bounded_bytes(path: &Path, max_bytes: u64) -> Result<Vec<u8>, String> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = opts
        .open(path)
        .map_err(|e| format!("failed to open {}: {e}", path.display()))?;
    let mut buf = Vec::new();
    let cap = max_bytes.saturating_add(1);
    file.take(cap)
        .read_to_end(&mut buf)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    if (buf.len() as u64) > max_bytes {
        return Err(format!(
            "file {} exceeds size limit ({max_bytes} bytes)",
            path.display()
        ));
    }
    Ok(buf)
}

pub fn read_bounded_utf8(path: &Path, max_bytes: u64) -> Result<String, String> {
    let buf = read_bounded_bytes(path, max_bytes)?;
    String::from_utf8(buf).map_err(|e| format!("file {} is not valid UTF-8: {e}", path.display()))
}

pub fn write_private_atomic(path: &Path, content: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        ensure_private_dir(parent)?;
    }
    write_atomic_inner(path, content, true)
}

/// Atomically write a regular output file (`create_new(true)`, `O_NOFOLLOW` on Unix),
/// refusing to overwrite a symlink target while permitting OS directory symlinks on
/// ancestor/parent paths (e.g. macOS `/tmp -> private/tmp`, `/var -> private/var`).
pub fn write_file_atomic(path: &Path, content: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        match fs::metadata(parent) {
            Ok(meta) => {
                if !meta.is_dir() {
                    return Err(format!(
                        "output parent is not a directory: {}",
                        parent.display()
                    ));
                }
            }
            Err(_) => {
                if fs::symlink_metadata(parent).is_ok() {
                    return Err(format!(
                        "output parent is not a directory: {}",
                        parent.display()
                    ));
                }
                fs::create_dir_all(parent)
                    .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;
            }
        }
    }
    write_atomic_inner(path, content, false)
}

fn write_atomic_inner(path: &Path, content: &[u8], private_mode: bool) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(format!("refusing to overwrite symlink: {}", path.display()));
        }
        if meta.is_dir() {
            return Err(format!("output target is a directory: {}", path.display()));
        }
    }
    let Some(fname_os) = path.file_name() else {
        return Err(format!(
            "output target has no file name: {}",
            path.display()
        ));
    };
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let fname = fname_os.to_string_lossy().into_owned();
    let pid = std::process::id();
    let seq = ATOMIC_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!(".{fname}.tmp.{pid}.{seq}"));

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
        if private_mode {
            opts.mode(0o600);
        }
    }
    #[cfg(not(unix))]
    let _ = private_mode;
    let mut f: File = opts
        .open(&tmp_path)
        .map_err(|e| format!("failed to create temp file {}: {e}", tmp_path.display()))?;
    if let Err(e) = f
        .write_all(content)
        .and_then(|()| f.flush())
        .and_then(|()| f.sync_all())
    {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("failed to write {}: {e}", tmp_path.display()));
    }
    drop(f);

    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("failed to replace {}: {e}", path.display()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use super::*;

    #[cfg(unix)]
    #[test]
    fn write_file_atomic_handles_symlink_parent_and_refuses_symlink_target() {
        use std::os::unix::fs::symlink;

        let td = tempfile::tempdir().unwrap();
        let real_dir = td.path().join("real_dir");
        fs::create_dir_all(&real_dir).unwrap();
        let sym_dir = td.path().join("sym_dir");
        symlink(&real_dir, &sym_dir).unwrap();

        let target = sym_dir.join("out.txt");
        write_file_atomic(&target, b"ok").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"ok");
        write_file_atomic(&target, b"ok-2").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"ok-2");

        let victim = td.path().join("victim.txt");
        fs::write(&victim, b"safe").unwrap();
        let sym_target = sym_dir.join("evil.txt");
        symlink(&victim, &sym_target).unwrap();
        assert!(write_file_atomic(&sym_target, b"bad").is_err());
        assert_eq!(fs::read(&victim).unwrap(), b"safe");

        let ghost = td.path().join("ghost.txt");
        let broken_target = sym_dir.join("broken_target.txt");
        symlink(&ghost, &broken_target).unwrap();
        assert!(write_file_atomic(&broken_target, b"bad").is_err());
        assert!(!ghost.exists());

        let broken_dir = td.path().join("broken_dir");
        symlink(td.path().join("missing"), &broken_dir).unwrap();
        assert!(write_file_atomic(&broken_dir.join("out.txt"), b"x").is_err());
        assert!(write_file_atomic(Path::new(""), b"x").is_err());
    }
}
