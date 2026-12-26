use std::ffi::c_void;

use objc2::rc::Retained;
use objc2::{AnyThread, MainThreadMarker};
use objc2_app_kit::{
    NSApplication, NSBezierPath, NSBitmapFormat, NSBitmapImageRep, NSColor, NSColorSpace,
    NSGradient, NSGraphicsContext, NSImage, NSImageRep, NSLineCapStyle, NSLineJoinStyle,
};
use objc2_core_foundation::CFString;
use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};

use super::{CFDataGetBytePtr, CFDataGetLength, CfGuard};

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGColorSpaceSRGB: *const c_void;
    fn CGColorSpaceCreateWithName(name: *const c_void) -> *const c_void;
    fn CGDataProviderCreateWithData(
        info: *const c_void,
        data: *const c_void,
        size: usize,
        release_data: Option<extern "C" fn(*const c_void, *const c_void, usize)>,
    ) -> *const c_void;
    #[allow(clippy::too_many_arguments)]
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
    ) -> *const objc2_core_graphics::CGImage;
}

#[link(name = "ImageIO", kind = "framework")]
unsafe extern "C" {
    fn CGImageDestinationCreateWithData(
        data: *mut c_void,
        image_type: *const c_void,
        count: usize,
        options: *const c_void,
    ) -> *const c_void;
    fn CGImageDestinationAddImage(
        dest: *const c_void,
        image: *const c_void,
        properties: *const c_void,
    );
    fn CGImageDestinationFinalize(dest: *const c_void) -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDataCreateMutable(allocator: *const c_void, capacity: isize) -> *mut c_void;
}

#[link(name = "Accelerate", kind = "framework")]
unsafe extern "C" {
    fn vImageBoxConvolve_ARGB8888(
        src: *const VImageBuffer,
        dest: *const VImageBuffer,
        temp_buffer: *mut c_void,
        src_offset_to_roi_x: usize,
        src_offset_to_roi_y: usize,
        kernel_height: u32,
        kernel_width: u32,
        background_color: *const u8,
        flags: u32,
    ) -> isize;
    fn vImageScale_ARGB8888(
        src: *const VImageBuffer,
        dest: *const VImageBuffer,
        temp_buffer: *mut c_void,
        flags: u32,
    ) -> isize;
}

#[repr(C)]
struct VImageBuffer {
    data: *mut c_void,
    height: usize,
    width: usize,
    row_bytes: usize,
}

const KV_IMAGE_NO_ERROR: isize = 0;
const KV_IMAGE_EDGE_EXTEND: u32 = 8;
const KV_IMAGE_HIGH_QUALITY_RESAMPLING: u32 = 32;
const KV_IMAGE_GET_TEMP_BUFFER_SIZE: u32 = 128;

/// 生成 Apple macOS 官方规范圆角超椭圆 (Squircle) 渐变 Snap 应用图标 (`NSImage`, 2x Retina 抗锯齿位图表示).
#[must_use]
fn build_snap_app_icon_image(_mtm: MainThreadMarker, size_pt: f64) -> Retained<NSImage> {
    let s = size_pt.max(16.0);
    let px = (s * 2.0).round() as isize;
    let img = NSImage::initWithSize(NSImage::alloc(), NSSize::new(s, s));
    let srgb_name = NSString::from_str("NSCalibratedRGBColorSpace");
    let Some(raw_rep) = (unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            px,
            px,
            8,
            4,
            true,
            false,
            &srgb_name,
            NSBitmapFormat::empty(),
            px * 4,
            32,
        )
    }) else {
        return img;
    };
    // 显式重标 sRGB 色彩空间, 避免旧版 NSDeviceRGBColorSpace 在 Display P3 广色域屏上偏色
    let rep = raw_rep
        .bitmapImageRepByRetaggingWithColorSpace(&NSColorSpace::sRGBColorSpace())
        .unwrap_or(raw_rep);
    rep.setSize(NSSize::new(s, s));

    let Some(ctx) = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep) else {
        return img;
    };
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&ctx));

    // 7.5% 外留白比例匹配 macOS 原生系统应用图标视觉体量
    let pad = s * 0.072;
    let box_sz = s - pad * 2.0;
    let squircle_r = box_sz * 0.2237;
    let rect = NSRect::new(NSPoint::new(pad, pad), NSSize::new(box_sz, box_sz));
    let bg_path =
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect, squircle_r, squircle_r);

    let top_col = NSColor::colorWithSRGBRed_green_blue_alpha(0.18, 0.58, 1.0, 1.0);
    let bot_col = NSColor::colorWithSRGBRed_green_blue_alpha(0.24, 0.26, 0.88, 1.0);
    if let Some(grad) =
        NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &bot_col, &top_col)
    {
        grad.drawInBezierPath_angle(&bg_path, 90.0);
    } else {
        top_col.setFill();
        bg_path.fill();
    }

    // 细腻顶光玻璃内描边
    let rim_inset = (s * 0.01).max(0.6);
    let rim_rect = NSRect::new(
        NSPoint::new(pad + rim_inset, pad + rim_inset),
        NSSize::new(box_sz - rim_inset * 2.0, box_sz - rim_inset * 2.0),
    );
    let rim_path = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
        rim_rect,
        (squircle_r - rim_inset).max(1.0),
        (squircle_r - rim_inset).max(1.0),
    );
    rim_path.setLineWidth((s * 0.014).max(0.75));
    NSColor::whiteColor()
        .colorWithAlphaComponent(0.30)
        .setStroke();
    rim_path.stroke();

    // 居中取景框四角 L 形描边
    let cx = s * 0.5;
    let cy = s * 0.5;
    let b = box_sz * 0.275;
    let arm = box_sz * 0.132;
    let brk = NSBezierPath::bezierPath();
    brk.moveToPoint(NSPoint::new(cx - b, cy + b - arm));
    brk.lineToPoint(NSPoint::new(cx - b, cy + b));
    brk.lineToPoint(NSPoint::new(cx - b + arm, cy + b));
    brk.moveToPoint(NSPoint::new(cx + b - arm, cy + b));
    brk.lineToPoint(NSPoint::new(cx + b, cy + b));
    brk.lineToPoint(NSPoint::new(cx + b, cy + b - arm));
    brk.moveToPoint(NSPoint::new(cx - b, cy - b + arm));
    brk.lineToPoint(NSPoint::new(cx - b, cy - b));
    brk.lineToPoint(NSPoint::new(cx - b + arm, cy - b));
    brk.moveToPoint(NSPoint::new(cx + b - arm, cy - b));
    brk.lineToPoint(NSPoint::new(cx + b, cy - b));
    brk.lineToPoint(NSPoint::new(cx + b, cy - b + arm));
    brk.setLineWidth((s * 0.068).max(1.8));
    brk.setLineCapStyle(NSLineCapStyle::Round);
    brk.setLineJoinStyle(NSLineJoinStyle::Round);
    NSColor::whiteColor()
        .colorWithAlphaComponent(0.96)
        .setStroke();
    brk.stroke();

    // 中央高精度光学准星环与发光核点
    let rr = box_sz * 0.118;
    let ring = NSBezierPath::bezierPathWithOvalInRect(NSRect::new(
        NSPoint::new(cx - rr, cy - rr),
        NSSize::new(rr * 2.0, rr * 2.0),
    ));
    ring.setLineWidth((s * 0.044).max(1.2));
    NSColor::colorWithSRGBRed_green_blue_alpha(0.68, 0.93, 1.0, 0.96).setStroke();
    ring.stroke();

    let cr = box_sz * 0.048;
    let core = NSBezierPath::bezierPathWithOvalInRect(NSRect::new(
        NSPoint::new(cx - cr, cy - cr),
        NSSize::new(cr * 2.0, cr * 2.0),
    ));
    NSColor::whiteColor().setFill();
    core.fill();

    NSGraphicsContext::restoreGraphicsState_class();
    let rep_super: &NSImageRep = &rep;
    img.addRepresentation(rep_super);
    img
}

// 复用匿名 `mmap`/`munmap` 线程局部缓冲, 既消除 120Hz 每帧 `malloc`/`memset` 抖动, 又绕过 macOS `xzone` `Malloc Large` 滞留.
thread_local! {
    static BLUR_SCRATCH: std::cell::RefCell<crate::render::metal::MmapU8Buffer> =
        std::cell::RefCell::new(crate::render::metal::MmapU8Buffer::default());
    static BLUR_TEMP: std::cell::RefCell<crate::render::metal::MmapU8Buffer> =
        std::cell::RefCell::new(crate::render::metal::MmapU8Buffer::default());
}

/// 释放当前线程复用的 `vImage` 毛玻璃匿名 `mmap` 暂存区 (会话结束调用, 立即 `munmap` 归还内核).
pub fn clear_blur_scratch() {
    BLUR_SCRATCH.with(|cell| {
        *cell.borrow_mut() = crate::render::metal::MmapU8Buffer::default();
    });
    BLUR_TEMP.with(|cell| {
        *cell.borrow_mut() = crate::render::metal::MmapU8Buffer::default();
    });
}

/// Apple `Accelerate/vImage` 3 遍硬件多线程 Box Blur (`vImageBoxConvolve_ARGB8888`, NEON+AMX 加速),
/// 使用独立暂存缓冲确保 `src`/`dest` 零别名与 `kvImageEdgeExtend` 边界延续.
#[must_use]
pub fn box_blur_rgba_in_place(rgba: &mut [u8], width: u32, height: u32, radius: u32) -> bool {
    if width == 0 || height == 0 {
        return false;
    }
    let Some(row_bytes) = (width as usize).checked_mul(4) else {
        return false;
    };
    let Some(expected) = row_bytes.checked_mul(height as usize) else {
        return false;
    };
    if rgba.len() != expected {
        return false;
    }
    if radius == 0 || width < 2 || height < 2 {
        return true;
    }
    let kernel = radius
        .saturating_mul(2)
        .saturating_add(1)
        .min((u32::MAX / 2) | 1)
        | 1;

    BLUR_SCRATCH.with(|scratch_cell| {
        BLUR_TEMP.with(|temp_cell| {
            let mut scratch = scratch_cell.borrow_mut();
            if scratch.try_ensure_len(expected).is_err() {
                return false;
            }
            let buf_a = VImageBuffer {
                data: rgba.as_mut_ptr().cast::<c_void>(),
                height: height as usize,
                width: width as usize,
                row_bytes,
            };
            let buf_b = VImageBuffer {
                data: scratch.as_mut_ptr().cast::<c_void>(),
                height: height as usize,
                width: width as usize,
                row_bytes,
            };

            // SAFETY: `buf_a` / `buf_b` 指向互不重叠的 `expected` 字节有效缓冲, `kvImageGetTempBufferSize` 仅查询所需暂存大小不修改像素.
            let temp_size = unsafe {
                vImageBoxConvolve_ARGB8888(
                    &raw const buf_a,
                    &raw const buf_b,
                    std::ptr::null_mut(),
                    0,
                    0,
                    kernel,
                    kernel,
                    std::ptr::null(),
                    KV_IMAGE_EDGE_EXTEND | KV_IMAGE_GET_TEMP_BUFFER_SIZE,
                )
            };
            if temp_size < 0 {
                return false;
            }
            let need_temp = usize::try_from(temp_size).unwrap_or(0);
            let mut temp = temp_cell.borrow_mut();
            let temp_ptr = if need_temp == 0 {
                std::ptr::null_mut()
            } else {
                if temp.try_ensure_len(need_temp).is_err() {
                    return false;
                }
                temp.as_mut_ptr().cast::<c_void>()
            };

            // 3 遍独立盒式卷积 (a -> b -> a -> b, 再回拷至 a), 零源/目别名且高度逼近高斯模糊
            // SAFETY: `buf_a` / `buf_b` 均具备完整 `height * row_bytes` 读写空间, `temp_ptr` 满足 `vImage` 报告的暂存字节需求.
            let err1 = unsafe {
                vImageBoxConvolve_ARGB8888(
                    &raw const buf_a,
                    &raw const buf_b,
                    temp_ptr,
                    0,
                    0,
                    kernel,
                    kernel,
                    std::ptr::null(),
                    KV_IMAGE_EDGE_EXTEND,
                )
            };
            // SAFETY: 同上, 第二遍 `buf_b -> buf_a`.
            let err2 = if err1 == KV_IMAGE_NO_ERROR {
                unsafe {
                    vImageBoxConvolve_ARGB8888(
                        &raw const buf_b,
                        &raw const buf_a,
                        temp_ptr,
                        0,
                        0,
                        kernel,
                        kernel,
                        std::ptr::null(),
                        KV_IMAGE_EDGE_EXTEND,
                    )
                }
            } else {
                err1
            };
            // SAFETY: 同上, 第三遍 `buf_a -> buf_b`.
            let err3 = if err2 == KV_IMAGE_NO_ERROR {
                unsafe {
                    vImageBoxConvolve_ARGB8888(
                        &raw const buf_a,
                        &raw const buf_b,
                        temp_ptr,
                        0,
                        0,
                        kernel,
                        kernel,
                        std::ptr::null(),
                        KV_IMAGE_EDGE_EXTEND,
                    )
                }
            } else {
                err2
            };
            if err3 != KV_IMAGE_NO_ERROR {
                return false;
            }
            rgba.copy_from_slice(&scratch[..expected]);
            true
        })
    })
}

/// Apple `Accelerate/vImage` 高质量 Lanczos 硬件加速缩放 (`vImageScale_ARGB8888` + `kvImageHighQualityResampling`),
/// 含透明像素时自动执行预乘/逆预乘 Alpha 保护以消除边缘暗边, 不透明图像零额外遍历.
#[must_use]
pub fn downscale_rgba_accelerated(
    rgba: &[u8],
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
) -> Option<Vec<u8>> {
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return None;
    }
    let src_row_bytes = (src_w as usize).checked_mul(4)?;
    let src_expected = src_row_bytes.checked_mul(src_h as usize)?;
    if rgba.len() != src_expected {
        return None;
    }
    let dst_row_bytes = (dst_w as usize).checked_mul(4)?;
    let dst_expected = dst_row_bytes.checked_mul(dst_h as usize)?;

    let has_alpha = rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 255);
    let premul_owned: Option<Vec<u8>> = if has_alpha {
        let mut buf = rgba.to_vec();
        for px in buf.as_chunks_mut::<4>().0 {
            let a = u16::from(px[3]);
            if a == 0 {
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
            } else if a < 255 {
                px[0] = ((u16::from(px[0]) * a + 127) / 255) as u8;
                px[1] = ((u16::from(px[1]) * a + 127) / 255) as u8;
                px[2] = ((u16::from(px[2]) * a + 127) / 255) as u8;
            }
        }
        Some(buf)
    } else {
        None
    };

    let src_slice: &[u8] = premul_owned.as_deref().unwrap_or(rgba);
    let mut dst = vec![0_u8; dst_expected];

    let src_buf = VImageBuffer {
        data: src_slice.as_ptr().cast::<c_void>().cast_mut(),
        height: src_h as usize,
        width: src_w as usize,
        row_bytes: src_row_bytes,
    };
    let dst_buf = VImageBuffer {
        data: dst.as_mut_ptr().cast::<c_void>(),
        height: dst_h as usize,
        width: dst_w as usize,
        row_bytes: dst_row_bytes,
    };

    // SAFETY: `vImageScale_ARGB8888` 仅只读访问 `src_buf.data`, 写入独立 `dst_buf.data`.
    let temp_size = unsafe {
        vImageScale_ARGB8888(
            &raw const src_buf,
            &raw const dst_buf,
            std::ptr::null_mut(),
            KV_IMAGE_HIGH_QUALITY_RESAMPLING | KV_IMAGE_GET_TEMP_BUFFER_SIZE,
        )
    };
    if temp_size < 0 {
        return None;
    }
    let mut temp = vec![0_u8; usize::try_from(temp_size).unwrap_or(0)];
    let temp_ptr = if temp.is_empty() {
        std::ptr::null_mut()
    } else {
        temp.as_mut_ptr().cast::<c_void>()
    };

    // SAFETY: `src_buf` / `dst_buf` / `temp_ptr` 均有效且尺寸已校验.
    let err = unsafe {
        vImageScale_ARGB8888(
            &raw const src_buf,
            &raw const dst_buf,
            temp_ptr,
            KV_IMAGE_HIGH_QUALITY_RESAMPLING,
        )
    };
    if err != KV_IMAGE_NO_ERROR {
        return None;
    }

    if has_alpha {
        for px in dst.as_chunks_mut::<4>().0 {
            let a = u16::from(px[3]);
            if a == 0 {
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
            } else if a < 255 {
                px[0] = ((u16::from(px[0]) * 255 + a / 2) / a).min(255) as u8;
                px[1] = ((u16::from(px[1]) * 255 + a / 2) / a).min(255) as u8;
                px[2] = ((u16::from(px[2]) * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
    Some(dst)
}

/// Apple `ImageIO` (`CGImageDestination`) 原生硬件 SIMD 快速 PNG 编码 (4K 实测 ~73ms, 零拷贝借用输入 RGBA8 缓冲):
/// 纯不透明图自动采用 `kCGImageAlphaNoneSkipLast` 输出紧凑 24-bit RGB PNG, 含透明图采用 `kCGImageAlphaLast` 完整保留 Straight RGBA8.
pub fn encode_fast_png_macos(width: u32, height: u32, rgba: &[u8]) -> Result<Vec<u8>, String> {
    const K_CG_IMAGE_ALPHA_LAST: u32 = 3;
    const K_CG_IMAGE_ALPHA_NONE_SKIP_LAST: u32 = 5;

    if width == 0 || height == 0 {
        return Err("image dimensions must be non-zero".to_string());
    }
    let row_bytes = (width as usize)
        .checked_mul(4)
        .ok_or_else(|| "PNG rowBytes overflow".to_string())?;
    let expected = row_bytes
        .checked_mul(height as usize)
        .ok_or_else(|| "PNG byte size overflow".to_string())?;
    if rgba.len() != expected {
        return Err(format!(
            "RGBA length mismatch: expected {expected}, got {}",
            rgba.len()
        ));
    }

    let has_alpha = rgba.as_chunks::<4>().0.iter().any(|px| px[3] < 255);
    let bitmap_info = if has_alpha {
        K_CG_IMAGE_ALPHA_LAST
    } else {
        K_CG_IMAGE_ALPHA_NONE_SKIP_LAST
    };

    // SAFETY: `rgba` 借用缓冲在整个 `CGImageDestinationFinalize` 期间保持只读存活,
    // 全部 CoreFoundation/CoreGraphics/ImageIO 句柄按创建逆序由 `CfGuard` 确定性释放.
    let cs = unsafe { CGColorSpaceCreateWithName(kCGColorSpaceSRGB) };
    if cs.is_null() {
        return Err("failed to create CGColorSpace".to_string());
    }
    let _cs_guard = CfGuard(cs);

    let out_data = unsafe { CFDataCreateMutable(std::ptr::null(), 0) };
    if out_data.is_null() {
        return Err("CFDataCreateMutable returned null".to_string());
    }
    let _out_guard = CfGuard(out_data.cast_const());

    let provider = unsafe {
        CGDataProviderCreateWithData(
            std::ptr::null(),
            rgba.as_ptr().cast::<c_void>(),
            rgba.len(),
            None,
        )
    };
    if provider.is_null() {
        return Err("CGDataProviderCreateWithData returned null".to_string());
    }
    let _provider_guard = CfGuard(provider);

    let img = unsafe {
        CGImageCreate(
            width as usize,
            height as usize,
            8,
            32,
            row_bytes,
            cs,
            bitmap_info,
            provider,
            std::ptr::null(),
            false,
            0,
        )
        .cast::<c_void>()
    };
    if img.is_null() {
        return Err("CGImageCreate returned null".to_string());
    }
    let _img_guard = CfGuard(img);

    let png_uti = CFString::from_str("public.png");
    let dest = unsafe {
        CGImageDestinationCreateWithData(
            out_data,
            png_uti.as_ref() as *const CFString as *const c_void,
            1,
            std::ptr::null(),
        )
    };
    if dest.is_null() {
        return Err("CGImageDestinationCreateWithData returned null".to_string());
    }
    let _dest_guard = CfGuard(dest);

    unsafe {
        CGImageDestinationAddImage(dest, img, std::ptr::null());
        if !CGImageDestinationFinalize(dest) {
            return Err("CGImageDestinationFinalize failed".to_string());
        }
        let ptr = CFDataGetBytePtr(out_data.cast_const());
        let len = CFDataGetLength(out_data.cast_const());
        let len_usize = usize::try_from(len).unwrap_or(0);
        if ptr.is_null() || len_usize < 8 {
            return Err("ImageIO PNG output empty".to_string());
        }
        Ok(std::slice::from_raw_parts(ptr, len_usize).to_vec())
    }
}

/// 将 Snap 专属 Apple Squircle 矢量应用图标挂载到运行期 Dock / Command+Tab 切换器, 替代默认绿色 `exec` 图标.
pub fn install_macos_app_icon(mtm: MainThreadMarker) {
    let icon: Retained<NSImage> = build_snap_app_icon_image(mtm, 512.0);
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: 主线程挂载应用运行时图标 (`NSApplication.setApplicationIconImage:`).
    unsafe {
        app.setApplicationIconImage(Some(&icon));
    }
}
