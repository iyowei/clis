use std::f32::consts::FRAC_PI_4;

use crate::coords::CanvasLocalPt;
use crate::plugin::{
    ARROW_PALETTE, ARROW_WIDTHS, AnnotationOp, ArrowStyle, CanvasToolPlugin, DrawPrimitive,
    ToolEvent, ToolGroup, ToolMeta, ToolOutput,
};

#[derive(Debug, Clone)]
pub struct ArrowPlugin {
    pub style: ArrowStyle,
    pub color: [u8; 4],
    pub stroke_pt: f32,
    pub scale: f32,
    start: Option<CanvasLocalPt>,
}

impl Default for ArrowPlugin {
    fn default() -> Self {
        Self {
            style: ArrowStyle::Single,
            color: ARROW_PALETTE[0],
            stroke_pt: ARROW_WIDTHS[1],
            scale: 1.0,
            start: None,
        }
    }
}

impl ArrowPlugin {
    #[must_use]
    pub fn stroke_px(&self) -> f32 {
        self.stroke_pt * self.scale.max(1.0)
    }

    #[must_use]
    pub fn snap_endpoint(
        start: CanvasLocalPt,
        raw_end: CanvasLocalPt,
        snap_45: bool,
    ) -> CanvasLocalPt {
        if !snap_45 {
            return raw_end;
        }
        let dx = raw_end.x - start.x;
        let dy = raw_end.y - start.y;
        let dist = dx.hypot(dy);
        if dist < 1e-3 {
            return raw_end;
        }
        let angle = dy.atan2(dx);
        let snapped = (angle / FRAC_PI_4).round() * FRAC_PI_4;
        CanvasLocalPt {
            x: start.x + dist * snapped.cos(),
            y: start.y + dist * snapped.sin(),
        }
    }

    fn build_primitive(&self, start: CanvasLocalPt, end: CanvasLocalPt) -> DrawPrimitive {
        DrawPrimitive::Arrow {
            start,
            end,
            color: self.color,
            stroke_px: self.stroke_px(),
            style: self.style,
        }
    }
}

impl CanvasToolPlugin for ArrowPlugin {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: "builtin.arrow",
            shortcut: 'A',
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
                let end = Self::snap_endpoint(start, pos, modifiers.shift);
                if (end.x - start.x).hypot(end.y - start.y) < 3.0 {
                    return ToolOutput::Discard;
                }
                ToolOutput::Preview(vec![self.build_primitive(start, end)])
            }
            ToolEvent::PointerUp { pos, modifiers } => {
                let Some(start) = self.start.take() else {
                    return ToolOutput::None;
                };
                let end = Self::snap_endpoint(start, pos, modifiers.shift);
                if (end.x - start.x).hypot(end.y - start.y) < 3.0 {
                    return ToolOutput::Discard;
                }
                ToolOutput::Commit(AnnotationOp {
                    tool_id: "builtin.arrow",
                    primitives: vec![self.build_primitive(start, end)],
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::Modifiers;

    #[test]
    fn arrow_discards_tiny_drag_and_snaps_with_shift() {
        let mut arrow = ArrowPlugin::default();
        assert_eq!(
            arrow.handle_event(ToolEvent::PointerDown {
                pos: CanvasLocalPt { x: 10.0, y: 10.0 },
                modifiers: Modifiers::default(),
            }),
            ToolOutput::None
        );
        // 微小误触丢弃
        assert_eq!(
            arrow.handle_event(ToolEvent::PointerUp {
                pos: CanvasLocalPt { x: 11.0, y: 11.0 },
                modifiers: Modifiers::default(),
            }),
            ToolOutput::Discard
        );

        // Shift 45 度吸附
        arrow.handle_event(ToolEvent::PointerDown {
            pos: CanvasLocalPt { x: 0.0, y: 0.0 },
            modifiers: Modifiers::default(),
        });
        let out = arrow.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 100.0, y: 8.0 },
            modifiers: Modifiers {
                shift: true,
                ..Default::default()
            },
        });
        match out {
            ToolOutput::Commit(op) => match &op.primitives[0] {
                DrawPrimitive::Arrow { end, .. } => {
                    assert!(
                        end.y.abs() < 1e-3,
                        "expected horizontal snap, got {}",
                        end.y
                    );
                }
                _ => panic!("expected arrow primitive"),
            },
            _ => panic!("expected commit"),
        }
    }
}
