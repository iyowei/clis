use super::*;

/// 将选区裁剪并合成全部标注 (支持多形状透明 PNG 与捕获光标合成输出).
#[must_use]
pub fn export_selection_rgba(
    snap: &MonitorSnapshot,
    selection: PhysicalRect,
    items: &[AnnotationItem],
    shape: &SelectionShape,
    captured_cursor: Option<CanvasLocalPt>,
    scale: f32,
) -> (u32, u32, Vec<u8>) {
    let sel = selection.clamp_to_bounds(snap.meta.width_px, snap.meta.height_px);
    if sel.w == 0 || sel.h == 0 {
        return (1, 1, vec![0, 0, 0, 255]);
    }
    let out_w = sel.w;
    let out_h = sel.h;
    let mut out_rgba = vec![0_u8; (out_w as usize) * (out_h as usize) * 4];
    let src_stride = (snap.meta.width_px as usize) * 4;
    let dst_stride = (out_w as usize) * 4;

    for row in 0..(out_h as usize) {
        let src_y = (sel.y as usize) + row;
        let src_start = src_y * src_stride + (sel.x as usize) * 4;
        let dst_start = row * dst_stride;
        out_rgba[dst_start..dst_start + dst_stride]
            .copy_from_slice(&snap.rgba[src_start..src_start + dst_stride]);
    }

    composite_crop_rgba(
        &mut out_rgba,
        out_w,
        out_h,
        items,
        shape,
        captured_cursor,
        scale,
    );
    (out_w, out_h, out_rgba)
}

/// 从 `MonitorCanvasCache` 按选区裁剪并合成标注 (交互模式释放原始整屏 RGBA 缓冲后使用).
#[must_use]
pub fn export_selection_rgba_from_cache(
    cache: &MonitorCanvasCache,
    selection: PhysicalRect,
    items: &[AnnotationItem],
    shape: &SelectionShape,
    captured_cursor: Option<CanvasLocalPt>,
    scale: f32,
) -> (u32, u32, Vec<u8>) {
    let sel = selection.clamp_to_bounds(cache.width_px, cache.height_px);
    if sel.w == 0 || sel.h == 0 {
        return (1, 1, vec![0, 0, 0, 255]);
    }
    let out_w = sel.w;
    let out_h = sel.h;
    let mut out_rgba = vec![0_u8; (out_w as usize) * (out_h as usize) * 4];
    let src_stride = cache.width_px as usize;
    let dst_stride = (out_w as usize) * 4;

    for row in 0..(out_h as usize) {
        let src_start = ((sel.y as usize) + row) * src_stride + (sel.x as usize);
        let dst_start = row * dst_stride;
        let src_row = &cache.orig_argb[src_start..src_start + (out_w as usize)];
        let dst_row = &mut out_rgba[dst_start..dst_start + dst_stride];
        for (dst, &px) in dst_row
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(src_row.iter())
        {
            dst[0] = ((px >> 16) & 0xff) as u8;
            dst[1] = ((px >> 8) & 0xff) as u8;
            dst[2] = (px & 0xff) as u8;
            dst[3] = 255;
        }
    }

    composite_crop_rgba(
        &mut out_rgba,
        out_w,
        out_h,
        items,
        shape,
        captured_cursor,
        scale,
    );
    (out_w, out_h, out_rgba)
}

pub fn composite_crop_rgba(
    out_rgba: &mut [u8],
    out_w: u32,
    out_h: u32,
    items: &[AnnotationItem],
    shape: &SelectionShape,
    captured_cursor: Option<CanvasLocalPt>,
    scale: f32,
) {
    if !items.is_empty() {
        // 1. 先就地执行所有马赛克像素块下采样 (直接采样原始局部像素)
        let has_mosaic = items.iter().any(|it| {
            matches!(
                it.primitive,
                DrawPrimitive::PixelateRect { .. } | DrawPrimitive::PixelateStroke { .. }
            )
        });
        if has_mosaic {
            let frozen_crop = ScratchBytes::from_slice_for_export(out_rgba);
            let mut row_pts = Vec::new();
            for item in items {
                apply_mosaic_to_crop_rgba(
                    out_rgba,
                    &frozen_crop,
                    out_w,
                    out_h,
                    &item.primitive,
                    &mut row_pts,
                );
            }
        }

        // 2. 局部聚光高亮 (`SpotlightHighlight`): 多核并行压暗非高亮区, 框内保持 100% 原始亮度
        apply_spotlight_highlights_rgba_parallel(out_rgba, out_w, out_h, items);

        // 3. 局部聚光放大镜光学合成 (镜外 72%, 镜内 100% 双线性放大+白环+阴影)
        let has_loupe = items
            .iter()
            .any(|it| matches!(it.primitive, DrawPrimitive::MagnifierLoupe { .. }));
        if has_loupe {
            apply_spotlight_loupes_rgba(out_rgba, out_w, out_h, items);
        }

        // 4. 用 tiny-skia 叠加全部矢量/文字/贴纸/Emoji 图元 (选区相对坐标原点 0,0)
        let has_vectors = items.iter().any(|it| {
            matches!(
                it.primitive,
                DrawPrimitive::Arrow { .. }
                    | DrawPrimitive::ShapeAnnotate { .. }
                    | DrawPrimitive::MarkerStroke { .. }
                    | DrawPrimitive::StepCounter { .. }
                    | DrawPrimitive::TextSticker { .. }
                    | DrawPrimitive::CalloutSticker { .. }
                    | DrawPrimitive::EmojiSticker { .. }
            )
        });
        if has_vectors && let Some(mut pm) = tiny_skia::Pixmap::new(out_w, out_h) {
            let local_origin = PhysicalRect {
                x: 0,
                y: 0,
                w: out_w,
                h: out_h,
            };
            for item in items {
                draw_vector_primitive(&mut pm.as_mut(), local_origin, &item.primitive);
            }
            blend_pixmap_onto_rgba(out_rgba, out_w, out_h, pm.data(), 0, 0, out_w, out_h);
        }
    }

    // 4b. 若开启「显示捕获的鼠标指针」, 在小包围盒内渲染高质量矢量光标并合成
    if let Some(cursor_pt) = captured_cursor {
        let pad = (6.0 * scale).ceil();
        let x1 = (cursor_pt.x - pad).floor().max(0.0) as i32;
        let y1 = (cursor_pt.y - pad).floor().max(0.0) as i32;
        let x2 = (cursor_pt.x + 26.0 * scale + pad).ceil().min(out_w as f32) as i32;
        let y2 = (cursor_pt.y + 30.0 * scale + pad).ceil().min(out_h as f32) as i32;
        if x2 > x1 && y2 > y1 {
            let sw = (x2 - x1) as u32;
            let sh = (y2 - y1) as u32;
            if let Some(mut pm) = tiny_skia::Pixmap::new(sw, sh) {
                draw_captured_cursor_arrow(
                    &mut pm.as_mut(),
                    cursor_pt.x - x1 as f32,
                    cursor_pt.y - y1 as f32,
                    scale,
                );
                blend_pixmap_onto_rgba(out_rgba, out_w, out_h, pm.data(), x1, y1, sw, sh);
            }
        }
    }

    // 5. 若为异形选区 (圆角/椭圆/云朵/邮票/自定义文字), 裁出透明 PNG 通道 (`alpha = 0` 区域预清空 RGB 防泄漏)
    if shape.has_transparent_alpha() {
        let mask = ShapeMask::rasterize(shape, out_w, out_h, scale);
        mask.apply_to_rgba(out_rgba);
    }
}

#[allow(clippy::too_many_arguments)]
#[inline]
pub(super) fn blend_pixmap_span(dst_span: &mut [u8], src_span: &[u8]) {
    for (d_blk, s_blk) in dst_span.chunks_mut(32).zip(src_span.chunks(32)) {
        if s_blk.iter().all(|&b| b == 0) {
            continue;
        }
        for (dp, sp) in d_blk
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(s_blk.as_chunks::<4>().0.iter())
        {
            let sa = u16::from(sp[3]);
            if sa == 0 {
                continue;
            }
            if sa == 255 {
                dp[0] = sp[0];
                dp[1] = sp[1];
                dp[2] = sp[2];
                dp[3] = 255;
            } else {
                let inv = 255 - sa;
                let unmul = |c: u8| -> u8 { ((u16::from(c) * 255) / sa).min(255) as u8 };
                let sr = unmul(sp[0]);
                let sg = unmul(sp[1]);
                let sb = unmul(sp[2]);
                dp[0] = ((u16::from(sr) * sa + u16::from(dp[0]) * inv) / 255).min(255) as u8;
                dp[1] = ((u16::from(sg) * sa + u16::from(dp[1]) * inv) / 255).min(255) as u8;
                dp[2] = ((u16::from(sb) * sa + u16::from(dp[2]) * inv) / 255).min(255) as u8;
                dp[3] = 255;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn blend_pixmap_onto_rgba(
    out_rgba: &mut [u8],
    out_w: u32,
    out_h: u32,
    pm_data: &[u8],
    dx: i32,
    dy: i32,
    pm_w: u32,
    pm_h: u32,
) {
    let x_start = dx.max(0) as u32;
    let y_start = dy.max(0) as u32;
    let x_end = (dx + i32::try_from(pm_w).unwrap_or(0)).min(i32::try_from(out_w).unwrap_or(0));
    let y_end = (dy + i32::try_from(pm_h).unwrap_or(0)).min(i32::try_from(out_h).unwrap_or(0));
    if x_end <= i32::try_from(x_start).unwrap_or(0) || y_end <= i32::try_from(y_start).unwrap_or(0)
    {
        return;
    }
    let x_start_u = x_start as usize;
    let y_start_u = y_start as usize;
    let x_end_u = x_end as usize;
    let y_end_u = y_end as usize;
    let span_w = x_end_u - x_start_u;
    let rows_h = y_end_u - y_start_u;
    let sx_start = (x_start as i32 - dx) as usize;
    let sy_start = (y_start as i32 - dy) as usize;
    let out_stride = (out_w as usize) * 4;
    let src_stride = (pm_w as usize) * 4;
    let out_slice = &mut out_rgba[y_start_u * out_stride..y_end_u * out_stride];
    let src_slice = &pm_data[sy_start * src_stride..(sy_start + rows_h) * src_stride];

    if span_w * rows_h >= 65_536 {
        out_slice
            .par_chunks_mut(out_stride)
            .zip(src_slice.par_chunks(src_stride))
            .for_each(|(out_row, src_row)| {
                blend_pixmap_span(
                    &mut out_row[x_start_u * 4..x_end_u * 4],
                    &src_row[sx_start * 4..(sx_start + span_w) * 4],
                );
            });
    } else {
        for (out_row, src_row) in out_slice
            .chunks_mut(out_stride)
            .zip(src_slice.chunks(src_stride))
        {
            blend_pixmap_span(
                &mut out_row[x_start_u * 4..x_end_u * 4],
                &src_row[sx_start * 4..(sx_start + span_w) * 4],
            );
        }
    }
}

/// 绘制高保真 macOS 经典指针矢量图标 (柔和阴影 + crisp 纯白描边 + 实色纯黑箭头).
pub(super) fn draw_captured_cursor_arrow(pm: &mut PixmapMut<'_>, x: f32, y: f32, scale: f32) {
    let build_arrow = |ox: f32, oy: f32| -> Option<tiny_skia::Path> {
        let s = scale.clamp(1.0, 3.0);
        let mut pb = PathBuilder::new();
        pb.move_to(ox, oy);
        pb.line_to(ox, oy + 15.2 * s);
        pb.line_to(ox + 3.8 * s, oy + 11.4 * s);
        pb.line_to(ox + 6.4 * s, oy + 17.4 * s);
        pb.line_to(ox + 8.6 * s, oy + 16.4 * s);
        pb.line_to(ox + 5.9 * s, oy + 10.5 * s);
        pb.line_to(ox + 11.2 * s, oy + 10.5 * s);
        pb.close();
        pb.finish()
    };

    let s = scale.clamp(1.0, 3.0);
    if let Some(shadow_path) = build_arrow(x + 0.9 * s, y + 1.5 * s) {
        let shadow_stroke = Stroke {
            width: 2.2 * s,
            line_join: LineJoin::Round,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        stroke_solid_path(pm, &shadow_path, [0, 0, 0, 82], &shadow_stroke);
        fill_solid_path(pm, &shadow_path, [0, 0, 0, 74]);
    }
    if let Some(path) = build_arrow(x, y) {
        let rim_stroke = Stroke {
            width: 2.1 * s,
            line_join: LineJoin::Round,
            line_cap: LineCap::Round,
            ..Stroke::default()
        };
        stroke_solid_path(pm, &path, [255, 255, 255, 255], &rim_stroke);
        fill_solid_path(pm, &path, [14, 14, 16, 255]);
    }
}
