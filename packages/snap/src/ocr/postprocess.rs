use super::*;

#[cfg(any(target_os = "macos", test))]
pub(super) fn box_overlap_metrics(a: TextLineBox, b: TextLineBox) -> (f32, f32) {
    let ix0 = a.x.max(b.x);
    let iy0 = a.y.max(b.y);
    let ix1 = a.right().min(b.right());
    let iy1 = a.bottom().min(b.bottom());
    let iw = (ix1 - ix0).max(0.0);
    let ih = (iy1 - iy0).max(0.0);
    let inter = iw * ih;
    if inter <= 0.0 {
        return (0.0, 0.0);
    }
    let area_a = (a.w * a.h).max(1.0);
    let area_b = (b.w * b.h).max(1.0);
    let union = (area_a + area_b - inter).max(1.0);
    let min_area = area_a.min(area_b).max(1.0);
    (inter / union, inter / min_area)
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn dedup_overlapping_fragments(
    mut frags: Vec<DetectedFragment>,
) -> Vec<DetectedFragment> {
    if frags.len() < 2 {
        return frags;
    }
    frags.sort_by(|a, b| {
        b.strong
            .cmp(&a.strong)
            .then_with(|| (b.rect.w * b.rect.h).total_cmp(&(a.rect.w * a.rect.h)))
    });
    let mut kept: Vec<DetectedFragment> = Vec::with_capacity(frags.len());
    for f in frags {
        let f_bot = f.rect.bottom();
        let f_right = f.rect.right();
        let dup = kept.iter().any(|k| {
            // 先做廉价轴对齐包络剔除, 跳过绝大多数无交集行框
            if k.rect.bottom() <= f.rect.y
                || f_bot <= k.rect.y
                || k.rect.right() <= f.rect.x
                || f_right <= k.rect.x
            {
                return false;
            }
            let (iou, contain) = box_overlap_metrics(k.rect, f.rect);
            iou > 0.55 || contain >= 0.85
        });
        if !dup {
            kept.push(f);
        }
    }
    kept
}

#[cfg(target_os = "macos")]
pub(super) fn dedup_overlapping_text_boxes(
    items: Vec<(TextLineBox, String)>,
) -> Vec<(TextLineBox, String)> {
    if items.len() < 2 {
        return items;
    }
    // 预计算字符数避免排序比较器重复 O(L) 扫描 UTF-8
    let mut keyed: Vec<(usize, TextLineBox, String)> = items
        .into_iter()
        .map(|(rect, txt)| (txt.chars().count(), rect, txt))
        .collect();
    keyed.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| (b.1.w * b.1.h).total_cmp(&(a.1.w * a.1.h)))
    });
    let mut kept: Vec<(TextLineBox, String)> = Vec::with_capacity(keyed.len());
    for (_, rect, txt) in keyed {
        let r_bot = rect.bottom();
        let r_right = rect.right();
        let dup = kept.iter().any(|k| {
            if k.0.bottom() <= rect.y || r_bot <= k.0.y || k.0.right() <= rect.x || r_right <= k.0.x
            {
                return false;
            }
            let (iou, contain) = box_overlap_metrics(k.0, rect);
            iou > 0.55 || contain >= 0.85
        });
        if !dup {
            kept.push((rect, txt));
        }
    }
    kept
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct DetectedFragment {
    pub(super) rect: TextLineBox,
    /// `true` 表示已通过高置信度验证的文字片段; `false` 表示仅用于桥接同行运算符/短符号的弱片段.
    pub(super) strong: bool,
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn has_text_ink_in_gap_view(
    view: RgbView<'_>,
    x0: f32,
    x1: f32,
    mid_y: f32,
    ref_h: f32,
) -> bool {
    let w = view.width() as usize;
    let h = view.height() as usize;
    if w < 8 || h < 4 || !view.is_valid() {
        return false;
    }
    let gx0 = (x0.ceil().max(0.0) as usize).saturating_add(2).min(w);
    let gx1 = (x1.floor().max(0.0) as usize).saturating_sub(2).min(w);
    if gx1 <= gx0 + 3 {
        return false;
    }
    let band_half = (ref_h * 0.38).max(2.0);
    let gy0 = (mid_y - band_half).floor().max(0.0) as usize;
    let gy1 = ((mid_y + band_half).ceil().max(0.0) as usize).min(h);
    if gy1 <= gy0 + 2 {
        return false;
    }

    // 采样间隙局部中位 RGB 作为背景基准 (兼容深色终端、浅色文档与高亮代码块)
    let gw = gx1 - gx0;
    let gh = gy1 - gy0;
    let step_x = (gw / 32).max(1);
    let step_y = (gh / 16).max(1);
    let mut scratch = MedianScratch::with_capacity(256);
    for y in (gy0..gy1).step_by(step_y) {
        for x in (gx0..gx1).step_by(step_x) {
            let rgb = view.rgb_at(x, y);
            scratch.rs.push(rgb[0]);
            scratch.gs.push(rgb[1]);
            scratch.bs.push(rgb[2]);
        }
    }
    let Some(bg) = scratch.finish_median() else {
        return false;
    };

    let ext_half = (ref_h * 0.65).max(band_half + 3.0);
    let ey0 = (mid_y - ext_half).floor().max(0.0) as usize;
    let ey1 = ((mid_y + ext_half).ceil().max(0.0) as usize).min(h);
    let ext_rows = ey1.saturating_sub(ey0);
    let check_divider = ext_rows >= gh + 4;

    let is_ink = |x: usize, y: usize| -> bool {
        let rgb = view.rgb_at(x, y);
        let dr = rgb[0].abs_diff(bg[0]);
        let dg = rgb[1].abs_diff(bg[1]);
        let db = rgb[2].abs_diff(bg[2]);
        dr.max(dg).max(db) >= INK_RGB_DIFF_THRESHOLD
    };

    let mut active_cols = 0_usize;
    let mut ink_pixels = 0_usize;
    let mut row_has_ink = vec![false; gh];
    let mut col_hits = Vec::with_capacity(gh);
    for x in gx0..gx1 {
        col_hits.clear();
        for (off, y) in (gy0..gy1).enumerate() {
            if is_ink(x, y) {
                col_hits.push(off);
            }
        }
        let col_band_ink = col_hits.len();
        if col_band_ink == 0 {
            continue;
        }
        // 排除贯穿上下行距的纵向栏分隔线 (> 90% 连续前景像素); 复用已统计的 gy0..gy1 墨迹数, 仅补扫上下翼
        if check_divider {
            let mut col_ext_ink = col_band_ink;
            for y in ey0..gy0 {
                if is_ink(x, y) {
                    col_ext_ink += 1;
                }
            }
            for y in gy1..ey1 {
                if is_ink(x, y) {
                    col_ext_ink += 1;
                }
            }
            if col_ext_ink * 10 > ext_rows * 9 {
                continue;
            }
        }
        active_cols += 1;
        ink_pixels += col_band_ink;
        for &off in &col_hits {
            row_has_ink[off] = true;
        }
    }

    let active_rows = row_has_ink.into_iter().filter(|&v| v).count();
    let total_pixels = gw * gh;
    let min_cols = (ref_h * 0.18).ceil().max(4.0) as usize;
    active_cols >= min_cols && active_rows >= 2 && ink_pixels * 100 <= total_pixels * 75
}

#[cfg(test)]
pub(super) fn has_text_ink_in_gap_rgba(
    rgba: &[u8],
    img_w: u32,
    img_h: u32,
    x0: f32,
    x1: f32,
    mid_y: f32,
    ref_h: f32,
) -> bool {
    has_text_ink_in_gap_view(
        RgbView::Rgba {
            data: rgba,
            width: img_w,
            height: img_h,
        },
        x0,
        x1,
        mid_y,
        ref_h,
    )
}

#[cfg(not(target_os = "macos"))]
pub(super) fn has_text_ink_in_gap_gray(
    gray: &[u8],
    img_w: u32,
    img_h: u32,
    x0: f32,
    x1: f32,
    mid_y: f32,
    ref_h: f32,
) -> bool {
    let w = img_w as usize;
    let h = img_h as usize;
    if w < 8 || h < 4 || gray.len() < w * h {
        return false;
    }
    let gx0 = (x0.ceil().max(0.0) as usize).saturating_add(2).min(w);
    let gx1 = (x1.floor().max(0.0) as usize).saturating_sub(2).min(w);
    if gx1 <= gx0 + 3 {
        return false;
    }
    let band_half = (ref_h * 0.38).max(2.0);
    let gy0 = (mid_y - band_half).floor().max(0.0) as usize;
    let gy1 = ((mid_y + band_half).ceil().max(0.0) as usize).min(h);
    if gy1 <= gy0 + 2 {
        return false;
    }

    let gw = gx1 - gx0;
    let gh = gy1 - gy0;
    let step_x = (gw / 32).max(1);
    let step_y = (gh / 16).max(1);
    let mut vals = Vec::with_capacity(256);
    for y in (gy0..gy1).step_by(step_y) {
        let row = y * w;
        for x in (gx0..gx1).step_by(step_x) {
            vals.push(gray[row + x]);
        }
    }
    if vals.is_empty() {
        return false;
    }
    vals.sort_unstable();
    let bg = vals[vals.len() / 2];

    let ext_half = (ref_h * 0.65).max(band_half + 3.0);
    let ey0 = (mid_y - ext_half).floor().max(0.0) as usize;
    let ey1 = ((mid_y + ext_half).ceil().max(0.0) as usize).min(h);
    let ext_rows = ey1.saturating_sub(ey0);
    let check_divider = ext_rows >= gh + 4;

    let is_ink =
        |x: usize, y: usize| -> bool { gray[y * w + x].abs_diff(bg) >= INK_GRAY_DIFF_THRESHOLD };

    let mut active_cols = 0_usize;
    let mut ink_pixels = 0_usize;
    let mut row_has_ink = vec![false; gh];
    let mut col_hits = Vec::with_capacity(gh);
    for x in gx0..gx1 {
        col_hits.clear();
        for (off, y) in (gy0..gy1).enumerate() {
            if is_ink(x, y) {
                col_hits.push(off);
            }
        }
        let col_band_ink = col_hits.len();
        if col_band_ink == 0 {
            continue;
        }
        if check_divider {
            let mut col_ext_ink = col_band_ink;
            for y in ey0..gy0 {
                if is_ink(x, y) {
                    col_ext_ink += 1;
                }
            }
            for y in gy1..ey1 {
                if is_ink(x, y) {
                    col_ext_ink += 1;
                }
            }
            if col_ext_ink * 10 > ext_rows * 9 {
                continue;
            }
        }
        active_cols += 1;
        ink_pixels += col_band_ink;
        for &off in &col_hits {
            row_has_ink[off] = true;
        }
    }

    let active_rows = row_has_ink.into_iter().filter(|&v| v).count();
    let total_pixels = gw * gh;
    let min_cols = (ref_h * 0.18).ceil().max(4.0) as usize;
    active_cols >= min_cols && active_rows >= 2 && ink_pixels * 100 <= total_pixels * 75
}

pub(super) fn fuse_fragment_span(span: &[DetectedFragment]) -> Option<TextLineBox> {
    let strong_rects: Vec<TextLineBox> = span.iter().filter(|f| f.strong).map(|f| f.rect).collect();
    if strong_rects.is_empty() {
        return None;
    }
    if span.len() == 1 {
        return Some(strong_rects[0]);
    }
    let x = span.iter().map(|f| f.rect.x).fold(f32::INFINITY, f32::min);
    let right = span
        .iter()
        .map(|f| f.rect.right())
        .fold(f32::NEG_INFINITY, f32::max);
    let h = weighted_median(strong_rects.iter().map(|b| (b.h, b.w.max(1.0))).collect());
    let mid_y = weighted_median(
        strong_rects
            .iter()
            .map(|b| (b.mid_y(), b.w.max(1.0)))
            .collect(),
    );
    Some(TextLineBox {
        x,
        y: (mid_y - h * 0.5).max(0.0),
        w: (right - x).max(1.0),
        h: h.max(4.0),
    })
}

/// 将同一视觉基线上的相邻词/字/运算符片段合成为连续整行框, 结合强弱片段分级与像素墨迹桥接防误拆, 同时保留多栏空白间隔.
pub(super) fn merge_same_line_fragments(
    fragments: Vec<DetectedFragment>,
    gap_has_ink: Option<&dyn Fn(f32, f32, f32, f32) -> bool>,
) -> Vec<TextLineBox> {
    let mut strong_valid: Vec<DetectedFragment> = Vec::new();
    let mut weak_valid: Vec<DetectedFragment> = Vec::new();
    for f in fragments {
        let b = f.rect;
        if !b.x.is_finite() || !b.y.is_finite() || !b.w.is_finite() || !b.h.is_finite() {
            continue;
        }
        if f.strong {
            if b.w >= 4.0 && b.h >= 4.0 {
                strong_valid.push(f);
            }
        } else if b.w >= 3.0 && b.h >= 3.0 {
            weak_valid.push(f);
        }
    }
    if strong_valid.is_empty() {
        return Vec::new();
    }
    strong_valid.sort_by(|a, b| {
        a.rect
            .mid_y()
            .total_cmp(&b.rect.mid_y())
            .then_with(|| a.rect.x.total_cmp(&b.rect.x))
    });

    struct RowCluster {
        items: Vec<DetectedFragment>,
        weighted_mid_y: f32,
        weighted_h: f32,
        total_w: f32,
    }

    // Pass 1: 仅使用强片段按垂直重叠率 + 行高兼容性聚类行组, 避免薄运算符片段拉偏行高
    let mut clusters: Vec<RowCluster> = Vec::new();
    for f in strong_valid {
        let b = f.rect;
        let mut best_match: Option<(usize, f32)> = None;
        for (idx, c) in clusters.iter().enumerate().rev() {
            let c_top = c.weighted_mid_y - c.weighted_h * 0.5;
            let c_bot = c.weighted_mid_y + c.weighted_h * 0.5;
            if b.y > c_bot + c.weighted_h.max(b.h) {
                break;
            }
            let min_h = c.weighted_h.min(b.h).max(1.0);
            let max_h = c.weighted_h.max(b.h);
            if max_h > min_h * 2.2 {
                continue;
            }
            let overlap_y = (c_bot.min(b.bottom()) - c_top.max(b.y)).max(0.0);
            let mid_diff = (c.weighted_mid_y - b.mid_y()).abs();
            if overlap_y >= min_h * 0.45 || mid_diff <= min_h * 0.45 {
                let better = match best_match {
                    None => true,
                    Some((_, best_diff)) => mid_diff < best_diff,
                };
                if better {
                    best_match = Some((idx, mid_diff));
                }
            }
        }
        if let Some((idx, _)) = best_match {
            let c = &mut clusters[idx];
            let w = b.w.max(1.0);
            let new_w = c.total_w + w;
            c.weighted_mid_y = (c.weighted_mid_y * c.total_w + b.mid_y() * w) / new_w;
            c.weighted_h = (c.weighted_h * c.total_w + b.h * w) / new_w;
            c.total_w = new_w;
            c.items.push(f);
        } else {
            clusters.push(RowCluster {
                items: vec![f],
                weighted_mid_y: b.mid_y(),
                weighted_h: b.h,
                total_w: b.w.max(1.0),
            });
        }
    }

    // Pass 2: 将同行运算符/短符号弱片段挂载到命中的强行组 (孤立弱片段自动丢弃)
    for f in weak_valid {
        let mid_y = f.rect.mid_y();
        let mut best: Option<(usize, f32)> = None;
        for (idx, c) in clusters.iter().enumerate() {
            let c_top = c.weighted_mid_y - c.weighted_h * 0.5 - 2.0;
            let c_bot = c.weighted_mid_y + c.weighted_h * 0.5 + 2.0;
            if (c_top..=c_bot).contains(&mid_y) {
                let diff = (c.weighted_mid_y - mid_y).abs();
                if best.is_none_or(|(_, d)| diff < d) {
                    best = Some((idx, diff));
                }
            }
        }
        if let Some((idx, _)) = best {
            clusters[idx].items.push(f);
        }
    }

    // 同行簇内按 X 排序: 间距 <= 2.4 * ref_h 无条件融合; (2.4..=6.0] * ref_h 经像素墨迹验证桥接
    let mut merged = Vec::with_capacity(clusters.len());
    for mut cluster in clusters {
        cluster.items.sort_by(|a, b| a.rect.x.total_cmp(&b.rect.x));
        let mut iter = cluster.items.into_iter();
        let Some(first) = iter.next() else {
            continue;
        };
        let mut span = vec![first];
        let mut span_right = first.rect.right();
        let mut span_strong_hw = if first.strong {
            first.rect.h * first.rect.w.max(1.0)
        } else {
            0.0
        };
        let mut span_strong_mid_yw = if first.strong {
            first.rect.mid_y() * first.rect.w.max(1.0)
        } else {
            0.0
        };
        let mut span_strong_w = if first.strong {
            first.rect.w.max(1.0)
        } else {
            0.0
        };

        for next in iter {
            let span_h = if span_strong_w > 0.0 {
                span_strong_hw / span_strong_w
            } else {
                cluster.weighted_h
            };
            let span_mid_y = if span_strong_w > 0.0 {
                span_strong_mid_yw / span_strong_w
            } else {
                cluster.weighted_mid_y
            };
            let next_h = if next.strong {
                next.rect.h
            } else {
                cluster.weighted_h
            };
            let ref_h = span_h.max(next_h);
            let gap = next.rect.x - span_right;
            let should_merge = if gap <= ref_h * 2.4 {
                true
            } else if gap <= ref_h * 6.0
                && let Some(probe) = gap_has_ink
            {
                probe(span_right, next.rect.x, span_mid_y, ref_h)
            } else {
                false
            };

            if should_merge {
                span_right = span_right.max(next.rect.right());
                if next.strong {
                    let nw = next.rect.w.max(1.0);
                    span_strong_hw += next.rect.h * nw;
                    span_strong_mid_yw += next.rect.mid_y() * nw;
                    span_strong_w += nw;
                }
                span.push(next);
            } else {
                if let Some(box_out) = fuse_fragment_span(&span) {
                    merged.push(box_out);
                }
                span.clear();
                span_right = next.rect.right();
                if next.strong {
                    let nw = next.rect.w.max(1.0);
                    span_strong_hw = next.rect.h * nw;
                    span_strong_mid_yw = next.rect.mid_y() * nw;
                    span_strong_w = nw;
                } else {
                    span_strong_hw = 0.0;
                    span_strong_mid_yw = 0.0;
                    span_strong_w = 0.0;
                }
                span.push(next);
            }
        }
        if let Some(box_out) = fuse_fragment_span(&span) {
            merged.push(box_out);
        }
    }

    merged.sort_by(|a, b| {
        a.mid_y()
            .total_cmp(&b.mid_y())
            .then_with(|| a.x.total_cmp(&b.x))
    });
    merged
}

/// 将同一视觉基线上的相邻词/字片段合成为连续整行框, 同时抗单片段异常拉高并保留多栏横向间隔.
#[cfg_attr(not(test), allow(dead_code))]
pub(super) fn merge_same_line_boxes(lines: Vec<TextLineBox>) -> Vec<TextLineBox> {
    let fragments = lines
        .into_iter()
        .map(|rect| DetectedFragment { rect, strong: true })
        .collect();
    merge_same_line_fragments(fragments, None)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum EdgeColKind {
    Blank,
    GlyphInk {
        count: usize,
        min_y: usize,
        max_y: usize,
    },
    Barrier,
}

pub(super) struct EdgeScanParams {
    pub(super) start_x: usize,
    pub(super) limit_x: usize,
    pub(super) step_right: bool,
    pub(super) band_h: usize,
    pub(super) line_h: f32,
    pub(super) max_ext: usize,
    pub(super) max_blank_gap: usize,
}

pub(super) fn same_row_horizontal_limits(
    lines: &[TextLineBox],
    idx: usize,
    img_w: usize,
) -> (usize, usize) {
    let li = lines[idx];
    let mut left_limit = 0_usize;
    let mut right_limit = img_w;
    for (j, &lj) in lines.iter().enumerate() {
        if idx == j {
            continue;
        }
        let min_h = li.h.min(lj.h).max(1.0);
        if (lj.mid_y() - li.mid_y()).abs() > min_h * 0.55 {
            continue;
        }
        if lj.right() <= li.x + 2.0 {
            let lim = (lj.right().ceil().max(0.0) as usize)
                .saturating_add(2)
                .min(img_w);
            left_limit = left_limit.max(lim);
        } else if lj.x >= li.right() - 2.0 {
            let lim = (lj.x.floor().max(0.0) as usize)
                .saturating_sub(2)
                .min(img_w);
            right_limit = right_limit.min(lim);
        }
    }
    (left_limit, right_limit)
}

/// 从文字行左右边界向外按列扫描紧邻前景字形墨迹 (无字符硬编码), 自动补全被 OCR 截掉的句末/行首标点、括号、项目符号等, 遇大空白/纵栏分隔线/实心色块/水平虚实分隔线立即止步.
pub(super) fn scan_adjacent_glyph_edge(
    params: EdgeScanParams,
    classify: &dyn Fn(usize) -> EdgeColKind,
) -> Option<usize> {
    let thin_y_limit = (params.line_h * 0.22).ceil().max(3.0) as usize;
    let long_rule_cols = (params.line_h * 1.2).ceil().max(12.0) as usize;
    let dash_rule_span = (params.line_h * 0.90).ceil().max(10.0) as usize;

    let mut best: Option<usize> = None;
    let mut best_before_dashes: Option<usize> = None;
    let mut thin_dash_run = 0_usize;
    let mut thin_dash_mid_y: Option<usize> = None;
    let mut dash_span_start = params.start_x;

    let mut blank_run = 0_usize;
    let mut cur_cols = 0_usize;
    let mut cur_ink = 0_usize;
    let mut cur_min_y = usize::MAX;
    let mut cur_max_y = 0_usize;
    let mut cur_first_col = params.start_x;
    let mut last_col = params.start_x;

    let mut finalize_cluster = |cols: usize,
                                ink: usize,
                                min_y: usize,
                                max_y: usize,
                                first_col: usize,
                                edge: usize|
     -> bool {
        if cols == 0 || ink < 2 {
            return true;
        }
        // 拒绝实心 UI 色块; 细长竖笔画 (如 "|" / "I" 主干) 宽度远小于行高, 虽然带内填充率很高
        // 仍属正常字形, 仅当宽度达到行高比例阈值时才按实心色块拒判.
        let solid_block_min_cols = (params.line_h * 0.30).ceil().max(6.0) as usize;
        if cols >= solid_block_min_cols && ink * 100 > cols * params.band_h * 80 {
            return false;
        }
        let y_span = max_y.saturating_sub(min_y) + 1;
        // 拒绝紧贴文字的长条细水平分隔线 (<hr> / ────────)
        if cols >= long_rule_cols && y_span <= thin_y_limit {
            return false;
        }
        // 检测重复细虚线分隔符 (如 "---------"), 同时保留紧凑省略号 ("...")
        let is_thin_dash = y_span <= thin_y_limit && cols >= 2;
        if is_thin_dash {
            let mid_y = (min_y + max_y) / 2;
            if thin_dash_run == 0 {
                best_before_dashes = best;
                thin_dash_run = 1;
                thin_dash_mid_y = Some(mid_y);
                dash_span_start = first_col;
                best = Some(edge);
                return true;
            }
            if thin_dash_mid_y.is_some_and(|py| py.abs_diff(mid_y) <= 2) {
                thin_dash_run += 1;
                let total_dash_span = edge.abs_diff(dash_span_start) + 1;
                if thin_dash_run >= 4 || (thin_dash_run >= 3 && total_dash_span >= dash_rule_span) {
                    best = best_before_dashes;
                    return false;
                }
                best = Some(edge);
                return true;
            }
            // 新 Y 层的细笔画, 重启计数
            best_before_dashes = best;
            thin_dash_run = 1;
            thin_dash_mid_y = Some(mid_y);
            dash_span_start = first_col;
            best = Some(edge);
            return true;
        }
        thin_dash_run = 0;
        thin_dash_mid_y = None;
        best = Some(edge);
        true
    };

    let mut visit = |col_x: usize| -> bool {
        match classify(col_x) {
            EdgeColKind::Barrier => {
                let _ = finalize_cluster(
                    cur_cols,
                    cur_ink,
                    cur_min_y,
                    cur_max_y,
                    cur_first_col,
                    last_col,
                );
                cur_cols = 0;
                cur_ink = 0;
                cur_min_y = usize::MAX;
                cur_max_y = 0;
                false
            }
            EdgeColKind::Blank => {
                let ok = finalize_cluster(
                    cur_cols,
                    cur_ink,
                    cur_min_y,
                    cur_max_y,
                    cur_first_col,
                    last_col,
                );
                cur_cols = 0;
                cur_ink = 0;
                cur_min_y = usize::MAX;
                cur_max_y = 0;
                if !ok {
                    return false;
                }
                blank_run += 1;
                blank_run <= params.max_blank_gap
            }
            EdgeColKind::GlyphInk {
                count,
                min_y,
                max_y,
            } => {
                if cur_cols == 0 {
                    cur_first_col = col_x;
                }
                blank_run = 0;
                cur_cols += 1;
                cur_ink += count;
                cur_min_y = cur_min_y.min(min_y);
                cur_max_y = cur_max_y.max(max_y);
                last_col = col_x;
                true
            }
        }
    };

    let mut stopped_early = false;
    let mut hit_max_ext = false;
    if params.step_right {
        let start = params.start_x.min(params.limit_x);
        let end = start.saturating_add(params.max_ext).min(params.limit_x);
        hit_max_ext = end.saturating_sub(start) >= params.max_ext;
        for col_x in start..end {
            if !visit(col_x) {
                stopped_early = true;
                break;
            }
        }
    } else if params.start_x > params.limit_x {
        let end = params
            .start_x
            .saturating_sub(params.max_ext)
            .max(params.limit_x);
        hit_max_ext = params.start_x.saturating_sub(end) >= params.max_ext;
        for col_x in (end..params.start_x).rev() {
            if !visit(col_x) {
                stopped_early = true;
                break;
            }
        }
    }

    let ok_tail = finalize_cluster(
        cur_cols,
        cur_ink,
        cur_min_y,
        cur_max_y,
        cur_first_col,
        last_col,
    );
    // 若直抵 max_ext 仍未终止且正在延续细虚线序列, 回退到虚线前的最后真实字形边界
    if ok_tail && !stopped_early && hit_max_ext && thin_dash_run >= 2 {
        best = best_before_dashes;
    }
    best
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn sample_window_median_view(
    view: RgbView<'_>,
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
    scratch: &mut MedianScratch,
) -> Option<[u8; 3]> {
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let step_x = ((x1 - x0) / 32).max(1);
    let step_y = ((y1 - y0) / 12).max(1);
    scratch.clear();
    for y in (y0..y1).step_by(step_y) {
        for x in (x0..x1).step_by(step_x) {
            let rgb = view.rgb_at(x, y);
            scratch.rs.push(rgb[0]);
            scratch.gs.push(rgb[1]);
            scratch.bs.push(rgb[2]);
        }
    }
    scratch.finish_median()
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn extend_boxes_to_adjacent_ink_view(lines: &mut [TextLineBox], view: RgbView<'_>) {
    let w = view.width() as usize;
    let h = view.height() as usize;
    if lines.is_empty() || w < 8 || h < 4 || !view.is_valid() {
        return;
    }
    let snapshot: Vec<TextLineBox> = lines.to_vec();
    let mut scratch = MedianScratch::with_capacity(256);
    for (idx, line) in lines.iter_mut().enumerate() {
        let (left_limit, right_limit) = same_row_horizontal_limits(&snapshot, idx, w);
        let band_half = (line.h * 0.48).max(2.0);
        let gy0 = (line.mid_y() - band_half).floor().max(0.0) as usize;
        let gy1 = ((line.mid_y() + band_half).ceil().max(0.0) as usize).min(h);
        if gy1 <= gy0 + 2 {
            continue;
        }
        let gh = gy1 - gy0;
        let ext_half = (line.h * 0.68).max(band_half + 4.0);
        let ey0 = (line.mid_y() - ext_half).floor().max(0.0) as usize;
        let ey1 = ((line.mid_y() + ext_half).ceil().max(0.0) as usize).min(h);
        let ext_rows = ey1.saturating_sub(ey0);
        let check_divider = ext_rows >= gh + 4;

        let max_ext = (line.h * 2.0).ceil().max(8.0) as usize;
        let max_blank_gap = (line.h * 0.65).ceil().max(4.0) as usize;

        let classify_for_bg = |bg: [u8; 3], col_x: usize| -> EdgeColKind {
            let is_ink = |y: usize| -> bool {
                let rgb = view.rgb_at(col_x, y);
                let dr = rgb[0].abs_diff(bg[0]);
                let dg = rgb[1].abs_diff(bg[1]);
                let db = rgb[2].abs_diff(bg[2]);
                dr.max(dg).max(db) >= INK_RGB_DIFF_THRESHOLD
            };
            let mut band_ink = 0_usize;
            let mut min_y = usize::MAX;
            let mut max_y = 0_usize;
            for y in gy0..gy1 {
                if is_ink(y) {
                    band_ink += 1;
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
            }
            if band_ink == 0 {
                return EdgeColKind::Blank;
            }
            if check_divider {
                let mut ext_ink = band_ink;
                for y in ey0..gy0 {
                    if is_ink(y) {
                        ext_ink += 1;
                    }
                }
                for y in gy1..ey1 {
                    if is_ink(y) {
                        ext_ink += 1;
                    }
                }
                if ext_ink * 10 > ext_rows * 9 {
                    return EdgeColKind::Barrier;
                }
            }
            EdgeColKind::GlyphInk {
                count: band_ink,
                min_y,
                max_y,
            }
        };

        // 仅采样右侧外扩窗口自身的局部中位背景, 避免行内代码底色/徽章底色干扰行外标点检测
        let right_start = (line.right().ceil().max(0.0) as usize).min(right_limit);
        let right_end = right_start.saturating_add(max_ext).min(right_limit);
        if let Some(bg) =
            sample_window_median_view(view, right_start, right_end, gy0, gy1, &mut scratch)
            && let Some(ext_col) = scan_adjacent_glyph_edge(
                EdgeScanParams {
                    start_x: right_start,
                    limit_x: right_limit,
                    step_right: true,
                    band_h: gh,
                    line_h: line.h,
                    max_ext,
                    max_blank_gap,
                },
                &|col_x| classify_for_bg(bg, col_x),
            )
        {
            let new_right = ((ext_col + 1) as f32).min(right_limit as f32);
            if new_right > line.right() {
                line.w = new_right - line.x;
            }
        }

        // 仅采样左侧外扩窗口自身的局部中位背景
        let left_start = (line.x.floor().max(0.0) as usize).min(w);
        let left_end = left_start.saturating_sub(max_ext).max(left_limit);
        if let Some(bg) =
            sample_window_median_view(view, left_end, left_start, gy0, gy1, &mut scratch)
            && let Some(ext_col) = scan_adjacent_glyph_edge(
                EdgeScanParams {
                    start_x: left_start,
                    limit_x: left_limit,
                    step_right: false,
                    band_h: gh,
                    line_h: line.h,
                    max_ext,
                    max_blank_gap,
                },
                &|col_x| classify_for_bg(bg, col_x),
            )
        {
            let new_x = (ext_col as f32).max(left_limit as f32);
            if new_x < line.x {
                let old_right = line.right();
                line.x = new_x;
                line.w = (old_right - new_x).max(line.w);
            }
        }
    }
}

#[cfg(test)]
pub(super) fn extend_boxes_to_adjacent_ink_rgba(
    lines: &mut [TextLineBox],
    rgba: &[u8],
    img_w: u32,
    img_h: u32,
) {
    extend_boxes_to_adjacent_ink_view(
        lines,
        RgbView::Rgba {
            data: rgba,
            width: img_w,
            height: img_h,
        },
    );
}

#[cfg(not(target_os = "macos"))]
pub(super) fn sample_window_median_gray(
    gray: &[u8],
    img_w: usize,
    x0: usize,
    x1: usize,
    y0: usize,
    y1: usize,
    vals: &mut Vec<u8>,
) -> Option<u8> {
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let step_x = ((x1 - x0) / 32).max(1);
    let step_y = ((y1 - y0) / 12).max(1);
    vals.clear();
    for y in (y0..y1).step_by(step_y) {
        let row = y * img_w;
        for x in (x0..x1).step_by(step_x) {
            vals.push(gray[row + x]);
        }
    }
    if vals.is_empty() {
        return None;
    }
    vals.sort_unstable();
    Some(vals[vals.len() / 2])
}

#[cfg(not(target_os = "macos"))]
pub(super) fn extend_boxes_to_adjacent_ink_gray(
    lines: &mut [TextLineBox],
    gray: &[u8],
    img_w: u32,
    img_h: u32,
) {
    let w = img_w as usize;
    let h = img_h as usize;
    if lines.is_empty() || w < 8 || h < 4 || gray.len() < w * h {
        return;
    }
    let snapshot: Vec<TextLineBox> = lines.to_vec();
    let mut vals = Vec::with_capacity(256);
    for (idx, line) in lines.iter_mut().enumerate() {
        let (left_limit, right_limit) = same_row_horizontal_limits(&snapshot, idx, w);
        let band_half = (line.h * 0.48).max(2.0);
        let gy0 = (line.mid_y() - band_half).floor().max(0.0) as usize;
        let gy1 = ((line.mid_y() + band_half).ceil().max(0.0) as usize).min(h);
        if gy1 <= gy0 + 2 {
            continue;
        }
        let gh = gy1 - gy0;
        let ext_half = (line.h * 0.68).max(band_half + 4.0);
        let ey0 = (line.mid_y() - ext_half).floor().max(0.0) as usize;
        let ey1 = ((line.mid_y() + ext_half).ceil().max(0.0) as usize).min(h);
        let ext_rows = ey1.saturating_sub(ey0);
        let check_divider = ext_rows >= gh + 4;

        let max_ext = (line.h * 2.0).ceil().max(8.0) as usize;
        let max_blank_gap = (line.h * 0.65).ceil().max(4.0) as usize;

        let classify_for_bg = |bg: u8, col_x: usize| -> EdgeColKind {
            let is_ink =
                |y: usize| -> bool { gray[y * w + col_x].abs_diff(bg) >= INK_GRAY_DIFF_THRESHOLD };
            let mut band_ink = 0_usize;
            let mut min_y = usize::MAX;
            let mut max_y = 0_usize;
            for y in gy0..gy1 {
                if is_ink(y) {
                    band_ink += 1;
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
            }
            if band_ink == 0 {
                return EdgeColKind::Blank;
            }
            if check_divider {
                let mut ext_ink = band_ink;
                for y in ey0..gy0 {
                    if is_ink(y) {
                        ext_ink += 1;
                    }
                }
                for y in gy1..ey1 {
                    if is_ink(y) {
                        ext_ink += 1;
                    }
                }
                if ext_ink * 10 > ext_rows * 9 {
                    return EdgeColKind::Barrier;
                }
            }
            EdgeColKind::GlyphInk {
                count: band_ink,
                min_y,
                max_y,
            }
        };

        let right_start = (line.right().ceil().max(0.0) as usize).min(right_limit);
        let right_end = right_start.saturating_add(max_ext).min(right_limit);
        if let Some(bg) =
            sample_window_median_gray(gray, w, right_start, right_end, gy0, gy1, &mut vals)
            && let Some(ext_col) = scan_adjacent_glyph_edge(
                EdgeScanParams {
                    start_x: right_start,
                    limit_x: right_limit,
                    step_right: true,
                    band_h: gh,
                    line_h: line.h,
                    max_ext,
                    max_blank_gap,
                },
                &|col_x| classify_for_bg(bg, col_x),
            )
        {
            let new_right = ((ext_col + 1) as f32).min(right_limit as f32);
            if new_right > line.right() {
                line.w = new_right - line.x;
            }
        }

        let left_start = (line.x.floor().max(0.0) as usize).min(w);
        let left_end = left_start.saturating_sub(max_ext).max(left_limit);
        if let Some(bg) =
            sample_window_median_gray(gray, w, left_end, left_start, gy0, gy1, &mut vals)
            && let Some(ext_col) = scan_adjacent_glyph_edge(
                EdgeScanParams {
                    start_x: left_start,
                    limit_x: left_limit,
                    step_right: false,
                    band_h: gh,
                    line_h: line.h,
                    max_ext,
                    max_blank_gap,
                },
                &|col_x| classify_for_bg(bg, col_x),
            )
        {
            let new_x = (ext_col as f32).max(left_limit as f32);
            if new_x < line.x {
                let old_right = line.right();
                line.x = new_x;
                line.w = (old_right - new_x).max(line.w);
            }
        }
    }
}

pub(super) fn same_column_vertical_limits(
    lines: &[TextLineBox],
    idx: usize,
    img_h: usize,
) -> (usize, usize) {
    let li = lines[idx];
    let mut scan_y0 = (li.y - li.h * 0.15).floor().max(0.0) as usize;
    let mut scan_y1 = ((li.bottom() + li.h * 0.15).ceil().max(0.0) as usize).min(img_h);
    for (j, &lj) in lines.iter().enumerate() {
        if idx == j {
            continue;
        }
        let horiz_overlap = li.right().min(lj.right()) - li.x.max(lj.x);
        let left_aligned = (li.x - lj.x).abs() <= li.h.max(lj.h) * 1.5;
        if horiz_overlap <= 0.0 && !left_aligned {
            continue;
        }
        let dy = lj.mid_y() - li.mid_y();
        if dy.abs() <= li.h.min(lj.h) * 0.45 {
            continue;
        }
        if dy < 0.0 {
            let sep = if j < idx {
                // 上方相邻行已在前序迭代完成真实墨迹精修, 直接以其真实底边作为安全上界, 避免 Vision 下偏中点裁切本行顶边
                if lj.bottom() <= li.y {
                    (lj.bottom() + li.y) * 0.5
                } else {
                    lj.bottom()
                }
            } else if lj.bottom() <= li.y {
                (lj.bottom() + li.y) * 0.5
            } else {
                (lj.mid_y() * li.h + li.mid_y() * lj.h) / (li.h + lj.h).max(1.0)
            };
            scan_y0 = scan_y0.max(sep.ceil().max(0.0) as usize);
        } else {
            let sep = if li.bottom() <= lj.y {
                (li.bottom() + lj.y) * 0.5
            } else {
                (li.mid_y() * lj.h + lj.mid_y() * li.h) / (li.h + lj.h).max(1.0)
            };
            scan_y1 = scan_y1.min((sep.floor().max(0.0) as usize).min(img_h));
        }
    }
    (scan_y0, scan_y1)
}

/// 从 `row_has_ink[0..scan_len]` 中按空行分段 (桥接 <= 2px 内部空隙如 `i`/`j` 字母点, 在 >= 3px 行间空白处切分),
/// 选取最匹配原行视觉中心与跨度的主字形带, 防止相邻行边缘墨迹跨空白混入.
pub(super) fn primary_vertical_ink_run(
    row_has_ink: &[bool],
    scan_y0: usize,
    orig_y: f32,
    orig_h: f32,
) -> Option<(usize, usize)> {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut y = 0_usize;
    while y < row_has_ink.len() {
        if !row_has_ink[y] {
            y += 1;
            continue;
        }
        let run_start = y;
        let mut run_end = y;
        let mut blank_gap = 0_usize;
        y += 1;
        while y < row_has_ink.len() {
            if row_has_ink[y] {
                run_end = y;
                blank_gap = 0;
            } else {
                blank_gap += 1;
                if blank_gap >= 3 {
                    break;
                }
            }
            y += 1;
        }
        runs.push((scan_y0 + run_start, scan_y0 + run_end));
    }
    if runs.is_empty() {
        return None;
    }
    let orig_bot = orig_y + orig_h;
    let orig_mid = orig_y + orig_h * 0.5;
    runs.into_iter().max_by(|&(a0, a1), &(b0, b1)| {
        let ah = (a1 - a0 + 1) as f32;
        let bh = (b1 - b0 + 1) as f32;
        let a_ov = (orig_bot.min((a1 + 1) as f32) - orig_y.max(a0 as f32)).max(0.0);
        let b_ov = (orig_bot.min((b1 + 1) as f32) - orig_y.max(b0 as f32)).max(0.0);
        let a_score = a_ov + ah * 0.25 - ((a0 as f32 + ah * 0.5) - orig_mid).abs() * 0.15;
        let b_score = b_ov + bh * 0.25 - ((b0 as f32 + bh * 0.5) - orig_mid).abs() * 0.15;
        a_score.total_cmp(&b_score)
    })
}

/// 基于全分辨率像素精修每行真实字形垂直墨迹包络 `[ink_top..=ink_bot]`, 消除 Vision 下偏的 `mid_y` 与虚高框.
#[cfg(any(target_os = "macos", test))]
pub(super) fn refine_line_vertical_ink_view(lines: &mut [TextLineBox], view: RgbView<'_>) {
    let w = view.width() as usize;
    let h = view.height() as usize;
    if lines.is_empty() || w < 8 || h < 8 || !view.is_valid() {
        return;
    }
    let mut scratch = MedianScratch::with_capacity(256);
    let mut row_has_ink: Vec<bool> = Vec::new();
    for idx in 0..lines.len() {
        let (scan_y0, scan_y1) = same_column_vertical_limits(lines, idx, h);
        let line = &mut lines[idx];
        let x0 = (line.x.floor().max(0.0) as usize).min(w);
        let x1 = (line.right().ceil().max(0.0) as usize).min(w);
        if x1 <= x0 + 2 || scan_y1 <= scan_y0 + 4 {
            continue;
        }
        let Some(bg) = sample_window_median_view(view, x0, x1, scan_y0, scan_y1, &mut scratch)
        else {
            continue;
        };
        let step_x = ((x1 - x0) / 256).max(1);
        let sampled_cols = (x1 - x0).div_ceil(step_x);
        let min_row_cols = 2_usize.min(sampled_cols);
        row_has_ink.clear();
        row_has_ink.resize(scan_y1 - scan_y0, false);
        for (slot, y) in row_has_ink.iter_mut().zip(scan_y0..scan_y1) {
            let mut ink_cols = 0_usize;
            for x in (x0..x1).step_by(step_x) {
                let rgb = view.rgb_at(x, y);
                let dr = rgb[0].abs_diff(bg[0]);
                let dg = rgb[1].abs_diff(bg[1]);
                let db = rgb[2].abs_diff(bg[2]);
                if dr.max(dg).max(db) >= INK_RGB_DIFF_THRESHOLD {
                    ink_cols += 1;
                    if ink_cols >= min_row_cols {
                        *slot = true;
                        break;
                    }
                }
            }
        }
        if let Some((ink_top, ink_bot)) =
            primary_vertical_ink_run(&row_has_ink, scan_y0, line.y, line.h)
            && ink_bot > ink_top + 4
        {
            let ink_h = (ink_bot - ink_top + 1) as f32;
            if ink_h >= 6.0 && (line.h * 0.35..=line.h * 1.25).contains(&ink_h) {
                line.y = ink_top as f32;
                line.h = ink_h;
            }
        }
    }
}

#[cfg(test)]
pub(super) fn refine_line_vertical_ink_rgba(
    lines: &mut [TextLineBox],
    rgba: &[u8],
    img_w: u32,
    img_h: u32,
) {
    refine_line_vertical_ink_view(
        lines,
        RgbView::Rgba {
            data: rgba,
            width: img_w,
            height: img_h,
        },
    );
}

#[cfg(not(target_os = "macos"))]
pub(super) fn refine_line_vertical_ink_gray(
    lines: &mut [TextLineBox],
    gray: &[u8],
    img_w: u32,
    img_h: u32,
) {
    let w = img_w as usize;
    let h = img_h as usize;
    if lines.is_empty() || w < 8 || h < 8 || gray.len() < w * h {
        return;
    }
    let mut vals = Vec::with_capacity(256);
    let mut row_has_ink: Vec<bool> = Vec::new();
    for idx in 0..lines.len() {
        let (scan_y0, scan_y1) = same_column_vertical_limits(lines, idx, h);
        let line = &mut lines[idx];
        let x0 = (line.x.floor().max(0.0) as usize).min(w);
        let x1 = (line.right().ceil().max(0.0) as usize).min(w);
        if x1 <= x0 + 2 || scan_y1 <= scan_y0 + 4 {
            continue;
        }
        let Some(bg) = sample_window_median_gray(gray, w, x0, x1, scan_y0, scan_y1, &mut vals)
        else {
            continue;
        };
        let step_x = ((x1 - x0) / 256).max(1);
        let sampled_cols = (x1 - x0).div_ceil(step_x);
        let min_row_cols = 2_usize.min(sampled_cols);
        row_has_ink.clear();
        row_has_ink.resize(scan_y1 - scan_y0, false);
        for (slot, y) in row_has_ink.iter_mut().zip(scan_y0..scan_y1) {
            let row = y * w;
            let mut ink_cols = 0_usize;
            for x in (x0..x1).step_by(step_x) {
                if gray[row + x].abs_diff(bg) >= INK_GRAY_DIFF_THRESHOLD {
                    ink_cols += 1;
                    if ink_cols >= min_row_cols {
                        *slot = true;
                        break;
                    }
                }
            }
        }
        if let Some((ink_top, ink_bot)) =
            primary_vertical_ink_run(&row_has_ink, scan_y0, line.y, line.h)
            && ink_bot > ink_top + 4
        {
            let ink_h = (ink_bot - ink_top + 1) as f32;
            if ink_h >= 6.0 && (line.h * 0.35..=line.h * 1.25).contains(&ink_h) {
                line.y = ink_top as f32;
                line.h = ink_h;
            }
        }
    }
}

/// 跨行归一化同字号行高, 消除纯小写/无升降部行与 CJK/带下划线行之间的高度抖动, 忠实保留真实字形高度并按单倍行距中位数防溢出.
pub(super) fn normalize_line_heights(lines: &mut [TextLineBox], max_y_bound: f32) {
    let n = lines.len();
    if n < 2 {
        return;
    }

    // 1. 计算每行同栏最近上下相邻行距与邻行高度
    let mut above: Vec<Option<(f32, f32)>> = vec![None; n];
    let mut below: Vec<Option<(f32, f32)>> = vec![None; n];
    let mut min_col_pitch: Vec<Option<f32>> = vec![None; n];

    for (i, &li) in lines.iter().enumerate() {
        let mut best_above: Option<(f32, f32)> = None;
        let mut best_below: Option<(f32, f32)> = None;
        for (j, &lj) in lines.iter().enumerate() {
            if i == j {
                continue;
            }
            let horiz_overlap = li.right().min(lj.right()) - li.x.max(lj.x);
            let left_aligned = (li.x - lj.x).abs() <= li.h.max(lj.h) * 1.5;
            if horiz_overlap <= 0.0 && !left_aligned {
                continue;
            }
            let dy = lj.mid_y() - li.mid_y();
            let abs_dy = dy.abs();
            if abs_dy <= li.h.min(lj.h) * 0.45 {
                continue;
            }
            if dy < 0.0 {
                if best_above.is_none_or(|(d, _)| abs_dy < d) {
                    best_above = Some((abs_dy, lj.h));
                }
            } else if best_below.is_none_or(|(d, _)| abs_dy < d) {
                best_below = Some((abs_dy, lj.h));
            }
        }
        above[i] = best_above;
        below[i] = best_below;
        let calc_pitch = |(abs_dy, nb_h): (f32, f32)| -> f32 {
            // 当相邻行显著更矮时 (如 46px 标题下方紧跟 24px 正文), 用边到边可用净空折算等效行距, 避免误压标题高度
            if nb_h < li.h * 0.72 {
                (2.0 * (abs_dy - nb_h * 0.57)).max(8.0)
            } else {
                abs_dy
            }
        };
        min_col_pitch[i] = match (best_above, best_below) {
            (Some(a), Some(b)) => Some(calc_pitch(a).min(calc_pitch(b))),
            (Some(a), None) => Some(calc_pitch(a)),
            (None, Some(b)) => Some(calc_pitch(b)),
            (None, None) => None,
        };
    }

    // 2. 挽救同栏规则行距中的偏矮纯小写/无升降部行 (如 "a = c + x"), 同时避免误拉标题下的独立正文段
    let mut working_h: Vec<f32> = lines.iter().map(|l| l.h).collect();
    for (i, line) in lines.iter().enumerate() {
        let hi = line.h;
        let has_close_peer = lines
            .iter()
            .enumerate()
            .any(|(j, lj)| j != i && lj.h.max(hi) <= lj.h.min(hi) * 1.25);

        if let (Some((da, ha)), Some((db, hb))) = (above[i], below[i]) {
            let ref_min = ha.min(hb);
            let ref_max = ha.max(hb);
            if ref_max <= ref_min * 1.38
                && da <= ref_max * 2.4
                && db <= ref_max * 2.4
                && (ref_min * 0.45..ref_min * 0.78).contains(&hi)
            {
                working_h[i] = (ha + hb) * 0.5;
                continue;
            }
        }

        if !has_close_peer {
            let single_neighbor = match (above[i], below[i]) {
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (Some(a), Some(b)) => {
                    if a.0 <= b.0 {
                        Some(a)
                    } else {
                        Some(b)
                    }
                }
                (None, None) => None,
            };
            if let Some((dn, hn)) = single_neighbor
                && dn <= hn * 2.4
                && (hn * 0.55..hn * 0.78).contains(&hi)
            {
                working_h[i] = hn;
            }
        }
    }

    // 3. 按行高全局聚类为同字号分组 (<= 1.38x 组内中位数且不发生链式漂移)
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| working_h[a].total_cmp(&working_h[b]));

    let mut cohorts: Vec<Vec<usize>> = Vec::new();
    for idx in order {
        let h = working_h[idx];
        let joins_last = if let Some(last) = cohorts.last() {
            let first_h = working_h[last[0]];
            let med_h = working_h[last[last.len() / 2]];
            h <= med_h * 1.38 && h <= first_h * 1.48
        } else {
            false
        };
        if joins_last {
            if let Some(last) = cohorts.last_mut() {
                last.push(idx);
            }
        } else {
            cohorts.push(vec![idx]);
        }
    }

    // 4. 每组统一为 p80 真实字形基准高度, 按单倍行距中位数 (p50) * 0.96 封顶, 绝不将字形框压矮于实际字形墨迹
    for cohort in cohorts {
        let mut hs: Vec<f32> = cohort.iter().map(|&i| working_h[i]).collect();
        hs.sort_by(f32::total_cmp);
        let mut canon_h = percentile_sorted(&hs, 0.80);

        let mut valid_pitches: Vec<f32> = cohort
            .iter()
            .filter_map(|&i| min_col_pitch[i])
            .filter(|&p| p >= canon_h * 0.75 && p >= 8.0)
            .collect();
        if !valid_pitches.is_empty() {
            valid_pitches.sort_by(f32::total_cmp);
            let min_valid = valid_pitches[0];
            let single_spaced: Vec<f32> = valid_pitches
                .iter()
                .copied()
                .filter(|&p| p <= min_valid * 1.8)
                .collect();
            let typical_pitch = if single_spaced.is_empty() {
                percentile_sorted(&valid_pitches, 0.50)
            } else {
                percentile_sorted(&single_spaced, 0.50)
            };
            canon_h = canon_h.min(typical_pitch * 0.96);
        }

        let final_h = canon_h.max(6.0);
        for idx in cohort {
            let mid_y = lines[idx].mid_y();
            let clamped_y = if max_y_bound.is_finite() && max_y_bound > final_h {
                (mid_y - final_h * 0.5).clamp(0.0, max_y_bound - final_h)
            } else {
                (mid_y - final_h * 0.5).max(0.0)
            };
            lines[idx].y = clamped_y;
            lines[idx].h = final_h;
        }
    }
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn is_single_symbol_or_punct(s: &str) -> bool {
    let mut chars = s.chars();
    let Some(ch) = chars.next() else {
        return true;
    };
    chars.next().is_none() && !ch.is_alphanumeric()
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn is_cjk_or_fullwidth(ch: char) -> bool {
    let c = ch as u32;
    (0x2e80..=0x9fff).contains(&c)
        || (0x3000..=0x303f).contains(&c)
        || (0x3040..=0x30ff).contains(&c)
        || (0x3400..=0x4dbf).contains(&c)
        || (0xac00..=0xd7af).contains(&c)
        || (0xf900..=0xfaff).contains(&c)
        || (0xff00..=0xffef).contains(&c)
        || (0x20000..=0x2a6df).contains(&c)
}

#[cfg(any(target_os = "macos", test))]
pub(super) fn join_line_fragments(parts: &[String]) -> String {
    let mut out = String::new();
    for part in parts {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        if !out.is_empty() {
            let prev_cjk = out.chars().last().is_some_and(is_cjk_or_fullwidth);
            let next_cjk = trimmed.chars().next().is_some_and(is_cjk_or_fullwidth);
            if !prev_cjk && !next_cjk {
                out.push(' ');
            }
        }
        out.push_str(trimmed);
    }
    out
}

#[cfg(not(target_os = "macos"))]
pub(super) fn detect_text_lines_projection_gray(
    det_w: u32,
    det_h: u32,
    gray: &[u8],
    orig_w: u32,
    orig_h: u32,
) -> Vec<TextLineBox> {
    let w = det_w as usize;
    let h = det_h as usize;
    let sx_scale = (orig_w as f32) / (det_w as f32);
    let sy_scale = (orig_h as f32) / (det_h as f32);

    // 逐行计算高对比横向边缘密度与活跃 X 跨度
    let mut row_bounds: Vec<Option<(usize, usize)>> = vec![None; h];
    for (y, slot) in row_bounds.iter_mut().enumerate() {
        let row = &gray[y * w..(y + 1) * w];
        let mut transitions = 0_u32;
        let mut min_x = w;
        let mut max_x = 0_usize;
        let mut prev_luma = row[0];
        for (x, &luma) in row.iter().enumerate().skip(1) {
            if luma.abs_diff(prev_luma) >= 34 {
                transitions += 1;
                min_x = min_x.min(x);
                max_x = max_x.max(x);
            }
            prev_luma = luma;
        }
        if transitions >= 6 && max_x > min_x + 8 {
            *slot = Some((min_x, max_x));
        }
    }

    let mut out = Vec::new();
    let mut y = 0;
    while y < h {
        let Some((mut lx, mut rx)) = row_bounds[y] else {
            y += 1;
            continue;
        };
        let y0 = y;
        let mut y1 = y;
        y += 1;
        while y < h {
            if let Some((a, b)) = row_bounds[y] {
                lx = lx.min(a);
                rx = rx.max(b);
                y1 = y;
                y += 1;
            } else if y + 1 < h && row_bounds[y + 1].is_some() {
                y += 1;
            } else {
                break;
            }
        }
        let line_h = y1 - y0 + 1;
        if (6..=120).contains(&line_h) && rx > lx + 10 {
            out.push(TextLineBox {
                x: (lx as f32) * sx_scale,
                y: (y0 as f32) * sy_scale,
                w: ((rx - lx + 1) as f32) * sx_scale,
                h: (line_h as f32) * sy_scale,
            });
        }
    }
    out
}
