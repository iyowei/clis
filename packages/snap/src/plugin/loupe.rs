use crate::coords::CanvasLocalPt;
use crate::plugin::{
    AnnotationOp, CanvasToolPlugin, DEFAULT_LOUPE_RADIUS_PT, DrawPrimitive, LOUPE_BORDER_WIDTHS,
    LOUPE_ZOOMS, LoupeDragMode, ToolEvent, ToolGroup, ToolMeta, ToolOutput,
};

#[derive(Debug, Clone)]
pub struct LoupePlugin {
    pub zoom: f32,
    pub radius_pt: f32,
    pub border_pt: f32,
    pub drag_mode: LoupeDragMode,
    pub scale: f32,
    center: Option<CanvasLocalPt>,
    active_radius_px: f32,
}

impl Default for LoupePlugin {
    fn default() -> Self {
        Self {
            zoom: LOUPE_ZOOMS[1],
            radius_pt: DEFAULT_LOUPE_RADIUS_PT,
            border_pt: LOUPE_BORDER_WIDTHS[1],
            drag_mode: LoupeDragMode::Lens,
            scale: 1.0,
            center: None,
            active_radius_px: DEFAULT_LOUPE_RADIUS_PT,
        }
    }
}

impl LoupePlugin {
    #[must_use]
    pub fn radius_px(&self) -> f32 {
        (self.radius_pt * self.scale.max(1.0)).clamp(20.0, 360.0)
    }

    #[must_use]
    pub fn border_px(&self) -> f32 {
        (self.border_pt * self.scale.max(1.0)).clamp(1.0, 24.0)
    }

    fn build_primitive(&self, center: CanvasLocalPt, radius_px: f32) -> DrawPrimitive {
        DrawPrimitive::MagnifierLoupe {
            center,
            sample_center: center,
            radius_px,
            zoom: self.zoom.clamp(1.2, 6.0),
            border_px: self.border_px(),
        }
    }
}

impl CanvasToolPlugin for LoupePlugin {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: "builtin.loupe",
            shortcut: 'Z',
            group: ToolGroup::Draw,
        }
    }

    fn handle_event(&mut self, event: ToolEvent) -> ToolOutput {
        match event {
            ToolEvent::PointerDown { pos, .. } => {
                let r = self.radius_px();
                self.center = Some(pos);
                self.active_radius_px = r;
                ToolOutput::Preview(vec![self.build_primitive(pos, r)])
            }
            ToolEvent::PointerMove { pos, .. } => {
                let Some(center) = self.center else {
                    return ToolOutput::None;
                };
                let dist = (pos.x - center.x).hypot(pos.y - center.y);
                let s = self.scale.max(1.0);
                let radius_px = if dist >= 10.0 * s {
                    dist.clamp(24.0 * s, 180.0 * s)
                } else {
                    self.radius_px()
                };
                self.active_radius_px = radius_px;
                ToolOutput::Preview(vec![self.build_primitive(center, radius_px)])
            }
            ToolEvent::PointerUp { pos, .. } => {
                let Some(center) = self.center.take() else {
                    return ToolOutput::None;
                };
                let dist = (pos.x - center.x).hypot(pos.y - center.y);
                let s = self.scale.max(1.0);
                let radius_px = if dist >= 10.0 * s {
                    let clamped = dist.clamp(24.0 * s, 180.0 * s);
                    self.radius_pt = (clamped / s).clamp(24.0, 160.0);
                    clamped
                } else {
                    self.active_radius_px.max(20.0)
                };
                ToolOutput::Commit(AnnotationOp {
                    tool_id: "builtin.loupe",
                    primitives: vec![self.build_primitive(center, radius_px)],
                })
            }
            ToolEvent::Cancel => {
                self.reset();
                ToolOutput::Discard
            }
        }
    }

    fn reset(&mut self) {
        self.center = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::Modifiers;

    #[test]
    fn loupe_places_and_commits_primitive() {
        let mut loupe = LoupePlugin {
            scale: 2.0,
            ..LoupePlugin::default()
        };
        let down = loupe.handle_event(ToolEvent::PointerDown {
            pos: CanvasLocalPt { x: 100.0, y: 120.0 },
            modifiers: Modifiers::default(),
        });
        assert!(matches!(down, ToolOutput::Preview(_)));

        let up = loupe.handle_event(ToolEvent::PointerUp {
            pos: CanvasLocalPt { x: 160.0, y: 120.0 },
            modifiers: Modifiers::default(),
        });
        match up {
            ToolOutput::Commit(op) => match &op.primitives[0] {
                DrawPrimitive::MagnifierLoupe {
                    center,
                    sample_center,
                    radius_px,
                    zoom,
                    border_px,
                } => {
                    assert_eq!(center.x, 100.0);
                    assert_eq!(sample_center.x, 100.0);
                    assert!((*radius_px - 60.0).abs() < 1e-3);
                    assert!(*zoom > 2.0);
                    assert!(*border_px > 2.0);
                }
                _ => panic!("expected MagnifierLoupe"),
            },
            _ => panic!("expected Commit"),
        }
    }
}
