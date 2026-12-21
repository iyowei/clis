use std::ffi::c_void;

use objc2::msg_send;
use objc2::rc::{Allocated, Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject};
use objc2_core_foundation::CGRect;
use objc2_core_graphics::CGImage;
use objc2_foundation::{NSArray, NSDictionary, NSString};
use rayon::prelude::*;

use super::{
    DetectedFragment, MAX_DETECT_DIM_PX, MAX_RECOGNIZE_DIM_PX, RgbView, TextLineBox,
    VISION_TILE_TRIGGER_DIM_PX, compute_vision_tile_rects, dedup_overlapping_fragments,
    dedup_overlapping_text_boxes, is_single_symbol_or_punct, join_line_fragments,
    prepare_view_tile_for_vision, recognition_language_tags, validate_vision_rgbx_bounds,
};
use crate::i18n::Locale;

#[link(name = "Vision", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGColorSpaceSRGB: *const c_void;
    fn CGColorSpaceCreateWithName(name: *const c_void) -> *const c_void;
    fn CGColorSpaceRelease(space: *const c_void);
    fn CGDataProviderCreateWithData(
        info: *const c_void,
        data: *const c_void,
        size: usize,
        release_data: Option<extern "C" fn(*const c_void, *const c_void, usize)>,
    ) -> *const c_void;
    fn CGDataProviderRelease(provider: *const c_void);
    fn CGImageCreate(
        width: usize,
        height: usize,
        bits_per_component: usize,
        bits_per_pixel: usize,
        bytes_per_row: usize,
        space: *const c_void,
        bitmap_info: u32,
        provider: *const c_void,
        decode: *const f64,
        should_interpolate: bool,
        intent: u32,
    ) -> *const CGImage;
    fn CGImageRelease(image: *const CGImage);
}

struct CgGuard<T>(*const T, unsafe extern "C" fn(*const T));
impl<T> Drop for CgGuard<T> {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` 由对应 CoreGraphics `Create` 函数返回 (+1 引用).
            unsafe { (self.1)(self.0) };
        }
    }
}

/// 对已完成不透明拍平与留白预处理的 RGBX8 缓冲执行 `VNRecognizeTextRequest` (`Accurate`).
pub(super) fn perform_vision_text_observations(
    width: u32,
    height: u32,
    rgbx: &[u8],
    locale: Locale,
    use_language_correction: bool,
) -> Result<Retained<NSArray<AnyObject>>, String> {
    let (row_bytes, expected_bytes) = validate_vision_rgbx_bounds(width, height, rgbx.len())?;
    // SAFETY: `validate_vision_rgbx_bounds` 已在边界内独立校验 `width > 0`、`height > 0`、
    // `row_bytes == width * 4` 无溢出且 `rgbx.len() >= expected_bytes == row_bytes * height`;
    // 只读借用 `rgbx` 在本函数内持有且 `_cg_img` / `_dp` 在返回前释放.
    let cg_img_ptr = unsafe {
        let cs_ptr = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        if cs_ptr.is_null() {
            return Err("CGColorSpaceCreateWithName(kCGColorSpaceSRGB) failed".to_string());
        }
        let _cs = CgGuard(cs_ptr, CGColorSpaceRelease);

        let dp_ptr = CGDataProviderCreateWithData(
            std::ptr::null(),
            rgbx.as_ptr().cast::<c_void>(),
            expected_bytes,
            None,
        );
        if dp_ptr.is_null() {
            return Err("CGDataProviderCreateWithData failed".to_string());
        }
        let _dp = CgGuard(dp_ptr, CGDataProviderRelease);

        // kCGBitmapByteOrderDefault (0) | kCGImageAlphaNoneSkipLast (5) = 不透明 RGBX8
        CGImageCreate(
            width as usize,
            height as usize,
            8,
            32,
            row_bytes,
            cs_ptr,
            5,
            dp_ptr,
            std::ptr::null(),
            false,
            0,
        )
    };
    if cg_img_ptr.is_null() {
        return Err("CGImageCreate failed".to_string());
    }
    let _cg_img = CgGuard(cg_img_ptr, CGImageRelease);

    let req_cls = AnyClass::get(c"VNRecognizeTextRequest")
        .ok_or_else(|| "macOS Vision VNRecognizeTextRequest unavailable".to_string())?;
    let handler_cls = AnyClass::get(c"VNImageRequestHandler")
        .ok_or_else(|| "macOS Vision VNImageRequestHandler unavailable".to_string())?;

    // SAFETY: Objective-C Apple Vision 本地识别 API:
    // - `recognitionLevel = 0` (`VNRequestTextRecognitionLevelAccurate`, CJK 必需)
    // - 显式传入 `recognitionLanguages`, 绝不开启会拖慢 20+ 秒冷启动的 `automaticallyDetectsLanguage`
    // - `minimumTextHeight = 0.0_f32` 确保高分辨率长截屏中的小字不被跳过
    let req: Retained<AnyObject> = unsafe { msg_send![req_cls, new] };
    unsafe {
        let _: () = msg_send![&*req, setRecognitionLevel: 0_isize];
        let _: () = msg_send![&*req, setUsesLanguageCorrection: use_language_correction];
        let _: () = msg_send![&*req, setMinimumTextHeight: 0.0_f32];
    }

    let tags: Vec<Retained<NSString>> = recognition_language_tags(locale)
        .into_iter()
        .map(NSString::from_str)
        .collect();
    let lang_arr: Retained<NSArray<NSString>> = NSArray::from_retained_slice(&tags);
    // SAFETY: `setRecognitionLanguages:` 接收有效 `NSArray<NSString>`.
    unsafe {
        let _: () = msg_send![&*req, setRecognitionLanguages: &*lang_arr];
    }

    let empty_opts: Retained<NSDictionary<NSString, AnyObject>> = NSDictionary::new();
    let alloc: Allocated<AnyObject> = unsafe { msg_send![handler_cls, alloc] };
    let handler_opt: Option<Retained<AnyObject>> =
        unsafe { msg_send![alloc, initWithCGImage: cg_img_ptr, options: &*empty_opts] };
    let handler =
        handler_opt.ok_or_else(|| "VNImageRequestHandler initWithCGImage failed".to_string())?;

    let req_arr: Retained<NSArray<AnyObject>> =
        NSArray::from_retained_slice(std::slice::from_ref(&req));
    let mut err_obj: *mut AnyObject = std::ptr::null_mut();
    let performed: bool =
        unsafe { msg_send![&*handler, performRequests: &*req_arr, error: &raw mut err_obj] };
    if !performed {
        let msg = if !err_obj.is_null() {
            let desc: Retained<NSString> = unsafe { msg_send![err_obj, localizedDescription] };
            desc.to_string()
        } else {
            "Vision OCR request failed".to_string()
        };
        return Err(msg);
    }

    let results_opt: Option<Retained<NSArray<AnyObject>>> = unsafe { msg_send![&*req, results] };
    Ok(results_opt.unwrap_or_default())
}

fn detect_text_lines_vision_view_tile(
    view: RgbView<'_>,
    tx: u32,
    ty: u32,
    tw: u32,
    th: u32,
    locale: Locale,
) -> Result<Vec<DetectedFragment>, String> {
    autoreleasepool(|_| {
        let prep = prepare_view_tile_for_vision(view, tx, ty, tw, th, MAX_DETECT_DIM_PX);
        let results =
            perform_vision_text_observations(prep.width, prep.height, &prep.rgba, locale, false)?;
        let mut out = Vec::with_capacity(results.count());
        for i in 0..results.count() {
            let obs = results.objectAtIndex(i);
            let cands: Option<Retained<NSArray<AnyObject>>> =
                unsafe { msg_send![&*obs, topCandidates: 1_usize] };
            let Some(cands) = cands else {
                continue;
            };
            if cands.is_empty() {
                continue;
            }
            let cand = cands.objectAtIndex(0);
            let text_ns: Retained<NSString> = unsafe { msg_send![&*cand, string] };
            let text = text_ns.to_string();
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            let confidence: f32 = unsafe { msg_send![&*cand, confidence] };
            let bbox: CGRect = unsafe { msg_send![&*obs, boundingBox] };
            let mapped = prep.map_vision_bbox_to_orig(
                bbox.origin.x,
                bbox.origin.y,
                bbox.size.width,
                bbox.size.height,
                tw,
                th,
            );
            let single_sym = is_single_symbol_or_punct(trimmed);
            let strong = if single_sym {
                confidence >= 0.45
                    && mapped.w >= 4.0
                    && mapped.h >= 6.0
                    && mapped.h <= mapped.w * 3.5
            } else {
                confidence >= 0.25 && mapped.w >= 4.0 && mapped.h >= 6.0
            };
            let bridgeable = !strong
                && confidence >= 0.20
                && mapped.w >= 3.0
                && mapped.h >= 3.0
                && mapped.h <= mapped.w * 4.0;
            if strong || bridgeable {
                out.push(DetectedFragment {
                    rect: mapped,
                    strong,
                });
            }
        }
        Ok(out)
    })
}

pub(super) fn detect_text_lines_macos_vision_view(
    view: RgbView<'_>,
    locale: Locale,
) -> Result<Vec<DetectedFragment>, String> {
    let orig_w = view.width();
    let orig_h = view.height();
    if orig_w <= VISION_TILE_TRIGGER_DIM_PX && orig_h <= VISION_TILE_TRIGGER_DIM_PX {
        return detect_text_lines_vision_view_tile(view, 0, 0, orig_w, orig_h, locale);
    }
    // 大尺寸 4K/5K 截图按重叠 2D 网格并行送入 Vision (每块独立 autoreleasepool, 零跨线程 ObjC 共享),
    // 直接从只读视图单次构建留白分块缓冲, 避免 Vision 单帧内部下采样导致 12pt Retina 小字整屏漏检 (obs=0).
    let tiles = compute_vision_tile_rects(orig_w, orig_h);
    let all_frags: Vec<DetectedFragment> = tiles
        .into_par_iter()
        .flat_map(|(tx, ty, tw, th)| {
            let mut frags = detect_text_lines_vision_view_tile(view, tx, ty, tw, th, locale)
                .unwrap_or_default();
            for f in &mut frags {
                f.rect.x += tx as f32;
                f.rect.y += ty as f32;
            }
            frags
        })
        .collect();
    Ok(dedup_overlapping_fragments(all_frags))
}

fn recognize_text_boxes_view_tile(
    view: RgbView<'_>,
    tx: u32,
    ty: u32,
    tw: u32,
    th: u32,
    locale: Locale,
) -> Result<Vec<(TextLineBox, String)>, String> {
    autoreleasepool(|_| {
        let prep = prepare_view_tile_for_vision(view, tx, ty, tw, th, MAX_RECOGNIZE_DIM_PX);
        let results =
            perform_vision_text_observations(prep.width, prep.height, &prep.rgba, locale, true)?;
        let mut boxes: Vec<(TextLineBox, String)> = Vec::with_capacity(results.count());
        for i in 0..results.count() {
            let obs = results.objectAtIndex(i);
            let cands: Option<Retained<NSArray<AnyObject>>> =
                unsafe { msg_send![&*obs, topCandidates: 1_usize] };
            let Some(cands) = cands else {
                continue;
            };
            if cands.is_empty() {
                continue;
            }
            let cand = cands.objectAtIndex(0);
            let confidence: f32 = unsafe { msg_send![&*cand, confidence] };
            if confidence < 0.20 {
                continue;
            }
            let text_ns: Retained<NSString> = unsafe { msg_send![&*cand, string] };
            let text = text_ns.to_string();
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            let bbox: CGRect = unsafe { msg_send![&*obs, boundingBox] };
            let mapped = prep.map_vision_bbox_to_orig(
                bbox.origin.x,
                bbox.origin.y,
                bbox.size.width,
                bbox.size.height,
                tw,
                th,
            );
            boxes.push((mapped, trimmed.to_string()));
        }
        Ok(boxes)
    })
}

pub(super) fn recognize_text_macos_vision(
    width: u32,
    height: u32,
    rgba: &[u8],
    locale: Locale,
) -> Result<String, String> {
    let view = RgbView::Rgba {
        data: rgba,
        width,
        height,
    };
    // 与 `detect_text_lines_macos_vision_view` 保持一致的尺寸策略:
    // 超过阈值的大尺寸 4K/5K 截图直接走并行 2D 重叠瓦片, 避免先整帧降采样跑一遍 Vision
    // 再回退瓦片造成双倍耗时; 小图仍走单次整帧以保留原有精度.
    let mut boxes = if width <= VISION_TILE_TRIGGER_DIM_PX && height <= VISION_TILE_TRIGGER_DIM_PX {
        recognize_text_boxes_view_tile(view, 0, 0, width, height, locale)?
    } else {
        let tiles = compute_vision_tile_rects(width, height);
        let tiled: Vec<(TextLineBox, String)> = tiles
            .into_par_iter()
            .flat_map(|(tx, ty, tw, th)| {
                let mut items = recognize_text_boxes_view_tile(view, tx, ty, tw, th, locale)
                    .unwrap_or_default();
                for (b, _) in &mut items {
                    b.x += tx as f32;
                    b.y += ty as f32;
                }
                items
            })
            .collect();
        dedup_overlapping_text_boxes(tiled)
    };

    if boxes.is_empty() {
        return Ok(String::new());
    }

    // 按阅读顺序聚类: 先按顶部坐标从上到下, 同行按水平 x 从左到右
    boxes.sort_by(|a, b| {
        a.0.mid_y()
            .total_cmp(&b.0.mid_y())
            .then_with(|| a.0.x.total_cmp(&b.0.x))
    });

    struct TextRow {
        items: Vec<(TextLineBox, String)>,
        weighted_mid_y: f32,
        weighted_h: f32,
        total_w: f32,
    }

    let mut rows: Vec<TextRow> = Vec::new();
    for (b, text) in boxes {
        let bh = b.h.max(4.0);
        let bw = b.w.max(1.0);
        let mut matched_idx: Option<(usize, f32)> = None;
        for (idx, row) in rows.iter().enumerate().rev() {
            let r_top = row.weighted_mid_y - row.weighted_h * 0.5;
            let r_bot = row.weighted_mid_y + row.weighted_h * 0.5;
            if b.y > r_bot + row.weighted_h.max(bh) {
                break;
            }
            let min_h = row.weighted_h.min(bh).max(1.0);
            let overlap_y = (r_bot.min(b.bottom()) - r_top.max(b.y)).max(0.0);
            let diff = (row.weighted_mid_y - b.mid_y()).abs();
            if (overlap_y >= min_h * 0.45 || diff <= min_h * 0.5)
                && matched_idx.is_none_or(|(_, d)| diff < d)
            {
                matched_idx = Some((idx, diff));
            }
        }
        if let Some((idx, _)) = matched_idx {
            let row = &mut rows[idx];
            let new_w = row.total_w + bw;
            row.weighted_mid_y = (row.weighted_mid_y * row.total_w + b.mid_y() * bw) / new_w;
            row.weighted_h = (row.weighted_h * row.total_w + bh * bw) / new_w;
            row.total_w = new_w;
            row.items.push((b, text));
        } else {
            rows.push(TextRow {
                items: vec![(b, text)],
                weighted_mid_y: b.mid_y(),
                weighted_h: bh,
                total_w: bw,
            });
        }
    }

    let joined: Vec<String> = rows
        .into_iter()
        .map(|mut row| {
            row.items.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
            let texts: Vec<String> = row.items.into_iter().map(|(_, t)| t).collect();
            join_line_fragments(&texts)
        })
        .filter(|line| !line.is_empty())
        .collect();
    Ok(joined.join("\n"))
}
