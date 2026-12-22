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
/// refusing to overwrite a symlink target while permitting OS directory symlinks on
/// ancestor/parent paths (e.g. macOS `/tmp -> private/tmp`, `/var -> private/var`).
pub fn write_file_atomic(target: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = target.parent()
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
    write_atomic_inner(target, bytes, false)
}

fn write_atomic_inner(target: &Path, bytes: &[u8], private_mode: bool) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(target) {
        if meta.file_type().is_symlink() {
            return Err(format!(
                "refusing to write through symlink: {}",
                target.display()
            ));
        }
        if meta.is_dir() {
            return Err(format!(
                "output target is a directory: {}",
                target.display()
            ));
        }
    }
    let Some(base_os) = target.file_name() else {
        return Err(format!(
            "output target has no file name: {}",
            target.display()
        ));
    };
    let seq = ATOMIC_SEQ.fetch_add(1, Ordering::Relaxed);
    let base_name = base_os.to_str().unwrap_or("m3f");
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_file_atomic_rejects_regular_file_parent_and_dir_target() {
        let td = tempfile::tempdir().unwrap();
        let file_parent = td.path().join("not_a_dir");
        fs::write(&file_parent, b"plain").unwrap();
        let err = write_file_atomic(&file_parent.join("out.bin"), b"hello").unwrap_err();
        assert!(err.contains("output parent is not a directory"), "{err}");

        let dir_target = td.path().join("existing_dir");
        fs::create_dir_all(&dir_target).unwrap();
        let err_dir = write_file_atomic(&dir_target, b"hello").unwrap_err();
        assert!(
            err_dir.contains("output target is a directory"),
            "{err_dir}"
        );

        let err_empty = write_file_atomic(Path::new(""), b"hello").unwrap_err();
        assert!(
            err_empty.contains("output target has no file name"),
            "{err_empty}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn write_file_atomic_allows_symlinked_parent_dir_but_refuses_symlink_target() {
        use std::os::unix::fs::symlink;

        let td = tempfile::tempdir().unwrap();
        let real_dir = td.path().join("real_tmp");
        fs::create_dir_all(&real_dir).unwrap();

        // Mirrors macOS `/tmp -> private/tmp` directory symlink
        let link_dir = td.path().join("sym_tmp");
        symlink(&real_dir, &link_dir).unwrap();

        let out_direct = link_dir.join("out.bin");
        write_file_atomic(&out_direct, b"payload-1").unwrap();
        assert_eq!(fs::read(&out_direct).unwrap(), b"payload-1");
        assert_eq!(fs::read(real_dir.join("out.bin")).unwrap(), b"payload-1");

        // Atomic overwrite of existing regular file through symlinked parent leaves no .tmp residue
        write_file_atomic(&out_direct, b"payload-1-updated").unwrap();
        assert_eq!(fs::read(&out_direct).unwrap(), b"payload-1-updated");
        let leftover_tmps: Vec<_> = fs::read_dir(&real_dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(
            leftover_tmps.is_empty(),
            "leftover tmp files: {leftover_tmps:?}"
        );

        // Nested subdir under symlinked parent must also succeed
        let out_nested = link_dir.join("nested").join("deep.bin");
        write_file_atomic(&out_nested, b"payload-2").unwrap();
        assert_eq!(fs::read(&out_nested).unwrap(), b"payload-2");

        // Target file itself being a symlink (existing OR broken) must STILL be refused
        let victim = td.path().join("victim.txt");
        fs::write(&victim, b"keep-me").unwrap();
        let sym_target = link_dir.join("evil_target.bin");
        symlink(&victim, &sym_target).unwrap();
        let err = write_file_atomic(&sym_target, b"overwrite").unwrap_err();
        assert!(err.contains("refusing to write through symlink"), "{err}");
        assert_eq!(fs::read(&victim).unwrap(), b"keep-me");

        let ghost_victim = td.path().join("ghost_victim.txt");
        let broken_sym_target = link_dir.join("broken_target.bin");
        symlink(&ghost_victim, &broken_sym_target).unwrap();
        let err_broken_t = write_file_atomic(&broken_sym_target, b"create").unwrap_err();
        assert!(
            err_broken_t.contains("refusing to write through symlink"),
            "{err_broken_t}"
        );
        assert!(!ghost_victim.exists());

        // Parent being a symlink to a regular file must fail
        let sym_to_file = td.path().join("link_to_file");
        symlink(&victim, &sym_to_file).unwrap();
        let err_file = write_file_atomic(&sym_to_file.join("out.bin"), b"x").unwrap_err();
        assert!(
            err_file.contains("output parent is not a directory"),
            "{err_file}"
        );

        // Parent being a broken symlink must fail cleanly
        let broken_parent = td.path().join("broken_dir_link");
        symlink(td.path().join("does_not_exist"), &broken_parent).unwrap();
        let err_broken = write_file_atomic(&broken_parent.join("out.bin"), b"x").unwrap_err();
        assert!(
            err_broken.contains("output parent is not a directory"),
            "{err_broken}"
        );
    }
}
