/// 逻辑桌面点坐标 (OS 虚拟桌面布局坐标, 左上角原点基准).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicalPt {
    pub x: f64,
    pub y: f64,
}

/// 物理像素坐标 (实际显存/抓屏缓冲区像素索引基准).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysicalPx {
    pub x: i32,
    pub y: i32,
}

/// 选区内部画布坐标 (相对选中区域左上角物理像素偏移).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasLocalPt {
    pub x: f32,
    pub y: f32,
}

/// 逻辑桌面矩形.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicalRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl LogicalRect {
    #[must_use]
    pub fn contains(&self, pt: LogicalPt) -> bool {
        pt.x >= self.x && pt.x < self.x + self.w && pt.y >= self.y && pt.y < self.y + self.h
    }
}

/// 显示器内部局部物理矩形 (相对单一显示器左上角 `[0..width_px, 0..height_px)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysicalRect {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

impl PhysicalRect {
    #[must_use]
    pub fn contains(&self, pt: PhysicalPx) -> bool {
        let x2 = self
            .x
            .saturating_add(i32::try_from(self.w).unwrap_or(i32::MAX));
        let y2 = self
            .y
            .saturating_add(i32::try_from(self.h).unwrap_or(i32::MAX));
        pt.x >= self.x && pt.x < x2 && pt.y >= self.y && pt.y < y2
    }

    #[must_use]
    pub fn from_two_points(a: PhysicalPx, b: PhysicalPx) -> Self {
        let min_x = a.x.min(b.x);
        let min_y = a.y.min(b.y);
        let max_x = a.x.max(b.x);
        let max_y = a.y.max(b.y);
        Self {
            x: min_x,
            y: min_y,
            w: u32::try_from(max_x - min_x).unwrap_or(0),
            h: u32::try_from(max_y - min_y).unwrap_or(0),
        }
    }

    /// 裁剪到给定缓冲区宽高内.
    #[must_use]
    pub fn clamp_to_bounds(&self, max_w: u32, max_h: u32) -> Self {
        let x1 = self.x.clamp(0, i32::try_from(max_w).unwrap_or(i32::MAX));
        let y1 = self.y.clamp(0, i32::try_from(max_h).unwrap_or(i32::MAX));
        let raw_x2 = self
            .x
            .saturating_add(i32::try_from(self.w).unwrap_or(i32::MAX));
        let raw_y2 = self
            .y
            .saturating_add(i32::try_from(self.h).unwrap_or(i32::MAX));
        let x2 = raw_x2.clamp(x1, i32::try_from(max_w).unwrap_or(i32::MAX));
        let y2 = raw_y2.clamp(y1, i32::try_from(max_h).unwrap_or(i32::MAX));
        Self {
            x: x1,
            y: y1,
            w: u32::try_from(x2 - x1).unwrap_or(0),
            h: u32::try_from(y2 - y1).unwrap_or(0),
        }
    }

    #[must_use]
    pub fn to_canvas_local(self, pt: PhysicalPx) -> CanvasLocalPt {
        CanvasLocalPt {
            x: (pt.x - self.x) as f32,
            y: (pt.y - self.y) as f32,
        }
    }
}

/// 显示器元数据, 维护逻辑坐标系与物理像素缓冲之间的精确映射.
#[derive(Debug, Clone)]
pub struct MonitorMeta {
    pub display_id: u32,
    #[allow(dead_code)]
    pub name: String,
    pub is_primary: bool,
    #[allow(dead_code)]
    pub is_builtin: bool,
    pub safe_area_top_pt: f64,
    pub physical_corner_radius_pt: f64,
    pub origin_logical: LogicalPt,
    pub width_logical: f64,
    pub height_logical: f64,
    pub scale_factor: f64,
    pub width_px: u32,
    pub height_px: u32,
}

impl MonitorMeta {
    #[must_use]
    pub fn logical_rect(&self) -> LogicalRect {
        LogicalRect {
            x: self.origin_logical.x,
            y: self.origin_logical.y,
            w: self.width_logical,
            h: self.height_logical,
        }
    }

    /// 将全局逻辑点映射到当前显示器的局部物理像素坐标.
    #[must_use]
    pub fn logical_to_local_px(&self, pt: LogicalPt) -> PhysicalPx {
        let scale = if self.scale_factor > 0.0 {
            self.scale_factor
        } else {
            1.0
        };
        let lx = ((pt.x - self.origin_logical.x) * scale).round() as i32;
        let ly = ((pt.y - self.origin_logical.y) * scale).round() as i32;
        PhysicalPx { x: lx, y: ly }
    }

    /// 将当前显示器局部物理像素坐标转换回全局逻辑点.
    #[must_use]
    pub fn local_px_to_logical(&self, px: PhysicalPx) -> LogicalPt {
        let scale = if self.scale_factor > 0.0 {
            self.scale_factor
        } else {
            1.0
        };
        LogicalPt {
            x: self.origin_logical.x + (f64::from(px.x) / scale),
            y: self.origin_logical.y + (f64::from(px.y) / scale),
        }
    }

    /// 将全局逻辑矩形裁剪并映射为当前显示器的局部物理像素矩形.
    #[must_use]
    pub fn logical_rect_to_local_px_clamped(&self, rect: LogicalRect) -> Option<PhysicalRect> {
        let m = self.logical_rect();
        let x1 = rect.x.max(m.x);
        let y1 = rect.y.max(m.y);
        let x2 = (rect.x + rect.w).min(m.x + m.w);
        let y2 = (rect.y + rect.h).min(m.y + m.h);
        if x2 <= x1 || y2 <= y1 {
            return None;
        }
        let scale = if self.scale_factor > 0.0 {
            self.scale_factor
        } else {
            1.0
        };
        let px_x = ((x1 - self.origin_logical.x) * scale).round() as i32;
        let px_y = ((y1 - self.origin_logical.y) * scale).round() as i32;
        let px_w = ((x2 - x1) * scale).round().max(1.0) as u32;
        let px_h = ((y2 - y1) * scale).round().max(1.0) as u32;
        let clamped = PhysicalRect {
            x: px_x,
            y: px_y,
            w: px_w,
            h: px_h,
        }
        .clamp_to_bounds(self.width_px, self.height_px);
        if clamped.w == 0 || clamped.h == 0 {
            None
        } else {
            Some(clamped)
        }
    }
}

/// 可见窗口元数据 (按 Z-order 从前景到背景排列).
#[derive(Debug, Clone)]
pub struct WindowInfo {
    pub id: u32,
    pub pid: u32,
    pub app_name: String,
    #[allow(dead_code)]
    pub title: String,
    pub rect: LogicalRect,
}

/// 沿 Z-order 查找包含指定逻辑坐标点的最靠前窗口.
#[must_use]
pub fn hit_test_window(pt: LogicalPt, windows: &[WindowInfo]) -> Option<&WindowInfo> {
    windows.iter().find(|w| w.rect.contains(pt))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_retina_secondary() -> MonitorMeta {
        MonitorMeta {
            display_id: 2,
            name: "Studio Display".to_string(),
            is_primary: false,
            is_builtin: false,
            safe_area_top_pt: 0.0,
            physical_corner_radius_pt: 0.0,
            origin_logical: LogicalPt { x: 1440.0, y: 0.0 },
            width_logical: 2560.0,
            height_logical: 1440.0,
            scale_factor: 2.0,
            width_px: 5120,
            height_px: 2880,
        }
    }

    #[test]
    fn multi_monitor_negative_and_fractional_scales_map_accurately() {
        let external_left = MonitorMeta {
            display_id: 10,
            name: "4K Scaled".to_string(),
            is_primary: false,
            is_builtin: false,
            safe_area_top_pt: 0.0,
            physical_corner_radius_pt: 0.0,
            origin_logical: LogicalPt {
                x: -1920.0,
                y: -360.0,
            },
            width_logical: 1920.0,
            height_logical: 1080.0,
            scale_factor: 1.5,
            width_px: 2880,
            height_px: 1620,
        };
        let px = external_left.logical_to_local_px(LogicalPt {
            x: -100.0,
            y: -100.0,
        });
        // (-100 - (-1920)) * 1.5 = 2730; (-100 - (-360)) * 1.5 = 390
        assert_eq!(px, PhysicalPx { x: 2730, y: 390 });
        let back = external_left.local_px_to_logical(px);
        assert!((back.x - (-100.0)).abs() < 1e-6);
        assert!((back.y - (-100.0)).abs() < 1e-6);

        let local = external_left
            .logical_rect_to_local_px_clamped(LogicalRect {
                x: -200.0,
                y: -400.0,
                w: 300.0,
                h: 200.0,
            })
            .expect("clamps cross-boundary rect on negative-origin display");
        assert_eq!(
            local,
            PhysicalRect {
                x: 2580,
                y: 0,
                w: 300,
                h: 240,
            }
        );
    }

    #[test]
    fn logical_to_physical_respects_origin_and_scale() {
        let mon = sample_retina_secondary();
        let px = mon.logical_to_local_px(LogicalPt {
            x: 1540.0,
            y: 200.0,
        });
        assert_eq!(px, PhysicalPx { x: 200, y: 400 });
        let back = mon.local_px_to_logical(px);
        assert!((back.x - 1540.0).abs() < 1e-6);
        assert!((back.y - 200.0).abs() < 1e-6);
    }

    #[test]
    fn rect_clamping_handles_cross_monitor_window() {
        let mon = sample_retina_secondary();
        // 窗口横跨主屏与副屏
        let win = LogicalRect {
            x: 1200.0,
            y: -20.0,
            w: 440.0,
            h: 220.0,
        };
        let local = mon
            .logical_rect_to_local_px_clamped(win)
            .expect("should intersect secondary display");
        // x 从 1440 开始截断, 宽度剩 200pt -> 400px; y 从 0 开始截断, 高度剩 200pt -> 400px
        assert_eq!(
            local,
            PhysicalRect {
                x: 0,
                y: 0,
                w: 400,
                h: 400
            }
        );
    }

    #[test]
    fn z_order_hit_test_returns_topmost_window() {
        let windows = vec![
            WindowInfo {
                id: 1,
                pid: 0,
                app_name: "Terminal".to_string(),
                title: "zsh".to_string(),
                rect: LogicalRect {
                    x: 100.0,
                    y: 100.0,
                    w: 500.0,
                    h: 400.0,
                },
            },
            WindowInfo {
                id: 2,
                pid: 0,
                app_name: "Browser".to_string(),
                title: "Docs".to_string(),
                rect: LogicalRect {
                    x: 0.0,
                    y: 0.0,
                    w: 1200.0,
                    h: 800.0,
                },
            },
        ];
        let hit = hit_test_window(LogicalPt { x: 250.0, y: 250.0 }, &windows)
            .expect("top window must hit");
        assert_eq!(hit.id, 1);
        let bg_hit = hit_test_window(LogicalPt { x: 50.0, y: 50.0 }, &windows)
            .expect("background window must hit");
        assert_eq!(bg_hit.id, 2);
    }
}
