use crate::coords::{PhysicalPx, PhysicalRect};
use crate::i18n::Locale;
use crate::plugin::{ToolGroup, ToolMeta};

#[must_use]
pub const fn meta() -> ToolMeta {
    ToolMeta {
        id: crate::config::BUILTIN_ASPECT,
        shortcut: '-',
        group: ToolGroup::Draw,
    }
}

/// 浮动选区尺寸与纵横比约束预设 (`builtin.aspect`, 对齐参考菜单序列).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AspectRatioPreset {
    #[default]
    Freeform,
    Square1x1,
    FiveFour5x4,
    FourThree4x3,
    SevenFive7x5,
    ThreeTwo3x2,
    SixteenTen16x10,
    SixteenNine16x9,
    Cinema185,
    Cinema235,
    FourFive4x5,
    ThreeFour3x4,
    TwoThree2x3,
    NineSixteen9x16,
}

impl AspectRatioPreset {
    pub const ALL: [Self; 14] = [
        Self::Freeform,
        Self::Square1x1,
        Self::FiveFour5x4,
        Self::FourThree4x3,
        Self::SevenFive7x5,
        Self::ThreeTwo3x2,
        Self::SixteenTen16x10,
        Self::SixteenNine16x9,
        Self::Cinema185,
        Self::Cinema235,
        Self::FourFive4x5,
        Self::ThreeFour3x4,
        Self::TwoThree2x3,
        Self::NineSixteen9x16,
    ];

    #[must_use]
    pub const fn ratio(self) -> Option<f64> {
        match self {
            Self::Freeform => None,
            Self::Square1x1 => Some(1.0),
            Self::FiveFour5x4 => Some(5.0 / 4.0),
            Self::FourThree4x3 => Some(4.0 / 3.0),
            Self::SevenFive7x5 => Some(7.0 / 5.0),
            Self::ThreeTwo3x2 => Some(3.0 / 2.0),
            Self::SixteenTen16x10 => Some(16.0 / 10.0),
            Self::SixteenNine16x9 => Some(16.0 / 9.0),
            Self::Cinema185 => Some(1.85),
            Self::Cinema235 => Some(2.35),
            Self::FourFive4x5 => Some(4.0 / 5.0),
            Self::ThreeFour3x4 => Some(3.0 / 4.0),
            Self::TwoThree2x3 => Some(2.0 / 3.0),
            Self::NineSixteen9x16 => Some(9.0 / 16.0),
        }
    }

    #[must_use]
    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Freeform => "Freeform",
            Self::Square1x1 => "1 : 1",
            Self::FiveFour5x4 => "5 : 4",
            Self::FourThree4x3 => "4 : 3",
            Self::SevenFive7x5 => "7 : 5",
            Self::ThreeTwo3x2 => "3 : 2",
            Self::SixteenTen16x10 => "16 : 10",
            Self::SixteenNine16x9 => "16 : 9",
            Self::Cinema185 => "1.85 : 1",
            Self::Cinema235 => "2.35 : 1",
            Self::FourFive4x5 => "4 : 5",
            Self::ThreeFour3x4 => "3 : 4",
            Self::TwoThree2x3 => "2 : 3",
            Self::NineSixteen9x16 => "9 : 16",
        }
    }

    #[must_use]
    pub const fn localized_label(self, locale: Locale) -> &'static str {
        match self {
            Self::Freeform => crate::i18n::V6UiStrings::for_locale(locale).aspect_freeform,
            Self::Square1x1 => match locale {
                Locale::ZhCn => "1 : 1 (正方形)",
                Locale::ZhHk | Locale::ZhMo => "1 : 1 (正方形)",
                Locale::Ja => "1 : 1 (正方形)",
                Locale::Ko | Locale::KoKp => "1 : 1 (정사각형)",
                _ => "1 : 1 (Square)",
            },
            Self::FiveFour5x4 => "5 : 4 (10 : 8)",
            Self::ThreeTwo3x2 => "3 : 2 (6 : 4)",
            _ => self.short_label(),
        }
    }

    #[must_use]
    pub const fn separator_after(self) -> bool {
        matches!(self, Self::Freeform | Self::Cinema235)
    }
}

/// 将既有选区按选定纵横比居中重塑, 尽量保持原本宽高特征并在屏幕边界内完整容纳.
#[must_use]
pub fn apply_aspect_to_rect(
    sel: PhysicalRect,
    preset: AspectRatioPreset,
    mon_w: u32,
    mon_h: u32,
) -> PhysicalRect {
    let Some(r) = preset.ratio() else {
        return sel.clamp_to_bounds(mon_w, mon_h);
    };
    let mw = f64::from(mon_w.max(16));
    let mh = f64::from(mon_h.max(16));
    let cur_w = f64::from(sel.w.max(16));
    let cur_h = f64::from(sel.h.max(16));

    // 基于原选区面积做几何平均约束, 防止横竖比切换后面积骤缩或爆屏
    let area = (cur_w * cur_h).max(64.0);
    let mut new_w = (area * r).sqrt();
    let mut new_h = new_w / r;
    if new_w > mw {
        new_w = mw;
        new_h = new_w / r;
    }
    if new_h > mh {
        new_h = mh;
        new_w = new_h * r;
    }
    let min_side = 12.0;
    if new_w < min_side || new_h < min_side {
        if r >= 1.0 {
            new_h = min_side;
            new_w = (new_h * r).min(mw);
        } else {
            new_w = min_side;
            new_h = (new_w / r).min(mh);
        }
    }

    let rw = (new_w.round() as u32).clamp(8, mon_w.max(8));
    let rh = (new_h.round() as u32).clamp(8, mon_h.max(8));
    let cx = f64::from(sel.x) + cur_w * 0.5;
    let cy = f64::from(sel.y) + cur_h * 0.5;
    let max_x = i32::try_from(mon_w.saturating_sub(rw)).unwrap_or(0);
    let max_y = i32::try_from(mon_h.saturating_sub(rh)).unwrap_or(0);
    let nx = ((cx - f64::from(rw) * 0.5).round() as i32).clamp(0, max_x.max(0));
    let ny = ((cy - f64::from(rh) * 0.5).round() as i32).clamp(0, max_y.max(0));
    PhysicalRect {
        x: nx,
        y: ny,
        w: rw,
        h: rh,
    }
}

/// 一键互换选区宽高 (围绕中心对称旋转 90° 并贴合屏幕边界).
#[must_use]
pub fn swap_dimensions(sel: PhysicalRect, mon_w: u32, mon_h: u32) -> PhysicalRect {
    let cur_w = i32::try_from(sel.w).unwrap_or(16);
    let cur_h = i32::try_from(sel.h).unwrap_or(16);
    let nw = u32::try_from(cur_h).unwrap_or(16).clamp(8, mon_w.max(8));
    let nh = u32::try_from(cur_w).unwrap_or(16).clamp(8, mon_h.max(8));
    let cx = sel.x + cur_w / 2;
    let cy = sel.y + cur_h / 2;
    let max_x = i32::try_from(mon_w.saturating_sub(nw)).unwrap_or(0);
    let max_y = i32::try_from(mon_h.saturating_sub(nh)).unwrap_or(0);
    PhysicalRect {
        x: (cx - i32::try_from(nw).unwrap_or(8) / 2).clamp(0, max_x.max(0)),
        y: (cy - i32::try_from(nh).unwrap_or(8) / 2).clamp(0, max_y.max(0)),
        w: nw,
        h: nh,
    }
}

/// 应用手输入的宽度或高度像素值 (在锁定比例模式下同步推算另一维度).
#[must_use]
pub fn set_explicit_dimensions(
    sel: PhysicalRect,
    target_w: Option<u32>,
    target_h: Option<u32>,
    preset: AspectRatioPreset,
    mon_w: u32,
    mon_h: u32,
) -> PhysicalRect {
    let mw = mon_w.max(8);
    let mh = mon_h.max(8);
    let (mut w, mut h) = match (target_w, target_h, preset.ratio()) {
        (Some(tw), Some(th), _) => (tw.clamp(8, mw), th.clamp(8, mh)),
        (Some(tw), None, Some(r)) => {
            let cw = tw.clamp(8, mw);
            let ch = (f64::from(cw) / r).round().clamp(8.0, f64::from(mh)) as u32;
            (cw, ch)
        }
        (None, Some(th), Some(r)) => {
            let ch = th.clamp(8, mh);
            let cw = (f64::from(ch) * r).round().clamp(8.0, f64::from(mw)) as u32;
            (cw, ch)
        }
        (Some(tw), None, None) => (tw.clamp(8, mw), sel.h.clamp(8, mh)),
        (None, Some(th), None) => (sel.w.clamp(8, mw), th.clamp(8, mh)),
        (None, None, _) => (sel.w.clamp(8, mw), sel.h.clamp(8, mh)),
    };
    w = w.clamp(8, mw);
    h = h.clamp(8, mh);
    let max_x = i32::try_from(mon_w.saturating_sub(w)).unwrap_or(0);
    let max_y = i32::try_from(mon_h.saturating_sub(h)).unwrap_or(0);
    PhysicalRect {
        x: sel.x.clamp(0, max_x.max(0)),
        y: sel.y.clamp(0, max_y.max(0)),
        w,
        h,
    }
}

/// 在比例锁定状态下由固定锚点 `anchor` 拖拽至 `cursor` 推算受约束矩形.
#[must_use]
pub fn constrained_rect_from_drag(
    anchor: PhysicalPx,
    cursor: PhysicalPx,
    preset: AspectRatioPreset,
    mon_w: u32,
    mon_h: u32,
) -> PhysicalRect {
    let Some(r) = preset.ratio() else {
        return PhysicalRect::from_two_points(anchor, cursor).clamp_to_bounds(mon_w, mon_h);
    };
    let dx = f64::from(cursor.x - anchor.x);
    let dy = f64::from(cursor.y - anchor.y);
    let sx = if dx < 0.0 { -1.0 } else { 1.0 };
    let sy = if dy < 0.0 { -1.0 } else { 1.0 };
    let abs_w = dx.abs().max(8.0);
    let abs_h = dy.abs().max(8.0);
    let (w, h) = if abs_w / r >= abs_h {
        (abs_w, (abs_w / r).max(8.0))
    } else {
        ((abs_h * r).max(8.0), abs_h)
    };
    let end = PhysicalPx {
        x: anchor.x + (sx * w).round() as i32,
        y: anchor.y + (sy * h).round() as i32,
    };
    PhysicalRect::from_two_points(anchor, end).clamp_to_bounds(mon_w, mon_h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aspect_preset_applies_ratio_and_swaps_cleanly() {
        let base = PhysicalRect {
            x: 100,
            y: 100,
            w: 400,
            h: 300,
        };
        let r16_9 = apply_aspect_to_rect(base, AspectRatioPreset::SixteenNine16x9, 1920, 1080);
        let ratio = f64::from(r16_9.w) / f64::from(r16_9.h);
        assert!((ratio - 16.0 / 9.0).abs() < 0.04, "got ratio {ratio}");

        let swapped = swap_dimensions(base, 1920, 1080);
        assert_eq!(swapped.w, 300);
        assert_eq!(swapped.h, 400);

        let typed = set_explicit_dimensions(
            base,
            Some(320),
            None,
            AspectRatioPreset::Square1x1,
            1920,
            1080,
        );
        assert_eq!(typed.w, 320);
        assert_eq!(typed.h, 320);
    }
}
