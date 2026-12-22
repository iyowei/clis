//! Terminal UI primitives aligned with `fan-cli` visual design:
//! capsule header, East-Asian display-width alignment, gradient gauges,
//! control-sequence sanitization, and Levenshtein command suggestions.

use std::env;
use std::io::IsTerminal;

use unicode_width::UnicodeWidthStr;

pub const UI_WIDTH: usize = 72;
pub const HELP_RULE_WIDTH: usize = 76;

#[must_use]
pub fn stderr_allows_color() -> bool {
    if env::var_os("NO_COLOR").is_some() {
        return false;
    }
    if let Ok(term) = env::var("TERM")
        && term.trim().eq_ignore_ascii_case("dumb")
    {
        return false;
    }
    std::io::stderr().is_terminal()
}

#[must_use]
pub fn hint_line(text: &str, color: bool) -> String {
    format!("    {} {}", paint("→", "2", color), paint(text, "2", color))
}

#[must_use]
pub fn format_error_block(message: &str, color: bool, hint: Option<&str>) -> String {
    let safe_msg = sanitize_cli_text(message);
    let head = if color {
        format!("  {} {safe_msg}", paint("✗", "1;31", true))
    } else {
        safe_msg
    };
    match hint.map(sanitize_cli_text).filter(|h| !h.is_empty()) {
        Some(safe_hint) => {
            if color {
                format!("\n{head}\n{}\n", hint_line(&safe_hint, true))
            } else {
                format!("{head}\n  -> {safe_hint}")
            }
        }
        None => {
            if color {
                format!("\n{head}\n")
            } else {
                head
            }
        }
    }
}

#[must_use]
pub fn paint(text: &str, sgr: &str, color: bool) -> String {
    if !color || sgr.is_empty() {
        return text.to_string();
    }
    format!("\x1b[{sgr}m{text}\x1b[0m")
}

#[must_use]
pub fn display_width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

#[must_use]
pub fn pad_end_display(text: &str, width: usize) -> String {
    let w = display_width(text);
    if w >= width {
        text.to_string()
    } else {
        format!("{text}{}", " ".repeat(width - w))
    }
}

#[must_use]
pub fn sanitize_cli_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for ch in chars.by_ref() {
                        if ('@'..='~').contains(&ch) {
                            break;
                        }
                    }
                    continue;
                }
                Some(']') => {
                    chars.next();
                    while let Some(ch) = chars.next() {
                        if ch == '\x07' {
                            break;
                        }
                        if ch == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                    continue;
                }
                _ => continue,
            }
        }
        let cp = c as u32;
        if cp < 0x20 || (0x7f..=0x9f).contains(&cp) {
            if c == '\t' || c == '\n' {
                out.push(' ');
            }
            continue;
        }
        if matches!(cp, 0x202a..=0x202e | 0x2066..=0x2069 | 0x200e | 0x200f) {
            continue;
        }
        out.push(c);
    }
    out
}

#[must_use]
pub fn capsule(color: bool) -> String {
    if color {
        "\x1b[1;30;46m ▍ MECH \x1b[0m".to_string()
    } else {
        "▍ MECH ".to_string()
    }
}

#[must_use]
pub fn header_lines(
    title: &str,
    right_plain: &str,
    right_styled: Option<&str>,
    color: bool,
) -> Vec<String> {
    let cap_plain = "▍ MECH ";
    let left_plain = format!("{cap_plain}  {title}");
    let left_styled = format!("{}  {}", capsule(color), paint(title, "1", color));
    let used = 2 + display_width(&left_plain) + display_width(right_plain);
    let gap = if right_plain.is_empty() {
        0
    } else {
        UI_WIDTH.saturating_sub(used).max(2)
    };
    let line = if right_plain.is_empty() {
        format!("  {left_styled}")
    } else {
        let r = right_styled.unwrap_or(right_plain);
        format!("  {left_styled}{}{r}", " ".repeat(gap))
    };
    vec![String::new(), line, String::new()]
}

#[must_use]
pub fn kv_line(label: &str, value: &str, label_width: usize, color: bool) -> String {
    let lbl = paint(&pad_end_display(label, label_width), "2", color);
    format!("  {lbl}  {value}")
}

#[must_use]
pub fn ok_line(text: &str, color: bool) -> String {
    format!("  {} {text}", paint("✓", "32", color))
}

#[must_use]
pub fn warn_line(text: &str, color: bool) -> String {
    format!("  {} {text}", paint("!", "33", color))
}

#[must_use]
pub fn neutral_line(text: &str, color: bool) -> String {
    format!("  {} {}", paint("░", "2", color), paint(text, "2", color))
}

#[must_use]
pub fn gauge_bar(ratio: f64, width: usize, color: bool) -> String {
    let clamped = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let filled = ((clamped * width as f64).round() as usize).min(width);
    let mut out = String::new();
    for i in 0..width {
        if i < filled {
            if color {
                let t = if width > 1 {
                    (i as f64) / ((width - 1) as f64)
                } else {
                    0.0
                };
                let (r, g, b) = if t < 0.55 {
                    let k = t / 0.55;
                    (
                        (56.0 + k * 190.0) as u8,
                        (189.0 + k * 11.0) as u8,
                        (248.0 - k * 210.0) as u8,
                    )
                } else {
                    let k = (t - 0.55) / 0.45;
                    (
                        (246.0 - k * 7.0) as u8,
                        (200.0 - k * 132.0) as u8,
                        (38.0 + k * 30.0) as u8,
                    )
                };
                out.push_str(&format!("\x1b[38;2;{r};{g};{b}m◼\x1b[0m"));
            } else {
                out.push('◼');
            }
        } else if color {
            out.push_str("\x1b[2m▪\x1b[0m");
        } else {
            out.push('▪');
        }
    }
    out
}

#[must_use]
pub fn suggest_command<'a>(input: &str, candidates: &[&'a str]) -> Option<&'a str> {
    let needle = input.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return None;
    }
    if needle.len() >= 3
        && let Some(&pref) = candidates
            .iter()
            .find(|&&c| c.starts_with(&needle) || needle.starts_with(c))
    {
        return Some(pref);
    }
    let mut best: Option<(&'a str, usize)> = None;
    for &cand in candidates {
        let d = levenshtein(&needle, cand);
        if d <= 2 && best.is_none_or(|(_, bd)| d < bd) {
            best = Some((cand, d));
        }
    }
    best.map(|(c, _)| c)
}

fn levenshtein(a: &str, b: &str) -> usize {
    let av: Vec<char> = a.chars().collect();
    let bv: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=bv.len()).collect();
    let mut curr = vec![0usize; bv.len() + 1];
    for (i, &ac) in av.iter().enumerate() {
        curr[0] = i + 1;
        for (j, &bc) in bv.iter().enumerate() {
            let cost = usize::from(ac != bc);
            curr[j + 1] = (prev[j + 1] + 1).min(curr[j] + 1).min(prev[j] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[bv.len()]
}
