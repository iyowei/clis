//! Safe, cross-platform, bounded file I/O and path utilities (`#![forbid(unsafe_code)]`).
//!
//! Enforces `clis` ADR 0042 §4.5.3 baseline across macOS, Linux, and Windows:
//! - Bounded reads using `File::take(max_bytes + 1)` (eliminates TOCTOU OOM on large files/FIFOs)
//! - Private directory & atomic file writes with `create_new(true)`, `0o700`/`0o600`, and `O_NOFOLLOW` on Unix
//! - Symlink refusal on private config/cache/output paths before mutating permissions or overwriting
//! - Clean canonical paths stripping Windows `\\?\` / `\\?\UNC\` verbatim prefixes so external tools
//!   (like Bambu Studio CLI) and JSON reports remain clean and portable

use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static ATOMIC_SEQ: AtomicU64 = AtomicU64::new(0);

/// Strip Windows extended-length verbatim path prefixes (`\\?\C:\...` -> `C:\...`,
/// `\\?\UNC\server\share` -> `\\server\share`) while leaving POSIX paths unchanged.
#[must_use]
pub fn strip_windows_verbatim(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(s) = path.to_str() {
            if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
                return PathBuf::from(format!(r"\\{rest}"));
            }
            if let Some(rest) = s.strip_prefix(r"\\?\") {
                return PathBuf::from(rest);
            }
        }
        path
    }
    #[cfg(not(windows))]
    {
        path
    }
}

/// Cross-platform canonicalize that strips Windows `\\?\` verbatim prefixes so
/// paths remain compatible with external executables (e.g. Bambu Studio CLI) and JSON output.
#[must_use]
pub fn canonicalize_clean(path: &Path) -> PathBuf {
    match fs::canonicalize(path) {
        Ok(p) => strip_windows_verbatim(p),
        Err(_) => path.to_path_buf(),
    }
}

/// Read up to `max_bytes` from a file without loading an unbounded payload into RAM.
pub fn read_bounded_bytes(path: &Path, max_bytes: usize) -> Result<Vec<u8>, String> {
    let file = File::open(path).map_err(|e| format!("failed to open {}: {e}", path.display()))?;
    let mut buf = Vec::new();
    let limit = (max_bytes as u64).saturating_add(1);
    file.take(limit)
        .read_to_end(&mut buf)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    if buf.len() > max_bytes {
        return Err(format!(
            "file {} exceeds maximum allowed size ({} bytes)",
            path.display(),
            max_bytes
        ));
    }
    Ok(buf)
}

/// Read a UTF-8 text file up to `max_bytes` without loading an unbounded payload into RAM.
pub fn read_bounded_utf8(path: &Path, max_bytes: usize) -> Result<String, String> {
    let bytes = read_bounded_bytes(path, max_bytes)?;
    String::from_utf8(bytes).map_err(|e| format!("file {} is not valid UTF-8: {e}", path.display()))
}

/// Read a private config/cache UTF-8 file refusing symlinks (`O_NOFOLLOW` on Unix) and enforcing `max_bytes`.
pub fn read_bounded_utf8_nofollow(path: &Path, max_bytes: usize) -> Result<String, String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("failed to stat {}: {e}", path.display()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!(
            "refusing to read symlink or non-regular file: {}",
            path.display()
        ));
    }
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
    let limit = (max_bytes as u64).saturating_add(1);
    file.take(limit)
        .read_to_end(&mut buf)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    if buf.len() > max_bytes {
        return Err(format!(
            "file {} exceeds maximum allowed size ({} bytes)",
            path.display(),
            max_bytes
        ));
    }
    String::from_utf8(buf).map_err(|e| format!("file {} is not valid UTF-8: {e}", path.display()))
}

/// Ensure a private directory exists with `0o700` permissions on Unix, refusing symlinks.
pub fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    if let Ok(pre_meta) = fs::symlink_metadata(dir)
        && (pre_meta.file_type().is_symlink() || !pre_meta.is_dir())
    {
        return Err(format!(
            "refusing to use symlink or non-directory path: {}",
            dir.display()
        ));
    }
    fs::create_dir_all(dir)
        .map_err(|e| format!("failed to create directory {}: {e}", dir.display()))?;
    let meta = fs::symlink_metadata(dir)
        .map_err(|e| format!("failed to stat directory {}: {e}", dir.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!(
            "refusing to use symlink or non-directory path: {}",
            dir.display()
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

/// Atomically write a private file (`0o600` on Unix, `create_new(true)`, `O_NOFOLLOW`),
/// refusing to write through symlinks on either the parent directory or target path.
pub fn write_private_atomic(target: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        ensure_private_dir(parent)?;
    }
    write_atomic_inner(target, bytes, true)
}

/// Atomically write a regular output file (`create_new(true)`, `O_NOFOLLOW` on Unix),
/// refusing to overwrite a symlink target.
pub fn write_file_atomic(target: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        if let Ok(pre_meta) = fs::symlink_metadata(parent)
            && !pre_meta.is_dir()
        {
            return Err(format!(
                "output parent is not a directory: {}",
                parent.display()
            ));
        }
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;
    }
    write_atomic_inner(target, bytes, false)
}

fn write_atomic_inner(target: &Path, bytes: &[u8], private_mode: bool) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(target)
        && meta.file_type().is_symlink()
    {
        return Err(format!(
            "refusing to write through symlink: {}",
            target.display()
        ));
    }
    let seq = ATOMIC_SEQ.fetch_add(1, Ordering::Relaxed);
    let base_name = target.file_name().and_then(|n| n.to_str()).unwrap_or("m3f");
    let tmp_name = format!(".{base_name}.{}.{seq}.tmp", std::process::id());
    let tmp_path = target.with_file_name(tmp_name);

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

    let mut file = opts
        .open(&tmp_path)
        .map_err(|e| format!("failed to create temp file {}: {e}", tmp_path.display()))?;
    if let Err(e) = file
        .write_all(bytes)
        .and_then(|()| file.flush())
        .and_then(|()| file.sync_all())
    {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "failed to write temp file {}: {e}",
            tmp_path.display()
        ));
    }
    drop(file);
    fs::rename(&tmp_path, target).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!(
            "failed to commit atomic write {} -> {}: {e}",
            tmp_path.display(),
            target.display()
        )
    })
}
