use crate::coords::PhysicalRect;
use crate::plugin::{ToolGroup, ToolMeta};

#[must_use]
pub const fn meta() -> ToolMeta {
    ToolMeta {
        id: crate::config::BUILTIN_PIXEL_SNAP,
        shortcut: 'F',
        group: ToolGroup::Draw,
    }
}

#[inline]
fn hist_median(hist: &[u32; 256], target_rank: u32) -> i32 {
    let mut cum = 0_u32;
    for (val, &cnt) in hist.iter().enumerate() {
        cum += cnt;
        if cum > target_rank {
            return val as i32;
        }
    }
    0
}

/// 根据选区四边像素采样背景基准色 (支持纯色背景、柔和底色及透明挖空边缘),
/// 采用栈上 256 桶直方图与由外向内包络扫描收紧至前景图标或 UI 组件精确边界, 零堆分配.
/// 若选区内为纯均匀无前景内容或尺寸过小则安全返回 `None`, 不破坏用户原有选区.
#[must_use]
pub fn compute_tight_content_bounds(
    rgba: &[u8],
    img_w: u32,
    img_h: u32,
    sel: PhysicalRect,
) -> Option<PhysicalRect> {
    if img_w == 0 || img_h == 0 || rgba.len() < (img_w as usize) * (img_h as usize) * 4 {
        return None;
    }
    let clamped = sel.clamp_to_bounds(img_w, img_h);
    if clamped.w < 8 || clamped.h < 8 {
        return None;
    }
    let x1 = clamped.x as usize;
    let y1 = clamped.y as usize;
    let x2 = x1 + clamped.w as usize;
    let y2 = y1 + clamped.h as usize;
    let stride = img_w as usize;

    let mut hr = [0_u32; 256];
    let mut hg = [0_u32; 256];
    let mut hb = [0_u32; 256];
    let mut ha = [0_u32; 256];
    let mut total = 0_u32;

    let step_x = ((clamped.w as usize) / 48).max(1);
    let step_y = ((clamped.h as usize) / 48).max(1);
    for x in (x1..x2).step_by(step_x) {
        for y in [y1, y2 - 1] {
            let i = (y * stride + x) * 4;
            hr[rgba[i] as usize] += 1;
            hg[rgba[i + 1] as usize] += 1;
            hb[rgba[i + 2] as usize] += 1;
            ha[rgba[i + 3] as usize] += 1;
            total += 1;
        }
    }
    for y in (y1..y2).step_by(step_y) {
        for x in [x1, x2 - 1] {
            let i = (y * stride + x) * 4;
            hr[rgba[i] as usize] += 1;
            hg[rgba[i + 1] as usize] += 1;
            hb[rgba[i + 2] as usize] += 1;
            ha[rgba[i + 3] as usize] += 1;
            total += 1;
        }
    }
    if total == 0 {
        return None;
    }

    let mid = total / 2;
    let bg = [
        hist_median(&hr, mid),
        hist_median(&hg, mid),
        hist_median(&hb, mid),
        hist_median(&ha, mid),
    ];
    let transparent_bg = bg[3] < 20;

    let is_fg = |x: usize, y: usize| -> bool {
        let i = (y * stride + x) * 4;
        if transparent_bg {
            return rgba[i + 3] >= 24;
        }
        let dr = (i32::from(rgba[i]) - bg[0]).abs();
        let dg = (i32::from(rgba[i + 1]) - bg[1]).abs();
        let db = (i32::from(rgba[i + 2]) - bg[2]).abs();
        let da = (i32::from(rgba[i + 3]) - bg[3]).abs();
        dr + dg + db >= 28 || da >= 24
    };

    let min_y = (y1..y2).find(|&y| (x1..x2).any(|x| is_fg(x, y)))?;
    let max_y = (min_y..y2)
        .rev()
        .find(|&y| (x1..x2).any(|x| is_fg(x, y)))
        .unwrap_or(min_y);

    let mut min_x = x2;
    let mut max_x = x1;
    for y in min_y..=max_y {
        if let Some(lx) = (x1..min_x).find(|&x| is_fg(x, y)) {
            min_x = lx;
        }
        for rx in (min_x.max(max_x + 1)..x2).rev() {
            if is_fg(rx, y) {
                max_x = rx;
                break;
            }
        }
        if max_x < min_x && is_fg(min_x, y) {
            max_x = min_x;
        }
    }

    if min_x > max_x || min_y > max_y {
        return None;
    }
    let out_w = (max_x - min_x + 1) as u32;
    let out_h = (max_y - min_y + 1) as u32;
    if out_w < 4 || out_h < 4 {
        return None;
    }
    let tight = PhysicalRect {
        x: i32::try_from(min_x).unwrap_or(clamped.x),
        y: i32::try_from(min_y).unwrap_or(clamped.y),
        w: out_w,
        h: out_h,
    };
    if tight == clamped { None } else { Some(tight) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_snap_tightens_selection_around_icon_and_skips_uniform_empty() {
        let w = 80_u32;
        let h = 80_u32;
        let mut rgba = vec![24_u8; (w * h * 4) as usize];
        for px in rgba.as_chunks_mut::<4>().0 {
            px[0] = 28;
            px[1] = 30;
            px[2] = 36;
            px[3] = 255;
        }
        let full = PhysicalRect {
            x: 4,
            y: 4,
            w: 72,
            h: 72,
        };
        assert_eq!(compute_tight_content_bounds(&rgba, w, h, full), None);

        // 在中央绘制 18x22 图标区域 ([26..44, 22..44])
        for y in 22..44 {
            for x in 26..44 {
                let idx = (y * (w as usize) + x) * 4;
                rgba[idx] = 255;
                rgba[idx + 1] = 120;
                rgba[idx + 2] = 60;
            }
        }
        let tight = compute_tight_content_bounds(&rgba, w, h, full).expect("tightened rect");
        assert_eq!(
            tight,
            PhysicalRect {
                x: 26,
                y: 22,
                w: 18,
                h: 22,
            }
        );
    }

    #[test]
    fn pixel_snap_handles_transparent_background() {
        let w = 48_u32;
        let h = 48_u32;
        let mut rgba = vec![0_u8; (w * h * 4) as usize];
        for y in 12..30 {
            for x in 10..34 {
                let idx = (y * (w as usize) + x) * 4;
                rgba[idx] = 10;
                rgba[idx + 1] = 132;
                rgba[idx + 2] = 255;
                rgba[idx + 3] = 255;
            }
        }
        let tight = compute_tight_content_bounds(&rgba, w, h, PhysicalRect { x: 0, y: 0, w, h })
            .expect("transparent cutout snaps to opaque icon");
        assert_eq!(
            tight,
            PhysicalRect {
                x: 10,
                y: 12,
                w: 24,
                h: 18,
            }
        );
    }
}
