#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use rayon::prelude::*;

/// 单次滚动截长图最大高度上限 (物理像素), 防止无限滚动导致内存无界增长.
pub const MAX_SCROLL_HEIGHT_PX: u32 = 32_000;
/// 单次滚动截长图总像素字节上限 (画布条带 + 最终拼接输出), 防止 6K/8K 超宽屏在高度上限内占用 GB 级内存.
pub const MAX_SCROLL_TOTAL_BYTES: usize = 512 * 1024 * 1024;

fn max_scroll_height_for_budget(width: u32, max_total_bytes: usize) -> u32 {
    let row_bytes = (width as usize).saturating_mul(4);
    if row_bytes == 0 {
        return 0;
    }
    let rows = max_total_bytes / row_bytes;
    u32::try_from(rows)
        .unwrap_or(u32::MAX)
        .min(MAX_SCROLL_HEIGHT_PX)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollStepOutcome {
    Unchanged,
    Appended { delta_y: u32, total_h: u32 },
    LimitReached { total_h: u32 },
}

/// 跨帧向下滚动长图无损拼接器:
/// - 自动探测首次滚动时的固定顶栏 (`sticky_top_rows`) 与固定底栏 (`sticky_bottom_rows`) 防止重复拼接;
/// - 通过行特征初筛 (大宽度自动 rayon 并行 + 复用上一帧签名零重复哈希) 与多列像素 MAD 精匹配定位精确垂直位移 `delta_y`;
/// - 采用分段 slab (`canvas_slabs`) 存储追加条带并在 `finalize()` 一次性拼接, 消除 20,000px+ 长截图途中多 MB `realloc` 掉帧.
pub struct ScrollStitcher {
    pub width: u32,
    frame_h: u32,
    canvas_slabs: Vec<Vec<u8>>,
    canvas_h: u32,
    last_frame: Vec<u8>,
    sticky_top_rows: u32,
    sticky_bottom_rows: u32,
    footer_rgba: Vec<u8>,
    boundaries_locked: bool,
    prev_sigs: Vec<u32>,
    cur_sigs: Vec<u32>,
    candidates: Vec<(u64, u32)>,
    prev_sigs_valid: bool,
    max_total_bytes: usize,
}

impl ScrollStitcher {
    #[must_use]
    pub fn new(width: u32, frame_h: u32, first_rgba: Vec<u8>) -> Self {
        Self::with_max_total_bytes(width, frame_h, first_rgba, MAX_SCROLL_TOTAL_BYTES)
    }

    fn with_max_total_bytes(
        width: u32,
        frame_h: u32,
        first_rgba: Vec<u8>,
        max_total_bytes: usize,
    ) -> Self {
        let expected = (width as usize)
            .checked_mul(4)
            .and_then(|rb| rb.checked_mul(frame_h as usize))
            .unwrap_or(0);
        let clean = if expected > 0 && first_rgba.len() == expected {
            first_rgba
        } else {
            vec![0; expected]
        };
        let last_frame = clean.clone();
        Self {
            width,
            frame_h,
            canvas_slabs: vec![clean],
            canvas_h: frame_h,
            last_frame,
            sticky_top_rows: 0,
            sticky_bottom_rows: 0,
            footer_rgba: Vec::new(),
            boundaries_locked: false,
            prev_sigs: Vec::with_capacity(frame_h as usize),
            cur_sigs: Vec::with_capacity(frame_h as usize),
            candidates: Vec::with_capacity(frame_h as usize),
            prev_sigs_valid: false,
            max_total_bytes,
        }
    }

    fn max_height_px(&self) -> u32 {
        max_scroll_height_for_budget(self.width, self.max_total_bytes)
    }

    #[must_use]
    pub fn total_height_px(&self) -> u32 {
        self.canvas_h.saturating_add(self.sticky_bottom_rows)
    }

    /// 返回当前可滚动内容区的物理像素高度 (剔除已识别的固定顶栏与固定底栏).
    #[must_use]
    pub fn scrollable_content_height_px(&self) -> u32 {
        self.frame_h
            .saturating_sub(self.sticky_top_rows)
            .saturating_sub(self.sticky_bottom_rows)
    }

    pub fn push_frame(&mut self, frame_h: u32, frame_rgba: &[u8]) -> ScrollStepOutcome {
        let Some(row_bytes) = (self.width as usize).checked_mul(4) else {
            return ScrollStepOutcome::Unchanged;
        };
        let Some(expected_len) = row_bytes.checked_mul(frame_h as usize) else {
            return ScrollStepOutcome::Unchanged;
        };
        if self.width < 16 || frame_h != self.frame_h || frame_rgba.len() != expected_len {
            return ScrollStepOutcome::Unchanged;
        }
        if self.total_height_px() >= self.max_height_px() {
            return ScrollStepOutcome::LimitReached {
                total_h: self.total_height_px(),
            };
        }

        if frames_nearly_identical(&self.last_frame, frame_rgba, self.width, frame_h) {
            return ScrollStepOutcome::Unchanged;
        }

        if !self.boundaries_locked {
            let (top_r, bot_r) =
                detect_sticky_chrome(&self.last_frame, frame_rgba, self.width, frame_h);
            self.sticky_top_rows = top_r;
            self.sticky_bottom_rows = bot_r;
            self.boundaries_locked = true;
            self.prev_sigs_valid = false;
            if bot_r > 0
                && self.canvas_h > bot_r
                && let Some(first_slab) = self.canvas_slabs.first_mut()
            {
                let footer_start = ((self.canvas_h - bot_r) as usize) * row_bytes;
                first_slab.truncate(footer_start);
                self.canvas_h -= bot_r;
            }
        }

        if self.sticky_bottom_rows > 0 {
            let start = ((frame_h - self.sticky_bottom_rows) as usize) * row_bytes;
            self.footer_rgba.clear();
            self.footer_rgba.extend_from_slice(&frame_rgba[start..]);
        }

        let content_top = self.sticky_top_rows;
        let content_end = frame_h.saturating_sub(self.sticky_bottom_rows);
        if content_end <= content_top + 48 {
            return ScrollStepOutcome::Unchanged;
        }

        if !self.prev_sigs_valid {
            compute_row_signatures(
                &self.last_frame,
                self.width,
                row_bytes,
                content_top,
                content_end,
                &mut self.prev_sigs,
            );
            self.prev_sigs_valid = true;
        }
        compute_row_signatures(
            frame_rgba,
            self.width,
            row_bytes,
            content_top,
            content_end,
            &mut self.cur_sigs,
        );

        let Some(dy) = find_downward_scroll_offset(
            &self.last_frame,
            frame_rgba,
            self.width,
            content_top,
            content_end,
            &self.prev_sigs,
            &self.cur_sigs,
            &mut self.candidates,
        ) else {
            return ScrollStepOutcome::Unchanged;
        };

        let avail = self.max_height_px().saturating_sub(self.total_height_px());
        let append_rows = dy.min(avail);
        if append_rows == 0 {
            return ScrollStepOutcome::LimitReached {
                total_h: self.total_height_px(),
            };
        }

        let src_start_row = (content_end - dy) as usize;
        let src_end_row = src_start_row + append_rows as usize;
        self.canvas_slabs
            .push(frame_rgba[src_start_row * row_bytes..src_end_row * row_bytes].to_vec());
        self.canvas_h += append_rows;
        self.last_frame.copy_from_slice(frame_rgba);
        std::mem::swap(&mut self.prev_sigs, &mut self.cur_sigs);

        ScrollStepOutcome::Appended {
            delta_y: append_rows,
            total_h: self.total_height_px(),
        }
    }

    #[must_use]
    pub fn finalize(mut self) -> (u32, u32, Vec<u8>) {
        let has_footer = self.sticky_bottom_rows > 0 && !self.footer_rgba.is_empty();
        if has_footer {
            self.canvas_h += self.sticky_bottom_rows;
        }
        if self.canvas_slabs.len() == 1 && !has_footer {
            let single = self.canvas_slabs.pop().unwrap_or_default();
            return (self.width, self.canvas_h, single);
        }
        let footer_bytes = if has_footer {
            self.footer_rgba.len()
        } else {
            0
        };
        let extra_bytes: usize = self
            .canvas_slabs
            .iter()
            .skip(1)
            .map(Vec::len)
            .sum::<usize>()
            .saturating_add(footer_bytes);
        // 复用首块 slab 并逐块 drain 释放剩余条带, 避免长图收尾时峰值内存翻倍至 2×
        let mut slabs = self.canvas_slabs.into_iter();
        let mut out = slabs.next().unwrap_or_default();
        out.reserve(extra_bytes);
        for slab in slabs {
            out.extend_from_slice(&slab);
        }
        if has_footer {
            out.extend_from_slice(&self.footer_rgba);
        }
        (self.width, self.canvas_h, out)
    }
}

fn effective_compare_width(width: u32) -> u32 {
    // 排除右侧 macOS 浮层滚动条通道 (最宽 40px, 且不超过总宽度的 1/10), 防止滚动条显隐误判页面仍在滚动
    let scrollbar_margin = (width / 10).min(40);
    width.saturating_sub(scrollbar_margin).max(16.min(width))
}

fn row_has_variation(row: &[u8]) -> bool {
    if row.len() < 8 {
        return false;
    }
    let step = (row.len() / 32).max(4) & !3;
    let first = &row[0..4];
    for chunk in row.as_chunks::<4>().0.iter().step_by((step / 4).max(1)) {
        let diff = chunk[0]
            .abs_diff(first[0])
            .max(chunk[1].abs_diff(first[1]))
            .max(chunk[2].abs_diff(first[2]));
        if diff > 6 {
            return true;
        }
    }
    false
}

fn rows_match_mad(a: &[u8], b: &[u8], width: u32, max_mad: u32) -> bool {
    let cmp_w = effective_compare_width(width) as usize;
    let byte_len = (cmp_w * 4).min(a.len()).min(b.len());
    let step_px = (cmp_w / 64).clamp(1, 8);
    let mut sum = 0_u32;
    let mut cnt = 0_u32;
    for (pa, pb) in a[..byte_len]
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b[..byte_len].as_chunks::<4>().0.iter())
        .step_by(step_px)
    {
        sum += u32::from(pa[0].abs_diff(pb[0]))
            + u32::from(pa[1].abs_diff(pb[1]))
            + u32::from(pa[2].abs_diff(pb[2]));
        cnt += 3;
    }
    cnt > 0 && (sum / cnt) <= max_mad
}

fn frames_nearly_identical(a: &[u8], b: &[u8], width: u32, height: u32) -> bool {
    let row_bytes = (width as usize) * 4;
    let cmp_bytes = (effective_compare_width(width) as usize) * 4;
    let step_y = (height / 32).clamp(1, 14) as usize;
    let step_px = ((effective_compare_width(width) as usize) / 48).clamp(1, 8);
    let mut changed_rows = 0_u32;
    let mut sampled_px = 0_u32;
    let mut changed_px = 0_u32;
    for y in (0..height as usize).step_by(step_y) {
        let off = y * row_bytes;
        let ra = &a[off..off + cmp_bytes];
        let rb = &b[off..off + cmp_bytes];
        let mut row_diff = 0_u32;
        let mut row_cnt = 0_u32;
        for (pa, pb) in ra
            .as_chunks::<4>()
            .0
            .iter()
            .zip(rb.as_chunks::<4>().0.iter())
            .step_by(step_px)
        {
            let d = u32::from(pa[0].abs_diff(pb[0]))
                + u32::from(pa[1].abs_diff(pb[1]))
                + u32::from(pa[2].abs_diff(pb[2]));
            row_diff += d;
            row_cnt += 3;
            sampled_px += 1;
            if d > 18 {
                changed_px += 1;
            }
        }
        if row_cnt > 0 && (row_diff / row_cnt) > 3 {
            changed_rows += 1;
        }
    }
    // 容忍极局部闪烁 (例如终端光标闪烁 / 单行状态时间跳动 <1.2% 像素且 <=1 采样行变化),
    // 彻底避免页面已到底部却因光标或滚动条闪烁导致自动滚动停不下来
    changed_rows <= 1 && (changed_px * 1000) <= (sampled_px * 12)
}

fn detect_sticky_chrome(prev: &[u8], cur: &[u8], width: u32, height: u32) -> (u32, u32) {
    let row_bytes = (width as usize) * 4;
    let max_top = (height / 3).min(240);
    let mut top = 0_u32;
    let mut top_non_uniform = 0_u32;
    for y in 0..max_top {
        let off = (y as usize) * row_bytes;
        let ra = &prev[off..off + row_bytes];
        let rb = &cur[off..off + row_bytes];
        if !rows_match_mad(ra, rb, width, 2) {
            break;
        }
        top += 1;
        if row_has_variation(ra) {
            top_non_uniform += 1;
        }
    }
    if top < 8 || top_non_uniform < 4 {
        top = 0;
    }

    let max_bot = (height / 4).min(180);
    let mut bot = 0_u32;
    let mut bot_non_uniform = 0_u32;
    for d in 0..max_bot {
        let y = height - 1 - d;
        if y <= top + 64 {
            break;
        }
        let off = (y as usize) * row_bytes;
        let ra = &prev[off..off + row_bytes];
        let rb = &cur[off..off + row_bytes];
        if !rows_match_mad(ra, rb, width, 2) {
            break;
        }
        bot += 1;
        if row_has_variation(ra) {
            bot_non_uniform += 1;
        }
    }
    if bot < 8 || bot_non_uniform < 4 {
        bot = 0;
    }
    (top, bot)
}

fn row_signature(row: &[u8], width: u32) -> u32 {
    let cmp_w = effective_compare_width(width) as usize;
    let byte_len = (cmp_w * 4).min(row.len());
    let step_px = (cmp_w / 48).clamp(1, 10);
    let mut acc = 0_u32;
    for px in row[..byte_len].as_chunks::<4>().0.iter().step_by(step_px) {
        acc = acc.wrapping_add(u32::from(px[0]) * 3 + u32::from(px[1]) * 6 + u32::from(px[2]));
    }
    acc
}

fn compute_row_signatures(
    frame: &[u8],
    width: u32,
    row_bytes: usize,
    content_top: u32,
    content_end: u32,
    out: &mut Vec<u32>,
) {
    let content_h = content_end.saturating_sub(content_top) as usize;
    out.clear();
    out.reserve(content_h.saturating_sub(out.capacity()));
    if width >= 1200 && content_h >= 64 {
        out.par_extend((content_top..content_end).into_par_iter().map(|y| {
            let off = (y as usize) * row_bytes;
            row_signature(&frame[off..off + row_bytes], width)
        }));
    } else {
        out.extend((content_top..content_end).map(|y| {
            let off = (y as usize) * row_bytes;
            row_signature(&frame[off..off + row_bytes], width)
        }));
    }
}

#[allow(clippy::too_many_arguments)]
fn find_downward_scroll_offset(
    prev: &[u8],
    cur: &[u8],
    width: u32,
    content_top: u32,
    content_end: u32,
    prev_sigs: &[u32],
    cur_sigs: &[u32],
    candidates: &mut Vec<(u64, u32)>,
) -> Option<u32> {
    let content_h = content_end.saturating_sub(content_top);
    let row_bytes = (width as usize) * 4;

    let primary = content_h.clamp(24, 56);
    let anchors = [primary, 20];
    let anchor_cnt = if primary > 20 { 2 } else { 1 };

    for &anchor_h in &anchors[..anchor_cnt] {
        if content_h <= anchor_h + 6 {
            continue;
        }
        // 优先从靠近底缘选取有足够纵向纹理变化的锚点带 (避开底部空白留白/纯色页脚导致误匹配)
        let mut anchor_start = content_end - anchor_h;
        let min_anchor_start = content_top + content_h / 4;
        let mut best_start = anchor_start;
        let mut best_var = strip_variance(prev_sigs, content_top, anchor_start, anchor_h);
        if best_var < 200 {
            let mut probe = anchor_start.saturating_sub(24);
            while probe >= min_anchor_start {
                let v = strip_variance(prev_sigs, content_top, probe, anchor_h);
                if v > best_var {
                    best_var = v;
                    best_start = probe;
                    if v >= 400 {
                        break;
                    }
                }
                if probe < 24 {
                    break;
                }
                probe -= 24;
            }
            anchor_start = best_start;
        }
        if let Some(dy) = match_anchor_strip(
            prev,
            cur,
            width,
            row_bytes,
            content_top,
            content_end,
            anchor_start,
            anchor_h,
            prev_sigs,
            cur_sigs,
            candidates,
        ) {
            return Some(dy);
        }
        // 若上移后的锚点未命中, 退回紧贴底缘尝试一次
        let bottom_start = content_end - anchor_h;
        if anchor_start != bottom_start
            && let Some(dy) = match_anchor_strip(
                prev,
                cur,
                width,
                row_bytes,
                content_top,
                content_end,
                bottom_start,
                anchor_h,
                prev_sigs,
                cur_sigs,
                candidates,
            )
        {
            return Some(dy);
        }
    }
    None
}

fn strip_variance(sigs: &[u32], content_top: u32, strip_start: u32, strip_h: u32) -> u32 {
    let rel = (strip_start.saturating_sub(content_top)) as usize;
    let end = (rel + strip_h as usize).min(sigs.len());
    if end <= rel + 1 {
        return 0;
    }
    sigs[rel..end].windows(2).map(|w| w[0].abs_diff(w[1])).sum()
}

#[allow(clippy::too_many_arguments)]
fn match_anchor_strip(
    prev: &[u8],
    cur: &[u8],
    width: u32,
    row_bytes: usize,
    content_top: u32,
    content_end: u32,
    anchor_start: u32,
    anchor_h: u32,
    prev_sigs: &[u32],
    cur_sigs: &[u32],
    candidates: &mut Vec<(u64, u32)>,
) -> Option<u32> {
    let max_dy = anchor_start.saturating_sub(content_top);
    if max_dy < 4 {
        return None;
    }
    let anchor_rel = (anchor_start - content_top) as usize;
    let anchor_sigs = &prev_sigs[anchor_rel..anchor_rel + anchor_h as usize];

    let anchor_var = strip_variance(prev_sigs, content_top, anchor_start, anchor_h);
    let sample_step = if anchor_var == 0 || anchor_h <= 24 {
        1
    } else {
        2
    };

    candidates.clear();
    for dy in 4..=max_dy {
        let cur_start = anchor_start - dy;
        let cur_rel = (cur_start - content_top) as usize;
        let mut sad = 0_u64;
        for r in (0..anchor_h as usize).step_by(sample_step) {
            sad += u64::from(anchor_sigs[r].abs_diff(cur_sigs[cur_rel + r]));
        }
        candidates.push((sad, dy));
    }
    let k = candidates.len().min(16);
    if k > 0 {
        candidates.select_nth_unstable_by_key(k - 1, |c| (c.0, c.1));
        candidates[..k].sort_by_key(|c| (c.0, c.1));
    }

    let cmp_w = effective_compare_width(width) as usize;
    let cmp_bytes = cmp_w * 4;
    let step_px = (cmp_w / 72).clamp(1, 8);

    // 对前 16 个最佳候选执行真像素多列 MAD 精细验证 + 全局重叠区交叉校验
    let mut best: Option<(u32, u32)> = None;
    for &(_, dy) in candidates.iter().take(16) {
        let cur_start = anchor_start - dy;
        let mut total_diff = 0_u64;
        let mut samples = 0_u64;
        for r in (0..anchor_h).step_by(2) {
            let p_off = ((anchor_start + r) as usize) * row_bytes;
            let c_off = ((cur_start + r) as usize) * row_bytes;
            let pa_slice = &prev[p_off..p_off + cmp_bytes];
            let pb_slice = &cur[c_off..c_off + cmp_bytes];
            for (pa, pb) in pa_slice
                .as_chunks::<4>()
                .0
                .iter()
                .zip(pb_slice.as_chunks::<4>().0.iter())
                .step_by(step_px)
            {
                total_diff += u64::from(pa[0].abs_diff(pb[0]))
                    + u64::from(pa[1].abs_diff(pb[1]))
                    + u64::from(pa[2].abs_diff(pb[2]));
                samples += 3;
            }
        }
        if samples == 0 {
            continue;
        }
        let mad = (total_diff / samples) as u32;
        if mad > 8 {
            continue;
        }
        // 全局重叠区多行交叉验证: 剔除重复底色/条纹导致的伪位移匹配
        let overlap_h = content_end.saturating_sub(content_top + dy);
        if overlap_h >= 24 {
            let checks = 6_u32;
            let mut ov_diff = 0_u64;
            let mut ov_samples = 0_u64;
            for i in 0..checks {
                let rel_y = (i * (overlap_h - 1)) / (checks - 1).max(1);
                let prev_y = content_top + dy + rel_y;
                let cur_y = content_top + rel_y;
                let p_off = (prev_y as usize) * row_bytes;
                let c_off = (cur_y as usize) * row_bytes;
                let pa_slice = &prev[p_off..p_off + cmp_bytes];
                let pb_slice = &cur[c_off..c_off + cmp_bytes];
                for (pa, pb) in pa_slice
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .zip(pb_slice.as_chunks::<4>().0.iter())
                    .step_by(step_px)
                {
                    ov_diff += u64::from(pa[0].abs_diff(pb[0]))
                        + u64::from(pa[1].abs_diff(pb[1]))
                        + u64::from(pa[2].abs_diff(pb[2]));
                    ov_samples += 3;
                }
            }
            if ov_samples > 0 && ((ov_diff / ov_samples) as u32) > 12 {
                continue;
            }
        }
        if best.is_none_or(|(bm, _)| mad < bm) {
            best = Some((mad, dy));
            if mad == 0 {
                break;
            }
        }
    }
    best.map(|(_, dy)| dy)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_synthetic_doc(w: u32, total_h: u32) -> Vec<u8> {
        let mut out = vec![255_u8; (w * total_h * 4) as usize];
        for y in 0..total_h {
            let stripe = (y / 14) % 7;
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                let band = if (x + y * 5) % 23 < 10 { 40 } else { 220 };
                out[idx] = ((stripe * 37 + y * 3) % 200 + 25) as u8;
                out[idx + 1] = band as u8;
                out[idx + 2] = ((x * 5 + y * 7) % 190 + 30) as u8;
                out[idx + 3] = 255;
            }
        }
        out
    }

    fn slice_frame(doc: &[u8], w: u32, start_y: u32, frame_h: u32) -> Vec<u8> {
        let rb = (w * 4) as usize;
        doc[(start_y as usize) * rb..((start_y + frame_h) as usize) * rb].to_vec()
    }

    #[test]
    fn stitches_tall_document_across_variable_scroll_steps_bit_exact() {
        let (w, total_h, win_h) = (240_u32, 520_u32, 200_u32);
        let doc = make_synthetic_doc(w, total_h);

        let mut stitcher = ScrollStitcher::new(w, win_h, slice_frame(&doc, w, 0, win_h));
        // 重复帧应跳过
        assert_eq!(
            stitcher.push_frame(win_h, &slice_frame(&doc, w, 0, win_h)),
            ScrollStepOutcome::Unchanged
        );
        // 变步长向下滚动直到总高 520
        assert_eq!(
            stitcher.push_frame(win_h, &slice_frame(&doc, w, 90, win_h)),
            ScrollStepOutcome::Appended {
                delta_y: 90,
                total_h: 290,
            }
        );
        assert_eq!(
            stitcher.push_frame(win_h, &slice_frame(&doc, w, 200, win_h)),
            ScrollStepOutcome::Appended {
                delta_y: 110,
                total_h: 400,
            }
        );
        assert_eq!(
            stitcher.push_frame(win_h, &slice_frame(&doc, w, 320, win_h)),
            ScrollStepOutcome::Appended {
                delta_y: 120,
                total_h: 520,
            }
        );

        let (fw, fh, stitched) = stitcher.finalize();
        assert_eq!((fw, fh), (w, total_h));
        assert_eq!(stitched, doc);
    }

    #[test]
    fn stitches_page_with_sticky_header_without_duplicating_header() {
        let (w, body_h, header_h, win_h) = (220_u32, 420_u32, 28_u32, 200_u32);
        let body = make_synthetic_doc(w, body_h);
        let mut header = vec![0_u8; (w * header_h * 4) as usize];
        for y in 0..header_h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                header[idx] = if (x / 12 + y / 4) % 2 == 0 { 32 } else { 230 };
                header[idx + 1] = 110;
                header[idx + 2] = 240;
                header[idx + 3] = 255;
            }
        }
        let view_h = win_h - header_h;
        let compose_view = |scroll_y: u32| -> Vec<u8> {
            let mut f = header.clone();
            f.extend_from_slice(&slice_frame(&body, w, scroll_y, view_h));
            f
        };

        let mut stitcher = ScrollStitcher::new(w, win_h, compose_view(0));
        let step1 = stitcher.push_frame(win_h, &compose_view(100));
        assert_eq!(
            step1,
            ScrollStepOutcome::Appended {
                delta_y: 100,
                total_h: 300,
            }
        );
        let step2 = stitcher.push_frame(win_h, &compose_view(body_h - view_h));
        assert!(matches!(step2, ScrollStepOutcome::Appended { .. }));

        let (fw, fh, stitched) = stitcher.finalize();
        assert_eq!(fw, w);
        assert_eq!(fh, header_h + body_h);
        let rb = (w * 4) as usize;
        // 顶栏仅保留在最顶部一次, 正文 100% 等同 `body`
        assert_eq!(&stitched[..(header_h as usize) * rb], header.as_slice());
        assert_eq!(&stitched[(header_h as usize) * rb..], body.as_slice());
    }

    #[test]
    fn wide_parallel_signatures_and_multi_slab_stitch_bit_exact() {
        let (w, total_h, win_h) = (1280_u32, 920_u32, 220_u32);
        let doc = make_synthetic_doc(w, total_h);
        let mut stitcher = ScrollStitcher::new(w, win_h, slice_frame(&doc, w, 0, win_h));
        let mut pos = 0_u32;
        for step in [80, 95, 110, 85, 105, 120, 105] {
            pos += step;
            let out = stitcher.push_frame(win_h, &slice_frame(&doc, w, pos, win_h));
            assert_eq!(
                out,
                ScrollStepOutcome::Appended {
                    delta_y: step,
                    total_h: pos + win_h,
                }
            );
        }
        assert_eq!(stitcher.canvas_slabs.len(), 8);
        let (fw, fh, stitched) = stitcher.finalize();
        assert_eq!((fw, fh), (w, total_h));
        assert_eq!(stitched, doc);
    }

    #[test]
    fn byte_budget_caps_max_height_for_ultrawide_frames() {
        assert_eq!(
            max_scroll_height_for_budget(3840, MAX_SCROLL_TOTAL_BYTES),
            MAX_SCROLL_HEIGHT_PX
        );
        let expected_8k = (MAX_SCROLL_TOTAL_BYTES / (7680 * 4)) as u32;
        assert_eq!(
            max_scroll_height_for_budget(7680, MAX_SCROLL_TOTAL_BYTES),
            expected_8k
        );
        assert!(expected_8k < MAX_SCROLL_HEIGHT_PX);
        assert_eq!(max_scroll_height_for_budget(0, MAX_SCROLL_TOTAL_BYTES), 0);
    }

    #[test]
    fn push_frame_stops_at_total_byte_budget_before_height_limit() {
        let (w, total_h, win_h) = (240_u32, 520_u32, 200_u32);
        let doc = make_synthetic_doc(w, total_h);
        let row_bytes = (w as usize) * 4;
        let budget = 400 * row_bytes;
        let mut stitcher =
            ScrollStitcher::with_max_total_bytes(w, win_h, slice_frame(&doc, w, 0, win_h), budget);
        assert_eq!(stitcher.max_height_px(), 400);
        assert_eq!(
            stitcher.push_frame(win_h, &slice_frame(&doc, w, 90, win_h)),
            ScrollStepOutcome::Appended {
                delta_y: 90,
                total_h: 290,
            }
        );
        assert_eq!(
            stitcher.push_frame(win_h, &slice_frame(&doc, w, 200, win_h)),
            ScrollStepOutcome::Appended {
                delta_y: 110,
                total_h: 400,
            }
        );
        assert_eq!(
            stitcher.push_frame(win_h, &slice_frame(&doc, w, 320, win_h)),
            ScrollStepOutcome::LimitReached { total_h: 400 }
        );
        assert_eq!(stitcher.total_height_px(), 400);
    }

    #[test]
    fn scrollbar_fade_and_blinking_cursor_report_unchanged_at_bottom() {
        let (w, win_h) = (400_u32, 300_u32);
        let base = make_synthetic_doc(w, win_h);
        let mut mutated = base.clone();
        // 1. 右侧滚动条通道完全变色 (最右侧 20px)
        for y in 40..180 {
            for x in (w - 18)..w {
                let idx = ((y * w + x) * 4) as usize;
                mutated[idx] = 180;
                mutated[idx + 1] = 180;
                mutated[idx + 2] = 180;
            }
        }
        // 2. 模拟单个终端闪烁光标 (8x14px 块)
        for y in 120..134 {
            for x in 40..48 {
                let idx = ((y * w + x) * 4) as usize;
                mutated[idx] = 255;
                mutated[idx + 1] = 255;
                mutated[idx + 2] = 255;
            }
        }
        let mut stitcher = ScrollStitcher::new(w, win_h, base);
        assert_eq!(
            stitcher.push_frame(win_h, &mutated),
            ScrollStepOutcome::Unchanged
        );
    }

    #[test]
    fn large_step_scroll_with_blank_bottom_margin_stitches_bit_exact() {
        let (w, total_h, win_h) = (320_u32, 900_u32, 300_u32);
        let mut doc = make_synthetic_doc(w, total_h);
        // 在首次视口底缘 220..300 制造纯白留白, 验证自适应高纹理锚点上移
        for y in 220..300 {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                doc[idx] = 250;
                doc[idx + 1] = 250;
                doc[idx + 2] = 250;
            }
        }
        let mut stitcher = ScrollStitcher::new(w, win_h, slice_frame(&doc, w, 0, win_h));
        // 大步距 170px (视口高度的 56.7%) 连续向下滚动
        for pos in [170_u32, 340, 510, 600] {
            let out = stitcher.push_frame(win_h, &slice_frame(&doc, w, pos, win_h));
            assert!(
                matches!(out, ScrollStepOutcome::Appended { .. }),
                "expected append at pos={pos}, got {out:?}"
            );
        }
        let (fw, fh, stitched) = stitcher.finalize();
        assert_eq!((fw, fh), (w, total_h));
        assert_eq!(stitched, doc);
    }
}
