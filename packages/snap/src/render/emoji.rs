#![cfg_attr(target_os = "macos", allow(unsafe_code))]
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use tiny_skia::{Pixmap, PixmapMut, PixmapPaint, Transform};

use crate::coords::CanvasLocalPt;

type EmojiCacheMap = HashMap<u32, HashMap<String, Arc<Pixmap>>>;
static EMOJI_CACHE: OnceLock<Mutex<EmojiCacheMap>> = OnceLock::new();

/// 在目标画布指定中心点绘制苹果彩色 Emoji 贴纸 (带尺寸分桶缓存与柔暗立体阴影).
pub fn render_emoji_sticker(
    pm: &mut PixmapMut<'_>,
    center: CanvasLocalPt,
    size_px: f32,
    emoji: &str,
) {
    let target_px = size_px.round().clamp(24.0, 240.0) as u32;
    let bucket_px = target_px.div_ceil(4) * 4;
    let Some(pix) = get_or_rasterize_emoji(emoji, bucket_px) else {
        let eng = crate::text::TextEngine::global();
        let (tw, th) = eng.measure(emoji, size_px * 0.72, false);
        eng.draw(
            pm,
            emoji,
            center.x - tw * 0.5,
            center.y - th * 0.5,
            size_px * 0.72,
            [255, 255, 255, 255],
            false,
        );
        return;
    };

    let scale = (size_px / (pix.width() as f32)).clamp(0.4, 2.0);
    let draw_w = (pix.width() as f32) * scale;
    let draw_h = (pix.height() as f32) * scale;
    let x = center.x - draw_w * 0.5;
    let y = center.y - draw_h * 0.5;

    let paint = PixmapPaint {
        quality: tiny_skia::FilterQuality::Bilinear,
        ..PixmapPaint::default()
    };
    let xform = Transform::from_scale(scale, scale).post_translate(x, y);
    pm.draw_pixmap(0, 0, (*pix).as_ref(), &paint, xform, None);
}

fn get_or_rasterize_emoji(emoji: &str, size_px: u32) -> Option<Arc<Pixmap>> {
    let cache = EMOJI_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    // 两级分桶缓存 (size_px -> &str 借用查询): 命中路径 0 次 String 堆分配
    if let Ok(guard) = cache.lock()
        && let Some(hit) = guard.get(&size_px).and_then(|bucket| bucket.get(emoji))
    {
        return Some(hit.clone());
    }
    let rendered = rasterize_emoji_pixmap(emoji, size_px)?;
    let arc = Arc::new(rendered);
    if let Ok(mut guard) = cache.lock() {
        let total: usize = guard.values().map(HashMap::len).sum();
        if total > 512 {
            guard.clear();
        }
        guard
            .entry(size_px)
            .or_default()
            .insert(emoji.to_string(), arc.clone());
    }
    Some(arc)
}

#[cfg(target_os = "macos")]
fn rasterize_emoji_pixmap(emoji: &str, size_px: u32) -> Option<Pixmap> {
    use objc2::AnyThread;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{
        NSBitmapFormat, NSBitmapImageRep, NSColorSpace, NSFont, NSFontAttributeName,
        NSGraphicsContext, NSStringDrawing,
    };
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_foundation::{NSDictionary, NSString};

    autoreleasepool(|_| {
        let dim_u32 = size_px.max(16);
        let dim = i32::try_from(dim_u32).ok()?;
        let dim_isize = dim as isize;
        let bpr = dim_isize.checked_mul(4)?;

        let cs_name = NSString::from_str("NSCalibratedRGBColorSpace");
        // SAFETY: `planes = null_mut()` 指示 Cocoa 自建 8bpc RGBA 预乘缓冲区 (`dim * dim`).
        let raw_rep: Retained<NSBitmapImageRep> = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(),
                std::ptr::null_mut(),
                dim_isize,
                dim_isize,
                8,
                4,
                true,
                false,
                &cs_name,
                NSBitmapFormat::empty(),
                bpr,
                32,
            )?
        };
        let rep = raw_rep
            .bitmapImageRepByRetaggingWithColorSpace(&NSColorSpace::sRGBColorSpace())
            .unwrap_or(raw_rep);

        let ctx = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
        let dim_f64 = f64::from(dim_u32);
        let font_pt = dim_f64 * 0.78;
        let font = NSFont::fontWithName_size(&NSString::from_str("AppleColorEmoji"), font_pt)
            .unwrap_or_else(|| NSFont::systemFontOfSize(font_pt));

        // SAFETY: `NSFont` 继承自 `NSObject`/`AnyObject`, `NSFontAttributeName` 类型为 `&NSString`.
        let attrs: Retained<NSDictionary<NSString, AnyObject>> = unsafe {
            let font_obj: &AnyObject = (&*font as &objc2::runtime::NSObject).as_ref();
            NSDictionary::from_slices(&[NSFontAttributeName], &[font_obj])
        };

        let ns_str = NSString::from_str(emoji);

        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&ctx));
        // SAFETY: 已激活当前离屏位图 `NSGraphicsContext`, `attrs` 类型匹配 `NSAttributedStringKey -> NSFont`.
        unsafe {
            let measured = ns_str.sizeWithAttributes(Some(&attrs));
            let dx = (dim_f64 - measured.width) * 0.5;
            let dy = (dim_f64 - measured.height) * 0.5;
            let rect = CGRect::new(
                CGPoint::new(dx.max(0.0), dy.max(0.0)),
                CGSize::new(dim_f64, dim_f64),
            );
            ns_str.drawInRect_withAttributes(rect, Some(&attrs));
        }
        ctx.flushGraphics();
        NSGraphicsContext::restoreGraphicsState_class();

        let ptr = rep.bitmapData();
        if ptr.is_null() || rep.pixelsWide() != dim_isize || rep.pixelsHigh() != dim_isize {
            return None;
        }
        let actual_bpr = rep.bytesPerRow();
        if actual_bpr < bpr {
            return None;
        }
        let row_bytes = (dim_u32 as usize).checked_mul(4)?;
        let stride = usize::try_from(actual_bpr).ok()?;
        let total_bytes = stride.checked_mul(dim_u32 as usize)?;
        // SAFETY: 上行已校验 `ptr` 非空、`pixelsWide == dim`、`pixelsHigh == dim` 且 `bytesPerRow >= dim * 4`.
        let src = unsafe { std::slice::from_raw_parts(ptr, total_bytes) };

        let mut pm = Pixmap::new(dim_u32, dim_u32)?;
        let dst = pm.data_mut();
        if stride == row_bytes {
            dst.copy_from_slice(&src[..dst.len()]);
        } else {
            for y in 0..(dim_u32 as usize) {
                let s0 = y * stride;
                let d0 = y * row_bytes;
                dst[d0..d0 + row_bytes].copy_from_slice(&src[s0..s0 + row_bytes]);
            }
        }
        // 确保微柔底阴影衬托彩色 Emoji 轮廓
        add_subtle_shadow(&mut pm, dim_u32);
        Some(pm)
    })
}

#[cfg(not(target_os = "macos"))]
fn rasterize_emoji_pixmap(_emoji: &str, _size_px: u32) -> Option<Pixmap> {
    None
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn add_subtle_shadow(pm: &mut Pixmap, size_px: u32) {
    let w = size_px as usize;
    let h = size_px as usize;
    let shift_y = ((size_px as f32) * 0.045).round().clamp(1.0, 4.0) as usize;
    let out = pm.data_mut();

    // 自底向上原位叠加柔和投影 (仅读取上方未修改行 `y - shift_y`, 零整图克隆)
    for y in (shift_y..h).rev() {
        let dst_row = y * w;
        let src_row = (y - shift_y) * w;
        for x in 0..w {
            let di = (dst_row + x) * 4;
            let fa = u16::from(out[di + 3]);
            if fa >= 250 {
                continue;
            }
            let si = (src_row + x) * 4;
            let sa = (u16::from(out[si + 3]) * 52) >> 8;
            if sa > 0 {
                let inv = 255 - fa;
                let s_prem = ((sa * inv) >> 8).min(255) as u8;
                out[di + 3] = out[di + 3].saturating_add(s_prem);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_apple_color_emoji_into_pixmap() {
        let mut pm = Pixmap::new(96, 96).expect("pixmap");
        render_emoji_sticker(
            &mut pm.as_mut(),
            CanvasLocalPt { x: 48.0, y: 48.0 },
            56.0,
            "🔥",
        );
        let non_zero = pm
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[3] > 20)
            .count();
        assert!(non_zero > 50, "expected emoji pixels, got {non_zero}");
        #[cfg(target_os = "macos")]
        {
            let colorful = pm
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .any(|p| p[3] > 40 && p[0].abs_diff(p[2]) > 25);
            assert!(colorful, "expected color emoji glyph from AppleColorEmoji");
        }
    }
}
