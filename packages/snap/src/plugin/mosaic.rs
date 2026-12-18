use crate::coords::CanvasLocalPt;
use crate::plugin::{
    AnnotationOp, CanvasToolPlugin, DrawPrimitive, MOSAIC_BLOCK_SIZES, MOSAIC_BRUSH_RADII,
    ToolEvent, ToolGroup, ToolMeta, ToolOutput,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MosaicMode {
    Rect,
    Brush,
}

#[derive(Debug, Clone)]
pub struct MosaicPlugin {
    pub mode: MosaicMode,
    pub block_pt: u32,
    pub brush_radius_pt: f32,
    pub scale: f32,
    drag_start: Option<CanvasLocalPt>,
    brush_points: Vec<CanvasLocalPt>,
}

impl Default for MosaicPlugin {
    fn default() -> Self {
        Self {
            mode: MosaicMode::Rect,
            block_pt: MOSAIC_BLOCK_SIZES[1],
            brush_radius_pt: MOSAIC_BRUSH_RADII[1],
            scale: 1.0,
            drag_start: None,
            brush_points: Vec::new(),
        }
    }
}

impl MosaicPlugin {
    #[must_use]
    pub fn block_px(&self) -> u32 {
        ((self.block_pt as f32) * self.scale.max(1.0))
            .round()
            .max(4.0) as u32
    }

    #[must_use]
    pub fn brush_radius_px(&self) -> f32 {
        self.brush_radius_pt * self.scale.max(1.0)
    }

    fn rect_primitive(&self, a: CanvasLocalPt, b: CanvasLocalPt) -> Option<DrawPrimitive> {
        let min_x = a.x.min(b.x);
        let min_y = a.y.min(b.y);
        let w = (a.x - b.x).abs();
        let h = (a.y - b.y).abs();
        if w < 3.0 || h < 3.0 {
            return None;
        }
        Some(DrawPrimitive::PixelateRect {
            x: min_x,
            y: min_y,
            w,
            h,
            block_px: self.block_px(),
        })
    }

    fn brush_primitive(&self) -> Option<DrawPrimitive> {
        if self.brush_points.is_empty() {
            return None;
        }
        Some(DrawPrimitive::PixelateStroke {
            points: self.brush_points.clone(),
            radius_px: self.brush_radius_px(),
            block_px: self.block_px(),
        })
    }
}

impl CanvasToolPlugin for MosaicPlugin {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: "builtin.mosaic",
            shortcut: 'M',
            group: ToolGroup::Redact,
        }
    }

    fn handle_event(&mut self, event: ToolEvent) -> ToolOutput {
        match (self.mode, event) {
            (MosaicMode::Rect, ToolEvent::PointerDown { pos, .. }) => {
                self.drag_start = Some(pos);
                ToolOutput::None
            }
            (MosaicMode::Rect, ToolEvent::PointerMove { pos, .. }) => {
                let Some(start) = self.drag_start else {
                    return ToolOutput::None;
                };
                match self.rect_primitive(start, pos) {
                    Some(prim) => ToolOutput::Preview(vec![prim]),
                    None => ToolOutput::Discard,
                }
            }
            (MosaicMode::Rect, ToolEvent::PointerUp { pos, .. }) => {
                let Some(start) = self.drag_start.take() else {
                    return ToolOutput::None;
                };
                match self.rect_primitive(start, pos) {
                    Some(prim) => ToolOutput::Commit(AnnotationOp {
                        tool_id: "builtin.mosaic",
                        primitives: vec![prim],
                    }),
                    None => ToolOutput::Discard,
                }
            }
            (MosaicMode::Brush, ToolEvent::PointerDown { pos, .. }) => {
                self.brush_points.clear();
                self.brush_points.push(pos);
                match self.brush_primitive() {
                    Some(prim) => ToolOutput::Preview(vec![prim]),
                    None => ToolOutput::None,
                }
            }
            (MosaicMode::Brush, ToolEvent::PointerMove { pos, .. }) => {
                if self.brush_points.is_empty() {
                    return ToolOutput::None;
                }
                if let Some(last) = self.brush_points.last()
                    && (pos.x - last.x).hypot(pos.y - last.y) >= 2.0
                {
                    self.brush_points.push(pos);
                }
                match self.brush_primitive() {
                    Some(prim) => ToolOutput::Preview(vec![prim]),
                    None => ToolOutput::None,
                }
            }
            (MosaicMode::Brush, ToolEvent::PointerUp { pos, .. }) => {
                if self.brush_points.is_empty() {
                    return ToolOutput::None;
                }
                self.brush_points.push(pos);
                let prim = self.brush_primitive();
                self.brush_points.clear();
                match prim {
                    Some(p) => ToolOutput::Commit(AnnotationOp {
                        tool_id: "builtin.mosaic",
                        primitives: vec![p],
                    }),
                    None => ToolOutput::Discard,
                }
            }
            (_, ToolEvent::Cancel) => {
                self.reset();
                ToolOutput::Discard
            }
        }
    }

    fn reset(&mut self) {
        self.drag_start = None;
        self.brush_points.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::Modifiers;

    #[test]
    fn mosaic_supports_rect_and_brush_modes() {
        let mut mosaic = MosaicPlugin::default();
        mosaic.handle_event(ToolEvent::PointerDown {
            pos: CanvasLocalPt { x: 10.0, y: 10.0 },
            modifiers: Modifiers::default(),
        });
        let commit = mosaic.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 80.0, y: 50.0 },
            modifiers: Modifiers::default(),
        });
        assert!(matches!(commit, ToolOutput::Commit(_)));

        mosaic.mode = MosaicMode::Brush;
        mosaic.handle_event(ToolEvent::PointerDown {
            pos: CanvasLocalPt { x: 5.0, y: 5.0 },
            modifiers: Modifiers::default(),
        });
        mosaic.handle_event(ToolEvent::PointerMove {
            pos: CanvasLocalPt { x: 25.0, y: 15.0 },
            modifiers: Modifiers::default(),
        });
        let brush_commit = mosaic.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 40.0, y: 20.0 },
            modifiers: Modifiers::default(),
        });
        assert!(matches!(brush_commit, ToolOutput::Commit(_)));
    }
}
