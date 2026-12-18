use crate::compositor::HandleKind;
use crate::coords::CanvasLocalPt;
use crate::plugin::{AnnotateShapeKind, AnnotationOp, DrawPrimitive};
use crate::render::sketch::measure_text_sticker;

/// 画布局部浮点包围盒 (`CanvasLocalPt`), 用于选中框显示、框选多选命中与点击测试.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasBounds {
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
}

impl CanvasBounds {
    #[must_use]
    pub fn from_two_pts(a: CanvasLocalPt, b: CanvasLocalPt) -> Self {
        Self {
            min_x: a.x.min(b.x),
            min_y: a.y.min(b.y),
            max_x: a.x.max(b.x),
            max_y: a.y.max(b.y),
        }
    }

    #[must_use]
    pub fn expand(self, pad: f32) -> Self {
        Self {
            min_x: self.min_x - pad,
            min_y: self.min_y - pad,
            max_x: self.max_x + pad,
            max_y: self.max_y + pad,
        }
    }

    #[must_use]
    pub fn intersects(self, other: Self) -> bool {
        self.min_x <= other.max_x
            && self.max_x >= other.min_x
            && self.min_y <= other.max_y
            && self.max_y >= other.min_y
    }

    #[must_use]
    pub fn width(self) -> f32 {
        (self.max_x - self.min_x).max(0.0)
    }

    #[must_use]
    pub fn height(self) -> f32 {
        (self.max_y - self.min_y).max(0.0)
    }
}

/// 场景图中的单个可选择、可多选变换、可撤回的独立标注图元.
#[derive(Debug, Clone, PartialEq)]
pub struct AnnotationItem {
    pub id: u64,
    pub tool_id: &'static str,
    pub primitive: DrawPrimitive,
}

impl DrawPrimitive {
    #[must_use]
    pub fn bounds(&self) -> CanvasBounds {
        match self {
            Self::Arrow {
                start,
                end,
                stroke_px,
                ..
            } => {
                let pad = (*stroke_px * 1.65).max(10.0);
                CanvasBounds::from_two_pts(*start, *end).expand(pad)
            }
            Self::ShapeAnnotate {
                x,
                y,
                w,
                h,
                stroke_px,
                ..
            } => {
                let pad = (*stroke_px * 0.9 + 4.0).max(6.0);
                CanvasBounds {
                    min_x: *x - pad,
                    min_y: *y - pad,
                    max_x: *x + *w + pad,
                    max_y: *y + *h + pad,
                }
            }
            Self::TextSticker {
                pos, text, font_px, ..
            } => {
                let (tw, th) = measure_text_sticker(text, *font_px);
                CanvasBounds {
                    min_x: pos.x - 4.0,
                    min_y: pos.y - 4.0,
                    max_x: pos.x + tw + 4.0,
                    max_y: pos.y + th + 4.0,
                }
            }
            Self::MarkerStroke {
                points,
                width_px,
                snapped,
                ..
            } => {
                if points.is_empty() {
                    return CanvasBounds {
                        min_x: 0.0,
                        min_y: 0.0,
                        max_x: 0.0,
                        max_y: 0.0,
                    };
                }
                if *snapped && points.len() == 2 {
                    let x1 = points[0].x.min(points[1].x);
                    let x2 = points[0].x.max(points[1].x).max(x1 + 6.0);
                    let mid_y = (points[0].y + points[1].y) * 0.5;
                    let half_h = width_px.clamp(6.0, 240.0) * 0.5;
                    let pad = 2.0;
                    return CanvasBounds {
                        min_x: x1 - pad,
                        min_y: mid_y - half_h - pad,
                        max_x: x2 + pad,
                        max_y: mid_y + half_h + pad,
                    };
                }
                let pad = *width_px * 0.55 + 4.0;
                let (mut x1, mut y1, mut x2, mut y2) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                for p in points {
                    x1 = x1.min(p.x - pad);
                    y1 = y1.min(p.y - pad);
                    x2 = x2.max(p.x + pad);
                    y2 = y2.max(p.y + pad);
                }
                CanvasBounds {
                    min_x: x1,
                    min_y: y1,
                    max_x: x2,
                    max_y: y2,
                }
            }
            Self::StepCounter {
                center, radius_px, ..
            } => {
                let r = *radius_px + 6.0;
                CanvasBounds {
                    min_x: center.x - r,
                    min_y: center.y - r,
                    max_x: center.x + r,
                    max_y: center.y + r,
                }
            }
            Self::CalloutSticker {
                center,
                size_px,
                pointer_angle,
                ..
            } => {
                let half = *size_px * 0.56;
                let mut min_x = center.x - half;
                let mut min_y = center.y - half;
                let mut max_x = center.x + half;
                let mut max_y = center.y + half;
                if let Some(ang) = pointer_angle {
                    let tip_r = *size_px * 0.78;
                    let tx = center.x + ang.cos() * tip_r;
                    let ty = center.y + ang.sin() * tip_r;
                    min_x = min_x.min(tx - 6.0);
                    min_y = min_y.min(ty - 6.0);
                    max_x = max_x.max(tx + 6.0);
                    max_y = max_y.max(ty + 6.0);
                }
                CanvasBounds {
                    min_x,
                    min_y,
                    max_x,
                    max_y,
                }
            }
            Self::EmojiSticker {
                center, size_px, ..
            } => {
                let half = *size_px * 0.54;
                CanvasBounds {
                    min_x: center.x - half,
                    min_y: center.y - half,
                    max_x: center.x + half,
                    max_y: center.y + half,
                }
            }
            Self::PixelateRect { x, y, w, h, .. } | Self::SpotlightHighlight { x, y, w, h, .. } => {
                CanvasBounds {
                    min_x: *x,
                    min_y: *y,
                    max_x: *x + *w,
                    max_y: *y + *h,
                }
            }
            Self::PixelateStroke {
                points, radius_px, ..
            } => {
                if points.is_empty() {
                    return CanvasBounds {
                        min_x: 0.0,
                        min_y: 0.0,
                        max_x: 0.0,
                        max_y: 0.0,
                    };
                }
                let (mut x1, mut y1, mut x2, mut y2) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
                for p in points {
                    x1 = x1.min(p.x - *radius_px);
                    y1 = y1.min(p.y - *radius_px);
                    x2 = x2.max(p.x + *radius_px);
                    y2 = y2.max(p.y + *radius_px);
                }
                CanvasBounds {
                    min_x: x1,
                    min_y: y1,
                    max_x: x2,
                    max_y: y2,
                }
            }
            Self::MagnifierLoupe {
                center,
                radius_px,
                border_px,
                ..
            } => {
                let r = *radius_px + *border_px;
                CanvasBounds {
                    min_x: center.x - r,
                    min_y: center.y - r,
                    max_x: center.x + r,
                    max_y: center.y + r,
                }
            }
        }
    }

    #[must_use]
    pub fn hit_test(&self, pt: CanvasLocalPt, tol: f32) -> bool {
        match self {
            Self::Arrow {
                start,
                end,
                stroke_px,
                ..
            } => {
                let reach = (*stroke_px * 1.4).max(8.0) + tol;
                point_segment_dist(pt, *start, *end) <= reach
            }
            Self::ShapeAnnotate {
                kind,
                filled,
                x,
                y,
                w,
                h,
                stroke_px,
                ..
            } => {
                let reach = (*stroke_px * 0.9).max(8.0) + tol;
                if *w < 24.0 || *h < 24.0 {
                    return pt.x >= *x - reach
                        && pt.x <= *x + *w + reach
                        && pt.y >= *y - reach
                        && pt.y <= *y + *h + reach;
                }
                match kind {
                    AnnotateShapeKind::Rect => {
                        let outer = pt.x >= *x - reach
                            && pt.x <= *x + *w + reach
                            && pt.y >= *y - reach
                            && pt.y <= *y + *h + reach;
                        if *filled {
                            return outer;
                        }
                        let inner = pt.x >= *x + reach
                            && pt.x <= *x + *w - reach
                            && pt.y >= *y + reach
                            && pt.y <= *y + *h - reach;
                        outer && !inner
                    }
                    AnnotateShapeKind::Ellipse => {
                        let cx = *x + *w * 0.5;
                        let cy = *y + *h * 0.5;
                        let rx = (*w * 0.5).max(1.0);
                        let ry = (*h * 0.5).max(1.0);
                        let dx = pt.x - cx;
                        let dy = pt.y - cy;
                        let norm_out =
                            (dx / (rx + reach)).powi(2) + (dy / (ry + reach)).powi(2) <= 1.0;
                        if *filled {
                            return norm_out;
                        }
                        let irx = (rx - reach).max(0.0);
                        let iry = (ry - reach).max(0.0);
                        let norm_in =
                            irx > 1.0 && iry > 1.0 && (dx / irx).powi(2) + (dy / iry).powi(2) < 1.0;
                        norm_out && !norm_in
                    }
                }
            }
            Self::TextSticker {
                pos, text, font_px, ..
            } => {
                let (tw, th) = measure_text_sticker(text, *font_px);
                pt.x >= pos.x - tol
                    && pt.x <= pos.x + tw + tol
                    && pt.y >= pos.y - tol
                    && pt.y <= pos.y + th + tol
            }
            Self::MarkerStroke {
                points,
                width_px,
                snapped,
                ..
            } => {
                if points.is_empty() {
                    return false;
                }
                if *snapped && points.len() == 2 {
                    let x1 = points[0].x.min(points[1].x);
                    let x2 = points[0].x.max(points[1].x).max(x1 + 6.0);
                    let mid_y = (points[0].y + points[1].y) * 0.5;
                    let half_h = width_px.clamp(6.0, 240.0) * 0.5;
                    let pad_x = tol.min(4.0);
                    let pad_y = tol.min(1.0);
                    return pt.x >= x1 - pad_x
                        && pt.x <= x2 + pad_x
                        && (pt.y - mid_y).abs() <= half_h + pad_y;
                }
                let reach = *width_px * 0.5 + tol;
                if points.len() == 1 {
                    return (pt.x - points[0].x).hypot(pt.y - points[0].y) <= reach;
                }
                points
                    .windows(2)
                    .any(|w| point_segment_dist(pt, w[0], w[1]) <= reach)
            }
            Self::StepCounter {
                center, radius_px, ..
            } => (pt.x - center.x).hypot(pt.y - center.y) <= *radius_px + tol,
            Self::CalloutSticker {
                center,
                size_px,
                pointer_angle,
                ..
            } => {
                let r = (*size_px * 0.52) + tol;
                if (pt.x - center.x).hypot(pt.y - center.y) <= r {
                    return true;
                }
                if let Some(ang) = pointer_angle {
                    let tip = CanvasLocalPt {
                        x: center.x + ang.cos() * (*size_px * 0.74),
                        y: center.y + ang.sin() * (*size_px * 0.74),
                    };
                    return point_segment_dist(pt, *center, tip) <= (*size_px * 0.28 + tol);
                }
                false
            }
            Self::EmojiSticker {
                center, size_px, ..
            } => (pt.x - center.x).hypot(pt.y - center.y) <= (*size_px * 0.52) + tol,
            Self::PixelateRect { x, y, w, h, .. } | Self::SpotlightHighlight { x, y, w, h, .. } => {
                pt.x >= *x - tol
                    && pt.x <= *x + *w + tol
                    && pt.y >= *y - tol
                    && pt.y <= *y + *h + tol
            }
            Self::PixelateStroke {
                points, radius_px, ..
            } => {
                let reach = *radius_px + tol;
                points
                    .iter()
                    .any(|p| (pt.x - p.x).hypot(pt.y - p.y) <= reach)
            }
            Self::MagnifierLoupe {
                center,
                radius_px,
                border_px,
                ..
            } => (pt.x - center.x).hypot(pt.y - center.y) <= *radius_px + *border_px + tol,
        }
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        match self {
            Self::Arrow { start, end, .. } => {
                start.x += dx;
                start.y += dy;
                end.x += dx;
                end.y += dy;
            }
            Self::ShapeAnnotate { x, y, .. }
            | Self::PixelateRect { x, y, .. }
            | Self::SpotlightHighlight { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
            Self::TextSticker { pos, .. } => {
                pos.x += dx;
                pos.y += dy;
            }
            Self::CalloutSticker { center, .. } | Self::EmojiSticker { center, .. } => {
                center.x += dx;
                center.y += dy;
            }
            Self::PixelateStroke { points, .. } | Self::MarkerStroke { points, .. } => {
                for p in points {
                    p.x += dx;
                    p.y += dy;
                }
            }
            Self::StepCounter { center, .. } => {
                center.x += dx;
                center.y += dy;
            }
            Self::MagnifierLoupe {
                center,
                sample_center,
                ..
            } => {
                center.x += dx;
                center.y += dy;
                sample_center.x += dx;
                sample_center.y += dy;
            }
        }
    }

    /// 保持放大镜位置 (`center`) 固定不动, 独立平移镜框内部采样的目标坐标 (`sample_center`).
    pub fn pan_loupe_content(&mut self, dx_canvas: f32, dy_canvas: f32, max_w: f32, max_h: f32) {
        if let Self::MagnifierLoupe { sample_center, .. } = self {
            sample_center.x = (sample_center.x + dx_canvas).clamp(0.0, max_w.max(1.0));
            sample_center.y = (sample_center.y + dy_canvas).clamp(0.0, max_h.max(1.0));
        }
    }

    #[must_use]
    pub fn arrow_handles(&self) -> Option<(CanvasLocalPt, CanvasLocalPt)> {
        match self {
            Self::Arrow { start, end, .. } => Some((*start, *end)),
            _ => None,
        }
    }

    #[must_use]
    pub fn sticker_pointer_handle(&self) -> Option<(CanvasLocalPt, CanvasLocalPt, f32)> {
        match self {
            Self::CalloutSticker {
                center,
                size_px,
                pointer_angle: Some(ang),
                ..
            } => {
                let r = (*size_px * 0.5).clamp(14.0, 96.0);
                let tip_len = r * 1.48;
                Some((
                    *center,
                    CanvasLocalPt {
                        x: center.x + ang.cos() * tip_len,
                        y: center.y + ang.sin() * tip_len,
                    },
                    *ang,
                ))
            }
            _ => None,
        }
    }

    /// 返回支持边界/尺寸调整的交互手柄 (`HandleKind`, 画布局部中心点).
    #[must_use]
    pub fn resize_handles(&self) -> Vec<(HandleKind, CanvasLocalPt)> {
        let box_handles = |x: f32, y: f32, w: f32, h: f32| -> Vec<(HandleKind, CanvasLocalPt)> {
            let x2 = x + w;
            let y2 = y + h;
            let xm = x + w * 0.5;
            let ym = y + h * 0.5;
            vec![
                (HandleKind::TopLeft, CanvasLocalPt { x, y }),
                (HandleKind::Top, CanvasLocalPt { x: xm, y }),
                (HandleKind::TopRight, CanvasLocalPt { x: x2, y }),
                (HandleKind::Right, CanvasLocalPt { x: x2, y: ym }),
                (HandleKind::BottomRight, CanvasLocalPt { x: x2, y: y2 }),
                (HandleKind::Bottom, CanvasLocalPt { x: xm, y: y2 }),
                (HandleKind::BottomLeft, CanvasLocalPt { x, y: y2 }),
                (HandleKind::Left, CanvasLocalPt { x, y: ym }),
            ]
        };
        let corner_handles =
            |cx: f32, cy: f32, half_w: f32, half_h: f32| -> Vec<(HandleKind, CanvasLocalPt)> {
                vec![
                    (
                        HandleKind::TopLeft,
                        CanvasLocalPt {
                            x: cx - half_w,
                            y: cy - half_h,
                        },
                    ),
                    (
                        HandleKind::TopRight,
                        CanvasLocalPt {
                            x: cx + half_w,
                            y: cy - half_h,
                        },
                    ),
                    (
                        HandleKind::BottomRight,
                        CanvasLocalPt {
                            x: cx + half_w,
                            y: cy + half_h,
                        },
                    ),
                    (
                        HandleKind::BottomLeft,
                        CanvasLocalPt {
                            x: cx - half_w,
                            y: cy + half_h,
                        },
                    ),
                ]
            };

        match self {
            Self::ShapeAnnotate { x, y, w, h, .. }
            | Self::PixelateRect { x, y, w, h, .. }
            | Self::SpotlightHighlight { x, y, w, h, .. } => box_handles(*x, *y, *w, *h),
            Self::MagnifierLoupe {
                center, radius_px, ..
            } => vec![
                (
                    HandleKind::Top,
                    CanvasLocalPt {
                        x: center.x,
                        y: center.y - *radius_px,
                    },
                ),
                (
                    HandleKind::Right,
                    CanvasLocalPt {
                        x: center.x + *radius_px,
                        y: center.y,
                    },
                ),
                (
                    HandleKind::Bottom,
                    CanvasLocalPt {
                        x: center.x,
                        y: center.y + *radius_px,
                    },
                ),
                (
                    HandleKind::Left,
                    CanvasLocalPt {
                        x: center.x - *radius_px,
                        y: center.y,
                    },
                ),
            ],
            Self::CalloutSticker {
                center, size_px, ..
            }
            | Self::EmojiSticker {
                center, size_px, ..
            } => corner_handles(center.x, center.y, *size_px * 0.5, *size_px * 0.5),
            Self::StepCounter {
                center, radius_px, ..
            } => corner_handles(center.x, center.y, *radius_px, *radius_px),
            Self::TextSticker {
                pos, text, font_px, ..
            } => {
                let (tw, th) = measure_text_sticker(text, *font_px);
                vec![
                    (HandleKind::TopLeft, CanvasLocalPt { x: pos.x, y: pos.y }),
                    (
                        HandleKind::TopRight,
                        CanvasLocalPt {
                            x: pos.x + tw,
                            y: pos.y,
                        },
                    ),
                    (
                        HandleKind::BottomRight,
                        CanvasLocalPt {
                            x: pos.x + tw,
                            y: pos.y + th,
                        },
                    ),
                    (
                        HandleKind::BottomLeft,
                        CanvasLocalPt {
                            x: pos.x,
                            y: pos.y + th,
                        },
                    ),
                ]
            }
            Self::Arrow { .. } | Self::PixelateStroke { .. } | Self::MarkerStroke { .. } => {
                Vec::new()
            }
        }
    }

    /// 按拖动手柄实时调整标注图元尺寸.
    pub fn resize_by_handle(
        &mut self,
        handle: HandleKind,
        target: CanvasLocalPt,
        max_w: f32,
        max_h: f32,
    ) {
        let tx = target.x.clamp(0.0, max_w.max(16.0));
        let ty = target.y.clamp(0.0, max_h.max(16.0));
        match self {
            Self::ShapeAnnotate { x, y, w, h, .. }
            | Self::PixelateRect { x, y, w, h, .. }
            | Self::SpotlightHighlight { x, y, w, h, .. } => {
                let min_sz = 10.0_f32;
                let mut x1 = *x;
                let mut y1 = *y;
                let mut x2 = *x + *w;
                let mut y2 = *y + *h;
                match handle {
                    HandleKind::TopLeft => {
                        x1 = tx.min(x2 - min_sz);
                        y1 = ty.min(y2 - min_sz);
                    }
                    HandleKind::Top => {
                        y1 = ty.min(y2 - min_sz);
                    }
                    HandleKind::TopRight => {
                        x2 = tx.max(x1 + min_sz);
                        y1 = ty.min(y2 - min_sz);
                    }
                    HandleKind::Right => {
                        x2 = tx.max(x1 + min_sz);
                    }
                    HandleKind::BottomRight => {
                        x2 = tx.max(x1 + min_sz);
                        y2 = ty.max(y1 + min_sz);
                    }
                    HandleKind::Bottom => {
                        y2 = ty.max(y1 + min_sz);
                    }
                    HandleKind::BottomLeft => {
                        x1 = tx.min(x2 - min_sz);
                        y2 = ty.max(y1 + min_sz);
                    }
                    HandleKind::Left => {
                        x1 = tx.min(x2 - min_sz);
                    }
                }
                *x = x1;
                *y = y1;
                *w = (x2 - x1).max(min_sz);
                *h = (y2 - y1).max(min_sz);
            }
            Self::MagnifierLoupe {
                center, radius_px, ..
            } => {
                let dist = (tx - center.x).hypot(ty - center.y);
                *radius_px = dist.clamp(20.0, 320.0);
            }
            Self::CalloutSticker {
                center, size_px, ..
            }
            | Self::EmojiSticker {
                center, size_px, ..
            } => {
                let half = (tx - center.x).abs().max((ty - center.y).abs());
                *size_px = (half * 2.0).clamp(22.0, 260.0);
            }
            Self::StepCounter {
                center, radius_px, ..
            } => {
                let r = (tx - center.x).abs().max((ty - center.y).abs());
                *radius_px = r.clamp(10.0, 72.0);
            }
            Self::TextSticker {
                pos, text, font_px, ..
            } => {
                let (orig_w, orig_h) = measure_text_sticker(text, *font_px);
                let orig_w = orig_w.max(20.0);
                let orig_h = orig_h.max(16.0);
                let desired_w = match handle {
                    HandleKind::TopRight | HandleKind::BottomRight | HandleKind::Right => {
                        (tx - pos.x).max(16.0)
                    }
                    HandleKind::TopLeft | HandleKind::BottomLeft | HandleKind::Left => {
                        (pos.x + orig_w - tx).max(16.0)
                    }
                    _ => orig_w,
                };
                let desired_h = match handle {
                    HandleKind::BottomLeft | HandleKind::BottomRight | HandleKind::Bottom => {
                        (ty - pos.y).max(14.0)
                    }
                    HandleKind::TopLeft | HandleKind::TopRight | HandleKind::Top => {
                        (pos.y + orig_h - ty).max(14.0)
                    }
                    _ => orig_h,
                };
                let sx = (desired_w / orig_w).clamp(0.35, 3.0);
                let sy = (desired_h / orig_h).clamp(0.35, 3.0);
                let ratio = if (sx - 1.0).abs() > (sy - 1.0).abs() {
                    sx
                } else {
                    sy
                };
                let next_font = (*font_px * ratio).clamp(12.0, 160.0);
                let (new_w, new_h) = measure_text_sticker(text, next_font);
                if matches!(
                    handle,
                    HandleKind::TopLeft | HandleKind::BottomLeft | HandleKind::Left
                ) {
                    pos.x += orig_w - new_w;
                }
                if matches!(
                    handle,
                    HandleKind::TopLeft | HandleKind::TopRight | HandleKind::Top
                ) {
                    pos.y += orig_h - new_h;
                }
                *font_px = next_font;
            }
            Self::Arrow { .. } | Self::PixelateStroke { .. } | Self::MarkerStroke { .. } => {}
        }
    }
}

fn point_segment_dist(p: CanvasLocalPt, a: CanvasLocalPt, b: CanvasLocalPt) -> f32 {
    let abx = b.x - a.x;
    let aby = b.y - a.y;
    let len_sq = abx * abx + aby * aby;
    if len_sq <= 1e-4 {
        return (p.x - a.x).hypot(p.y - a.y);
    }
    let t = (((p.x - a.x) * abx + (p.y - a.y) * aby) / len_sq).clamp(0.0, 1.0);
    let cx = a.x + t * abx;
    let cy = a.y + t * aby;
    (p.x - cx).hypot(p.y - cy)
}

#[derive(Debug, Clone)]
enum SceneCommand {
    Add(Vec<AnnotationItem>),
    Delete(Vec<(usize, AnnotationItem)>),
    Replace(Vec<(u64, DrawPrimitive, DrawPrimitive)>),
}

/// 命令模式场景历史管理器: 统一承载新增、选中移动/改色/拉端点、批量删除及完整 `Undo / Redo`.
#[derive(Debug, Clone)]
pub struct SceneHistory {
    items: Vec<AnnotationItem>,
    undo_stack: Vec<SceneCommand>,
    redo_stack: Vec<SceneCommand>,
    next_id: u64,
}

impl Default for SceneHistory {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            next_id: 1,
        }
    }
}

impl SceneHistory {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push_op(&mut self, op: AnnotationOp) -> Vec<u64> {
        if op.primitives.is_empty() {
            return Vec::new();
        }
        let mut added = Vec::with_capacity(op.primitives.len());
        let mut ids = Vec::with_capacity(op.primitives.len());
        for prim in op.primitives {
            let id = self.next_id;
            self.next_id += 1;
            let item = AnnotationItem {
                id,
                tool_id: op.tool_id,
                primitive: prim,
            };
            ids.push(id);
            added.push(item.clone());
            self.items.push(item);
        }
        self.undo_stack.push(SceneCommand::Add(added));
        self.redo_stack.clear();
        ids
    }

    pub fn delete_ids(&mut self, ids: &[u64]) -> bool {
        if ids.is_empty() {
            return false;
        }
        let mut removed = Vec::new();
        for idx in (0..self.items.len()).rev() {
            if ids.contains(&self.items[idx].id) {
                let item = self.items.remove(idx);
                removed.push((idx, item));
            }
        }
        if removed.is_empty() {
            return false;
        }
        removed.reverse();
        self.undo_stack.push(SceneCommand::Delete(removed));
        self.redo_stack.clear();
        true
    }

    pub fn commit_replace(&mut self, edits: Vec<(u64, DrawPrimitive, DrawPrimitive)>) -> bool {
        if edits.is_empty() {
            return false;
        }
        let any_changed = edits.iter().any(|(_, before, after)| before != after);
        if !any_changed {
            return false;
        }
        for (id, _, after) in &edits {
            if let Some(it) = self.items.iter_mut().find(|i| i.id == *id) {
                it.primitive = after.clone();
            }
        }
        self.undo_stack.push(SceneCommand::Replace(edits));
        self.redo_stack.clear();
        true
    }

    pub fn undo(&mut self) -> bool {
        let Some(cmd) = self.undo_stack.pop() else {
            return false;
        };
        match &cmd {
            SceneCommand::Add(added) => {
                for a in added {
                    if let Some(pos) = self.items.iter().position(|i| i.id == a.id) {
                        self.items.remove(pos);
                    }
                }
            }
            SceneCommand::Delete(removed) => {
                for (idx, item) in removed {
                    let at = (*idx).min(self.items.len());
                    self.items.insert(at, item.clone());
                }
            }
            SceneCommand::Replace(edits) => {
                for (id, before, _) in edits {
                    if let Some(it) = self.items.iter_mut().find(|i| i.id == *id) {
                        it.primitive = before.clone();
                    }
                }
            }
        }
        self.redo_stack.push(cmd);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(cmd) = self.redo_stack.pop() else {
            return false;
        };
        match &cmd {
            SceneCommand::Add(added) => {
                self.items.extend(added.iter().cloned());
            }
            SceneCommand::Delete(removed) => {
                for (_, item) in removed {
                    if let Some(pos) = self.items.iter().position(|i| i.id == item.id) {
                        self.items.remove(pos);
                    }
                }
            }
            SceneCommand::Replace(edits) => {
                for (id, _, after) in edits {
                    if let Some(it) = self.items.iter_mut().find(|i| i.id == *id) {
                        it.primitive = after.clone();
                    }
                }
            }
        }
        self.undo_stack.push(cmd);
        true
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    #[must_use]
    pub fn items(&self) -> &[AnnotationItem] {
        &self.items
    }

    pub fn items_mut(&mut self) -> &mut [AnnotationItem] {
        &mut self.items
    }

    /// 优先命中前景可编辑标注 (箭头/放大镜/马赛克), 未命中时再回退背景高亮框, 避免大高亮区遮挡内部箭头点击.
    #[must_use]
    pub fn hit_test_top_prioritized(&self, pt: CanvasLocalPt, tol: f32) -> Option<u64> {
        self.items
            .iter()
            .rev()
            .find(|it| {
                !matches!(it.primitive, DrawPrimitive::SpotlightHighlight { .. })
                    && it.primitive.hit_test(pt, tol)
            })
            .or_else(|| {
                self.items.iter().rev().find(|it| {
                    matches!(it.primitive, DrawPrimitive::SpotlightHighlight { .. })
                        && it.primitive.hit_test(pt, tol)
                })
            })
            .map(|it| it.id)
    }

    #[must_use]
    pub fn hit_test_top_matching<F>(&self, pt: CanvasLocalPt, tol: f32, pred: F) -> Option<u64>
    where
        F: Fn(&DrawPrimitive) -> bool,
    {
        self.items
            .iter()
            .rev()
            .find(|it| pred(&it.primitive) && it.primitive.hit_test(pt, tol))
            .map(|it| it.id)
    }

    #[must_use]
    pub fn ids_in_marquee(&self, rect: CanvasBounds) -> Vec<u64> {
        self.items
            .iter()
            .filter(|it| it.primitive.bounds().intersects(rect))
            .map(|it| it.id)
            .collect()
    }

    pub fn retain_existing(&self, selected_ids: &mut Vec<u64>) {
        selected_ids.retain(|id| self.items.iter().any(|it| it.id == *id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::{ArrowStyle, StickerKind};

    fn arrow(x1: f32, y1: f32, x2: f32, y2: f32) -> AnnotationOp {
        AnnotationOp {
            tool_id: "builtin.arrow",
            primitives: vec![DrawPrimitive::Arrow {
                start: CanvasLocalPt { x: x1, y: y1 },
                end: CanvasLocalPt { x: x2, y: y2 },
                color: [255, 0, 0, 255],
                stroke_px: 4.0,
                style: ArrowStyle::Single,
            }],
        }
    }

    #[test]
    fn supports_hit_test_marquee_transform_delete_and_undo_redo() {
        let mut h = SceneHistory::new();
        let id1 = h.push_op(arrow(10.0, 10.0, 100.0, 10.0))[0];
        let id2 = h.push_op(arrow(20.0, 50.0, 120.0, 50.0))[0];

        assert_eq!(
            h.hit_test_top_prioritized(CanvasLocalPt { x: 55.0, y: 12.0 }, 4.0),
            Some(id1)
        );
        assert_eq!(
            h.hit_test_top_prioritized(CanvasLocalPt { x: 70.0, y: 51.0 }, 4.0),
            Some(id2)
        );
        assert_eq!(
            h.hit_test_top_prioritized(CanvasLocalPt { x: 300.0, y: 300.0 }, 4.0),
            None
        );

        let selected = h.ids_in_marquee(CanvasBounds {
            min_x: 0.0,
            min_y: 0.0,
            max_x: 130.0,
            max_y: 70.0,
        });
        assert_eq!(selected, vec![id1, id2]);

        let mut after1 = h.items()[0].primitive.clone();
        after1.translate(30.0, 40.0);
        let before1 = h.items()[0].primitive.clone();
        assert!(h.commit_replace(vec![(id1, before1.clone(), after1.clone())]));
        assert_eq!(h.items()[0].primitive, after1);

        assert!(h.undo());
        assert_eq!(h.items()[0].primitive, before1);
        assert!(h.redo());
        assert_eq!(h.items()[0].primitive, after1);

        assert!(h.delete_ids(&[id1, id2]));
        assert!(h.items().is_empty());
        assert!(h.undo());
        assert_eq!(h.items().len(), 2);
    }

    #[test]
    fn prioritized_hit_test_prefers_foreground_arrow_inside_highlight() {
        let mut h = SceneHistory::new();
        let arrow_id = h.push_op(arrow(50.0, 60.0, 180.0, 60.0))[0];
        let hl_id = h.push_op(AnnotationOp {
            tool_id: "builtin.highlight",
            primitives: vec![DrawPrimitive::SpotlightHighlight {
                x: 20.0,
                y: 20.0,
                w: 220.0,
                h: 120.0,
                corner_radius_px: 8.0,
                dim_alpha: 136,
                show_outline: false,
            }],
        })[0];

        assert_eq!(
            h.hit_test_top_prioritized(CanvasLocalPt { x: 110.0, y: 60.0 }, 6.0),
            Some(arrow_id)
        );
        assert_eq!(
            h.hit_test_top_prioritized(CanvasLocalPt { x: 35.0, y: 110.0 }, 6.0),
            Some(hl_id)
        );
    }

    #[test]
    fn loupe_content_pan_moves_sample_center_without_moving_lens_center() {
        let mut loupe = DrawPrimitive::MagnifierLoupe {
            center: CanvasLocalPt { x: 120.0, y: 120.0 },
            sample_center: CanvasLocalPt { x: 120.0, y: 120.0 },
            radius_px: 50.0,
            zoom: 2.5,
            border_px: 3.0,
        };
        loupe.pan_loupe_content(-15.0, 20.0, 400.0, 300.0);
        match loupe {
            DrawPrimitive::MagnifierLoupe {
                center,
                sample_center,
                ..
            } => {
                assert_eq!(center, CanvasLocalPt { x: 120.0, y: 120.0 });
                assert_eq!(sample_center, CanvasLocalPt { x: 105.0, y: 140.0 });
            }
            _ => panic!("expected MagnifierLoupe"),
        }
        loupe.translate(10.0, -5.0);
        match loupe {
            DrawPrimitive::MagnifierLoupe {
                center,
                sample_center,
                ..
            } => {
                assert_eq!(center, CanvasLocalPt { x: 130.0, y: 115.0 });
                assert_eq!(sample_center, CanvasLocalPt { x: 115.0, y: 135.0 });
            }
            _ => panic!("expected MagnifierLoupe"),
        }
    }

    #[test]
    fn shape_text_and_sticker_primitives_hit_test_and_translate() {
        let mut shape = DrawPrimitive::ShapeAnnotate {
            kind: AnnotateShapeKind::Ellipse,
            filled: false,
            x: 10.0,
            y: 10.0,
            w: 100.0,
            h: 80.0,
            color: [28, 28, 32, 255],
            stroke_px: 4.0,
        };
        assert!(shape.hit_test(CanvasLocalPt { x: 60.0, y: 10.0 }, 4.0));
        assert!(!shape.hit_test(CanvasLocalPt { x: 60.0, y: 50.0 }, 4.0));
        if let DrawPrimitive::ShapeAnnotate { filled, .. } = &mut shape {
            *filled = true;
        }
        assert!(shape.hit_test(CanvasLocalPt { x: 60.0, y: 50.0 }, 4.0));
        shape.translate(15.0, 15.0);
        assert!(shape.hit_test(CanvasLocalPt { x: 75.0, y: 25.0 }, 4.0));

        let mut text = DrawPrimitive::TextSticker {
            pos: CanvasLocalPt { x: 30.0, y: 40.0 },
            text: "Hello Snap".to_string(),
            color: [28, 28, 32, 255],
            font_px: 24.0,
        };
        let tb = text.bounds();
        assert!(tb.width() > 40.0 && tb.height() >= 24.0);
        assert!(text.hit_test(CanvasLocalPt { x: 45.0, y: 50.0 }, 2.0));
        text.translate(20.0, 10.0);
        assert!(text.hit_test(CanvasLocalPt { x: 65.0, y: 60.0 }, 2.0));
    }

    #[test]
    fn annotation_resize_handles_scale_shapes_loupe_and_stickers() {
        let mut rect = DrawPrimitive::ShapeAnnotate {
            kind: AnnotateShapeKind::Rect,
            filled: false,
            x: 20.0,
            y: 30.0,
            w: 100.0,
            h: 80.0,
            color: [255, 45, 85, 255],
            stroke_px: 4.0,
        };
        assert_eq!(rect.resize_handles().len(), 8);
        rect.resize_by_handle(
            HandleKind::BottomRight,
            CanvasLocalPt { x: 180.0, y: 150.0 },
            500.0,
            400.0,
        );
        match rect {
            DrawPrimitive::ShapeAnnotate { w, h, .. } => {
                assert!((w - 160.0).abs() < 0.01 && (h - 120.0).abs() < 0.01);
            }
            _ => panic!("expected ShapeAnnotate"),
        }

        let mut loupe = DrawPrimitive::MagnifierLoupe {
            center: CanvasLocalPt { x: 200.0, y: 200.0 },
            sample_center: CanvasLocalPt { x: 200.0, y: 200.0 },
            radius_px: 54.0,
            zoom: 2.2,
            border_px: 3.0,
        };
        assert_eq!(loupe.resize_handles().len(), 4);
        loupe.resize_by_handle(
            HandleKind::Right,
            CanvasLocalPt { x: 290.0, y: 200.0 },
            500.0,
            400.0,
        );
        match loupe {
            DrawPrimitive::MagnifierLoupe { radius_px, .. } => {
                assert!((radius_px - 90.0).abs() < 0.01);
            }
            _ => panic!("expected MagnifierLoupe"),
        }

        let mut sticker = DrawPrimitive::EmojiSticker {
            center: CanvasLocalPt { x: 150.0, y: 150.0 },
            size_px: 44.0,
            emoji: "🔥".to_string(),
        };
        assert_eq!(sticker.resize_handles().len(), 4);
        sticker.resize_by_handle(
            HandleKind::BottomRight,
            CanvasLocalPt { x: 195.0, y: 195.0 },
            500.0,
            400.0,
        );
        match sticker {
            DrawPrimitive::EmojiSticker { size_px, .. } => {
                assert!((size_px - 90.0).abs() < 0.01);
            }
            _ => panic!("expected EmojiSticker"),
        }

        let mut text = DrawPrimitive::TextSticker {
            pos: CanvasLocalPt { x: 100.0, y: 100.0 },
            text: "Snap Text".to_string(),
            color: [255, 45, 85, 255],
            font_px: 24.0,
        };
        let (tw, _) = measure_text_sticker("Snap Text", 24.0);
        text.resize_by_handle(
            HandleKind::TopRight,
            CanvasLocalPt {
                x: 100.0 + tw * 1.5,
                y: 100.0,
            },
            600.0,
            500.0,
        );
        match text {
            DrawPrimitive::TextSticker { font_px, .. } => {
                assert!(
                    font_px > 32.0,
                    "horizontal corner drag must enlarge text font_px ({font_px})"
                );
            }
            _ => panic!("expected TextSticker"),
        }

        let callout = DrawPrimitive::CalloutSticker {
            center: CanvasLocalPt { x: 200.0, y: 200.0 },
            size_px: 44.0,
            kind: StickerKind::Cross,
            color: [255, 45, 85, 255],
            pointer_angle: Some(0.0),
        };
        let (_, tip, _) = callout
            .sticker_pointer_handle()
            .expect("pointer callout exposes tip handle");
        assert!(tip.x > 225.0 && (tip.y - 200.0).abs() < 1.0);
    }

    #[test]
    fn marker_and_step_counter_primitives_work() {
        let mut marker = DrawPrimitive::MarkerStroke {
            points: vec![
                CanvasLocalPt { x: 10.0, y: 20.0 },
                CanvasLocalPt { x: 90.0, y: 20.0 },
            ],
            color: [255, 45, 85, 255],
            width_px: 18.0,
            snapped: false,
        };
        assert!(marker.hit_test(CanvasLocalPt { x: 50.0, y: 24.0 }, 2.0));
        assert!(!marker.hit_test(CanvasLocalPt { x: 50.0, y: 70.0 }, 2.0));
        marker.translate(0.0, 50.0);
        assert!(marker.hit_test(CanvasLocalPt { x: 50.0, y: 70.0 }, 2.0));

        // 吸附高亮条包围盒须紧贴起止 X (无圆头水平外扩), 且垂直命中不侵占相邻行
        let snapped = DrawPrimitive::MarkerStroke {
            points: vec![
                CanvasLocalPt { x: 100.0, y: 60.0 },
                CanvasLocalPt { x: 220.0, y: 60.0 },
            ],
            color: [255, 45, 85, 255],
            width_px: 26.0,
            snapped: true,
        };
        let sb = snapped.bounds();
        assert!((sb.min_x - 98.0).abs() < 0.01 && (sb.max_x - 222.0).abs() < 0.01);
        assert!((sb.min_y - 45.0).abs() < 0.01 && (sb.max_y - 75.0).abs() < 0.01);
        assert!(snapped.hit_test(CanvasLocalPt { x: 150.0, y: 60.0 }, 16.0));
        assert!(snapped.hit_test(CanvasLocalPt { x: 150.0, y: 74.0 }, 16.0));
        assert!(!snapped.hit_test(CanvasLocalPt { x: 150.0, y: 74.5 }, 16.0));
        assert!(!snapped.hit_test(CanvasLocalPt { x: 150.0, y: 80.0 }, 16.0));
        assert!(!snapped.hit_test(CanvasLocalPt { x: 90.0, y: 60.0 }, 16.0));

        let mut counter = DrawPrimitive::StepCounter {
            center: CanvasLocalPt { x: 120.0, y: 120.0 },
            number: 3,
            color: [255, 107, 0, 255],
            radius_px: 16.0,
        };
        assert!(counter.hit_test(CanvasLocalPt { x: 128.0, y: 120.0 }, 2.0));
        assert_eq!(counter.resize_handles().len(), 4);
        counter.resize_by_handle(
            HandleKind::BottomRight,
            CanvasLocalPt { x: 152.0, y: 152.0 },
            400.0,
            400.0,
        );
        match counter {
            DrawPrimitive::StepCounter { radius_px, .. } => {
                assert!((radius_px - 32.0).abs() < 0.01);
            }
            _ => panic!("expected StepCounter"),
        }
    }
}
