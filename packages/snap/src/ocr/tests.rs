use super::*;
#[cfg(target_os = "macos")]
use crate::text::TextEngine;

#[test]
#[cfg(target_os = "macos")]
fn local_ocr_recognizes_rendered_english_text_offline() {
    TextEngine::preload_for_locale(Locale::En);
    let (w, h) = (640_u32, 160_u32);
    let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
    pm.fill(tiny_skia::Color::WHITE);
    TextEngine::global().draw(
        &mut pm.as_mut(),
        "HELLO SNAP 2026",
        48.0,
        52.0,
        44.0,
        [18, 18, 22, 255],
        false,
    );
    let txt = recognize_text_local(w, h, pm.data(), Locale::En).expect("vision ocr ok");
    let upper = txt.to_ascii_uppercase();
    assert!(
        upper.contains("HELLO") && upper.contains("2026"),
        "unexpected Vision OCR output: {txt:?}"
    );
}

#[test]
#[cfg(target_os = "macos")]
fn detect_text_lines_finds_rendered_text_boxes() {
    TextEngine::preload_for_locale(Locale::En);
    let (w, h) = (720_u32, 220_u32);
    let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
    pm.fill(tiny_skia::Color::WHITE);
    TextEngine::global().draw(
        &mut pm.as_mut(),
        "FIRST LINE SNAP",
        48.0,
        40.0,
        34.0,
        [18, 18, 22, 255],
        false,
    );
    TextEngine::global().draw(
        &mut pm.as_mut(),
        "SECOND LINE MARKER",
        48.0,
        128.0,
        34.0,
        [18, 18, 22, 255],
        false,
    );
    let lines = detect_text_lines_local(w, h, pm.data(), Locale::En);
    assert!(
        lines.len() >= 2,
        "expected >= 2 detected lines, got {lines:?}"
    );
    assert!(
        lines[0].mid_y() < lines[1].mid_y(),
        "expected top-to-bottom ordering: {lines:?}"
    );
}

#[test]
#[cfg(target_os = "macos")]
fn detect_text_lines_finds_dark_mode_cjk_and_english_lines() {
    TextEngine::preload_for_locale(Locale::ZhCn);
    let (w, h) = (920_u32, 240_u32);
    let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
    pm.fill(tiny_skia::Color::from_rgba8(26, 28, 33, 255));
    TextEngine::global().draw(
        &mut pm.as_mut(),
        "智能文字行吸附功能：支持中英文混排",
        44.0,
        40.0,
        32.0,
        [232, 236, 245, 255],
        false,
    );
    TextEngine::global().draw(
        &mut pm.as_mut(),
        "cargo test -p snap --release",
        44.0,
        134.0,
        32.0,
        [140, 210, 250, 255],
        false,
    );
    let lines = detect_text_lines_local(w, h, pm.data(), Locale::ZhCn);
    assert!(
        lines.len() >= 2,
        "expected >= 2 dark-mode CJK+EN lines, got {lines:?}"
    );
    assert!(
        lines[0].mid_y() < lines[1].mid_y(),
        "expected top-to-bottom ordering: {lines:?}"
    );
}

#[test]
#[cfg(target_os = "macos")]
fn detect_text_lines_normalizes_height_across_mixed_same_size_terminal_lines() {
    TextEngine::preload_for_locale(Locale::ZhCn);
    let (w, h) = (1160_u32, 340_u32);
    let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
    pm.fill(tiny_skia::Color::from_rgba8(22, 24, 30, 255));

    let rows = [
        ("run = core + sum", [230, 235, 245, 255], false),
        (
            "自动融合成完整行，同时保留侧边栏与正文间距。",
            [235, 238, 246, 255],
            false,
        ),
        (
            "packages/snap/src/plugin/marker.rs",
            [110, 200, 255, 255],
            true,
        ),
        (
            "fn merge_same_line_boxes(lines: Vec<TextLineBox>)",
            [180, 230, 175, 255],
            false,
        ),
        (
            "白边距起笔或后台探测刚完成，一旦划入文字区立即切换",
            [235, 238, 246, 255],
            false,
        ),
    ];

    let mut underline_paint = tiny_skia::Paint::default();
    underline_paint.set_color(tiny_skia::Color::from_rgba8(110, 200, 255, 255));
    for (idx, (text, color, underline)) in rows.iter().enumerate() {
        let y = 26.0 + (idx as f32) * 58.0;
        TextEngine::global().draw(&mut pm.as_mut(), text, 40.0, y, 30.0, *color, true);
        if *underline {
            let (tw, _) = TextEngine::global().measure(text, 30.0, true);
            if let Some(rect) = tiny_skia::Rect::from_xywh(40.0, y + 32.0, tw, 2.0) {
                pm.fill_rect(
                    rect,
                    &underline_paint,
                    tiny_skia::Transform::identity(),
                    None,
                );
            }
        }
    }

    let lines = detect_text_lines_local(w, h, pm.data(), Locale::ZhCn);
    assert_eq!(
        lines.len(),
        5,
        "expected all 5 terminal lines without mid-word split: {lines:?}"
    );
    let min_h = lines.iter().map(|l| l.h).fold(f32::INFINITY, f32::min);
    let max_h = lines.iter().map(|l| l.h).fold(0.0_f32, f32::max);
    assert!(
        max_h - min_h <= 0.5,
        "expected consistent normalized heights across same-size lines, got min={min_h}, max={max_h}, lines={lines:?}"
    );
    // Underlined colored path line should cover full path width, not clip mid-word
    assert!(
        lines[2].w > 320.0,
        "expected full underlined path width, got {:?}",
        lines[2]
    );
    // Adjacent lines must not vertically overlap, and every line box must cover rendered glyph tops/bottoms
    for pair in lines.windows(2) {
        assert!(
            pair[0].bottom() < pair[1].y,
            "adjacent lines should not overlap: {:?} vs {:?}",
            pair[0],
            pair[1]
        );
    }
    let pm_data = pm.data();
    for (idx, line) in lines.iter().enumerate() {
        if rows[idx].2 {
            // Skip synthetic underline bar drawn 4px below baseline on Line 2
            continue;
        }
        let y_center = 26.0 + (idx as f32) * 58.0 + 16.0;
        let sy0 = (y_center - 24.0).max(0.0) as usize;
        let sy1 = ((y_center + 28.0) as usize).min(h as usize);
        let mut g_top = sy1;
        let mut g_bot = sy0;
        for y in sy0..sy1 {
            let mut bright = 0_usize;
            for x in 36..(w as usize).min(960) {
                let off = (y * (w as usize) + x) * 4;
                if pm_data[off].abs_diff(22) >= 26
                    || pm_data[off + 1].abs_diff(24) >= 26
                    || pm_data[off + 2].abs_diff(30) >= 26
                {
                    bright += 1;
                }
            }
            if bright >= 4 {
                g_top = g_top.min(y);
                g_bot = g_bot.max(y);
            }
        }
        assert!(
            line.y <= (g_top as f32) + 1.5 && line.bottom() >= (g_bot as f32) - 1.5,
            "line {idx} box [{:.1}..{:.1}] clipped rendered glyph ink [{g_top}..{g_bot}]",
            line.y,
            line.bottom()
        );
    }
}

#[test]
#[cfg(target_os = "macos")]
fn detect_text_lines_returns_empty_on_blank_and_ui_divider_canvases() {
    let (w, h) = (640_u32, 300_u32);
    let mut dark = tiny_skia::Pixmap::new(w, h).expect("pixmap");
    dark.fill(tiny_skia::Color::from_rgba8(22, 24, 30, 255));
    assert!(
        detect_text_lines_local(w, h, dark.data(), Locale::ZhCn).is_empty(),
        "blank dark canvas must produce 0 lines"
    );

    let mut light = tiny_skia::Pixmap::new(w, h).expect("pixmap");
    light.fill(tiny_skia::Color::WHITE);
    assert!(
        detect_text_lines_local(w, h, light.data(), Locale::En).is_empty(),
        "blank light canvas must produce 0 lines"
    );

    // Subtle horizontal UI divider + solid panel rectangle without any text
    let mut paint = tiny_skia::Paint::default();
    paint.set_color(tiny_skia::Color::from_rgba8(64, 68, 78, 255));
    if let Some(div) = tiny_skia::Rect::from_xywh(40.0, 140.0, 560.0, 2.0) {
        dark.fill_rect(div, &paint, tiny_skia::Transform::identity(), None);
    }
    assert!(
        detect_text_lines_local(w, h, dark.data(), Locale::ZhCn).is_empty(),
        "non-text UI divider canvas must produce 0 lines"
    );
}

#[test]
#[cfg(target_os = "macos")]
fn local_ocr_recognizes_small_dark_mode_colored_cjk_and_code() {
    TextEngine::preload_for_locale(Locale::ZhCn);
    let (w, h) = (640_u32, 76_u32);
    let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
    pm.fill(tiny_skia::Color::from_rgba8(24, 26, 32, 255));
    TextEngine::global().draw(
        &mut pm.as_mut(),
        "识别精度 packages/snap/src/ocr.rs",
        8.0,
        22.0,
        22.0,
        [110, 200, 255, 255],
        true,
    );
    let txt = recognize_text_local(w, h, pm.data(), Locale::ZhCn).expect("vision ocr ok");
    assert!(
        txt.contains("识别") && txt.contains("ocr.rs"),
        "expected small dark-mode CJK+code recognition, got {txt:?}"
    );
}

#[test]
#[cfg(target_os = "macos")]
fn local_ocr_tiles_4k_canvas_directly_for_text_recognition() {
    TextEngine::preload_for_locale(Locale::En);
    let (w, h) = (3840_u32, 2160_u32);
    let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
    pm.fill(tiny_skia::Color::WHITE);
    TextEngine::global().draw(
        &mut pm.as_mut(),
        "SNAP4K TILE RECOGNITION",
        80.0,
        100.0,
        34.0,
        [18, 18, 22, 255],
        true,
    );
    TextEngine::global().draw(
        &mut pm.as_mut(),
        "BOTTOM SEAM CHECK",
        1400.0,
        1320.0,
        34.0,
        [18, 18, 22, 255],
        true,
    );
    let txt = recognize_text_local(w, h, pm.data(), Locale::En).expect("vision ocr ok");
    let upper = txt.to_ascii_uppercase();
    assert!(
        upper.contains("SNAP4K") && upper.contains("BOTTOM") && upper.contains("SEAM"),
        "expected direct 4K tiled Vision recognition to include both lines, got {txt:?}"
    );
}

#[test]
fn merge_same_line_boxes_fuses_fragments_and_preserves_columns() {
    let raw = vec![
        TextLineBox {
            x: 420.0,
            y: 50.0,
            w: 180.0,
            h: 22.0,
        },
        TextLineBox {
            x: 60.0,
            y: 51.0,
            w: 120.0,
            h: 20.0,
        },
        TextLineBox {
            x: 205.0,
            y: 49.0,
            w: 95.0,
            h: 22.0,
        },
    ];
    let merged = merge_same_line_boxes(raw);
    assert_eq!(merged.len(), 2, "expected 2 columns: {merged:?}");
    assert!((merged[0].x - 60.0).abs() < 0.01);
    assert!((merged[0].right() - 300.0).abs() < 0.01);
    assert!((merged[1].x - 420.0).abs() < 0.01);
}

#[test]
fn merge_same_line_boxes_resists_tall_outlier_and_interleaved_columns() {
    let raw = vec![
        TextLineBox {
            x: 40.0,
            y: 100.0,
            w: 160.0,
            h: 24.0,
        },
        // Right column slightly shifted vertically
        TextLineBox {
            x: 460.0,
            y: 103.0,
            w: 150.0,
            h: 24.0,
        },
        TextLineBox {
            x: 212.0,
            y: 100.0,
            w: 140.0,
            h: 24.0,
        },
        // Narrow tall noisy fragment on left column line
        TextLineBox {
            x: 356.0,
            y: 91.0,
            w: 18.0,
            h: 42.0,
        },
    ];
    let merged = merge_same_line_boxes(raw);
    assert_eq!(merged.len(), 2, "expected 2 column spans: {merged:?}");
    assert!((merged[0].x - 40.0).abs() < 0.01);
    assert!((merged[0].right() - 374.0).abs() < 0.01);
    assert!(
        (merged[0].h - 24.0).abs() < 0.5,
        "narrow tall outlier must not bloat line height: {:?}",
        merged[0]
    );
    assert!((merged[1].x - 460.0).abs() < 0.01);
}

#[test]
fn normalize_line_heights_unifies_same_size_cohort_and_preserves_heading() {
    let mut lines = vec![
        // Large heading (distinct font size)
        TextLineBox {
            x: 40.0,
            y: 20.0,
            w: 280.0,
            h: 46.0,
        },
        // Uniform 30px pitch body lines with noisy tight heights + x-height dip
        TextLineBox {
            x: 40.0,
            y: 96.0,
            w: 320.0,
            h: 22.0,
        },
        TextLineBox {
            x: 40.0,
            y: 129.5,
            w: 120.0,
            h: 15.0,
        },
        TextLineBox {
            x: 40.0,
            y: 154.5,
            w: 360.0,
            h: 25.0,
        },
        TextLineBox {
            x: 40.0,
            y: 185.0,
            w: 340.0,
            h: 24.0,
        },
        TextLineBox {
            x: 40.0,
            y: 211.5,
            w: 310.0,
            h: 31.0,
        },
    ];

    normalize_line_heights(&mut lines, 300.0);

    // Heading stays large and distinct from body lines
    assert!(
        (lines[0].h - 46.0).abs() < 0.5,
        "heading height should be preserved: {:?}",
        lines[0]
    );
    // All 5 body lines share identical normalized height (p80, capped at <= 30 * 0.96 = 28.8)
    let body_h = lines[1].h;
    assert!(
        (22.0..=28.85).contains(&body_h),
        "unexpected normalized body height {body_h}: {lines:?}"
    );
    for l in &lines[1..] {
        assert!(
            (l.h - body_h).abs() < 0.01,
            "body line heights must match exactly: {lines:?}"
        );
    }
}

#[test]
fn prepare_rgba_for_vision_pads_and_maps_coordinates_exact() {
    // 80x40 small dark image with a white pixel in the middle -> triggers 2x upscale + 16px pad
    let (w, h) = (80_u32, 40_u32);
    let mut rgba = vec![0_u8; (w * h * 4) as usize];
    for px in rgba.as_chunks_mut::<4>().0 {
        *px = [20, 24, 30, 255];
    }
    let prep = prepare_rgba_for_vision(w, h, &rgba, MAX_DETECT_DIM_PX);
    assert_eq!(prep.pad_px, VISION_BORDER_PAD_PX);
    assert_eq!(prep.width, w * 2 + VISION_BORDER_PAD_PX * 2);
    assert_eq!(prep.height, h * 2 + VISION_BORDER_PAD_PX * 2);
    assert_eq!(&prep.rgba[0..4], &[20, 24, 30, 255]);

    // Map a known normalized Vision box corresponding to orig [10..50, 8..28]
    let vx0 = (10.0 * prep.scale_x + f64::from(prep.pad_px)) / f64::from(prep.width);
    let vx1 = (50.0 * prep.scale_x + f64::from(prep.pad_px)) / f64::from(prep.width);
    let vy_top = (8.0 * prep.scale_y + f64::from(prep.pad_px)) / f64::from(prep.height);
    let vy_bot = (28.0 * prep.scale_y + f64::from(prep.pad_px)) / f64::from(prep.height);
    let origin_y = 1.0 - vy_bot;
    let size_h = vy_bot - vy_top;

    let mapped = prep.map_vision_bbox_to_orig(vx0, origin_y, vx1 - vx0, size_h, w, h);
    assert!((mapped.x - 10.0).abs() < 0.05);
    assert!((mapped.y - 8.0).abs() < 0.05);
    assert!((mapped.w - 40.0).abs() < 0.05);
    assert!((mapped.h - 20.0).abs() < 0.05);
}

#[test]
fn join_line_fragments_avoids_cjk_spaces_and_keeps_latin_spaces() {
    let cjk = vec!["智能文字行".to_string(), "吸附功能".to_string()];
    assert_eq!(join_line_fragments(&cjk), "智能文字行吸附功能");

    let latin = vec!["cargo".to_string(), "test".to_string(), "-p".to_string()];
    assert_eq!(join_line_fragments(&latin), "cargo test -p");

    let mixed = vec!["支持".to_string(), "Vision".to_string(), "引擎".to_string()];
    assert_eq!(join_line_fragments(&mixed), "支持Vision引擎");

    assert!(is_single_symbol_or_punct(""));
    assert!(is_single_symbol_or_punct("|"));
    assert!(is_single_symbol_or_punct("."));
    assert!(!is_single_symbol_or_punct("A"));
    assert!(!is_single_symbol_or_punct("中"));
    assert!(!is_single_symbol_or_punct("=="));
}

#[test]
fn merge_same_line_fragments_bridges_weak_operators_and_drops_isolated_noise() {
    let frags = vec![
        // Leading "(Accurate" (strong)
        DetectedFragment {
            rect: TextLineBox {
                x: 40.0,
                y: 100.0,
                w: 150.0,
                h: 24.0,
            },
            strong: true,
        },
        // Thin "=" operator (bridgeable, h=5px)
        DetectedFragment {
            rect: TextLineBox {
                x: 204.0,
                y: 110.0,
                w: 14.0,
                h: 5.0,
            },
            strong: false,
        },
        // "0" (strong)
        DetectedFragment {
            rect: TextLineBox {
                x: 230.0,
                y: 102.0,
                w: 16.0,
                h: 20.0,
            },
            strong: true,
        },
        // Thin "+" operator (bridgeable, h=5px)
        DetectedFragment {
            rect: TextLineBox {
                x: 258.0,
                y: 109.5,
                w: 14.0,
                h: 5.0,
            },
            strong: false,
        },
        // Trailing "显式 recognition_" (strong)
        DetectedFragment {
            rect: TextLineBox {
                x: 286.0,
                y: 100.0,
                w: 220.0,
                h: 24.0,
            },
            strong: true,
        },
        // Isolated weak noise on a blank row below -> must be discarded
        DetectedFragment {
            rect: TextLineBox {
                x: 120.0,
                y: 220.0,
                w: 10.0,
                h: 5.0,
            },
            strong: false,
        },
    ];

    let merged = merge_same_line_fragments(frags, None);
    assert_eq!(
        merged.len(),
        1,
        "expected single merged line and discarded isolated weak noise: {merged:?}"
    );
    assert!((merged[0].x - 40.0).abs() < 0.01);
    assert!((merged[0].right() - 506.0).abs() < 0.01);
    assert!(
        (merged[0].h - 24.0).abs() < 0.5,
        "thin bridgeable operators must not shrink line height: {:?}",
        merged[0]
    );
}

#[test]
fn pixel_ink_gap_bridge_merges_dropped_operators_and_preserves_columns() {
    let (w, h) = (640_u32, 120_u32);
    let mut rgba = vec![0_u8; (w * h * 4) as usize];
    for px in rgba.as_chunks_mut::<4>().0 {
        *px = [22, 24, 30, 255];
    }
    // Paint bright foreground "= 0 +" glyphs inside gap x=[180..256], y=[44..64] (~3.2 * h)
    let mut paint_rect = |rx: usize, ry: usize, rw: usize, rh: usize| {
        for y in ry..(ry + rh).min(h as usize) {
            for x in rx..(rx + rw).min(w as usize) {
                let idx = (y * (w as usize) + x) * 4;
                rgba[idx] = 235;
                rgba[idx + 1] = 240;
                rgba[idx + 2] = 248;
            }
        }
    };
    // "="
    paint_rect(192, 50, 12, 2);
    paint_rect(192, 56, 12, 2);
    // "0"
    paint_rect(214, 46, 10, 16);
    // "+"
    paint_rect(236, 53, 12, 2);
    paint_rect(241, 48, 2, 12);

    // Paint a 2px vertical sidebar column divider at x=470..472 spanning full canvas height
    paint_rect(470, 0, 2, h as usize);

    let frags = vec![
        // Left segment "(Accurate"
        DetectedFragment {
            rect: TextLineBox {
                x: 40.0,
                y: 42.0,
                w: 140.0,
                h: 24.0,
            },
            strong: true,
        },
        // Right segment "显式 recognition_" (gap = 76px = 3.17 * h, "= 0 +" dropped by OCR)
        DetectedFragment {
            rect: TextLineBox {
                x: 256.0,
                y: 42.0,
                w: 160.0,
                h: 24.0,
            },
            strong: true,
        },
        // Separate right column past bordered gutter (gap = 108px = 4.5 * h, only 2px vertical border)
        DetectedFragment {
            rect: TextLineBox {
                x: 524.0,
                y: 42.0,
                w: 96.0,
                h: 24.0,
            },
            strong: true,
        },
    ];

    let probe = |x0: f32, x1: f32, mid_y: f32, ref_h: f32| {
        has_text_ink_in_gap_rgba(&rgba, w, h, x0, x1, mid_y, ref_h)
    };
    let merged = merge_same_line_fragments(frags, Some(&probe));
    assert_eq!(
        merged.len(),
        2,
        "expected ink-filled operator gap bridged and vertical-bordered column preserved: {merged:?}"
    );
    assert!((merged[0].x - 40.0).abs() < 0.01);
    assert!((merged[0].right() - 416.0).abs() < 0.01);
    assert!((merged[1].x - 524.0).abs() < 0.01);

    // Pure blank gutter with no ink at all also stays separate
    assert!(!has_text_ink_in_gap_rgba(
        &rgba, w, h, 420.0, 464.0, 54.0, 24.0
    ));
}

#[test]
#[cfg(target_os = "macos")]
fn detect_text_lines_keeps_mixed_operator_line_unsplit() {
    TextEngine::preload_for_locale(Locale::ZhCn);
    let (w, h) = (1280_u32, 140_u32);
    let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
    pm.fill(tiny_skia::Color::from_rgba8(22, 24, 30, 255));
    TextEngine::global().draw(
        &mut pm.as_mut(),
        "zeTextRequest (Accurate = 0 + 显式 recognition_language_tags",
        28.0,
        48.0,
        30.0,
        [232, 236, 245, 255],
        true,
    );
    let lines = detect_text_lines_local(w, h, pm.data(), Locale::ZhCn);
    assert_eq!(
        lines.len(),
        1,
        "expected mixed operator + CJK line to remain 1 continuous TextLineBox: {lines:?}"
    );
    assert!(
        lines[0].w > 820.0,
        "expected merged line to span both (Accurate and recognition_language_tags: {:?}",
        lines[0]
    );
}

#[test]
fn extend_boxes_to_adjacent_ink_captures_trailing_and_leading_symbols_without_hardcoding() {
    let (w, h) = (560_u32, 120_u32);
    let mut rgba = vec![0_u8; (w * h * 4) as usize];
    for px in rgba.as_chunks_mut::<4>().0 {
        *px = [22, 24, 30, 255];
    }
    // Paint a tinted inline-code pill background inside the first box (60..240)
    // to verify per-side background sampling still captures trailing "。" on the outer dark bg
    for y in 42..68 {
        for x in 60..240 {
            let idx = (y * (w as usize) + x) * 4;
            rgba[idx] = 70;
            rgba[idx + 1] = 150;
            rgba[idx + 2] = 95;
        }
    }
    let mut paint_rect = |rx: usize, ry: usize, rw: usize, rh: usize| {
        for y in ry..(ry + rh).min(h as usize) {
            for x in rx..(rx + rw).min(w as usize) {
                let idx = (y * (w as usize) + x) * 4;
                rgba[idx] = 235;
                rgba[idx + 1] = 240;
                rgba[idx + 2] = 248;
            }
        }
    };

    // Leading bullet "•" at x=46..52 (gap 8px left of box x=60)
    paint_rect(46, 51, 6, 6);
    // Trailing "。" hollow circle glyph at x=250..262 (gap 10px right of box right=240)
    paint_rect(250, 56, 12, 2);
    paint_rect(250, 64, 12, 2);
    paint_rect(250, 56, 2, 10);
    paint_rect(260, 56, 2, 10);

    // Vertical 2px column border at x=290..292 spanning full height -> must act as barrier
    paint_rect(290, 0, 2, h as usize);
    // Solid chrome block at x=460..480 (100% filled over band) -> must be rejected
    paint_rect(460, 36, 20, 40);

    let mut lines = vec![
        TextLineBox {
            x: 60.0,
            y: 42.0,
            w: 180.0,
            h: 26.0,
        },
        // Second column to the right of the vertical border, ending near solid block
        TextLineBox {
            x: 320.0,
            y: 42.0,
            w: 130.0,
            h: 26.0,
        },
    ];

    extend_boxes_to_adjacent_ink_rgba(&mut lines, &rgba, w, h);

    // First box extends left to cover leading "•" (x <= 46) and right to cover trailing "。" (right >= 262)
    assert!(
        lines[0].x <= 46.5,
        "expected left extension to cover leading bullet: {:?}",
        lines[0]
    );
    assert!(
        lines[0].right() >= 262.0 && lines[0].right() < 288.0,
        "expected right extension to cover trailing punctuation without hitting divider: {:?}",
        lines[0]
    );
    // Second box must NOT leak into vertical border on left or solid UI block on right
    assert!(
        (lines[1].x - 320.0).abs() < 0.01,
        "second column must not leak left into blank/divider: {:?}",
        lines[1]
    );
    assert!(
        (lines[1].right() - 450.0).abs() < 0.01,
        "second column must reject adjacent solid chrome block: {:?}",
        lines[1]
    );
}

#[test]
#[cfg(target_os = "macos")]
fn detect_text_lines_covers_general_symbols_and_punctuation_dark_and_light() {
    TextEngine::preload_for_locale(Locale::ZhCn);
    let samples = [
        "clippy -D warnings、cargo test --workspace 全绿)。",
        "标点测试：逗号，分号；冒号：叹号！问号？省略号…破折号—",
        "ASCII: end. comma, semi; colon: paren) brack] brace} angle>",
        "• bullet 'single' \"double\" `backtick` -> => :: != <= >= && ||",
        "prefix $HOME #tag @user _under \\slash /path/to/file.rs ~ ^ %",
    ];

    for dark in [true, false] {
        let (w, h) = (1280_u32, 360_u32);
        let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
        if dark {
            pm.fill(tiny_skia::Color::from_rgba8(22, 24, 30, 255));
        } else {
            pm.fill(tiny_skia::Color::WHITE);
        }
        let fg = if dark {
            [232, 236, 245, 255]
        } else {
            [20, 22, 26, 255]
        };

        let mut expected_spans = Vec::with_capacity(samples.len());
        for (idx, text) in samples.iter().enumerate() {
            let y = 24.0 + (idx as f32) * 62.0;
            let (tw, _) = TextEngine::global().measure(text, 26.0, true);
            TextEngine::global().draw(&mut pm.as_mut(), text, 40.0, y, 26.0, fg, true);
            expected_spans.push((40.0_f32, 40.0 + tw));
        }

        let lines = detect_text_lines_local(w, h, pm.data(), Locale::ZhCn);
        assert_eq!(
            lines.len(),
            samples.len(),
            "dark={dark}: expected {} unsplit symbol lines, got {lines:?}",
            samples.len()
        );

        // Height consistency across all 5 general-symbol lines
        let min_h = lines.iter().map(|l| l.h).fold(f32::INFINITY, f32::min);
        let max_h = lines.iter().map(|l| l.h).fold(0.0_f32, f32::max);
        assert!(
            max_h - min_h <= 0.5,
            "dark={dark}: expected uniform line heights across symbol lines, min={min_h}, max={max_h}"
        );

        // Every line must cover leading and trailing symbols (within generous 10px glyph bearing slack)
        for (idx, (line, &(exp_x, exp_r))) in lines.iter().zip(&expected_spans).enumerate() {
            assert!(
                line.x <= exp_x + 10.0 && line.right() >= exp_r - 14.0,
                "dark={dark} line {idx} ({:?}) clipped leading/trailing symbols: got [{:.1}..{:.1}], expected [{:.1}..{:.1}]",
                samples[idx],
                line.x,
                line.right(),
                exp_x,
                exp_r
            );
        }

        // 确定性模拟 macOS 26 Vision 把第 3 行包围盒截短到 954.1 的情况:
        // 横向扩展必须能恢复尾部 "&& ||" 的高窄竖笔画覆盖 (right >= 981).
        let mut truncated = lines.clone();
        truncated[3].w = (954.1 - truncated[3].x).max(1.0);
        extend_boxes_to_adjacent_ink_rgba(&mut truncated, pm.data(), w, h);
        assert!(
            truncated[3].right() >= 981.0,
            "dark={dark}: expected truncated Vision box (right=954.1) to recover trailing symbols, got {:?}",
            truncated[3]
        );
    }
}

#[test]
fn vision_tile_grid_and_overlap_dedup_cover_4k_without_duplicates() {
    let tiles = compute_vision_tile_rects(3840, 2160);
    assert_eq!(tiles.len(), 6, "expected 3x2 tile grid for 4K: {tiles:?}");
    // Every tile stays <= VISION_TILE_MAX_DIM_PX and tiles fully cover 0..3840 x 0..2160
    let mut max_x = 0_u32;
    let mut max_y = 0_u32;
    for &(tx, ty, tw, th) in &tiles {
        assert!(tw <= VISION_TILE_MAX_DIM_PX && th <= VISION_TILE_MAX_DIM_PX);
        max_x = max_x.max(tx + tw);
        max_y = max_y.max(ty + th);
    }
    assert_eq!(max_x, 3840);
    assert_eq!(max_y, 2160);

    // Verify crop_rgba_tile extracts exact pixel coordinates (x=10,y=5 -> tile local 2,1)
    let mut img = vec![0_u8; 32 * 16 * 4];
    img[(5 * 32 + 10) * 4] = 123;
    let tile = crop_rgba_tile(&img, 32, 8, 4, 10, 8);
    assert_eq!(tile[12 * 4], 123);

    // Dedup removes high-IoU duplicate & contained seam sliver while keeping adjacent seam segments
    let frags = vec![
        DetectedFragment {
            rect: TextLineBox {
                x: 100.0,
                y: 40.0,
                w: 1200.0,
                h: 24.0,
            },
            strong: true,
        },
        // Near-duplicate from overlapping tile
        DetectedFragment {
            rect: TextLineBox {
                x: 102.0,
                y: 40.0,
                w: 1196.0,
                h: 24.0,
            },
            strong: true,
        },
        // Contained tiny seam fragment
        DetectedFragment {
            rect: TextLineBox {
                x: 1250.0,
                y: 41.0,
                w: 44.0,
                h: 22.0,
            },
            strong: true,
        },
        // Continuation in next horizontal tile (only 96px overlap -> kept for seam stitching!)
        DetectedFragment {
            rect: TextLineBox {
                x: 1248.0,
                y: 40.0,
                w: 700.0,
                h: 24.0,
            },
            strong: true,
        },
    ];
    let deduped = dedup_overlapping_fragments(frags);
    assert_eq!(
        deduped.len(),
        2,
        "expected duplicate & contained sliver dropped while keeping seam continuation: {deduped:?}"
    );
}

#[test]
fn extend_boxes_captures_tall_vertical_glyph_strokes_not_like_solid_blocks() {
    // 模拟 Vision 在 macOS 26 上把包围盒截短在操作符 "&&" 之后:
    // 尾部 "||" 是两条高窄竖笔画, 在文字带内填充率接近 100%, 不能被误判成实心 UI 色块.
    let (w, h) = (320_u32, 200_u32);
    let mut rgba = vec![0_u8; (w * h * 4) as usize];
    for px in rgba.as_chunks_mut::<4>().0 {
        *px = [22, 24, 30, 255];
    }
    let mut paint_rect = |rx: usize, ry: usize, rw: usize, rh: usize| {
        for y in ry..(ry + rh).min(h as usize) {
            for x in rx..(rx + rw).min(w as usize) {
                let idx = (y * (w as usize) + x) * 4;
                rgba[idx] = 232;
                rgba[idx + 1] = 236;
                rgba[idx + 2] = 245;
            }
        }
    };
    // Row 0: 截短包围盒右边界 114, 紧邻空白后是两条 4px 宽、26px 高的竖线 "||"
    paint_rect(120, 37, 4, 26);
    paint_rect(132, 37, 4, 26);
    // Row 1: 20px 宽实心 UI 色块, 必须继续被拒绝
    paint_rect(200, 110, 20, 60);

    let mut lines = vec![
        TextLineBox {
            x: 40.0,
            y: 36.0,
            w: 74.0,
            h: 28.0,
        },
        TextLineBox {
            x: 40.0,
            y: 130.0,
            w: 150.0,
            h: 28.0,
        },
    ];
    extend_boxes_to_adjacent_ink_rgba(&mut lines, &rgba, w, h);

    assert!(
        (lines[0].right() - 136.0).abs() < 0.01,
        "expected tall vertical bars (||) captured to right=136, got {:?}",
        lines[0]
    );
    assert!(
        (lines[1].right() - 190.0).abs() < 0.01,
        "expected wide solid UI block still rejected, got {:?}",
        lines[1]
    );
}

#[test]
fn extend_boxes_captures_trailing_punct_but_stops_before_dashed_and_solid_rules() {
    let (w, h) = (560_u32, 260_u32);
    let mut rgba = vec![0_u8; (w * h * 4) as usize];
    for px in rgba.as_chunks_mut::<4>().0 {
        *px = [22, 24, 30, 255];
    }
    let mut paint_rect = |rx: usize, ry: usize, rw: usize, rh: usize| {
        for y in ry..(ry + rh).min(h as usize) {
            for x in rx..(rx + rw).min(w as usize) {
                let idx = (y * (w as usize) + x) * 4;
                rgba[idx] = 230;
                rgba[idx + 1] = 235;
                rgba[idx + 2] = 245;
            }
        }
    };

    // Row 1 (y=30..56): trailing "。" at x=206..218, then repeating dashes "---------" starting at x=224
    paint_rect(206, 44, 12, 2);
    paint_rect(206, 52, 12, 2);
    paint_rect(206, 44, 2, 10);
    paint_rect(216, 44, 2, 10);
    for d in 0..8 {
        paint_rect(224 + d * 12, 43, 8, 2);
    }

    // Row 2 (y=110..136): compact ellipsis "..." at x=204..220 followed by blank
    paint_rect(204, 130, 3, 3);
    paint_rect(210, 130, 3, 3);
    paint_rect(216, 130, 3, 3);

    // Row 3 (y=190..216): solid 2px horizontal <hr> rule immediately right at x=204..320
    paint_rect(204, 203, 116, 2);

    let mut lines = vec![
        TextLineBox {
            x: 40.0,
            y: 30.0,
            w: 160.0,
            h: 26.0,
        },
        TextLineBox {
            x: 40.0,
            y: 110.0,
            w: 160.0,
            h: 26.0,
        },
        TextLineBox {
            x: 40.0,
            y: 190.0,
            w: 160.0,
            h: 26.0,
        },
    ];

    extend_boxes_to_adjacent_ink_rgba(&mut lines, &rgba, w, h);

    // Row 1 captures "。" (right >= 218) and stops BEFORE the repeating dashes (right < 224)
    assert!(
        lines[0].right() >= 218.0 && lines[0].right() <= 222.0,
        "expected trailing 。 captured without bleeding into dashed rule: {:?}",
        lines[0]
    );
    // Row 2 captures compact "..." ellipsis (right >= 219)
    assert!(
        lines[1].right() >= 219.0 && lines[1].right() <= 224.0,
        "expected compact ellipsis ... captured: {:?}",
        lines[1]
    );
    // Row 3 does NOT bleed into the solid <hr> rule
    assert!(
        (lines[2].right() - 200.0).abs() < 0.01,
        "expected solid horizontal rule rejected: {:?}",
        lines[2]
    );
}

#[test]
fn normalize_line_heights_preserves_large_heading_closely_above_body_line() {
    let mut lines = vec![
        // 46px heading (y=20..66, mid_y=43) with clean 8px margin above 24px body (dy=43)
        TextLineBox {
            x: 40.0,
            y: 20.0,
            w: 320.0,
            h: 46.0,
        },
        TextLineBox {
            x: 40.0,
            y: 74.0,
            w: 360.0,
            h: 24.0,
        },
        TextLineBox {
            x: 40.0,
            y: 104.0,
            w: 350.0,
            h: 24.0,
        },
    ];
    normalize_line_heights(&mut lines, 300.0);
    assert!(
        (lines[0].h - 46.0).abs() < 0.1,
        "46px heading above 24px body must not be shrunk: {:?}",
        lines[0]
    );
    assert!((lines[1].h - 24.0).abs() < 0.1);
    assert!((lines[2].h - 24.0).abs() < 0.1);
}

#[test]
fn muted_low_contrast_comment_punctuation_bridges_and_extends() {
    // One Dark comment bg [40,44,52] with anti-aliased muted punctuation [70,74,82] (diff=30)
    let (w, h) = (460_u32, 100_u32);
    let mut rgba = vec![0_u8; (w * h * 4) as usize];
    for px in rgba.as_chunks_mut::<4>().0 {
        *px = [40, 44, 52, 255];
    }
    let mut paint_dim = |rx: usize, ry: usize, rw: usize, rh: usize| {
        for y in ry..(ry + rh).min(h as usize) {
            for x in rx..(rx + rw).min(w as usize) {
                let idx = (y * (w as usize) + x) * 4;
                rgba[idx] = 70;
                rgba[idx + 1] = 74;
                rgba[idx + 2] = 82;
            }
        }
    };
    // Dimmed "= 0" in gap [180..256]
    paint_dim(196, 48, 12, 2);
    paint_dim(196, 54, 12, 2);
    paint_dim(220, 44, 10, 14);
    // Dimmed trailing ";" at [394..398]
    paint_dim(394, 48, 3, 12);

    assert!(has_text_ink_in_gap_rgba(
        &rgba, w, h, 180.0, 256.0, 50.0, 24.0
    ));

    let mut lines = vec![TextLineBox {
        x: 40.0,
        y: 38.0,
        w: 348.0,
        h: 24.0,
    }];
    extend_boxes_to_adjacent_ink_rgba(&mut lines, &rgba, w, h);
    assert!(
        lines[0].right() >= 397.0,
        "expected dimmed comment semicolon captured: {:?}",
        lines[0]
    );
}

#[test]
#[cfg(target_os = "macos")]
fn detect_text_lines_recalls_small_retina_text_on_4k_tiled_canvas() {
    TextEngine::preload_for_locale(Locale::ZhCn);
    let (w, h) = (3840_u32, 2160_u32);
    let mut pm = tiny_skia::Pixmap::new(w, h).expect("pixmap");
    pm.fill(tiny_skia::Color::from_rgba8(24, 26, 32, 255));

    // 6 lines of 24px (12pt @ 2x Retina) spanning across vertical tile seam x=1344 and bottom tile y>1128
    let ys = [80.0_f32, 124.0, 168.0, 1260.0, 1304.0, 1348.0];
    let long_text = "packages/snap/src/ocr.rs: VNRecognizeTextRequest (Accurate = 0 + 显式标点) — 4K Retina 2D 分块跨缝无缝拼接测试验证。";
    let (expected_w, _) = TextEngine::global().measure(long_text, 24.0, true);
    for &y in &ys {
        TextEngine::global().draw(
            &mut pm.as_mut(),
            long_text,
            60.0,
            y,
            24.0,
            [230, 235, 245, 255],
            true,
        );
    }

    let lines = detect_text_lines_local(w, h, pm.data(), Locale::ZhCn);
    assert_eq!(
        lines.len(),
        ys.len(),
        "expected all {} 12pt Retina lines detected on 4K canvas (single-pass Vision returns 0!): {lines:?}",
        ys.len()
    );
    let min_h = lines.iter().map(|l| l.h).fold(f32::INFINITY, f32::min);
    let max_h = lines.iter().map(|l| l.h).fold(0.0_f32, f32::max);
    assert!(
        max_h - min_h <= 0.5,
        "expected uniform normalized height across 4K tiled lines: min={min_h}, max={max_h}"
    );
    // Every long line crossing tile seam at x=1344 must stitch into 1 continuous span
    for line in &lines {
        assert!(
            line.w >= expected_w * 0.85,
            "expected seam-stitched full line width (>= {:.1}), got {:?}",
            expected_w * 0.85,
            line
        );
    }
}

#[test]
fn refine_vertical_ink_fixes_vision_downward_bias_without_bleeding_neighbors() {
    let (w, h) = (400_u32, 120_u32);
    let mut rgba = vec![0_u8; (w * h * 4) as usize];
    for px in rgba.as_chunks_mut::<4>().0 {
        *px = [22, 24, 30, 255];
    }
    let mut paint_glyph_strokes = |x0: usize, x1: usize, y0: usize, y1: usize| {
        for y in y0..y1 {
            for x in x0..x1 {
                if (x - x0) % 6 < 2 {
                    let off = (y * (w as usize) + x) * 4;
                    rgba[off] = 232;
                    rgba[off + 1] = 236;
                    rgba[off + 2] = 245;
                }
            }
        }
    };
    // Two closely stacked lines: Line 0 true ink y=20..38 (h=18), Line 1 true ink y=42..60 (h=18)
    paint_glyph_strokes(40, 300, 20, 38);
    paint_glyph_strokes(40, 300, 42, 60);

    // Simulate Vision bloated & 3.5px downward-shifted boxes (y=19..46, h=27; y=41..68, h=27)
    let mut lines = vec![
        TextLineBox {
            x: 40.0,
            y: 19.0,
            w: 260.0,
            h: 27.0,
        },
        TextLineBox {
            x: 40.0,
            y: 41.0,
            w: 260.0,
            h: 27.0,
        },
    ];

    refine_line_vertical_ink_rgba(&mut lines, &rgba, w, h);

    assert!(
        (lines[0].y - 20.0).abs() <= 0.5 && (lines[0].h - 18.0).abs() <= 0.5,
        "expected Line 0 snapped to true glyph ink [20..38]: {:?}",
        lines[0]
    );
    assert!(
        (lines[1].y - 42.0).abs() <= 0.5 && (lines[1].h - 18.0).abs() <= 0.5,
        "expected Line 1 snapped to true glyph ink [42..60]: {:?}",
        lines[1]
    );
}

#[test]
fn normalize_line_heights_preserves_full_glyph_height_on_tight_terminal_with_micro_pitch_outlier() {
    // Tight terminal: glyph_h = 18px, pitch = 21.5px across 7 lines, plus 1 jittered micro-pitch line
    let mut lines = vec![
        TextLineBox {
            x: 40.0,
            y: 20.0,
            w: 300.0,
            h: 18.0,
        },
        TextLineBox {
            x: 40.0,
            y: 41.5,
            w: 300.0,
            h: 18.0,
        },
        TextLineBox {
            x: 40.0,
            y: 63.0,
            w: 300.0,
            h: 17.5,
        },
        // Jittered micro-pitch (15.5px below line 2) simulating noisy Vision box
        TextLineBox {
            x: 40.0,
            y: 78.5,
            w: 300.0,
            h: 18.0,
        },
        TextLineBox {
            x: 40.0,
            y: 100.0,
            w: 300.0,
            h: 18.0,
        },
        TextLineBox {
            x: 40.0,
            y: 121.5,
            w: 300.0,
            h: 18.0,
        },
        TextLineBox {
            x: 40.0,
            y: 143.0,
            w: 300.0,
            h: 18.0,
        },
    ];

    normalize_line_heights(&mut lines, 240.0);

    for l in &lines {
        assert!(
            (17.8..=18.5).contains(&l.h),
            "tight terminal glyph height must not be squashed below 18px: {lines:?}"
        );
    }
}

#[test]
fn validate_vision_rgbx_bounds_rejects_zero_overflow_and_short_buffers() {
    assert!(validate_vision_rgbx_bounds(0, 16, 1024).is_err());
    assert!(validate_vision_rgbx_bounds(16, 0, 1024).is_err());
    assert!(validate_vision_rgbx_bounds(u32::MAX, u32::MAX, usize::MAX).is_err());
    assert!(validate_vision_rgbx_bounds(16, 16, 16 * 16 * 4 - 1).is_err());

    let exact = validate_vision_rgbx_bounds(16, 8, 16 * 8 * 4).expect("exact buffer valid");
    assert_eq!(exact, (64, 512));

    let oversized =
        validate_vision_rgbx_bounds(16, 8, 16 * 8 * 4 + 32).expect("oversized buffer valid");
    assert_eq!(oversized, (64, 512));

    #[cfg(target_os = "macos")]
    {
        assert!(
            mac_vision::perform_vision_text_observations(0, 16, &[], Locale::En, false).is_err()
        );
        assert!(
            mac_vision::perform_vision_text_observations(16, 16, &[0_u8; 64], Locale::En, false)
                .is_err()
        );
        assert!(
            mac_vision::perform_vision_text_observations(
                u32::MAX,
                u32::MAX,
                &[0_u8; 16],
                Locale::En,
                false
            )
            .is_err()
        );
    }
}

#[test]
fn argb_crop_view_prep_and_ink_helpers_match_rgba_bit_for_bit() {
    let full_w = 220_usize;
    let full_h = 180_usize;
    let crop_x0 = 17_usize;
    let crop_y0 = 13_usize;
    let cw = 160_u32;
    let ch = 140_u32;
    let mut argb = vec![0xFF18_1C24_u32; full_w * full_h];

    // Paint glyph strokes across two lines, an operator in a gap, and trailing punctuation
    let mut paint_rect = |rx0: usize, rx1: usize, ry0: usize, ry1: usize, color: u32| {
        for y in ry0..ry1 {
            for x in rx0..rx1 {
                argb[(crop_y0 + y) * full_w + (crop_x0 + x)] = color;
            }
        }
    };
    for x in (20..120).step_by(4) {
        paint_rect(x, x + 2, 24, 42, 0xFFE8_ECF5);
        paint_rect(x, x + 2, 52, 70, 0xFFD4_E0F2);
    }
    // Ink inside gap [56..96] on line 0 and trailing glyph at [124..132]
    for x in (62..90).step_by(3) {
        paint_rect(x, x + 2, 27, 39, 0xFF9E_C2FF);
    }
    paint_rect(124, 130, 26, 40, 0xFFE8_ECF5);

    let argb_view = RgbView::ArgbCrop {
        data: &argb,
        stride: full_w,
        x0: crop_x0,
        y0: crop_y0,
        width: cw,
        height: ch,
    };
    let rgba = argb_view.extract_tile_rgba(0, 0, cw, ch);
    let rgba_view = RgbView::Rgba {
        data: &rgba,
        width: cw,
        height: ch,
    };

    // 1. Unscaled opaque tile prep (fast path) must match prepare_rgba_for_vision bit-for-bit
    let prep_argb = prepare_view_tile_for_vision(argb_view, 0, 0, cw, ch, MAX_DETECT_DIM_PX);
    let prep_rgba = prepare_rgba_for_vision(cw, ch, &rgba, MAX_DETECT_DIM_PX);
    let prep_view_rgba = prepare_view_tile_for_vision(rgba_view, 0, 0, cw, ch, MAX_DETECT_DIM_PX);
    assert_eq!(prep_argb.width, prep_rgba.width);
    assert_eq!(prep_argb.height, prep_rgba.height);
    assert_eq!(prep_argb.rgba, prep_rgba.rgba);
    assert_eq!(prep_view_rgba.rgba, prep_rgba.rgba);

    // 2. Sub-tile upscale fallback & downscale fallback must also match bit-for-bit
    let sub_tile = crop_rgba_tile(&rgba, cw, 12, 10, 64, 48);
    let prep_sub_argb = prepare_view_tile_for_vision(argb_view, 12, 10, 64, 48, MAX_DETECT_DIM_PX);
    let prep_sub_rgba = prepare_rgba_for_vision(64, 48, &sub_tile, MAX_DETECT_DIM_PX);
    assert_eq!(prep_sub_argb.width, prep_sub_rgba.width);
    assert_eq!(prep_sub_argb.height, prep_sub_rgba.height);
    assert_eq!(prep_sub_argb.rgba, prep_sub_rgba.rgba);

    let prep_down_argb = prepare_view_tile_for_vision(argb_view, 0, 0, cw, ch, 80);
    let prep_down_rgba = prepare_rgba_for_vision(cw, ch, &rgba, 80);
    assert_eq!(prep_down_argb.width, prep_down_rgba.width);
    assert_eq!(prep_down_argb.height, prep_down_rgba.height);
    assert_eq!(prep_down_argb.rgba, prep_down_rgba.rgba);

    // 3. Transparent RGBA tile falls back cleanly and matches prepare_rgba_for_vision
    let mut alpha_rgba = rgba.clone();
    alpha_rgba[3] = 128;
    let alpha_view = RgbView::Rgba {
        data: &alpha_rgba,
        width: cw,
        height: ch,
    };
    let prep_alpha_view = prepare_view_tile_for_vision(alpha_view, 0, 0, cw, ch, MAX_DETECT_DIM_PX);
    let prep_alpha_ref = prepare_rgba_for_vision(cw, ch, &alpha_rgba, MAX_DETECT_DIM_PX);
    assert_eq!(prep_alpha_view.rgba, prep_alpha_ref.rgba);

    // 4. Gap ink probe, vertical refinement, and horizontal edge extension match bit-for-bit
    assert_eq!(
        has_text_ink_in_gap_view(argb_view, 56.0, 96.0, 33.0, 18.0),
        has_text_ink_in_gap_rgba(&rgba, cw, ch, 56.0, 96.0, 33.0, 18.0)
    );
    assert!(has_text_ink_in_gap_view(argb_view, 56.0, 96.0, 33.0, 18.0));

    let init_lines = vec![
        TextLineBox {
            x: 20.0,
            y: 22.0,
            w: 100.0,
            h: 24.0,
        },
        TextLineBox {
            x: 20.0,
            y: 50.0,
            w: 100.0,
            h: 24.0,
        },
    ];
    let mut lines_argb = init_lines.clone();
    let mut lines_rgba = init_lines;
    refine_line_vertical_ink_view(&mut lines_argb, argb_view);
    refine_line_vertical_ink_rgba(&mut lines_rgba, &rgba, cw, ch);
    assert_eq!(lines_argb, lines_rgba);

    extend_boxes_to_adjacent_ink_view(&mut lines_argb, argb_view);
    extend_boxes_to_adjacent_ink_rgba(&mut lines_rgba, &rgba, cw, ch);
    assert_eq!(lines_argb, lines_rgba);
    assert!(lines_argb[0].right() >= 129.0);
}
