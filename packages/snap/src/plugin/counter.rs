use crate::coords::CanvasLocalPt;
use crate::plugin::{
    ARROW_PALETTE, AnnotationOp, COUNTER_SIZES, CanvasToolPlugin, DrawPrimitive, ToolEvent,
    ToolGroup, ToolMeta, ToolOutput,
};

/// 模切序号步骤贴纸 (`builtin.counter`, 快捷键 `N`):
/// 每次落点提交自动 `+1`, 同时支持子工具栏 `-/+`、滚轮或数字键盘直输手动指定当前序号 (`1..=999`).
#[derive(Debug, Clone)]
pub struct CounterPlugin {
    pub next_number: u32,
    pub color: [u8; 4],
    pub size_pt: f32,
    pub scale: f32,
    pending_pos: Option<CanvasLocalPt>,
    digit_input_fresh: bool,
}

impl Default for CounterPlugin {
    fn default() -> Self {
        Self {
            next_number: 1,
            color: ARROW_PALETTE[1],
            size_pt: COUNTER_SIZES[1],
            scale: 1.0,
            pending_pos: None,
            digit_input_fresh: true,
        }
    }
}

impl CounterPlugin {
    #[must_use]
    pub fn radius_px(&self) -> f32 {
        (self.size_pt * 0.5 * self.scale.max(1.0)).clamp(10.0, 72.0)
    }

    pub fn set_number(&mut self, n: u32) {
        self.next_number = n.clamp(1, 999);
        self.digit_input_fresh = true;
    }

    pub fn adjust_number(&mut self, delta: i32) {
        let next = (i64::from(self.next_number) + i64::from(delta)).clamp(1, 999) as u32;
        self.next_number = next;
        self.digit_input_fresh = true;
    }

    /// 键盘连续输入数字直设当前序号 (首次覆盖, 连按拼接至多 3 位, 截断至 `1..=999`).
    pub fn push_digit(&mut self, digit: u8) {
        if digit > 9 {
            return;
        }
        if self.digit_input_fresh {
            self.next_number = u32::from(digit).max(1);
            self.digit_input_fresh = false;
        } else {
            let combined = self
                .next_number
                .saturating_mul(10)
                .saturating_add(u32::from(digit));
            self.next_number = if combined > 999 {
                u32::from(digit).max(1)
            } else {
                combined.max(1)
            };
        }
    }

    fn build_primitive_with_num(&self, center: CanvasLocalPt, number: u32) -> DrawPrimitive {
        DrawPrimitive::StepCounter {
            center,
            number: number.clamp(1, 999),
            color: self.color,
            radius_px: self.radius_px(),
        }
    }
}

impl CanvasToolPlugin for CounterPlugin {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: crate::config::BUILTIN_COUNTER,
            shortcut: 'N',
            group: ToolGroup::Draw,
        }
    }

    fn handle_event(&mut self, event: ToolEvent) -> ToolOutput {
        match event {
            ToolEvent::PointerDown { pos, .. } => {
                self.pending_pos = Some(pos);
                ToolOutput::Preview(vec![self.build_primitive_with_num(pos, self.next_number)])
            }
            ToolEvent::PointerMove { pos, .. } => {
                if self.pending_pos.is_some() {
                    self.pending_pos = Some(pos);
                    ToolOutput::Preview(vec![self.build_primitive_with_num(pos, self.next_number)])
                } else {
                    ToolOutput::None
                }
            }
            ToolEvent::PointerUp { pos, .. } => {
                if self.pending_pos.take().is_none() {
                    return ToolOutput::None;
                }
                let num = self.next_number;
                let prim = self.build_primitive_with_num(pos, num);
                self.next_number = num.saturating_add(1).min(999);
                self.digit_input_fresh = true;
                ToolOutput::Commit(AnnotationOp {
                    tool_id: crate::config::BUILTIN_COUNTER,
                    primitives: vec![prim],
                })
            }
            ToolEvent::Cancel => {
                self.pending_pos = None;
                ToolOutput::Discard
            }
        }
    }

    fn reset(&mut self) {
        self.pending_pos = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugin::Modifiers;

    #[test]
    fn counter_auto_increments_and_supports_manual_override() {
        let mut counter = CounterPlugin::default();
        assert_eq!(counter.next_number, 1);

        let pt = CanvasLocalPt { x: 80.0, y: 90.0 };
        let _ = counter.handle_event(ToolEvent::PointerDown {
            pos: pt,
            modifiers: Modifiers::default(),
        });
        let first = counter.handle_event(ToolEvent::PointerUp {
            pos: pt,
            modifiers: Modifiers::default(),
        });
        match first {
            ToolOutput::Commit(op) => match op.primitives[0] {
                DrawPrimitive::StepCounter { number, .. } => assert_eq!(number, 1),
                _ => panic!("expected StepCounter"),
            },
            _ => panic!("expected Commit"),
        }
        assert_eq!(counter.next_number, 2);

        counter.push_digit(1);
        counter.push_digit(4);
        assert_eq!(counter.next_number, 14);
        counter.adjust_number(-2);
        assert_eq!(counter.next_number, 12);

        let _ = counter.handle_event(ToolEvent::PointerDown {
            pos: pt,
            modifiers: Modifiers::default(),
        });
        let manual = counter.handle_event(ToolEvent::PointerUp {
            pos: pt,
            modifiers: Modifiers::default(),
        });
        match manual {
            ToolOutput::Commit(op) => match op.primitives[0] {
                DrawPrimitive::StepCounter { number, .. } => assert_eq!(number, 12),
                _ => panic!("expected StepCounter"),
            },
            _ => panic!("expected Commit"),
        }
        assert_eq!(counter.next_number, 13);
    }
}
