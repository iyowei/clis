use crate::coords::CanvasLocalPt;
use crate::plugin::{
    ARROW_PALETTE, ARROW_WIDTHS, AnnotateShapeKind, AnnotationOp, CanvasToolPlugin, DrawPrimitive,
    ToolEvent, ToolGroup, ToolMeta, ToolOutput,
};

#[derive(Debug, Clone)]
pub struct ShapeAnnotatePlugin {
    pub kind: AnnotateShapeKind,
    pub filled: bool,
    pub color: [u8; 4],
    pub stroke_pt: f32,
    pub scale: f32,
    start: Option<CanvasLocalPt>,
}

impl Default for ShapeAnnotatePlugin {
    fn default() -> Self {
        Self {
            kind: AnnotateShapeKind::Rect,
            filled: false,
            color: ARROW_PALETTE[0],
            stroke_pt: ARROW_WIDTHS[1],
            scale: 1.0,
            start: None,
        }
    }
}

impl ShapeAnnotatePlugin {
    #[must_use]
    pub fn stroke_px(&self) -> f32 {
        (self.stroke_pt * self.scale.max(1.0)).clamp(1.5, 28.0)
    }

    fn normalized_box(
        start: CanvasLocalPt,
        cur: CanvasLocalPt,
        square_or_circle: bool,
    ) -> (f32, f32, f32, f32) {
        let mut dx = cur.x - start.x;
        let mut dy = cur.y - start.y;
        if square_or_circle {
            let side = dx.abs().max(dy.abs());
            dx = side.copysign(if dx == 0.0 { 1.0 } else { dx });
            dy = side.copysign(if dy == 0.0 { 1.0 } else { dy });
        }
        let ex = start.x + dx;
        let ey = start.y + dy;
        let x = start.x.min(ex);
        let y = start.y.min(ey);
        let w = (start.x - ex).abs();
        let h = (start.y - ey).abs();
        (x, y, w, h)
    }

    fn build_primitive(&self, x: f32, y: f32, w: f32, h: f32) -> DrawPrimitive {
        DrawPrimitive::ShapeAnnotate {
            kind: self.kind,
            filled: self.filled,
            x,
            y,
            w,
            h,
            color: self.color,
            stroke_px: self.stroke_px(),
        }
    }
}

impl CanvasToolPlugin for ShapeAnnotatePlugin {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: "builtin.shape",
            shortcut: 'B',
            group: ToolGroup::Draw,
        }
    }

    fn handle_event(&mut self, event: ToolEvent) -> ToolOutput {
        match event {
            ToolEvent::PointerDown { pos, .. } => {
                self.start = Some(pos);
                ToolOutput::None
            }
            ToolEvent::PointerMove { pos, modifiers } => {
                let Some(start) = self.start else {
                    return ToolOutput::None;
                };
                let (x, y, w, h) = Self::normalized_box(start, pos, modifiers.shift);
                if w < 4.0 * self.scale && h < 4.0 * self.scale {
                    return ToolOutput::Discard;
                }
                ToolOutput::Preview(vec![self.build_primitive(x, y, w.max(6.0), h.max(6.0))])
            }
            ToolEvent::PointerUp { pos, modifiers } => {
                let Some(start) = self.start.take() else {
                    return ToolOutput::None;
                };
                let (x, y, w, h) = Self::normalized_box(start, pos, modifiers.shift);
                if w < 5.0 * self.scale || h < 5.0 * self.scale {
                    return ToolOutput::Discard;
                }
                ToolOutput::Commit(AnnotationOp {
                    tool_id: "builtin.shape",
                    primitives: vec![self.build_primitive(x, y, w, h)],
                })
            }
            ToolEvent::Cancel => {
                self.start = None;
                ToolOutput::Discard
            }
        }
    }

    fn reset(&mut self) {
        self.start = None;
    }
}
