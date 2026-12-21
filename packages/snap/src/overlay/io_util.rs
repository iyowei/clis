use super::*;

pub fn write_png_bytes(path: &std::path::Path, png_bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let parent = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => std::path::Path::new("."),
    };
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("failed to create directory {}: {e}", parent.display()))?;
    // 使用同目录 `create_new + O_NOFOLLOW` 临时文件 + 原子 `rename`, 杜绝符号链接跟随覆写与半截损坏文件
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("snap.out");
    let tmp_path = parent.join(format!(
        ".{file_name}.{}.{}.tmp",
        std::process::id(),
        short_id()
    ));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o644).custom_flags(libc::O_NOFOLLOW);
    }
    let mut f = opts
        .open(&tmp_path)
        .map_err(|e| format!("failed to create temp file {}: {e}", tmp_path.display()))?;
    if let Err(e) = f.write_all(png_bytes).and_then(|()| f.flush()) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("failed to write {}: {e}", path.display()));
    }
    drop(f);
    std::fs::rename(&tmp_path, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp_path);
        format!("failed to move temp file to {}: {e}", path.display())
    })
}

pub(super) fn read_clipboard_text() -> Option<String> {
    crate::pal::read_text_from_clipboard()
}

#[cfg(test)]
#[must_use]
pub fn default_pictures_path() -> PathBuf {
    default_pictures_path_for(OutputFormat::Png)
}

#[must_use]
pub fn default_pictures_path_for(format: OutputFormat) -> PathBuf {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("USERPROFILE")
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
        .map(|h| h.join("Pictures"))
        .unwrap_or_else(std::env::temp_dir);

    #[cfg(not(target_os = "windows"))]
    let base = std::env::var_os("XDG_PICTURES_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|h| !h.is_empty())
                .map(PathBuf::from)
                .map(|h| h.join("Pictures"))
        })
        .unwrap_or_else(std::env::temp_dir);

    let ext = format.extension();
    for _ in 0..16 {
        let candidate = base.join(format!("snap-{}.{ext}", short_id()));
        if !candidate.exists() {
            return candidate;
        }
    }
    base.join(format!("snap-{}.{ext}", short_id()))
}

pub fn short_id() -> String {
    const ALPHABET: &[u8; 31] = b"23456789abcdefghjkmnpqrstuvwxyz";
    static COUNTER: AtomicU64 = AtomicU64::new(0);

    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0_u64, |d| u64::try_from(d.as_nanos()).unwrap_or(u64::MAX));
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());

    let mut z =
        nanos ^ pid.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ seq.wrapping_mul(0x517c_c1b7_2722_0a95);
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^= z >> 31;

    let mut out = String::with_capacity(7);
    let mut n = z;
    for _ in 0..7 {
        let idx = (n % 31) as usize;
        out.push(char::from(ALPHABET[idx]));
        n /= 31;
    }
    out
}
