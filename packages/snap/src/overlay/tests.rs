use super::*;

#[test]
fn short_id_produces_seven_unambiguous_distinct_chars() {
    let a = short_id();
    let b = short_id();
    assert_eq!(a.len(), 7);
    assert_eq!(b.len(), 7);
    assert_ne!(a, b);
    for id in [&a, &b] {
        assert!(
            id.bytes()
                .all(|ch| b"23456789abcdefghjkmnpqrstuvwxyz".contains(&ch)),
            "unexpected char in short id: {id}"
        );
    }
}

#[test]
fn default_pictures_path_uses_short_id_png_name() {
    let path = default_pictures_path();
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .expect("valid utf8 filename");
    assert!(name.starts_with("snap-"), "got {name}");
    assert!(name.ends_with(".png"), "got {name}");
    let id_part = &name[5..name.len() - 4];
    assert_eq!(id_part.len(), 7, "expected 7-char short id in {name}");
}

#[test]
fn export_plugin_gate_separates_fast_and_optimized_modes() {
    let (w, h) = (64_u32, 48_u32);
    let mut rgba = vec![0_u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            rgba[idx] = if (x / 8 + y / 8) % 2 == 0 { 28 } else { 220 };
            rgba[idx + 1] = 132;
            rgba[idx + 2] = 255;
            rgba[idx + 3] = 255;
        }
    }
    let standard = encode_interactive_export(w, h, &rgba, OutputFormat::Png, None).expect("fast");
    let off_plugin = crate::plugin::OptimizePlugin::new(LosslessLevel::Off);
    let explicit_from_off =
        encode_interactive_export(w, h, &rgba, OutputFormat::Png, Some(&off_plugin))
            .expect("explicit optimize upgrades Off to Balanced");
    assert!(explicit_from_off.len() <= standard.len());

    let max_plugin = crate::plugin::OptimizePlugin::new(LosslessLevel::Max);
    let max_bytes = encode_interactive_export(w, h, &rgba, OutputFormat::Png, Some(&max_plugin))
        .expect("max optimize");
    assert!(max_bytes.len() <= explicit_from_off.len());
}

#[test]
fn multi_monitor_dirty_mask_skips_unchanged_displays_and_clears_previous_on_switch() {
    let mut mask = MonitorDirtyMask::all();
    // Initial frame paints every display
    assert!(mask.take_dirty(0));
    assert!(mask.take_dirty(1));
    assert!(mask.take_dirty(2));

    // Staying on display 1 marks only display 1 dirty (displays 0 & 2 skipped)
    mask.mark_active(1);
    assert!(!mask.take_dirty(0));
    assert!(mask.take_dirty(1));
    assert!(!mask.take_dirty(2));

    // Switching to display 2 marks both previous (1) and new (2) dirty, skipping display 0
    mask.mark_active(2);
    assert!(!mask.take_dirty(0));
    assert!(mask.take_dirty(1));
    assert!(mask.take_dirty(2));

    // Subsequent interaction on display 2 marks only display 2
    mask.mark_active(2);
    assert!(!mask.take_dirty(0));
    assert!(!mask.take_dirty(1));
    assert!(mask.take_dirty(2));
}

#[test]
fn delete_last_line_or_char_handles_cjk_and_cmd_line_delete() {
    let mut s = "你好世界".to_string();
    assert!(delete_last_line_or_char(&mut s, false));
    assert_eq!(s, "你好世");
    assert!(delete_last_line_or_char(&mut s, true));
    assert!(s.is_empty());
    assert!(!delete_last_line_or_char(&mut s, false));

    let mut multi = "第一行\n第二行文字".to_string();
    assert!(delete_last_line_or_char(&mut multi, true));
    assert_eq!(multi, "第一行\n");
    assert!(delete_last_line_or_char(&mut multi, true));
    assert_eq!(multi, "第一行");
    assert!(delete_last_line_or_char(&mut multi, true));
    assert!(multi.is_empty());
}

#[test]
fn text_cursor_insert_delete_and_navigation_work_in_middle_with_cjk_and_multiline() {
    let mut text = "你好世界\nhello world".to_string();
    let mut cursor = "你好".len();

    // 光标中间插入文字 (含换行与控制字符过滤)
    assert!(insert_text_at_cursor(
        &mut text,
        &mut cursor,
        "，\x07中文",
        240,
        false
    ));
    assert_eq!(text, "你好，中文世界\nhello world");
    assert_eq!(cursor, "你好，中文".len());

    // 向左退格只删光标左侧字符
    assert!(backspace_at_cursor(&mut text, &mut cursor, false));
    assert_eq!(text, "你好，中世界\nhello world");
    assert_eq!(cursor, "你好，中".len());

    // 向前删除只删光标右侧字符
    assert!(delete_forward_at_cursor(&mut text, &mut cursor));
    assert_eq!(text, "你好，中界\nhello world");
    assert_eq!(cursor, "你好，中".len());

    // 左右移动 (普通 / Cmd 行首尾 / Option 词边界)
    assert!(move_cursor_horizontal(
        &text,
        &mut cursor,
        false,
        false,
        false
    ));
    assert_eq!(cursor, "你好，".len());
    assert!(move_cursor_horizontal(
        &text,
        &mut cursor,
        false,
        true,
        false
    ));
    assert_eq!(cursor, 0);
    assert!(move_cursor_horizontal(
        &text,
        &mut cursor,
        true,
        true,
        false
    ));
    assert_eq!(cursor, "你好，中界".len());

    // 向下移动跨行, 再用 Option+Right 按词跳转
    assert!(move_cursor_vertical(
        &text,
        &mut cursor,
        true,
        24.0,
        false,
        false
    ));
    let line2_start = "你好，中界\n".len();
    assert!(cursor >= line2_start);
    cursor = line2_start;
    assert!(move_cursor_horizontal(
        &text,
        &mut cursor,
        true,
        false,
        true
    ));
    assert_eq!(cursor, line2_start + "hello".len());
    assert!(move_cursor_horizontal(
        &text,
        &mut cursor,
        true,
        false,
        true
    ));
    assert_eq!(cursor, text.len());

    // Cmd+Backspace 删当前行内光标前内容, 行首再按删换行符
    cursor = line2_start + "hello".len();
    assert!(backspace_at_cursor(&mut text, &mut cursor, true));
    assert_eq!(text, "你好，中界\n world");
    assert_eq!(cursor, line2_start);
    assert!(backspace_at_cursor(&mut text, &mut cursor, true));
    assert_eq!(text, "你好，中界 world");
    assert_eq!(cursor, "你好，中界".len());

    // Cmd+Up / Cmd+Down 跳文首/文尾
    assert!(move_cursor_vertical(
        &text,
        &mut cursor,
        false,
        24.0,
        false,
        true
    ));
    assert_eq!(cursor, 0);
    assert!(move_cursor_vertical(
        &text,
        &mut cursor,
        true,
        24.0,
        false,
        true
    ));
    assert_eq!(cursor, text.len());
}

#[test]
fn closing_unbounded_popover_forces_one_clean_full_frame_before_resuming_dirty_upload() {
    let mut prev_mode = 2_u8;
    let mut prev_unbounded = false;
    let mut prev_bounds = Some(PhysicalRect {
        x: 100,
        y: 100,
        w: 400,
        h: 300,
    });
    let small = Some(PhysicalRect {
        x: 100,
        y: 100,
        w: 400,
        h: 300,
    });

    // Frame 1: Emoji 选择器打开 (`cur_supports_dirty = false`) -> 全帧上传
    assert_eq!(
        resolve_surface_dirty_rect(
            &mut prev_mode,
            &mut prev_unbounded,
            &mut prev_bounds,
            2,
            false,
            small,
            3840,
            2160,
        ),
        None
    );
    assert!(prev_unbounded);

    // Frame 2: 切换至高亮工具/关闭 Emoji 选择器 (`cur_supports_dirty = true`) ->
    // 必须强制返回 `None` 刷新交换链, 避免旧纹理残留半截 Emoji 选择器并随帧闪烁
    assert_eq!(
        resolve_surface_dirty_rect(
            &mut prev_mode,
            &mut prev_unbounded,
            &mut prev_bounds,
            2,
            true,
            small,
            3840,
            2160,
        ),
        None
    );
    assert!(!prev_unbounded);

    // Frame 3: 交换链重置后的后续悬停帧可安全恢复脏矩形局部上传
    assert_eq!(
        resolve_surface_dirty_rect(
            &mut prev_mode,
            &mut prev_unbounded,
            &mut prev_bounds,
            2,
            true,
            small,
            3840,
            2160,
        ),
        small
    );
}

#[test]
fn clamp_text_pos_keeps_placeholder_and_typed_text_inside_selection_canvas() {
    let clamped = clamp_text_pos_in_canvas(
        CanvasLocalPt { x: 580.0, y: 380.0 },
        "",
        0,
        "",
        "输入标注文字...",
        32.0,
        TextStyle::Sticker,
        600.0,
        400.0,
        2.0,
    );
    let (pw, ph) = measure_text_sticker_styled("输入标注文字...", 32.0, TextStyle::Sticker);
    assert!(
        clamped.x + pw < 600.0,
        "placeholder must not cross right border"
    );
    assert!(
        clamped.y + ph < 400.0,
        "placeholder must not cross bottom border"
    );
    assert!(clamped.x >= 12.0 && clamped.y >= 12.0);

    let badge_clamped = clamp_text_pos_in_canvas(
        CanvasLocalPt { x: 590.0, y: 390.0 },
        "已通过验收",
        0,
        "",
        "输入标注文字...",
        32.0,
        TextStyle::Badge,
        600.0,
        400.0,
        2.0,
    );
    let (pad_x, pad_y) = text_badge_padding(32.0);
    let (bw, bh) = measure_text_sticker_styled("已通过验收", 32.0, TextStyle::Badge);
    assert!(
        badge_clamped.x - pad_x >= 0.0 && badge_clamped.x + bw + pad_x <= 600.0,
        "badge must stay horizontally inside canvas"
    );
    assert!(
        badge_clamped.y - pad_y >= 0.0 && badge_clamped.y + bh + pad_y <= 400.0,
        "badge must stay vertically inside canvas"
    );
}

#[test]
fn cross_tool_hit_test_detects_emoji_and_other_elements_from_loupe_mode() {
    let items = vec![
        crate::scene::AnnotationItem {
            id: 1,
            tool_id: "builtin.highlight",
            primitive: DrawPrimitive::SpotlightHighlight {
                x: 40.0,
                y: 40.0,
                w: 300.0,
                h: 220.0,
                corner_radius_px: 12.0,
                dim_alpha: 150,
                show_outline: false,
                outline_color: [255, 255, 255, 255],
                outline_width_px: 3.0,
            },
        },
        crate::scene::AnnotationItem {
            id: 2,
            tool_id: "builtin.emoji",
            primitive: DrawPrimitive::EmojiSticker {
                center: CanvasLocalPt { x: 180.0, y: 140.0 },
                size_px: 64.0,
                emoji: "🔥".to_string(),
            },
        },
    ];

    // 处于放大镜等前景工具时 (`highlight_full_area = false`), 指针移到 Emoji 上须优先命中 Emoji
    assert_eq!(
        hit_test_interactive_items(
            &items,
            CanvasLocalPt { x: 180.0, y: 140.0 },
            12.0,
            12.0,
            None,
            false,
            false,
        ),
        Some(2)
    );
    // 移到高亮框边线上仍可抓取高亮框
    assert_eq!(
        hit_test_interactive_items(
            &items,
            CanvasLocalPt { x: 42.0, y: 140.0 },
            12.0,
            12.0,
            None,
            false,
            false,
        ),
        Some(1)
    );
    // 移到高亮框内部空白处返回 None, 允许在聚光区域内新建放大镜/箭头/Emoji
    assert_eq!(
        hit_test_interactive_items(
            &items,
            CanvasLocalPt { x: 260.0, y: 200.0 },
            12.0,
            12.0,
            None,
            false,
            false,
        ),
        None
    );
}

#[cfg(target_os = "macos")]
#[test]
fn macos_ime_window_level_sits_below_scim_candidate_bar_and_above_normal_apps() {
    const {
        assert!(pal::macos::OVERLAY_NORMAL_WINDOW_LEVEL == 1000);
        // macOS 简体中文输入方式 (SCIM) 候选框窗口层级为 kCGDockWindowLevel (20),
        // IME 激活期覆盖窗须严格低于 20 且高于普通/浮动/模态/手势层 (0..=16).
        assert!(pal::macos::OVERLAY_IME_WINDOW_LEVEL < 20);
        assert!(pal::macos::OVERLAY_IME_WINDOW_LEVEL > 16);
    }
}
