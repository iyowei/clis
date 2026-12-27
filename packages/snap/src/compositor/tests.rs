use super::*;
use crate::coords::{LogicalPt, MonitorMeta};

fn test_snapshot(w: u32, h: u32) -> MonitorSnapshot {
    let mut rgba = Vec::with_capacity((w as usize) * (h as usize) * 4);
    for y in 0..h {
        for x in 0..w {
            rgba.push(((x * 7) % 255) as u8);
            rgba.push(((y * 11) % 255) as u8);
            rgba.push(120);
            rgba.push(255);
        }
    }
    MonitorSnapshot {
        meta: MonitorMeta {
            display_id: 1,
            name: "Test".to_string(),
            is_primary: true,
            is_builtin: false,
            safe_area_top_pt: 0.0,
            physical_corner_radius_pt: 0.0,
            origin_logical: LogicalPt { x: 0.0, y: 0.0 },
            width_logical: f64::from(w),
            height_logical: f64::from(h),
            scale_factor: 1.0,
            width_px: w,
            height_px: h,
        },
        rgba,
    }
}

#[test]
fn toolbar_flips_above_when_near_bottom_edge() {
    let sel = PhysicalRect {
        x: 100,
        y: 900,
        w: 400,
        h: 170,
    };
    let layout = ToolbarLayout::compute(
        sel,
        1920,
        1080,
        1.0,
        Some(ActiveTool::Arrow),
        EnabledToolbarTools::default(),
        Locale::En,
    );
    let main_r = layout.main_rect.expect("main rect");
    assert!(main_r.y < sel.y, "toolbar must flip above near bottom edge");

    let first_btn = &layout.boxes[0];
    let hit = layout.hit_test(PhysicalPx {
        x: first_btn.rect.x + 2,
        y: first_btn.rect.y + 2,
    });
    assert_eq!(hit, Some(ToolbarHit::Button(ToolbarButton::Arrow)));
}

#[test]
fn minimal_toolbar_hides_annotation_and_history_buttons() {
    let sel = PhysicalRect {
        x: 100,
        y: 100,
        w: 400,
        h: 240,
    };
    let layout = ToolbarLayout::compute(
        sel,
        1920,
        1080,
        1.0,
        Some(ActiveTool::Arrow),
        EnabledToolbarTools::minimal(),
        Locale::ZhCn,
    );
    assert!(layout.sub_rect.is_none());
    let btns: Vec<ToolbarButton> = layout
        .boxes
        .iter()
        .filter_map(|b| match b.hit {
            ToolbarHit::Button(btn) => Some(btn),
            _ => None,
        })
        .collect();
    assert_eq!(
        btns,
        vec![
            ToolbarButton::Save,
            ToolbarButton::Cancel,
            ToolbarButton::Copy
        ]
    );

    let with_opt = EnabledToolbarTools {
        optimize: true,
        ..EnabledToolbarTools::minimal()
    };
    let opt_layout = ToolbarLayout::compute(sel, 1920, 1080, 1.0, None, with_opt, Locale::En);
    let opt_btns: Vec<ToolbarButton> = opt_layout
        .boxes
        .iter()
        .filter_map(|b| match b.hit {
            ToolbarHit::Button(btn) => Some(btn),
            _ => None,
        })
        .collect();
    assert_eq!(
        opt_btns,
        vec![
            ToolbarButton::Save,
            ToolbarButton::SaveOptimized,
            ToolbarButton::Cancel,
            ToolbarButton::Copy
        ]
    );
}

#[test]
fn export_applies_mosaic_and_arrow_to_crop() {
    let snap = test_snapshot(100, 100);
    let sel = PhysicalRect {
        x: 10,
        y: 10,
        w: 60,
        h: 60,
    };
    let items = vec![
        AnnotationItem {
            id: 1,
            tool_id: "builtin.mosaic",
            primitive: DrawPrimitive::PixelateRect {
                x: 0.0,
                y: 0.0,
                w: 20.0,
                h: 20.0,
                block_px: 10,
            },
        },
        AnnotationItem {
            id: 2,
            tool_id: "builtin.arrow",
            primitive: DrawPrimitive::Arrow {
                start: CanvasLocalPt { x: 25.0, y: 30.0 },
                end: CanvasLocalPt { x: 55.0, y: 30.0 },
                color: [255, 0, 0, 255],
                stroke_px: 4.0,
                style: ArrowStyle::Single,
            },
        },
    ];
    let (w, h, out) = export_selection_rgba(&snap, sel, &items, &SelectionShape::Rect, None, 1.0);
    assert_eq!((w, h), (60, 60));

    let p00 = &out[0..3];
    let p55 = &out[((5 * 60 + 5) * 4)..((5 * 60 + 5) * 4 + 3)];
    assert_eq!(p00, p55);

    let has_red_arrow_pixel = (27..=33).any(|y| {
        (32..=50).any(|x| {
            let idx = (y * 60 + x) * 4;
            out[idx] > 210 && out[idx + 1] < 40 && out[idx + 2] < 40
        })
    });
    assert!(has_red_arrow_pixel, "expected hand-drawn red arrow fill");
}

#[test]
fn export_applies_shape_text_callout_and_emoji_annotations() {
    let mut snap = test_snapshot(200, 160);
    for px in snap.rgba.as_chunks_mut::<4>().0.iter_mut() {
        px[0] = 20;
        px[1] = 22;
        px[2] = 26;
        px[3] = 255;
    }
    let sel = PhysicalRect {
        x: 0,
        y: 0,
        w: 200,
        h: 160,
    };
    let items = vec![
        AnnotationItem {
            id: 1,
            tool_id: "builtin.shape",
            primitive: DrawPrimitive::ShapeAnnotate {
                kind: AnnotateShapeKind::Ellipse,
                filled: false,
                x: 10.0,
                y: 10.0,
                w: 70.0,
                h: 50.0,
                color: ARROW_PALETTE[0],
                stroke_px: 4.0,
            },
        },
        AnnotationItem {
            id: 2,
            tool_id: "builtin.text",
            primitive: DrawPrimitive::TextSticker {
                pos: CanvasLocalPt { x: 18.0, y: 80.0 },
                text: "SNAP!".to_string(),
                color: ARROW_PALETTE[5],
                font_px: 24.0,
                style: TextStyle::Badge,
            },
        },
        AnnotationItem {
            id: 3,
            tool_id: "builtin.sticker",
            primitive: DrawPrimitive::CalloutSticker {
                center: CanvasLocalPt { x: 140.0, y: 40.0 },
                size_px: 44.0,
                kind: StickerKind::Exclamation,
                color: ARROW_PALETTE[2],
                pointer_angle: None,
            },
        },
        AnnotationItem {
            id: 4,
            tool_id: "builtin.sticker",
            primitive: DrawPrimitive::EmojiSticker {
                center: CanvasLocalPt { x: 145.0, y: 115.0 },
                size_px: 44.0,
                emoji: "🔥".to_string(),
            },
        },
    ];
    let (_, _, out) = export_selection_rgba(&snap, sel, &items, &SelectionShape::Rect, None, 1.0);
    // 炭黑字体 + 贴纸白边即使在纯深底 `(20,22,26)` 上也必须绘制高对比像素
    let bright_text_contour = (75..120).any(|y| {
        (12..110).any(|x| {
            let idx = (y * 200 + x) * 4;
            out[idx] > 200 && out[idx + 1] > 200 && out[idx + 2] > 200
        })
    });
    assert!(
        bright_text_contour,
        "black sticker text must keep white contour"
    );

    let yellow_badge = (25..55).any(|y| {
        (125..155).any(|x| {
            let idx = (y * 200 + x) * 4;
            out[idx] > 200 && out[idx + 1] > 160 && out[idx + 2] < 80
        })
    });
    assert!(yellow_badge, "callout sticker badge should render");
}

#[test]
fn loupe_pan_samples_offset_region_in_export() {
    let mut snap = test_snapshot(140, 100);
    for y in 0..100 {
        for x in 0..140 {
            let off = (y * 140 + x) * 4;
            // 左半纯红, 右半纯蓝
            if x < 60 {
                snap.rgba[off] = 240;
                snap.rgba[off + 1] = 20;
                snap.rgba[off + 2] = 20;
            } else {
                snap.rgba[off] = 20;
                snap.rgba[off + 1] = 40;
                snap.rgba[off + 2] = 240;
            }
            snap.rgba[off + 3] = 255;
        }
    }
    let sel = PhysicalRect {
        x: 0,
        y: 0,
        w: 140,
        h: 100,
    };
    let items = vec![AnnotationItem {
        id: 1,
        tool_id: "builtin.loupe",
        primitive: DrawPrimitive::MagnifierLoupe {
            // 镜框固定放在右侧蓝区 (100,50), 但内容采样点平移到左侧红区 (30,50)
            center: CanvasLocalPt { x: 100.0, y: 50.0 },
            sample_center: CanvasLocalPt { x: 30.0, y: 50.0 },
            radius_px: 20.0,
            zoom: 2.0,
            border_px: 3.0,
        },
    }];
    let (_, _, out) = export_selection_rgba(&snap, sel, &items, &SelectionShape::Rect, None, 1.0);
    let lens_center = (50 * 140 + 100) * 4;
    assert!(
        out[lens_center] > 200 && out[lens_center + 2] < 40,
        "loupe at right should render panned red content from sample_center, got {:?}",
        &out[lens_center..lens_center + 3]
    );
}

#[test]
fn export_applies_spotlight_loupe_three_tier_dimming() {
    let mut snap = test_snapshot(120, 120);
    for px in snap.rgba.as_chunks_mut::<4>().0.iter_mut() {
        px[0] = 200;
        px[1] = 200;
        px[2] = 200;
        px[3] = 255;
    }
    let sel = PhysicalRect {
        x: 10,
        y: 10,
        w: 100,
        h: 100,
    };
    let items = vec![AnnotationItem {
        id: 1,
        tool_id: "builtin.loupe",
        primitive: DrawPrimitive::MagnifierLoupe {
            center: CanvasLocalPt { x: 50.0, y: 50.0 },
            sample_center: CanvasLocalPt { x: 50.0, y: 50.0 },
            radius_px: 20.0,
            zoom: 2.0,
            border_px: 3.0,
        },
    }];
    let (_, _, out) = export_selection_rgba(&snap, sel, &items, &SelectionShape::Rect, None, 1.0);

    let corner_r = out[0];
    assert!(
        (138..=148).contains(&corner_r),
        "expected ~143, got {corner_r}"
    );

    let center_idx = (50 * 100 + 50) * 4;
    assert!(
        (195..=205).contains(&out[center_idx]),
        "expected ~200 inside loupe, got {}",
        out[center_idx]
    );
}

#[test]
fn export_applies_spotlight_highlight_without_zoom() {
    let mut snap = test_snapshot(120, 120);
    for px in snap.rgba.as_chunks_mut::<4>().0.iter_mut() {
        px[0] = 200;
        px[1] = 200;
        px[2] = 200;
        px[3] = 255;
    }
    let sel = PhysicalRect {
        x: 10,
        y: 10,
        w: 100,
        h: 100,
    };
    let items = vec![AnnotationItem {
        id: 1,
        tool_id: "builtin.highlight",
        primitive: DrawPrimitive::SpotlightHighlight {
            x: 30.0,
            y: 30.0,
            w: 40.0,
            h: 40.0,
            corner_radius_px: 0.0,
            dim_alpha: 136,
            show_outline: false,
            outline_color: [255, 255, 255, 255],
            outline_width_px: 3.0,
        },
    }];
    let (_, _, out) = export_selection_rgba(&snap, sel, &items, &SelectionShape::Rect, None, 1.0);
    assert!(out[0] < 110, "outside should dim, got {}", out[0]);
    let inside_idx = (50 * 100 + 50) * 4;
    assert_eq!(out[inside_idx], 200);
    // 默认无描边: 边界像素平滑过渡, 不得出现 > 200 的白边高亮轮廓
    let edge_idx = (50 * 100 + 30) * 4;
    assert!(
        out[edge_idx] <= 200,
        "outline off should never brighten boundary, got {}",
        out[edge_idx]
    );

    let outlined = vec![AnnotationItem {
        id: 2,
        tool_id: "builtin.highlight",
        primitive: DrawPrimitive::SpotlightHighlight {
            x: 30.0,
            y: 30.0,
            w: 40.0,
            h: 40.0,
            corner_radius_px: 0.0,
            dim_alpha: 136,
            show_outline: true,
            outline_color: [255, 255, 255, 255],
            outline_width_px: 3.0,
        },
    }];
    let (_, _, out_rim) =
        export_selection_rgba(&snap, sel, &outlined, &SelectionShape::Rect, None, 1.0);
    assert!(
        out_rim[edge_idx] > 200,
        "outline on should draw crisp border, got {}",
        out_rim[edge_idx]
    );

    let colored_outlined = vec![AnnotationItem {
        id: 3,
        tool_id: "builtin.highlight",
        primitive: DrawPrimitive::SpotlightHighlight {
            x: 30.0,
            y: 30.0,
            w: 40.0,
            h: 40.0,
            corner_radius_px: 0.0,
            dim_alpha: 136,
            show_outline: true,
            outline_color: ARROW_PALETTE[3],
            outline_width_px: 4.0,
        },
    }];
    let (_, _, out_green) = export_selection_rgba(
        &snap,
        sel,
        &colored_outlined,
        &SelectionShape::Rect,
        None,
        1.0,
    );
    assert_eq!(
        [
            out_green[edge_idx],
            out_green[edge_idx + 1],
            out_green[edge_idx + 2]
        ],
        [
            ARROW_PALETTE[3][0],
            ARROW_PALETTE[3][1],
            ARROW_PALETTE[3][2]
        ],
        "outline must render selected custom color"
    );
}

#[test]
fn export_nonrect_cloud_and_stamp_produce_transparent_png() {
    let snap = test_snapshot(160, 120);
    let sel = PhysicalRect {
        x: 10,
        y: 10,
        w: 120,
        h: 90,
    };
    for shape in [
        SelectionShape::Cloud,
        SelectionShape::Stamp,
        SelectionShape::RoundedRect,
        SelectionShape::Ellipse,
        SelectionShape::Text("AI".to_string()),
    ] {
        let (w, h, out) = export_selection_rgba(&snap, sel, &[], &shape, None, 1.0);
        assert_eq!((w, h), (120, 90));
        let center_alpha = out[((45 * 120 + 60) * 4) + 3];
        assert!(
            out[3] < 200,
            "expected transparent corner pixel for shape {shape:?}, got alpha {}",
            out[3]
        );
        assert!(
            center_alpha > 0 || matches!(shape, SelectionShape::Text(_)),
            "expected opaque center for {shape:?}"
        );
    }
}

#[test]
fn export_applies_captured_cursor_when_present() {
    let mut snap = test_snapshot(120, 120);
    for px in snap.rgba.as_chunks_mut::<4>().0.iter_mut() {
        px[0] = 128;
        px[1] = 128;
        px[2] = 128;
        px[3] = 255;
    }
    let sel = PhysicalRect {
        x: 10,
        y: 10,
        w: 100,
        h: 100,
    };
    let (_, _, out) = export_selection_rgba(
        &snap,
        sel,
        &[],
        &SelectionShape::Rect,
        Some(CanvasLocalPt { x: 40.0, y: 40.0 }),
        1.0,
    );
    // 光标尖端附近应写入深色指针像素 (远离处保持 128)
    let tip = (44 * 100 + 42) * 4;
    assert!(out[tip] < 60, "expected dark cursor fill, got {}", out[tip]);
    assert_eq!(out[0], 128);
}

#[test]
fn render_visual_audit_samples_when_requested() {
    if std::env::var_os("SNAP_VISUAL_AUDIT").is_none() {
        return;
    }
    let (w, h, scale) = (1400_u32, 900_u32, 2.0_f64);
    let mut rgba = vec![0_u8; (w as usize) * (h as usize) * 4];
    for y in 0..h {
        for x in 0..w {
            let idx = ((y as usize) * (w as usize) + (x as usize)) * 4;
            let (r, g, b) = if x < 420 {
                if y < 64 {
                    (236, 238, 242)
                } else {
                    (246, 247, 250)
                }
            } else {
                let band = (y / 38) % 6 == 0 && (x % 420) > 36 && (x % 420) < 340;
                if band {
                    (56, 189, 248)
                } else if (y / 38) % 2 == 0 && (x % 18) < 10 && x > 480 && x < 1260 {
                    (212, 216, 224)
                } else {
                    (22, 24, 29)
                }
            };
            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = 255;
        }
    }
    let snap = MonitorSnapshot {
        meta: MonitorMeta {
            display_id: 1,
            name: "Built-in".to_string(),
            is_primary: true,
            is_builtin: true,
            safe_area_top_pt: 37.0,
            physical_corner_radius_pt: 22.0,
            origin_logical: LogicalPt { x: 0.0, y: 0.0 },
            width_logical: f64::from(w) / scale,
            height_logical: f64::from(h) / scale,
            scale_factor: scale,
            width_px: w,
            height_px: h,
        },
        rgba,
    };
    let cache = MonitorCanvasCache::from_snapshot(&snap);
    let mut buf = vec![0_u32; (w as usize) * (h as usize)];
    let mut scratch = OverlayScratch::default();

    let write_buf = |name: &str, buf: &[u32]| {
        let mut out = vec![0_u8; buf.len() * 4];
        for (dst, &px) in out.as_chunks_mut::<4>().0.iter_mut().zip(buf.iter()) {
            dst[0] = ((px >> 16) & 0xff) as u8;
            dst[1] = ((px >> 8) & 0xff) as u8;
            dst[2] = (px & 0xff) as u8;
            dst[3] = 255;
        }
        let img = image::RgbaImage::from_raw(w, h, out).unwrap();
        img.save(format!("/tmp/snap-audit-{name}.png")).unwrap();
    };

    let enabled = EnabledToolbarTools::default();

    let hover_state = OverlayRenderState {
        locale: Locale::ZhCn,
        is_live_preview: false,
        is_hovering: true,
        show_crosshair: true,
        show_magnifier: true,
        magnifier_focus: None,
        magnifier_zoom_idx: 1,
        show_tooltip: false,
        show_hover_settings_hint: true,
        show_shortcut_hud: true,
        snap_detect_mode: SnapDetectMode::Window,
        ax_trusted: true,
        captured_cursor_px: Some(PhysicalPx { x: 300, y: 180 }),
        history_indicator: None,
        snapped_window: Some(PhysicalRect {
            x: 60,
            y: 80,
            w: 340,
            h: 680,
        }),
        snapped_app_name: Some("访达"),
        selection: None,
        selection_shape: &SelectionShape::Rect,
        shape_text_editing: false,
        cursor_px: Some(PhysicalPx { x: 240, y: 310 }),
        scale,
        display_corner_radius_pt: 22.0,
        safe_area_top_pt: 37.0,
        items: &[],
        selected_ids: &[],
        marquee_local: None,
        preview: &[],
        active_tool: None,
        can_undo: false,
        can_redo: false,
        arrow_style: ArrowStyle::Single,
        arrow_color_idx: 0,
        arrow_width_idx: Some(1),
        arrow_stroke_pt: 4.5,
        shape_kind_box: AnnotateShapeKind::Rect,
        shape_color_idx: 0,
        shape_width_idx: Some(1),
        shape_stroke_pt: 4.5,
        text_color_idx: 0,
        text_size_idx: Some(1),
        text_font_pt: 24.0,
        text_style: TextStyle::Badge,
        active_text_edit: None,
        active_text_preedit: None,
        editing_text_item_id: None,
        sticker_kind: StickerKind::Exclamation,
        sticker_color_idx: 0,
        sticker_pointer_mode: true,
        emoji_selected: "🔥",
        emoji_size_idx: Some(1),
        emoji_size_pt: 44.0,
        emoji_search_query: "",
        emoji_search_preedit: "",
        emoji_search_focused: false,
        emoji_picker_open: false,
        mosaic_mode: MosaicMode::Rect,
        mosaic_block_idx: Some(1),
        mosaic_block_pt: 10,
        mosaic_brush_radius_pt: 18.0,
        highlight_rounded: true,
        highlight_corner_radius_pt: 8.0,
        highlight_outline: false,
        highlight_outline_color_idx: 0,
        highlight_outline_width_idx: Some(1),
        highlight_outline_width_pt: HIGHLIGHT_OUTLINE_WIDTHS[1],
        highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
        loupe_drag_mode: LoupeDragMode::Lens,
        loupe_zoom_idx: Some(1),
        loupe_zoom: 2.2,
        loupe_radius_pt: 54.0,
        loupe_border_idx: Some(1),
        loupe_border_pt: 3.2,
        shape_filled: false,
        marker_style: MarkerStyle::Highlight,
        marker_color_idx: 0,
        marker_width_idx: Some(1),
        marker_width_pt: MARKER_WIDTHS[1],
        marker_text_snap: true,
        marker_hover_line: None,
        counter_next_number: 1,
        counter_color_idx: 1,
        counter_size_idx: Some(1),
        backdrop_style: BackdropStyle::None,
        backdrop_padding_pt: 36.0,
        backdrop_corner_radius_pt: 14.0,
        aspect_preset: AspectRatioPreset::Freeform,
        aspect_menu_open: false,
        aspect_editing_w: false,
        aspect_editing_h: false,
        aspect_width_input: "",
        aspect_height_input: "",
        external_names: &[],
        hovered_toolbar: Some(ToolbarHit::HoverSettings),
        toolbar: &ToolbarLayout::default(),
    };
    render_overlay_frame(&mut buf, &cache, &hover_state, &mut scratch);
    write_buf("hover", &buf);

    let sel = PhysicalRect {
        x: 320,
        y: 120,
        w: 860,
        h: 520,
    };
    let tb_arrow = ToolbarLayout::compute(
        sel,
        w,
        h,
        scale,
        Some(ActiveTool::Arrow),
        enabled,
        Locale::ZhCn,
    );
    let items_arrow = vec![
        AnnotationItem {
            id: 1,
            tool_id: "builtin.arrow",
            primitive: DrawPrimitive::Arrow {
                start: CanvasLocalPt { x: 140.0, y: 380.0 },
                end: CanvasLocalPt { x: 560.0, y: 160.0 },
                color: ARROW_PALETTE[0],
                stroke_px: 12.0,
                style: ArrowStyle::Single,
            },
        },
        AnnotationItem {
            id: 2,
            tool_id: "builtin.arrow",
            primitive: DrawPrimitive::Arrow {
                start: CanvasLocalPt { x: 590.0, y: 400.0 },
                end: CanvasLocalPt { x: 430.0, y: 290.0 },
                color: ARROW_PALETTE[4],
                stroke_px: 8.5,
                style: ArrowStyle::Single,
            },
        },
    ];
    let arrow_state = OverlayRenderState {
        locale: Locale::ZhCn,
        is_live_preview: false,
        is_hovering: false,
        show_crosshair: false,
        show_magnifier: false,
        magnifier_focus: None,
        magnifier_zoom_idx: 1,
        show_tooltip: true,
        show_hover_settings_hint: false,
        show_shortcut_hud: false,
        snap_detect_mode: SnapDetectMode::Window,
        ax_trusted: false,
        captured_cursor_px: None,
        history_indicator: None,
        snapped_window: None,
        snapped_app_name: None,
        selection: Some(sel),
        selection_shape: &SelectionShape::Rect,
        shape_text_editing: false,
        cursor_px: Some(PhysicalPx { x: 700, y: 360 }),
        scale,
        display_corner_radius_pt: 0.0,
        safe_area_top_pt: 0.0,
        items: &items_arrow,
        selected_ids: &[1],
        marquee_local: None,
        preview: &[],
        active_tool: Some(ActiveTool::Arrow),
        can_undo: true,
        can_redo: false,
        arrow_style: ArrowStyle::Single,
        arrow_color_idx: 0,
        arrow_width_idx: None,
        arrow_stroke_pt: 6.0,
        shape_kind_box: AnnotateShapeKind::Rect,
        shape_color_idx: 0,
        shape_width_idx: Some(1),
        shape_stroke_pt: 4.5,
        text_color_idx: 0,
        text_size_idx: Some(1),
        text_font_pt: 24.0,
        text_style: TextStyle::Badge,
        active_text_edit: None,
        active_text_preedit: None,
        editing_text_item_id: None,
        sticker_kind: StickerKind::Exclamation,
        sticker_color_idx: 0,
        sticker_pointer_mode: true,
        emoji_selected: "🔥",
        emoji_size_idx: Some(1),
        emoji_size_pt: 44.0,
        emoji_search_query: "",
        emoji_search_preedit: "",
        emoji_search_focused: false,
        emoji_picker_open: false,
        mosaic_mode: MosaicMode::Rect,
        mosaic_block_idx: Some(1),
        mosaic_block_pt: 10,
        mosaic_brush_radius_pt: 18.0,
        highlight_rounded: true,
        highlight_corner_radius_pt: 8.0,
        highlight_outline: false,
        highlight_outline_color_idx: 0,
        highlight_outline_width_idx: Some(1),
        highlight_outline_width_pt: HIGHLIGHT_OUTLINE_WIDTHS[1],
        highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
        loupe_drag_mode: LoupeDragMode::Lens,
        loupe_zoom_idx: Some(1),
        loupe_zoom: 2.2,
        loupe_radius_pt: 54.0,
        loupe_border_idx: Some(1),
        loupe_border_pt: 3.2,
        shape_filled: false,
        marker_style: MarkerStyle::Highlight,
        marker_color_idx: 0,
        marker_width_idx: Some(1),
        marker_width_pt: MARKER_WIDTHS[1],
        marker_text_snap: true,
        marker_hover_line: None,
        counter_next_number: 1,
        counter_color_idx: 1,
        counter_size_idx: Some(1),
        backdrop_style: BackdropStyle::None,
        backdrop_padding_pt: 36.0,
        backdrop_corner_radius_pt: 14.0,
        aspect_preset: AspectRatioPreset::Freeform,
        aspect_menu_open: false,
        aspect_editing_w: false,
        aspect_editing_h: false,
        aspect_width_input: "",
        aspect_height_input: "",
        external_names: &[],
        hovered_toolbar: Some(ToolbarHit::Button(ToolbarButton::Undo)),
        toolbar: &tb_arrow,
    };
    render_overlay_frame(&mut buf, &cache, &arrow_state, &mut scratch);
    write_buf("arrow", &buf);

    let tb_mosaic = ToolbarLayout::compute(
        sel,
        w,
        h,
        scale,
        Some(ActiveTool::Mosaic),
        enabled,
        Locale::ZhCn,
    );
    let preview_mosaic = vec![DrawPrimitive::PixelateRect {
        x: 180.0,
        y: 120.0,
        w: 420.0,
        h: 160.0,
        block_px: 20,
    }];
    let mosaic_state = OverlayRenderState {
        locale: Locale::ZhCn,
        is_live_preview: false,
        is_hovering: false,
        show_crosshair: false,
        show_magnifier: false,
        magnifier_focus: None,
        magnifier_zoom_idx: 1,
        show_tooltip: true,
        show_hover_settings_hint: false,
        show_shortcut_hud: false,
        snap_detect_mode: SnapDetectMode::Window,
        ax_trusted: false,
        captured_cursor_px: None,
        history_indicator: None,
        snapped_window: None,
        snapped_app_name: None,
        selection: Some(sel),
        selection_shape: &SelectionShape::Rect,
        shape_text_editing: false,
        cursor_px: Some(PhysicalPx { x: 640, y: 390 }),
        scale,
        display_corner_radius_pt: 0.0,
        safe_area_top_pt: 0.0,
        items: &[],
        selected_ids: &[],
        marquee_local: None,
        preview: &preview_mosaic,
        active_tool: Some(ActiveTool::Mosaic),
        can_undo: false,
        can_redo: false,
        arrow_style: ArrowStyle::Single,
        arrow_color_idx: 0,
        arrow_width_idx: Some(1),
        arrow_stroke_pt: 4.5,
        shape_kind_box: AnnotateShapeKind::Rect,
        shape_color_idx: 0,
        shape_width_idx: Some(1),
        shape_stroke_pt: 4.5,
        text_color_idx: 0,
        text_size_idx: Some(1),
        text_font_pt: 24.0,
        text_style: TextStyle::Badge,
        active_text_edit: None,
        active_text_preedit: None,
        editing_text_item_id: None,
        sticker_kind: StickerKind::Exclamation,
        sticker_color_idx: 0,
        sticker_pointer_mode: true,
        emoji_selected: "🔥",
        emoji_size_idx: Some(1),
        emoji_size_pt: 44.0,
        emoji_search_query: "",
        emoji_search_preedit: "",
        emoji_search_focused: false,
        emoji_picker_open: false,
        mosaic_mode: MosaicMode::Brush,
        mosaic_block_idx: None,
        mosaic_block_pt: 10,
        mosaic_brush_radius_pt: 26.0,
        highlight_rounded: true,
        highlight_corner_radius_pt: 8.0,
        highlight_outline: false,
        highlight_outline_color_idx: 0,
        highlight_outline_width_idx: Some(1),
        highlight_outline_width_pt: HIGHLIGHT_OUTLINE_WIDTHS[1],
        highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
        loupe_drag_mode: LoupeDragMode::Lens,
        loupe_zoom_idx: Some(1),
        loupe_zoom: 2.2,
        loupe_radius_pt: 54.0,
        loupe_border_idx: Some(1),
        loupe_border_pt: 3.2,
        shape_filled: false,
        marker_style: MarkerStyle::Highlight,
        marker_color_idx: 0,
        marker_width_idx: Some(1),
        marker_width_pt: MARKER_WIDTHS[1],
        marker_text_snap: true,
        marker_hover_line: None,
        counter_next_number: 1,
        counter_color_idx: 1,
        counter_size_idx: Some(1),
        backdrop_style: BackdropStyle::None,
        backdrop_padding_pt: 36.0,
        backdrop_corner_radius_pt: 14.0,
        aspect_preset: AspectRatioPreset::Freeform,
        aspect_menu_open: false,
        aspect_editing_w: false,
        aspect_editing_h: false,
        aspect_width_input: "",
        aspect_height_input: "",
        external_names: &[],
        hovered_toolbar: Some(ToolbarHit::MosaicFreeSize),
        toolbar: &tb_mosaic,
    };
    render_overlay_frame(&mut buf, &cache, &mosaic_state, &mut scratch);
    write_buf("mosaic", &buf);

    let tb_highlight = ToolbarLayout::compute(
        sel,
        w,
        h,
        scale,
        Some(ActiveTool::Highlight),
        enabled,
        Locale::ZhCn,
    );
    let items_hl = vec![AnnotationItem {
        id: 1,
        tool_id: "builtin.highlight",
        primitive: DrawPrimitive::SpotlightHighlight {
            x: 160.0,
            y: 120.0,
            w: 380.0,
            h: 220.0,
            corner_radius_px: 16.0,
            dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
            show_outline: false,
            outline_color: [255, 255, 255, 255],
            outline_width_px: 3.0,
        },
    }];
    let preview_hl = vec![DrawPrimitive::SpotlightHighlight {
        x: 560.0,
        y: 200.0,
        w: 220.0,
        h: 160.0,
        corner_radius_px: 16.0,
        dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
        show_outline: false,
        outline_color: [255, 255, 255, 255],
        outline_width_px: 3.0,
    }];
    let hl_state = OverlayRenderState {
        locale: Locale::ZhCn,
        is_live_preview: false,
        is_hovering: false,
        show_crosshair: false,
        show_magnifier: false,
        magnifier_focus: None,
        magnifier_zoom_idx: 1,
        show_tooltip: true,
        show_hover_settings_hint: false,
        show_shortcut_hud: false,
        snap_detect_mode: SnapDetectMode::Window,
        ax_trusted: false,
        captured_cursor_px: None,
        history_indicator: None,
        snapped_window: None,
        snapped_app_name: None,
        selection: Some(sel),
        selection_shape: &SelectionShape::Rect,
        shape_text_editing: false,
        cursor_px: Some(PhysicalPx { x: 680, y: 280 }),
        scale,
        display_corner_radius_pt: 0.0,
        safe_area_top_pt: 0.0,
        items: &items_hl,
        selected_ids: &[],
        marquee_local: None,
        preview: &preview_hl,
        active_tool: Some(ActiveTool::Highlight),
        can_undo: true,
        can_redo: false,
        arrow_style: ArrowStyle::Single,
        arrow_color_idx: 0,
        arrow_width_idx: Some(1),
        arrow_stroke_pt: 4.5,
        shape_kind_box: AnnotateShapeKind::Rect,
        shape_color_idx: 0,
        shape_width_idx: Some(1),
        shape_stroke_pt: 4.5,
        text_color_idx: 0,
        text_size_idx: Some(1),
        text_font_pt: 24.0,
        text_style: TextStyle::Badge,
        active_text_edit: None,
        active_text_preedit: None,
        editing_text_item_id: None,
        sticker_kind: StickerKind::Exclamation,
        sticker_color_idx: 0,
        sticker_pointer_mode: true,
        emoji_selected: "🔥",
        emoji_size_idx: Some(1),
        emoji_size_pt: 44.0,
        emoji_search_query: "",
        emoji_search_preedit: "",
        emoji_search_focused: false,
        emoji_picker_open: false,
        mosaic_mode: MosaicMode::Rect,
        mosaic_block_idx: Some(1),
        mosaic_block_pt: 10,
        mosaic_brush_radius_pt: 18.0,
        highlight_rounded: true,
        highlight_corner_radius_pt: 8.0,
        highlight_outline: false,
        highlight_outline_color_idx: 0,
        highlight_outline_width_idx: Some(1),
        highlight_outline_width_pt: HIGHLIGHT_OUTLINE_WIDTHS[1],
        highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
        loupe_drag_mode: LoupeDragMode::Lens,
        loupe_zoom_idx: Some(1),
        loupe_zoom: 2.2,
        loupe_radius_pt: 54.0,
        loupe_border_idx: Some(1),
        loupe_border_pt: 3.2,
        shape_filled: false,
        marker_style: MarkerStyle::Highlight,
        marker_color_idx: 0,
        marker_width_idx: Some(1),
        marker_width_pt: MARKER_WIDTHS[1],
        marker_text_snap: true,
        marker_hover_line: None,
        counter_next_number: 1,
        counter_color_idx: 1,
        counter_size_idx: Some(1),
        backdrop_style: BackdropStyle::None,
        backdrop_padding_pt: 36.0,
        backdrop_corner_radius_pt: 14.0,
        aspect_preset: AspectRatioPreset::Freeform,
        aspect_menu_open: false,
        aspect_editing_w: false,
        aspect_editing_h: false,
        aspect_width_input: "",
        aspect_height_input: "",
        external_names: &[],
        hovered_toolbar: Some(ToolbarHit::HighlightDimPreset(1)),
        toolbar: &tb_highlight,
    };
    render_overlay_frame(&mut buf, &cache, &hl_state, &mut scratch);
    write_buf("highlight", &buf);

    let tb_loupe = ToolbarLayout::compute(
        sel,
        w,
        h,
        scale,
        Some(ActiveTool::Loupe),
        enabled,
        Locale::ZhCn,
    );
    let items_loupe = vec![AnnotationItem {
        id: 1,
        tool_id: "builtin.loupe",
        primitive: DrawPrimitive::MagnifierLoupe {
            center: CanvasLocalPt { x: 520.0, y: 260.0 },
            sample_center: CanvasLocalPt { x: 520.0, y: 260.0 },
            radius_px: 130.0,
            zoom: 2.2,
            border_px: 3.2,
        },
    }];
    let loupe_state = OverlayRenderState {
        locale: Locale::ZhCn,
        is_live_preview: false,
        is_hovering: false,
        show_crosshair: false,
        show_magnifier: false,
        magnifier_focus: None,
        magnifier_zoom_idx: 1,
        show_tooltip: false,
        show_hover_settings_hint: false,
        show_shortcut_hud: false,
        snap_detect_mode: SnapDetectMode::Window,
        ax_trusted: false,
        captured_cursor_px: None,
        history_indicator: None,
        snapped_window: None,
        snapped_app_name: None,
        selection: Some(sel),
        selection_shape: &SelectionShape::Rect,
        shape_text_editing: false,
        cursor_px: Some(PhysicalPx { x: 840, y: 380 }),
        scale,
        display_corner_radius_pt: 0.0,
        safe_area_top_pt: 0.0,
        items: &items_loupe,
        selected_ids: &[],
        marquee_local: None,
        preview: &[],
        active_tool: Some(ActiveTool::Loupe),
        can_undo: true,
        can_redo: false,
        arrow_style: ArrowStyle::Single,
        arrow_color_idx: 0,
        arrow_width_idx: Some(1),
        arrow_stroke_pt: 4.5,
        shape_kind_box: AnnotateShapeKind::Rect,
        shape_color_idx: 0,
        shape_width_idx: Some(1),
        shape_stroke_pt: 4.5,
        text_color_idx: 0,
        text_size_idx: Some(1),
        text_font_pt: 24.0,
        text_style: TextStyle::Badge,
        active_text_edit: None,
        active_text_preedit: None,
        editing_text_item_id: None,
        sticker_kind: StickerKind::Exclamation,
        sticker_color_idx: 0,
        sticker_pointer_mode: true,
        emoji_selected: "🔥",
        emoji_size_idx: Some(1),
        emoji_size_pt: 44.0,
        emoji_search_query: "",
        emoji_search_preedit: "",
        emoji_search_focused: false,
        emoji_picker_open: false,
        mosaic_mode: MosaicMode::Rect,
        mosaic_block_idx: Some(1),
        mosaic_block_pt: 10,
        mosaic_brush_radius_pt: 18.0,
        highlight_rounded: true,
        highlight_corner_radius_pt: 8.0,
        highlight_outline: false,
        highlight_outline_color_idx: 0,
        highlight_outline_width_idx: Some(1),
        highlight_outline_width_pt: HIGHLIGHT_OUTLINE_WIDTHS[1],
        highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
        loupe_drag_mode: LoupeDragMode::Lens,
        loupe_zoom_idx: Some(1),
        loupe_zoom: 2.2,
        loupe_radius_pt: 65.0,
        loupe_border_idx: Some(1),
        loupe_border_pt: 3.2,
        shape_filled: false,
        marker_style: MarkerStyle::Highlight,
        marker_color_idx: 0,
        marker_width_idx: Some(1),
        marker_width_pt: MARKER_WIDTHS[1],
        marker_text_snap: true,
        marker_hover_line: None,
        counter_next_number: 1,
        counter_color_idx: 1,
        counter_size_idx: Some(1),
        backdrop_style: BackdropStyle::None,
        backdrop_padding_pt: 36.0,
        backdrop_corner_radius_pt: 14.0,
        aspect_preset: AspectRatioPreset::Freeform,
        aspect_menu_open: false,
        aspect_editing_w: false,
        aspect_editing_h: false,
        aspect_width_input: "",
        aspect_height_input: "",
        external_names: &[],
        hovered_toolbar: None,
        toolbar: &tb_loupe,
    };
    render_overlay_frame(&mut buf, &cache, &loupe_state, &mut scratch);
    write_buf("loupe", &buf);

    let tb_shape = ToolbarLayout::compute(
        sel,
        w,
        h,
        scale,
        Some(ActiveTool::Shape),
        enabled,
        Locale::ZhCn,
    );
    let cloud_state = OverlayRenderState {
        locale: Locale::ZhCn,
        is_live_preview: false,
        is_hovering: false,
        show_crosshair: false,
        show_magnifier: false,
        magnifier_focus: None,
        magnifier_zoom_idx: 1,
        show_tooltip: true,
        show_hover_settings_hint: false,
        show_shortcut_hud: false,
        snap_detect_mode: SnapDetectMode::Window,
        ax_trusted: false,
        captured_cursor_px: None,
        history_indicator: None,
        snapped_window: None,
        snapped_app_name: None,
        selection: Some(sel),
        selection_shape: &SelectionShape::Cloud,
        shape_text_editing: false,
        cursor_px: Some(PhysicalPx { x: 760, y: 360 }),
        scale,
        display_corner_radius_pt: 0.0,
        safe_area_top_pt: 0.0,
        items: &[],
        selected_ids: &[],
        marquee_local: None,
        preview: &[],
        active_tool: Some(ActiveTool::Shape),
        can_undo: false,
        can_redo: false,
        arrow_style: ArrowStyle::Single,
        arrow_color_idx: 0,
        arrow_width_idx: Some(1),
        arrow_stroke_pt: 4.5,
        shape_kind_box: AnnotateShapeKind::Rect,
        shape_color_idx: 0,
        shape_width_idx: Some(1),
        shape_stroke_pt: 4.5,
        text_color_idx: 0,
        text_size_idx: Some(1),
        text_font_pt: 24.0,
        text_style: TextStyle::Badge,
        active_text_edit: None,
        active_text_preedit: None,
        editing_text_item_id: None,
        sticker_kind: StickerKind::Exclamation,
        sticker_color_idx: 0,
        sticker_pointer_mode: true,
        emoji_selected: "🔥",
        emoji_size_idx: Some(1),
        emoji_size_pt: 44.0,
        emoji_search_query: "",
        emoji_search_preedit: "",
        emoji_search_focused: false,
        emoji_picker_open: false,
        mosaic_mode: MosaicMode::Rect,
        mosaic_block_idx: Some(1),
        mosaic_block_pt: 10,
        mosaic_brush_radius_pt: 18.0,
        highlight_rounded: true,
        highlight_corner_radius_pt: 8.0,
        highlight_outline: false,
        highlight_outline_color_idx: 0,
        highlight_outline_width_idx: Some(1),
        highlight_outline_width_pt: HIGHLIGHT_OUTLINE_WIDTHS[1],
        highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
        loupe_drag_mode: LoupeDragMode::Lens,
        loupe_zoom_idx: Some(1),
        loupe_zoom: 2.2,
        loupe_radius_pt: 54.0,
        loupe_border_idx: Some(1),
        loupe_border_pt: 3.2,
        shape_filled: false,
        marker_style: MarkerStyle::Highlight,
        marker_color_idx: 0,
        marker_width_idx: Some(1),
        marker_width_pt: MARKER_WIDTHS[1],
        marker_text_snap: true,
        marker_hover_line: None,
        counter_next_number: 1,
        counter_color_idx: 1,
        counter_size_idx: Some(1),
        backdrop_style: BackdropStyle::None,
        backdrop_padding_pt: 36.0,
        backdrop_corner_radius_pt: 14.0,
        aspect_preset: AspectRatioPreset::Freeform,
        aspect_menu_open: false,
        aspect_editing_w: false,
        aspect_editing_h: false,
        aspect_width_input: "",
        aspect_height_input: "",
        external_names: &[],
        hovered_toolbar: Some(ToolbarHit::ShapeKind(3)),
        toolbar: &tb_shape,
    };
    render_overlay_frame(&mut buf, &cache, &cloud_state, &mut scratch);
    write_buf("cloud_stamp", &buf);

    let max_win_state = OverlayRenderState {
        locale: Locale::ZhCn,
        is_live_preview: false,
        is_hovering: true,
        show_crosshair: false,
        show_magnifier: false,
        magnifier_focus: None,
        magnifier_zoom_idx: 1,
        show_tooltip: false,
        show_hover_settings_hint: false,
        show_shortcut_hud: false,
        snap_detect_mode: SnapDetectMode::Window,
        ax_trusted: true,
        captured_cursor_px: None,
        history_indicator: None,
        snapped_window: Some(PhysicalRect {
            x: 0,
            y: 74,
            w: 1400,
            h: 826,
        }),
        snapped_app_name: Some("Ghostty"),
        selection: None,
        selection_shape: &SelectionShape::Rect,
        shape_text_editing: false,
        cursor_px: Some(PhysicalPx { x: 700, y: 460 }),
        scale,
        display_corner_radius_pt: 22.0,
        safe_area_top_pt: 37.0,
        items: &[],
        selected_ids: &[],
        marquee_local: None,
        preview: &[],
        active_tool: None,
        can_undo: false,
        can_redo: false,
        arrow_style: ArrowStyle::Single,
        arrow_color_idx: 0,
        arrow_width_idx: Some(1),
        arrow_stroke_pt: 4.5,
        shape_kind_box: AnnotateShapeKind::Rect,
        shape_color_idx: 0,
        shape_width_idx: Some(1),
        shape_stroke_pt: 4.5,
        text_color_idx: 0,
        text_size_idx: Some(1),
        text_font_pt: 24.0,
        text_style: TextStyle::Badge,
        active_text_edit: None,
        active_text_preedit: None,
        editing_text_item_id: None,
        sticker_kind: StickerKind::Exclamation,
        sticker_color_idx: 0,
        sticker_pointer_mode: true,
        emoji_selected: "🔥",
        emoji_size_idx: Some(1),
        emoji_size_pt: 44.0,
        emoji_search_query: "",
        emoji_search_preedit: "",
        emoji_search_focused: false,
        emoji_picker_open: false,
        mosaic_mode: MosaicMode::Rect,
        mosaic_block_idx: Some(1),
        mosaic_block_pt: 10,
        mosaic_brush_radius_pt: 18.0,
        highlight_rounded: true,
        highlight_corner_radius_pt: 8.0,
        highlight_outline: false,
        highlight_outline_color_idx: 0,
        highlight_outline_width_idx: Some(1),
        highlight_outline_width_pt: HIGHLIGHT_OUTLINE_WIDTHS[1],
        highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
        loupe_drag_mode: LoupeDragMode::Lens,
        loupe_zoom_idx: Some(1),
        loupe_zoom: 2.2,
        loupe_radius_pt: 54.0,
        loupe_border_idx: Some(1),
        loupe_border_pt: 3.2,
        shape_filled: false,
        marker_style: MarkerStyle::Highlight,
        marker_color_idx: 0,
        marker_width_idx: Some(1),
        marker_width_pt: MARKER_WIDTHS[1],
        marker_text_snap: true,
        marker_hover_line: None,
        counter_next_number: 1,
        counter_color_idx: 1,
        counter_size_idx: Some(1),
        backdrop_style: BackdropStyle::None,
        backdrop_padding_pt: 36.0,
        backdrop_corner_radius_pt: 14.0,
        aspect_preset: AspectRatioPreset::Freeform,
        aspect_menu_open: false,
        aspect_editing_w: false,
        aspect_editing_h: false,
        aspect_width_input: "",
        aspect_height_input: "",
        external_names: &[],
        hovered_toolbar: None,
        toolbar: &ToolbarLayout::default(),
    };
    render_overlay_frame(&mut buf, &cache, &max_win_state, &mut scratch);
    write_buf("maximized", &buf);
}

#[test]
fn snap_highlight_adapts_corners_by_display_shape() {
    let mbp_max = PhysicalRect {
        x: 0,
        y: 74,
        w: 3024,
        h: 1890,
    };
    let mbp_geom = compute_snap_highlight_geometry(3024, 1964, mbp_max, 2.0, 19.0, 22.0, false)
        .expect("mbp geom");
    // 透出区四边严格 1:1 齐平零内缩 (无暗条、点击选区零跳变); 描边在触屏左/右/底三边内缩 3pt (6px) 并采用同心圆角 max(22-3, 19)*2 = 38px
    assert_eq!(mbp_geom.x1, 0);
    assert_eq!(mbp_geom.y1, 74);
    assert_eq!(mbp_geom.x2, 3024);
    assert_eq!(mbp_geom.y2, 1964);
    assert_eq!(mbp_geom.corner_radii, [38, 38, 44, 44]);
    assert_eq!(
        (
            mbp_geom.stroke_x1,
            mbp_geom.stroke_y1,
            mbp_geom.stroke_x2,
            mbp_geom.stroke_y2
        ),
        (6, 74, 3018, 1958)
    );
    assert_eq!(mbp_geom.stroke_corner_radii, [38, 38, 38, 38]);

    // 16" MBP "更多空间" (4128x2694 @2x, display_corner_radius_pt=32pt): 同心描边圆角 (32-3)*2 = 58px, 58+6 = 64px 完整留在玻璃圆角内
    let mbp16_max = PhysicalRect {
        x: 0,
        y: 95,
        w: 4128,
        h: 2599,
    };
    let mbp16_geom = compute_snap_highlight_geometry(4128, 2694, mbp16_max, 2.0, 19.0, 32.0, false)
        .expect("mbp16 geom");
    assert_eq!(
        (mbp16_geom.x1, mbp16_geom.y1, mbp16_geom.x2, mbp16_geom.y2),
        (0, 95, 4128, 2694)
    );
    assert_eq!(
        (
            mbp16_geom.stroke_x1,
            mbp16_geom.stroke_y1,
            mbp16_geom.stroke_x2,
            mbp16_geom.stroke_y2
        ),
        (6, 95, 4122, 2688)
    );
    assert_eq!(mbp16_geom.stroke_corner_radii, [38, 38, 58, 58]);

    let ext_max = PhysicalRect {
        x: 0,
        y: 25,
        w: 1920,
        h: 1055,
    };
    let ext_geom = compute_snap_highlight_geometry(1920, 1080, ext_max, 1.0, 10.0, 0.0, false)
        .expect("ext geom");
    // 外接直角方屏透出区四边 0px 内缩; 描边触屏左/右/底边内缩 3px 以完整显示白边+外阴影, 底角为 0px 直角
    assert_eq!(ext_geom.x1, 0);
    assert_eq!(ext_geom.y1, 25);
    assert_eq!(ext_geom.x2, 1920);
    assert_eq!(ext_geom.y2, 1080);
    assert_eq!(ext_geom.corner_radii, [10, 10, 0, 0]);
    assert_eq!(
        (
            ext_geom.stroke_x1,
            ext_geom.stroke_y1,
            ext_geom.stroke_x2,
            ext_geom.stroke_y2
        ),
        (3, 25, 1917, 1077)
    );
    assert_eq!(ext_geom.stroke_corner_radii, [10, 10, 0, 0]);

    // UI 元素吸附 (Tab) 使用紧凑 4pt 圆角且透出与描边均零内缩
    let el_rect = PhysicalRect {
        x: 100,
        y: 200,
        w: 240,
        h: 64,
    };
    let el_geom = compute_snap_highlight_geometry(3024, 1964, el_rect, 2.0, 4.0, 22.0, true)
        .expect("element geom");
    assert_eq!(
        (el_geom.x1, el_geom.y1, el_geom.x2, el_geom.y2),
        (100, 200, 340, 264)
    );
    assert_eq!(el_geom.corner_radii, [8, 8, 8, 8]);
    assert_eq!(el_geom.stroke_corner_radii, [8, 8, 8, 8]);
}

#[test]
fn hover_settings_pill_clears_rounded_display_bezel_and_border() {
    let rounded = compute_hover_settings_rect(Locale::ZhCn, 4128, 2694, 2.0, 32.0, true)
        .expect("rounded pill");
    let right_gap_rounded = 4128 - (rounded.x + rounded.w as i32);
    let bottom_gap_rounded = 2694 - (rounded.y + rounded.h as i32);
    // 32pt 圆角屏: margin_x = (32+8)*2 = 80px, margin_y = round((32*0.55+6)*2) = 47px, 彻底避开圆角玻璃与高亮白边
    assert_eq!(right_gap_rounded, 80);
    assert_eq!(bottom_gap_rounded, 47);

    let flat =
        compute_hover_settings_rect(Locale::ZhCn, 1920, 1080, 1.0, 0.0, true).expect("flat pill");
    assert_eq!(1920 - (flat.x + flat.w as i32), 16);
    assert_eq!(1080 - (flat.y + flat.h as i32), 14);
}

#[test]
fn emoji_picker_layout_exposes_search_categories_and_scroll_grid() {
    let sel = PhysicalRect {
        x: 320,
        y: 120,
        w: 800,
        h: 480,
    };
    let layout = ToolbarLayout::compute_with_extras(
        sel,
        1920,
        1080,
        2.0,
        Some(ActiveTool::Emoji),
        EnabledToolbarTools::default(),
        Locale::ZhCn,
        EmojiPickerLayoutParams {
            open: true,
            group_idx: 0,
            scroll_row: 1,
            query: "火",
            anchor_rect: None,
        },
        AspectBarParams::default(),
        false,
    );
    let ep = layout.emoji_picker.as_ref().expect("emoji picker layout");
    let pop = ep.popover_rect.expect("popover rect");
    assert!(pop.w > 200 && pop.h > 200);
    assert!(!ep.visible_emojis.is_empty());
    assert!(ep.visible_emojis.contains(&"🔥"));
    assert!(ep.boxes.iter().any(|b| b.hit == ToolbarHit::EmojiSearchBox));
    assert!(ep.boxes.iter().any(|b| b.hit == ToolbarHit::EmojiGroup(0)));
    let item_box = ep
        .boxes
        .iter()
        .find(|b| matches!(b.hit, ToolbarHit::EmojiPickerItem(0)))
        .expect("first emoji grid item");
    let pt = PhysicalPx {
        x: item_box.rect.x + 4,
        y: item_box.rect.y + 4,
    };
    assert_eq!(layout.hit_test(pt), Some(ToolbarHit::EmojiPickerItem(0)));
    assert_eq!(
        layout.hit_test_box(pt).map(|b| b.hit),
        Some(ToolbarHit::EmojiPickerItem(0))
    );
    let group_box = ep
        .boxes
        .iter()
        .find(|b| matches!(b.hit, ToolbarHit::EmojiGroup(2)))
        .expect("third emoji group");
    assert_eq!(
        layout
            .hit_test_box(PhysicalPx {
                x: group_box.rect.x + 2,
                y: group_box.rect.y + 2,
            })
            .map(|b| b.hit),
        Some(ToolbarHit::EmojiGroup(2))
    );
    // 弹窗边缘空白区命中 PanelBackground, 不穿透到底层画布
    assert_eq!(
        layout
            .hit_test_box(PhysicalPx {
                x: pop.x + 2,
                y: pop.y + 2,
            })
            .map(|b| b.hit),
        Some(ToolbarHit::PanelBackground)
    );

    // 打开 Emoji 选择器时, 悬停表情格或主工具栏按钮的 Tooltip 均不得覆盖弹窗本体
    let base_state = OverlayRenderState {
        locale: Locale::ZhCn,
        is_live_preview: false,
        is_hovering: false,
        show_crosshair: false,
        show_magnifier: false,
        magnifier_focus: None,
        magnifier_zoom_idx: 0,
        show_tooltip: true,
        show_hover_settings_hint: false,
        show_shortcut_hud: false,
        snap_detect_mode: SnapDetectMode::Window,
        ax_trusted: true,
        captured_cursor_px: None,
        history_indicator: None,
        snapped_window: None,
        snapped_app_name: None,
        selection: Some(sel),
        selection_shape: &SelectionShape::Rect,
        shape_text_editing: false,
        cursor_px: None,
        scale: 2.0,
        display_corner_radius_pt: 0.0,
        safe_area_top_pt: 0.0,
        items: &[],
        selected_ids: &[],
        marquee_local: None,
        preview: &[],
        active_tool: Some(ActiveTool::Emoji),
        can_undo: false,
        can_redo: false,
        arrow_style: ArrowStyle::Single,
        arrow_color_idx: 0,
        arrow_width_idx: Some(1),
        arrow_stroke_pt: ARROW_WIDTHS[1],
        shape_kind_box: AnnotateShapeKind::Rect,
        shape_color_idx: 0,
        shape_width_idx: Some(1),
        shape_stroke_pt: ARROW_WIDTHS[1],
        text_color_idx: 0,
        text_size_idx: Some(1),
        text_font_pt: 24.0,
        text_style: TextStyle::Badge,
        active_text_edit: None,
        active_text_preedit: None,
        editing_text_item_id: None,
        sticker_kind: StickerKind::Exclamation,
        sticker_color_idx: 0,
        sticker_pointer_mode: true,
        emoji_selected: "🔥",
        emoji_size_idx: Some(1),
        emoji_size_pt: EMOJI_SIZES[1],
        emoji_search_query: "火",
        emoji_search_preedit: "",
        emoji_search_focused: false,
        emoji_picker_open: true,
        mosaic_mode: MosaicMode::Rect,
        mosaic_block_idx: Some(1),
        mosaic_block_pt: MOSAIC_BLOCK_SIZES[1],
        mosaic_brush_radius_pt: 12.0,
        highlight_rounded: true,
        highlight_corner_radius_pt: 12.0,
        highlight_outline: false,
        highlight_outline_color_idx: 0,
        highlight_outline_width_idx: Some(1),
        highlight_outline_width_pt: HIGHLIGHT_OUTLINE_WIDTHS[1],
        highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
        loupe_drag_mode: LoupeDragMode::Lens,
        loupe_zoom_idx: Some(1),
        loupe_zoom: LOUPE_ZOOMS[1],
        loupe_radius_pt: 90.0,
        loupe_border_idx: Some(1),
        loupe_border_pt: LOUPE_BORDER_WIDTHS[1],
        shape_filled: false,
        marker_style: MarkerStyle::Highlight,
        marker_color_idx: 0,
        marker_width_idx: Some(1),
        marker_width_pt: MARKER_WIDTHS[1],
        marker_text_snap: true,
        marker_hover_line: None,
        counter_next_number: 1,
        counter_color_idx: 0,
        counter_size_idx: Some(1),
        backdrop_style: BackdropStyle::None,
        backdrop_padding_pt: 24.0,
        backdrop_corner_radius_pt: 12.0,
        aspect_preset: AspectRatioPreset::Freeform,
        aspect_width_input: "",
        aspect_height_input: "",
        aspect_editing_w: false,
        aspect_editing_h: false,
        aspect_menu_open: false,
        toolbar: &layout,
        hovered_toolbar: Some(ToolbarHit::EmojiPickerItem(0)),
        external_names: &[],
    };
    let overlaps = |a: PhysicalRect, b: PhysicalRect| {
        a.x < b.x + i32::try_from(b.w).unwrap_or(0)
            && a.x + i32::try_from(a.w).unwrap_or(0) > b.x
            && a.y < b.y + i32::try_from(b.h).unwrap_or(0)
            && a.y + i32::try_from(a.h).unwrap_or(0) > b.y
    };
    let (tt_item, _) = compute_tooltip_layout(&base_state, 1920, 1080, 2.0).expect("emoji tooltip");
    assert!(
        !overlaps(tt_item, pop),
        "emoji item tooltip {tt_item:?} must not occlude popover {pop:?}"
    );

    let mut btn_state = base_state;
    btn_state.hovered_toolbar = Some(ToolbarHit::Button(ToolbarButton::Loupe));
    let (tt_btn, _) = compute_tooltip_layout(&btn_state, 1920, 1080, 2.0).expect("toolbar tooltip");
    assert!(
        !overlaps(tt_btn, pop),
        "toolbar tooltip {tt_btn:?} must not occlude popover {pop:?}"
    );
}

#[test]
fn element_variant_bar_covers_all_variant_bearing_primitives_and_avoids_toolbar() {
    let sel = PhysicalRect {
        x: 120,
        y: 120,
        w: 900,
        h: 600,
    };
    let main_tb = PhysicalRect {
        x: 200,
        y: 740,
        w: 600,
        h: 48,
    };
    let cases: Vec<(DrawPrimitive, usize)> = vec![
        (
            DrawPrimitive::Arrow {
                start: CanvasLocalPt { x: 100.0, y: 120.0 },
                end: CanvasLocalPt { x: 240.0, y: 220.0 },
                color: ARROW_PALETTE[0],
                stroke_px: 8.0,
                style: ArrowStyle::Single,
            },
            3,
        ),
        (
            DrawPrimitive::ShapeAnnotate {
                kind: AnnotateShapeKind::Rect,
                x: 80.0,
                y: 80.0,
                w: 160.0,
                h: 100.0,
                color: ARROW_PALETTE[0],
                stroke_px: 6.0,
                filled: false,
            },
            4,
        ),
        (
            DrawPrimitive::CalloutSticker {
                center: CanvasLocalPt { x: 200.0, y: 200.0 },
                size_px: 64.0,
                kind: StickerKind::Exclamation,
                color: ARROW_PALETTE[0],
                pointer_angle: Some(-0.7),
            },
            5,
        ),
        (
            DrawPrimitive::SpotlightHighlight {
                x: 100.0,
                y: 100.0,
                w: 240.0,
                h: 140.0,
                corner_radius_px: 12.0,
                dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
                show_outline: false,
                outline_color: [255, 255, 255, 255],
                outline_width_px: 6.0,
            },
            9,
        ),
        (
            DrawPrimitive::SpotlightHighlight {
                x: 100.0,
                y: 100.0,
                w: 240.0,
                h: 140.0,
                corner_radius_px: 12.0,
                dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
                show_outline: true,
                outline_color: ARROW_PALETTE[3],
                outline_width_px: 6.0,
            },
            9 + HIGHLIGHT_OUTLINE_PALETTE.len() + HIGHLIGHT_OUTLINE_WIDTHS.len(),
        ),
        (
            DrawPrimitive::MagnifierLoupe {
                center: CanvasLocalPt { x: 240.0, y: 240.0 },
                sample_center: CanvasLocalPt { x: 240.0, y: 240.0 },
                radius_px: 90.0,
                zoom: 2.0,
                border_px: 4.0,
            },
            2 + LOUPE_ZOOMS.len(),
        ),
        (
            DrawPrimitive::PixelateRect {
                x: 80.0,
                y: 80.0,
                w: 140.0,
                h: 80.0,
                block_px: 28,
            },
            MOSAIC_BLOCK_SIZES.len(),
        ),
        (
            DrawPrimitive::StepCounter {
                center: CanvasLocalPt { x: 180.0, y: 180.0 },
                radius_px: 28.0,
                number: 4,
                color: ARROW_PALETTE[1],
            },
            3,
        ),
        (
            DrawPrimitive::EmojiSticker {
                center: CanvasLocalPt { x: 220.0, y: 200.0 },
                size_px: 64.0,
                emoji: "🔥".to_string(),
            },
            1,
        ),
        (
            DrawPrimitive::TextSticker {
                pos: CanvasLocalPt { x: 100.0, y: 100.0 },
                text: "已通过验收".to_string(),
                color: ARROW_PALETTE[5],
                font_px: 28.0,
                style: TextStyle::Badge,
            },
            2,
        ),
        (
            DrawPrimitive::MarkerStroke {
                points: vec![
                    CanvasLocalPt { x: 100.0, y: 100.0 },
                    CanvasLocalPt { x: 220.0, y: 100.0 },
                ],
                color: ARROW_PALETTE[2],
                width_px: 18.0,
                snapped: true,
                style: MarkerStyle::Highlight,
            },
            3,
        ),
    ];

    for (prim, expected_items) in cases {
        let vb = compute_element_variant_bar(
            &prim,
            sel,
            1920,
            1080,
            2.0,
            LoupeDragMode::Lens,
            &[main_tb],
        )
        .expect("variant bar should exist");
        assert_eq!(vb.items.len(), expected_items);
        assert!(vb.bar_rect.w > 40 && vb.bar_rect.h > 24);
        // 至少有一个命中测试可精准落回 Variant 按钮
        let first = &vb.items[0].0;
        let mut tl = ToolbarLayout {
            variant_bar: Some(vb.clone()),
            ..ToolbarLayout::default()
        };
        assert_eq!(
            tl.hit_test(PhysicalPx {
                x: first.rect.x + 2,
                y: first.rect.y + 2,
            }),
            Some(first.hit)
        );
        tl.variant_bar = None;
    }

    // 校验开启描边后 Highlight 二级工具栏动态展开描边颜色与粗细控制
    let hl_off = ToolbarLayout::compute_with_extras(
        sel,
        1920,
        1080,
        2.0,
        Some(ActiveTool::Highlight),
        EnabledToolbarTools::default(),
        Locale::ZhCn,
        EmojiPickerLayoutParams::default(),
        AspectBarParams::default(),
        false,
    );
    let hl_on = ToolbarLayout::compute_with_extras(
        sel,
        1920,
        1080,
        2.0,
        Some(ActiveTool::Highlight),
        EnabledToolbarTools::default(),
        Locale::ZhCn,
        EmojiPickerLayoutParams::default(),
        AspectBarParams::default(),
        true,
    );
    assert!(
        !hl_off
            .boxes
            .iter()
            .any(|b| matches!(b.hit, ToolbarHit::HighlightOutlineColor(_)))
    );
    assert!(
        hl_on
            .boxes
            .iter()
            .any(|b| matches!(b.hit, ToolbarHit::HighlightOutlineColor(_)))
            && hl_on
                .boxes
                .iter()
                .any(|b| matches!(b.hit, ToolbarHit::HighlightOutlineWidth(_)))
    );
}

#[test]
fn editing_text_item_id_hides_stale_history_text_when_backspaced() {
    let (w, h) = (320_u32, 200_u32);
    let bg = pack_rgb(30, 34, 42);
    let cache = MonitorCanvasCache::from_argb_u32(w, h, vec![bg; (w * h) as usize]);
    let sel = PhysicalRect {
        x: 20,
        y: 20,
        w: 280,
        h: 160,
    };
    let shape_rect = SelectionShape::Rect;
    let empty_tb = ToolbarLayout::default();
    let old_item = AnnotationItem {
        id: 42,
        tool_id: "builtin.text",
        primitive: DrawPrimitive::TextSticker {
            pos: CanvasLocalPt { x: 24.0, y: 24.0 },
            text: "HELLO".to_string(),
            color: [255, 59, 48, 255],
            font_px: 32.0,
            style: TextStyle::Sticker,
        },
    };
    let mut base_state = OverlayRenderState {
        locale: Locale::ZhCn,
        is_live_preview: false,
        is_hovering: false,
        show_crosshair: false,
        show_magnifier: false,
        magnifier_focus: None,
        magnifier_zoom_idx: 1,
        show_tooltip: false,
        show_hover_settings_hint: false,
        show_shortcut_hud: false,
        snap_detect_mode: SnapDetectMode::Window,
        ax_trusted: false,
        captured_cursor_px: None,
        history_indicator: None,
        snapped_window: None,
        snapped_app_name: None,
        selection: Some(sel),
        selection_shape: &shape_rect,
        shape_text_editing: false,
        cursor_px: None,
        scale: 1.0,
        display_corner_radius_pt: 0.0,
        safe_area_top_pt: 0.0,
        items: std::slice::from_ref(&old_item),
        selected_ids: &[42],
        marquee_local: None,
        preview: &[],
        active_tool: Some(ActiveTool::Text),
        can_undo: true,
        can_redo: false,
        arrow_style: ArrowStyle::Single,
        arrow_color_idx: 0,
        arrow_width_idx: Some(1),
        arrow_stroke_pt: ARROW_WIDTHS[1],
        shape_kind_box: AnnotateShapeKind::Rect,
        shape_color_idx: 0,
        shape_width_idx: Some(1),
        shape_stroke_pt: ARROW_WIDTHS[1],
        text_color_idx: 0,
        text_size_idx: Some(1),
        text_font_pt: 32.0,
        text_style: TextStyle::Sticker,
        active_text_edit: Some((
            CanvasLocalPt { x: 24.0, y: 24.0 },
            "H",
            [255, 59, 48, 255],
            32.0,
            1,
        )),
        active_text_preedit: None,
        editing_text_item_id: Some(42),
        sticker_kind: StickerKind::Exclamation,
        sticker_color_idx: 0,
        sticker_pointer_mode: true,
        emoji_selected: "🔥",
        emoji_size_idx: Some(1),
        emoji_size_pt: EMOJI_SIZES[1],
        emoji_search_query: "",
        emoji_search_preedit: "",
        emoji_search_focused: false,
        emoji_picker_open: false,
        mosaic_mode: MosaicMode::Rect,
        mosaic_block_idx: Some(1),
        mosaic_block_pt: MOSAIC_BLOCK_SIZES[1],
        mosaic_brush_radius_pt: 12.0,
        highlight_rounded: true,
        highlight_corner_radius_pt: 8.0,
        highlight_outline: false,
        highlight_outline_color_idx: 0,
        highlight_outline_width_idx: Some(1),
        highlight_outline_width_pt: HIGHLIGHT_OUTLINE_WIDTHS[1],
        highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
        loupe_drag_mode: LoupeDragMode::Lens,
        loupe_zoom_idx: Some(1),
        loupe_zoom: LOUPE_ZOOMS[1],
        loupe_radius_pt: 60.0,
        loupe_border_idx: Some(1),
        loupe_border_pt: LOUPE_BORDER_WIDTHS[1],
        shape_filled: false,
        marker_style: MarkerStyle::Highlight,
        marker_color_idx: 0,
        marker_width_idx: Some(1),
        marker_width_pt: MARKER_WIDTHS[1],
        marker_text_snap: true,
        marker_hover_line: None,
        counter_next_number: 1,
        counter_color_idx: 0,
        counter_size_idx: Some(1),
        backdrop_style: BackdropStyle::None,
        backdrop_padding_pt: 36.0,
        backdrop_corner_radius_pt: 14.0,
        aspect_preset: AspectRatioPreset::Freeform,
        aspect_width_input: "",
        aspect_height_input: "",
        aspect_editing_w: false,
        aspect_editing_h: false,
        aspect_menu_open: false,
        toolbar: &empty_tb,
        hovered_toolbar: None,
        external_names: &[],
    };
    let mut buf_editing_empty = vec![0_u32; (w * h) as usize];
    let mut scratch = OverlayScratch::default();
    render_overlay_frame(&mut buf_editing_empty, &cache, &base_state, &mut scratch);

    base_state.editing_text_item_id = None;
    let mut buf_with_stale_item = vec![0_u32; (w * h) as usize];
    render_overlay_frame(&mut buf_with_stale_item, &cache, &base_state, &mut scratch);

    // 检查 "HELLO" 所在右半区 (x: 80..180, y: 44..76): 隐藏旧文字时不得残留红色墨迹像素
    let count_red_pixels = |buf: &[u32]| -> usize {
        let mut n = 0usize;
        for y in 44..76 {
            for x in 80..180 {
                let px = buf[(y * w + x) as usize];
                let r = (px >> 16) & 0xff;
                let g = (px >> 8) & 0xff;
                if r > 180 && g < 110 {
                    n += 1;
                }
            }
        }
        n
    };
    assert!(
        count_red_pixels(&buf_with_stale_item) > 20,
        "expected stale HELLO red pixels when editing_text_item_id is None"
    );
    assert_eq!(
        count_red_pixels(&buf_editing_empty),
        0,
        "editing_text_item_id must suppress stale history text so backspacing is immediately visible"
    );
}

#[test]
fn sub_toolbars_use_compact_uniform_icon_pills() {
    let sel = PhysicalRect {
        x: 200,
        y: 100,
        w: 800,
        h: 480,
    };
    let layout = ToolbarLayout::compute(
        sel,
        1920,
        1080,
        1.0,
        Some(ActiveTool::Arrow),
        EnabledToolbarTools::default(),
        Locale::ZhCn,
    );
    let arrow_pills: Vec<u32> = layout
        .boxes
        .iter()
        .filter_map(|b| match b.hit {
            ToolbarHit::ArrowStyleKind(_) => Some(b.rect.w),
            _ => None,
        })
        .collect();
    assert_eq!(arrow_pills, vec![26, 26, 26]);

    let hl_layout = ToolbarLayout::compute(
        sel,
        1920,
        1080,
        1.0,
        Some(ActiveTool::Highlight),
        EnabledToolbarTools::default(),
        Locale::ZhCn,
    );
    assert!(
        hl_layout
            .boxes
            .iter()
            .any(|b| b.hit == ToolbarHit::HighlightRadiusSlider && b.rect.w >= 70)
    );
}

#[test]
fn incremental_overlay_render_matches_full_frame_bit_exact_across_hover_drag_and_toolbar() {
    let (w, h) = (640_u32, 400_u32);
    let mut orig = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            orig.push(pack_rgb(
                ((x * 3) & 0xff) as u8,
                ((y * 5) & 0xff) as u8,
                (((x ^ y) * 7) & 0xff) as u8,
            ));
        }
    }
    let cache = MonitorCanvasCache::from_argb_u32(w, h, orig);
    let mut inc_buf = vec![0_u32; (w * h) as usize];
    let mut inc_scratch = OverlayScratch::default();
    let empty_tb = ToolbarLayout::default();
    let shape_rect = SelectionShape::Rect;

    fn make_state<'a>(
        is_hovering: bool,
        snapped: Option<PhysicalRect>,
        sel: Option<PhysicalRect>,
        cursor: PhysicalPx,
        shape_rect: &'a SelectionShape,
        tb: &'a ToolbarLayout,
    ) -> OverlayRenderState<'a> {
        OverlayRenderState {
            locale: Locale::En,
            is_live_preview: false,
            is_hovering,
            show_crosshair: is_hovering,
            show_magnifier: is_hovering,
            magnifier_focus: None,
            magnifier_zoom_idx: 1,
            show_tooltip: false,
            show_hover_settings_hint: false,
            show_shortcut_hud: false,
            snap_detect_mode: SnapDetectMode::Window,
            ax_trusted: false,
            captured_cursor_px: None,
            history_indicator: None,
            snapped_window: snapped,
            snapped_app_name: snapped.map(|_| "Finder"),
            selection: sel,
            selection_shape: shape_rect,
            shape_text_editing: false,
            cursor_px: Some(cursor),
            scale: 1.0,
            display_corner_radius_pt: 22.0,
            safe_area_top_pt: 0.0,
            items: &[],
            selected_ids: &[],
            marquee_local: None,
            preview: &[],
            active_tool: None,
            can_undo: false,
            can_redo: false,
            arrow_style: ArrowStyle::Single,
            arrow_color_idx: 0,
            arrow_width_idx: Some(1),
            arrow_stroke_pt: ARROW_WIDTHS[1],
            shape_kind_box: AnnotateShapeKind::Rect,
            shape_color_idx: 0,
            shape_width_idx: Some(1),
            shape_stroke_pt: ARROW_WIDTHS[1],
            text_color_idx: 0,
            text_size_idx: Some(1),
            text_font_pt: TEXT_FONT_SIZES[1],
            text_style: TextStyle::Badge,
            active_text_edit: None,
            active_text_preedit: None,
            editing_text_item_id: None,
            sticker_kind: StickerKind::Exclamation,
            sticker_color_idx: 0,
            sticker_pointer_mode: true,
            emoji_selected: "🔥",
            emoji_size_idx: Some(1),
            emoji_size_pt: EMOJI_SIZES[1],
            emoji_search_query: "",
            emoji_search_preedit: "",
            emoji_search_focused: false,
            emoji_picker_open: false,
            mosaic_mode: MosaicMode::Rect,
            mosaic_block_idx: Some(1),
            mosaic_block_pt: MOSAIC_BLOCK_SIZES[1],
            mosaic_brush_radius_pt: 12.0,
            highlight_rounded: true,
            highlight_corner_radius_pt: 8.0,
            highlight_outline: false,
            highlight_outline_color_idx: 0,
            highlight_outline_width_idx: Some(1),
            highlight_outline_width_pt: HIGHLIGHT_OUTLINE_WIDTHS[1],
            highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
            loupe_drag_mode: LoupeDragMode::Lens,
            loupe_zoom_idx: Some(1),
            loupe_zoom: LOUPE_ZOOMS[1],
            loupe_radius_pt: 60.0,
            loupe_border_idx: Some(1),
            loupe_border_pt: LOUPE_BORDER_WIDTHS[1],
            shape_filled: false,
            marker_style: MarkerStyle::Highlight,
            marker_color_idx: 0,
            marker_width_idx: Some(1),
            marker_width_pt: MARKER_WIDTHS[1],
            marker_text_snap: true,
            marker_hover_line: None,
            counter_next_number: 1,
            counter_color_idx: 0,
            counter_size_idx: Some(1),
            backdrop_style: BackdropStyle::None,
            backdrop_padding_pt: 36.0,
            backdrop_corner_radius_pt: 14.0,
            aspect_preset: AspectRatioPreset::Freeform,
            aspect_menu_open: false,
            aspect_editing_w: false,
            aspect_editing_h: false,
            aspect_width_input: "",
            aspect_height_input: "",
            external_names: &[],
            hovered_toolbar: None,
            toolbar: tb,
        }
    }

    let sel1 = PhysicalRect {
        x: 80,
        y: 60,
        w: 220,
        h: 150,
    };
    let sel2 = PhysicalRect {
        x: 110,
        y: 75,
        w: 260,
        h: 170,
    };
    let tb1 = ToolbarLayout::compute(
        sel1,
        w,
        h,
        1.0,
        None,
        EnabledToolbarTools::default(),
        Locale::En,
    );
    let tb2 = ToolbarLayout::compute(
        sel2,
        w,
        h,
        1.0,
        None,
        EnabledToolbarTools::default(),
        Locale::En,
    );

    let frames = [
        (
            true,
            Some(PhysicalRect {
                x: 40,
                y: 40,
                w: 300,
                h: 220,
            }),
            None,
            PhysicalPx { x: 120, y: 110 },
            &empty_tb,
        ),
        // Move cursor inside SAME snapped window (fast incremental hover path)
        (
            true,
            Some(PhysicalRect {
                x: 40,
                y: 40,
                w: 300,
                h: 220,
            }),
            None,
            PhysicalPx { x: 200, y: 180 },
            &empty_tb,
        ),
        // Snap to a DIFFERENT window
        (
            true,
            Some(PhysicalRect {
                x: 200,
                y: 100,
                w: 280,
                h: 200,
            }),
            None,
            PhysicalPx { x: 310, y: 190 },
            &empty_tb,
        ),
        // Selection with toolbar
        (false, None, Some(sel1), PhysicalPx { x: 150, y: 130 }, &tb1),
        // Drag/resize selection
        (false, None, Some(sel2), PhysicalPx { x: 370, y: 245 }, &tb2),
        // Back to hovering
        (true, None, None, PhysicalPx { x: 500, y: 50 }, &empty_tb),
    ];

    for (step, &(is_hov, snap, sel, cur, tb)) in frames.iter().enumerate() {
        let st = make_state(is_hov, snap, sel, cur, &shape_rect, tb);
        render_overlay_frame(&mut inc_buf, &cache, &st, &mut inc_scratch);

        let mut fresh_buf = vec![0_u32; (w * h) as usize];
        let mut fresh_scratch = OverlayScratch::default();
        render_overlay_frame(&mut fresh_buf, &cache, &st, &mut fresh_scratch);
        if let Some((idx, (&inc_px, &fresh_px))) = inc_buf
            .iter()
            .zip(fresh_buf.iter())
            .enumerate()
            .find(|(_, (a, b))| a != b)
        {
            let px_x = idx % (w as usize);
            let px_y = idx / (w as usize);
            let diff_count = inc_buf
                .iter()
                .zip(fresh_buf.iter())
                .filter(|(a, b)| a != b)
                .count();
            panic!(
                "incremental frame {step} drifted from full-frame render: {diff_count} differing pixels, first at ({px_x}, {px_y}): inc={inc_px:#010x} vs fresh={fresh_px:#010x}"
            );
        }
    }
}

#[test]
fn frosted_backdrop_cache_hits_bit_exact_and_invalidates_on_bg_change() {
    let (w, h) = (160_u32, 120_u32);
    let mut base = vec![0_u32; (w * h) as usize];
    for y in 0..h {
        for x in 0..w {
            base[(y * w + x) as usize] = pack_rgb((x * 2) as u8, (y * 2) as u8, 120);
        }
    }
    let rect = PhysicalRect {
        x: 20,
        y: 20,
        w: 100,
        h: 48,
    };
    let mut scratch = OverlayScratch {
        active_cache_ptr: 0x1234,
        ..Default::default()
    };

    let mut buf1 = base.clone();
    apply_frosted_backdrop(
        &mut buf1,
        w,
        h,
        rect,
        10.0,
        6,
        [30, 30, 34, 206],
        &mut scratch,
    );
    assert_eq!(scratch.frosted_cache.hits, 0);

    // Identical underlying background -> bit-exact cache hit
    let mut buf2 = base.clone();
    apply_frosted_backdrop(
        &mut buf2,
        w,
        h,
        rect,
        10.0,
        6,
        [30, 30, 34, 206],
        &mut scratch,
    );
    assert_eq!(scratch.frosted_cache.hits, 1);
    assert_eq!(buf1, buf2);

    // Mutate underlying background -> cache miss & recompute
    let mut altered = base;
    altered[(30 * w + 40) as usize] = pack_rgb(255, 0, 0);
    let mut buf3 = altered.clone();
    apply_frosted_backdrop(
        &mut buf3,
        w,
        h,
        rect,
        10.0,
        6,
        [30, 30, 34, 206],
        &mut scratch,
    );
    assert_eq!(scratch.frosted_cache.hits, 1);
    let mut fresh_scratch = OverlayScratch::default();
    let mut buf3_ref = altered;
    apply_frosted_backdrop(
        &mut buf3_ref,
        w,
        h,
        rect,
        10.0,
        6,
        [30, 30, 34, 206],
        &mut fresh_scratch,
    );
    assert_eq!(buf3, buf3_ref);
}

#[test]
fn aspect_plugin_is_collapsed_by_default_and_expands_on_click() {
    let sel = PhysicalRect {
        x: 320,
        y: 120,
        w: 800,
        h: 480,
    };
    let collapsed = ToolbarLayout::compute_with_extras(
        sel,
        1920,
        1080,
        2.0,
        None,
        EnabledToolbarTools::default(),
        Locale::ZhCn,
        EmojiPickerLayoutParams::default(),
        AspectBarParams::default(),
        false,
    );
    assert!(
        collapsed
            .boxes
            .iter()
            .any(|b| b.hit == ToolbarHit::Button(ToolbarButton::Aspect)),
        "enabled aspect plugin should expose a main toolbar toggle button"
    );
    assert!(
        collapsed.aspect_bar_rect.is_none(),
        "aspect controls should remain collapsed until the Aspect button is clicked"
    );

    let expanded = ToolbarLayout::compute_with_extras(
        sel,
        1920,
        1080,
        2.0,
        Some(ActiveTool::Aspect),
        EnabledToolbarTools::default(),
        Locale::ZhCn,
        EmojiPickerLayoutParams::default(),
        AspectBarParams { menu_open: true },
        false,
    );
    let ab = expanded
        .aspect_bar_rect
        .expect("aspect bar should expand when ActiveTool::Aspect is active");
    let main = expanded.main_rect.expect("main toolbar");
    assert!(
        ab.y >= main.y + main.h as i32 || ab.y + ab.h as i32 <= main.y,
        "aspect bar should sit in the secondary sub-toolbar slot rather than beside main bar"
    );
    assert!(
        expanded
            .boxes
            .iter()
            .any(|b| b.hit == ToolbarHit::AspectWidthField)
    );
    assert!(
        expanded
            .boxes
            .iter()
            .any(|b| b.hit == ToolbarHit::AspectDropdownToggle)
    );
    assert!(expanded.aspect_menu_rect.is_some());
}

#[test]
fn emoji_picker_with_anchor_rect_opens_near_element_without_switching_tool() {
    let sel = PhysicalRect {
        x: 200,
        y: 120,
        w: 1400,
        h: 820,
    };
    let variant_pill = PhysicalRect {
        x: 520,
        y: 720,
        w: 96,
        h: 64,
    };
    let layout = ToolbarLayout::compute_with_extras(
        sel,
        2560,
        1440,
        2.0,
        Some(ActiveTool::Arrow),
        EnabledToolbarTools::default(),
        Locale::ZhCn,
        EmojiPickerLayoutParams {
            open: true,
            group_idx: 0,
            scroll_row: 0,
            query: "",
            anchor_rect: Some(variant_pill),
        },
        AspectBarParams::default(),
        false,
    );
    let ep = layout
        .emoji_picker
        .as_ref()
        .expect("anchored emoji picker should open even when ActiveTool::Emoji is inactive");
    let pop = ep.popover_rect.expect("popover rect");
    let main = layout.main_rect.expect("main toolbar");
    let dist_to_anchor = ((pop.y + pop.h as i32) - variant_pill.y).abs();
    let dist_to_main = (main.y - (pop.y + pop.h as i32)).abs();
    assert!(
        dist_to_anchor < dist_to_main,
        "popover {pop:?} should anchor near variant pill {variant_pill:?}, not bottom toolbar {main:?}"
    );
}

#[test]
fn live_preview_renders_transparent_hole_dim_mask_and_skips_magnifier() {
    let (w, h) = (640_u32, 420_u32);
    let cache = MonitorCanvasCache::empty_live(w, h);
    let win = PhysicalRect {
        x: 160,
        y: 90,
        w: 280,
        h: 220,
    };
    let mut buf = vec![0_u32; (w * h) as usize];
    let mut scratch = OverlayScratch::default();
    let toolbar = ToolbarLayout::default();
    let empty_shape = SelectionShape::Rect;
    let state = OverlayRenderState {
        locale: Locale::En,
        is_live_preview: true,
        is_hovering: true,
        show_crosshair: false,
        show_magnifier: true,
        magnifier_focus: Some(PhysicalPx { x: 260, y: 180 }),
        magnifier_zoom_idx: 1,
        show_tooltip: false,
        show_hover_settings_hint: false,
        show_shortcut_hud: false,
        snap_detect_mode: SnapDetectMode::Window,
        ax_trusted: false,
        captured_cursor_px: None,
        history_indicator: None,
        snapped_window: Some(win),
        snapped_app_name: Some("Player"),
        selection: None,
        selection_shape: &empty_shape,
        shape_text_editing: false,
        cursor_px: Some(PhysicalPx { x: 260, y: 180 }),
        scale: 1.0,
        display_corner_radius_pt: 0.0,
        safe_area_top_pt: 0.0,
        items: &[],
        selected_ids: &[],
        marquee_local: None,
        preview: &[],
        active_tool: None,
        can_undo: false,
        can_redo: false,
        arrow_style: ArrowStyle::Single,
        arrow_color_idx: 0,
        arrow_width_idx: Some(1),
        arrow_stroke_pt: ARROW_WIDTHS[1],
        shape_kind_box: AnnotateShapeKind::Rect,
        shape_color_idx: 0,
        shape_width_idx: Some(1),
        shape_stroke_pt: ARROW_WIDTHS[1],
        text_color_idx: 0,
        text_size_idx: Some(1),
        text_font_pt: TEXT_FONT_SIZES[1],
        text_style: TextStyle::Badge,
        active_text_edit: None,
        active_text_preedit: None,
        editing_text_item_id: None,
        sticker_kind: StickerKind::Exclamation,
        sticker_color_idx: 0,
        sticker_pointer_mode: true,
        emoji_selected: "🔥",
        emoji_size_idx: Some(1),
        emoji_size_pt: EMOJI_SIZES[1],
        emoji_search_query: "",
        emoji_search_preedit: "",
        emoji_search_focused: false,
        emoji_picker_open: false,
        mosaic_mode: MosaicMode::Rect,
        mosaic_block_idx: Some(1),
        mosaic_block_pt: MOSAIC_BLOCK_SIZES[1],
        mosaic_brush_radius_pt: 16.0,
        highlight_rounded: true,
        highlight_corner_radius_pt: 8.0,
        highlight_outline: false,
        highlight_outline_color_idx: 0,
        highlight_outline_width_idx: Some(1),
        highlight_outline_width_pt: HIGHLIGHT_OUTLINE_WIDTHS[1],
        highlight_dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
        loupe_drag_mode: LoupeDragMode::Lens,
        loupe_zoom_idx: Some(1),
        loupe_zoom: LOUPE_ZOOMS[1],
        loupe_radius_pt: 48.0,
        loupe_border_idx: Some(1),
        loupe_border_pt: LOUPE_BORDER_WIDTHS[1],
        shape_filled: false,
        marker_style: MarkerStyle::Highlight,
        marker_color_idx: 0,
        marker_width_idx: Some(1),
        marker_width_pt: MARKER_WIDTHS[1],
        marker_text_snap: true,
        marker_hover_line: None,
        counter_next_number: 1,
        counter_color_idx: 0,
        counter_size_idx: Some(1),
        backdrop_style: BackdropStyle::None,
        backdrop_padding_pt: 36.0,
        backdrop_corner_radius_pt: 14.0,
        aspect_preset: AspectRatioPreset::Freeform,
        aspect_menu_open: false,
        aspect_editing_w: false,
        aspect_editing_h: false,
        aspect_width_input: "",
        aspect_height_input: "",
        external_names: &[],
        hovered_toolbar: None,
        toolbar: &toolbar,
    };

    render_overlay_frame(&mut buf, &cache, &state, &mut scratch);

    // Outside snapped window -> 45% premultiplied dark mask
    assert_eq!(
        buf[(20 * w + 20) as usize],
        crate::render::parallel::LIVE_DIM_PIXEL
    );
    // Inside snapped window (where magnifier would sit in frozen mode) -> live transparent hole
    assert_eq!(
        buf[(200 * w + 300) as usize],
        crate::render::parallel::LIVE_HOLE_PIXEL
    );
    // Corner outside rounded snap radius -> restored to LIVE_DIM_PIXEL
    assert_eq!(
        buf[(win.y as usize) * (w as usize) + (win.x as usize)],
        crate::render::parallel::LIVE_DIM_PIXEL
    );
    // Every pixel must satisfy premultiplied alpha invariant (r,g,b <= a)
    for &px in &buf {
        let a = (px >> 24) & 0xff;
        assert!(((px >> 16) & 0xff) <= a);
        assert!(((px >> 8) & 0xff) <= a);
        assert!((px & 0xff) <= a);
    }

    // Second frame moving window slightly uses incremental live path and produces identical result to fresh render
    let win2 = PhysicalRect {
        x: 200,
        y: 110,
        w: 280,
        h: 220,
    };
    let mut state2 = state;
    state2.snapped_window = Some(win2);
    render_overlay_frame(&mut buf, &cache, &state2, &mut scratch);

    let mut fresh_buf = vec![0_u32; (w * h) as usize];
    let mut fresh_scratch = OverlayScratch::default();
    render_overlay_frame(&mut fresh_buf, &cache, &state2, &mut fresh_scratch);
    assert_eq!(buf, fresh_buf);
}
