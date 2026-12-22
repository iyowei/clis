//! Apple HIG terminal design system for `m3f` (mirroring `fan-cli` & `@iyowei/cli-i18n`).
//!
//! Guarantees:
//! - Zero ANSI escape sequences when `color == false` (`NO_COLOR=1`, `TERM=dumb`, or non-TTY)
//! - Exact East-Asian display width alignment (`CJK = 2`, `ASCII = 1`)
//! - Strict ANSI / OSC / BiDi / control-character sanitization on untrusted strings

use std::env;
use std::io::IsTerminal;

use crate::i18n::{Lang, display_width};

pub const BAR_BLOCK: &str = "▍";
pub const NEUTRAL_BLOCK: &str = "░";
pub const BANNER: &str = "M3F";
pub const HELP_RULE: &str =
    "────────────────────────────────────────────────────────────────────────────";
pub const PANEL_WIDTH_ZH: usize = 70;
pub const PANEL_WIDTH_EN: usize = 72;

const GAUGE_FILLED: &str = "◼";
const GAUGE_EMPTY: &str = "▪";

type Rgb = (u8, u8, u8);

const GRADIENT_STOPS: &[(f64, Rgb)] = &[
    (0.0, (52, 211, 153)),  // emerald
    (0.45, (56, 189, 248)), // sky
    (0.78, (251, 191, 36)), // amber
    (1.0, (251, 113, 133)), // rose
];
const EMPTY_CELL_RGB: Rgb = (68, 75, 89);

/// Color guard for `stderr` honoring `NO_COLOR`, `TERM=dumb`, and TTY detection.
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

/// Apply standard SGR style (`color == false` returns text verbatim with zero ANSI).
#[must_use]
pub fn paint(text: &str, sgr: &str, color: bool) -> String {
    if color && !text.is_empty() {
        format!("\x1b[{sgr}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

fn paint_rgb(text: &str, (r, g, b): Rgb, color: bool) -> String {
    if color && !text.is_empty() {
        format!("\x1b[38;2;{r};{g};{b}m{text}\x1b[0m")
    } else {
        text.to_string()
    }
}

/// Strip ANSI/OSC escapes, BiDi overrides, zero-width chars, and control chars from untrusted text.
#[must_use]
pub fn sanitize_cli_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    chars.next();
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' && chars.peek() == Some(&'\\') {
                            chars.next();
                            break;
                        }
                    }
                }
                _ => {}
            }
            continue;
        }
        let cp = ch as u32;
        if (0x200b..=0x200f).contains(&cp)
            || (0x202a..=0x202e).contains(&cp)
            || (0x2066..=0x2069).contains(&cp)
            || cp == 0xfeff
        {
            continue;
        }
        if ch.is_control() {
            out.push(' ');
            continue;
        }
        out.push(ch);
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Pad plain text on the right to exact East-Asian terminal display width.
#[must_use]
pub fn pad_end_display(text: &str, target_width: usize) -> String {
    let w = display_width(text);
    if w >= target_width {
        text.to_string()
    } else {
        format!("{text}{}", " ".repeat(target_width - w))
    }
}

/// Render top brand capsule header (`  ▍ M3F   Title                   Right Tag`) + blank line.
#[must_use]
pub fn header_lines(
    title: &str,
    right_plain: &str,
    right_styled: Option<&str>,
    color: bool,
    lang: Lang,
) -> Vec<String> {
    let panel_width = match lang {
        Lang::En => PANEL_WIDTH_EN,
        Lang::Zh => PANEL_WIDTH_ZH,
    };
    let badge_plain = format!("{BAR_BLOCK} {BANNER} ");
    let left_plain = format!("{badge_plain}  {title}");
    let gap = panel_width
        .saturating_sub(display_width(&left_plain) + display_width(right_plain))
        .max(2);
    let rendered_right = right_styled
        .map(str::to_string)
        .unwrap_or_else(|| paint(right_plain, "2", color));
    let head = format!(
        "  {}  {}{}{}",
        paint(&badge_plain, "1;7", color),
        paint(title, "1", color),
        " ".repeat(gap),
        rendered_right
    );
    vec![String::new(), head, String::new()]
}

#[must_use]
pub fn section_heading(title: &str, color: bool) -> String {
    format!("  {}", paint(title, "1;34", color))
}

#[must_use]
pub fn ok_line(text: &str, color: bool) -> String {
    format!("  {} {}", paint("✓", "1;32", color), text)
}

#[must_use]
pub fn ok_note_line(text: &str, color: bool) -> String {
    format!("  {} {}", paint("✓", "32", color), paint(text, "2", color))
}

#[must_use]
pub fn fail_line(text: &str, color: bool) -> String {
    format!("  {} {}", paint("✗", "1;31", color), text)
}

#[must_use]
pub fn warn_line(text: &str, color: bool) -> String {
    format!("  {} {}", paint("!", "33", color), paint(text, "33", color))
}

#[must_use]
pub fn neutral_line(text: &str, color: bool) -> String {
    format!(
        "  {}",
        paint(&format!("{NEUTRAL_BLOCK} {text}"), "2", color)
    )
}

#[must_use]
pub fn hint_line(text: &str, color: bool) -> String {
    format!("    {} {}", paint("→", "2", color), paint(text, "2", color))
}

/// Key-value row aligned to `label_width` East-Asian display columns.
#[must_use]
pub fn kv_line(label: &str, value: &str, label_width: usize, color: bool) -> String {
    let padded = pad_end_display(label, label_width);
    format!("  {}  {value}", paint(&padded, "2", color))
}

/// Render a `fan-cli`-style smooth gradient progress / usage gauge bar (`◼◼▪▪▪`).
#[must_use]
pub fn gauge_bar(ratio: f64, cells: usize, color: bool) -> String {
    let clamped = ratio.clamp(0.0, 1.0);
    let filled = ((clamped * cells as f64).round() as usize).min(cells);
    let empty = cells.saturating_sub(filled);
    let denom = (cells.saturating_sub(1)).max(1) as f64;
    let mut out = String::new();
    for i in 0..filled {
        let rgb = interpolate_color((i as f64) / denom);
        out.push_str(&paint_rgb(GAUGE_FILLED, rgb, color));
    }
    if empty > 0 {
        out.push_str(&paint_rgb(
            &GAUGE_EMPTY.repeat(empty),
            EMPTY_CELL_RGB,
            color,
        ));
    }
    out
}

fn interpolate_color(ratio: f64) -> Rgb {
    let c = ratio.clamp(0.0, 1.0);
    for win in GRADIENT_STOPS.windows(2) {
        let (t0, c0) = win[0];
        let (t1, c1) = win[1];
        if c <= t1 {
            let local = if (t1 - t0).abs() < 1e-9 {
                0.0
            } else {
                (c - t0) / (t1 - t0)
            };
            return (
                (c0.0 as f64 + (c1.0 as f64 - c0.0 as f64) * local).round() as u8,
                (c0.1 as f64 + (c1.1 as f64 - c0.1 as f64) * local).round() as u8,
                (c0.2 as f64 + (c1.2 as f64 - c0.2 as f64) * local).round() as u8,
            );
        }
    }
    GRADIENT_STOPS[GRADIENT_STOPS.len() - 1].1
}

/// Format CLI error block matching `fan-cli/src/cli-errors.ts`:
/// - colored TTY: `\n  ✗ <msg>\n    → <hint>\n`
/// - plain / `NO_COLOR=1`: `<msg>` (plus `\n  -> <hint>` when present), never mixing English `error:` into Chinese text.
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

/// Compute single-axis help description column across all left-column labels (matching `@iyowei/cli-i18n`).
#[must_use]
pub fn compute_help_desc_col(labels: &[&str]) -> usize {
    let max_left = labels.iter().map(|s| display_width(s)).max().unwrap_or(10);
    // 4 spaces indent + left label + 2 spaces gap; clamp conservatively so descriptions fit cleanly in 80 cols
    (4 + max_left + 2).clamp(18, 34)
}

/// Align one help row onto the shared single-axis `desc_col` without ever exceeding 80 cols.
#[must_use]
pub fn align_help_row(
    styled_left: &str,
    plain_left: &str,
    styled_desc: &str,
    desc_col: usize,
) -> String {
    let used = 4 + display_width(plain_left);
    let pad = desc_col.saturating_sub(used).max(2);
    format!("    {styled_left}{}{styled_desc}", " ".repeat(pad))
}

/// Lightweight prefix + Levenshtein distance for "did you mean?" command suggestions.
#[must_use]
pub fn suggest_closest<'a>(input: &str, candidates: &'a [&'a str]) -> Option<&'a str> {
    let a = input.trim().to_ascii_lowercase();
    if a.is_empty() {
        return None;
    }
    if a.len() >= 3
        && let Some(&pref) = candidates
            .iter()
            .find(|&&c| c.starts_with(&a) || a.starts_with(c))
    {
        return Some(pref);
    }
    let mut best: Option<(&'a str, usize)> = None;
    for &cand in candidates {
        let d = levenshtein(&a, cand);
        let max_allowed = if cand.len() <= 4 { 1 } else { 2 };
        if d <= max_allowed && best.is_none_or(|(_, bd)| d < bd) {
            best = Some((cand, d));
        }
    }
    best.map(|(s, _)| s)
}

fn levenshtein(a: &str, b: &str) -> usize {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let m = a_chars.len();
    let n = b_chars.len();
    let mut prev: Vec<usize> = (0..=n).collect();
    let mut curr = vec![0usize; n + 1];
    for i in 1..=m {
        curr[0] = i;
        for j in 1..=n {
            let cost = usize::from(a_chars[i - 1] != b_chars[j - 1]);
            curr[j] = (prev[j] + 1).min(curr[j - 1] + 1).min(prev[j - 1] + cost);
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[n]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_ansi_and_bidi_controls() {
        let dirty = "\x1b[31mred\x1b[0m\u{202e}evil\x07\nline";
        assert_eq!(sanitize_cli_text(dirty), "redevil line");
    }

    #[test]
    fn suggests_closest_command() {
        let cmds = &["audit", "build", "interop", "cache", "doctor", "solve"];
        assert_eq!(suggest_closest("audti", cmds), Some("audit"));
        assert_eq!(suggest_closest("chache", cmds), Some("cache"));
        assert_eq!(suggest_closest("biuld", cmds), Some("build"));
        assert_eq!(suggest_closest("zzzzzzzz", cmds), None);
    }

    #[test]
    fn no_ansi_when_color_disabled() {
        let h = header_lines("Test", "v0.1.0", None, false, Lang::En).join("\n");
        assert!(!h.contains('\x1b'));
        let g = gauge_bar(0.75, 10, false);
        assert!(!g.contains('\x1b'));
    }
}
