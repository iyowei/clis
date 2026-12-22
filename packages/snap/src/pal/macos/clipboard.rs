use std::path::{Path, PathBuf};
use std::time::SystemTime;

use objc2::rc::autoreleasepool;
use objc2::runtime::ProtocolObject;
use objc2_app_kit::{
    NSPasteboard, NSPasteboardItem, NSPasteboardTypeFileURL, NSPasteboardTypePNG,
    NSPasteboardTypeString, NSPasteboardWriting,
};
use objc2_foundation::{NSArray, NSData, NSString, NSURL};

use crate::export::OutputFormat;

pub(super) const MAX_CLIPBOARD_TEMP_FILES: usize = 12;

/// 通过 macOS 原生 `NSPasteboard::generalPasteboard()` 写入纯文本 (彻底替代 `arboard`).
pub fn copy_text_to_clipboard_macos(text: &str) -> Result<(), String> {
    autoreleasepool(|_| {
        let pb = NSPasteboard::generalPasteboard();
        pb.clearContents();
        let ns = NSString::from_str(text);
        // SAFETY: `NSPasteboardTypeString` 为 AppKit 静态字符串常量.
        let ok = unsafe { pb.setString_forType(&ns, NSPasteboardTypeString) };
        if ok {
            Ok(())
        } else {
            Err("NSPasteboard failed to accept text".to_string())
        }
    })
}

/// 通过 macOS 原生 `NSPasteboard::generalPasteboard()` 读取纯文本 (彻底替代 `arboard`).
#[must_use]
pub fn read_text_from_clipboard_macos() -> Option<String> {
    autoreleasepool(|_| {
        let pb = NSPasteboard::generalPasteboard();
        // SAFETY: `NSPasteboardTypeString` 为 AppKit 静态字符串常量.
        unsafe { pb.stringForType(NSPasteboardTypeString) }.map(|s| s.to_string())
    })
}

/// 通过 macOS 原生 `NSPasteboard::generalPasteboard()` 校验剪贴板可用性.
#[must_use]
pub fn check_clipboard_ready_macos() -> bool {
    autoreleasepool(|_| {
        let _ = NSPasteboard::generalPasteboard();
        true
    })
}

/// 将无损优化后的图像字节写入 macOS 系统剪贴板.
/// PNG 不透明直写 `public.png`; 含透明裁剪像素或使用 AVIF/WebP 格式时写入对应扩展名临时文件 (`public.file-url`) + 格式 UTI + `public.png` 双重回退, 兼顾文件发送端与位图粘贴软件.
pub fn copy_image_to_clipboard_macos(
    encoded_bytes: &[u8],
    fallback_png: Option<&[u8]>,
    format: OutputFormat,
    has_alpha: bool,
) -> Result<(), String> {
    autoreleasepool(|_| {
        let pb = NSPasteboard::generalPasteboard();
        pb.clearContents();
        let encoded_data = NSData::with_bytes(encoded_bytes);
        let need_file_url = has_alpha || format != OutputFormat::Png;
        if need_file_url
            && let Some(temp_path) = write_temp_clipboard_image(encoded_bytes, format.extension())
        {
            let path_str = NSString::from_str(&temp_path.to_string_lossy());
            let file_url = NSURL::fileURLWithPath(&path_str);
            if let Some(url_str) = file_url.absoluteString() {
                let item = NSPasteboardItem::new();
                let uti_ns = NSString::from_str(format.uti_macos());
                // SAFETY: `NSPasteboardTypeFileURL` 与 `NSPasteboardTypePNG` 为 AppKit 静态字符串常量.
                let (ok_url, ok_fmt) = unsafe {
                    (
                        item.setString_forType(&url_str, NSPasteboardTypeFileURL),
                        item.setData_forType(&encoded_data, &uti_ns),
                    )
                };
                let ok_fallback = if format == OutputFormat::Png {
                    true
                } else if let Some(png_raw) = fallback_png {
                    let png_data = NSData::with_bytes(png_raw);
                    // SAFETY: `NSPasteboardTypePNG` 为 AppKit 静态字符串常量.
                    unsafe { item.setData_forType(&png_data, NSPasteboardTypePNG) }
                } else {
                    true
                };
                if ok_url && ok_fmt && ok_fallback {
                    let obj: &ProtocolObject<dyn NSPasteboardWriting> =
                        ProtocolObject::from_ref(&*item);
                    let arr = NSArray::from_slice(&[obj]);
                    if pb.writeObjects(&arr) {
                        return Ok(());
                    }
                }
                let _ = std::fs::remove_file(&temp_path);
            }
            pb.clearContents();
        }

        let primary_data = if format == OutputFormat::Png {
            encoded_data
        } else if let Some(png_raw) = fallback_png {
            NSData::with_bytes(png_raw)
        } else {
            encoded_data
        };
        // SAFETY: `NSPasteboardTypePNG` 是 AppKit 静态常量, `primary_data` 为有效 retained `NSData`.
        let ok = unsafe { pb.setData_forType(Some(&primary_data), NSPasteboardTypePNG) };
        if ok {
            Ok(())
        } else {
            Err("NSPasteboard failed to accept image data".to_string())
        }
    })
}

fn write_temp_clipboard_image(bytes: &[u8], ext: &str) -> Option<PathBuf> {
    use std::io::Write;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};

    let uid = unsafe { libc::geteuid() };
    let dir = std::env::temp_dir().join(format!("snap-clip-{uid}"));
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true).mode(0o700);
    builder.create(&dir).ok()?;
    let meta = std::fs::symlink_metadata(&dir).ok()?;
    if meta.file_type().is_symlink() || !meta.is_dir() || meta.uid() != uid {
        return None;
    }
    let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
    prune_clipboard_temp_dir(&dir, MAX_CLIPBOARD_TEMP_FILES.saturating_sub(1));
    let path = dir.join(format!("snap-{}.{ext}", crate::overlay::short_id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
        .ok()?;
    file.write_all(bytes).ok()?;
    Some(path)
}

pub(super) fn prune_clipboard_temp_dir(dir: &Path, keep_newest: usize) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            if !e.file_type().is_ok_and(|t| t.is_file()) {
                return None;
            }
            let path = e.path();
            let ext = path.extension().and_then(|s| s.to_str());
            if !matches!(ext, Some("png" | "avif" | "webp")) {
                return None;
            }
            let modified = e
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            Some((modified, path))
        })
        .collect();
    if files.len() <= keep_newest {
        return;
    }
    files.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, old_path) in files.into_iter().skip(keep_newest) {
        let _ = std::fs::remove_file(old_path);
    }
}
