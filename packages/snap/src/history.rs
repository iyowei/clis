use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::main_config_path;
use crate::export::{OutputFormat, encode_fast_png};
use crate::i18n::Locale;
use crate::overlay::short_id;

pub const MAX_HISTORY_ENTRIES: usize = 30;
const THUMB_MAX_W: u32 = 280;
static HISTORY_IO_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: String,
    pub timestamp_secs: u64,
    pub width: u32,
    pub height: u32,
    pub format: String,
    pub image_path: PathBuf,
    pub thumb_path: PathBuf,
}

#[must_use]
pub fn history_root_dir() -> Option<PathBuf> {
    main_config_path().and_then(|p| p.parent().map(|d| d.join("history")))
}

fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// 当且仅当 `enabled == true` 时将截屏同步写入 `~/.config/snap/history/` (默认关闭, 保持零磁盘 I/O; 供 CLI / 无头 / 单测使用).
pub fn record_capture(
    enabled: bool,
    width: u32,
    height: u32,
    rgba: &[u8],
    encoded_bytes: &[u8],
    format: OutputFormat,
) {
    if !enabled {
        return;
    }
    let Some(root) = history_root_dir() else {
        return;
    };
    let _ = record_capture_to_dir(
        &root,
        width,
        height,
        rgba,
        encoded_bytes,
        format,
        now_epoch_secs(),
    );
}

/// 异步后台持久化截屏历史 (供常驻交互态如 `snap _warm` 调用, 将缩略图缩放/编码与 3 次磁盘落盘移出 UI 隐藏主路径).
/// 内部经 `HISTORY_IO_LOCK` 串行化 `index.json` 更新并保留严格 FIFO 30 条上限; 线程创建失败时平滑回退同步落盘.
pub fn record_capture_async(
    enabled: bool,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    encoded_bytes: Vec<u8>,
    format: OutputFormat,
) {
    if !enabled {
        return;
    }
    let Some(root) = history_root_dir() else {
        return;
    };
    let ts = now_epoch_secs();
    let _ = record_capture_async_to_dir(root, width, height, rgba, encoded_bytes, format, ts);
}

fn record_capture_async_to_dir(
    root: PathBuf,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    encoded_bytes: Vec<u8>,
    format: OutputFormat,
    timestamp_secs: u64,
) -> Option<std::thread::JoinHandle<()>> {
    let payload = Arc::new(Mutex::new(Some((root, rgba, encoded_bytes))));
    let worker_payload = Arc::clone(&payload);
    match std::thread::Builder::new()
        .name("snap-history-io".to_string())
        .spawn(move || {
            let item = worker_payload
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            if let Some((root, rgba, encoded_bytes)) = item {
                let _ = record_capture_to_dir(
                    &root,
                    width,
                    height,
                    &rgba,
                    &encoded_bytes,
                    format,
                    timestamp_secs,
                );
                crate::telemetry::flush();
            }
        }) {
        Ok(handle) => Some(handle),
        Err(_) => {
            let item = payload
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take();
            if let Some((root, rgba, encoded_bytes)) = item {
                let _ = record_capture_to_dir(
                    &root,
                    width,
                    height,
                    &rgba,
                    &encoded_bytes,
                    format,
                    timestamp_secs,
                );
            }
            None
        }
    }
}

fn ensure_private_dir(dir: &Path) -> Option<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(dir).ok()?;
        let meta = fs::symlink_metadata(dir).ok()?;
        // SAFETY: POSIX `geteuid()` 无副作用.
        let uid = unsafe { libc::geteuid() };
        if meta.file_type().is_symlink() || !meta.is_dir() || meta.uid() != uid {
            return None;
        }
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir).ok()?;
    }
    Some(())
}

fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut f = opts.open(path).map_err(|e| e.to_string())?;
    f.write_all(bytes).map_err(|e| e.to_string())?;
    let _ = f.flush();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn safe_item_path_with_canon(canon_items: &Path, candidate: &Path) -> Option<PathBuf> {
    let meta = fs::symlink_metadata(candidate).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let canon_cand = fs::canonicalize(candidate).ok()?;
    if canon_cand.starts_with(canon_items) && canon_cand != canon_items {
        Some(canon_cand)
    } else {
        None
    }
}

/// 校验历史条目引用路径严格落于 `<root>/items/` 且为非符号链接的普通文件, 防止篡改 `index.json` 任意读删.
#[must_use]
pub fn safe_history_item_path(root: &Path, candidate: &Path) -> Option<PathBuf> {
    let canon_items = fs::canonicalize(root.join("items")).ok()?;
    safe_item_path_with_canon(&canon_items, candidate)
}

fn remove_safe_item_file(root: &Path, path: &Path) {
    if let Some(safe) = safe_history_item_path(root, path) {
        let _ = fs::remove_file(safe);
    }
}

pub fn record_capture_to_dir(
    root: &Path,
    width: u32,
    height: u32,
    rgba: &[u8],
    encoded_bytes: &[u8],
    format: OutputFormat,
    timestamp_secs: u64,
) -> Option<HistoryEntry> {
    if width == 0
        || height == 0
        || rgba.len()
            < (width as usize)
                .saturating_mul(height as usize)
                .saturating_mul(4)
        || encoded_bytes.is_empty()
    {
        return None;
    }
    let io_started = std::time::Instant::now();
    let res = (|| -> Option<HistoryEntry> {
        ensure_private_dir(root)?;
        let items_dir = root.join("items");
        ensure_private_dir(&items_dir)?;

        let id = format!("{timestamp_secs}-{}", short_id());
        let ext = format.extension();
        let image_path = items_dir.join(format!("{id}.{ext}"));
        let thumb_path = items_dir.join(format!("{id}.thumb.png"));

        write_private_file(&image_path, encoded_bytes).ok()?;
        let (tw, th, thumb_rgba) = downscale_thumbnail_rgba(width, height, rgba, THUMB_MAX_W);
        let Ok(thumb_png) = encode_fast_png(tw, th, &thumb_rgba) else {
            let _ = fs::remove_file(&image_path);
            return None;
        };
        if write_private_file(&thumb_path, &thumb_png).is_err() {
            let _ = fs::remove_file(&image_path);
            return None;
        }

        let entry = HistoryEntry {
            id,
            timestamp_secs,
            width,
            height,
            format: ext.to_uppercase(),
            image_path,
            thumb_path,
        };

        let _io_guard = HISTORY_IO_LOCK
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let mut entries = load_entries_from_dir(root);
        entries.insert(0, entry.clone());
        while entries.len() > MAX_HISTORY_ENTRIES {
            if let Some(removed) = entries.pop() {
                remove_safe_item_file(root, &removed.image_path);
                remove_safe_item_file(root, &removed.thumb_path);
            }
        }
        let _ = save_entries_to_dir(root, &entries);
        Some(entry)
    })();
    crate::telemetry::track(crate::telemetry::TelemetryEvent::HistoryIoCompleted {
        duration_ms: u64::try_from(io_started.elapsed().as_millis()).unwrap_or(u64::MAX),
        ok: res.is_some(),
    });
    res
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[must_use]
pub fn load_entries() -> Vec<HistoryEntry> {
    history_root_dir().map_or_else(Vec::new, |r| load_entries_from_dir(&r))
}

const MAX_HISTORY_INDEX_BYTES: usize = 512 * 1024;

fn read_bounded_history_file(path: &Path, max_bytes: usize) -> Option<String> {
    use std::io::Read;
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = opts.open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > max_bytes as u64 {
        return None;
    }
    let mut raw = Vec::new();
    file.take(max_bytes as u64 + 1).read_to_end(&mut raw).ok()?;
    if raw.len() > max_bytes {
        return None;
    }
    String::from_utf8(raw).ok()
}

pub fn load_entries_from_dir(root: &Path) -> Vec<HistoryEntry> {
    let idx_path = root.join("index.json");
    let Some(raw) = read_bounded_history_file(&idx_path, MAX_HISTORY_INDEX_BYTES) else {
        return Vec::new();
    };
    let Ok(canon_items) = fs::canonicalize(root.join("items")) else {
        return Vec::new();
    };
    let mut list: Vec<HistoryEntry> = serde_json::from_str(&raw).unwrap_or_default();
    // 独立校验缩略图与原图路径, 杜绝一条合法另一条指向外部/符号链接的 `||` 绕过
    list.retain_mut(|e| {
        let safe_img = safe_item_path_with_canon(&canon_items, &e.image_path);
        let safe_thumb = safe_item_path_with_canon(&canon_items, &e.thumb_path);
        match (safe_img, safe_thumb) {
            (Some(img), Some(thumb)) => {
                e.image_path = img;
                e.thumb_path = thumb;
                true
            }
            (Some(img), None) => {
                e.thumb_path = img.clone();
                e.image_path = img;
                true
            }
            (None, Some(thumb)) => {
                e.image_path = thumb.clone();
                e.thumb_path = thumb;
                true
            }
            (None, None) => false,
        }
    });
    list
}

fn save_entries_to_dir(root: &Path, entries: &[HistoryEntry]) -> Result<(), String> {
    ensure_private_dir(root).ok_or_else(|| "unable to create history dir".to_string())?;
    let json = serde_json::to_string_pretty(entries).map_err(|e| e.to_string())?;
    let tmp = root.join(format!("index.{}.{}.tmp", std::process::id(), short_id()));
    write_private_file(&tmp, json.as_bytes())?;
    fs::rename(&tmp, root.join("index.json")).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn delete_entry(id: &str) {
    if let Some(root) = history_root_dir() {
        delete_entry_from_dir(&root, id);
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn delete_entry_from_dir(root: &Path, id: &str) {
    let _io_guard = HISTORY_IO_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut entries = load_entries_from_dir(root);
    entries.retain(|e| {
        if e.id == id {
            remove_safe_item_file(root, &e.image_path);
            remove_safe_item_file(root, &e.thumb_path);
            false
        } else {
            true
        }
    });
    let _ = save_entries_to_dir(root, &entries);
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn clear_all() {
    if let Some(root) = history_root_dir() {
        clear_all_in_dir(&root);
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn clear_all_in_dir(root: &Path) {
    let _io_guard = HISTORY_IO_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for e in load_entries_from_dir(root) {
        remove_safe_item_file(root, &e.image_path);
        remove_safe_item_file(root, &e.thumb_path);
    }
    let _ = fs::remove_file(root.join("index.json"));
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[must_use]
pub fn format_from_str(s: &str) -> OutputFormat {
    match s.to_ascii_lowercase().as_str() {
        "avif" => OutputFormat::Avif,
        "webp" => OutputFormat::Webp,
        _ => OutputFormat::Png,
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[must_use]
pub fn relative_time_label(timestamp_secs: u64, locale: Locale) -> String {
    let now = now_epoch_secs();
    let elapsed = now.saturating_sub(timestamp_secs);
    if elapsed < 60 {
        return match locale {
            Locale::ZhCn => "刚刚".to_string(),
            Locale::ZhHk | Locale::ZhMo => "剛剛".to_string(),
            Locale::Ja => "たった今".to_string(),
            Locale::Ko | Locale::KoKp => "방금 전".to_string(),
            _ => "Just now".to_string(),
        };
    }
    if elapsed < 3600 {
        let m = elapsed / 60;
        return if locale.is_zh() {
            format!("{m} 分钟前")
        } else {
            format!("{m}m ago")
        };
    }
    if elapsed < 86_400 {
        let h = elapsed / 3600;
        return if locale.is_zh() {
            format!("{h} 小时前")
        } else {
            format!("{h}h ago")
        };
    }
    let d = elapsed / 86_400;
    if locale.is_zh() {
        format!("{d} 天前")
    } else {
        format!("{d}d ago")
    }
}

fn downscale_thumbnail_rgba(w: u32, h: u32, rgba: &[u8], max_w: u32) -> (u32, u32, Vec<u8>) {
    if w <= max_w {
        return (w, h, rgba.to_vec());
    }
    let tw = max_w.max(16);
    let th = ((u64::from(h) * u64::from(tw)) / u64::from(w.max(1))).clamp(12, 320) as u32;
    if let Some(scaled) = crate::pal::downscale_rgba_accelerated(rgba, w, h, tw, th) {
        return (tw, th, scaled);
    }
    let mut out = vec![0_u8; (tw as usize) * (th as usize) * 4];
    for ty in 0..th {
        let sy =
            (((ty as f32) + 0.5) * (h as f32) / (th as f32)).clamp(0.0, (h - 1) as f32) as usize;
        for tx in 0..tw {
            let sx = (((tx as f32) + 0.5) * (w as f32) / (tw as f32)).clamp(0.0, (w - 1) as f32)
                as usize;
            let src_i = (sy * (w as usize) + sx) * 4;
            let dst_i = ((ty as usize) * (tw as usize) + (tx as usize)) * 4;
            out[dst_i..dst_i + 4].copy_from_slice(&rgba[src_i..src_i + 4]);
        }
    }
    (tw, th, out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_history_performs_zero_io() {
        let fake_rgba = vec![255_u8; 16 * 16 * 4];
        record_capture(false, 16, 16, &fake_rgba, &[1, 2, 3], OutputFormat::Png);
    }

    #[test]
    fn fifo_caps_at_thirty_and_delete_works() {
        let root = std::env::temp_dir().join(format!("snap-hist-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);

        let rgba = vec![180_u8; 12 * 10 * 4];
        let png = encode_fast_png(12, 10, &rgba).unwrap();
        for i in 0..33_u64 {
            let _ = record_capture_to_dir(&root, 12, 10, &rgba, &png, OutputFormat::Png, 1000 + i);
        }
        let loaded = load_entries_from_dir(&root);
        assert_eq!(loaded.len(), MAX_HISTORY_ENTRIES);
        assert_eq!(loaded[0].timestamp_secs, 1032);

        let remove_id = loaded[0].id.clone();
        delete_entry_from_dir(&root, &remove_id);
        let after = load_entries_from_dir(&root);
        assert_eq!(after.len(), MAX_HISTORY_ENTRIES - 1);
        assert!(!after.iter().any(|e| e.id == remove_id));

        clear_all_in_dir(&root);
        assert!(load_entries_from_dir(&root).is_empty());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_history_paths_escaping_items_directory() {
        let root = std::env::temp_dir().join(format!("snap-hist-sec-{}", std::process::id()));
        let items = root.join("items");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&items).unwrap();

        let outside = root.join("outside-secret.png");
        fs::write(&outside, b"secret").unwrap();

        let evil = vec![HistoryEntry {
            id: "evil".to_string(),
            timestamp_secs: 1,
            width: 10,
            height: 10,
            format: "PNG".to_string(),
            image_path: outside.clone(),
            thumb_path: root.join("../outside-secret.png"),
        }];
        save_entries_to_dir(&root, &evil).unwrap();

        assert!(load_entries_from_dir(&root).is_empty());
        delete_entry_from_dir(&root, "evil");
        clear_all_in_dir(&root);
        assert!(
            outside.exists(),
            "containment must never delete outside files"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn async_history_persists_concurrent_writes_with_fifo_cap() {
        let root = std::env::temp_dir().join(format!(
            "snap-hist-async-{}-{}",
            std::process::id(),
            short_id()
        ));
        let _ = fs::remove_dir_all(&root);

        let rgba = vec![140_u8; 16 * 12 * 4];
        let png = encode_fast_png(16, 12, &rgba).expect("encode png");
        let mut handles = Vec::new();
        for i in 0..8_u64 {
            if let Some(h) = record_capture_async_to_dir(
                root.clone(),
                16,
                12,
                rgba.clone(),
                png.clone(),
                OutputFormat::Png,
                2000 + i,
            ) {
                handles.push(h);
            }
        }
        for h in handles {
            h.join().expect("join async history worker");
        }
        let loaded = load_entries_from_dir(&root);
        assert_eq!(loaded.len(), 8);
        assert!(
            loaded
                .iter()
                .all(|e| e.image_path.exists() && e.thumb_path.exists())
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn write_private_file_refuses_to_follow_symlink() {
        let root = std::env::temp_dir().join(format!(
            "snap-hist-nofollow-{}-{}",
            std::process::id(),
            short_id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let target = root.join("victim.txt");
        fs::write(&target, b"original-secret").unwrap();
        let link = root.join("symlink.png");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let res = write_private_file(&link, b"overwritten");
        assert!(res.is_err(), "O_NOFOLLOW must reject symlink target");
        assert_eq!(fs::read(&target).unwrap(), b"original-secret");

        let _ = fs::remove_dir_all(&root);
    }
}
