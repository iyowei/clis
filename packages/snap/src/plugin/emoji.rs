use crate::coords::CanvasLocalPt;
use crate::plugin::{
    AnnotationOp, CanvasToolPlugin, DrawPrimitive, ToolEvent, ToolGroup, ToolMeta, ToolOutput,
};

pub const EMOJI_PICKER_COLS: usize = 8;
pub const EMOJI_PICKER_VISIBLE_ROWS: usize = 6;

pub const EMOJI_GROUPS: [emojis::Group; 9] = [
    emojis::Group::SmileysAndEmotion,
    emojis::Group::PeopleAndBody,
    emojis::Group::AnimalsAndNature,
    emojis::Group::FoodAndDrink,
    emojis::Group::TravelAndPlaces,
    emojis::Group::Activities,
    emojis::Group::Objects,
    emojis::Group::Symbols,
    emojis::Group::Flags,
];

#[derive(Debug, Clone)]
pub struct EmojiPlugin {
    pub selected_emoji: String,
    pub size_pt: f32,
    pub scale: f32,
    center: Option<CanvasLocalPt>,
    active_size_px: f32,
}

impl Default for EmojiPlugin {
    fn default() -> Self {
        Self {
            selected_emoji: "🔥".to_string(),
            size_pt: 44.0,
            scale: 1.0,
            center: None,
            active_size_px: 44.0,
        }
    }
}

impl EmojiPlugin {
    #[must_use]
    pub fn size_px(&self) -> f32 {
        (self.size_pt * self.scale.max(1.0)).clamp(24.0, 180.0)
    }

    fn build_primitive(&self, center: CanvasLocalPt, size_px: f32) -> DrawPrimitive {
        DrawPrimitive::EmojiSticker {
            center,
            size_px,
            emoji: self.selected_emoji.clone(),
        }
    }
}

fn chinese_emoji_search_keywords(query: &str) -> Vec<&'static str> {
    const MAP: &[(&str, &[&str])] = &[
        ("笑", &["grin", "smile", "laugh", "joy", "haha"]),
        ("哭", &["cry", "sob", "tear", "sad"]),
        ("心", &["heart", "love"]),
        ("爱", &["love", "heart", "kiss"]),
        ("火", &["fire", "flame", "hot"]),
        ("赞", &["thumbs", "+1", "clap", "ok"]),
        ("手", &["hand", "wave", "finger", "clap"]),
        ("猫", &["cat", "kitty", "neko"]),
        ("狗", &["dog", "puppy"]),
        ("吃", &["food", "eat", "rice", "noodle", "burger"]),
        ("咖啡", &["coffee", "cafe"]),
        ("茶", &["tea", "matcha"]),
        ("星", &["star", "sparkle"]),
        ("勾", &["check", "mark", "done"]),
        ("对", &["check", "correct", "ok"]),
        ("叉", &["cross", "cancel", "no"]),
        ("错", &["cross", "wrong", "no"]),
        ("警", &["warning", "alert", "siren"]),
        ("箭", &["arrow"]),
        ("旗", &["flag"]),
        ("庆", &["party", "tada", "confetti"]),
        ("祝", &["party", "tada", "sparkle"]),
        ("灯", &["bulb", "light", "idea"]),
        ("眼", &["eye", "look"]),
        ("电", &["zap", "lightning", "electric"]),
        ("标", &["dart", "target", "bookmark", "pin"]),
        ("图钉", &["pushpin", "pin"]),
        ("太阳", &["sun", "sunny"]),
        ("云", &["cloud"]),
        ("花", &["flower", "blossom", "rose"]),
        ("树", &["tree", "plant"]),
        ("车", &["car", "bus", "train"]),
        ("飞机", &["airplane", "plane"]),
        ("火箭", &["rocket", "launch"]),
        ("书", &["book", "note"]),
        ("钱", &["money", "dollar", "coin"]),
        ("锁", &["lock", "key"]),
        ("电脑", &["computer", "laptop", "desktop"]),
        ("手机", &["phone", "mobile"]),
        ("音乐", &["music", "note", "song"]),
        ("雪", &["snow", "cold"]),
        ("雨", &["rain", "umbrella"]),
        ("鬼", &["ghost"]),
        ("礼", &["gift", "present"]),
        ("奖", &["trophy", "medal", "1st"]),
        ("钟", &["clock", "alarm", "time"]),
        ("地球", &["globe", "earth", "world"]),
        ("棒", &["thumbs", "100", "muscle"]),
        ("加油", &["muscle", "fire", "fist"]),
        ("思考", &["thinking", "hmm"]),
        ("汗", &["sweat"]),
        ("怒", &["angry", "rage"]),
        ("惊", &["astonished", "shock", "scream"]),
        ("困", &["sleep", "tired"]),
        ("好", &["good", "ok", "thumbs"]),
        ("坏", &["bad", "-1"]),
        ("牛", &["cow", "ox"]),
        ("龙", &["dragon"]),
        ("兔", &["rabbit", "bunny"]),
    ];
    let mut out = Vec::new();
    for &(zh, en_list) in MAP {
        if query.contains(zh) {
            out.extend_from_slice(en_list);
        }
    }
    out
}

#[inline]
fn contains_ascii_ci(haystack: &str, needle_lower: &str) -> bool {
    let hb = haystack.as_bytes();
    let nb = needle_lower.as_bytes();
    if nb.is_empty() {
        return true;
    }
    if nb.len() > hb.len() {
        return false;
    }
    hb.windows(nb.len()).any(|win| {
        win.iter()
            .zip(nb.iter())
            .all(|(&a, &b)| a.to_ascii_lowercase() == b)
    })
}

/// 按当前分类标签 (空搜索词) 或中英文模糊关键词过滤官方 Unicode Emoji 全集 (零逐项 String 堆分配).
#[must_use]
pub fn filter_unicode_emojis(group_idx: usize, query: &str) -> Vec<&'static emojis::Emoji> {
    let clean = query.trim();
    if clean.is_empty() {
        let group = EMOJI_GROUPS[group_idx.min(EMOJI_GROUPS.len() - 1)];
        return emojis::iter().filter(|e| e.group() == group).collect();
    }
    let lower = clean.to_ascii_lowercase();
    let aliases = chinese_emoji_search_keywords(clean);
    emojis::iter()
        .filter(|e| {
            if e.as_str() == clean || e.as_str().contains(clean) {
                return true;
            }
            let name = e.name();
            if contains_ascii_ci(name, &lower)
                || e.shortcodes().any(|sc| contains_ascii_ci(sc, &lower))
            {
                return true;
            }
            aliases.iter().any(|kw| {
                contains_ascii_ci(name, kw) || e.shortcodes().any(|sc| contains_ascii_ci(sc, kw))
            })
        })
        .collect()
}

impl CanvasToolPlugin for EmojiPlugin {
    fn meta(&self) -> ToolMeta {
        ToolMeta {
            id: "builtin.emoji",
            shortcut: 'E',
            group: ToolGroup::Draw,
        }
    }

    fn handle_event(&mut self, event: ToolEvent) -> ToolOutput {
        match event {
            ToolEvent::PointerDown { pos, .. } => {
                let sz = self.size_px();
                self.center = Some(pos);
                self.active_size_px = sz;
                ToolOutput::Preview(vec![self.build_primitive(pos, sz)])
            }
            ToolEvent::PointerMove { pos, .. } => {
                let Some(center) = self.center else {
                    return ToolOutput::None;
                };
                let dist = (pos.x - center.x).hypot(pos.y - center.y);
                let s = self.scale.max(1.0);
                let size_px = if dist >= 8.0 * s {
                    (dist * 2.0).clamp(26.0 * s, 140.0 * s)
                } else {
                    self.size_px()
                };
                self.active_size_px = size_px;
                ToolOutput::Preview(vec![self.build_primitive(center, size_px)])
            }
            ToolEvent::PointerUp { pos, .. } => {
                let Some(center) = self.center.take() else {
                    return ToolOutput::None;
                };
                let dist = (pos.x - center.x).hypot(pos.y - center.y);
                let s = self.scale.max(1.0);
                let size_px = if dist >= 8.0 * s {
                    let clamped = (dist * 2.0).clamp(26.0 * s, 140.0 * s);
                    self.size_pt = (clamped / s).clamp(24.0, 120.0);
                    clamped
                } else {
                    self.active_size_px.max(24.0)
                };
                ToolOutput::Commit(AnnotationOp {
                    tool_id: "builtin.emoji",
                    primitives: vec![self.build_primitive(center, size_px)],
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

    #[test]
    fn emoji_picker_lists_all_nine_unicode_groups_and_searches() {
        let mut total = 0usize;
        for g_idx in 0..EMOJI_GROUPS.len() {
            let group_emojis = filter_unicode_emojis(g_idx, "");
            assert!(
                !group_emojis.is_empty(),
                "group {g_idx} should not be empty"
            );
            total += group_emojis.len();
        }
        assert!(total > 1500, "expected full unicode emoji set, got {total}");
        let fires = filter_unicode_emojis(0, "火");
        assert!(fires.iter().any(|e| e.as_str() == "🔥"));
        let smiles = filter_unicode_emojis(0, "grin");
        assert!(!smiles.is_empty());
    }
}
