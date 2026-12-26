use super::accessibility::{sanitize_ax_element_rect, should_replace_ax_candidate};
use super::capture::{
    convert_row_to_argb, convert_row_to_rgba, convert_row_to_straight_rgba,
    is_ignored_macos_bundle_id, list_display_summaries_macos, trim_fully_transparent_margins,
};
use super::clipboard::{MAX_CLIPBOARD_TEMP_FILES, prune_clipboard_temp_dir};
use super::imaging::{box_blur_rgba_in_place, downscale_rgba_accelerated, encode_fast_png_macos};
use super::tcc::{
    ProcBsdInfo, macos_window_corner_radius_pt, pid_executable_path, pid_parent_and_pgid,
};
use crate::coords::{LogicalPt, LogicalRect};

#[test]
fn prune_clipboard_temp_dir_keeps_only_recent_files() {
    let dir = std::env::temp_dir().join(format!("snap-clip-prune-{}", crate::overlay::short_id()));
    std::fs::create_dir_all(&dir).expect("create test dir");
    for i in 0..16_u32 {
        let p = dir.join(format!("snap-test-{i:02}.png"));
        std::fs::write(&p, [0x89, b'P', b'N', b'G']).expect("write stub png");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    prune_clipboard_temp_dir(&dir, MAX_CLIPBOARD_TEMP_FILES);
    let remaining: Vec<_> = std::fs::read_dir(&dir)
        .expect("read test dir")
        .filter_map(Result::ok)
        .collect();
    assert_eq!(remaining.len(), MAX_CLIPBOARD_TEMP_FILES);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn proc_bsd_info_matches_macos_kernel_abi_size() {
    assert_eq!(std::mem::size_of::<ProcBsdInfo>(), 136);
    let pid = unsafe { libc::getpid() };
    assert!(pid_executable_path(pid).is_some());
    assert!(pid_parent_and_pgid(pid).is_some());
}

#[test]
fn bgra_row_converters_pack_argb_and_rgba_accurately() {
    // Little-endian BGRA pixels: (R=0x11, G=0x22, B=0x33, A=0x80) and (R=0xAA, G=0xBB, B=0xCC, A=0x00)
    let bgra = [0x33, 0x22, 0x11, 0x80, 0xCC, 0xBB, 0xAA, 0x00];
    let mut argb = [0_u32; 2];
    convert_row_to_argb(&bgra, &mut argb, true);
    assert_eq!(argb, [0xFF11_2233, 0xFFAA_BBCC]);

    let mut rgba = [0_u8; 8];
    convert_row_to_rgba(&bgra, &mut rgba, true);
    assert_eq!(rgba, [0x11, 0x22, 0x33, 0xFF, 0xAA, 0xBB, 0xCC, 0xFF]);
}

#[test]
fn straight_rgba_unpremultiplies_alpha_and_preserves_opaque_and_transparent() {
    // BGRA premultiplied pixels:
    // 1) a=0 (fully transparent -> [0,0,0,0])
    // 2) a=128 (~50% alpha, premultiplied R=64, G=32, B=16 -> unpremultiplied ~128, 64, 32)
    // 3) a=255 (opaque fast-path -> exact R=0xAB, G=0xCD, B=0xEF, A=255)
    let src = [
        0x99, 0x88, 0x77, 0x00, // transparent
        16, 32, 64, 128, // semi-transparent premultiplied
        0xEF, 0xCD, 0xAB, 0xFF, // opaque
    ];
    let mut dst = [0_u8; 12];
    convert_row_to_straight_rgba(&src, &mut dst, true, true, true);
    assert_eq!(&dst[0..4], &[0, 0, 0, 0]);
    assert_eq!(dst[7], 128);
    assert!((i32::from(dst[4]) - 128).abs() <= 1);
    assert!((i32::from(dst[5]) - 64).abs() <= 1);
    assert!((i32::from(dst[6]) - 32).abs() <= 1);
    assert_eq!(&dst[8..12], &[0xAB, 0xCD, 0xEF, 0xFF]);
}

#[test]
fn ignored_macos_bundle_ids_catch_localized_system_helpers_and_keep_user_apps() {
    assert!(is_ignored_macos_bundle_id("com.apple.dock"));
    assert!(is_ignored_macos_bundle_id("com.apple.notificationcenterui"));
    assert!(is_ignored_macos_bundle_id("com.apple.controlcenter"));
    assert!(is_ignored_macos_bundle_id("com.apple.universalcontrol"));
    assert!(is_ignored_macos_bundle_id(
        "com.apple.TextInputUI.xpc.CursorUIViewService"
    ));
    assert!(is_ignored_macos_bundle_id("com.apple.inputmethod.SCIM"));
    assert!(!is_ignored_macos_bundle_id("com.apple.finder"));
    assert!(!is_ignored_macos_bundle_id("com.google.Chrome"));
    assert!(!is_ignored_macos_bundle_id("com.tencent.xinWeChat"));
}

#[test]
fn sanitize_ax_element_rect_clips_and_rejects_cross_window_overflow() {
    let win = LogicalRect {
        x: 802.0,
        y: 440.0,
        w: 460.0,
        h: 520.0,
    };
    let pt = LogicalPt { x: 871.0, y: 492.0 };
    // Cross-window AX hit (reproduced on Setapp multi-window): owner AXWindow differs -> rejected
    let other_win = LogicalRect {
        x: 0.0,
        y: 54.0,
        w: 2064.0,
        h: 1293.0,
    };
    let cross_el = LogicalRect {
        x: 608.0,
        y: 260.5,
        w: 328.0,
        h: 249.0,
    };
    assert_eq!(
        sanitize_ax_element_rect(cross_el, pt, win, Some(other_win)),
        None
    );
    // Same element even without AXWindow attr has <25% overlap with `win` -> rejected
    assert_eq!(sanitize_ax_element_rect(cross_el, pt, win, None), None);

    // Element not containing cursor point -> rejected
    let miss_el = LogicalRect {
        x: 900.0,
        y: 600.0,
        w: 100.0,
        h: 40.0,
    };
    assert_eq!(sanitize_ax_element_rect(miss_el, pt, win, Some(win)), None);

    // Slightly overflowing scrollable child inside the same window -> cleanly clipped to `win`
    let overflow_el = LogicalRect {
        x: 810.0,
        y: 480.0,
        w: 440.0,
        h: 600.0,
    };
    let clipped = sanitize_ax_element_rect(overflow_el, pt, win, Some(win))
        .expect("valid same-window child clipped to window bounds");
    assert_eq!(
        clipped,
        LogicalRect {
            x: 810.0,
            y: 480.0,
            w: 440.0,
            h: 480.0,
        }
    );
}

#[test]
fn should_replace_ax_candidate_prefers_tighter_controls_and_non_container_roles() {
    let win = LogicalRect {
        x: 0.0,
        y: 0.0,
        w: 1000.0,
        h: 700.0,
    };
    let pane = LogicalRect {
        x: 20.0,
        y: 40.0,
        w: 400.0,
        h: 500.0,
    };
    let btn = LogicalRect {
        x: 60.0,
        y: 80.0,
        w: 120.0,
        h: 36.0,
    };
    let btn_wrap = LogicalRect {
        x: 59.0,
        y: 79.0,
        w: 122.0,
        h: 38.0,
    };
    // 显著更小的子元素应替换外层容器
    assert!(should_replace_ax_candidate((win, true), (pane, true)));
    assert!(should_replace_ax_candidate((pane, true), (btn, false)));
    // 面积相近 (<5%) 时, 具体非容器角色替换粗粒度容器
    assert!(should_replace_ax_candidate((btn_wrap, true), (btn, false)));
    assert!(!should_replace_ax_candidate((btn, false), (btn_wrap, true)));
    // 不允许被更大的容器覆盖
    assert!(!should_replace_ax_candidate((btn, false), (pane, true)));
}

#[test]
fn trim_fully_transparent_margins_strips_blank_edges_and_keeps_rounded_corners() {
    let (w, h) = (20_u32, 16_u32);
    let mut rgba = vec![0_u8; (w * h * 4) as usize];
    // 在左下区域放置 14x12 的实心圆角矩形 (顶部 4 行与右侧 6 列全透明, 模拟异常留白)
    let x_end = 14_u32;
    let y_start = 4_u32;
    for y in y_start..h {
        for x in 0..x_end {
            let is_corner = (y == y_start && x == 0) || (y == y_start && x == x_end - 1);
            if is_corner {
                continue;
            }
            let idx = ((y * w + x) * 4) as usize;
            rgba[idx..idx + 4].copy_from_slice(&[45, 45, 46, 255]);
        }
    }
    let (tw, th, trimmed) = trim_fully_transparent_margins(w, h, rgba).expect("trimmed image");
    assert_eq!((tw, th), (14, 12));
    // 顶部圆角透明角标像素仍应保留
    assert_eq!(trimmed[3], 0);
    // 顶边中段不透明
    assert_eq!(trimmed[(7 * 4) + 3], 255);
}

#[test]
fn list_display_summaries_macos_returns_valid_ascii_display_metadata() {
    let displays = list_display_summaries_macos().expect("active macOS display list");
    assert!(!displays.is_empty());
    assert!(displays.iter().any(|d| d.is_primary));
    for d in &displays {
        assert!(
            d.name.is_ascii() && d.name.starts_with("Display #"),
            "expected English ASCII display label, got {}",
            d.name
        );
        assert!(d.width_logical > 0 && d.height_logical > 0);
        assert!(d.scale_factor >= 1.0);
    }
}

#[test]
fn macos_window_corner_radius_matches_os_generation() {
    let r = macos_window_corner_radius_pt();
    assert!(r == 10.0 || r == 19.0);
}

#[test]
fn vimage_box_blur_matches_cpu_reference_and_rejects_invalid_buffers() {
    assert!(!box_blur_rgba_in_place(&mut [], 0, 10, 3));
    assert!(!box_blur_rgba_in_place(&mut [0_u8; 12], 2, 2, 3));

    let (w, h, r) = (48_u32, 36_u32, 3_u32);
    let mut src = vec![0_u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            let bright = (12..36).contains(&x) && (8..28).contains(&y);
            src[idx] = if bright { 220 } else { 20 };
            src[idx + 1] = if bright { 160 } else { 40 };
            src[idx + 2] = if bright { 90 } else { 200 };
            src[idx + 3] = 255;
        }
    }

    let mut vimg_out = src.clone();
    assert!(box_blur_rgba_in_place(&mut vimg_out, w, h, r));

    // 3-pass separable CPU box blur reference with edge-extend
    let mut cpu = src;
    let mut tmp = vec![0_u8; cpu.len()];
    let ri = r as i32;
    let wi = w as i32;
    let hi = h as i32;
    let denom = (2 * ri + 1) as u32;
    for _ in 0..3 {
        for y in 0..hi {
            for x in 0..wi {
                let mut sum = [0_u32; 4];
                for dx in -ri..=ri {
                    let sx = (x + dx).clamp(0, wi - 1) as usize;
                    let i = ((y as usize) * (w as usize) + sx) * 4;
                    for c in 0..4 {
                        sum[c] += u32::from(cpu[i + c]);
                    }
                }
                let dst = ((y as usize) * (w as usize) + (x as usize)) * 4;
                for c in 0..4 {
                    tmp[dst + c] = ((sum[c] + denom / 2) / denom) as u8;
                }
            }
        }
        for y in 0..hi {
            for x in 0..wi {
                let mut sum = [0_u32; 4];
                for dy in -ri..=ri {
                    let sy = (y + dy).clamp(0, hi - 1) as usize;
                    let i = (sy * (w as usize) + (x as usize)) * 4;
                    for c in 0..4 {
                        sum[c] += u32::from(tmp[i + c]);
                    }
                }
                let dst = ((y as usize) * (w as usize) + (x as usize)) * 4;
                for c in 0..4 {
                    cpu[dst + c] = ((sum[c] + denom / 2) / denom) as u8;
                }
            }
        }
    }

    let max_diff = vimg_out
        .iter()
        .zip(cpu.iter())
        .map(|(&a, &b)| a.abs_diff(b))
        .max()
        .unwrap_or(0);
    assert!(
        max_diff <= 2,
        "vImage 3-pass box blur drifted from CPU reference by {max_diff}"
    );
}

#[test]
fn vimage_downscale_handles_opaque_transparent_and_odd_dimensions() {
    assert!(downscale_rgba_accelerated(&[], 0, 10, 5, 5).is_none());
    assert!(downscale_rgba_accelerated(&[0_u8; 8], 4, 4, 2, 2).is_none());

    // 1) Transparent cutout: corners remain [0, 0, 0, 0], center stays bright opaque
    let (w, h) = (121_u32, 83_u32);
    let mut rgba = vec![0_u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            if (24..96).contains(&x) && (16..66).contains(&y) {
                rgba[idx] = 240;
                rgba[idx + 1] = 244;
                rgba[idx + 2] = 250;
                rgba[idx + 3] = 255;
            }
        }
    }
    let scaled = downscale_rgba_accelerated(&rgba, w, h, 61, 42).expect("vImage scale odd");
    assert_eq!(scaled.len(), 61 * 42 * 4);
    assert_eq!(&scaled[0..4], &[0, 0, 0, 0]);
    let mid = ((21 * 61 + 30) * 4) as usize;
    assert_eq!(scaled[mid + 3], 255);
    assert!(scaled[mid] >= 235);

    // 2) Opaque fast path (skips premul/unpremul)
    let opaque = vec![180_u8; 64 * 48 * 4]
        .into_iter()
        .enumerate()
        .map(|(i, v)| if i % 4 == 3 { 255 } else { v })
        .collect::<Vec<_>>();
    let out_opaque = downscale_rgba_accelerated(&opaque, 64, 48, 32, 24).expect("opaque scale");
    assert_eq!(out_opaque.len(), 32 * 24 * 4);
    assert_eq!(&out_opaque[0..4], &[180, 180, 180, 255]);
}

#[test]
fn imageio_fast_png_roundtrips_opaque_and_transparent_rgba_bit_exact() {
    let (w, h) = (32_u32, 24_u32);
    // 1) Opaque image (24-bit RGB PNG fast path)
    let mut opaque = vec![0_u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let i = ((y * w + x) * 4) as usize;
            opaque[i] = (x * 7) as u8;
            opaque[i + 1] = (y * 9) as u8;
            opaque[i + 2] = ((x + y) * 3) as u8;
            opaque[i + 3] = 255;
        }
    }
    let png_opaque = encode_fast_png_macos(w, h, &opaque).expect("ImageIO opaque PNG");
    assert!(png_opaque.starts_with(b"\x89PNG\r\n\x1a\n"));
    let dec_opaque = image::load_from_memory(&png_opaque)
        .expect("decode opaque PNG")
        .to_rgba8();
    assert_eq!((dec_opaque.width(), dec_opaque.height()), (w, h));
    assert_eq!(dec_opaque.as_raw().as_slice(), opaque.as_slice());

    // 2) Semi-transparent + fully transparent image (32-bit Straight RGBA PNG)
    let mut alpha_img = opaque;
    for (idx, px) in alpha_img.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        match idx % 4 {
            0 => {
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
                px[3] = 0;
            }
            1 => {
                px[0] = 200;
                px[1] = 100;
                px[2] = 50;
                px[3] = 128;
            }
            2 => {
                px[0] = 40;
                px[1] = 180;
                px[2] = 240;
                px[3] = 64;
            }
            _ => {
                px[3] = 255;
            }
        }
    }
    let png_alpha = encode_fast_png_macos(w, h, &alpha_img).expect("ImageIO alpha PNG");
    let dec_alpha = image::load_from_memory(&png_alpha)
        .expect("decode alpha PNG")
        .to_rgba8();
    assert_eq!((dec_alpha.width(), dec_alpha.height()), (w, h));
    assert_eq!(dec_alpha.as_raw().as_slice(), alpha_img.as_slice());
}
