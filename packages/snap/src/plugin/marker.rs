use crate::coords::CanvasLocalPt;
use crate::ocr::TextLineBox;
use crate::plugin::{
    ARROW_PALETTE, AnnotationOp, CanvasToolPlugin, DrawPrimitive, MARKER_WIDTHS, MarkerStyle,
    Modifiers, ToolEvent, ToolGroup, ToolMeta, ToolOutput,
};
use crate::scene::CanvasBounds;

/// 荧光马克笔相对真实字形行高的目标上下总留白比例 (与最小/最大物理 pt 余量协同, 约上下各 ~1mm).
const SNAPPED_BAR_PAD_RATIO: f32 = 0.32;

/// 同视觉行内允许连续桥接的最大内联缺口倍率 (相对高亮带高度; 远小于独立分栏间距).
const INLINE_GAP_BRIDGE_RATIO: f32 = 6.5;

/// 单行归一化后的高亮带几何指标 (基于物理像素).
#[derive(Debug, Clone, Copy, PartialEq)]
struct ResolvedLineMetric {
    row_id: usize,
    center_y: f32,
    canon_h: f32,
    pitch_limit: Option<f32>,
}

/// 荧光半透明马克笔刷 (`builtin.marker`, 快捷键 `D`):
/// 默认开启本地离线文字行智能识别吸附 (单行划词、单击整行、跨行扫选自动贴齐统一行高; 无文字区不触发绘制; 按住 `Option/Alt` 或关闭吸附按钮切换自由涂抹, `Shift` 锁定水平/垂直直线).
#[derive(Debug, Clone)]
pub struct MarkerPlugin {
    pub color: [u8; 4],
    pub width_pt: f32,
    pub scale: f32,
    pub text_snap: bool,
    pub style: MarkerStyle,
    text_lines: Vec<TextLineBox>,
    line_metrics: Vec<ResolvedLineMetric>,
    points: Vec<CanvasLocalPt>,
    anchor: Option<CanvasLocalPt>,
    snapped_anchor_line: Option<usize>,
}

impl Default for MarkerPlugin {
    fn default() -> Self {
        Self {
            color: ARROW_PALETTE[0],
            width_pt: MARKER_WIDTHS[1],
            scale: 1.0,
            text_snap: true,
            style: MarkerStyle::Highlight,
            text_lines: Vec::new(),
            line_metrics: Vec::new(),
            points: Vec::new(),
            anchor: None,
            snapped_anchor_line: None,
        }
    }
}

impl MarkerPlugin {
    #[must_use]
    pub fn width_px(&self) -> f32 {
        (self.width_pt * self.scale.max(1.0)).clamp(6.0, 72.0)
    }

    pub fn set_text_lines(&mut self, lines: Vec<TextLineBox>) {
        let clean: Vec<TextLineBox> = lines
            .into_iter()
            .filter(|l| {
                l.x.is_finite()
                    && l.y.is_finite()
                    && l.w.is_finite()
                    && l.h.is_finite()
                    && l.w >= 4.0
                    && l.h >= 4.0
            })
            .collect();
        let (ordered, row_ids) = Self::order_by_visual_rows(clean);
        self.line_metrics = Self::resolve_line_metrics(&ordered, &row_ids);
        self.text_lines = ordered;
        self.snapped_anchor_line = None;
    }

    pub fn clear_text_lines(&mut self) {
        self.text_lines.clear();
        self.line_metrics.clear();
        self.snapped_anchor_line = None;
    }

    #[must_use]
    pub fn text_lines(&self) -> &[TextLineBox] {
        &self.text_lines
    }

    #[cfg_attr(not(test), allow(dead_code))]
    #[must_use]
    pub fn hovered_text_line(&self, pos: CanvasLocalPt, alt_held: bool) -> Option<TextLineBox> {
        if !self.text_snap || alt_held || self.text_lines.is_empty() {
            return None;
        }
        self.find_line_index(pos).map(|idx| self.text_lines[idx])
    }

    /// 返回悬停文本行对应的归一化高亮包围盒, 与最终提交的吸附高亮条高度 1:1 一致.
    #[must_use]
    pub fn hovered_text_band(&self, pos: CanvasLocalPt, alt_held: bool) -> Option<CanvasBounds> {
        if !self.text_snap || alt_held || self.text_lines.is_empty() {
            return None;
        }
        self.find_line_index(pos).map(|idx| self.line_band(idx))
    }

    #[inline]
    fn is_freehand_allowed(&self, modifiers: Modifiers) -> bool {
        !self.text_snap || modifiers.alt
    }

    /// 先按视觉基线聚成行再按「行自上而下 -> 行内严格从左到右」稳定排序, 消除浮点 `mid_y` 微差导致的左右倒置.
    fn order_by_visual_rows(mut lines: Vec<TextLineBox>) -> (Vec<TextLineBox>, Vec<usize>) {
        if lines.is_empty() {
            return (Vec::new(), Vec::new());
        }
        lines.sort_by(|a, b| {
            a.mid_y()
                .total_cmp(&b.mid_y())
                .then_with(|| a.x.total_cmp(&b.x))
        });

        struct RowCluster {
            boxes: Vec<TextLineBox>,
            weight_sum: f32,
            weighted_mid_y: f32,
            weighted_h: f32,
            top: f32,
            bottom: f32,
        }

        impl RowCluster {
            fn mid_y(&self) -> f32 {
                self.weighted_mid_y / self.weight_sum.max(1.0)
            }

            fn h(&self) -> f32 {
                self.weighted_h / self.weight_sum.max(1.0)
            }
        }

        let mut rows: Vec<RowCluster> = Vec::new();
        for b in lines {
            let mut best_row: Option<(usize, f32)> = None;
            for (r_idx, row) in rows.iter().enumerate() {
                let row_mid = row.mid_y();
                let row_h = row.h();
                let min_h = row_h.min(b.h);
                let dy = (b.mid_y() - row_mid).abs();
                let overlap = (row.bottom.min(b.bottom()) - row.top.max(b.y)).max(0.0);
                if (dy <= min_h * 0.55 || overlap >= min_h * 0.45)
                    && best_row.is_none_or(|(_, best_dy)| dy < best_dy)
                {
                    best_row = Some((r_idx, dy));
                }
            }
            let w = b.w.max(1.0);
            if let Some((r_idx, _)) = best_row {
                let row = &mut rows[r_idx];
                row.boxes.push(b);
                row.weight_sum += w;
                row.weighted_mid_y += b.mid_y() * w;
                row.weighted_h += b.h * w;
                row.top = row.top.min(b.y);
                row.bottom = row.bottom.max(b.bottom());
            } else {
                rows.push(RowCluster {
                    boxes: vec![b],
                    weight_sum: w,
                    weighted_mid_y: b.mid_y() * w,
                    weighted_h: b.h * w,
                    top: b.y,
                    bottom: b.bottom(),
                });
            }
        }

        rows.sort_by(|a, b| a.mid_y().total_cmp(&b.mid_y()));

        let total: usize = rows.iter().map(|r| r.boxes.len()).sum();
        let mut ordered = Vec::with_capacity(total);
        let mut row_ids = Vec::with_capacity(total);
        for (row_id, mut row) in rows.into_iter().enumerate() {
            row.boxes.sort_by(|a, b| a.x.total_cmp(&b.x));
            for b in row.boxes {
                ordered.push(b);
                row_ids.push(row_id);
            }
        }
        (ordered, row_ids)
    }

    fn resolve_line_metrics(lines: &[TextLineBox], row_ids: &[usize]) -> Vec<ResolvedLineMetric> {
        let n = lines.len();
        if n == 0 {
            return Vec::new();
        }

        // 1. 计算同栏最近邻纵向行距 (min_col_pitch + neighbor_h), 供瘦小纯小写行补救
        let mut min_col_pitch: Vec<Option<f32>> = vec![None; n];
        let mut neighbor_h: Vec<Option<f32>> = vec![None; n];
        for (i, &li) in lines.iter().enumerate() {
            let mut best: Option<(f32, f32)> = None;
            for (j, &lj) in lines.iter().enumerate() {
                if i == j || row_ids[i] == row_ids[j] {
                    continue;
                }
                let x_tol = li.h.max(lj.h) * 0.5;
                let overlaps_x = li.right() + x_tol >= lj.x && lj.right() + x_tol >= li.x;
                if !overlaps_x {
                    continue;
                }
                let dy = (lj.mid_y() - li.mid_y()).abs();
                if dy <= li.h.min(lj.h) * 0.65 {
                    continue;
                }
                if best.is_none_or(|(bd, _)| dy < bd) {
                    best = Some((dy, lj.h));
                }
            }
            if let Some((dy, nh)) = best {
                min_col_pitch[i] = Some(dy);
                neighbor_h[i] = Some(nh);
            }
        }

        // 2. 对同栏紧邻中因仅含小写无上下伸字母而过矮的行做高度补救, 确保归入同字号队列
        //    同时严防将大号标题下方的独立小字号副标题误提升至标题行高
        let mut eff_h: Vec<f32> = lines.iter().map(|l| l.h).collect();
        for i in 0..n {
            let hi = lines[i].h;
            let has_close_peer = lines
                .iter()
                .enumerate()
                .any(|(j, lj)| j != i && hi.max(lj.h) <= hi.min(lj.h) * 1.25);
            if !has_close_peer
                && let (Some(pitch), Some(nh)) = (min_col_pitch[i], neighbor_h[i])
                && (nh * 0.55..nh * 0.72).contains(&hi)
                && nh <= pitch * 0.95
                && pitch <= nh * 2.4
            {
                eff_h[i] = nh;
            }
        }

        // 3. 按有效行高聚类成同字号队列 (兼顾相对中位数 <= 1.38x 与相对队列首元素 <= 1.48x 防链式漂移)
        let mut order: Vec<usize> = (0..n).collect();
        order.sort_by(|&a, &b| eff_h[a].total_cmp(&eff_h[b]));

        let mut cohorts: Vec<Vec<usize>> = Vec::new();
        for idx in order {
            let h = eff_h[idx];
            let belongs = if let Some(last) = cohorts.last() {
                let med = Self::sorted_percentile(last, &eff_h, 0.50);
                h <= med * 1.38 && h <= eff_h[last[0]] * 1.48
            } else {
                false
            };
            if belongs {
                if let Some(last) = cohorts.last_mut() {
                    last.push(idx);
                }
            } else {
                cohorts.push(vec![idx]);
            }
        }

        let mut cohort_id = vec![0_usize; n];
        let mut cohort_canons = Vec::with_capacity(cohorts.len());
        for (cid, cohort) in cohorts.iter().enumerate() {
            let canon_h = Self::sorted_percentile(cohort, &eff_h, 0.65);
            cohort_canons.push(canon_h);
            for &idx in cohort {
                cohort_id[idx] = cid;
            }
        }

        // 4. 在同字号队列建立后计算队列内同字号行距与异字号非对称净空, 确保被补救的瘦小行与同段保持 0px 高度差
        let mut min_same_size_pitch: Vec<Option<f32>> = vec![None; n];
        let mut min_foreign_clearance: Vec<Option<f32>> = vec![None; n];
        for (i, &li) in lines.iter().enumerate() {
            let cid_i = cohort_id[i];
            let hi = cohort_canons[cid_i];
            let mut best_same: Option<f32> = None;
            let mut best_foreign: Option<f32> = None;
            for (j, &lj) in lines.iter().enumerate() {
                if i == j || row_ids[i] == row_ids[j] {
                    continue;
                }
                let x_tol = li.h.max(lj.h) * 0.5;
                let overlaps_x = li.right() + x_tol >= lj.x && lj.right() + x_tol >= li.x;
                if !overlaps_x {
                    continue;
                }
                let dy = (lj.mid_y() - li.mid_y()).abs();
                if dy <= li.h.min(lj.h) * 0.65 {
                    continue;
                }
                let cid_j = cohort_id[j];
                if cid_i == cid_j {
                    if best_same.is_none_or(|bs| dy < bs) {
                        best_same = Some(dy);
                    }
                } else {
                    let hj = cohort_canons[cid_j];
                    let clear = if hj < hi {
                        (2.0 * (dy - hj * 0.65)).max(dy * 0.5)
                    } else {
                        (2.0 * (dy - hj * 0.65)).max(hi * 0.85)
                    };
                    if best_foreign.is_none_or(|bc| clear < bc) {
                        best_foreign = Some(clear);
                    }
                }
            }
            min_same_size_pitch[i] = best_same;
            min_foreign_clearance[i] = best_foreign;
        }

        let mut canon_heights = vec![0.0_f32; n];
        let mut pitch_limits: Vec<Option<f32>> = vec![None; n];
        for (cid, cohort) in cohorts.into_iter().enumerate() {
            let canon_h = cohort_canons[cid];

            // 同字号队列采用单倍行距的中位数 (p50) 而非最小值, 避免个别抖动行把整段 40 行高亮压矮
            let mut tight_pitches: Vec<f32> = cohort
                .iter()
                .filter_map(|&i| min_same_size_pitch[i])
                .filter(|&p| p >= canon_h * 0.85 && p <= canon_h * 2.2)
                .collect();
            let cohort_pitch = if tight_pitches.is_empty() {
                None
            } else {
                tight_pitches.sort_by(f32::total_cmp);
                let min_valid = tight_pitches[0];
                let single_spaced: Vec<f32> = tight_pitches
                    .into_iter()
                    .filter(|&p| p <= min_valid * 1.8)
                    .collect();
                Some(Self::sorted_slice_percentile(&single_spaced, 0.50))
            };

            let single_line_cohort = cohort.len() == 1;
            for idx in cohort {
                canon_heights[idx] = canon_h;
                pitch_limits[idx] = match (cohort_pitch, min_foreign_clearance[idx]) {
                    (Some(cp), Some(fc)) if single_line_cohort => Some(cp.min(fc)),
                    (Some(cp), _) => Some(cp),
                    (None, Some(fc)) => Some(fc),
                    (None, None) => None,
                };
            }
        }

        // 4. 同一视觉行内字号相近的碎片共享宽加权统一基线 center_y, 确保同行连划与单段高亮垂直零抖动
        let mut center_ys: Vec<f32> = lines.iter().map(|l| l.mid_y()).collect();
        let mut start = 0;
        while start < n {
            let rid = row_ids[start];
            let mut end = start + 1;
            while end < n && row_ids[end] == rid {
                end += 1;
            }
            if end - start > 1 {
                for i in start..end {
                    let hi = canon_heights[i];
                    let mut w_sum = 0.0_f32;
                    let mut y_sum = 0.0_f32;
                    for j in start..end {
                        let hj = canon_heights[j];
                        if hi.max(hj) <= hi.min(hj) * 1.38 {
                            let w = lines[j].w.max(1.0);
                            w_sum += w;
                            y_sum += lines[j].mid_y() * w;
                        }
                    }
                    if w_sum > 0.0 {
                        center_ys[i] = y_sum / w_sum;
                    }
                }
            }
            start = end;
        }

        (0..n)
            .map(|i| ResolvedLineMetric {
                row_id: row_ids[i],
                center_y: center_ys[i],
                canon_h: canon_heights[i],
                pitch_limit: pitch_limits[i],
            })
            .collect()
    }

    fn sorted_slice_percentile(sorted: &[f32], q: f32) -> f32 {
        debug_assert!(!sorted.is_empty());
        if sorted.len() == 1 {
            return sorted[0];
        }
        let pos = q.clamp(0.0, 1.0) * ((sorted.len() - 1) as f32);
        let lo = pos.floor() as usize;
        let hi = pos.ceil() as usize;
        let frac = pos - (lo as f32);
        sorted[lo] * (1.0 - frac) + sorted[hi] * frac
    }

    fn sorted_percentile(indices: &[usize], values: &[f32], q: f32) -> f32 {
        debug_assert!(!indices.is_empty());
        if indices.len() == 1 {
            return values[indices[0]];
        }
        let pos = q.clamp(0.0, 1.0) * ((indices.len() - 1) as f32);
        let lo = pos.floor() as usize;
        let hi = pos.ceil() as usize;
        let frac = pos - (lo as f32);
        values[indices[lo]] * (1.0 - frac) + values[indices[hi]] * frac
    }

    #[inline]
    fn resolved_bar_h(&self, idx: usize) -> f32 {
        let s = self.scale.max(1.0);
        let (canon_h, pitch_limit) = self.line_metrics.get(idx).map_or_else(
            || (self.text_lines[idx].h, None),
            |m| (m.canon_h, m.pitch_limit),
        );
        let pad_total = (canon_h * SNAPPED_BAR_PAD_RATIO).clamp(6.0 * s, 14.0 * s);
        let target_h = canon_h + pad_total;
        let min_gap = (0.75 * s).clamp(1.0, 2.0);
        let h = match pitch_limit {
            Some(p) => target_h.min((p - min_gap).max(canon_h)),
            None => target_h,
        };
        h.clamp(8.0 * s, 240.0 * s)
    }

    #[inline]
    fn resolved_center_y(&self, idx: usize) -> f32 {
        self.line_metrics
            .get(idx)
            .map_or_else(|| self.text_lines[idx].mid_y(), |m| m.center_y)
    }

    #[inline]
    fn resolved_row_id(&self, idx: usize) -> usize {
        self.line_metrics.get(idx).map_or(idx, |m| m.row_id)
    }

    fn horiz_dist_to_box(line: TextLineBox, x: f32) -> f32 {
        if x < line.x {
            line.x - x
        } else if x > line.right() {
            x - line.right()
        } else {
            0.0
        }
    }

    /// 找出与 `seed_idx` 位于同一视觉行且由受限内联缺口 (`<= 6.5 * bar_h`) 连续相连的盒区间 `[lo, hi]`.
    fn inline_connected_span(&self, seed_idx: usize) -> (usize, usize) {
        let row = self.resolved_row_id(seed_idx);
        let mut lo = seed_idx;
        while lo > 0 && self.resolved_row_id(lo - 1) == row {
            let gap = self.text_lines[lo].x - self.text_lines[lo - 1].right();
            let ref_h = self.resolved_bar_h(lo).max(self.resolved_bar_h(lo - 1));
            if gap <= ref_h * INLINE_GAP_BRIDGE_RATIO {
                lo -= 1;
            } else {
                break;
            }
        }
        let mut hi = seed_idx;
        while hi + 1 < self.text_lines.len() && self.resolved_row_id(hi + 1) == row {
            let gap = self.text_lines[hi + 1].x - self.text_lines[hi].right();
            let ref_h = self.resolved_bar_h(hi).max(self.resolved_bar_h(hi + 1));
            if gap <= ref_h * INLINE_GAP_BRIDGE_RATIO {
                hi += 1;
            } else {
                break;
            }
        }
        (lo, hi)
    }

    fn resolved_group_geometry(&self, indices: &[usize]) -> (f32, f32) {
        debug_assert!(!indices.is_empty());
        let mut w_sum = 0.0_f32;
        let mut y_sum = 0.0_f32;
        let mut max_h = 0.0_f32;
        for &idx in indices {
            let w = self.text_lines[idx].w.max(1.0);
            w_sum += w;
            y_sum += self.resolved_center_y(idx) * w;
            max_h = max_h.max(self.resolved_bar_h(idx));
        }
        (y_sum / w_sum.max(1.0), max_h)
    }

    fn line_band(&self, idx: usize) -> CanvasBounds {
        let line = self.text_lines[idx];
        let s = self.scale.max(1.0);
        let pad_x = 3.0 * s;
        let center_y = self.resolved_center_y(idx);
        let half_h = self.resolved_bar_h(idx) * 0.5;
        CanvasBounds {
            min_x: (line.x - pad_x).max(0.0),
            min_y: center_y - half_h,
            max_x: line.right() + pad_x,
            max_y: center_y + half_h,
        }
    }

    fn snap_orthogonal(start: CanvasLocalPt, cur: CanvasLocalPt) -> CanvasLocalPt {
        let dx = cur.x - start.x;
        let dy = cur.y - start.y;
        if dx.abs() >= dy.abs() {
            CanvasLocalPt {
                x: cur.x,
                y: start.y,
            }
        } else {
            CanvasLocalPt {
                x: start.x,
                y: cur.y,
            }
        }
    }

    fn has_freehand_span(
        points: &[CanvasLocalPt],
        anchor: CanvasLocalPt,
        end: CanvasLocalPt,
        min_drag: f32,
    ) -> bool {
        if (end.x - anchor.x).hypot(end.y - anchor.y) >= min_drag {
            return true;
        }
        points
            .iter()
            .any(|p| (p.x - anchor.x).hypot(p.y - anchor.y) >= min_drag)
    }

    fn build_free_primitive(&self, pts: Vec<CanvasLocalPt>) -> DrawPrimitive {
        DrawPrimitive::MarkerStroke {
            points: pts,
            color: self.color,
            width_px: self.width_px(),
            snapped: false,
            style: self.style,
        }
    }

    fn build_snapped_bar_at(&self, x1: f32, x2: f32, y: f32, h: f32) -> DrawPrimitive {
        DrawPrimitive::MarkerStroke {
            points: vec![
                CanvasLocalPt { x: x1.min(x2), y },
                CanvasLocalPt { x: x1.max(x2), y },
            ],
            color: self.color,
            width_px: h,
            snapped: true,
            style: self.style,
        }
    }

    fn build_snapped_bar(&self, x1: f32, x2: f32, line_idx: usize) -> DrawPrimitive {
        self.build_snapped_bar_at(
            x1,
            x2,
            self.resolved_center_y(line_idx),
            self.resolved_bar_h(line_idx),
        )
    }

    fn find_line_index(&self, pos: CanvasLocalPt) -> Option<usize> {
        let n = self.text_lines.len();
        if n == 0 {
            return None;
        }
        let s = self.scale.max(1.0);
        let pad_x = 4.0 * s;
        let pad_y = 1.0 * s;
        // `text_lines` 按视觉行 Y 升序排列: 二分定位垂直窗口后仅扫相邻行 (`O(log N + K)`), 加速 120Hz 指针悬停吸附
        let search_margin = (120.0 * s).max(64.0);
        let lo_y = pos.y - search_margin;
        let hi_y = pos.y + search_margin;
        let start = self
            .text_lines
            .partition_point(|l| l.mid_y() < lo_y)
            .saturating_sub(2);
        let mut best: Option<(usize, bool, f32)> = None;
        for idx in start..n {
            let l = self.text_lines[idx];
            if l.mid_y() > hi_y && best.is_some() {
                break;
            }
            let center_y = self.resolved_center_y(idx);
            let half_h = self.resolved_bar_h(idx) * 0.5;
            let band_top = center_y - half_h;
            let band_bot = center_y + half_h;
            if pos.x >= l.x - pad_x
                && pos.x <= l.right() + pad_x
                && pos.y >= band_top - pad_y
                && pos.y <= band_bot + pad_y
            {
                let exact =
                    pos.x >= l.x && pos.x <= l.right() && pos.y >= band_top && pos.y <= band_bot;
                let dist = (pos.y - center_y).abs();
                let better = match best {
                    None => true,
                    Some((_, b_exact, b_dist)) => {
                        (exact && !b_exact) || (exact == b_exact && dist < b_dist)
                    }
                };
                if better {
                    best = Some((idx, exact, dist));
                }
            }
        }
        best.map(|(i, _, _)| i)
    }

    /// 若拖拽起点落在空白边距、或后台 OCR 刚在拖拽中途完成, 静默补捕获并锁定文字行基线.
    fn try_acquire_line_at(
        &mut self,
        orig_anchor: CanvasLocalPt,
        pos: CanvasLocalPt,
        modifiers: Modifiers,
    ) -> Option<(usize, CanvasLocalPt)> {
        if self.snapped_anchor_line.is_some() || self.is_freehand_allowed(modifiers) {
            return None;
        }
        let s = self.scale.max(1.0);
        let pad_x = 3.0 * s;
        // 优先检验起笔点本身 (处理 OCR 尚未完成时提前起笔拖拽的场景, 保留真正起始行)
        if let Some(anchor_idx) = self.find_line_index(orig_anchor) {
            let (conn_lo, conn_hi) = self.inline_connected_span(anchor_idx);
            let min_bound = (self.text_lines[conn_lo].x - pad_x).max(0.0);
            let max_bound = self.text_lines[conn_hi].right() + pad_x;
            let center_y = self.resolved_center_y(anchor_idx);
            let snapped_anchor = CanvasLocalPt {
                x: orig_anchor.x.clamp(min_bound, max_bound),
                y: center_y,
            };
            self.snapped_anchor_line = Some(anchor_idx);
            self.anchor = Some(snapped_anchor);
            self.points.clear();
            return Some((anchor_idx, snapped_anchor));
        }
        let hit_idx = self.find_line_index(pos)?;
        let (conn_lo, conn_hi) = self.inline_connected_span(hit_idx);
        let min_bound = (self.text_lines[conn_lo].x - pad_x).max(0.0);
        let max_bound = self.text_lines[conn_hi].right() + pad_x;
        let center_y = self.resolved_center_y(hit_idx);
        let bar_h = self.resolved_bar_h(hit_idx);
        let anchor_x = if (orig_anchor.y - center_y).abs() <= bar_h {
            orig_anchor.x.clamp(min_bound, max_bound)
        } else {
            pos.x.clamp(min_bound, max_bound)
        };
        let snapped_anchor = CanvasLocalPt {
            x: anchor_x,
            y: center_y,
        };
        self.snapped_anchor_line = Some(hit_idx);
        self.anchor = Some(snapped_anchor);
        self.points.clear();
        Some((hit_idx, snapped_anchor))
    }

    fn find_sweep_target_line(&self, start_idx: usize, pos: CanvasLocalPt) -> usize {
        if let Some(exact) = self.find_line_index(pos) {
            return exact;
        }
        let s = self.scale.max(1.0);
        let anchor_line = self.text_lines[start_idx];
        let mut best = (
            start_idx,
            (pos.y - self.resolved_center_y(start_idx)).abs(),
            Self::horiz_dist_to_box(anchor_line, pos.x),
        );
        for (idx, &l) in self.text_lines.iter().enumerate() {
            let overlaps_x = pos.x >= l.x - 24.0 * s && pos.x <= l.right() + 24.0 * s;
            let same_column =
                l.right() >= anchor_line.x - 24.0 * s && l.x <= anchor_line.right() + 24.0 * s;
            if !overlaps_x && !same_column {
                continue;
            }
            let dy = (pos.y - self.resolved_center_y(idx)).abs();
            let dx = Self::horiz_dist_to_box(l, pos.x);
            let same_row = self.resolved_row_id(idx) == self.resolved_row_id(best.0);
            let better = if same_row || (dy - best.1).abs() <= 1.0 {
                dx < best.2
            } else {
                dy < best.1
            };
            if better {
                best = (idx, dy, dx);
            }
        }
        best.0
    }

    fn build_snapped_strokes(
        &self,
        start_idx: usize,
        anchor: CanvasLocalPt,
        pos: CanvasLocalPt,
        for_commit: bool,
    ) -> Vec<DrawPrimitive> {
        let s = self.scale.max(1.0);
        let pad_x = 3.0 * s;
        let end_idx = self.find_sweep_target_line(start_idx, pos);
        let start_row = self.resolved_row_id(start_idx);
        let end_row = self.resolved_row_id(end_idx);

        // 同视觉行拖拽 (含跨越 OCR 同行拆分的多段文字盒): 始终输出单一连续高亮条
        if start_row == end_row {
            let (lo_idx, hi_idx) = if start_idx <= end_idx {
                (start_idx, end_idx)
            } else {
                (end_idx, start_idx)
            };
            let dragged_dx = (pos.x - anchor.x).abs();
            if start_idx == end_idx && for_commit && dragged_dx < 6.0 * s {
                let line = self.text_lines[start_idx];
                return vec![self.build_snapped_bar(
                    (line.x - pad_x).max(0.0),
                    line.right() + pad_x,
                    start_idx,
                )];
            }

            let mut min_bound = (self.text_lines[lo_idx].x - pad_x).max(0.0);
            let mut max_bound = self.text_lines[hi_idx].right() + pad_x;
            let (lo_conn_start, _) = self.inline_connected_span(lo_idx);
            let (_, hi_conn_end) = self.inline_connected_span(hi_idx);
            let drag_min_x = anchor.x.min(pos.x);
            let drag_max_x = anchor.x.max(pos.x);
            if drag_max_x > max_bound && hi_idx < hi_conn_end {
                max_bound = self.text_lines[hi_conn_end].right() + pad_x;
            }
            if drag_min_x < min_bound && lo_idx > lo_conn_start {
                min_bound = (self.text_lines[lo_conn_start].x - pad_x).max(0.0);
            }

            let min_w = (6.0 * s).min((max_bound - min_bound).max(1.0));
            let (mut sx, mut ex) = if start_idx == end_idx && dragged_dx < 3.0 * s {
                let half = 6.0 * s;
                (
                    (anchor.x - half).max(min_bound),
                    (anchor.x + half).min(max_bound),
                )
            } else {
                (
                    anchor.x.min(pos.x).clamp(min_bound, max_bound),
                    anchor.x.max(pos.x).clamp(min_bound, max_bound),
                )
            };
            if ex - sx < min_w {
                ex = (sx + min_w).min(max_bound);
                sx = (ex - min_w).max(min_bound);
            }

            let span_indices: Vec<usize> = (lo_idx..=hi_idx).collect();
            let (center_y, bar_h) = self.resolved_group_geometry(&span_indices);
            return vec![self.build_snapped_bar_at(sx, ex, center_y, bar_h)];
        }

        // 跨视觉行拖拽: 按 row_id 逐行合并当前栏内碎片, 每视觉行仅产出一整条连续高亮
        let (first_row, first_idx, first_x, last_row, last_idx, last_x) = if start_row < end_row {
            (start_row, start_idx, anchor.x, end_row, end_idx, pos.x)
        } else {
            (end_row, end_idx, pos.x, start_row, start_idx, anchor.x)
        };
        let (f_lo, f_hi) = self.inline_connected_span(first_idx);
        let (l_lo, l_hi) = self.inline_connected_span(last_idx);
        let col_left = self.text_lines[f_lo].x.min(self.text_lines[l_lo].x) - 24.0 * s;
        let col_right = self.text_lines[f_hi]
            .right()
            .max(self.text_lines[l_hi].right())
            + 24.0 * s;

        let mut bars = Vec::with_capacity(last_row - first_row + 1);
        for row in first_row..=last_row {
            let mut row_indices: Vec<usize> = Vec::new();
            for (idx, &line) in self.text_lines.iter().enumerate() {
                if self.resolved_row_id(idx) != row {
                    continue;
                }
                let must_include =
                    (row == first_row && idx == first_idx) || (row == last_row && idx == last_idx);
                if must_include || (line.right() >= col_left && line.x <= col_right) {
                    row_indices.push(idx);
                }
            }
            let (Some(&row_first_idx), Some(&row_last_idx)) =
                (row_indices.first(), row_indices.last())
            else {
                continue;
            };
            let row_min = (self.text_lines[row_first_idx].x - pad_x).max(0.0);
            let row_max = self.text_lines[row_last_idx].right() + pad_x;
            let x1 = if row == first_row {
                first_x.clamp(row_min, row_max)
            } else {
                row_min
            };
            let x2 = if row == last_row {
                last_x.clamp(row_min, row_max)
            } else {
                row_max
            };
            if x2 > x1 + 2.0 {
                let (center_y, bar_h) = self.resolved_group_geometry(&row_indices);
                bars.push(self.build_snapped_bar_at(x1, x2, center_y, bar_h));
            }
        }
        if bars.is_empty() {
            let first_line = self.text_lines[first_idx];
            bars.push(self.build_snapped_bar(
                (first_line.x - pad_x).max(0.0),
                first_line.right() + pad_x,
                first_idx,
            ));
        }
        bars
    }
}

impl CanvasToolPlugin for MarkerPlugin {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: crate::config::BUILTIN_MARKER,
            shortcut: 'D',
            group: ToolGroup::Draw,
        }
    }

    fn handle_event(&mut self, event: ToolEvent) -> ToolOutput {
        match event {
            ToolEvent::PointerDown { pos, modifiers } => {
                self.points.clear();
                self.anchor = Some(pos);
                self.snapped_anchor_line = None;
                if !self.is_freehand_allowed(modifiers) {
                    if let Some(line_idx) = self.find_line_index(pos) {
                        self.snapped_anchor_line = Some(line_idx);
                        return ToolOutput::Preview(
                            self.build_snapped_strokes(line_idx, pos, pos, false),
                        );
                    }
                    return ToolOutput::None;
                }
                self.points.push(pos);
                ToolOutput::None
            }
            ToolEvent::PointerMove { pos, modifiers } => {
                let Some(anchor) = self.anchor else {
                    return ToolOutput::None;
                };
                if !self.is_freehand_allowed(modifiers) {
                    if let Some(start_idx) = self.snapped_anchor_line {
                        return ToolOutput::Preview(
                            self.build_snapped_strokes(start_idx, anchor, pos, false),
                        );
                    }
                    if let Some((hit_idx, snapped_anchor)) =
                        self.try_acquire_line_at(anchor, pos, modifiers)
                    {
                        return ToolOutput::Preview(self.build_snapped_strokes(
                            hit_idx,
                            snapped_anchor,
                            pos,
                            false,
                        ));
                    }
                    if !self.points.is_empty() {
                        self.points.clear();
                        return ToolOutput::Discard;
                    }
                    return ToolOutput::None;
                }
                if self.snapped_anchor_line.take().is_some() {
                    self.points.clear();
                    self.points.push(anchor);
                } else if self.points.is_empty() {
                    self.points.push(anchor);
                }
                let min_drag = 3.0 * self.scale.max(1.0);
                if modifiers.shift {
                    let snapped = Self::snap_orthogonal(anchor, pos);
                    if (snapped.x - anchor.x).hypot(snapped.y - anchor.y) < min_drag {
                        return ToolOutput::Discard;
                    }
                    return ToolOutput::Preview(vec![
                        self.build_free_primitive(vec![anchor, snapped]),
                    ]);
                }
                let min_step = 1.8 * self.scale.max(1.0);
                if self
                    .points
                    .last()
                    .is_none_or(|last| (pos.x - last.x).hypot(pos.y - last.y) >= min_step)
                {
                    self.points.push(pos);
                }
                if !Self::has_freehand_span(&self.points, anchor, pos, min_drag) {
                    return ToolOutput::Discard;
                }
                ToolOutput::Preview(vec![self.build_free_primitive(self.points.clone())])
            }
            ToolEvent::PointerUp { pos, modifiers } => {
                let Some(anchor) = self.anchor.take() else {
                    return ToolOutput::None;
                };
                if !self.is_freehand_allowed(modifiers) {
                    if let Some(start_idx) = self.snapped_anchor_line.take() {
                        let prims = self.build_snapped_strokes(start_idx, anchor, pos, true);
                        self.points.clear();
                        return if prims.is_empty() {
                            ToolOutput::Discard
                        } else {
                            ToolOutput::Commit(AnnotationOp {
                                tool_id: crate::config::BUILTIN_MARKER,
                                primitives: prims,
                            })
                        };
                    }
                    if let Some((hit_idx, snapped_anchor)) =
                        self.try_acquire_line_at(anchor, pos, modifiers)
                    {
                        let prims = self.build_snapped_strokes(hit_idx, snapped_anchor, pos, true);
                        self.snapped_anchor_line = None;
                        self.anchor = None;
                        self.points.clear();
                        return if prims.is_empty() {
                            ToolOutput::Discard
                        } else {
                            ToolOutput::Commit(AnnotationOp {
                                tool_id: crate::config::BUILTIN_MARKER,
                                primitives: prims,
                            })
                        };
                    }
                    self.snapped_anchor_line = None;
                    self.points.clear();
                    return ToolOutput::Discard;
                }
                self.snapped_anchor_line = None;
                let min_drag = 3.0 * self.scale.max(1.0);
                let pts = if modifiers.shift {
                    self.points.clear();
                    let snapped = Self::snap_orthogonal(anchor, pos);
                    if (snapped.x - anchor.x).hypot(snapped.y - anchor.y) < min_drag {
                        return ToolOutput::Discard;
                    }
                    vec![anchor, snapped]
                } else {
                    if self.points.is_empty() {
                        self.points.push(anchor);
                    }
                    if self
                        .points
                        .last()
                        .is_none_or(|last| (pos.x - last.x).hypot(pos.y - last.y) >= 1.5)
                    {
                        self.points.push(pos);
                    }
                    let pts = std::mem::take(&mut self.points);
                    if pts.len() < 2 || !Self::has_freehand_span(&pts, anchor, pos, min_drag) {
                        return ToolOutput::Discard;
                    }
                    pts
                };
                ToolOutput::Commit(AnnotationOp {
                    tool_id: crate::config::BUILTIN_MARKER,
                    primitives: vec![self.build_free_primitive(pts)],
                })
            }
            ToolEvent::Cancel => {
                self.points.clear();
                self.anchor = None;
                self.snapped_anchor_line = None;
                ToolOutput::Discard
            }
        }
    }

    fn reset(&mut self) {
        self.points.clear();
        self.anchor = None;
        self.snapped_anchor_line = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marker_has_no_effect_on_blank_area_in_default_text_snap_mode() {
        let mut marker = MarkerPlugin::default();
        assert_eq!(marker.meta().id, crate::config::BUILTIN_MARKER);

        // 1. 无任何检测文字 (含 OCR 尚未完成状态): 单击、拖拽与 Shift 均不得产生预览或提交
        let p0 = CanvasLocalPt { x: 40.0, y: 80.0 };
        let p1 = CanvasLocalPt { x: 180.0, y: 92.0 };
        assert_eq!(
            marker.handle_event(ToolEvent::PointerDown {
                pos: p0,
                modifiers: Modifiers::default(),
            }),
            ToolOutput::None
        );
        assert_eq!(
            marker.handle_event(ToolEvent::PointerMove {
                pos: p1,
                modifiers: Modifiers::default(),
            }),
            ToolOutput::None
        );
        assert_eq!(
            marker.handle_event(ToolEvent::PointerUp {
                pos: p1,
                modifiers: Modifiers::default(),
            }),
            ToolOutput::Discard
        );

        // Shift 在默认文本吸附模式下点击/拖过无文字区亦不生效
        assert_eq!(
            marker.handle_event(ToolEvent::PointerDown {
                pos: p0,
                modifiers: Modifiers {
                    shift: true,
                    ..Modifiers::default()
                },
            }),
            ToolOutput::None
        );
        assert_eq!(
            marker.handle_event(ToolEvent::PointerUp {
                pos: p1,
                modifiers: Modifiers {
                    shift: true,
                    ..Modifiers::default()
                },
            }),
            ToolOutput::Discard
        );

        // 2. 画布别处存在文字, 但在下方空白区域单击或纯空白拖拽同样必须完全无效果
        marker.set_text_lines(vec![TextLineBox {
            x: 40.0,
            y: 40.0,
            w: 240.0,
            h: 22.0,
        }]);
        let blank_a = CanvasLocalPt { x: 120.0, y: 200.0 };
        let blank_b = CanvasLocalPt { x: 220.0, y: 204.0 };
        assert!(marker.hovered_text_band(blank_a, false).is_none());
        assert_eq!(
            marker.handle_event(ToolEvent::PointerDown {
                pos: blank_a,
                modifiers: Modifiers::default(),
            }),
            ToolOutput::None
        );
        assert_eq!(
            marker.handle_event(ToolEvent::PointerUp {
                pos: blank_a,
                modifiers: Modifiers::default(),
            }),
            ToolOutput::Discard
        );
        assert_eq!(
            marker.handle_event(ToolEvent::PointerDown {
                pos: blank_a,
                modifiers: Modifiers::default(),
            }),
            ToolOutput::None
        );
        assert_eq!(
            marker.handle_event(ToolEvent::PointerMove {
                pos: blank_b,
                modifiers: Modifiers::default(),
            }),
            ToolOutput::None
        );
        assert_eq!(
            marker.handle_event(ToolEvent::PointerUp {
                pos: blank_b,
                modifiers: Modifiers::default(),
            }),
            ToolOutput::Discard
        );
    }

    #[test]
    fn marker_explicit_freehand_requires_drag_and_supports_shift_lock() {
        let mut marker = MarkerPlugin {
            text_snap: false,
            ..MarkerPlugin::default()
        };

        // 自由模式下原地单击 (距离 < 3px) 亦不得留下圆点
        let click_pt = CanvasLocalPt { x: 50.0, y: 60.0 };
        assert_eq!(
            marker.handle_event(ToolEvent::PointerDown {
                pos: click_pt,
                modifiers: Modifiers::default(),
            }),
            ToolOutput::None
        );
        assert_eq!(
            marker.handle_event(ToolEvent::PointerUp {
                pos: CanvasLocalPt { x: 51.0, y: 60.5 },
                modifiers: Modifiers::default(),
            }),
            ToolOutput::Discard
        );

        // 显式关闭吸附后按住 Shift 拖拽 >= 3px -> 提交水平锁定自由笔触
        let p0 = CanvasLocalPt { x: 20.0, y: 40.0 };
        let p1 = CanvasLocalPt { x: 95.0, y: 52.0 };
        assert_eq!(
            marker.handle_event(ToolEvent::PointerDown {
                pos: p0,
                modifiers: Modifiers::default(),
            }),
            ToolOutput::None
        );
        let out = marker.handle_event(ToolEvent::PointerUp {
            pos: p1,
            modifiers: Modifiers {
                shift: true,
                ..Modifiers::default()
            },
        });
        match out {
            ToolOutput::Commit(op) => match &op.primitives[0] {
                DrawPrimitive::MarkerStroke {
                    points, snapped, ..
                } => {
                    assert!(!snapped);
                    assert_eq!(points.len(), 2);
                    assert!((points[1].y - p0.y).abs() < 0.01);
                    assert!((points[1].x - p1.x).abs() < 0.01);
                }
                _ => panic!("expected MarkerStroke"),
            },
            _ => panic!("expected Commit"),
        }
    }

    #[test]
    fn marker_snaps_to_text_line_for_phrase_drag_and_single_click() {
        let mut marker = MarkerPlugin::default();
        let line = TextLineBox {
            x: 40.0,
            y: 100.0,
            w: 300.0,
            h: 22.0,
        };
        marker.set_text_lines(vec![line]);

        // 悬停带与最终提交高亮条高度 1:1 对齐 (含上下 ~3pt 余量)
        let band = marker
            .hovered_text_band(CanvasLocalPt { x: 120.0, y: 110.0 }, false)
            .expect("hovered band should exist");
        let expected_h = 22.0 + (22.0 * SNAPPED_BAR_PAD_RATIO).clamp(6.0, 14.0);
        assert!((band.height() - expected_h).abs() < 0.05);

        // 划词拖拽: 应吸附到文字中心线 y = 111.0 并将起止 X 限制在该行范围内
        let _ = marker.handle_event(ToolEvent::PointerDown {
            pos: CanvasLocalPt { x: 90.0, y: 103.0 },
            modifiers: Modifiers::default(),
        });
        let out = marker.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 210.0, y: 118.0 },
            modifiers: Modifiers::default(),
        });
        match out {
            ToolOutput::Commit(op) => {
                assert_eq!(op.primitives.len(), 1);
                match &op.primitives[0] {
                    DrawPrimitive::MarkerStroke {
                        points,
                        width_px,
                        snapped,
                        ..
                    } => {
                        assert!(*snapped);
                        assert!((*width_px - band.height()).abs() < 0.05);
                        assert!((points[0].x - 90.0).abs() < 0.1);
                        assert!((points[1].x - 210.0).abs() < 0.1);
                        assert!((points[0].y - line.mid_y()).abs() < 0.01);
                    }
                    _ => panic!("expected snapped MarkerStroke"),
                }
            }
            _ => panic!("expected Commit"),
        }

        // 单击文字行: 高亮整行
        let _ = marker.handle_event(ToolEvent::PointerDown {
            pos: CanvasLocalPt { x: 150.0, y: 110.0 },
            modifiers: Modifiers::default(),
        });
        let click_out = marker.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 151.0, y: 111.0 },
            modifiers: Modifiers::default(),
        });
        match click_out {
            ToolOutput::Commit(op) => match &op.primitives[0] {
                DrawPrimitive::MarkerStroke {
                    points, snapped, ..
                } => {
                    assert!(*snapped);
                    assert!(points[0].x <= line.x && points[1].x >= line.right());
                }
                _ => panic!("expected full line MarkerStroke"),
            },
            _ => panic!("expected Commit"),
        }
    }

    #[test]
    fn marker_normalizes_uniform_height_for_same_font_and_keeps_headings_distinct() {
        let mut marker = MarkerPlugin::default();
        marker.set_text_lines(vec![
            // 大号标题 (独立字号队列)
            TextLineBox {
                x: 40.0,
                y: 20.0,
                w: 280.0,
                h: 48.0,
            },
            // 同字号终端代码/中文段落, 故意注入高度抖动 (小写 17px, 正常中文 24px, 偏胖 29px)
            TextLineBox {
                x: 40.0,
                y: 100.0,
                w: 320.0,
                h: 24.0,
            },
            TextLineBox {
                x: 40.0,
                y: 136.0,
                w: 320.0,
                h: 17.0,
            },
            TextLineBox {
                x: 40.0,
                y: 164.0,
                w: 320.0,
                h: 29.0,
            },
        ]);

        let mut body_widths = Vec::new();
        for y in [112.0, 144.0, 178.0] {
            let _ = marker.handle_event(ToolEvent::PointerDown {
                pos: CanvasLocalPt { x: 100.0, y },
                modifiers: Modifiers::default(),
            });
            let out = marker.handle_event(ToolEvent::PointerUp {
                pos: CanvasLocalPt { x: 220.0, y },
                modifiers: Modifiers::default(),
            });
            match out {
                ToolOutput::Commit(op) => match &op.primitives[0] {
                    DrawPrimitive::MarkerStroke {
                        width_px, snapped, ..
                    } => {
                        assert!(*snapped);
                        body_widths.push(*width_px);
                    }
                    _ => panic!("expected MarkerStroke"),
                },
                _ => panic!("expected Commit"),
            }
        }
        assert!(
            (body_widths[0] - body_widths[1]).abs() < 0.01
                && (body_widths[1] - body_widths[2]).abs() < 0.01,
            "same-font-size lines must share identical bar height, got {body_widths:?}"
        );

        // 标题行须保持显著更粗
        let _ = marker.handle_event(ToolEvent::PointerDown {
            pos: CanvasLocalPt { x: 100.0, y: 44.0 },
            modifiers: Modifiers::default(),
        });
        let heading_out = marker.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 220.0, y: 44.0 },
            modifiers: Modifiers::default(),
        });
        match heading_out {
            ToolOutput::Commit(op) => match &op.primitives[0] {
                DrawPrimitive::MarkerStroke { width_px, .. } => {
                    assert!(
                        *width_px > body_widths[0] * 1.5,
                        "heading height ({width_px}) should remain distinct from body ({})",
                        body_widths[0]
                    );
                }
                _ => panic!("expected MarkerStroke"),
            },
            _ => panic!("expected Commit"),
        }
    }

    #[test]
    fn marker_preserves_compact_subtitle_below_large_heading() {
        let mut marker = MarkerPlugin::default();
        marker.set_text_lines(vec![
            TextLineBox {
                x: 40.0,
                y: 10.0,
                w: 300.0,
                h: 48.0,
            },
            TextLineBox {
                x: 40.0,
                y: 81.0,
                w: 220.0,
                h: 16.0,
            },
        ]);

        let heading_band = marker
            .hovered_text_band(CanvasLocalPt { x: 120.0, y: 34.0 }, false)
            .expect("heading band");
        let subtitle_band = marker
            .hovered_text_band(CanvasLocalPt { x: 120.0, y: 89.0 }, false)
            .expect("subtitle band");

        assert!(
            (subtitle_band.height() - (16.0 + 6.0)).abs() < 0.05,
            "16px subtitle must keep compact bar height with ~3pt cushion, got {}",
            subtitle_band.height()
        );
        assert!(
            heading_band.height() > subtitle_band.height() * 2.0,
            "heading bar ({}) must stay distinct from subtitle ({})",
            heading_band.height(),
            subtitle_band.height()
        );
    }

    #[test]
    fn marker_snaps_multi_line_drag_into_atomic_commit_and_respects_alt_bypass() {
        let mut marker = MarkerPlugin::default();
        marker.set_text_lines(vec![
            TextLineBox {
                x: 40.0,
                y: 80.0,
                w: 280.0,
                h: 20.0,
            },
            TextLineBox {
                x: 40.0,
                y: 114.0,
                w: 280.0,
                h: 20.0,
            },
            TextLineBox {
                x: 40.0,
                y: 148.0,
                w: 280.0,
                h: 20.0,
            },
        ]);

        // 跨三行拖选 -> 原子提交 3 条各自对齐对应文字行的圆角高亮条
        let _ = marker.handle_event(ToolEvent::PointerDown {
            pos: CanvasLocalPt { x: 120.0, y: 90.0 },
            modifiers: Modifiers::default(),
        });
        let out = marker.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 200.0, y: 156.0 },
            modifiers: Modifiers::default(),
        });
        match out {
            ToolOutput::Commit(op) => {
                assert_eq!(op.primitives.len(), 3);
                for prim in &op.primitives {
                    assert!(matches!(
                        prim,
                        DrawPrimitive::MarkerStroke { snapped: true, .. }
                    ));
                }
            }
            _ => panic!("expected multi-line Commit"),
        }

        // 按住 Option/Alt 临时旁路文本吸附, 恢复自由涂抹 (需拖拽 >= 3px)
        assert!(
            marker
                .hovered_text_line(CanvasLocalPt { x: 120.0, y: 90.0 }, false)
                .is_some()
        );
        assert!(
            marker
                .hovered_text_line(CanvasLocalPt { x: 120.0, y: 90.0 }, true)
                .is_none()
        );
        let alt_mods = Modifiers {
            alt: true,
            ..Modifiers::default()
        };
        assert_eq!(
            marker.handle_event(ToolEvent::PointerDown {
                pos: CanvasLocalPt { x: 120.0, y: 90.0 },
                modifiers: alt_mods,
            }),
            ToolOutput::None
        );
        let alt_out = marker.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 180.0, y: 140.0 },
            modifiers: alt_mods,
        });
        match alt_out {
            ToolOutput::Commit(op) => match &op.primitives[0] {
                DrawPrimitive::MarkerStroke { snapped, .. } => assert!(!snapped),
                _ => panic!("expected free MarkerStroke"),
            },
            _ => panic!("expected Alt freehand Commit"),
        }
    }

    #[test]
    fn marker_late_acquires_text_snap_silently_when_drag_starts_in_margin() {
        let mut marker = MarkerPlugin::default();
        let line = TextLineBox {
            x: 60.0,
            y: 120.0,
            w: 240.0,
            h: 22.0,
        };
        marker.set_text_lines(vec![line]);

        // 从左边空白边距 32px 处起笔: 尚未进入文字前必须静默 (无红点预览)
        assert_eq!(
            marker.handle_event(ToolEvent::PointerDown {
                pos: CanvasLocalPt { x: 28.0, y: 130.0 },
                modifiers: Modifiers::default(),
            }),
            ToolOutput::None
        );
        let mid = marker.handle_event(ToolEvent::PointerMove {
            pos: CanvasLocalPt { x: 145.0, y: 131.0 },
            modifiers: Modifiers::default(),
        });
        assert!(
            matches!(mid, ToolOutput::Preview(ref ps) if matches!(ps.first(), Some(DrawPrimitive::MarkerStroke { snapped: true, .. }))),
            "expected late-acquired snapped preview: {mid:?}"
        );

        let out = marker.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 210.0, y: 132.0 },
            modifiers: Modifiers::default(),
        });
        match out {
            ToolOutput::Commit(op) => match &op.primitives[0] {
                DrawPrimitive::MarkerStroke {
                    points, snapped, ..
                } => {
                    assert!(*snapped);
                    assert!((points[0].x - 57.0).abs() < 0.1);
                    assert!((points[1].x - 210.0).abs() < 0.1);
                    assert!((points[0].y - line.mid_y()).abs() < 0.01);
                }
                _ => panic!("expected snapped MarkerStroke"),
            },
            _ => panic!("expected Commit"),
        }

        // 若从远离该行的垂直空白区拖入文字, 锚点应落在进入点 X 而非跳跃至空白起笔 X
        assert_eq!(
            marker.handle_event(ToolEvent::PointerDown {
                pos: CanvasLocalPt { x: 280.0, y: 260.0 },
                modifiers: Modifiers::default(),
            }),
            ToolOutput::None
        );
        let _ = marker.handle_event(ToolEvent::PointerMove {
            pos: CanvasLocalPt { x: 120.0, y: 131.0 },
            modifiers: Modifiers::default(),
        });
        let far_out = marker.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 190.0, y: 131.0 },
            modifiers: Modifiers::default(),
        });
        match far_out {
            ToolOutput::Commit(op) => match &op.primitives[0] {
                DrawPrimitive::MarkerStroke {
                    points, snapped, ..
                } => {
                    assert!(*snapped);
                    assert!((points[0].x - 120.0).abs() < 0.1);
                    assert!((points[1].x - 190.0).abs() < 0.1);
                }
                _ => panic!("expected snapped MarkerStroke"),
            },
            _ => panic!("expected Commit"),
        }
    }

    #[test]
    fn marker_merges_same_row_split_boxes_into_single_stroke_both_directions() {
        let mut marker = MarkerPlugin::default();
        // 模拟 OCR 将同一行 `(Accurate = 0 + 显式 recognition_` 拆成左右两盒,
        // 且刻意令右侧盒 `mid_y` 略小于左侧盒以验证视觉行排序抗倒置
        marker.set_text_lines(vec![
            TextLineBox {
                x: 40.0,
                y: 120.4,
                w: 140.0,
                h: 22.0,
            },
            TextLineBox {
                x: 245.0,
                y: 119.8,
                w: 220.0,
                h: 22.0,
            },
        ]);

        // 左 -> 右 一笔画跨过 ` = 0 + ` 缺口 (含轻微向下抖动偏离基线测试水平平局择近)
        let _ = marker.handle_event(ToolEvent::PointerDown {
            pos: CanvasLocalPt { x: 80.0, y: 131.0 },
            modifiers: Modifiers::default(),
        });
        let lr = marker.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 410.0, y: 148.0 },
            modifiers: Modifiers::default(),
        });
        match lr {
            ToolOutput::Commit(op) => {
                assert_eq!(
                    op.primitives.len(),
                    1,
                    "same-row drag must emit 1 continuous stroke, got {:?}",
                    op.primitives
                );
                match &op.primitives[0] {
                    DrawPrimitive::MarkerStroke {
                        points, snapped, ..
                    } => {
                        assert!(*snapped);
                        assert!((points[0].x - 80.0).abs() < 0.1);
                        assert!((points[1].x - 410.0).abs() < 0.1);
                    }
                    _ => panic!("expected snapped MarkerStroke"),
                }
            }
            _ => panic!("expected Commit"),
        }

        // 右 -> 左 反向拖选同样产出单一连续笔迹
        let _ = marker.handle_event(ToolEvent::PointerDown {
            pos: CanvasLocalPt { x: 390.0, y: 131.0 },
            modifiers: Modifiers::default(),
        });
        let rl = marker.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 95.0, y: 131.0 },
            modifiers: Modifiers::default(),
        });
        match rl {
            ToolOutput::Commit(op) => {
                assert_eq!(op.primitives.len(), 1);
                match &op.primitives[0] {
                    DrawPrimitive::MarkerStroke {
                        points, snapped, ..
                    } => {
                        assert!(*snapped);
                        assert!((points[0].x - 95.0).abs() < 0.1);
                        assert!((points[1].x - 390.0).abs() < 0.1);
                    }
                    _ => panic!("expected snapped MarkerStroke"),
                }
            }
            _ => panic!("expected Commit"),
        }
    }

    #[test]
    fn marker_bridges_bounded_inline_gap_but_clamps_open_blank_space() {
        let mut marker = MarkerPlugin::default();
        marker.set_text_lines(vec![
            TextLineBox {
                x: 40.0,
                y: 120.0,
                w: 140.0,
                h: 22.0,
            },
            TextLineBox {
                x: 245.0,
                y: 120.0,
                w: 180.0,
                h: 22.0,
            },
        ]);

        // 拖至同行受限内联缺口 (`180..245`, gap = 65 <= 6.5 * bar_h) 中段 -> 平滑延展至光标 X
        let _ = marker.handle_event(ToolEvent::PointerDown {
            pos: CanvasLocalPt { x: 100.0, y: 131.0 },
            modifiers: Modifiers::default(),
        });
        let mid_gap = marker.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 215.0, y: 131.0 },
            modifiers: Modifiers::default(),
        });
        match mid_gap {
            ToolOutput::Commit(op) => {
                assert_eq!(op.primitives.len(), 1);
                match &op.primitives[0] {
                    DrawPrimitive::MarkerStroke {
                        points, snapped, ..
                    } => {
                        assert!(*snapped);
                        assert!((points[0].x - 100.0).abs() < 0.1);
                        assert!((points[1].x - 215.0).abs() < 0.1);
                    }
                    _ => panic!("expected snapped MarkerStroke"),
                }
            }
            _ => panic!("expected Commit"),
        }

        // 拖出最右侧文字盒进入开放空白区 -> 严格截断在 `right + pad_x` (`425 + 3 = 428`)
        let _ = marker.handle_event(ToolEvent::PointerDown {
            pos: CanvasLocalPt { x: 300.0, y: 131.0 },
            modifiers: Modifiers::default(),
        });
        let open_right = marker.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 640.0, y: 131.0 },
            modifiers: Modifiers::default(),
        });
        match open_right {
            ToolOutput::Commit(op) => {
                assert_eq!(op.primitives.len(), 1);
                match &op.primitives[0] {
                    DrawPrimitive::MarkerStroke {
                        points, snapped, ..
                    } => {
                        assert!(*snapped);
                        assert!((points[0].x - 300.0).abs() < 0.1);
                        assert!((points[1].x - 428.0).abs() < 0.1);
                    }
                    _ => panic!("expected snapped MarkerStroke"),
                }
            }
            _ => panic!("expected Commit"),
        }
    }

    #[test]
    fn marker_multi_row_drag_merges_split_middle_row_and_excludes_far_column() {
        let mut marker = MarkerPlugin::default();
        marker.set_text_lines(vec![
            // 左侧独立侧边栏 (距正文 220px, 超出内联桥接与栏宽容差)
            TextLineBox {
                x: 20.0,
                y: 80.0,
                w: 120.0,
                h: 22.0,
            },
            TextLineBox {
                x: 20.0,
                y: 116.0,
                w: 120.0,
                h: 22.0,
            },
            TextLineBox {
                x: 20.0,
                y: 152.0,
                w: 120.0,
                h: 22.0,
            },
            // 正文第 1 行
            TextLineBox {
                x: 360.0,
                y: 80.0,
                w: 360.0,
                h: 22.0,
            },
            // 正文第 2 行 (被 OCR 拆为两段)
            TextLineBox {
                x: 360.0,
                y: 116.2,
                w: 150.0,
                h: 22.0,
            },
            TextLineBox {
                x: 565.0,
                y: 115.8,
                w: 155.0,
                h: 22.0,
            },
            // 正文第 3 行
            TextLineBox {
                x: 360.0,
                y: 152.0,
                w: 360.0,
                h: 22.0,
            },
        ]);

        let _ = marker.handle_event(ToolEvent::PointerDown {
            pos: CanvasLocalPt { x: 420.0, y: 91.0 },
            modifiers: Modifiers::default(),
        });
        let out = marker.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 640.0, y: 163.0 },
            modifiers: Modifiers::default(),
        });
        match out {
            ToolOutput::Commit(op) => {
                // 3 视觉行 => 严格 3 条连续高亮, 第 2 行合并左右两段且不侵占左侧栏
                assert_eq!(op.primitives.len(), 3, "got {:?}", op.primitives);
                match &op.primitives[1] {
                    DrawPrimitive::MarkerStroke {
                        points, snapped, ..
                    } => {
                        assert!(*snapped);
                        assert!((points[0].x - 357.0).abs() < 0.1);
                        assert!((points[1].x - 723.0).abs() < 0.1);
                    }
                    _ => panic!("expected snapped middle row bar"),
                }
            }
            _ => panic!("expected multi-row Commit"),
        }
    }

    #[test]
    fn marker_handles_inline_gap_start_three_fragment_row_wide_row_and_vertical_wobble() {
        let mut marker = MarkerPlugin::default();
        marker.set_text_lines(vec![
            // 上方相邻行 (用于测试中途垂直抖动回弹)
            TextLineBox {
                x: 40.0,
                y: 80.0,
                w: 500.0,
                h: 22.0,
            },
            // 同一视觉行被拆成 3 个内联片段 + 右侧远栏片段 (间距 > 6.5 * bar_h)
            TextLineBox {
                x: 40.0,
                y: 120.0,
                w: 120.0,
                h: 22.0,
            },
            TextLineBox {
                x: 210.0,
                y: 120.0,
                w: 100.0,
                h: 22.0,
            },
            TextLineBox {
                x: 370.0,
                y: 120.0,
                w: 130.0,
                h: 22.0,
            },
            TextLineBox {
                x: 760.0,
                y: 120.0,
                w: 140.0,
                h: 22.0,
            },
        ]);

        // 1. 从内联缺口 (`160..210`, x=185) 起笔滑入中段盒 (`210..310`) -> 静默起笔, 进入后保留缺口起点 x=185
        assert_eq!(
            marker.handle_event(ToolEvent::PointerDown {
                pos: CanvasLocalPt { x: 185.0, y: 131.0 },
                modifiers: Modifiers::default(),
            }),
            ToolOutput::None
        );
        let _ = marker.handle_event(ToolEvent::PointerMove {
            pos: CanvasLocalPt { x: 260.0, y: 131.0 },
            modifiers: Modifiers::default(),
        });
        let gap_start = marker.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 290.0, y: 131.0 },
            modifiers: Modifiers::default(),
        });
        match gap_start {
            ToolOutput::Commit(op) => {
                assert_eq!(op.primitives.len(), 1);
                match &op.primitives[0] {
                    DrawPrimitive::MarkerStroke {
                        points, snapped, ..
                    } => {
                        assert!(*snapped);
                        assert!((points[0].x - 185.0).abs() < 0.1);
                        assert!((points[1].x - 290.0).abs() < 0.1);
                    }
                    _ => panic!("expected snapped MarkerStroke"),
                }
            }
            _ => panic!("expected Commit"),
        }

        // 2. 跨 3 段行: 从 Box0 拖过 Box1 停在 Box1..Box2 的内联缺口 (`310..370`, x=335) 且中途向上抖动到上一行再回弹
        let _ = marker.handle_event(ToolEvent::PointerDown {
            pos: CanvasLocalPt { x: 80.0, y: 131.0 },
            modifiers: Modifiers::default(),
        });
        let _ = marker.handle_event(ToolEvent::PointerMove {
            pos: CanvasLocalPt { x: 240.0, y: 90.0 },
            modifiers: Modifiers::default(),
        });
        let three_frag = marker.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 335.0, y: 131.0 },
            modifiers: Modifiers::default(),
        });
        match three_frag {
            ToolOutput::Commit(op) => {
                assert_eq!(op.primitives.len(), 1);
                match &op.primitives[0] {
                    DrawPrimitive::MarkerStroke {
                        points, snapped, ..
                    } => {
                        assert!(*snapped);
                        assert!((points[0].x - 80.0).abs() < 0.1);
                        assert!((points[1].x - 335.0).abs() < 0.1);
                    }
                    _ => panic!("expected snapped MarkerStroke"),
                }
            }
            _ => panic!("expected Commit"),
        }

        // 3. 用户主动同视觉行横跨 >6.5*bar_h 宽间距拖入远栏盒 -> 仍为单条连续笔迹
        let _ = marker.handle_event(ToolEvent::PointerDown {
            pos: CanvasLocalPt { x: 400.0, y: 131.0 },
            modifiers: Modifiers::default(),
        });
        let wide_row = marker.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 840.0, y: 131.0 },
            modifiers: Modifiers::default(),
        });
        match wide_row {
            ToolOutput::Commit(op) => {
                assert_eq!(op.primitives.len(), 1);
                match &op.primitives[0] {
                    DrawPrimitive::MarkerStroke {
                        points, snapped, ..
                    } => {
                        assert!(*snapped);
                        assert!((points[0].x - 400.0).abs() < 0.1);
                        assert!((points[1].x - 840.0).abs() < 0.1);
                    }
                    _ => panic!("expected snapped MarkerStroke"),
                }
            }
            _ => panic!("expected Commit"),
        }
    }

    #[test]
    fn marker_early_drag_before_ocr_completes_preserves_starting_line() {
        let mut marker = MarkerPlugin::default();

        // 后台 OCR 尚未完成时用户在第 1 行起笔并已拖到第 2 行
        assert_eq!(
            marker.handle_event(ToolEvent::PointerDown {
                pos: CanvasLocalPt { x: 100.0, y: 91.0 },
                modifiers: Modifiers::default(),
            }),
            ToolOutput::None
        );
        assert_eq!(
            marker.handle_event(ToolEvent::PointerMove {
                pos: CanvasLocalPt { x: 220.0, y: 127.0 },
                modifiers: Modifiers::default(),
            }),
            ToolOutput::None
        );

        // OCR 结果在中途到达 -> 应追溯锁定第 1 行起笔并覆盖第 1、2 两行
        marker.set_text_lines(vec![
            TextLineBox {
                x: 40.0,
                y: 80.0,
                w: 300.0,
                h: 22.0,
            },
            TextLineBox {
                x: 40.0,
                y: 116.0,
                w: 300.0,
                h: 22.0,
            },
        ]);
        let live = marker.handle_event(ToolEvent::PointerMove {
            pos: CanvasLocalPt { x: 220.0, y: 127.0 },
            modifiers: Modifiers::default(),
        });
        assert!(
            matches!(live, ToolOutput::Preview(ref ps) if ps.len() == 2),
            "expected 2-line preview after mid-drag OCR completion, got {live:?}"
        );

        let committed = marker.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 220.0, y: 127.0 },
            modifiers: Modifiers::default(),
        });
        match committed {
            ToolOutput::Commit(op) => {
                assert_eq!(op.primitives.len(), 2);
                match &op.primitives[0] {
                    DrawPrimitive::MarkerStroke { points, .. } => {
                        assert!((points[0].x - 100.0).abs() < 0.1);
                        assert!((points[0].y - 91.0).abs() < 0.1);
                    }
                    _ => panic!("expected Line 1 MarkerStroke"),
                }
                match &op.primitives[1] {
                    DrawPrimitive::MarkerStroke { points, .. } => {
                        assert!((points[1].x - 220.0).abs() < 0.1);
                        assert!((points[0].y - 127.0).abs() < 0.1);
                    }
                    _ => panic!("expected Line 2 MarkerStroke"),
                }
            }
            _ => panic!("expected Commit"),
        }
    }

    #[test]
    fn marker_heading_above_body_keeps_natural_height_without_overlap() {
        let mut marker = MarkerPlugin::default();
        marker.set_text_lines(vec![
            TextLineBox {
                x: 40.0,
                y: 20.0,
                w: 320.0,
                h: 46.0,
            },
            TextLineBox {
                x: 40.0,
                y: 74.0,
                w: 320.0,
                h: 24.0,
            },
        ]);

        let h_band = marker
            .hovered_text_band(CanvasLocalPt { x: 120.0, y: 43.0 }, false)
            .expect("heading band");
        let b_band = marker
            .hovered_text_band(CanvasLocalPt { x: 120.0, y: 86.0 }, false)
            .expect("body band");

        assert!(
            h_band.height() >= 46.0 + 4.0,
            "heading bar should keep natural height with cushion, got {}",
            h_band.height()
        );
        assert!(
            b_band.height() >= 24.0,
            "body bar must never shrink below glyph height, got {}",
            b_band.height()
        );
        assert!(
            h_band.max_y < b_band.min_y,
            "heading ({}) and body ({}) bars must not overlap",
            h_band.max_y,
            b_band.min_y
        );
    }

    #[test]
    fn marker_bar_always_covers_full_glyph_height_with_cushion_across_tight_and_spacious_pitches() {
        // 1. 紧凑终端 (9pt @ 2x Retina: glyph_h=18, pitch=21.5, 混入 1 处 16px 微距噪点)
        //    必须全段落等高 >= 18.0 (~20.0px, 上下各留 1px) 且行间保 1.5px 细缝
        let mut tight = MarkerPlugin {
            scale: 2.0,
            ..MarkerPlugin::default()
        };
        tight.set_text_lines(vec![
            TextLineBox {
                x: 40.0,
                y: 20.0,
                w: 360.0,
                h: 18.0,
            },
            TextLineBox {
                x: 40.0,
                y: 41.5,
                w: 360.0,
                h: 18.0,
            },
            TextLineBox {
                x: 40.0,
                y: 63.0,
                w: 360.0,
                h: 18.0,
            },
            TextLineBox {
                x: 40.0,
                y: 84.5,
                w: 360.0,
                h: 18.0,
            },
            TextLineBox {
                x: 40.0,
                y: 106.0,
                w: 360.0,
                h: 18.0,
            },
            TextLineBox {
                x: 40.0,
                y: 122.0,
                w: 360.0,
                h: 18.0,
            },
        ]);
        let b0 = tight
            .hovered_text_band(CanvasLocalPt { x: 100.0, y: 29.0 }, false)
            .expect("line 0 band");
        let b1 = tight
            .hovered_text_band(CanvasLocalPt { x: 100.0, y: 50.5 }, false)
            .expect("line 1 band");
        let b5 = tight
            .hovered_text_band(CanvasLocalPt { x: 100.0, y: 131.0 }, false)
            .expect("line 5 band");
        assert!(
            (b0.height() - 20.0).abs() < 0.05,
            "tight terminal bar should be ~20.0px (>18px glyphs), got {}",
            b0.height()
        );
        assert!(
            (b0.height() - b1.height()).abs() < 0.01 && (b0.height() - b5.height()).abs() < 0.01,
            "noisy micro-pitch must not break cohort uniformity: {} vs {} vs {}",
            b0.height(),
            b1.height(),
            b5.height()
        );
        assert!(
            b0.max_y + 1.0 <= b1.min_y,
            "tight adjacent bars must keep crisp gap: {} vs {}",
            b0.max_y,
            b1.min_y
        );

        // 2. 宽松行距 (2x Retina: glyph_h=24, pitch=42 -> 上下各得 ~3pt = 6px 约 1mm 留白)
        let mut spacious = MarkerPlugin {
            scale: 2.0,
            ..MarkerPlugin::default()
        };
        spacious.set_text_lines(vec![
            TextLineBox {
                x: 40.0,
                y: 20.0,
                w: 360.0,
                h: 24.0,
            },
            TextLineBox {
                x: 40.0,
                y: 62.0,
                w: 360.0,
                h: 24.0,
            },
        ]);
        let s0 = spacious
            .hovered_text_band(CanvasLocalPt { x: 100.0, y: 32.0 }, false)
            .expect("spacious line 0");
        assert!(
            (s0.height() - 36.0).abs() < 0.05,
            "spacious 2x line should gain +6px (~3pt/1mm) per side, got {}",
            s0.height()
        );

        // 3. 1x 非 Retina 宽松行距 (glyph_h=14, pitch=24 -> 上下各得 3px)
        let mut standard_1x = MarkerPlugin {
            scale: 1.0,
            ..MarkerPlugin::default()
        };
        standard_1x.set_text_lines(vec![
            TextLineBox {
                x: 40.0,
                y: 20.0,
                w: 240.0,
                h: 14.0,
            },
            TextLineBox {
                x: 40.0,
                y: 44.0,
                w: 240.0,
                h: 14.0,
            },
        ]);
        let u0 = standard_1x
            .hovered_text_band(CanvasLocalPt { x: 100.0, y: 27.0 }, false)
            .expect("1x line 0");
        assert!(
            (u0.height() - 20.0).abs() < 0.05,
            "1x line should gain +3px per side, got {}",
            u0.height()
        );

        // 4. 极端紧贴 (pitch < glyph_h) 亦严禁矮于字形本身
        let mut ultra = MarkerPlugin {
            scale: 2.0,
            ..MarkerPlugin::default()
        };
        ultra.set_text_lines(vec![
            TextLineBox {
                x: 40.0,
                y: 20.0,
                w: 300.0,
                h: 20.0,
            },
            TextLineBox {
                x: 40.0,
                y: 39.0,
                w: 300.0,
                h: 20.0,
            },
        ]);
        let ul0 = ultra
            .hovered_text_band(CanvasLocalPt { x: 100.0, y: 30.0 }, false)
            .expect("ultra-tight line 0");
        assert!(
            ul0.height() >= 20.0 - 0.01,
            "bar must never shrink below glyph_h (20.0), got {}",
            ul0.height()
        );
    }

    #[test]
    fn marker_clamps_left_edge_to_zero_and_cancel_resets_drag() {
        let mut marker = MarkerPlugin::default();
        marker.set_text_lines(vec![TextLineBox {
            x: 1.0,
            y: 40.0,
            w: 180.0,
            h: 22.0,
        }]);

        let band = marker
            .hovered_text_band(CanvasLocalPt { x: 20.0, y: 51.0 }, false)
            .expect("left-edge band");
        assert!(band.min_x >= 0.0, "min_x must clamp to >= 0.0: {:?}", band);

        let _ = marker.handle_event(ToolEvent::PointerDown {
            pos: CanvasLocalPt { x: 20.0, y: 51.0 },
            modifiers: Modifiers::default(),
        });
        assert_eq!(marker.handle_event(ToolEvent::Cancel), ToolOutput::Discard);
        // Cancel 后继续 PointerMove/PointerUp 须完全无操作
        assert_eq!(
            marker.handle_event(ToolEvent::PointerMove {
                pos: CanvasLocalPt { x: 120.0, y: 51.0 },
                modifiers: Modifiers::default(),
            }),
            ToolOutput::None
        );
        assert_eq!(
            marker.handle_event(ToolEvent::PointerUp {
                pos: CanvasLocalPt { x: 120.0, y: 51.0 },
                modifiers: Modifiers::default(),
            }),
            ToolOutput::None
        );

        // 单击贴左边缘文字行: 左边界同样严格 >= 0.0
        let _ = marker.handle_event(ToolEvent::PointerDown {
            pos: CanvasLocalPt { x: 40.0, y: 51.0 },
            modifiers: Modifiers::default(),
        });
        let out = marker.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 41.0, y: 51.0 },
            modifiers: Modifiers::default(),
        });
        match out {
            ToolOutput::Commit(op) => match &op.primitives[0] {
                DrawPrimitive::MarkerStroke { points, .. } => {
                    assert!(
                        points[0].x >= 0.0,
                        "left x must be >= 0.0, got {}",
                        points[0].x
                    );
                }
                _ => panic!("expected MarkerStroke"),
            },
            _ => panic!("expected Commit"),
        }
    }
}
