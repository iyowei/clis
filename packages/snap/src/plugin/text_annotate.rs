use crate::coords::CanvasLocalPt;
use crate::plugin::{
    ARROW_PALETTE, CanvasToolPlugin, DrawPrimitive, TEXT_FONT_SIZES, ToolEvent, ToolGroup,
    ToolMeta, ToolOutput,
};

#[derive(Debug, Clone)]
pub struct TextAnnotatePlugin {
    pub color: [u8; 4],
    pub font_pt: f32,
    pub scale: f32,
}

impl Default for TextAnnotatePlugin {
    fn default() -> Self {
        Self {
            color: ARROW_PALETTE[0],
            font_pt: TEXT_FONT_SIZES[1],
            scale: 1.0,
        }
    }
}

impl TextAnnotatePlugin {
    #[must_use]
    pub fn font_px(&self) -> f32 {
        (self.font_pt * self.scale.max(1.0)).clamp(12.0, 128.0)
    }

    #[must_use]
    pub fn build_primitive(&self, pos: CanvasLocalPt, text: String) -> DrawPrimitive {
        DrawPrimitive::TextSticker {
            pos,
            text,
            color: self.color,
            font_px: self.font_px(),
        }
    }
}

impl CanvasToolPlugin for TextAnnotatePlugin {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: "builtin.text",
            shortcut: 'T',
            group: ToolGroup::Draw,
        }
    }

    fn handle_event(&mut self, _event: ToolEvent) -> ToolOutput {
        // 文字标注由 overlay 维护内联输入焦点与光标编辑提交
        ToolOutput::None
    }

    fn reset(&mut self) {}
}
