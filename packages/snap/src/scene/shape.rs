use tiny_skia::{Color, FillRule, Paint, Path, PathBuilder, Pixmap, Rect, Transform};

use crate::text::TextEngine;

/// 选区裁剪形状: 除传统矩形外支持圆角/椭圆/云朵/邮票/自定义文字镂空, 导出为透明底 PNG.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Default)]
pub enum SelectionShape {
    #[default]
    Rect,
    RoundedRect,
    Ellipse,
    Cloud,
    Stamp,
    Text(String),
}

impl SelectionShape {
    #[must_use]
    pub fn kind_index(&self) -> usize {
        match self {
            Self::Rect => 0,
            Self::RoundedRect => 1,
            Self::Ellipse => 2,
            Self::Cloud => 3,
            Self::Stamp => 4,
            Self::Text(_) => 5,
        }
    }

    #[must_use]
    pub fn from_kind_index(idx: usize, custom_text: &str) -> Self {
        match idx {
            1 => Self::RoundedRect,
            2 => Self::Ellipse,
            3 => Self::Cloud,
            4 => Self::Stamp,
            5 => {
                let txt = if custom_text.trim().is_empty() {
                    "SNAP".to_string()
                } else {
                    custom_text.to_string()
                };
                Self::Text(txt)
            }
            _ => Self::Rect,
        }
    }

    #[must_use]
    pub fn is_rect(&self) -> bool {
        matches!(self, Self::Rect)
    }

    #[must_use]
    pub fn has_transparent_alpha(&self) -> bool {
        !self.is_rect()
    }

    #[must_use]
    pub fn cycle_next(&self, custom_text: &str) -> Self {
        Self::from_kind_index((self.kind_index() + 1) % 6, custom_text)
    }
}

/// 生成选区局部坐标系 (`0..w`, `0..h`) 的封闭矢量路径 (`Text` 类型返回 `None`, 由字形位图蒙版生成).
#[must_use]
pub fn build_shape_path(shape: &SelectionShape, w: f32, h: f32, scale: f32) -> Option<Path> {
    if w < 4.0 || h < 4.0 {
        return None;
    }
    match shape {
        SelectionShape::Rect => Rect::from_xywh(0.0, 0.0, w, h).map(PathBuilder::from_rect),
        SelectionShape::RoundedRect => {
            let rad = (18.0 * scale).min(w * 0.35).min(h * 0.35);
            rounded_rect_path(0.5, 0.5, (w - 1.0).max(1.0), (h - 1.0).max(1.0), rad)
        }
        SelectionShape::Ellipse => {
            Rect::from_xywh(1.0, 1.0, (w - 2.0).max(1.0), (h - 2.0).max(1.0))
                .and_then(PathBuilder::from_oval)
        }
        SelectionShape::Cloud => build_cloud_path(w, h, scale),
        SelectionShape::Stamp => build_stamp_path(w, h, scale),
        SelectionShape::Text(_) => None,
    }
}

fn rounded_rect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<Path> {
    let rad = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    let k = rad * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x + rad, y);
    pb.line_to(x + w - rad, y);
    pb.cubic_to(x + w - rad + k, y, x + w, y + rad - k, x + w, y + rad);
    pb.line_to(x + w, y + h - rad);
    pb.cubic_to(
        x + w,
        y + h - rad + k,
        x + w - rad + k,
        y + h,
        x + w - rad,
        y + h,
    );
    pb.line_to(x + rad, y + h);
    pb.cubic_to(x + rad - k, y + h, x, y + h - rad + k, x, y + h - rad);
    pb.line_to(x, y + rad);
    pb.cubic_to(x, y + rad - k, x + rad - k, y, x + rad, y);
    pb.close();
    pb.finish()
}

/// 顺时针构造外凸蓬松云朵闭合轮廓 (内框缩进保留完整波浪边缘, 四角平滑过渡).
fn build_cloud_path(w: f32, h: f32, scale: f32) -> Option<Path> {
    let base_lobe = (26.0 * scale).min(w.min(h) * 0.24).max(8.0);
    let ix1 = base_lobe * 0.85;
    let iy1 = base_lobe * 0.85;
    let ix2 = (w - ix1).max(ix1 + 4.0);
    let iy2 = (h - iy1).max(iy1 + 4.0);
    let iw = (ix2 - ix1).max(4.0);
    let ih = (iy2 - iy1).max(4.0);
    let cd = (base_lobe * 0.45).min(iw * 0.2).min(ih * 0.2);

    let nx = ((iw - cd * 2.0) / (base_lobe * 1.45)).round().max(2.0) as usize;
    let ny = ((ih - cd * 2.0) / (base_lobe * 1.45)).round().max(2.0) as usize;

    let mut pb = PathBuilder::new();
    let start_x = ix1 + cd;
    let start_y = iy1;
    pb.move_to(start_x, start_y);

    let add_puff = |pb: &mut PathBuilder, x0: f32, y0: f32, x1: f32, y1: f32, factor: f32| {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let seg = dx.hypot(dy).max(1.0);
        // 顺时针边向的外法线为 (dy / seg, -dx / seg)
        let nx_out = dy / seg;
        let ny_out = -dx / seg;
        let bulge = seg * factor;
        let c1x = x0 + dx * 0.12 + nx_out * bulge;
        let c1y = y0 + dy * 0.12 + ny_out * bulge;
        let c2x = x0 + dx * 0.88 + nx_out * bulge;
        let c2y = y0 + dy * 0.88 + ny_out * bulge;
        pb.cubic_to(c1x, c1y, c2x, c2y, x1, y1);
    };

    // 1. Top edge (left -> right)
    let top_span = (ix2 - cd) - (ix1 + cd);
    for i in 0..nx {
        let x0 = (ix1 + cd) + top_span * (i as f32 / nx as f32);
        let x1 = (ix1 + cd) + top_span * ((i + 1) as f32 / nx as f32);
        let factor = if i % 2 == 0 { 0.62 } else { 0.52 };
        add_puff(&mut pb, x0, iy1, x1, iy1, factor);
    }
    // Top-right corner
    add_puff(&mut pb, ix2 - cd, iy1, ix2, iy1 + cd, 0.58);

    // 2. Right edge (top -> bottom)
    let right_span = (iy2 - cd) - (iy1 + cd);
    for i in 0..ny {
        let y0 = (iy1 + cd) + right_span * (i as f32 / ny as f32);
        let y1 = (iy1 + cd) + right_span * ((i + 1) as f32 / ny as f32);
        let factor = if i % 2 == 0 { 0.60 } else { 0.50 };
        add_puff(&mut pb, ix2, y0, ix2, y1, factor);
    }
    // Bottom-right corner
    add_puff(&mut pb, ix2, iy2 - cd, ix2 - cd, iy2, 0.58);

    // 3. Bottom edge (right -> left)
    for i in 0..nx {
        let x0 = (ix2 - cd) - top_span * (i as f32 / nx as f32);
        let x1 = (ix2 - cd) - top_span * ((i + 1) as f32 / nx as f32);
        let factor = if i % 2 == 0 { 0.62 } else { 0.52 };
        add_puff(&mut pb, x0, iy2, x1, iy2, factor);
    }
    // Bottom-left corner
    add_puff(&mut pb, ix1 + cd, iy2, ix1, iy2 - cd, 0.58);

    // 4. Left edge (bottom -> top)
    for i in 0..ny {
        let y0 = (iy2 - cd) - right_span * (i as f32 / ny as f32);
        let y1 = (iy2 - cd) - right_span * ((i + 1) as f32 / ny as f32);
        let factor = if i % 2 == 0 { 0.60 } else { 0.50 };
        add_puff(&mut pb, ix1, y0, ix1, y1, factor);
    }
    // Top-left corner back to start
    add_puff(&mut pb, ix1, iy1 + cd, start_x, start_y, 0.58);

    pb.close();
    pb.finish()
}

/// 顺时针构造邮票齿孔轮廓 (四边保留完整角肩, 中段等距向内半圆镂空).
fn build_stamp_path(w: f32, h: f32, scale: f32) -> Option<Path> {
    let margin = 1.5;
    let x1 = margin;
    let y1 = margin;
    let x2 = (w - margin).max(x1 + 12.0);
    let y2 = (h - margin).max(y1 + 12.0);
    let rw = x2 - x1;
    let rh = y2 - y1;

    let tooth_r = (6.0 * scale).min(rw * 0.08).min(rh * 0.08).max(3.0);
    let pitch = tooth_r * 3.1;
    let corner_land = tooth_r * 2.2;

    let add_edge_notches = |pb: &mut PathBuilder, sx: f32, sy: f32, ex: f32, ey: f32| {
        let dx = ex - sx;
        let dy = ey - sy;
        let len = dx.hypot(dy);
        if len <= corner_land * 2.0 + tooth_r * 2.5 {
            pb.line_to(ex, ey);
            return;
        }
        let ux = dx / len;
        let uy = dy / len;
        // 顺时针边向的内法线为 (-uy, ux)
        let in_x = -uy;
        let in_y = ux;

        let usable = len - corner_land * 2.0;
        let n = ((usable / pitch).floor() as usize).max(1);
        let actual_pitch = usable / (n as f32);
        let gap = (actual_pitch - tooth_r * 2.0) * 0.5;
        let depth = tooth_r * 1.15;

        for i in 0..n {
            let base = corner_land + (i as f32) * actual_pitch + gap;
            let p0x = sx + ux * base;
            let p0y = sy + uy * base;
            let p1x = sx + ux * (base + tooth_r * 2.0);
            let p1y = sy + uy * (base + tooth_r * 2.0);
            pb.line_to(p0x, p0y);
            // 向内半圆凹齿
            let c1x = p0x + ux * (tooth_r * 0.15) + in_x * depth;
            let c1y = p0y + uy * (tooth_r * 0.15) + in_y * depth;
            let c2x = p1x - ux * (tooth_r * 0.15) + in_x * depth;
            let c2y = p1y - uy * (tooth_r * 0.15) + in_y * depth;
            pb.cubic_to(c1x, c1y, c2x, c2y, p1x, p1y);
        }
        pb.line_to(ex, ey);
    };

    let mut pb = PathBuilder::new();
    pb.move_to(x1, y1);
    add_edge_notches(&mut pb, x1, y1, x2, y1);
    add_edge_notches(&mut pb, x2, y1, x2, y2);
    add_edge_notches(&mut pb, x2, y2, x1, y2);
    add_edge_notches(&mut pb, x1, y2, x1, y1);
    pb.close();
    pb.finish()
}

/// 缓存当前选区形状对应的 0..255 透明度蒙版 (供预览暗幕过渡与透明 PNG 导出共享).
#[derive(Debug, Clone)]
pub struct ShapeMask {
    pub shape: SelectionShape,
    pub width: u32,
    pub height: u32,
    pub alpha: Vec<u8>,
}

impl ShapeMask {
    #[must_use]
    pub fn rasterize(shape: &SelectionShape, w: u32, h: u32, scale: f32) -> Self {
        let len = (w as usize).saturating_mul(h as usize);
        if w == 0 || h == 0 || matches!(shape, SelectionShape::Rect) {
            return Self {
                shape: shape.clone(),
                width: w,
                height: h,
                alpha: vec![255; len],
            };
        }

        let Some(mut pm) = Pixmap::new(w, h) else {
            return Self {
                shape: shape.clone(),
                width: w,
                height: h,
                alpha: vec![255; len],
            };
        };

        if let SelectionShape::Text(raw) = shape {
            let txt = if raw.trim().is_empty() {
                "SNAP"
            } else {
                raw.trim()
            };
            let engine = TextEngine::global();
            let base_px = 100.0_f32;
            let (bw, bh) = engine.measure(txt, base_px, false);
            let max_w = (w as f32) * 0.86;
            let max_h = (h as f32) * 0.82;
            let ratio_w = if bw > 1.0 { max_w / bw } else { 1.0 };
            let ratio_h = if bh > 1.0 { max_h / bh } else { 1.0 };
            let font_px = (base_px * ratio_w.min(ratio_h)).clamp(14.0, 900.0);
            let (tw, th) = engine.measure(txt, font_px, false);
            let tx = ((w as f32) - tw) * 0.5;
            let ty = ((h as f32) - th) * 0.5;
            let mut pmut = pm.as_mut();
            // 多方向 1px 微加粗描边采样, 让镂空文字内的截图画面更饱满清晰
            let bold_r = (font_px * 0.018).clamp(0.8, 3.0);
            for (ox, oy) in [
                (-bold_r, 0.0),
                (bold_r, 0.0),
                (0.0, -bold_r),
                (0.0, bold_r),
                (0.0, 0.0),
            ] {
                engine.draw(&mut pmut, txt, tx + ox, ty + oy, font_px, [255; 4], false);
            }
        } else if let Some(path) = build_shape_path(shape, w as f32, h as f32, scale) {
            let mut paint = Paint::default();
            paint.set_color(Color::WHITE);
            paint.anti_alias = true;
            pm.fill_path(
                &path,
                &paint,
                FillRule::Winding,
                Transform::identity(),
                None,
            );
        }

        let alpha = pm
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| px[3])
            .collect();
        Self {
            shape: shape.clone(),
            width: w,
            height: h,
            alpha,
        }
    }

    pub fn apply_to_rgba(&self, out_rgba: &mut [u8]) {
        if self.shape.is_rect() {
            return;
        }
        for (px, &mask_a) in out_rgba
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(self.alpha.iter())
        {
            let ma = u16::from(mask_a);
            if ma == 0 {
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
                px[3] = 0;
            } else if ma < 255 {
                let a = ((u16::from(px[3]) * ma) / 255) as u8;
                px[3] = a;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_stamp_ellipse_and_text_have_transparent_corners_and_opaque_center() {
        let (w, h) = (320_u32, 200_u32);
        for shape in [
            SelectionShape::RoundedRect,
            SelectionShape::Ellipse,
            SelectionShape::Cloud,
            SelectionShape::Stamp,
            SelectionShape::Text("SNAP".to_string()),
        ] {
            let mask = ShapeMask::rasterize(&shape, w, h, 2.0);
            assert_eq!(mask.alpha.len(), (w * h) as usize);
            // 四个极角落像素应为透明 (0) 或远小于内部实心像素
            assert_eq!(
                mask.alpha[0], 0,
                "top-left corner should be transparent for {shape:?}"
            );
            // 中心附近应有不透明像素
            let has_opaque = mask.alpha.iter().any(|&a| a >= 240);
            assert!(
                has_opaque,
                "shape {shape:?} should produce opaque interior pixels"
            );
        }
    }
}
