use std::f32::consts::FRAC_PI_4;

use crate::coords::CanvasLocalPt;
use crate::plugin::{
    ARROW_PALETTE, AnnotationOp, CanvasToolPlugin, DrawPrimitive, StickerKind, ToolEvent,
    ToolGroup, ToolMeta, ToolOutput,
};

#[derive(Debug, Clone)]
pub struct StickerPlugin {
    pub kind: StickerKind,
    pub color: [u8; 4],
    pub size_pt: f32,
    pub scale: f32,
    /// `true`: 带方向指针三角的模切圈点贴图 (支持拖拽直接瞄准箭头朝向); `false`: 纯圆徽章贴纸.
    pub pointer_mode: bool,
    center: Option<CanvasLocalPt>,
    active_size_px: f32,
    active_pointer_angle: Option<f32>,
}

impl Default for StickerPlugin {
    fn default() -> Self {
        Self {
            kind: StickerKind::Cross,
            color: ARROW_PALETTE[0],
            size_pt: 44.0,
            scale: 1.0,
            pointer_mode: true,
            center: None,
            active_size_px: 44.0,
            active_pointer_angle: Some(-FRAC_PI_4),
        }
    }
}

impl StickerPlugin {
    #[must_use]
    pub fn size_px(&self) -> f32 {
        (self.size_pt * self.scale.max(1.0)).clamp(24.0, 180.0)
    }

    fn build_primitive(
        &self,
        center: CanvasLocalPt,
        size_px: f32,
        pointer_angle: Option<f32>,
    ) -> DrawPrimitive {
        DrawPrimitive::CalloutSticker {
            center,
            size_px,
            kind: self.kind,
            color: self.color,
            pointer_angle,
        }
    }
}

impl CanvasToolPlugin for StickerPlugin {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: "builtin.sticker",
            shortcut: 'K',
            group: ToolGroup::Draw,
        }
    }

    fn handle_event(&mut self, event: ToolEvent) -> ToolOutput {
        match event {
            ToolEvent::PointerDown { pos, .. } => {
                let sz = self.size_px();
                self.center = Some(pos);
                self.active_size_px = sz;
                self.active_pointer_angle = if self.pointer_mode {
                    Some(-FRAC_PI_4)
                } else {
                    None
                };
                ToolOutput::Preview(vec![self.build_primitive(
                    pos,
                    sz,
                    self.active_pointer_angle,
                )])
            }
            ToolEvent::PointerMove { pos, .. } => {
                let Some(center) = self.center else {
                    return ToolOutput::None;
                };
                let dx = pos.x - center.x;
                let dy = pos.y - center.y;
                let dist = dx.hypot(dy);
                let s = self.scale.max(1.0);
                if self.pointer_mode {
                    let ang = if dist >= 8.0 * s {
                        dy.atan2(dx)
                    } else {
                        -FRAC_PI_4
                    };
                    self.active_pointer_angle = Some(ang);
                    ToolOutput::Preview(vec![self.build_primitive(
                        center,
                        self.active_size_px,
                        Some(ang),
                    )])
                } else {
                    let size_px = if dist >= 8.0 * s {
                        (dist * 2.0).clamp(26.0 * s, 140.0 * s)
                    } else {
                        self.size_px()
                    };
                    self.active_size_px = size_px;
                    ToolOutput::Preview(vec![self.build_primitive(center, size_px, None)])
                }
            }
            ToolEvent::PointerUp { pos, .. } => {
                let Some(center) = self.center.take() else {
                    return ToolOutput::None;
                };
                let dx = pos.x - center.x;
                let dy = pos.y - center.y;
                let dist = dx.hypot(dy);
                let s = self.scale.max(1.0);
                if self.pointer_mode {
                    let ang = if dist >= 8.0 * s {
                        dy.atan2(dx)
                    } else {
                        self.active_pointer_angle.unwrap_or(-FRAC_PI_4)
                    };
                    ToolOutput::Commit(AnnotationOp {
                        tool_id: "builtin.sticker",
                        primitives: vec![self.build_primitive(
                            center,
                            self.active_size_px.max(24.0),
                            Some(ang),
                        )],
                    })
                } else {
                    let size_px = if dist >= 8.0 * s {
                        let clamped = (dist * 2.0).clamp(26.0 * s, 140.0 * s);
                        self.size_pt = (clamped / s).clamp(24.0, 120.0);
                        clamped
                    } else {
                        self.active_size_px.max(24.0)
                    };
                    ToolOutput::Commit(AnnotationOp {
                        tool_id: "builtin.sticker",
                        primitives: vec![self.build_primitive(center, size_px, None)],
                    })
                }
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
