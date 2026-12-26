use super::*;

pub(super) fn is_backspace_key(key_ev: &winit::event::KeyEvent) -> bool {
    matches!(key_ev.logical_key, Key::Named(NamedKey::Backspace))
        || matches!(key_ev.physical_key, PhysicalKey::Code(KeyCode::Backspace))
}

pub(super) fn is_forward_delete_key(key_ev: &winit::event::KeyEvent) -> bool {
    matches!(key_ev.logical_key, Key::Named(NamedKey::Delete))
        || matches!(key_ev.physical_key, PhysicalKey::Code(KeyCode::Delete))
}

pub(super) fn is_delete_key(key_ev: &winit::event::KeyEvent) -> bool {
    is_backspace_key(key_ev) || is_forward_delete_key(key_ev)
}

pub(super) fn compose_text_with_preedit(text: &str, cursor: usize, preedit: &str) -> String {
    if preedit.is_empty() {
        return text.to_string();
    }
    let cur = clamp_char_boundary(text, cursor);
    let mut out = String::with_capacity(text.len() + preedit.len());
    out.push_str(&text[..cur]);
    out.push_str(preedit);
    out.push_str(&text[cur..]);
    out
}

/// 将编辑中文字左上角坐标夹紧在选区画布内, 确保占位提示、标签底板、光标与输入文本不越过虚线选区框线被裁切.
#[allow(clippy::too_many_arguments)]
pub(super) fn clamp_text_pos_in_canvas(
    pos: CanvasLocalPt,
    text: &str,
    cursor: usize,
    preedit: &str,
    placeholder: &str,
    font_px: f32,
    style: TextStyle,
    canvas_w: f32,
    canvas_h: f32,
    scale: f32,
) -> CanvasLocalPt {
    let s = scale.max(1.0);
    let (pad_x, pad_y) = match style {
        TextStyle::Badge => {
            let (bx, by) = text_badge_padding(font_px);
            let (ex, ey) = text_edit_box_padding(font_px);
            (bx.max(ex), by.max(ey))
        }
        TextStyle::Sticker => text_edit_box_padding(font_px),
    };
    let margin_x = (pad_x + 4.0 * s).min(canvas_w * 0.25).max(0.0);
    let margin_y = (pad_y + 4.0 * s).min(canvas_h * 0.25).max(0.0);
    let combined = compose_text_with_preedit(text, cursor, preedit);
    let measure_str = if combined.is_empty() {
        placeholder
    } else {
        combined.as_str()
    };
    let (content_w, content_h) = if measure_str.is_empty() {
        (4.0 * s, (font_px * 1.24).max(16.0))
    } else {
        let (w, h) = measure_text_sticker_styled(measure_str, font_px, style);
        (w + 8.0 * s, h)
    };
    let max_x = (canvas_w - content_w - margin_x).max(margin_x);
    let max_y = (canvas_h - content_h - margin_y).max(margin_y);
    CanvasLocalPt {
        x: pos.x.clamp(margin_x, max_x),
        y: pos.y.clamp(margin_y, max_y),
    }
}

/// 跨工具统一元素命中检测纯函数 (按顶层到底层优先前景元素, 再回退高亮框边框/全区).
pub(super) fn hit_test_interactive_items(
    items: &[crate::scene::AnnotationItem],
    local_pt: CanvasLocalPt,
    tol: f32,
    marker_tight_tol: f32,
    editing_id: Option<u64>,
    skip_mosaic_brush_stroke: bool,
    highlight_full_area: bool,
) -> Option<u64> {
    if let Some(it) = items.iter().rev().find(|it| {
        if editing_id == Some(it.id) {
            return false;
        }
        if matches!(it.primitive, DrawPrimitive::SpotlightHighlight { .. }) {
            return false;
        }
        if skip_mosaic_brush_stroke && matches!(it.primitive, DrawPrimitive::PixelateStroke { .. })
        {
            return false;
        }
        let item_tol = if matches!(it.primitive, DrawPrimitive::MarkerStroke { .. }) {
            marker_tight_tol
        } else {
            tol
        };
        it.primitive.hit_test(local_pt, item_tol)
    }) {
        return Some(it.id);
    }

    items
        .iter()
        .rev()
        .find(|it| {
            let DrawPrimitive::SpotlightHighlight { x, y, w, h, .. } = it.primitive else {
                return false;
            };
            if highlight_full_area || w < 48.0 || h < 48.0 {
                return it.primitive.hit_test(local_pt, tol);
            }
            let reach = tol.max(10.0);
            let outer = local_pt.x >= x - reach
                && local_pt.x <= x + w + reach
                && local_pt.y >= y - reach
                && local_pt.y <= y + h + reach;
            let inner = local_pt.x >= x + reach
                && local_pt.x <= x + w - reach
                && local_pt.y >= y + reach
                && local_pt.y <= y + h - reach;
            outer && !inner
        })
        .map(|it| it.id)
}

/// 在光标字节偏移处插入文本 (按字符上限截断, 过滤控制字符与 macOS PUA 功能键码点).
pub(super) fn insert_text_at_cursor(
    text: &mut String,
    cursor: &mut usize,
    raw: &str,
    max_chars: usize,
    allow_newline: bool,
) -> bool {
    let cur = clamp_char_boundary(text, *cursor);
    *cursor = cur;
    let mut existing = text.chars().count();
    let mut buf = String::new();
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if existing >= max_chars {
            break;
        }
        let normalized = if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                let _ = chars.next();
            }
            if allow_newline { '\n' } else { continue }
        } else {
            ch
        };
        let is_pua_fn = ('\u{F700}'..='\u{F8FF}').contains(&normalized);
        if (!normalized.is_control() && !is_pua_fn) || (allow_newline && normalized == '\n') {
            buf.push(normalized);
            existing += 1;
        }
    }
    if buf.is_empty() {
        return false;
    }
    text.insert_str(cur, &buf);
    *cursor = cur + buf.len();
    true
}

/// 在光标处执行向左退格: 普通退格删前 1 个字符, `Cmd+Backspace` 删除当前行内光标前内容 (若在行首则删前一个换行符).
pub(super) fn backspace_at_cursor(text: &mut String, cursor: &mut usize, cmd: bool) -> bool {
    let cur = clamp_char_boundary(text, *cursor);
    *cursor = cur;
    if cur == 0 {
        return false;
    }
    if cmd {
        let line_start = text[..cur].rfind('\n').map_or(0, |nl| nl + 1);
        let del_start = if line_start < cur {
            line_start
        } else {
            cur - 1
        };
        text.drain(del_start..cur);
        *cursor = del_start;
        return true;
    }
    let Some((prev_idx, _)) = text[..cur].char_indices().next_back() else {
        return false;
    };
    text.drain(prev_idx..cur);
    *cursor = prev_idx;
    true
}

/// 在光标处执行向前删除 (`Fn+Delete`): 删除光标右侧 1 个字符.
pub(super) fn delete_forward_at_cursor(text: &mut String, cursor: &mut usize) -> bool {
    let cur = clamp_char_boundary(text, *cursor);
    *cursor = cur;
    let Some(ch) = text[cur..].chars().next() else {
        return false;
    };
    text.drain(cur..(cur + ch.len_utf8()));
    true
}

pub(super) fn char_jump_class(ch: char) -> u8 {
    if ch == '\n' {
        0
    } else if ch.is_whitespace() {
        1
    } else if ch.is_ascii_alphanumeric() || ch == '_' {
        2
    } else if ch.is_ascii_punctuation() {
        3
    } else {
        4
    }
}

/// 水平移动光标: 普通按字符, `word_jump` (`Option`) 按词类边界, `line_edge` (`Cmd` / `Home` / `End`) 跳当前行首/行尾.
pub(super) fn move_cursor_horizontal(
    text: &str,
    cursor: &mut usize,
    right: bool,
    line_edge: bool,
    word_jump: bool,
) -> bool {
    let cur = clamp_char_boundary(text, *cursor);
    let next = if line_edge {
        if right {
            text[cur..].find('\n').map_or(text.len(), |off| cur + off)
        } else {
            text[..cur].rfind('\n').map_or(0, |nl| nl + 1)
        }
    } else if word_jump {
        if right {
            let mut pos = cur;
            while let Some(ch) = text[pos..].chars().next() {
                if ch == '\n' {
                    if pos == cur {
                        pos += 1;
                    }
                    break;
                }
                if ch.is_whitespace() {
                    pos += ch.len_utf8();
                } else {
                    break;
                }
            }
            if let Some(first) = text[pos..].chars().next()
                && first != '\n'
            {
                let cls = char_jump_class(first);
                while let Some(ch) = text[pos..].chars().next() {
                    if char_jump_class(ch) != cls {
                        break;
                    }
                    pos += ch.len_utf8();
                }
            }
            pos
        } else {
            let mut pos = cur;
            while let Some((idx, ch)) = text[..pos].char_indices().next_back() {
                if ch == '\n' {
                    if pos == cur {
                        pos = idx;
                    }
                    break;
                }
                if ch.is_whitespace() {
                    pos = idx;
                } else {
                    break;
                }
            }
            if let Some((_, last)) = text[..pos].char_indices().next_back()
                && last != '\n'
            {
                let cls = char_jump_class(last);
                while let Some((idx, ch)) = text[..pos].char_indices().next_back() {
                    if char_jump_class(ch) != cls {
                        break;
                    }
                    pos = idx;
                }
            }
            pos
        }
    } else if right {
        text[cur..]
            .chars()
            .next()
            .map_or(text.len(), |ch| cur + ch.len_utf8())
    } else {
        text[..cur].char_indices().next_back().map_or(0, |(i, _)| i)
    };
    *cursor = next;
    next != cur
}

/// 垂直移动光标: 普通按相邻行保持视觉 X 对齐 (首行向上到文首, 末行向下到文尾), `doc_edge` (`Cmd`) 跳全文首/尾.
pub(super) fn move_cursor_vertical(
    text: &str,
    cursor: &mut usize,
    down: bool,
    font_px: f32,
    bold: bool,
    doc_edge: bool,
) -> bool {
    let cur = clamp_char_boundary(text, *cursor);
    let next = if doc_edge {
        if down { text.len() } else { 0 }
    } else {
        let cur_line = text[..cur].matches('\n').count();
        let total_lines = text.matches('\n').count() + 1;
        let line_h = (font_px * 1.24).max(16.0);
        let (cur_x, _) = text_cursor_visual_offset_styled(text, cur, font_px, bold);
        if !down {
            if cur_line == 0 {
                0
            } else {
                let target_y = ((cur_line - 1) as f32 + 0.5) * line_h;
                hit_test_text_cursor_styled(
                    text,
                    CanvasLocalPt { x: 0.0, y: 0.0 },
                    font_px,
                    CanvasLocalPt {
                        x: cur_x,
                        y: target_y,
                    },
                    bold,
                )
            }
        } else if cur_line + 1 >= total_lines {
            text.len()
        } else {
            let target_y = ((cur_line + 1) as f32 + 0.5) * line_h;
            hit_test_text_cursor_styled(
                text,
                CanvasLocalPt { x: 0.0, y: 0.0 },
                font_px,
                CanvasLocalPt {
                    x: cur_x,
                    y: target_y,
                },
                bold,
            )
        }
    };
    *cursor = next;
    next != cur
}

/// 退格删除文本内容: 普通退格删除最后一个 Unicode 标量值, `Cmd+Backspace` 删除当前行 (到上一个换行符).
pub(super) fn delete_last_line_or_char(text: &mut String, cmd: bool) -> bool {
    if text.is_empty() {
        return false;
    }
    if cmd {
        if text.ends_with('\n') {
            text.pop();
        } else if let Some(nl) = text.rfind('\n') {
            text.truncate(nl + 1);
        } else {
            text.clear();
        }
        return true;
    }
    text.pop().is_some()
}

pub(super) fn hit_test_selection_handle(
    rect: PhysicalRect,
    pos: PhysicalPx,
    scale: f64,
) -> Option<HandleKind> {
    for (kind, hbox) in selection_handles(rect, scale) {
        if hbox.contains(pos) {
            return Some(kind);
        }
    }
    let reach = (5.5 * scale.clamp(1.0, 3.0)).round() as i32;
    let x1 = rect.x;
    let y1 = rect.y;
    let x2 = rect.x + i32::try_from(rect.w).unwrap_or(0);
    let y2 = rect.y + i32::try_from(rect.h).unwrap_or(0);

    if pos.x >= x1 && pos.x <= x2 {
        if (pos.y - y1).abs() <= reach {
            return Some(HandleKind::Top);
        }
        if (pos.y - y2).abs() <= reach {
            return Some(HandleKind::Bottom);
        }
    }
    if pos.y >= y1 && pos.y <= y2 {
        if (pos.x - x1).abs() <= reach {
            return Some(HandleKind::Left);
        }
        if (pos.x - x2).abs() <= reach {
            return Some(HandleKind::Right);
        }
    }
    None
}

pub(super) fn handle_edge_focus_px(
    rect: PhysicalRect,
    handle: HandleKind,
    cursor_px: Option<PhysicalPx>,
) -> PhysicalPx {
    let x1 = rect.x;
    let y1 = rect.y;
    let x2 = (rect.x + i32::try_from(rect.w).unwrap_or(1) - 1).max(x1);
    let y2 = (rect.y + i32::try_from(rect.h).unwrap_or(1) - 1).max(y1);
    let cx = cursor_px.map_or((x1 + x2) / 2, |c| c.x).clamp(x1, x2);
    let cy = cursor_px.map_or((y1 + y2) / 2, |c| c.y).clamp(y1, y2);
    match handle {
        HandleKind::TopLeft => PhysicalPx { x: x1, y: y1 },
        HandleKind::Top => PhysicalPx { x: cx, y: y1 },
        HandleKind::TopRight => PhysicalPx { x: x2, y: y1 },
        HandleKind::Right => PhysicalPx { x: x2, y: cy },
        HandleKind::BottomRight => PhysicalPx { x: x2, y: y2 },
        HandleKind::Bottom => PhysicalPx { x: cx, y: y2 },
        HandleKind::BottomLeft => PhysicalPx { x: x1, y: y2 },
        HandleKind::Left => PhysicalPx { x: x1, y: cy },
    }
}

pub(super) fn apply_resize(
    rect: PhysicalRect,
    handle: HandleKind,
    dx: i32,
    dy: i32,
    mon_w: u32,
    mon_h: u32,
) -> PhysicalRect {
    let min_sz = 12_i32;
    let mw = i32::try_from(mon_w).unwrap_or(i32::MAX);
    let mh = i32::try_from(mon_h).unwrap_or(i32::MAX);
    let mut x1 = rect.x;
    let mut y1 = rect.y;
    let mut x2 = rect.x + i32::try_from(rect.w).unwrap_or(0);
    let mut y2 = rect.y + i32::try_from(rect.h).unwrap_or(0);

    match handle {
        HandleKind::TopLeft => {
            x1 = (x1 + dx).clamp(0, x2 - min_sz);
            y1 = (y1 + dy).clamp(0, y2 - min_sz);
        }
        HandleKind::Top => {
            y1 = (y1 + dy).clamp(0, y2 - min_sz);
        }
        HandleKind::TopRight => {
            x2 = (x2 + dx).clamp(x1 + min_sz, mw);
            y1 = (y1 + dy).clamp(0, y2 - min_sz);
        }
        HandleKind::Right => {
            x2 = (x2 + dx).clamp(x1 + min_sz, mw);
        }
        HandleKind::BottomRight => {
            x2 = (x2 + dx).clamp(x1 + min_sz, mw);
            y2 = (y2 + dy).clamp(y1 + min_sz, mh);
        }
        HandleKind::Bottom => {
            y2 = (y2 + dy).clamp(y1 + min_sz, mh);
        }
        HandleKind::BottomLeft => {
            x1 = (x1 + dx).clamp(0, x2 - min_sz);
            y2 = (y2 + dy).clamp(y1 + min_sz, mh);
        }
        HandleKind::Left => {
            x1 = (x1 + dx).clamp(0, x2 - min_sz);
        }
    }

    PhysicalRect {
        x: x1,
        y: y1,
        w: u32::try_from(x2 - x1).unwrap_or(min_sz as u32),
        h: u32::try_from(y2 - y1).unwrap_or(min_sz as u32),
    }
}
