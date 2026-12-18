use crate::coords::CanvasLocalPt;
use crate::plugin::{
    AnnotationOp, CanvasToolPlugin, DrawPrimitive, HIGHLIGHT_DIM_PRESETS, ToolEvent, ToolGroup,
    ToolMeta, ToolOutput,
};

pub const MIN_HIGHLIGHT_CORNER_RADIUS_PT: f32 = 0.0;
pub const MAX_HIGHLIGHT_CORNER_RADIUS_PT: f32 = 36.0;
pub const DEFAULT_HIGHLIGHT_CORNER_RADIUS_PT: f32 = 8.0;

/// 局部聚光高亮标注插件 (`builtin.highlight`, 快捷键 `H`):
/// 框选区域保持 100% 原始亮度, 选区内非高亮区域按设定强度压暗 (纯聚光突出, 不缩放像素).
#[derive(Debug, Clone)]
pub struct HighlightPlugin {
    pub corner_radius_pt: f32,
    pub last_nonzero_radius_pt: f32,
    pub dim_alpha: u8,
    pub show_outline: bool,
    pub scale: f32,
    start: Option<CanvasLocalPt>,
}

impl Default for HighlightPlugin {
    fn default() -> Self {
        Self {
            corner_radius_pt: DEFAULT_HIGHLIGHT_CORNER_RADIUS_PT,
            last_nonzero_radius_pt: DEFAULT_HIGHLIGHT_CORNER_RADIUS_PT,
            dim_alpha: HIGHLIGHT_DIM_PRESETS[1],
            show_outline: false,
            scale: 1.0,
            start: None,
        }
    }
}

impl HighlightPlugin {
    #[must_use]
    pub const fn with_outline(mut self, show_outline: bool) -> Self {
        self.show_outline = show_outline;
        self
    }

    #[must_use]
    pub fn is_rounded(&self) -> bool {
        self.corner_radius_pt >= 0.5
    }

    pub fn set_rounded(&mut self, rounded: bool) {
        if rounded {
            if self.corner_radius_pt < 0.5 {
                self.corner_radius_pt = self
                    .last_nonzero_radius_pt
                    .clamp(4.0, MAX_HIGHLIGHT_CORNER_RADIUS_PT);
            }
        } else {
            if self.corner_radius_pt >= 0.5 {
                self.last_nonzero_radius_pt = self.corner_radius_pt;
            }
            self.corner_radius_pt = 0.0;
        }
    }

    pub fn set_corner_radius_pt(&mut self, radius_pt: f32) {
        let clamped = radius_pt.clamp(
            MIN_HIGHLIGHT_CORNER_RADIUS_PT,
            MAX_HIGHLIGHT_CORNER_RADIUS_PT,
        );
        self.corner_radius_pt = clamped;
        if clamped >= 0.5 {
            self.last_nonzero_radius_pt = clamped;
        }
    }

    #[must_use]
    pub fn corner_radius_px(&self, w: f32, h: f32) -> f32 {
        if self.corner_radius_pt < 0.5 {
            return 0.0;
        }
        (self.corner_radius_pt * self.scale.max(1.0))
            .min(w * 0.45)
            .min(h * 0.45)
    }

    fn build_primitive(&self, a: CanvasLocalPt, b: CanvasLocalPt) -> Option<DrawPrimitive> {
        let min_x = a.x.min(b.x);
        let min_y = a.y.min(b.y);
        let w = (a.x - b.x).abs();
        let h = (a.y - b.y).abs();
        if w < 6.0 || h < 6.0 {
            return None;
        }
        Some(DrawPrimitive::SpotlightHighlight {
            x: min_x,
            y: min_y,
            w,
            h,
            corner_radius_px: self.corner_radius_px(w, h),
            dim_alpha: self.dim_alpha,
            show_outline: self.show_outline,
        })
    }
}

impl CanvasToolPlugin for HighlightPlugin {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: "builtin.highlight",
            shortcut: 'H',
            group: ToolGroup::Draw,
        }
    }

    fn handle_event(&mut self, event: ToolEvent) -> ToolOutput {
        match event {
            ToolEvent::PointerDown { pos, .. } => {
                self.start = Some(pos);
                ToolOutput::None
            }
            ToolEvent::PointerMove { pos, .. } => {
                let Some(s) = self.start else {
                    return ToolOutput::None;
                };
                match self.build_primitive(s, pos) {
                    Some(prim) => ToolOutput::Preview(vec![prim]),
                    None => ToolOutput::None,
                }
            }
            ToolEvent::PointerUp { pos, .. } => {
                let Some(s) = self.start.take() else {
                    return ToolOutput::None;
                };
                match self.build_primitive(s, pos) {
                    Some(prim) => ToolOutput::Commit(AnnotationOp {
                        tool_id: "builtin.highlight",
                        primitives: vec![prim],
                    }),
                    None => ToolOutput::Discard,
                }
            }
            ToolEvent::Cancel => {
                self.reset();
                ToolOutput::Discard
            }
        }
    }

    fn reset(&mut self) {
        self.start = None;
    }
}
