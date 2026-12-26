use crate::coords::CanvasLocalPt;
use crate::plugin::{
    ARROW_PALETTE, CanvasToolPlugin, DrawPrimitive, TEXT_FONT_SIZES, TextStyle, ToolEvent,
    ToolGroup, ToolMeta, ToolOutput,
};

#[derive(Debug, Clone)]
pub struct TextAnnotatePlugin {
    pub color: [u8; 4],
    pub font_pt: f32,
    pub scale: f32,
    pub style: TextStyle,
}

impl Default for TextAnnotatePlugin {
    fn default() -> Self {
        Self {
            // 默认炭黑圆角标签底板配纯白文字, 切回贴纸模式仍可自由改色
            color: ARROW_PALETTE[5],
            font_pt: TEXT_FONT_SIZES[1],
            scale: 1.0,
            style: TextStyle::Badge,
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
            style: self.style,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_annotate_defaults_to_badge_carbon_ink_and_builds_styled_primitive() {
        let mut plugin = TextAnnotatePlugin::default();
        assert_eq!(plugin.style, TextStyle::Badge);
        assert_eq!(plugin.color, ARROW_PALETTE[5]);
        let badge = plugin.build_primitive(CanvasLocalPt { x: 10.0, y: 20.0 }, "已通过验收".into());
        assert!(matches!(
            badge,
            DrawPrimitive::TextSticker {
                style: TextStyle::Badge,
                color,
                ..
            } if color == ARROW_PALETTE[5]
        ));
        plugin.style = TextStyle::Sticker;
        let sticker = plugin.build_primitive(CanvasLocalPt { x: 10.0, y: 20.0 }, "Hi".into());
        assert!(matches!(
            sticker,
            DrawPrimitive::TextSticker {
                style: TextStyle::Sticker,
                ..
            }
        ));
    }
}
