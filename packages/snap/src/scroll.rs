#![cfg_attr(not(target_os = "macos"), allow(dead_code))]

use rayon::prelude::*;

/// 单次滚动截长图最大高度/宽度上限 (物理像素), 防止无限滚动导致内存无界增长.
pub const MAX_SCROLL_HEIGHT_PX: u32 = 32_000;
pub const MAX_SCROLL_WIDTH_PX: u32 = 32_000;
/// 单次滚动截长图总像素字节上限 (画布条带 + 最终拼接输出), 防止 6K/8K 超宽屏在尺寸上限内占用 GB 级内存.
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

fn max_scroll_width_for_budget(height: u32, max_total_bytes: usize) -> u32 {
    let col_bytes = (height as usize).saturating_mul(4);
    if col_bytes == 0 {
        return 0;
    }
    let cols = max_total_bytes / col_bytes;
    u32::try_from(cols)
        .unwrap_or(u32::MAX)
        .min(MAX_SCROLL_WIDTH_PX)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollAxis {
    Vertical,
    Horizontal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollDirection {
    Down,
    Up,
    Right,
    Left,
}

impl ScrollDirection {
    #[must_use]
    pub const fn axis(self) -> ScrollAxis {
        match self {
            Self::Down | Self::Up => ScrollAxis::Vertical,
            Self::Right | Self::Left => ScrollAxis::Horizontal,
        }
    }

    #[must_use]
    pub const fn opposite(self) -> Self {
        match self {
            Self::Down => Self::Up,
            Self::Up => Self::Down,
            Self::Right => Self::Left,
            Self::Left => Self::Right,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScrollStepOutcome {
    /// 帧像素几乎未变, 或已匹配到历史回滚位置 (`delta_new <= 0`).
    Unchanged,
    /// 帧像素发生了明显变化, 但未找到足够重叠区域 (例如单步过大、动画过渡或粘性区突变).
    Unmatched,
    Appended {
        delta_y: u32,
        total_h: u32,
    },
    LimitReached {
        total_h: u32,
    },
}

/// 跨帧四向滚动长图无损拼接器 (支持向下/向上纵向长图与向右/向左横向宽图):
/// - 自动探测首次有效滚动时的固定边栏 (`sticky_top_rows`/`sticky_bottom_rows` 或 `sticky_left_cols`/`sticky_right_cols`);
/// - 跟踪有符号偏移 `(scroll_pos, min_pos, max_pos)`, 回滚或抖动绝不重复拼接;
/// - 通过行/列签名初筛 (大尺寸 rayon 并行 + 复用上一帧签名零重复哈希) 与全局重叠区多列/多行 MAD 精匹配消除撕裂;
/// - 采用分段 slab 存储条带并在 `finalize()` 一次性拼接, 消除长/宽图途中多 MB `realloc` 掉帧.
pub struct ScrollStitcher {
    pub width: u32,
    frame_h: u32,
    locked_axis: Option<ScrollAxis>,
    // Vertical slabs (`canvas_slabs` keeps initial center frame at [0] + bottom appended slabs)
    header_rgba: Vec<u8>,
    top_slabs: Vec<Vec<u8>>,
    canvas_slabs: Vec<Vec<u8>>,
    footer_rgba: Vec<u8>,
    canvas_h: u32,
    top_added_rows: u32,
    sticky_top_rows: u32,
    sticky_bottom_rows: u32,
    scroll_y: i64,
    min_y: i64,
    max_y: i64,
    // Horizontal slabs (each strip is `(strip_w, row_major_rgba)` of height `frame_h`)
    left_sticky_rgba: Vec<u8>,
    left_slabs: Vec<(u32, Vec<u8>)>,
    center_h_slab: Vec<u8>,
    right_slabs: Vec<(u32, Vec<u8>)>,
    right_sticky_rgba: Vec<u8>,
    canvas_w: u32,
    left_added_cols: u32,
    sticky_left_cols: u32,
    sticky_right_cols: u32,
    scroll_x: i64,
    min_x: i64,
    max_x: i64,
    // Shared scratch / signatures
    last_frame: Vec<u8>,
    boundaries_locked: bool,
    prev_sigs: Vec<u32>,
    cur_sigs: Vec<u32>,
    prev_col_sigs: Vec<u32>,
    cur_col_sigs: Vec<u32>,
    candidates: Vec<(u64, u32)>,
    prev_sigs_valid: bool,
    prev_col_sigs_valid: bool,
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
            locked_axis: None,
            header_rgba: Vec::new(),
            top_slabs: Vec::new(),
            canvas_slabs: vec![clean],
            footer_rgba: Vec::new(),
            canvas_h: frame_h,
            top_added_rows: 0,
            sticky_top_rows: 0,
            sticky_bottom_rows: 0,
            scroll_y: 0,
            min_y: 0,
            max_y: 0,
            left_sticky_rgba: Vec::new(),
            left_slabs: Vec::new(),
            center_h_slab: Vec::new(),
            right_slabs: Vec::new(),
            right_sticky_rgba: Vec::new(),
            canvas_w: width,
            left_added_cols: 0,
            sticky_left_cols: 0,
            sticky_right_cols: 0,
            scroll_x: 0,
            min_x: 0,
            max_x: 0,
            last_frame,
            boundaries_locked: false,
            prev_sigs: Vec::with_capacity(frame_h as usize),
            cur_sigs: Vec::with_capacity(frame_h as usize),
            prev_col_sigs: Vec::with_capacity(width as usize),
            cur_col_sigs: Vec::with_capacity(width as usize),
            candidates: Vec::with_capacity(frame_h.max(width) as usize),
            prev_sigs_valid: false,
            prev_col_sigs_valid: false,
            max_total_bytes,
        }
    }

    fn max_height_px(&self) -> u32 {
        max_scroll_height_for_budget(self.width, self.max_total_bytes)
    }

    fn max_width_px(&self) -> u32 {
        max_scroll_width_for_budget(self.frame_h, self.max_total_bytes)
    }

    #[must_use]
    pub fn axis(&self) -> Option<ScrollAxis> {
        self.locked_axis
    }

    #[must_use]
    pub fn total_width_px(&self) -> u32 {
        if self.locked_axis == Some(ScrollAxis::Horizontal) {
            self.sticky_left_cols
                .saturating_add(self.left_added_cols)
                .saturating_add(self.canvas_w)
                .saturating_add(self.sticky_right_cols)
        } else {
            self.width
        }
    }

    #[must_use]
    pub fn total_height_px(&self) -> u32 {
        if self.locked_axis == Some(ScrollAxis::Horizontal) {
            self.frame_h
        } else {
            self.sticky_top_rows
                .saturating_add(self.top_added_rows)
                .saturating_add(self.canvas_h)
                .saturating_add(self.sticky_bottom_rows)
        }
    }

    #[must_use]
    pub fn scrollable_content_height_px(&self) -> u32 {
        self.frame_h
            .saturating_sub(self.sticky_top_rows)
            .saturating_sub(self.sticky_bottom_rows)
    }

    #[must_use]
    pub fn scrollable_content_span_px(&self, dir: ScrollDirection) -> u32 {
        match dir.axis() {
            ScrollAxis::Vertical => self.scrollable_content_height_px(),
            ScrollAxis::Horizontal => self
                .width
                .saturating_sub(self.sticky_left_cols)
                .saturating_sub(self.sticky_right_cols),
        }
    }

    /// 返回当前相对首帧的有符号滚动偏移 (物理像素): 向下/向右为正, 向上/向左为负.
    #[must_use]
    pub fn scroll_offset_px(&self, axis: ScrollAxis) -> i64 {
        match axis {
            ScrollAxis::Vertical => self.scroll_y,
            ScrollAxis::Horizontal => self.scroll_x,
        }
    }

    pub fn push_frame(&mut self, frame_h: u32, frame_rgba: &[u8]) -> ScrollStepOutcome {
        self.push_frame_directed(frame_h, frame_rgba, None)
    }

    pub fn push_frame_directed(
        &mut self,
        frame_h: u32,
        frame_rgba: &[u8],
        hint: Option<ScrollDirection>,
    ) -> ScrollStepOutcome {
        let Some(row_bytes) = (self.width as usize).checked_mul(4) else {
            return ScrollStepOutcome::Unchanged;
        };
        let Some(expected_len) = row_bytes.checked_mul(frame_h as usize) else {
            return ScrollStepOutcome::Unchanged;
        };
        if self.width < 16 || frame_h != self.frame_h || frame_rgba.len() != expected_len {
            return ScrollStepOutcome::Unchanged;
        }
        if frames_nearly_identical(&self.last_frame, frame_rgba, self.width, frame_h) {
            return ScrollStepOutcome::Unchanged;
        }

        // 若已锁定滚动轴, 拒绝来自垂直轴的冲突 hint, 避免破坏已有画布
        if let (Some(locked), Some(h)) = (self.locked_axis, hint)
            && locked != h.axis()
        {
            return ScrollStepOutcome::Unchanged;
        }

        let try_vertical = match (self.locked_axis, hint) {
            (Some(ScrollAxis::Vertical), _) => true,
            (Some(ScrollAxis::Horizontal), _) => false,
            (None, Some(h)) => h.axis() == ScrollAxis::Vertical,
            (None, None) => true,
        };
        let try_horizontal = match (self.locked_axis, hint) {
            (Some(ScrollAxis::Horizontal), _) => true,
            (Some(ScrollAxis::Vertical), _) => false,
            (None, Some(h)) => h.axis() == ScrollAxis::Horizontal,
            (None, None) => true,
        };

        let mut unmatched = false;
        if try_vertical {
            let outcome = self.try_push_vertical(frame_h, row_bytes, frame_rgba, hint);
            if matches!(
                outcome,
                ScrollStepOutcome::Appended { .. } | ScrollStepOutcome::LimitReached { .. }
            ) || self.locked_axis == Some(ScrollAxis::Vertical)
            {
                return outcome;
            }
            if outcome == ScrollStepOutcome::Unmatched {
                unmatched = true;
            }
        }
        if try_horizontal {
            let outcome = self.try_push_horizontal(frame_h, row_bytes, frame_rgba, hint);
            if matches!(
                outcome,
                ScrollStepOutcome::Appended { .. } | ScrollStepOutcome::LimitReached { .. }
            ) || self.locked_axis == Some(ScrollAxis::Horizontal)
            {
                return outcome;
            }
            if outcome == ScrollStepOutcome::Unmatched {
                unmatched = true;
            }
        }
        if unmatched {
            ScrollStepOutcome::Unmatched
        } else {
            ScrollStepOutcome::Unchanged
        }
    }

    fn try_push_vertical(
        &mut self,
        frame_h: u32,
        row_bytes: usize,
        frame_rgba: &[u8],
        hint: Option<ScrollDirection>,
    ) -> ScrollStepOutcome {
        if self.total_height_px() >= self.max_height_px() {
            return ScrollStepOutcome::LimitReached {
                total_h: self.total_height_px(),
            };
        }

        let (top_r, bot_r) =
            if self.boundaries_locked && self.locked_axis == Some(ScrollAxis::Vertical) {
                (self.sticky_top_rows, self.sticky_bottom_rows)
            } else {
                detect_sticky_chrome(&self.last_frame, frame_rgba, self.width, frame_h)
            };
        let content_top = top_r;
        let content_end = frame_h.saturating_sub(bot_r);
        if content_end <= content_top + 48 {
            return ScrollStepOutcome::Unmatched;
        }

        let reuse_prev = self.boundaries_locked
            && self.locked_axis == Some(ScrollAxis::Vertical)
            && self.prev_sigs_valid;
        if !reuse_prev {
            compute_row_signatures(
                &self.last_frame,
                self.width,
                row_bytes,
                content_top,
                content_end,
                &mut self.prev_sigs,
            );
        }
        compute_row_signatures(
            frame_rgba,
            self.width,
            row_bytes,
            content_top,
            content_end,
            &mut self.cur_sigs,
        );

        let dir_order: &[ScrollDirection] = match hint {
            Some(ScrollDirection::Down) => &[ScrollDirection::Down],
            Some(ScrollDirection::Up) => &[ScrollDirection::Up],
            _ => &[ScrollDirection::Down, ScrollDirection::Up],
        };

        let mut matched: Option<(u32, u32, ScrollDirection, u32)> = None;
        for &dir in dir_order {
            let hit = match dir {
                ScrollDirection::Down => find_vertical_scroll_offset(
                    &self.last_frame,
                    frame_rgba,
                    self.width,
                    content_top,
                    content_end,
                    &self.prev_sigs,
                    &self.cur_sigs,
                    false,
                    &mut self.candidates,
                ),
                ScrollDirection::Up => find_vertical_scroll_offset(
                    &self.last_frame,
                    frame_rgba,
                    self.width,
                    content_top,
                    content_end,
                    &self.prev_sigs,
                    &self.cur_sigs,
                    true,
                    &mut self.candidates,
                ),
                _ => None,
            };
            if let Some((mad, ov_mad, dy)) = hit
                && matched.is_none_or(|(bm, bov, _, _)| (mad, ov_mad) < (bm, bov))
            {
                matched = Some((mad, ov_mad, dir, dy));
                if mad == 0 && ov_mad == 0 {
                    break;
                }
            }
        }
        let Some((_, _, dir, dy)) = matched else {
            return ScrollStepOutcome::Unmatched;
        };

        // 仅在首次确认真实位移后才锁定纵向轴与固定顶/底栏, 杜绝误锁
        if !self.boundaries_locked {
            self.sticky_top_rows = top_r;
            self.sticky_bottom_rows = bot_r;
            self.boundaries_locked = true;
            self.locked_axis = Some(ScrollAxis::Vertical);
            self.prev_sigs_valid = true;

            if (top_r > 0 || bot_r > 0)
                && let Some(first_slab) = self.canvas_slabs.first_mut()
            {
                let top_bytes = (top_r as usize) * row_bytes;
                let end_bytes = ((frame_h - bot_r) as usize) * row_bytes;
                if top_r > 0 {
                    self.header_rgba = first_slab[..top_bytes].to_vec();
                }
                if bot_r > 0 {
                    self.footer_rgba = first_slab[end_bytes..].to_vec();
                }
                let trimmed = first_slab[top_bytes..end_bytes].to_vec();
                *first_slab = trimmed;
                self.canvas_h = frame_h - top_r - bot_r;
            }
        }

        if self.sticky_bottom_rows > 0 {
            let start = ((frame_h - self.sticky_bottom_rows) as usize) * row_bytes;
            self.footer_rgba.clear();
            self.footer_rgba.extend_from_slice(&frame_rgba[start..]);
        }

        let avail = self.max_height_px().saturating_sub(self.total_height_px());
        let outcome = match dir {
            ScrollDirection::Down => {
                let next_y = self.scroll_y.saturating_add(i64::from(dy));
                let delta_new = next_y - self.max_y;
                if delta_new <= 0 {
                    self.scroll_y = next_y;
                    self.last_frame.copy_from_slice(frame_rgba);
                    std::mem::swap(&mut self.prev_sigs, &mut self.cur_sigs);
                    self.prev_sigs_valid = true;
                    return ScrollStepOutcome::Unchanged;
                }
                let need_rows = u32::try_from(delta_new).unwrap_or(u32::MAX);
                let append_rows = need_rows.min(avail);
                if append_rows == 0 {
                    return ScrollStepOutcome::LimitReached {
                        total_h: self.total_height_px(),
                    };
                }
                let src_start_row = (content_end - need_rows) as usize;
                let src_end_row = src_start_row + append_rows as usize;
                self.canvas_slabs
                    .push(frame_rgba[src_start_row * row_bytes..src_end_row * row_bytes].to_vec());
                self.canvas_h += append_rows;
                self.max_y += i64::from(append_rows);
                self.scroll_y = self.max_y;
                ScrollStepOutcome::Appended {
                    delta_y: append_rows,
                    total_h: self.total_height_px(),
                }
            }
            ScrollDirection::Up => {
                let next_y = self.scroll_y.saturating_sub(i64::from(dy));
                let delta_new = self.min_y - next_y;
                if delta_new <= 0 {
                    self.scroll_y = next_y;
                    self.last_frame.copy_from_slice(frame_rgba);
                    std::mem::swap(&mut self.prev_sigs, &mut self.cur_sigs);
                    self.prev_sigs_valid = true;
                    return ScrollStepOutcome::Unchanged;
                }
                let need_rows = u32::try_from(delta_new).unwrap_or(u32::MAX);
                let prepend_rows = need_rows.min(avail);
                if prepend_rows == 0 {
                    return ScrollStepOutcome::LimitReached {
                        total_h: self.total_height_px(),
                    };
                }
                // 仅提取超越历史最顶 `min_y` 的最新 `prepend_rows` 行, 保持画布顺序自顶向下
                let src_start_row = (content_top + need_rows - prepend_rows) as usize;
                let src_end_row = src_start_row + prepend_rows as usize;
                self.top_slabs
                    .push(frame_rgba[src_start_row * row_bytes..src_end_row * row_bytes].to_vec());
                self.top_added_rows += prepend_rows;
                self.min_y -= i64::from(prepend_rows);
                self.scroll_y = self.min_y;
                ScrollStepOutcome::Appended {
                    delta_y: prepend_rows,
                    total_h: self.total_height_px(),
                }
            }
            _ => return ScrollStepOutcome::Unchanged,
        };

        self.last_frame.copy_from_slice(frame_rgba);
        std::mem::swap(&mut self.prev_sigs, &mut self.cur_sigs);
        self.prev_sigs_valid = true;
        outcome
    }

    fn try_push_horizontal(
        &mut self,
        frame_h: u32,
        row_bytes: usize,
        frame_rgba: &[u8],
        hint: Option<ScrollDirection>,
    ) -> ScrollStepOutcome {
        if self.total_width_px() >= self.max_width_px() {
            return ScrollStepOutcome::LimitReached {
                total_h: self.total_width_px(),
            };
        }

        let (left_c, right_c) =
            if self.boundaries_locked && self.locked_axis == Some(ScrollAxis::Horizontal) {
                (self.sticky_left_cols, self.sticky_right_cols)
            } else {
                detect_sticky_chrome_horizontal(&self.last_frame, frame_rgba, self.width, frame_h)
            };
        let content_left = left_c;
        let content_right = self.width.saturating_sub(right_c);
        if content_right <= content_left + 48 {
            return ScrollStepOutcome::Unmatched;
        }

        let reuse_prev = self.boundaries_locked
            && self.locked_axis == Some(ScrollAxis::Horizontal)
            && self.prev_col_sigs_valid;
        if !reuse_prev {
            compute_col_signatures(
                &self.last_frame,
                row_bytes,
                frame_h,
                content_left,
                content_right,
                &mut self.prev_col_sigs,
            );
        }
        compute_col_signatures(
            frame_rgba,
            row_bytes,
            frame_h,
            content_left,
            content_right,
            &mut self.cur_col_sigs,
        );

        let dir_order: &[ScrollDirection] = match hint {
            Some(ScrollDirection::Right) => &[ScrollDirection::Right],
            Some(ScrollDirection::Left) => &[ScrollDirection::Left],
            _ => &[ScrollDirection::Right, ScrollDirection::Left],
        };

        let mut matched: Option<(u32, u32, ScrollDirection, u32)> = None;
        for &dir in dir_order {
            let hit = match dir {
                ScrollDirection::Right => find_horizontal_scroll_offset(
                    &self.last_frame,
                    frame_rgba,
                    row_bytes,
                    frame_h,
                    content_left,
                    content_right,
                    &self.prev_col_sigs,
                    &self.cur_col_sigs,
                    false,
                    &mut self.candidates,
                ),
                ScrollDirection::Left => find_horizontal_scroll_offset(
                    &self.last_frame,
                    frame_rgba,
                    row_bytes,
                    frame_h,
                    content_left,
                    content_right,
                    &self.prev_col_sigs,
                    &self.cur_col_sigs,
                    true,
                    &mut self.candidates,
                ),
                _ => None,
            };
            if let Some((mad, ov_mad, dx)) = hit
                && matched.is_none_or(|(bm, bov, _, _)| (mad, ov_mad) < (bm, bov))
            {
                matched = Some((mad, ov_mad, dir, dx));
                if mad == 0 && ov_mad == 0 {
                    break;
                }
            }
        }
        let Some((_, _, dir, dx)) = matched else {
            return ScrollStepOutcome::Unmatched;
        };

        if !self.boundaries_locked {
            self.sticky_left_cols = left_c;
            self.sticky_right_cols = right_c;
            self.boundaries_locked = true;
            self.locked_axis = Some(ScrollAxis::Horizontal);
            self.prev_col_sigs_valid = true;

            let first = self.canvas_slabs.pop().unwrap_or_default();
            if left_c > 0 {
                self.left_sticky_rgba = extract_cols(&first, row_bytes, frame_h, 0, left_c);
            }
            if right_c > 0 {
                self.right_sticky_rgba =
                    extract_cols(&first, row_bytes, frame_h, self.width - right_c, right_c);
            }
            let cw = self.width - left_c - right_c;
            self.center_h_slab = extract_cols(&first, row_bytes, frame_h, left_c, cw);
            self.canvas_w = cw;
        }

        if self.sticky_right_cols > 0 {
            self.right_sticky_rgba = extract_cols(
                frame_rgba,
                row_bytes,
                frame_h,
                self.width - self.sticky_right_cols,
                self.sticky_right_cols,
            );
        }

        let avail = self.max_width_px().saturating_sub(self.total_width_px());
        let outcome = match dir {
            ScrollDirection::Right => {
                let next_x = self.scroll_x.saturating_add(i64::from(dx));
                let delta_new = next_x - self.max_x;
                if delta_new <= 0 {
                    self.scroll_x = next_x;
                    self.last_frame.copy_from_slice(frame_rgba);
                    std::mem::swap(&mut self.prev_col_sigs, &mut self.cur_col_sigs);
                    self.prev_col_sigs_valid = true;
                    return ScrollStepOutcome::Unchanged;
                }
                let need_cols = u32::try_from(delta_new).unwrap_or(u32::MAX);
                let append_cols = need_cols.min(avail);
                if append_cols == 0 {
                    return ScrollStepOutcome::LimitReached {
                        total_h: self.total_width_px(),
                    };
                }
                let start_col = content_right - need_cols;
                let strip = extract_cols(frame_rgba, row_bytes, frame_h, start_col, append_cols);
                self.right_slabs.push((append_cols, strip));
                self.canvas_w += append_cols;
                self.max_x += i64::from(append_cols);
                self.scroll_x = self.max_x;
                ScrollStepOutcome::Appended {
                    delta_y: append_cols,
                    total_h: self.total_width_px(),
                }
            }
            ScrollDirection::Left => {
                let next_x = self.scroll_x.saturating_sub(i64::from(dx));
                let delta_new = self.min_x - next_x;
                if delta_new <= 0 {
                    self.scroll_x = next_x;
                    self.last_frame.copy_from_slice(frame_rgba);
                    std::mem::swap(&mut self.prev_col_sigs, &mut self.cur_col_sigs);
                    self.prev_col_sigs_valid = true;
                    return ScrollStepOutcome::Unchanged;
                }
                let need_cols = u32::try_from(delta_new).unwrap_or(u32::MAX);
                let prepend_cols = need_cols.min(avail);
                if prepend_cols == 0 {
                    return ScrollStepOutcome::LimitReached {
                        total_h: self.total_width_px(),
                    };
                }
                let start_col = content_left + need_cols - prepend_cols;
                let strip = extract_cols(frame_rgba, row_bytes, frame_h, start_col, prepend_cols);
                self.left_slabs.push((prepend_cols, strip));
                self.left_added_cols += prepend_cols;
                self.min_x -= i64::from(prepend_cols);
                self.scroll_x = self.min_x;
                ScrollStepOutcome::Appended {
                    delta_y: prepend_cols,
                    total_h: self.total_width_px(),
                }
            }
            _ => return ScrollStepOutcome::Unchanged,
        };

        self.last_frame.copy_from_slice(frame_rgba);
        std::mem::swap(&mut self.prev_col_sigs, &mut self.cur_col_sigs);
        self.prev_col_sigs_valid = true;
        outcome
    }

    #[must_use]
    pub fn finalize(mut self) -> (u32, u32, Vec<u8>) {
        if self.locked_axis == Some(ScrollAxis::Horizontal) {
            let total_w = self.total_width_px();
            let h = self.frame_h;
            let dst_rb = (total_w as usize).saturating_mul(4);
            let mut out = vec![0_u8; dst_rb.saturating_mul(h as usize)];

            let mut segments: Vec<(u32, Vec<u8>)> =
                Vec::with_capacity(self.left_slabs.len() + self.right_slabs.len() + 3);
            if self.sticky_left_cols > 0 && !self.left_sticky_rgba.is_empty() {
                segments.push((
                    self.sticky_left_cols,
                    std::mem::take(&mut self.left_sticky_rgba),
                ));
            }
            for seg in self.left_slabs.into_iter().rev() {
                segments.push(seg);
            }
            let center_w = self
                .width
                .saturating_sub(self.sticky_left_cols)
                .saturating_sub(self.sticky_right_cols);
            segments.push((center_w, std::mem::take(&mut self.center_h_slab)));
            for seg in self.right_slabs {
                segments.push(seg);
            }
            if self.sticky_right_cols > 0 && !self.right_sticky_rgba.is_empty() {
                segments.push((
                    self.sticky_right_cols,
                    std::mem::take(&mut self.right_sticky_rgba),
                ));
            }

            let mut dst_x_off = 0_usize;
            for (seg_w, seg_buf) in segments {
                let seg_rb = (seg_w as usize).saturating_mul(4);
                if seg_rb == 0 {
                    continue;
                }
                for y in 0..(h as usize) {
                    let s0 = y * seg_rb;
                    let d0 = y * dst_rb + dst_x_off;
                    out[d0..d0 + seg_rb].copy_from_slice(&seg_buf[s0..s0 + seg_rb]);
                }
                dst_x_off += seg_rb;
            }
            return (total_w, h, out);
        }

        let has_header = self.sticky_top_rows > 0 && !self.header_rgba.is_empty();
        let has_footer = self.sticky_bottom_rows > 0 && !self.footer_rgba.is_empty();
        let total_h = self.total_height_px();

        if !has_header && self.top_slabs.is_empty() && self.canvas_slabs.len() == 1 && !has_footer {
            let single = self.canvas_slabs.pop().unwrap_or_default();
            return (self.width, total_h, single);
        }

        // 若无头部与上滑条带, 复用首块 slab 避免峰值翻倍; 否则按顶->中->底顺序一次 reserve 拼接
        if !has_header && self.top_slabs.is_empty() {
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
            let mut slabs = self.canvas_slabs.into_iter();
            let mut out = slabs.next().unwrap_or_default();
            out.reserve(extra_bytes);
            for slab in slabs {
                out.extend_from_slice(&slab);
            }
            if has_footer {
                out.extend_from_slice(&self.footer_rgba);
            }
            return (self.width, total_h, out);
        }

        let total_bytes = (self.width as usize)
            .saturating_mul(4)
            .saturating_mul(total_h as usize);
        let mut out = Vec::with_capacity(total_bytes);
        if has_header {
            out.extend_from_slice(&self.header_rgba);
        }
        for slab in self.top_slabs.into_iter().rev() {
            out.extend_from_slice(&slab);
        }
        for slab in self.canvas_slabs {
            out.extend_from_slice(&slab);
        }
        if has_footer {
            out.extend_from_slice(&self.footer_rgba);
        }
        (self.width, total_h, out)
    }
}

fn extract_cols(src: &[u8], row_bytes: usize, height: u32, start_col: u32, cols: u32) -> Vec<u8> {
    let seg_rb = (cols as usize).saturating_mul(4);
    let x_off = (start_col as usize).saturating_mul(4);
    let mut out = vec![0_u8; seg_rb.saturating_mul(height as usize)];
    for y in 0..(height as usize) {
        let s0 = y * row_bytes + x_off;
        let d0 = y * seg_rb;
        out[d0..d0 + seg_rb].copy_from_slice(&src[s0..s0 + seg_rb]);
    }
    out
}

fn effective_compare_width(width: u32) -> u32 {
    // 排除右侧 macOS 浮层滚动条通道 (最宽 40px, 且不超过总宽度的 1/10), 防止滚动条显隐误判页面仍在滚动
    let scrollbar_margin = (width / 10).min(40);
    width.saturating_sub(scrollbar_margin).max(16.min(width))
}

fn effective_compare_height(height: u32) -> u32 {
    let scrollbar_margin = (height / 10).min(40);
    height.saturating_sub(scrollbar_margin).max(16.min(height))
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

fn col_has_variation(frame: &[u8], row_bytes: usize, cmp_h: u32, col: u32) -> bool {
    if cmp_h < 2 {
        return false;
    }
    let step_y = (cmp_h / 32).max(1) as usize;
    let x_off = (col as usize) * 4;
    let first = &frame[x_off..x_off + 4];
    for y in (0..cmp_h as usize).step_by(step_y) {
        let off = y * row_bytes + x_off;
        let diff = frame[off]
            .abs_diff(first[0])
            .max(frame[off + 1].abs_diff(first[1]))
            .max(frame[off + 2].abs_diff(first[2]));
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

fn cols_match_mad(
    a: &[u8],
    b: &[u8],
    row_bytes: usize,
    height: u32,
    col: u32,
    max_mad: u32,
) -> bool {
    let cmp_h = effective_compare_height(height) as usize;
    let step_y = (cmp_h / 64).clamp(1, 8);
    let x_off = (col as usize) * 4;
    let mut sum = 0_u32;
    let mut cnt = 0_u32;
    for y in (0..cmp_h).step_by(step_y) {
        let off = y * row_bytes + x_off;
        sum += u32::from(a[off].abs_diff(b[off]))
            + u32::from(a[off + 1].abs_diff(b[off + 1]))
            + u32::from(a[off + 2].abs_diff(b[off + 2]));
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
    changed_rows <= 1 && (changed_px * 1000) <= (sampled_px * 12)
}

fn detect_sticky_chrome(prev: &[u8], cur: &[u8], width: u32, height: u32) -> (u32, u32) {
    let row_bytes = (width as usize) * 4;
    // 兼顾 2x Retina 窗口 (240px 仅 120pt, 易漏掉浏览器/聊天应用的固定顶栏或底栏)
    let max_top = (height / 3).min(520);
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

    let max_bot = (height / 4).min(420);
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

fn detect_sticky_chrome_horizontal(prev: &[u8], cur: &[u8], width: u32, height: u32) -> (u32, u32) {
    let row_bytes = (width as usize) * 4;
    let cmp_h = effective_compare_height(height);
    let max_left = (width / 3).min(520);
    let mut left = 0_u32;
    let mut left_non_uniform = 0_u32;
    for x in 0..max_left {
        if !cols_match_mad(prev, cur, row_bytes, height, x, 2) {
            break;
        }
        left += 1;
        if col_has_variation(prev, row_bytes, cmp_h, x) {
            left_non_uniform += 1;
        }
    }
    if left < 8 || left_non_uniform < 4 {
        left = 0;
    }

    let max_right = (width / 4).min(420);
    let mut right = 0_u32;
    let mut right_non_uniform = 0_u32;
    for d in 0..max_right {
        let x = width - 1 - d;
        if x <= left + 64 {
            break;
        }
        if !cols_match_mad(prev, cur, row_bytes, height, x, 2) {
            break;
        }
        right += 1;
        if col_has_variation(prev, row_bytes, cmp_h, x) {
            right_non_uniform += 1;
        }
    }
    if right < 8 || right_non_uniform < 4 {
        right = 0;
    }
    (left, right)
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

fn col_signature(frame: &[u8], row_bytes: usize, cmp_h: usize, col: u32) -> u32 {
    let step_y = (cmp_h / 48).clamp(1, 10);
    let x_off = (col as usize) * 4;
    let mut acc = 0_u32;
    for y in (0..cmp_h).step_by(step_y) {
        let off = y * row_bytes + x_off;
        acc = acc.wrapping_add(
            u32::from(frame[off]) * 3 + u32::from(frame[off + 1]) * 6 + u32::from(frame[off + 2]),
        );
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

fn compute_col_signatures(
    frame: &[u8],
    row_bytes: usize,
    height: u32,
    content_left: u32,
    content_right: u32,
    out: &mut Vec<u32>,
) {
    let cmp_h = effective_compare_height(height) as usize;
    let content_w = content_right.saturating_sub(content_left) as usize;
    out.clear();
    out.reserve(content_w.saturating_sub(out.capacity()));
    if height >= 1000 && content_w >= 64 {
        out.par_extend(
            (content_left..content_right)
                .into_par_iter()
                .map(|x| col_signature(frame, row_bytes, cmp_h, x)),
        );
    } else {
        out.extend(
            (content_left..content_right).map(|x| col_signature(frame, row_bytes, cmp_h, x)),
        );
    }
}

fn strip_variance(sigs: &[u32], origin: u32, strip_start: u32, strip_len: u32) -> u32 {
    let rel = (strip_start.saturating_sub(origin)) as usize;
    let end = (rel + strip_len as usize).min(sigs.len());
    if end <= rel + 1 {
        return 0;
    }
    sigs[rel..end].windows(2).map(|w| w[0].abs_diff(w[1])).sum()
}

#[allow(clippy::too_many_arguments)]
fn find_vertical_scroll_offset(
    prev: &[u8],
    cur: &[u8],
    width: u32,
    content_top: u32,
    content_end: u32,
    prev_sigs: &[u32],
    cur_sigs: &[u32],
    upward: bool,
    candidates: &mut Vec<(u64, u32)>,
) -> Option<(u32, u32, u32)> {
    let content_h = content_end.saturating_sub(content_top);
    let row_bytes = (width as usize) * 4;
    let primary = content_h.clamp(24, 56);
    let anchors = [primary, 20];
    let anchor_cnt = if primary > 20 { 2 } else { 1 };

    for &anchor_h in &anchors[..anchor_cnt] {
        if content_h <= anchor_h + 6 {
            continue;
        }
        let default_start = if upward {
            content_top
        } else {
            content_end - anchor_h
        };
        let mut anchor_start = default_start;
        let mut best_var = strip_variance(prev_sigs, content_top, anchor_start, anchor_h);
        if best_var < 200 {
            if upward {
                let max_start = (content_top + (content_h * 3) / 4).min(content_end - anchor_h);
                let mut probe = anchor_start.saturating_add(24);
                while probe <= max_start {
                    let v = strip_variance(prev_sigs, content_top, probe, anchor_h);
                    if v > best_var {
                        best_var = v;
                        anchor_start = probe;
                        if v >= 400 {
                            break;
                        }
                    }
                    probe = probe.saturating_add(24);
                }
            } else {
                let min_start = content_top + content_h / 4;
                let mut probe = anchor_start.saturating_sub(24);
                while probe >= min_start {
                    let v = strip_variance(prev_sigs, content_top, probe, anchor_h);
                    if v > best_var {
                        best_var = v;
                        anchor_start = probe;
                        if v >= 400 {
                            break;
                        }
                    }
                    if probe < 24 {
                        break;
                    }
                    probe -= 24;
                }
            }
        }
        if let Some(hit) = match_anchor_strip(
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
            upward,
            candidates,
        ) {
            return Some(hit);
        }
        if anchor_start != default_start
            && let Some(hit) = match_anchor_strip(
                prev,
                cur,
                width,
                row_bytes,
                content_top,
                content_end,
                default_start,
                anchor_h,
                prev_sigs,
                cur_sigs,
                upward,
                candidates,
            )
        {
            return Some(hit);
        }
    }
    None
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
    upward: bool,
    candidates: &mut Vec<(u64, u32)>,
) -> Option<(u32, u32, u32)> {
    let max_dy = if upward {
        content_end.saturating_sub(anchor_start + anchor_h)
    } else {
        anchor_start.saturating_sub(content_top)
    };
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
        let cur_start = if upward {
            anchor_start + dy
        } else {
            anchor_start - dy
        };
        let cur_rel = (cur_start - content_top) as usize;
        let mut sad = 0_u64;
        for r in (0..anchor_h as usize).step_by(sample_step) {
            sad += u64::from(anchor_sigs[r].abs_diff(cur_sigs[cur_rel + r]));
        }
        candidates.push((sad, dy));
    }
    let k = candidates.len().min(32);
    if k > 0 {
        candidates.select_nth_unstable_by_key(k - 1, |c| (c.0, c.1));
        candidates[..k].sort_by_key(|c| (c.0, c.1));
    }

    let cmp_w = effective_compare_width(width) as usize;
    let cmp_bytes = cmp_w * 4;
    let step_px = (cmp_w / 72).clamp(1, 8);

    let mut best: Option<(u32, u32, u32)> = None; // (mad, ov_mad, dy)
    for &(_, dy) in candidates.iter().take(32) {
        let cur_start = if upward {
            anchor_start + dy
        } else {
            anchor_start - dy
        };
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
        let mut ov_mad = mad;
        let overlap_h = content_end.saturating_sub(content_top + dy);
        if overlap_h >= 24 {
            let checks = 6_u32;
            let mut ov_diff = 0_u64;
            let mut ov_samples = 0_u64;
            for i in 0..checks {
                let rel_y = (i * (overlap_h - 1)) / (checks - 1).max(1);
                let (prev_y, cur_y) = if upward {
                    (content_top + rel_y, content_top + dy + rel_y)
                } else {
                    (content_top + dy + rel_y, content_top + rel_y)
                };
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
            if let Some(avg) = ov_diff.checked_div(ov_samples) {
                ov_mad = avg as u32;
                if ov_mad > 8 {
                    continue;
                }
            }
        }
        if best.is_none_or(|(bm, bov, _)| (mad, ov_mad) < (bm, bov)) {
            best = Some((mad, ov_mad, dy));
            if mad == 0 && ov_mad == 0 {
                break;
            }
        }
    }
    best
}

#[allow(clippy::too_many_arguments)]
fn find_horizontal_scroll_offset(
    prev: &[u8],
    cur: &[u8],
    row_bytes: usize,
    height: u32,
    content_left: u32,
    content_right: u32,
    prev_sigs: &[u32],
    cur_sigs: &[u32],
    leftward: bool,
    candidates: &mut Vec<(u64, u32)>,
) -> Option<(u32, u32, u32)> {
    let content_w = content_right.saturating_sub(content_left);
    let primary = content_w.clamp(24, 56);
    let anchors = [primary, 20];
    let anchor_cnt = if primary > 20 { 2 } else { 1 };

    for &anchor_w in &anchors[..anchor_cnt] {
        if content_w <= anchor_w + 6 {
            continue;
        }
        let default_start = if leftward {
            content_left
        } else {
            content_right - anchor_w
        };
        let mut anchor_start = default_start;
        let mut best_var = strip_variance(prev_sigs, content_left, anchor_start, anchor_w);
        if best_var < 200 {
            if leftward {
                let max_start = (content_left + (content_w * 3) / 4).min(content_right - anchor_w);
                let mut probe = anchor_start.saturating_add(24);
                while probe <= max_start {
                    let v = strip_variance(prev_sigs, content_left, probe, anchor_w);
                    if v > best_var {
                        best_var = v;
                        anchor_start = probe;
                        if v >= 400 {
                            break;
                        }
                    }
                    probe = probe.saturating_add(24);
                }
            } else {
                let min_start = content_left + content_w / 4;
                let mut probe = anchor_start.saturating_sub(24);
                while probe >= min_start {
                    let v = strip_variance(prev_sigs, content_left, probe, anchor_w);
                    if v > best_var {
                        best_var = v;
                        anchor_start = probe;
                        if v >= 400 {
                            break;
                        }
                    }
                    if probe < 24 {
                        break;
                    }
                    probe -= 24;
                }
            }
        }
        if let Some(hit) = match_col_anchor_strip(
            prev,
            cur,
            row_bytes,
            height,
            content_left,
            content_right,
            anchor_start,
            anchor_w,
            prev_sigs,
            cur_sigs,
            leftward,
            candidates,
        ) {
            return Some(hit);
        }
        if anchor_start != default_start
            && let Some(hit) = match_col_anchor_strip(
                prev,
                cur,
                row_bytes,
                height,
                content_left,
                content_right,
                default_start,
                anchor_w,
                prev_sigs,
                cur_sigs,
                leftward,
                candidates,
            )
        {
            return Some(hit);
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn match_col_anchor_strip(
    prev: &[u8],
    cur: &[u8],
    row_bytes: usize,
    height: u32,
    content_left: u32,
    content_right: u32,
    anchor_start: u32,
    anchor_w: u32,
    prev_sigs: &[u32],
    cur_sigs: &[u32],
    leftward: bool,
    candidates: &mut Vec<(u64, u32)>,
) -> Option<(u32, u32, u32)> {
    let max_dx = if leftward {
        content_right.saturating_sub(anchor_start + anchor_w)
    } else {
        anchor_start.saturating_sub(content_left)
    };
    if max_dx < 4 {
        return None;
    }
    let anchor_rel = (anchor_start - content_left) as usize;
    let anchor_sigs = &prev_sigs[anchor_rel..anchor_rel + anchor_w as usize];
    let anchor_var = strip_variance(prev_sigs, content_left, anchor_start, anchor_w);
    let sample_step = if anchor_var == 0 || anchor_w <= 24 {
        1
    } else {
        2
    };

    candidates.clear();
    for dx in 4..=max_dx {
        let cur_start = if leftward {
            anchor_start + dx
        } else {
            anchor_start - dx
        };
        let cur_rel = (cur_start - content_left) as usize;
        let mut sad = 0_u64;
        for c in (0..anchor_w as usize).step_by(sample_step) {
            sad += u64::from(anchor_sigs[c].abs_diff(cur_sigs[cur_rel + c]));
        }
        candidates.push((sad, dx));
    }
    let k = candidates.len().min(32);
    if k > 0 {
        candidates.select_nth_unstable_by_key(k - 1, |c| (c.0, c.1));
        candidates[..k].sort_by_key(|c| (c.0, c.1));
    }

    let cmp_h = effective_compare_height(height) as usize;
    let step_y = (cmp_h / 72).clamp(1, 8);

    let mut best: Option<(u32, u32, u32)> = None;
    for &(_, dx) in candidates.iter().take(32) {
        let cur_start = if leftward {
            anchor_start + dx
        } else {
            anchor_start - dx
        };
        let mut total_diff = 0_u64;
        let mut samples = 0_u64;
        for c in (0..anchor_w).step_by(2) {
            let p_x = ((anchor_start + c) as usize) * 4;
            let c_x = ((cur_start + c) as usize) * 4;
            for y in (0..cmp_h).step_by(step_y) {
                let p_off = y * row_bytes + p_x;
                let c_off = y * row_bytes + c_x;
                total_diff += u64::from(prev[p_off].abs_diff(cur[c_off]))
                    + u64::from(prev[p_off + 1].abs_diff(cur[c_off + 1]))
                    + u64::from(prev[p_off + 2].abs_diff(cur[c_off + 2]));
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
        let mut ov_mad = mad;
        let overlap_w = content_right.saturating_sub(content_left + dx);
        if overlap_w >= 24 {
            let checks = 6_u32;
            let mut ov_diff = 0_u64;
            let mut ov_samples = 0_u64;
            for i in 0..checks {
                let rel_x = (i * (overlap_w - 1)) / (checks - 1).max(1);
                let (prev_x, cur_x) = if leftward {
                    (content_left + rel_x, content_left + dx + rel_x)
                } else {
                    (content_left + dx + rel_x, content_left + rel_x)
                };
                let p_x = (prev_x as usize) * 4;
                let c_x = (cur_x as usize) * 4;
                for y in (0..cmp_h).step_by(step_y) {
                    let p_off = y * row_bytes + p_x;
                    let c_off = y * row_bytes + c_x;
                    ov_diff += u64::from(prev[p_off].abs_diff(cur[c_off]))
                        + u64::from(prev[p_off + 1].abs_diff(cur[c_off + 1]))
                        + u64::from(prev[p_off + 2].abs_diff(cur[c_off + 2]));
                    ov_samples += 3;
                }
            }
            if let Some(avg) = ov_diff.checked_div(ov_samples) {
                ov_mad = avg as u32;
                if ov_mad > 8 {
                    continue;
                }
            }
        }
        if best.is_none_or(|(bm, bov, _)| (mad, ov_mad) < (bm, bov)) {
            best = Some((mad, ov_mad, dx));
            if mad == 0 && ov_mad == 0 {
                break;
            }
        }
    }
    best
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

    fn slice_frame_x(doc: &[u8], doc_w: u32, h: u32, start_x: u32, win_w: u32) -> Vec<u8> {
        extract_cols(doc, (doc_w * 4) as usize, h, start_x, win_w)
    }

    #[test]
    fn stitches_tall_document_across_variable_scroll_steps_bit_exact() {
        let (w, total_h, win_h) = (240_u32, 520_u32, 200_u32);
        let doc = make_synthetic_doc(w, total_h);

        let mut stitcher = ScrollStitcher::new(w, win_h, slice_frame(&doc, w, 0, win_h));
        assert_eq!(
            stitcher.push_frame(win_h, &slice_frame(&doc, w, 0, win_h)),
            ScrollStepOutcome::Unchanged
        );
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
    fn stitches_tall_document_upward_with_sticky_header_and_footer_bit_exact() {
        let (w, body_h, header_h, footer_h, win_h) = (220_u32, 420_u32, 24_u32, 20_u32, 200_u32);
        let body = make_synthetic_doc(w, body_h);
        let make_bar = |bh: u32, c1: u8, c2: u8| -> Vec<u8> {
            let mut bar = vec![0_u8; (w * bh * 4) as usize];
            for y in 0..bh {
                for x in 0..w {
                    let idx = ((y * w + x) * 4) as usize;
                    bar[idx] = if (x / 10 + y / 4) % 2 == 0 { c1 } else { c2 };
                    bar[idx + 1] = 120;
                    bar[idx + 2] = 235;
                    bar[idx + 3] = 255;
                }
            }
            bar
        };
        let header = make_bar(header_h, 24, 220);
        let footer = make_bar(footer_h, 210, 40);
        let view_h = win_h - header_h - footer_h;
        let compose = |sy: u32| -> Vec<u8> {
            let mut f = header.clone();
            f.extend_from_slice(&slice_frame(&body, w, sy, view_h));
            f.extend_from_slice(&footer);
            f
        };

        // 从底部开始向上滚动到顶部
        let mut stitcher = ScrollStitcher::new(w, win_h, compose(body_h - view_h));
        assert!(matches!(
            stitcher.push_frame(win_h, &compose(180)),
            ScrollStepOutcome::Appended { .. }
        ));
        assert!(matches!(
            stitcher.push_frame(win_h, &compose(80)),
            ScrollStepOutcome::Appended { .. }
        ));
        // 回滚 30px 不得重复拼接
        assert_eq!(
            stitcher.push_frame(win_h, &compose(110)),
            ScrollStepOutcome::Unchanged
        );
        assert!(matches!(
            stitcher.push_frame(win_h, &compose(0)),
            ScrollStepOutcome::Appended { .. }
        ));

        let (fw, fh, stitched) = stitcher.finalize();
        assert_eq!(fw, w);
        assert_eq!(fh, header_h + body_h + footer_h);
        let rb = (w * 4) as usize;
        assert_eq!(&stitched[..(header_h as usize) * rb], header.as_slice());
        assert_eq!(
            &stitched[(header_h as usize) * rb..((header_h + body_h) as usize) * rb],
            body.as_slice()
        );
        assert_eq!(
            &stitched[((header_h + body_h) as usize) * rb..],
            footer.as_slice()
        );
    }

    #[test]
    fn stitches_wide_document_right_and_left_with_sticky_sidebar_bit_exact() {
        let (body_w, sidebar_w, h, win_w) = (500_u32, 32_u32, 220_u32, 240_u32);
        let body = make_synthetic_doc(body_w, h);
        let mut sidebar = vec![0_u8; (sidebar_w * h * 4) as usize];
        for y in 0..h {
            for x in 0..sidebar_w {
                let idx = ((y * sidebar_w + x) * 4) as usize;
                sidebar[idx] = if (y / 8 + x / 6) % 2 == 0 { 28 } else { 236 };
                sidebar[idx + 1] = 95;
                sidebar[idx + 2] = 245;
                sidebar[idx + 3] = 255;
            }
        }
        let view_w = win_w - sidebar_w;
        let compose = |sx: u32| -> Vec<u8> {
            let body_slice = slice_frame_x(&body, body_w, h, sx, view_w);
            let mut out = vec![0_u8; (win_w * h * 4) as usize];
            for y in 0..(h as usize) {
                let s_rb = (sidebar_w * 4) as usize;
                let b_rb = (view_w * 4) as usize;
                let d_rb = (win_w * 4) as usize;
                out[y * d_rb..y * d_rb + s_rb].copy_from_slice(&sidebar[y * s_rb..(y + 1) * s_rb]);
                out[y * d_rb + s_rb..(y + 1) * d_rb]
                    .copy_from_slice(&body_slice[y * b_rb..(y + 1) * b_rb]);
            }
            out
        };

        // 1. 向右滚动拼接 (自动识别横向轴与左侧固定边栏)
        let mut st_r = ScrollStitcher::new(win_w, h, compose(0));
        assert!(matches!(
            st_r.push_frame(h, &compose(110)),
            ScrollStepOutcome::Appended { .. }
        ));
        assert_eq!(st_r.axis(), Some(ScrollAxis::Horizontal));
        assert_eq!(
            st_r.push_frame(h, &compose(80)),
            ScrollStepOutcome::Unchanged
        );
        assert!(matches!(
            st_r.push_frame(h, &compose(210)),
            ScrollStepOutcome::Appended { .. }
        ));
        assert!(matches!(
            st_r.push_frame(h, &compose(body_w - view_w)),
            ScrollStepOutcome::Appended { .. }
        ));
        let (fw_r, fh_r, img_r) = st_r.finalize();
        assert_eq!((fw_r, fh_r), (sidebar_w + body_w, h));
        assert_eq!(
            extract_cols(&img_r, (fw_r * 4) as usize, h, 0, sidebar_w),
            sidebar
        );
        assert_eq!(
            extract_cols(&img_r, (fw_r * 4) as usize, h, sidebar_w, body_w),
            body
        );

        // 2. 向左滚动拼接 (从最右端往回滚到 0)
        let mut st_l = ScrollStitcher::new(win_w, h, compose(body_w - view_w));
        assert!(matches!(
            st_l.push_frame(h, &compose(180)),
            ScrollStepOutcome::Appended { .. }
        ));
        assert!(matches!(
            st_l.push_frame(h, &compose(90)),
            ScrollStepOutcome::Appended { .. }
        ));
        assert!(matches!(
            st_l.push_frame(h, &compose(0)),
            ScrollStepOutcome::Appended { .. }
        ));
        let (fw_l, fh_l, img_l) = st_l.finalize();
        assert_eq!((fw_l, fh_l), (sidebar_w + body_w, h));
        assert_eq!(img_l, img_r);
    }

    #[test]
    fn horizontal_byte_budget_caps_max_width_cleanly() {
        let (doc_w, h, win_w) = (520_u32, 200_u32, 200_u32);
        let doc = make_synthetic_doc(doc_w, h);
        let col_bytes = (h as usize) * 4;
        let budget = 380 * col_bytes;
        let mut stitcher = ScrollStitcher::with_max_total_bytes(
            win_w,
            h,
            slice_frame_x(&doc, doc_w, h, 0, win_w),
            budget,
        );
        assert_eq!(stitcher.max_width_px(), 380);
        assert_eq!(
            stitcher.push_frame_directed(
                h,
                &slice_frame_x(&doc, doc_w, h, 100, win_w),
                Some(ScrollDirection::Right),
            ),
            ScrollStepOutcome::Appended {
                delta_y: 100,
                total_h: 300,
            }
        );
        assert_eq!(
            stitcher.push_frame_directed(
                h,
                &slice_frame_x(&doc, doc_w, h, 200, win_w),
                Some(ScrollDirection::Right),
            ),
            ScrollStepOutcome::Appended {
                delta_y: 80,
                total_h: 380,
            }
        );
        assert_eq!(
            stitcher.push_frame_directed(
                h,
                &slice_frame_x(&doc, doc_w, h, 300, win_w),
                Some(ScrollDirection::Right),
            ),
            ScrollStepOutcome::LimitReached { total_h: 380 }
        );
        assert_eq!(stitcher.total_width_px(), 380);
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
        for y in 40..180 {
            for x in (w - 18)..w {
                let idx = ((y * w + x) * 4) as usize;
                mutated[idx] = 180;
                mutated[idx + 1] = 180;
                mutated[idx + 2] = 180;
            }
        }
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
        for y in 220..300 {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                doc[idx] = 250;
                doc[idx + 1] = 250;
                doc[idx + 2] = 250;
            }
        }
        let mut stitcher = ScrollStitcher::new(w, win_h, slice_frame(&doc, w, 0, win_h));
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

    #[test]
    fn unmatched_jump_reports_unmatched_and_recovers_after_reverse_nudge() {
        let (w, total_h, win_h) = (240_u32, 920_u32, 240_u32);
        let doc = make_synthetic_doc(w, total_h);
        let mut stitcher = ScrollStitcher::new(w, win_h, slice_frame(&doc, w, 0, win_h));
        assert_eq!(
            stitcher.push_frame_directed(
                win_h,
                &slice_frame(&doc, w, 100, win_h),
                Some(ScrollDirection::Down)
            ),
            ScrollStepOutcome::Appended {
                delta_y: 100,
                total_h: 340,
            }
        );
        // 跳跃过远导致无重叠: 必须报告 Unmatched 且不得污染 last_frame
        assert_eq!(
            stitcher.push_frame_directed(
                win_h,
                &slice_frame(&doc, w, 460, win_h),
                Some(ScrollDirection::Down)
            ),
            ScrollStepOutcome::Unmatched
        );
        // 反向小步回拉重新落入重叠区 (hint=None 沿已锁轴双向匹配) 后须无损接回
        assert_eq!(
            stitcher.push_frame_directed(win_h, &slice_frame(&doc, w, 260, win_h), None),
            ScrollStepOutcome::Appended {
                delta_y: 160,
                total_h: 500,
            }
        );
        assert_eq!(
            stitcher.push_frame_directed(
                win_h,
                &slice_frame(&doc, w, 390, win_h),
                Some(ScrollDirection::Down)
            ),
            ScrollStepOutcome::Appended {
                delta_y: 130,
                total_h: 630,
            }
        );
        let (fw, fh, stitched) = stitcher.finalize();
        assert_eq!((fw, fh), (w, 630));
        assert_eq!(stitched, slice_frame(&doc, w, 0, 630));
    }

    #[test]
    fn tall_retina_sticky_header_and_footer_above_old_cap_stitch_bit_exact() {
        let (w, header_h, footer_h, body_h, win_h) = (260_u32, 280_u32, 220_u32, 900_u32, 1100_u32);
        let body = make_synthetic_doc(w, body_h);
        let make_bar = |bh: u32, c1: u8, c2: u8| -> Vec<u8> {
            let mut bar = vec![0_u8; (w * bh * 4) as usize];
            for y in 0..bh {
                for x in 0..w {
                    let idx = ((y * w + x) * 4) as usize;
                    bar[idx] = if (x / 12 + y / 6) % 2 == 0 { c1 } else { c2 };
                    bar[idx + 1] = 100;
                    bar[idx + 2] = 220;
                    bar[idx + 3] = 255;
                }
            }
            bar
        };
        let header = make_bar(header_h, 24, 210);
        let footer = make_bar(footer_h, 200, 36);
        let view_h = win_h - header_h - footer_h; // 600px
        let compose = |sy: u32| -> Vec<u8> {
            let mut f = header.clone();
            f.extend_from_slice(&slice_frame(&body, w, sy, view_h));
            f.extend_from_slice(&footer);
            f
        };

        let mut stitcher = ScrollStitcher::new(w, win_h, compose(0));
        assert_eq!(
            stitcher.push_frame_directed(win_h, &compose(180), Some(ScrollDirection::Down)),
            ScrollStepOutcome::Appended {
                delta_y: 180,
                total_h: 1280,
            }
        );
        assert_eq!(
            stitcher.push_frame_directed(
                win_h,
                &compose(body_h - view_h),
                Some(ScrollDirection::Down)
            ),
            ScrollStepOutcome::Appended {
                delta_y: 120,
                total_h: 1400,
            }
        );
        let (fw, fh, stitched) = stitcher.finalize();
        assert_eq!((fw, fh), (w, header_h + body_h + footer_h));
        let rb = (w * 4) as usize;
        assert_eq!(&stitched[..(header_h as usize) * rb], header.as_slice());
        assert_eq!(
            &stitched[(header_h as usize) * rb..((header_h + body_h) as usize) * rb],
            body.as_slice()
        );
        assert_eq!(
            &stitched[((header_h + body_h) as usize) * rb..],
            footer.as_slice()
        );
    }

    #[test]
    fn scroll_offset_px_tracks_signed_vertical_and_horizontal_displacement() {
        let (w, total_h, win_h) = (220_u32, 600_u32, 220_u32);
        let doc = make_synthetic_doc(w, total_h);
        let mut st_v = ScrollStitcher::new(w, win_h, slice_frame(&doc, w, 120, win_h));
        assert_eq!(st_v.scroll_offset_px(ScrollAxis::Vertical), 0);
        let _ = st_v.push_frame_directed(
            win_h,
            &slice_frame(&doc, w, 240, win_h),
            Some(ScrollDirection::Down),
        );
        assert_eq!(st_v.scroll_offset_px(ScrollAxis::Vertical), 120);
        let _ = st_v.push_frame_directed(
            win_h,
            &slice_frame(&doc, w, 40, win_h),
            Some(ScrollDirection::Up),
        );
        assert_eq!(st_v.scroll_offset_px(ScrollAxis::Vertical), -80);

        let (doc_w, h, win_w) = (500_u32, 200_u32, 220_u32);
        let hdoc = make_synthetic_doc(doc_w, h);
        let mut st_h = ScrollStitcher::new(win_w, h, slice_frame_x(&hdoc, doc_w, h, 80, win_w));
        let _ = st_h.push_frame_directed(
            h,
            &slice_frame_x(&hdoc, doc_w, h, 190, win_w),
            Some(ScrollDirection::Right),
        );
        assert_eq!(st_h.scroll_offset_px(ScrollAxis::Horizontal), 110);
    }
}
