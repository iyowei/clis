//! Pure-Rust deterministic CAD section/panorama/comparison SVG rendering,
//! 2D mesh edge projection, and canonical JSON serializer.

use sha2::{Digest, Sha256};

fn sha256_bytes_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

#[derive(Debug, Clone, PartialEq)]
enum JsonVal {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Arr(Vec<JsonVal>),
    Obj(BTreeMap<String, JsonVal>),
}

impl JsonVal {
    fn as_obj(&self) -> Option<&BTreeMap<String, JsonVal>> {
        match self {
            Self::Obj(m) => Some(m),
            _ => None,
        }
    }

    fn as_arr(&self) -> Option<&[JsonVal]> {
        match self {
            Self::Arr(a) => Some(a),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Self::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self {
            Self::Int(i) => Some(*i as f64),
            Self::Float(f) => Some(*f),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    fn get(&self, key: &str) -> Option<&JsonVal> {
        self.as_obj()?.get(key)
    }
}

const MAX_JSON_DEPTH: usize = 128;

struct JsonParser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> JsonParser<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            depth: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<u8> {
        self.skip_ws();
        self.bytes.get(self.pos).copied()
    }

    fn expect_byte(&mut self, b: u8) -> Result<(), String> {
        self.skip_ws();
        if self.bytes.get(self.pos).copied() == Some(b) {
            self.pos += 1;
            Ok(())
        } else {
            Err(format!("JSON 解析期望 '{}' 于偏移 {}", b as char, self.pos))
        }
    }

    fn parse(&mut self) -> Result<JsonVal, String> {
        let val = self.parse_value()?;
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(format!("JSON 末尾存在多余内容于偏移 {}", self.pos));
        }
        Ok(val)
    }

    fn parse_value(&mut self) -> Result<JsonVal, String> {
        match self.peek() {
            Some(b'n') => self.parse_literal(b"null", JsonVal::Null),
            Some(b't') => self.parse_literal(b"true", JsonVal::Bool(true)),
            Some(b'f') => self.parse_literal(b"false", JsonVal::Bool(false)),
            Some(b'"') => self.parse_string().map(JsonVal::Str),
            Some(b'[') => self.parse_array(),
            Some(b'{') => self.parse_object(),
            Some(b'-' | b'0'..=b'9') => self.parse_number(),
            Some(c) => Err(format!(
                "JSON 非法起始字符 {:?} 于偏移 {}",
                c as char, self.pos
            )),
            None => Err("JSON 意外结束".to_string()),
        }
    }

    fn parse_literal(&mut self, lit: &[u8], val: JsonVal) -> Result<JsonVal, String> {
        self.skip_ws();
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(val)
        } else {
            Err(format!("JSON 字面量错误于偏移 {}", self.pos))
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.expect_byte(b'"')?;
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let start = self.pos;
            while self.pos < self.bytes.len() {
                let b = self.bytes[self.pos];
                if b < 0x20 || b == b'"' || b == b'\\' {
                    break;
                }
                self.pos += 1;
            }
            if self.pos > start {
                // `src` is valid UTF-8 and all delimiters (`<0x20`, `"`, `\`) are ASCII (<0x80).
                out.push_str(&self.src[start..self.pos]);
            }
            if self.pos >= self.bytes.len() {
                return Err("JSON 字符串缺少闭合引号".to_string());
            }
            let b = self.bytes[self.pos];
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b < 0x20 {
                return Err(format!("JSON 字符串包含未转义控制字符于偏移 {}", self.pos));
            }
            self.pos += 1;
            let esc = *self
                .bytes
                .get(self.pos)
                .ok_or_else(|| "JSON 转义意外结束".to_string())?;
            self.pos += 1;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'b' => out.push('\u{0008}'),
                b'f' => out.push('\u{000C}'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'u' => {
                    let cp = self.parse_hex4()?;
                    if (0xD800..=0xDBFF).contains(&cp) {
                        if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                            return Err("JSON 孤立高代理转义".to_string());
                        }
                        self.pos += 2;
                        let low = self.parse_hex4()?;
                        if !(0xDC00..=0xDFFF).contains(&low) {
                            return Err("JSON 非法低代理转义".to_string());
                        }
                        let combined =
                            0x10000 + (((cp as u32 - 0xD800) << 10) | (low as u32 - 0xDC00));
                        let ch = char::from_u32(combined)
                            .ok_or_else(|| "JSON 非法 Unicode 码点".to_string())?;
                        out.push(ch);
                    } else if (0xDC00..=0xDFFF).contains(&cp) {
                        return Err("JSON 孤立低代理转义".to_string());
                    } else {
                        let ch = char::from_u32(cp as u32)
                            .ok_or_else(|| "JSON 非法 Unicode 码点".to_string())?;
                        out.push(ch);
                    }
                }
                _ => return Err(format!("JSON 未知转义 \\{}", esc as char)),
            }
        }
        Err("JSON 字符串缺少闭合引号".to_string())
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        if self.pos + 4 > self.bytes.len() {
            return Err("JSON \\u 转义长度不足".to_string());
        }
        let s = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4])
            .map_err(|_| "JSON \\u 转义非法字符".to_string())?;
        self.pos += 4;
        u16::from_str_radix(s, 16).map_err(|_| format!("JSON 非法十六进制 {s:?}"))
    }

    fn parse_number(&mut self) -> Result<JsonVal, String> {
        self.skip_ws();
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        match self.bytes.get(self.pos).copied() {
            Some(b'0') => {
                self.pos += 1;
                if matches!(self.bytes.get(self.pos).copied(), Some(b'0'..=b'9')) {
                    return Err(format!("JSON 数字不允许前导零于偏移 {start}"));
                }
            }
            Some(b'1'..=b'9') => {
                self.pos += 1;
                while matches!(self.bytes.get(self.pos).copied(), Some(b'0'..=b'9')) {
                    self.pos += 1;
                }
            }
            _ => return Err(format!("JSON 非法数字于偏移 {start}")),
        }
        let mut is_float = false;
        if self.bytes.get(self.pos) == Some(&b'.') {
            is_float = true;
            self.pos += 1;
            if !matches!(self.bytes.get(self.pos).copied(), Some(b'0'..=b'9')) {
                return Err(format!("JSON 小数点后缺少数字于偏移 {start}"));
            }
            while matches!(self.bytes.get(self.pos).copied(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        if matches!(self.bytes.get(self.pos).copied(), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            if matches!(self.bytes.get(self.pos).copied(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            if !matches!(self.bytes.get(self.pos).copied(), Some(b'0'..=b'9')) {
                return Err(format!("JSON 指数部分缺少数字于偏移 {start}"));
            }
            while matches!(self.bytes.get(self.pos).copied(), Some(b'0'..=b'9')) {
                self.pos += 1;
            }
        }
        let tok = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "JSON 数字编码错误".to_string())?;
        if !is_float && let Ok(iv) = tok.parse::<i64>() {
            return Ok(JsonVal::Int(if iv == 0 { 0 } else { iv }));
        }
        let fv: f64 = fast_float2::parse(tok).map_err(|_| format!("JSON 浮点解析失败: {tok}"))?;
        if !fv.is_finite() {
            return Err(format!("JSON 拒绝非有限浮点值: {tok}"));
        }
        Ok(JsonVal::Float(if fv == 0.0 { 0.0 } else { fv }))
    }

    fn parse_array(&mut self) -> Result<JsonVal, String> {
        self.depth += 1;
        if self.depth > MAX_JSON_DEPTH {
            return Err(format!("JSON 嵌套深度超过上限 {MAX_JSON_DEPTH}"));
        }
        self.expect_byte(b'[')?;
        let mut items = Vec::new();
        if self.peek() == Some(b']') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(JsonVal::Arr(items));
        }
        loop {
            items.push(self.parse_value()?);
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    self.depth -= 1;
                    return Ok(JsonVal::Arr(items));
                }
                _ => return Err(format!("JSON 数组语法错误于偏移 {}", self.pos)),
            }
        }
    }

    fn parse_object(&mut self) -> Result<JsonVal, String> {
        self.depth += 1;
        if self.depth > MAX_JSON_DEPTH {
            return Err(format!("JSON 嵌套深度超过上限 {MAX_JSON_DEPTH}"));
        }
        self.expect_byte(b'{')?;
        let mut map = BTreeMap::new();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            self.depth -= 1;
            return Ok(JsonVal::Obj(map));
        }
        loop {
            let key = self.parse_string()?;
            self.expect_byte(b':')?;
            let val = self.parse_value()?;
            map.insert(key, val);
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    self.depth -= 1;
                    return Ok(JsonVal::Obj(map));
                }
                _ => return Err(format!("JSON 对象语法错误于偏移 {}", self.pos)),
            }
        }
    }
}

fn write_json_str(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn write_canonical_json(val: &JsonVal, out: &mut String) {
    match val {
        JsonVal::Null => out.push_str("null"),
        JsonVal::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JsonVal::Int(i) => {
            let _ = write!(out, "{i}");
        }
        JsonVal::Float(f) => {
            let clean = if *f == 0.0 { 0.0 } else { *f };
            let _ = write!(out, "{clean:?}");
        }
        JsonVal::Str(s) => write_json_str(s, out),
        JsonVal::Arr(arr) => {
            out.push('[');
            for (idx, item) in arr.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_canonical_json(item, out);
            }
            out.push(']');
        }
        JsonVal::Obj(map) => {
            out.push('{');
            for (idx, (k, v)) in map.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_json_str(k, out);
                out.push(':');
                write_canonical_json(v, out);
            }
            out.push('}');
        }
    }
}

pub fn canonicalize_workbench_json_core(raw_json: &str) -> Result<(String, String), String> {
    let val = JsonParser::new(raw_json).parse()?;
    let mut out = String::with_capacity(raw_json.len());
    write_canonical_json(&val, &mut out);
    let sha = sha256_bytes_hex(out.as_bytes());
    Ok((out, sha))
}

#[inline]
fn fmt_f3(v: f64) -> String {
    if !v.is_finite() {
        return "0.000".to_string();
    }
    let rounded = (v * 1000.0).round() / 1000.0;
    let clean = if rounded == 0.0 { 0.0 } else { rounded };
    format!("{clean:.3}")
}

#[inline]
fn fmt_f1(v: f64) -> String {
    if !v.is_finite() {
        return "0.0".to_string();
    }
    let rounded = (v * 10.0).round() / 10.0;
    let clean = if rounded == 0.0 { 0.0 } else { rounded };
    format!("{clean:.1}")
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn sanitize_svg_id(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
            out.push(ch);
        } else {
            out.push('-');
        }
    }
    if out.is_empty() {
        "section".to_string()
    } else {
        out
    }
}

fn parse_pt2(v: &JsonVal) -> Option<(f64, f64)> {
    let arr = v.as_arr()?;
    if arr.len() < 2 {
        return None;
    }
    let x = arr[0].as_f64()?;
    let y = arr[1].as_f64()?;
    if x.is_finite() && y.is_finite() {
        Some((x, y))
    } else {
        None
    }
}

fn parse_seg4(v: &JsonVal) -> Option<(f64, f64, f64, f64)> {
    let arr = v.as_arr()?;
    if arr.len() < 4 {
        return None;
    }
    let u1 = arr[0].as_f64()?;
    let v1 = arr[1].as_f64()?;
    let u2 = arr[2].as_f64()?;
    let v2 = arr[3].as_f64()?;
    if u1.is_finite() && v1.is_finite() && u2.is_finite() && v2.is_finite() {
        Some((u1, v1, u2, v2))
    } else {
        None
    }
}

fn shorten_callout_label(raw: &str) -> String {
    let trimmed = raw.trim();
    let head = trimmed
        .split(['(', '（', '.', '·'])
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(trimmed);
    let chars: Vec<char> = head.chars().collect();
    if chars.len() <= 14 {
        head.to_string()
    } else {
        let mut s: String = chars[..13].iter().collect();
        s.push('…');
        s
    }
}

#[inline]
fn is_wide_char(ch: char) -> bool {
    let cp = ch as u32;
    (0x2E80..=0x9FFF).contains(&cp)
        || (0xF900..=0xFAFF).contains(&cp)
        || (0xFE10..=0xFE6F).contains(&cp)
        || (0xFF00..=0xFFEF).contains(&cp)
        || (0x20000..=0x2FA1F).contains(&cp)
}

#[inline]
fn char_display_width(ch: char) -> f64 {
    if is_wide_char(ch) {
        1.02
    } else if ch.is_ascii_uppercase() || matches!(ch, 'W' | 'M' | 'm' | 'w' | '@' | '%' | '&') {
        0.64
    } else if ch.is_ascii_whitespace()
        || matches!(ch, 'i' | 'l' | '1' | '.' | ',' | ':' | '|' | '!')
    {
        0.38
    } else {
        0.56
    }
}

fn display_width(s: &str) -> f64 {
    s.chars().map(char_display_width).sum()
}

fn truncate_display(s: &str, max_units: f64) -> (String, bool) {
    if max_units <= 0.8 {
        return ("…".to_string(), !s.is_empty());
    }
    let total = display_width(s);
    if total <= max_units {
        return (s.to_string(), false);
    }
    let budget = (max_units - 0.72).max(0.5);
    let mut out = String::new();
    let mut acc = 0.0;
    for ch in s.chars() {
        let w = char_display_width(ch);
        if acc + w > budget {
            break;
        }
        out.push(ch);
        acc += w;
    }
    out.push('…');
    (out, true)
}

fn wrap_display_lines(s: &str, max_units: f64, max_lines: usize) -> Vec<String> {
    if max_lines == 0 {
        return Vec::new();
    }
    let mut lines: Vec<String> = Vec::new();
    let chars: Vec<char> = s.chars().collect();
    let mut idx = 0usize;
    while idx < chars.len() && lines.len() < max_lines {
        let is_last = lines.len() + 1 == max_lines;
        let limit = if is_last {
            // Leave space for ellipsis if remaining text won't fit
            let rem: String = chars[idx..].iter().collect();
            if display_width(&rem) <= max_units {
                max_units
            } else {
                (max_units - 0.72).max(1.0)
            }
        } else {
            max_units
        };
        let mut acc = 0.0;
        let mut end = idx;
        let mut last_break: Option<usize> = None;
        while end < chars.len() {
            let ch = chars[end];
            let w = char_display_width(ch);
            if acc + w > limit && end > idx {
                break;
            }
            acc += w;
            end += 1;
            if matches!(ch, ' ' | '/' | '·' | '-' | '_' | '、' | '，' | ',') {
                last_break = Some(end);
            }
        }
        if end < chars.len()
            && !is_last
            && let Some(brk) = last_break
            && brk > idx
            && (brk - idx) * 2 >= (end - idx)
        {
            end = brk;
        }
        let mut piece: String = chars[idx..end].iter().collect();
        piece = piece.trim().to_string();
        if is_last && end < chars.len() {
            piece.push('…');
        }
        if !piece.is_empty() {
            lines.push(piece);
        }
        idx = end;
        while idx < chars.len() && chars[idx] == ' ' {
            idx += 1;
        }
    }
    lines
}

fn sanitize_color(raw: Option<&str>, fallback: &str) -> String {
    let Some(s) = raw.map(str::trim).filter(|v| !v.is_empty()) else {
        return fallback.to_string();
    };
    if let Some(hex) = s.strip_prefix('#')
        && matches!(hex.len(), 3 | 4 | 6 | 8)
        && hex.chars().all(|c| c.is_ascii_hexdigit())
    {
        return format!("#{hex}");
    }
    if s.starts_with("var(--") && s.ends_with(')') && !s.contains(['"', '<', '>', ';']) {
        return s.to_string();
    }
    fallback.to_string()
}

fn nice_ruler_step(span: f64) -> (f64, usize) {
    let raw = (span / 6.0).max(0.05);
    let pow10 = 10f64.powf(raw.log10().floor());
    let frac = raw / pow10;
    let (mult, subs) = if frac <= 1.25 {
        (1.0, 5)
    } else if frac <= 2.25 {
        (2.0, 4)
    } else if frac <= 5.5 {
        (5.0, 5)
    } else {
        (10.0, 5)
    };
    ((mult * pow10).max(0.1), subs)
}

fn fmt_ruler_num(v: f64) -> String {
    let clean = if v.abs() < 1e-6 { 0.0 } else { v };
    if (clean - clean.round()).abs() < 1e-4 {
        let iv = clean.round() as i64;
        format!("{iv}")
    } else {
        format!("{clean:.1}")
    }
}

fn fmt_compact_val(v: f64) -> String {
    if !v.is_finite() {
        return "0.0".to_string();
    }
    let clean = if v.abs() < 1e-9 { 0.0 } else { v };
    if (clean * 10.0 - (clean * 10.0).round()).abs() < 1e-4 {
        fmt_f1(clean)
    } else if (clean * 100.0 - (clean * 100.0).round()).abs() < 1e-4 {
        format!("{clean:.2}")
    } else {
        format!("{clean:.3}")
    }
}

pub fn render_section_svg_core(spec_json: &str) -> Result<String, String> {
    let spec = JsonParser::new(spec_json).parse()?;
    let sid = sanitize_svg_id(
        spec.get("section_id")
            .and_then(|v| v.as_str())
            .unwrap_or("section"),
    );
    let title = spec
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("2D Cross Section");
    let plane_label = spec
        .get("plane_label")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let unit = spec
        .get("unit")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("mm");
    let scale_note = spec
        .get("scale_note")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or("");

    const PART_PALETTE: [&str; 8] = [
        "#38bdf8", "#34d399", "#fbbf24", "#a78bfa", "#fb7185", "#2dd4bf", "#f97316", "#60a5fa",
    ];
    const HATCH_ANGLES: [f64; 6] = [45.0, -45.0, 30.0, -60.0, 60.0, -30.0];

    #[derive(Clone)]
    struct PartStyle {
        key: String,
        label: String,
        color: String,
        hatch_angle: f64,
        is_reference: bool,
    }

    let mut parts: Vec<PartStyle> = Vec::new();
    let mut part_index_by_key: BTreeMap<String, usize> = BTreeMap::new();
    let mut has_explicit_legend = false;

    if let Some(raw_legend) = spec.get("legend").and_then(|v| v.as_arr()) {
        if !raw_legend.is_empty() {
            has_explicit_legend = true;
        }
        for item in raw_legend {
            let pk = item
                .get("part_key")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("part-{}", parts.len()));
            if part_index_by_key.contains_key(&pk) {
                continue;
            }
            let idx = parts.len();
            let pl = item
                .get("part_label")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&pk)
                .to_string();
            let color = sanitize_color(
                item.get("color_hex").and_then(|v| v.as_str()),
                PART_PALETTE[idx % PART_PALETTE.len()],
            );
            let angle = item
                .get("hatch_angle_deg")
                .and_then(|v| v.as_f64())
                .filter(|a| a.is_finite())
                .unwrap_or(HATCH_ANGLES[idx % HATCH_ANGLES.len()]);
            let is_ref = item
                .get("is_reference")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            part_index_by_key.insert(pk.clone(), idx);
            parts.push(PartStyle {
                key: pk,
                label: pl,
                color,
                hatch_angle: angle,
                is_reference: is_ref,
            });
        }
    }

    struct LoopItem {
        kind: String,
        closed: bool,
        pts: Vec<(f64, f64)>,
        label: String,
        part_idx: usize,
        is_reference: bool,
    }
    let mut loops: Vec<LoopItem> = Vec::new();
    let mut core_min_x = f64::INFINITY;
    let mut core_max_x = f64::NEG_INFINITY;
    let mut core_min_y = f64::INFINITY;
    let mut core_max_y = f64::NEG_INFINITY;
    let mut ref_min_x = f64::INFINITY;
    let mut ref_max_x = f64::NEG_INFINITY;
    let mut ref_min_y = f64::INFINITY;
    let mut ref_max_y = f64::NEG_INFINITY;

    if let Some(raw_loops) = spec.get("loops").and_then(|v| v.as_arr()) {
        for lp in raw_loops {
            let Some(pts_raw) = lp.get("points").and_then(|v| v.as_arr()) else {
                continue;
            };
            let pts: Vec<(f64, f64)> = pts_raw.iter().filter_map(parse_pt2).collect();
            if pts.len() < 2 {
                continue;
            }
            let kind = lp
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("solid")
                .to_string();
            let closed = lp.get("closed").and_then(|v| v.as_bool()).unwrap_or(true);
            let label = lp
                .get("label")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let raw_pk = lp
                .get("part_key")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let pk = if let Some(k) = raw_pk {
                k.to_string()
            } else if !label.trim().is_empty() && kind != "cavity" {
                label.trim().to_string()
            } else {
                "default".to_string()
            };
            let lp_is_ref = lp
                .get("is_reference")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);

            let part_idx = if kind == "cavity" {
                0
            } else if let Some(&existing) = part_index_by_key.get(&pk) {
                // Allow loop-level override if legend didn't specify color/angle/label
                if let Some(ch) = lp.get("color_hex").and_then(|v| v.as_str()) {
                    parts[existing].color = sanitize_color(Some(ch), &parts[existing].color);
                }
                if let Some(ang) = lp
                    .get("hatch_angle_deg")
                    .and_then(|v| v.as_f64())
                    .filter(|a| a.is_finite())
                {
                    parts[existing].hatch_angle = ang;
                }
                if lp_is_ref {
                    parts[existing].is_reference = true;
                }
                existing
            } else {
                let idx = parts.len();
                let part_label = lp
                    .get("part_label")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        let t = label.trim();
                        if t.is_empty() { None } else { Some(t) }
                    })
                    .unwrap_or(if pk == "default" {
                        "实体截面"
                    } else {
                        pk.as_str()
                    })
                    .to_string();
                let color = sanitize_color(
                    lp.get("color_hex").and_then(|v| v.as_str()),
                    PART_PALETTE[idx % PART_PALETTE.len()],
                );
                let angle = lp
                    .get("hatch_angle_deg")
                    .and_then(|v| v.as_f64())
                    .filter(|a| a.is_finite())
                    .unwrap_or(HATCH_ANGLES[idx % HATCH_ANGLES.len()]);
                part_index_by_key.insert(pk.clone(), idx);
                parts.push(PartStyle {
                    key: pk,
                    label: part_label,
                    color,
                    hatch_angle: angle,
                    is_reference: lp_is_ref,
                });
                idx
            };

            let effective_ref = if kind == "cavity" {
                false
            } else {
                lp_is_ref || parts[part_idx].is_reference
            };

            for &(x, y) in &pts {
                if effective_ref {
                    ref_min_x = ref_min_x.min(x);
                    ref_max_x = ref_max_x.max(x);
                    ref_min_y = ref_min_y.min(y);
                    ref_max_y = ref_max_y.max(y);
                } else {
                    core_min_x = core_min_x.min(x);
                    core_max_x = core_max_x.max(x);
                    core_min_y = core_min_y.min(y);
                    core_max_y = core_max_y.max(y);
                }
            }

            loops.push(LoopItem {
                kind,
                closed,
                pts,
                label,
                part_idx,
                is_reference: effective_ref,
            });
        }
    }

    struct ProjItem {
        part_idx: usize,
        is_reference: bool,
        sil: Vec<(f64, f64, f64, f64)>,
        crease: Vec<(f64, f64, f64, f64)>,
    }
    let mut projections: Vec<ProjItem> = Vec::new();
    if let Some(raw_projs) = spec.get("projections").and_then(|v| v.as_arr()) {
        for pr in raw_projs {
            let sil: Vec<(f64, f64, f64, f64)> = pr
                .get("sil")
                .and_then(|v| v.as_arr())
                .map(|a| a.iter().filter_map(parse_seg4).collect())
                .unwrap_or_default();
            let crease: Vec<(f64, f64, f64, f64)> = pr
                .get("crease")
                .and_then(|v| v.as_arr())
                .map(|a| a.iter().filter_map(parse_seg4).collect())
                .unwrap_or_default();
            if sil.is_empty() && crease.is_empty() {
                continue;
            }
            let pk = pr
                .get("part_key")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| format!("proj-{}", parts.len()));
            let pr_is_ref = pr
                .get("is_reference")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let part_idx = if let Some(&existing) = part_index_by_key.get(&pk) {
                if let Some(ch) = pr.get("color_hex").and_then(|v| v.as_str()) {
                    parts[existing].color = sanitize_color(Some(ch), &parts[existing].color);
                }
                if pr_is_ref {
                    parts[existing].is_reference = true;
                }
                existing
            } else {
                let idx = parts.len();
                let part_label = pr
                    .get("part_label")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(pk.as_str())
                    .to_string();
                let color = sanitize_color(
                    pr.get("color_hex").and_then(|v| v.as_str()),
                    PART_PALETTE[idx % PART_PALETTE.len()],
                );
                let angle = HATCH_ANGLES[idx % HATCH_ANGLES.len()];
                part_index_by_key.insert(pk.clone(), idx);
                parts.push(PartStyle {
                    key: pk,
                    label: part_label,
                    color,
                    hatch_angle: angle,
                    is_reference: pr_is_ref,
                });
                idx
            };
            let effective_ref = pr_is_ref || parts[part_idx].is_reference;
            for &(u1, v1, u2, v2) in sil.iter().chain(crease.iter()) {
                if effective_ref {
                    ref_min_x = ref_min_x.min(u1).min(u2);
                    ref_max_x = ref_max_x.max(u1).max(u2);
                    ref_min_y = ref_min_y.min(v1).min(v2);
                    ref_max_y = ref_max_y.max(v1).max(v2);
                } else {
                    core_min_x = core_min_x.min(u1).min(u2);
                    core_max_x = core_max_x.max(u1).max(u2);
                    core_min_y = core_min_y.min(v1).min(v2);
                    core_max_y = core_max_y.max(v1).max(v2);
                }
            }
            projections.push(ProjItem {
                part_idx,
                is_reference: effective_ref,
                sil,
                crease,
            });
        }
    }

    if parts.is_empty() {
        parts.push(PartStyle {
            key: "default".to_string(),
            label: "实体截面".to_string(),
            color: PART_PALETTE[0].to_string(),
            hatch_angle: HATCH_ANGLES[0],
            is_reference: false,
        });
    }

    struct DimItem {
        p1: (f64, f64),
        p2: (f64, f64),
        label: String,
        offset: f64,
    }
    let mut dims: Vec<DimItem> = Vec::new();
    if let Some(raw_dims) = spec.get("dims").and_then(|v| v.as_arr()) {
        for d in raw_dims {
            let Some(p1) = d.get("p1").and_then(parse_pt2) else {
                continue;
            };
            let Some(p2) = d.get("p2").and_then(parse_pt2) else {
                continue;
            };
            let label = d
                .get("label")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let offset = d
                .get("offset_mm")
                .and_then(|v| v.as_f64())
                .filter(|v| v.is_finite())
                .unwrap_or(6.0);
            let dx = p2.0 - p1.0;
            let dy = p2.1 - p1.1;
            let len = dx.hypot(dy).max(1e-6);
            let nx = -dy / len;
            let ny = dx / len;
            let ax1 = p1.0 + nx * offset;
            let ay1 = p1.1 + ny * offset;
            let ax2 = p2.0 + nx * offset;
            let ay2 = p2.1 + ny * offset;
            core_min_x = core_min_x.min(p1.0).min(p2.0).min(ax1).min(ax2);
            core_max_x = core_max_x.max(p1.0).max(p2.0).max(ax1).max(ax2);
            core_min_y = core_min_y.min(p1.1).min(p2.1).min(ay1).min(ay2);
            core_max_y = core_max_y.max(p1.1).max(p2.1).max(ay1).max(ay2);
            dims.push(DimItem {
                p1,
                p2,
                label,
                offset,
            });
        }
    }

    let (mut min_x, mut max_x, mut min_y, mut max_y) = if core_min_x.is_finite() {
        if ref_min_x.is_finite() {
            let core_span_x = (core_max_x - core_min_x).max(4.0);
            let core_span_y = (core_max_y - core_min_y).max(4.0);
            (
                core_min_x.min(ref_min_x.max(core_min_x - core_span_x * 0.22)),
                core_max_x.max(ref_max_x.min(core_max_x + core_span_x * 0.22)),
                core_min_y.min(ref_min_y.max(core_min_y - core_span_y * 0.22)),
                core_max_y.max(ref_max_y.min(core_max_y + core_span_y * 0.22)),
            )
        } else {
            (core_min_x, core_max_x, core_min_y, core_max_y)
        }
    } else if ref_min_x.is_finite() {
        (ref_min_x, ref_max_x, ref_min_y, ref_max_y)
    } else {
        (-20.0, 20.0, -15.0, 15.0)
    };

    if !min_x.is_finite() {
        min_x = -20.0;
        max_x = 20.0;
        min_y = -15.0;
        max_y = 15.0;
    }

    let raw_span_x = (max_x - min_x).max(4.0);
    let raw_span_y = (max_y - min_y).max(4.0);
    let u_raw = raw_span_x.max(raw_span_y);
    // Converged padding to maximize CAD cross-section viewport occupancy while keeping dim/ext-line clearance
    let pad_x = (raw_span_x * 0.08).max(u_raw * 0.032).max(1.5);
    let pad_y = (raw_span_y * 0.09).max(u_raw * 0.032).max(1.5);
    let mut fx0 = min_x - pad_x;
    let mut fx1 = max_x + pad_x;
    let mut fy0_cad = min_y - pad_y;
    let mut fy1_cad = max_y + pad_y;

    // Dynamically proportion viewBox frame to bounding-box aspect ratio without excessive dead grid
    let mut fw = fx1 - fx0;
    let mut fh = fy1_cad - fy0_cad;
    if fh < fw * 0.28 {
        let extra = (fw * 0.28 - fh) * 0.5;
        fy0_cad -= extra;
        fy1_cad += extra;
        fh = fy1_cad - fy0_cad;
    } else if fw < fh * 0.45 {
        let extra = (fh * 0.45 - fw) * 0.5;
        fx0 -= extra;
        fx1 += extra;
        fw = fx1 - fx0;
    }

    let frame_x = fx0;
    let frame_y = -fy1_cad; // SVG Y-down
    let u = fw.max(fh * 0.9);
    let stroke_w = u * 0.0024;
    let thin_w = stroke_w * 0.56;
    let font_mm = u * 0.0215;
    let hatch_step = (fw * 0.0165).max(0.18);

    // Chrome bands strictly separated outside the ISO drawing frame (compact FDM precision layout)
    let outer_pad = u * 0.014;
    let ruler_left_w = u * 0.048;
    let ruler_bot_h = u * 0.036;
    let ruler_top_h = u * 0.012;
    let header_gap = u * 0.010;
    let header_h = u * 0.056;
    let header_y = frame_y - ruler_top_h - header_gap - header_h;
    let header_x = frame_x - ruler_left_w;
    let header_w = fw + ruler_left_w;

    // Bottom legend layout (if multiple parts or explicit legend provided)
    let show_legend = has_explicit_legend || parts.len() > 1;
    let legend_cols = if parts.len() <= 2 {
        parts.len().max(1)
    } else if parts.len() <= 4 {
        2
    } else {
        3
    };
    let legend_rows = if show_legend {
        parts.len().div_ceil(legend_cols)
    } else {
        0
    };
    let legend_row_h = u * 0.028;
    let legend_pad_y = u * 0.009;
    let legend_gap = u * 0.011;
    let legend_y = frame_y + fh + ruler_bot_h + legend_gap;
    let legend_h = if show_legend {
        legend_pad_y * 2.0 + legend_rows as f64 * legend_row_h
    } else {
        0.0
    };

    let vb_x0 = header_x - outer_pad;
    let vb_y0 = header_y - outer_pad;
    let vb_w = header_w + outer_pad * 2.0;
    let vb_bottom = if show_legend {
        legend_y + legend_h + outer_pad
    } else {
        frame_y + fh + ruler_bot_h + outer_pad
    };
    let vb_h = vb_bottom - vb_y0;

    let mut out = String::with_capacity(8192);
    let _ = write!(
        out,
        "<svg id=\"sec-{sid}\" class=\"hk-section-svg\" xmlns=\"http://www.w3.org/2000/svg\" \
         viewBox=\"{} {} {} {}\" preserveAspectRatio=\"xMidYMid meet\" data-coord-system=\"mm-y-up\" \
         data-section-id=\"{sid}\" role=\"img\" aria-label=\"{}\">",
        fmt_f3(vb_x0),
        fmt_f3(vb_y0),
        fmt_f3(vb_w),
        fmt_f3(vb_h),
        xml_escape(title)
    );
    let _ = write!(out, "<title>{}</title>", xml_escape(title));

    // <defs>: clipPath, ISO sharp arrows, and per-part hatch patterns
    out.push_str("<defs>");
    let _ = write!(
        out,
        "<clipPath id=\"hk-frame-clip-{sid}\"><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" /></clipPath>",
        fmt_f3(frame_x),
        fmt_f3(frame_y),
        fmt_f3(fw),
        fmt_f3(fh)
    );
    let _ = write!(
        out,
        "<marker id=\"hk-arr-end-{sid}\" viewBox=\"0 0 10 8\" refX=\"9.2\" refY=\"4\" markerWidth=\"7\" markerHeight=\"5.6\" orient=\"auto\">\
         <path d=\"M 0 0.8 L 10 4 L 0 7.2 L 2.3 4 z\" fill=\"var(--hk-dim-color, #fbbf24)\" /></marker>\
         <marker id=\"hk-arr-start-{sid}\" viewBox=\"0 0 10 8\" refX=\"0.8\" refY=\"4\" markerWidth=\"7\" markerHeight=\"5.6\" orient=\"auto\">\
         <path d=\"M 10 0.8 L 0 4 L 10 7.2 L 7.7 4 z\" fill=\"var(--hk-dim-color, #fbbf24)\" /></marker>"
    );
    for (pi, part) in parts.iter().enumerate() {
        let half = hatch_step * 0.5;
        let hatch_sw = (hatch_step * 0.12).max(thin_w * 0.55);
        let _ = write!(
            out,
            "<pattern id=\"hk-hatch-{sid}-{pi}\" patternUnits=\"userSpaceOnUse\" width=\"{}\" height=\"{}\" patternTransform=\"rotate({})\">\
             <rect width=\"{}\" height=\"{}\" fill=\"{}\" fill-opacity=\"0.10\" />\
             <line x1=\"{}\" y1=\"0\" x2=\"{}\" y2=\"{}\" stroke=\"{}\" stroke-opacity=\"0.46\" stroke-width=\"{}\" />\
             </pattern>",
            fmt_f3(hatch_step),
            fmt_f3(hatch_step),
            fmt_f1(part.hatch_angle),
            fmt_f3(hatch_step),
            fmt_f3(hatch_step),
            xml_escape(&part.color),
            fmt_f3(half),
            fmt_f3(half),
            fmt_f3(hatch_step),
            xml_escape(&part.color),
            fmt_f3(hatch_sw)
        );
    }
    out.push_str("</defs>");

    // Outer technical sheet backdrop (FDM obsidian laboratory palette)
    let _ = write!(
        out,
        "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"var(--hk-panel-bg, #0c0d14)\" stroke=\"var(--hk-border-color, rgba(39,39,42,0.9))\" stroke-width=\"{}\" />",
        fmt_f3(vb_x0 + stroke_w * 0.6),
        fmt_f3(vb_y0 + stroke_w * 0.6),
        fmt_f3(vb_w - stroke_w * 1.2),
        fmt_f3(vb_h - stroke_w * 1.2),
        fmt_f3(u * 0.010),
        fmt_f3(thin_w * 1.1)
    );

    // 1. Independent Header Isolation Bar (strictly above drawing area & rulers)
    let hdr_font = font_mm * 0.94;
    let badge_font = font_mm * 0.68;
    let badge_h = header_h * 0.56;
    let badge_y = header_y + (header_h - badge_h) * 0.5;
    let badge_pad_x = u * 0.012;
    let hdr_pad_x = u * 0.016;

    let mut unit_badge_txt = format!("UNIT: {unit}");
    if !scale_note.is_empty() {
        unit_badge_txt.push_str(" · ");
        unit_badge_txt.push_str(scale_note);
    }
    let unit_badge_w = display_width(&unit_badge_txt) * badge_font + badge_pad_x * 2.0;
    let unit_badge_x = header_x + header_w - hdr_pad_x - unit_badge_w;

    let plane_max_w = (header_w * 0.36).max(u * 0.14);
    let (plane_disp, _) = if plane_label.is_empty() {
        (String::new(), false)
    } else {
        truncate_display(plane_label, (plane_max_w - badge_pad_x * 2.0) / badge_font)
    };
    let plane_badge_w = if plane_disp.is_empty() {
        0.0
    } else {
        display_width(&plane_disp) * badge_font + badge_pad_x * 2.0
    };
    let badge_gap = if plane_disp.is_empty() {
        0.0
    } else {
        u * 0.009
    };
    let plane_badge_x = unit_badge_x - badge_gap - plane_badge_w;

    let dot_r = hdr_font * 0.24;
    let dot_cx = header_x + hdr_pad_x + dot_r;
    let title_x = dot_cx + dot_r + u * 0.009;
    let right_reserved_x = if plane_disp.is_empty() {
        unit_badge_x
    } else {
        plane_badge_x
    };
    let title_avail_w = (right_reserved_x - title_x - u * 0.018).max(u * 0.15);
    let (title_disp, _) = truncate_display(title, title_avail_w / hdr_font);

    let _ = write!(
        out,
        "<g class=\"hk-section-meta\" font-family=\"ui-sans-serif, system-ui, sans-serif\">\
         <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"var(--hk-panel-bg, #0c0d14)\" stroke=\"var(--hk-border-color, rgba(39,39,42,0.9))\" stroke-width=\"{}\" />\
         <circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"var(--hk-sky-color, #38bdf8)\" />\
         <text x=\"{}\" y=\"{}\" fill=\"var(--hk-text-color, #f4f4f5)\" font-size=\"{}\" font-weight=\"700\" dominant-baseline=\"central\">{}</text>",
        fmt_f3(header_x),
        fmt_f3(header_y),
        fmt_f3(header_w),
        fmt_f3(header_h),
        fmt_f3(u * 0.008),
        fmt_f3(thin_w),
        fmt_f3(dot_cx),
        fmt_f3(header_y + header_h * 0.5),
        fmt_f3(dot_r),
        fmt_f3(title_x),
        fmt_f3(header_y + header_h * 0.5),
        fmt_f3(hdr_font),
        xml_escape(&title_disp)
    );
    if !plane_disp.is_empty() {
        let _ = write!(
            out,
            "<g class=\"hk-plane-badge\"><title>{}</title>\
             <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"var(--hk-card-bg, #0d0f17)\" stroke=\"var(--hk-border-color, rgba(39,39,42,0.9))\" stroke-width=\"{}\" />\
             <text x=\"{}\" y=\"{}\" fill=\"var(--hk-muted-color, #a1a1aa)\" font-size=\"{}\" font-family=\"ui-monospace, SFMono-Regular, Menlo, monospace\" font-weight=\"600\" text-anchor=\"middle\" dominant-baseline=\"central\">{}</text></g>",
            xml_escape(plane_label),
            fmt_f3(plane_badge_x),
            fmt_f3(badge_y),
            fmt_f3(plane_badge_w),
            fmt_f3(badge_h),
            fmt_f3(badge_h * 0.45),
            fmt_f3(thin_w * 0.85),
            fmt_f3(plane_badge_x + plane_badge_w * 0.5),
            fmt_f3(badge_y + badge_h * 0.5),
            fmt_f3(badge_font),
            xml_escape(&plane_disp)
        );
    }
    let _ = write!(
        out,
        "<g class=\"hk-unit-badge\">\
         <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"rgba(56,189,248,0.10)\" stroke=\"rgba(56,189,248,0.38)\" stroke-width=\"{}\" />\
         <text x=\"{}\" y=\"{}\" fill=\"var(--hk-sky-color, #38bdf8)\" font-size=\"{}\" font-family=\"ui-monospace, SFMono-Regular, Menlo, monospace\" font-weight=\"700\" text-anchor=\"middle\" dominant-baseline=\"central\">{}</text></g></g>",
        fmt_f3(unit_badge_x),
        fmt_f3(badge_y),
        fmt_f3(unit_badge_w),
        fmt_f3(badge_h),
        fmt_f3(badge_h * 0.45),
        fmt_f3(thin_w * 0.85),
        fmt_f3(unit_badge_x + unit_badge_w * 0.5),
        fmt_f3(badge_y + badge_h * 0.5),
        fmt_f3(badge_font),
        xml_escape(&unit_badge_txt)
    );

    // 2. ISO Drawing Frame Backdrop + Clipped Grid & Datum Crosshair
    let _ = write!(
        out,
        "<rect class=\"hk-iso-frame\" x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"var(--hk-card-bg, #0d0f17)\" stroke=\"var(--hk-border-color, rgba(39,39,42,0.9))\" stroke-width=\"{}\" />",
        fmt_f3(frame_x),
        fmt_f3(frame_y),
        fmt_f3(fw),
        fmt_f3(fh),
        fmt_f3(thin_w * 1.1)
    );

    let (x_major, x_subs) = nice_ruler_step(fw);
    let (y_major, y_subs) = nice_ruler_step(fh);
    let x_minor = x_major / x_subs as f64;
    let y_minor = y_major / y_subs as f64;

    let _ = write!(
        out,
        "<g class=\"hk-axes\" clip-path=\"url(#hk-frame-clip-{sid})\">"
    );
    // Minor grid (ultra-subtle zinc hairline)
    let _ = write!(
        out,
        "<g stroke=\"var(--hk-grid-color, rgba(63,63,70,0.28))\" stroke-opacity=\"0.38\" stroke-width=\"{}\">",
        fmt_f3(thin_w * 0.5)
    );
    let mx0 = (fx0 / x_minor).ceil() as i64;
    let mx1 = (fx1 / x_minor).floor() as i64;
    for gx in mx0..=mx1 {
        if gx % x_subs as i64 == 0 {
            continue;
        }
        let x = gx as f64 * x_minor;
        let _ = write!(
            out,
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" />",
            fmt_f3(x),
            fmt_f3(frame_y),
            fmt_f3(x),
            fmt_f3(frame_y + fh)
        );
    }
    let my0 = (fy0_cad / y_minor).ceil() as i64;
    let my1 = (fy1_cad / y_minor).floor() as i64;
    for gy in my0..=my1 {
        if gy % y_subs as i64 == 0 {
            continue;
        }
        let sy = -(gy as f64 * y_minor);
        let _ = write!(
            out,
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" />",
            fmt_f3(frame_x),
            fmt_f3(sy),
            fmt_f3(frame_x + fw),
            fmt_f3(sy)
        );
    }
    out.push_str("</g>");

    // Major grid
    let _ = write!(
        out,
        "<g stroke=\"var(--hk-grid-color, rgba(63,63,70,0.28))\" stroke-opacity=\"0.85\" stroke-width=\"{}\">",
        fmt_f3(thin_w * 0.72)
    );
    let gx0 = (fx0 / x_major).ceil() as i64;
    let gx1 = (fx1 / x_major).floor() as i64;
    for gx in gx0..=gx1 {
        let x = gx as f64 * x_major;
        let _ = write!(
            out,
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" />",
            fmt_f3(x),
            fmt_f3(frame_y),
            fmt_f3(x),
            fmt_f3(frame_y + fh)
        );
    }
    let gy0 = (fy0_cad / y_major).ceil() as i64;
    let gy1 = (fy1_cad / y_major).floor() as i64;
    for gy in gy0..=gy1 {
        let sy = -(gy as f64 * y_major);
        let _ = write!(
            out,
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" />",
            fmt_f3(frame_x),
            fmt_f3(sy),
            fmt_f3(frame_x + fw),
            fmt_f3(sy)
        );
    }
    out.push_str("</g>");

    // Cyan Center Datum Dash-Dot Crosshair (ISO centerline)
    let cl_dash = fmt_f3(stroke_w * 4.5);
    let cl_gap = fmt_f3(stroke_w * 1.6);
    let cl_dot = fmt_f3(stroke_w * 0.9);
    if fx0 <= 0.0 && fx1 >= 0.0 {
        let _ = write!(
            out,
            "<line x1=\"0.000\" y1=\"{}\" x2=\"0.000\" y2=\"{}\" stroke=\"var(--hk-axis-color, rgba(56,189,248,0.52))\" stroke-width=\"{}\" stroke-dasharray=\"{cl_dash},{cl_gap},{cl_dot},{cl_gap}\" />",
            fmt_f3(frame_y),
            fmt_f3(frame_y + fh),
            fmt_f3(thin_w * 1.05)
        );
    }
    if fy0_cad <= 0.0 && fy1_cad >= 0.0 {
        let _ = write!(
            out,
            "<line x1=\"{}\" y1=\"0.000\" x2=\"{}\" y2=\"0.000\" stroke=\"var(--hk-axis-color, rgba(56,189,248,0.52))\" stroke-width=\"{}\" stroke-dasharray=\"{cl_dash},{cl_gap},{cl_dot},{cl_gap}\" />",
            fmt_f3(frame_x),
            fmt_f3(frame_x + fw),
            fmt_f3(thin_w * 1.05)
        );
    }
    out.push_str("</g>");

    // 3. Millimeter Rulers along Frame Edges
    let tick_major = u * 0.009;
    let tick_minor = u * 0.0045;
    let ruler_font = font_mm * 0.64;
    let _ = write!(
        out,
        "<g class=\"hk-rulers\" stroke=\"var(--hk-border-color, rgba(39,39,42,0.9))\" fill=\"var(--hk-muted-color, #a1a1aa)\" stroke-width=\"{}\" font-family=\"ui-monospace, SFMono-Regular, Menlo, monospace\" font-size=\"{}\">",
        fmt_f3(thin_w * 0.75),
        fmt_f3(ruler_font)
    );
    // Bottom & top X ticks
    for gx in mx0..=mx1 {
        let x = gx as f64 * x_minor;
        let is_maj = gx % x_subs as i64 == 0;
        let tk = if is_maj { tick_major } else { tick_minor };
        let _ = write!(
            out,
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" />\
             <line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" />",
            fmt_f3(x),
            fmt_f3(frame_y + fh),
            fmt_f3(x),
            fmt_f3(frame_y + fh + tk),
            fmt_f3(x),
            fmt_f3(frame_y),
            fmt_f3(x),
            fmt_f3(frame_y - tk * 0.75)
        );
        if is_maj && (x - frame_x) > fw * 0.04 && (frame_x + fw - x) > fw * 0.04 {
            let lbl = fmt_ruler_num(x);
            let _ = write!(
                out,
                "<text x=\"{}\" y=\"{}\" stroke=\"none\" text-anchor=\"middle\" dominant-baseline=\"hanging\">{lbl}</text>",
                fmt_f3(x),
                fmt_f3(frame_y + fh + tick_major + u * 0.004)
            );
        }
    }
    // Left & right Y ticks
    for gy in my0..=my1 {
        let cad_y = gy as f64 * y_minor;
        let sy = -cad_y;
        let is_maj = gy % y_subs as i64 == 0;
        let tk = if is_maj { tick_major } else { tick_minor };
        let _ = write!(
            out,
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" />\
             <line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" />",
            fmt_f3(frame_x),
            fmt_f3(sy),
            fmt_f3(frame_x - tk),
            fmt_f3(sy),
            fmt_f3(frame_x + fw),
            fmt_f3(sy),
            fmt_f3(frame_x + fw + tk * 0.75),
            fmt_f3(sy)
        );
        if is_maj && (sy - frame_y) > fh * 0.06 && (frame_y + fh - sy) > fh * 0.06 {
            let lbl = fmt_ruler_num(cad_y);
            let _ = write!(
                out,
                "<text x=\"{}\" y=\"{}\" stroke=\"none\" text-anchor=\"end\" dominant-baseline=\"central\">{lbl}</text>",
                fmt_f3(frame_x - tick_major - u * 0.005),
                fmt_f3(sy)
            );
        }
    }
    out.push_str("</g>");

    // 4. Background 2D Projections, Reference Ghost Outlines, Solid Hatched Parts, and Cavities
    if !projections.is_empty() {
        let _ = write!(
            out,
            "<g class=\"hk-projection\" clip-path=\"url(#hk-frame-clip-{sid})\">"
        );
        for proj in &projections {
            let part = &parts[proj.part_idx];
            let mut sil_d = String::with_capacity(proj.sil.len() * 24);
            for &(u1, v1, u2, v2) in &proj.sil {
                let _ = write!(
                    sil_d,
                    "M{} {}L{} {}",
                    fmt_f3(u1),
                    fmt_f3(-v1),
                    fmt_f3(u2),
                    fmt_f3(-v2)
                );
            }
            let mut crease_d = String::with_capacity(proj.crease.len() * 24);
            for &(u1, v1, u2, v2) in &proj.crease {
                let _ = write!(
                    crease_d,
                    "M{} {}L{} {}",
                    fmt_f3(u1),
                    fmt_f3(-v1),
                    fmt_f3(u2),
                    fmt_f3(-v2)
                );
            }
            let _ = write!(
                out,
                "<g data-part-key=\"{}\" data-part-label=\"{}\" data-color=\"{}\">",
                xml_escape(&part.key),
                xml_escape(&part.label),
                xml_escape(&part.color)
            );
            if proj.is_reference {
                let ref_dash = format!("{},{}", fmt_f3(stroke_w * 2.4), fmt_f3(stroke_w * 1.6));
                if !crease_d.is_empty() {
                    let _ = write!(
                        out,
                        "<path d=\"{crease_d}\" fill=\"none\" stroke=\"{}\" stroke-opacity=\"0.18\" stroke-width=\"{}\" stroke-dasharray=\"{ref_dash}\" stroke-linejoin=\"round\" stroke-linecap=\"round\" />",
                        xml_escape(&part.color),
                        fmt_f3(thin_w * 0.65)
                    );
                }
                if !sil_d.is_empty() {
                    let _ = write!(
                        out,
                        "<path d=\"{sil_d}\" fill=\"none\" stroke=\"{}\" stroke-opacity=\"0.30\" stroke-width=\"{}\" stroke-dasharray=\"{ref_dash}\" stroke-linejoin=\"round\" stroke-linecap=\"round\" />",
                        xml_escape(&part.color),
                        fmt_f3(thin_w * 1.0)
                    );
                }
            } else {
                if !crease_d.is_empty() {
                    let _ = write!(
                        out,
                        "<path d=\"{crease_d}\" fill=\"none\" stroke=\"var(--hk-proj-crease, #64748b)\" stroke-opacity=\"0.34\" stroke-width=\"{}\" stroke-linejoin=\"round\" stroke-linecap=\"round\" />",
                        fmt_f3(thin_w * 0.72)
                    );
                }
                if !sil_d.is_empty() {
                    let _ = write!(
                        out,
                        "<path d=\"{sil_d}\" fill=\"none\" stroke=\"var(--hk-proj-sil, #94a3b8)\" stroke-opacity=\"0.68\" stroke-width=\"{}\" stroke-linejoin=\"round\" stroke-linecap=\"round\" />",
                        fmt_f3(thin_w * 1.12)
                    );
                }
            }
            out.push_str("</g>");
        }
        out.push_str("</g>");
    }

    let mut ref_svg = String::new();
    let mut solid_bg_svg = String::new();
    let mut solid_svg = String::new();
    let mut cavity_svg = String::new();
    for (idx, lp) in loops.iter().enumerate() {
        let mut d = String::with_capacity(lp.pts.len() * 18);
        for (pi, &(x, y)) in lp.pts.iter().enumerate() {
            let cmd = if pi == 0 { 'M' } else { 'L' };
            let _ = write!(d, "{cmd}{} {}", fmt_f3(x), fmt_f3(-y));
        }
        if lp.closed {
            d.push('Z');
        }
        let part = &parts[lp.part_idx];
        let hover_label = if lp.label.trim().is_empty() {
            part.label.as_str()
        } else {
            lp.label.as_str()
        };
        let label_attr = if hover_label.is_empty() {
            String::new()
        } else {
            format!(" data-label=\"{}\"", xml_escape(hover_label))
        };

        if lp.kind == "cavity" {
            let _ = write!(
                cavity_svg,
                "<path id=\"sec-{sid}-cavity-{idx}\" data-kind=\"cavity\"{label_attr} d=\"{d}\" />"
            );
        } else if lp.is_reference {
            let _ = write!(
                ref_svg,
                "<path id=\"sec-{sid}-ref-{idx}\" data-kind=\"reference\" data-part-key=\"{}\"{label_attr} data-color=\"{}\" d=\"{d}\" fill=\"none\" stroke=\"{}\" />",
                xml_escape(&part.key),
                xml_escape(&part.color),
                xml_escape(&part.color)
            );
        } else {
            let fill = if lp.closed {
                let _ = write!(
                    solid_bg_svg,
                    "<path d=\"{d}\" fill=\"var(--hk-card-bg, #0d0f17)\" stroke=\"none\" />"
                );
                format!("url(#hk-hatch-{sid}-{})", lp.part_idx)
            } else {
                "none".to_string()
            };
            let _ = write!(
                solid_svg,
                "<path id=\"sec-{sid}-solid-{idx}\" data-kind=\"solid\" data-part-key=\"{}\"{label_attr} data-color=\"{}\" d=\"{d}\" fill=\"{fill}\" stroke=\"{}\" />",
                xml_escape(&part.key),
                xml_escape(&part.color),
                xml_escape(&part.color)
            );
        }
    }

    if !ref_svg.is_empty() {
        let _ = write!(
            out,
            "<g class=\"hk-reference\" clip-path=\"url(#hk-frame-clip-{sid})\" fill=\"none\" stroke-width=\"{}\" stroke-opacity=\"0.55\" stroke-dasharray=\"{},{}\" stroke-linejoin=\"round\" stroke-linecap=\"round\">{ref_svg}</g>",
            fmt_f3(thin_w * 1.35),
            fmt_f3(stroke_w * 2.4),
            fmt_f3(stroke_w * 1.6)
        );
    }
    let _ = write!(
        out,
        "<g class=\"hk-solid\" clip-path=\"url(#hk-frame-clip-{sid})\" stroke=\"var(--hk-sec-stroke, #38bdf8)\" stroke-width=\"{}\" stroke-linejoin=\"round\" stroke-linecap=\"round\">{solid_bg_svg}{solid_svg}</g>",
        fmt_f3(stroke_w * 1.1)
    );
    let _ = write!(
        out,
        "<g class=\"hk-cavity\" clip-path=\"url(#hk-frame-clip-{sid})\" fill=\"var(--hk-sec-cavity-fill, rgba(7,8,13,0.84))\" stroke=\"var(--hk-sec-cavity-stroke, #fb7185)\" stroke-width=\"{}\" stroke-dasharray=\"{},{}\">{cavity_svg}</g>",
        fmt_f3(thin_w * 1.15),
        fmt_f3(stroke_w * 2.2),
        fmt_f3(stroke_w * 1.4)
    );

    // 5. ISO Sharp-Arrow Dimensions + Halo Mask & Collision Avoidance
    let dim_font = font_mm * 0.78;
    let ext_gap = u * 0.008;
    let ext_over = u * 0.012;
    let mut placed_boxes: Vec<(f64, f64, f64, f64)> = Vec::new();
    let _ = write!(
        out,
        "<g class=\"hk-dims\" stroke=\"var(--hk-dim-color, #fbbf24)\" fill=\"var(--hk-dim-color, #fbbf24)\" stroke-width=\"{}\" font-family=\"ui-monospace, SFMono-Regular, Menlo, monospace\" font-size=\"{}\">",
        fmt_f3(thin_w),
        fmt_f3(dim_font)
    );
    for (di, dim) in dims.iter().enumerate() {
        let (x1, y1) = dim.p1;
        let (x2, y2) = dim.p2;
        let dx = x2 - x1;
        let dy = y2 - y1;
        let len = dx.hypot(dy).max(1e-6);
        let nx = -dy / len;
        let ny = dx / len;
        let off = dim.offset;
        let sign = if off >= 0.0 { 1.0 } else { -1.0 };

        let (sx1, sy1, sx2, sy2) = if off.abs() > ext_gap * 1.6 {
            (
                x1 + nx * sign * ext_gap,
                y1 + ny * sign * ext_gap,
                x2 + nx * sign * ext_gap,
                y2 + ny * sign * ext_gap,
            )
        } else {
            (x1, y1, x2, y2)
        };
        let ax1 = x1 + nx * off;
        let ay1 = y1 + ny * off;
        let ax2 = x2 + nx * off;
        let ay2 = y2 + ny * off;
        let ox1 = ax1 + nx * sign * ext_over;
        let oy1 = ay1 + ny * sign * ext_over;
        let ox2 = ax2 + nx * sign * ext_over;
        let oy2 = ay2 + ny * sign * ext_over;

        let mx = 0.5 * (ax1 + ax2);
        let my_svg = -0.5 * (ay1 + ay2);
        let text_w = (display_width(&dim.label) * dim_font + dim_font * 0.95).max(dim_font * 2.2);
        let text_h = dim_font * 1.48;

        // Avoid colliding with previously placed dimension label halos
        let mut cx = mx;
        let mut cy = my_svg;
        for attempt in 0..4 {
            let overlaps = placed_boxes.iter().any(|&(px, py, pw, ph)| {
                (cx - px).abs() < (text_w * 0.5 + pw * 0.5 + u * 0.006)
                    && (cy - py).abs() < (text_h * 0.5 + ph * 0.5 + u * 0.006)
            });
            if !overlaps {
                break;
            }
            let step = (attempt + 1) as f64 * (text_h * 1.15);
            let dir = if attempt % 2 == 0 { 1.0 } else { -1.0 };
            cx = mx + nx * sign * step * dir * 0.4;
            cy = my_svg - ny * sign * step * dir;
        }
        // Keep label center inside frame bounds with margin
        cx = cx.clamp(
            frame_x + text_w * 0.5 + u * 0.008,
            frame_x + fw - text_w * 0.5 - u * 0.008,
        );
        cy = cy.clamp(
            frame_y + text_h * 0.5 + u * 0.008,
            frame_y + fh - text_h * 0.5 - u * 0.008,
        );
        placed_boxes.push((cx, cy, text_w, text_h));

        let _ = write!(
            out,
            "<g class=\"hk-dim-item\" data-dim-index=\"{di}\" data-dim-label=\"{}\">\
             <line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke-opacity=\"0.55\" />\
             <line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke-opacity=\"0.55\" />\
             <line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" marker-start=\"url(#hk-arr-start-{sid})\" marker-end=\"url(#hk-arr-end-{sid})\" />\
             <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"var(--hk-dim-halo, rgba(7,8,13,0.92))\" stroke=\"var(--hk-dim-color, #fbbf24)\" stroke-opacity=\"0.48\" stroke-width=\"{}\" />\
             <text x=\"{}\" y=\"{}\" text-anchor=\"middle\" dominant-baseline=\"central\" stroke=\"none\" font-weight=\"600\">{}</text>\
             </g>",
            xml_escape(&dim.label),
            fmt_f3(sx1),
            fmt_f3(-sy1),
            fmt_f3(ox1),
            fmt_f3(-oy1),
            fmt_f3(sx2),
            fmt_f3(-sy2),
            fmt_f3(ox2),
            fmt_f3(-oy2),
            fmt_f3(ax1),
            fmt_f3(-ay1),
            fmt_f3(ax2),
            fmt_f3(-ay2),
            fmt_f3(cx - text_w * 0.5),
            fmt_f3(cy - text_h * 0.5),
            fmt_f3(text_w),
            fmt_f3(text_h),
            fmt_f3(dim_font * 0.34),
            fmt_f3(thin_w * 0.72),
            fmt_f3(cx),
            fmt_f3(cy),
            xml_escape(&dim.label)
        );
    }
    out.push_str("</g>");

    // 5B. Automatic Part Callouts & Orthogonal Leader Lines (for multi-part / named assemblies)
    let mut callout_num_by_part: BTreeMap<usize, usize> = BTreeMap::new();
    let enable_callouts = (has_explicit_legend || parts.len() > 1 || !projections.is_empty())
        && parts
            .iter()
            .any(|p| !p.is_reference && p.key != "default" && !p.label.trim().is_empty());
    if enable_callouts {
        struct CalloutCandidate {
            part_idx: usize,
            has_solid: bool,
            anchor_x: f64,
            anchor_y_svg: f64,
            short_name: String,
        }
        let mut candidates: Vec<CalloutCandidate> = Vec::new();
        for (pi, part) in parts.iter().enumerate() {
            if part.is_reference || part.key == "default" || part.label.trim().is_empty() {
                continue;
            }
            // Prefer largest solid loop centroid
            let mut best_solid: Option<(f64, f64, f64)> = None;
            for lp in &loops {
                if lp.part_idx != pi || lp.kind == "cavity" || lp.is_reference || lp.pts.is_empty()
                {
                    continue;
                }
                let (mut lx0, mut lx1, mut ly0, mut ly1) = (
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                    f64::INFINITY,
                    f64::NEG_INFINITY,
                );
                let (mut sx, mut sy) = (0.0, 0.0);
                for &(x, y) in &lp.pts {
                    lx0 = lx0.min(x);
                    lx1 = lx1.max(x);
                    ly0 = ly0.min(y);
                    ly1 = ly1.max(y);
                    sx += x;
                    sy += y;
                }
                let n = lp.pts.len() as f64;
                let area = ((lx1 - lx0).max(0.1)) * ((ly1 - ly0).max(0.1));
                if best_solid.is_none_or(|b| area > b.0) {
                    best_solid = Some((area, sx / n, -(sy / n)));
                }
            }
            if let Some((_, ax, ay)) = best_solid {
                candidates.push(CalloutCandidate {
                    part_idx: pi,
                    has_solid: true,
                    anchor_x: ax.clamp(frame_x + u * 0.02, frame_x + fw - u * 0.02),
                    anchor_y_svg: ay.clamp(frame_y + u * 0.02, frame_y + fh - u * 0.02),
                    short_name: shorten_callout_label(&part.label),
                });
                continue;
            }
            // Otherwise use background projection segment midpoint average
            let mut sx = 0.0;
            let mut sy = 0.0;
            let mut cnt = 0usize;
            for pr in &projections {
                if pr.part_idx != pi || pr.is_reference {
                    continue;
                }
                for &(u1, v1, u2, v2) in pr.sil.iter().chain(pr.crease.iter()) {
                    let mx = 0.5 * (u1 + u2);
                    let my = -0.5 * (v1 + v2);
                    if mx >= frame_x && mx <= frame_x + fw && my >= frame_y && my <= frame_y + fh {
                        sx += mx;
                        sy += my;
                        cnt += 1;
                    }
                }
            }
            if cnt > 0 {
                candidates.push(CalloutCandidate {
                    part_idx: pi,
                    has_solid: false,
                    anchor_x: (sx / cnt as f64).clamp(frame_x + u * 0.02, frame_x + fw - u * 0.02),
                    anchor_y_svg: (sy / cnt as f64)
                        .clamp(frame_y + u * 0.02, frame_y + fh - u * 0.02),
                    short_name: shorten_callout_label(&part.label),
                });
            }
        }
        candidates.sort_by(|a, b| {
            b.has_solid
                .cmp(&a.has_solid)
                .then_with(|| a.part_idx.cmp(&b.part_idx))
        });
        candidates.truncate(10);

        if !candidates.is_empty() {
            let co_font = font_mm * 0.68;
            let pill_h = co_font * 1.65;
            let badge_r = pill_h * 0.36;
            let margin_x = u * 0.012;
            let margin_y = u * 0.012;
            let frame_mid_x = frame_x + fw * 0.5;

            let _ = write!(
                out,
                "<g class=\"hk-callouts\" clip-path=\"url(#hk-frame-clip-{sid})\" font-family=\"ui-sans-serif, system-ui, sans-serif\" font-size=\"{}\">",
                fmt_f3(co_font)
            );
            for (ci, cand) in candidates.iter().enumerate() {
                let num = ci + 1;
                callout_num_by_part.insert(cand.part_idx, num);
                let part = &parts[cand.part_idx];
                let txt_w = display_width(&cand.short_name) * co_font;
                let pill_w = (badge_r * 2.0 + txt_w + co_font * 1.35).min(fw * 0.38);
                let on_left = cand.anchor_x <= frame_mid_x;
                let pill_x = if on_left {
                    frame_x + margin_x
                } else {
                    frame_x + fw - margin_x - pill_w
                };
                let pill_cx = pill_x + pill_w * 0.5;
                let mut target_y = cand.anchor_y_svg.clamp(
                    frame_y + pill_h * 0.5 + margin_y,
                    frame_y + fh - pill_h * 0.5 - margin_y,
                );
                for attempt in 0..14 {
                    let collides = placed_boxes.iter().any(|&(bx, by, bw, bh)| {
                        (pill_cx - bx).abs() < (pill_w * 0.5 + bw * 0.5 + u * 0.005)
                            && (target_y - by).abs() < (pill_h * 0.5 + bh * 0.5 + u * 0.005)
                    });
                    if !collides {
                        break;
                    }
                    let step = ((attempt / 2) + 1) as f64 * (pill_h + u * 0.007);
                    let dir = if attempt % 2 == 0 { 1.0 } else { -1.0 };
                    target_y = (cand.anchor_y_svg + dir * step).clamp(
                        frame_y + pill_h * 0.5 + margin_y,
                        frame_y + fh - pill_h * 0.5 - margin_y,
                    );
                }
                placed_boxes.push((pill_cx, target_y, pill_w, pill_h));

                let edge_x = if on_left { pill_x + pill_w } else { pill_x };
                let dy = (target_y - cand.anchor_y_svg).abs();
                let elbow_x = if on_left {
                    (cand.anchor_x - dy.max(u * 0.014)).max(edge_x + u * 0.010)
                } else {
                    (cand.anchor_x + dy.max(u * 0.014)).min(edge_x - u * 0.010)
                };
                let badge_cx = pill_x + badge_r + co_font * 0.35;
                let lbl_x = badge_cx + badge_r + co_font * 0.38;
                let dot_r = (stroke_w * 2.1).max(thin_w * 2.4);

                let _ = write!(
                    out,
                    "<g class=\"hk-callout-item\" data-part-key=\"{}\" data-part-label=\"{}\" data-color=\"{}\">\
                     <polyline points=\"{},{} {},{} {},{}\" fill=\"none\" stroke=\"{}\" stroke-opacity=\"0.82\" stroke-width=\"{}\" stroke-linejoin=\"round\" />\
                     <circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{}\" stroke=\"var(--hk-dim-halo, #090a0f)\" stroke-width=\"{}\" />\
                     <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"var(--hk-dim-halo, rgba(9,10,15,0.92))\" stroke=\"{}\" stroke-opacity=\"0.78\" stroke-width=\"{}\" />\
                     <circle cx=\"{}\" cy=\"{}\" r=\"{}\" fill=\"{}\" />\
                     <text x=\"{}\" y=\"{}\" fill=\"#090a0f\" font-family=\"ui-monospace, SFMono-Regular, Menlo, monospace\" font-size=\"{}\" font-weight=\"800\" text-anchor=\"middle\" dominant-baseline=\"central\">{num}</text>\
                     <text x=\"{}\" y=\"{}\" fill=\"var(--hk-text-color, #f4f4f5)\" font-weight=\"600\" dominant-baseline=\"central\">{}</text>\
                     </g>",
                    xml_escape(&part.key),
                    xml_escape(&part.label),
                    xml_escape(&part.color),
                    fmt_f3(cand.anchor_x),
                    fmt_f3(cand.anchor_y_svg),
                    fmt_f3(elbow_x),
                    fmt_f3(target_y),
                    fmt_f3(edge_x),
                    fmt_f3(target_y),
                    xml_escape(&part.color),
                    fmt_f3(thin_w * 1.15),
                    fmt_f3(cand.anchor_x),
                    fmt_f3(cand.anchor_y_svg),
                    fmt_f3(dot_r),
                    xml_escape(&part.color),
                    fmt_f3(thin_w * 0.7),
                    fmt_f3(pill_x),
                    fmt_f3(target_y - pill_h * 0.5),
                    fmt_f3(pill_w),
                    fmt_f3(pill_h),
                    fmt_f3(pill_h * 0.42),
                    xml_escape(&part.color),
                    fmt_f3(thin_w * 0.95),
                    fmt_f3(badge_cx),
                    fmt_f3(target_y),
                    fmt_f3(badge_r),
                    xml_escape(&part.color),
                    fmt_f3(badge_cx),
                    fmt_f3(target_y),
                    fmt_f3(co_font * 0.78),
                    fmt_f3(lbl_x),
                    fmt_f3(target_y),
                    xml_escape(&cand.short_name)
                );
            }
            out.push_str("</g>");
        }
    }

    // 6. Bottom Independent Part Hatch Legend Bar
    if show_legend {
        let leg_font = font_mm * 0.70;
        let sw_w = u * 0.020;
        let sw_h = leg_font * 0.92;
        let col_w = (header_w - u * 0.024) / legend_cols as f64;
        let _ = write!(
            out,
            "<g class=\"hk-section-legend\" font-family=\"ui-sans-serif, system-ui, sans-serif\" font-size=\"{}\">\
             <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"var(--hk-panel-bg, #0c0d14)\" stroke=\"var(--hk-border-color, rgba(39,39,42,0.9))\" stroke-width=\"{}\" />",
            fmt_f3(leg_font),
            fmt_f3(header_x),
            fmt_f3(legend_y),
            fmt_f3(header_w),
            fmt_f3(legend_h),
            fmt_f3(u * 0.008),
            fmt_f3(thin_w)
        );
        for (pi, part) in parts.iter().enumerate() {
            let col = pi % legend_cols;
            let row = pi / legend_cols;
            let ix = header_x + u * 0.014 + col as f64 * col_w;
            let iy =
                legend_y + legend_pad_y + row as f64 * legend_row_h + (legend_row_h - sw_h) * 0.5;
            let co_num = callout_num_by_part.get(&pi).copied();
            let badge_extra_w = if co_num.is_some() {
                sw_h * 1.15 + u * 0.005
            } else {
                0.0
            };
            let raw_lbl = if part.is_reference {
                format!("{} (参考)", part.label)
            } else {
                part.label.clone()
            };
            let max_lbl_units = ((col_w - sw_w - badge_extra_w - u * 0.020) / leg_font).max(4.0);
            let (disp_lbl, _) = truncate_display(&raw_lbl, max_lbl_units);
            let badge_svg = if let Some(n) = co_num {
                let bx = ix + sw_w + u * 0.005;
                let bw = sw_h * 1.15;
                format!(
                    "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"{}\" fill-opacity=\"0.18\" stroke=\"{}\" stroke-width=\"{}\" />\
                     <text x=\"{}\" y=\"{}\" fill=\"{}\" font-family=\"ui-monospace, SFMono-Regular, Menlo, monospace\" font-size=\"{}\" font-weight=\"700\" text-anchor=\"middle\" dominant-baseline=\"central\">[{n}]</text>",
                    fmt_f3(bx),
                    fmt_f3(iy),
                    fmt_f3(bw),
                    fmt_f3(sw_h),
                    fmt_f3(u * 0.003),
                    xml_escape(&part.color),
                    xml_escape(&part.color),
                    fmt_f3(thin_w * 0.75),
                    fmt_f3(bx + bw * 0.5),
                    fmt_f3(iy + sw_h * 0.5),
                    xml_escape(&part.color),
                    fmt_f3(leg_font * 0.76)
                )
            } else {
                String::new()
            };
            let text_x = ix + sw_w + badge_extra_w + u * 0.008;
            if part.is_reference {
                let _ = write!(
                    out,
                    "<g class=\"hk-legend-item\" data-part-key=\"{}\"><title>{}</title>\
                     <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"none\" stroke=\"{}\" stroke-opacity=\"0.65\" stroke-dasharray=\"{},{}\" stroke-width=\"{}\" />\
                     {badge_svg}<text x=\"{}\" y=\"{}\" fill=\"var(--hk-muted-color, #a1a1aa)\" dominant-baseline=\"central\">{}</text></g>",
                    xml_escape(&part.key),
                    xml_escape(&raw_lbl),
                    fmt_f3(ix),
                    fmt_f3(iy),
                    fmt_f3(sw_w),
                    fmt_f3(sw_h),
                    fmt_f3(u * 0.003),
                    xml_escape(&part.color),
                    fmt_f3(stroke_w * 1.8),
                    fmt_f3(stroke_w * 1.2),
                    fmt_f3(thin_w * 1.1),
                    fmt_f3(text_x),
                    fmt_f3(iy + sw_h * 0.5),
                    xml_escape(&disp_lbl)
                );
            } else {
                let _ = write!(
                    out,
                    "<g class=\"hk-legend-item\" data-part-key=\"{}\"><title>{}</title>\
                     <rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"{}\" fill=\"url(#hk-hatch-{sid}-{pi})\" stroke=\"{}\" stroke-width=\"{}\" />\
                     {badge_svg}<text x=\"{}\" y=\"{}\" fill=\"var(--hk-text-color, #e4e4e7)\" dominant-baseline=\"central\">{}</text></g>",
                    xml_escape(&part.key),
                    xml_escape(&raw_lbl),
                    fmt_f3(ix),
                    fmt_f3(iy),
                    fmt_f3(sw_w),
                    fmt_f3(sw_h),
                    fmt_f3(u * 0.003),
                    xml_escape(&part.color),
                    fmt_f3(thin_w * 1.15),
                    fmt_f3(text_x),
                    fmt_f3(iy + sw_h * 0.5),
                    xml_escape(&disp_lbl)
                );
            }
        }
        out.push_str("</g>");
    }

    out.push_str("</svg>");
    Ok(out)
}

pub fn render_panorama_svg_core(spec_json: &str) -> Result<String, String> {
    let spec = JsonParser::new(spec_json).parse()?;
    let pkg = spec
        .get("package")
        .and_then(|v| v.as_str())
        .unwrap_or("package");
    let risk = spec
        .get("risk_class")
        .and_then(|v| v.as_str())
        .unwrap_or("B");
    let param_count = spec
        .get("param_count")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0) as usize;
    let step_count = spec
        .get("step_count")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0) as usize;
    let gate_pass = spec
        .get("gates_passed")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0) as usize;
    let gate_total = spec
        .get("gates_total")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0) as usize;
    let plate_count = spec
        .get("plate_count")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0) as usize;
    let stock_summary = spec
        .get("stock_summary")
        .and_then(|v| v.as_str())
        .unwrap_or("实库 4 卷短预设锁定");
    let traveler_summary = spec
        .get("traveler_summary")
        .and_then(|v| v.as_str())
        .unwrap_or("S0~S6 自动化 + S7~S9 实物工单");
    let sync_status = spec
        .get("sync_status")
        .and_then(|v| v.as_str())
        .unwrap_or("内容哈希全链同步");

    let gate_pct = if gate_total > 0 {
        ((gate_pass as f64 / gate_total as f64) * 100.0).clamp(0.0, 100.0)
    } else {
        100.0
    };
    let gate_kpi = if gate_total > 0 {
        format!("{gate_pass}/{gate_total}")
    } else {
        "已接入".to_string()
    };

    struct PanoStage {
        id: &'static str,
        num: &'static str,
        title: &'static str,
        kpi: String,
        kpi_sub: String,
        branches: Vec<String>,
        health_label: &'static str,
        health_pct: f64,
        accent: &'static str,
        edge_label: &'static str,
    }

    let stages = [
        PanoStage {
            id: "stage-ssot",
            num: "01",
            title: "参数与扫描真源",
            kpi: format!("{param_count} 项"),
            kpi_sub: format!("params.py 真源 · 风险 {risk} 级"),
            branches: vec![
                "唯一事实源驱动全尺寸与公差链".to_string(),
                "严禁建模与校验脚本硬编码漂移".to_string(),
                "扫描包 L0→L1→L2 三层隔离溯源".to_string(),
            ],
            health_label: "SSOT 覆盖",
            health_pct: if param_count > 0 { 100.0 } else { 60.0 },
            accent: "#38bdf8",
            edge_label: "参数驱动",
        },
        PanoStage {
            id: "stage-kernel",
            num: "02",
            title: "双层 CAD + Rust 核",
            kpi: format!("{step_count} 件"),
            kpi_sub: "OCCT B-rep × hardware-kit-rs".to_string(),
            branches: vec![
                "纯 B-rep 精确布尔停留 OCCT 层".to_string(),
                "网格/点云/FEA 全走无回退 Rust".to_string(),
                "STEP AP214 实体与空三角化自检".to_string(),
            ],
            health_label: "内核就绪",
            health_pct: if step_count > 0 { 100.0 } else { 55.0 },
            accent: "#818cf8",
            edge_label: "离散建模",
        },
        PanoStage {
            id: "stage-gates",
            num: "03",
            title: "确定性门禁与物理",
            kpi: gate_kpi,
            kpi_sub: format!("注册门禁通过率 {gate_pct:.0}%"),
            branches: vec![
                "全对偶零干涉与精确 3D 最小净隙".to_string(),
                "各向异性力学与 3D 局部薄壁扫描".to_string(),
                "外观壳体语言与实库热熔/磁铁审".to_string(),
            ],
            health_label: "门禁健康",
            health_pct: gate_pct,
            accent: "#34d399",
            edge_label: "物理验证",
        },
        PanoStage {
            id: "stage-mfg",
            num: "04",
            title: "实库 3MF 与工艺栈",
            kpi: format!("{plate_count} 盘"),
            kpi_sub: stock_summary.to_string(),
            branches: vec![
                "from=project 工程隔离短预设".to_string(),
                "四支柱零填缝与切片 CLI 实打审".to_string(),
                "反拉挡肩与 45° 无支撑孔槽规范".to_string(),
            ],
            health_label: "工艺锁定",
            health_pct: if plate_count > 0 { 100.0 } else { 65.0 },
            accent: "#fbbf24",
            edge_label: "交付同步",
        },
        PanoStage {
            id: "stage-closure",
            num: "05",
            title: "履历状态机与闭环",
            kpi: sync_status.to_string(),
            kpi_sub: traveler_summary.to_string(),
            branches: vec![
                "S0~S10 不可跳站工程履历门禁".to_string(),
                "delivery_sync 内容哈希防滞留同步".to_string(),
                "唯一离线 HTML 工程工作台收口".to_string(),
            ],
            health_label: "闭环收敛",
            health_pct: if gate_total > 0 && gate_pass == gate_total {
                100.0
            } else {
                82.0
            },
            accent: "#2dd4bf",
            edge_label: "",
        },
    ];

    let mut out = String::with_capacity(8192);
    let _ = write!(
        out,
        "<svg id=\"hk-panorama-svg\" class=\"hk-panorama-svg\" xmlns=\"http://www.w3.org/2000/svg\" \
         viewBox=\"0 0 1280 390\" preserveAspectRatio=\"xMidYMid meet\" role=\"img\" \
         aria-label=\"{} 确定性工程全景图\">",
        xml_escape(pkg)
    );
    let _ = write!(
        out,
        "<defs>\
         <marker id=\"hk-arr\" viewBox=\"0 0 10 10\" refX=\"8.5\" refY=\"5\" markerWidth=\"6\" markerHeight=\"6\" orient=\"auto-start-reverse\">\
         <path d=\"M 0 1.2 L 10 5 L 0 8.8 L 2.2 5 z\" fill=\"var(--hk-muted-color, #a1a1aa)\" /></marker>\
         <pattern id=\"hk-pano-bg-grid\" width=\"32\" height=\"32\" patternUnits=\"userSpaceOnUse\">\
         <path d=\"M 32 0 L 0 0 0 32\" fill=\"none\" stroke=\"var(--hk-grid-color, rgba(63,63,70,0.28))\" stroke-opacity=\"0.42\" stroke-width=\"0.75\" />\
         </pattern>\
         </defs>"
    );
    let header_title_raw = format!("{pkg} · 确定性工程全维全景流水线");
    let (header_title, _) = truncate_display(&header_title_raw, 44.0);
    let _ = write!(
        out,
        "<rect x=\"2\" y=\"2\" width=\"1276\" height=\"386\" rx=\"10\" fill=\"var(--hk-panel-bg, #0c0d14)\" stroke=\"var(--hk-border-color, rgba(39,39,42,0.9))\" stroke-width=\"1.2\" />\
         <rect x=\"3\" y=\"3\" width=\"1274\" height=\"384\" rx=\"9\" fill=\"url(#hk-pano-bg-grid)\" />\
         <circle cx=\"26\" cy=\"32\" r=\"3.8\" fill=\"var(--hk-sky-color, #38bdf8)\" />\
         <text x=\"38\" y=\"32\" fill=\"var(--hk-text-color, #f4f4f5)\" font-size=\"16\" font-weight=\"700\" dominant-baseline=\"central\">{}</text>\
         <rect x=\"1146\" y=\"19\" width=\"112\" height=\"26\" rx=\"13\" fill=\"var(--hk-card-bg, #0d0f17)\" stroke=\"var(--hk-border-color, rgba(39,39,42,0.9))\" stroke-width=\"1\" />\
         <circle cx=\"1160\" cy=\"32\" r=\"2.8\" fill=\"var(--hk-sky-color, #38bdf8)\" />\
         <text x=\"1207\" y=\"32\" fill=\"var(--hk-sky-color, #38bdf8)\" font-family=\"ui-monospace, SFMono-Regular, Menlo, monospace\" font-size=\"11.5\" font-weight=\"700\" text-anchor=\"middle\" dominant-baseline=\"central\">Risk Tier {}</text>",
        xml_escape(&header_title),
        xml_escape(risk)
    );

    let card_w = 216.0;
    let card_h = 306.0;
    let gap = 39.0;
    let start_x = 22.0;
    let card_y = 64.0;

    for (idx, st) in stages.iter().enumerate() {
        let x = start_x + idx as f64 * (card_w + gap);
        let accent = st.accent;
        let (kpi_sub_disp, _) = truncate_display(&st.kpi_sub, 16.5);

        // Split numeric KPI + unit (e.g. "42 项") for sharper monospace figure + zinc-400 unit hierarchy
        let kpi_markup = if let Some((num_part, unit_part)) = st.kpi.split_once(' ') {
            format!(
                "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"var(--hk-text-color, #f4f4f5)\" font-family=\"ui-monospace, SFMono-Regular, Menlo, monospace\" font-size=\"24\" font-weight=\"700\" dominant-baseline=\"central\">{}\
                 <tspan font-family=\"ui-sans-serif, system-ui, sans-serif\" font-size=\"12\" font-weight=\"500\" fill=\"var(--hk-muted-color, #a1a1aa)\"> {}</tspan></text>",
                x + 14.0,
                card_y + 62.0,
                xml_escape(num_part),
                xml_escape(unit_part)
            )
        } else {
            let kpi_font = if display_width(&st.kpi) > 8.5 {
                16.0
            } else {
                23.0
            };
            format!(
                "<text x=\"{:.1}\" y=\"{:.1}\" fill=\"var(--hk-text-color, #f4f4f5)\" font-family=\"ui-monospace, SFMono-Regular, Menlo, monospace\" font-size=\"{kpi_font:.1}\" font-weight=\"700\" dominant-baseline=\"central\">{}</text>",
                x + 14.0,
                card_y + 62.0,
                xml_escape(&st.kpi)
            )
        };

        let _ = write!(
            out,
            "<g class=\"hk-pano-card\" data-stage=\"{}\">\
             <rect x=\"{x:.1}\" y=\"{card_y:.1}\" width=\"{card_w:.1}\" height=\"{card_h:.1}\" rx=\"10\" fill=\"var(--hk-card-bg, #0d0f17)\" stroke=\"var(--hk-border-color, rgba(39,39,42,0.9))\" stroke-width=\"1.1\" />\
             <rect x=\"{:.1}\" y=\"{card_y:.1}\" width=\"{:.1}\" height=\"2\" rx=\"1\" fill=\"{accent}\" />\
             <rect x=\"{:.1}\" y=\"{:.1}\" width=\"30\" height=\"18\" rx=\"9\" fill=\"var(--hk-panel-bg, #0c0d14)\" stroke=\"var(--hk-border-color, rgba(39,39,42,0.9))\" stroke-width=\"0.9\" />\
             <circle cx=\"{:.1}\" cy=\"{:.1}\" r=\"2.2\" fill=\"{accent}\" />\
             <text x=\"{:.1}\" y=\"{:.1}\" fill=\"var(--hk-text-color, #f4f4f5)\" font-family=\"ui-monospace, SFMono-Regular, Menlo, monospace\" font-size=\"10.5\" font-weight=\"700\" dominant-baseline=\"central\">{}</text>\
             <text x=\"{:.1}\" y=\"{:.1}\" fill=\"var(--hk-text-color, #f4f4f5)\" font-size=\"13.5\" font-weight=\"700\" dominant-baseline=\"central\">{}</text>\
             {kpi_markup}\
             <text x=\"{:.1}\" y=\"{:.1}\" fill=\"var(--hk-muted-color, #a1a1aa)\" font-size=\"11\" font-weight=\"500\" dominant-baseline=\"central\">{}</text>\
             <line x1=\"{:.1}\" y1=\"{:.1}\" x2=\"{:.1}\" y2=\"{:.1}\" stroke=\"var(--hk-border-color, rgba(39,39,42,0.85))\" stroke-width=\"1\" />",
            st.id,
            x + 12.0,
            card_w - 24.0,
            x + 14.0,
            card_y + 14.0,
            x + 21.0,
            card_y + 23.0,
            x + 26.5,
            card_y + 23.0,
            st.num,
            x + 51.0,
            card_y + 23.0,
            xml_escape(st.title),
            x + 14.0,
            card_y + 89.0,
            xml_escape(&kpi_sub_disp),
            x + 14.0,
            card_y + 106.0,
            x + card_w - 14.0,
            card_y + 106.0
        );

        // Tree-style branch items with vertical spine & circular nodes
        let spine_x = x + 21.0;
        let tree_top = card_y + 124.0;
        let tree_bot = card_y + 236.0;
        let _ = write!(
            out,
            "<line x1=\"{spine_x:.1}\" y1=\"{tree_top:.1}\" x2=\"{spine_x:.1}\" y2=\"{tree_bot:.1}\" stroke=\"{accent}\" stroke-opacity=\"0.32\" stroke-width=\"1.1\" />"
        );
        for (bi, branch) in st.branches.iter().take(3).enumerate() {
            let by = card_y + 130.0 + bi as f64 * 42.0;
            let wrapped = wrap_display_lines(branch, 14.5, 2);
            let _ = write!(
                out,
                "<line x1=\"{spine_x:.1}\" y1=\"{by:.1}\" x2=\"{:.1}\" y2=\"{by:.1}\" stroke=\"{accent}\" stroke-opacity=\"0.42\" stroke-width=\"1.0\" />\
                 <circle cx=\"{spine_x:.1}\" cy=\"{by:.1}\" r=\"2.5\" fill=\"{accent}\" />",
                spine_x + 9.0
            );
            for (li, line_txt) in wrapped.iter().enumerate() {
                let ly = by + li as f64 * 15.5;
                let _ = write!(
                    out,
                    "<text x=\"{:.1}\" y=\"{ly:.1}\" fill=\"var(--hk-muted-color, #a1a1aa)\" font-size=\"11\" dominant-baseline=\"central\">{}</text>",
                    spine_x + 14.0,
                    xml_escape(line_txt)
                );
            }
        }

        // Bottom gate/stage health bar
        let bar_x = x + 14.0;
        let bar_w = card_w - 28.0;
        let bar_y = card_y + card_h - 20.0;
        let fill_w = (bar_w * (st.health_pct / 100.0)).clamp(4.0, bar_w);
        let _ = write!(
            out,
            "<text x=\"{bar_x:.1}\" y=\"{:.1}\" fill=\"var(--hk-muted-color, #a1a1aa)\" font-size=\"10.5\" font-weight=\"600\">{}</text>\
             <text x=\"{:.1}\" y=\"{:.1}\" fill=\"{accent}\" font-family=\"ui-monospace, SFMono-Regular, Menlo, monospace\" font-size=\"11\" font-weight=\"700\" text-anchor=\"end\">{:.0}%</text>\
             <rect x=\"{bar_x:.1}\" y=\"{bar_y:.1}\" width=\"{bar_w:.1}\" height=\"4.5\" rx=\"2.2\" fill=\"var(--hk-grid-color, rgba(63,63,70,0.35))\" />\
             <rect x=\"{bar_x:.1}\" y=\"{bar_y:.1}\" width=\"{fill_w:.1}\" height=\"4.5\" rx=\"2.2\" fill=\"{accent}\" />\
             </g>",
            bar_y - 7.0,
            xml_escape(st.health_label),
            bar_x + bar_w,
            bar_y - 7.0,
            st.health_pct
        );

        // Labeled stage connector arrow
        if idx + 1 < stages.len() {
            let ax1 = x + card_w + 3.0;
            let ax2 = x + card_w + gap - 4.0;
            let amx = 0.5 * (ax1 + ax2);
            let ym = card_y + card_h * 0.5;
            let _ = write!(
                out,
                "<line x1=\"{ax1:.1}\" y1=\"{ym:.1}\" x2=\"{ax2:.1}\" y2=\"{ym:.1}\" stroke=\"var(--hk-border-color, rgba(82,82,91,0.85))\" stroke-width=\"1.4\" marker-end=\"url(#hk-arr)\" />\
                 <rect x=\"{:.1}\" y=\"{:.1}\" width=\"34\" height=\"16\" rx=\"4\" fill=\"var(--hk-panel-bg, #0c0d14)\" stroke=\"var(--hk-border-color, rgba(39,39,42,0.9))\" stroke-width=\"0.9\" />\
                 <text x=\"{amx:.1}\" y=\"{:.1}\" fill=\"var(--hk-muted-color, #a1a1aa)\" font-size=\"9.5\" font-weight=\"600\" text-anchor=\"middle\" dominant-baseline=\"central\">{}</text>",
                amx - 17.0,
                ym - 24.0,
                ym - 16.0,
                xml_escape(st.edge_label)
            );
        }
    }

    out.push_str("</svg>");
    Ok(out)
}

pub fn render_comparison_svg_core(spec_json: &str) -> Result<String, String> {
    let spec = JsonParser::new(spec_json).parse()?;
    let title = spec
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or("基线 vs 优化效果对比");
    let raw_items = spec.get("items").and_then(|v| v.as_arr()).unwrap_or(&[]);

    struct CmpRow {
        name: String,
        unit: String,
        baseline: f64,
        optimized: f64,
        higher_is_better: bool,
    }
    let mut rows: Vec<CmpRow> = Vec::new();
    for item in raw_items {
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("指标")
            .to_string();
        let unit = item
            .get("unit")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let baseline = item.get("baseline").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let optimized = item
            .get("optimized")
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        if !baseline.is_finite() || !optimized.is_finite() {
            return Err(format!("对比指标 {name:?} 含非有限数值"));
        }
        let higher_is_better = item
            .get("higher_is_better")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        rows.push(CmpRow {
            name,
            unit,
            baseline,
            optimized,
            higher_is_better,
        });
    }

    let row_h = 64.0;
    let top_h = 84.0;
    let h = top_h + (rows.len().max(1) as f64) * row_h + 18.0;
    let (title_disp, _) = truncate_display(title, 34.0);
    let mut out = String::with_capacity(4096);
    let _ = write!(
        out,
        "<svg id=\"hk-comparison-svg\" class=\"hk-comparison-svg\" xmlns=\"http://www.w3.org/2000/svg\" \
         viewBox=\"0 0 960 {h:.0}\" preserveAspectRatio=\"xMidYMid meet\" role=\"img\" aria-label=\"{}\">\
         <rect x=\"2\" y=\"2\" width=\"956\" height=\"{:.0}\" rx=\"10\" fill=\"var(--hk-panel-bg, #0c0d14)\" stroke=\"var(--hk-border-color, rgba(39,39,42,0.9))\" stroke-width=\"1.2\" />\
         <circle cx=\"26\" cy=\"30\" r=\"3.6\" fill=\"var(--hk-sky-color, #38bdf8)\" />\
         <text x=\"38\" y=\"30\" fill=\"var(--hk-text-color, #f4f4f5)\" font-size=\"15.5\" font-weight=\"700\" dominant-baseline=\"central\">{}</text>\
         <g class=\"hk-cmp-legend\" font-size=\"11\" font-weight=\"600\">\
           <circle cx=\"614\" cy=\"30\" r=\"4\" fill=\"#71717a\" />\
           <text x=\"624\" y=\"30\" fill=\"var(--hk-muted-color, #a1a1aa)\" dominant-baseline=\"central\">基线值</text>\
           <circle cx=\"700\" cy=\"30\" r=\"4\" fill=\"#34d399\" />\
           <text x=\"710\" y=\"30\" fill=\"var(--hk-muted-color, #a1a1aa)\" dominant-baseline=\"central\">优化改善</text>\
           <circle cx=\"794\" cy=\"30\" r=\"4\" fill=\"#fbbf24\" />\
           <text x=\"804\" y=\"30\" fill=\"var(--hk-muted-color, #a1a1aa)\" dominant-baseline=\"central\">待关注</text>\
         </g>",
        xml_escape(title),
        h - 4.0,
        xml_escape(&title_disp)
    );

    if rows.is_empty() {
        out.push_str(
            "<text x=\"24\" y=\"96\" fill=\"var(--hk-muted-color, #a1a1aa)\" font-size=\"13\">\
             暂无优化前后对照记录 (当前版本即为初始基线)</text></svg>",
        );
        return Ok(out);
    }

    let bar_x = 370.0;
    let bar_max_w = 300.0;
    let grid_top = top_h - 6.0;
    let grid_bot = top_h + rows.len() as f64 * row_h - 2.0;

    // Column Header Strip
    let _ = write!(
        out,
        "<rect x=\"16\" y=\"50\" width=\"928\" height=\"24\" rx=\"6\" fill=\"var(--hk-card-bg, #0d0f17)\" stroke=\"var(--hk-border-color, rgba(39,39,42,0.9))\" stroke-width=\"1\" />\
         <text x=\"26\" y=\"62\" fill=\"var(--hk-muted-color, #a1a1aa)\" font-size=\"11\" font-weight=\"700\" dominant-baseline=\"central\">指标项目</text>\
         <text x=\"352\" y=\"62\" fill=\"var(--hk-muted-color, #a1a1aa)\" font-size=\"11\" font-weight=\"700\" text-anchor=\"end\" dominant-baseline=\"central\">基线值</text>\
         <text x=\"{:.1}\" y=\"62\" fill=\"var(--hk-muted-color, #a1a1aa)\" font-size=\"11\" font-weight=\"700\" text-anchor=\"middle\" dominant-baseline=\"central\">归一化对比条 (0% — 50% — 100%)</text>\
         <text x=\"798\" y=\"62\" fill=\"var(--hk-muted-color, #a1a1aa)\" font-size=\"11\" font-weight=\"700\" text-anchor=\"end\" dominant-baseline=\"central\">优化后真值</text>\
         <text x=\"936\" y=\"62\" fill=\"var(--hk-muted-color, #a1a1aa)\" font-size=\"11\" font-weight=\"700\" text-anchor=\"end\" dominant-baseline=\"central\">变化与方向</text>",
        bar_x + bar_max_w * 0.5
    );

    // Reference Vertical Grid Lines (0%, 25%, 50%, 75%, 100%)
    out.push_str("<g class=\"hk-cmp-grid\" stroke=\"var(--hk-grid-color, rgba(63,63,70,0.28))\" stroke-width=\"0.9\" stroke-dasharray=\"2,3\">");
    for step in 0..=4 {
        let gx = bar_x + bar_max_w * (step as f64 * 0.25);
        let _ = write!(
            out,
            "<line x1=\"{gx:.1}\" y1=\"{grid_top:.1}\" x2=\"{gx:.1}\" y2=\"{grid_bot:.1}\" />"
        );
    }
    out.push_str("</g>");

    for (idx, row) in rows.iter().enumerate() {
        let y = top_h + idx as f64 * row_h;
        let max_v = row.baseline.abs().max(row.optimized.abs()).max(1e-6);
        let w_base = (row.baseline.abs() / max_v) * bar_max_w;
        let w_opt = (row.optimized.abs() / max_v) * bar_max_w;
        let improved = if row.higher_is_better {
            row.optimized >= row.baseline
        } else {
            row.optimized <= row.baseline
        };
        let opt_color = if improved { "#34d399" } else { "#fbbf24" };

        let (badge_txt, badge_bg, badge_stroke) = if row.baseline.abs() > 1e-9 {
            let pct = ((row.optimized - row.baseline) / row.baseline.abs()) * 100.0;
            let sign_pct = if pct >= 0.0 {
                format!("+{pct:.1}%")
            } else {
                format!("{pct:.1}%")
            };
            if pct.abs() < 0.05 {
                (
                    "= 持平 0.0%".to_string(),
                    "rgba(113,113,122,0.14)",
                    "rgba(113,113,122,0.38)",
                )
            } else if improved {
                let dir_lbl = if row.optimized < row.baseline {
                    "↓ 改善"
                } else {
                    "↑ 提升"
                };
                (
                    format!("{dir_lbl} {sign_pct}"),
                    "rgba(52,211,153,0.12)",
                    "rgba(52,211,153,0.42)",
                )
            } else {
                let dir_lbl = if row.optimized > row.baseline {
                    "↑ 偏高"
                } else {
                    "↓ 降低"
                };
                (
                    format!("{dir_lbl} {sign_pct}"),
                    "rgba(251,191,36,0.12)",
                    "rgba(251,191,36,0.42)",
                )
            }
        } else {
            (
                "N/A".to_string(),
                "rgba(113,113,122,0.14)",
                "rgba(113,113,122,0.35)",
            )
        };

        let unit_sp = if row.unit.is_empty() { "" } else { " " };
        let base_str = format!(
            "{}{unit_sp}{}",
            fmt_compact_val(row.baseline),
            row.unit.trim()
        );
        let opt_str = format!(
            "{}{unit_sp}{}",
            fmt_compact_val(row.optimized),
            row.unit.trim()
        );
        let (name_disp, _) = truncate_display(&row.name, 16.0);
        let unit_meta = if row.unit.trim().is_empty() {
            "无量纲指标".to_string()
        } else {
            format!("单位: {}", row.unit.trim())
        };

        let _ = write!(
            out,
            "<g class=\"hk-cmp-row\" data-metric-index=\"{idx}\"><title>{}</title>\
             <rect x=\"16\" y=\"{:.1}\" width=\"928\" height=\"{:.1}\" rx=\"6\" fill=\"var(--hk-card-bg, #0d0f17)\" stroke=\"var(--hk-border-color, rgba(39,39,42,0.75))\" stroke-width=\"0.9\" />\
             <rect x=\"16\" y=\"{:.1}\" width=\"2.5\" height=\"{:.1}\" rx=\"1.2\" fill=\"{opt_color}\" />\
             <text x=\"28\" y=\"{:.1}\" fill=\"var(--hk-text-color, #f4f4f5)\" font-size=\"13\" font-weight=\"600\" dominant-baseline=\"central\">{}</text>\
             <text x=\"28\" y=\"{:.1}\" fill=\"var(--hk-muted-color, #a1a1aa)\" font-size=\"10.5\" dominant-baseline=\"central\">{}</text>\
             <text x=\"352\" y=\"{:.1}\" fill=\"var(--hk-muted-color, #a1a1aa)\" font-size=\"12.5\" font-family=\"ui-monospace, SFMono-Regular, Menlo, monospace\" text-anchor=\"end\" dominant-baseline=\"central\">{}</text>\
             <rect x=\"{bar_x:.1}\" y=\"{:.1}\" width=\"{bar_max_w:.1}\" height=\"9\" rx=\"2.5\" fill=\"var(--hk-grid-color, rgba(63,63,70,0.28))\" />\
             <rect x=\"{bar_x:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"9\" rx=\"2.5\" fill=\"#71717a\" />\
             <rect x=\"{bar_x:.1}\" y=\"{:.1}\" width=\"{bar_max_w:.1}\" height=\"11\" rx=\"2.5\" fill=\"var(--hk-grid-color, rgba(63,63,70,0.28))\" />\
             <rect x=\"{bar_x:.1}\" y=\"{:.1}\" width=\"{:.1}\" height=\"11\" rx=\"2.5\" fill=\"{opt_color}\" />\
             <text x=\"798\" y=\"{:.1}\" fill=\"{opt_color}\" font-size=\"13.5\" font-family=\"ui-monospace, SFMono-Regular, Menlo, monospace\" font-weight=\"700\" text-anchor=\"end\" dominant-baseline=\"central\">{}</text>\
             <rect x=\"814\" y=\"{:.1}\" width=\"124\" height=\"24\" rx=\"12\" fill=\"{badge_bg}\" stroke=\"{badge_stroke}\" stroke-width=\"1\" />\
             <text x=\"876\" y=\"{:.1}\" fill=\"{opt_color}\" font-family=\"ui-monospace, SFMono-Regular, Menlo, monospace\" font-size=\"11\" font-weight=\"700\" text-anchor=\"middle\" dominant-baseline=\"central\">{}</text>\
             </g>",
            xml_escape(&row.name),
            y + 3.0,
            row_h - 6.0,
            y + 11.0,
            row_h - 22.0,
            y + 22.0,
            xml_escape(&name_disp),
            y + 42.0,
            xml_escape(&unit_meta),
            y + 31.0,
            xml_escape(&base_str),
            y + 17.0,
            y + 17.0,
            w_base.max(3.0),
            y + 34.0,
            y + 34.0,
            w_opt.max(3.0),
            y + 31.0,
            xml_escape(&opt_str),
            y + 19.0,
            y + 31.0,
            xml_escape(&badge_txt)
        );
    }
    out.push_str("</svg>");
    Ok(out)
}

#[inline]
fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn normalize3(v: [f64; 3], fallback: [f64; 3]) -> [f64; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 1e-12 && len.is_finite() {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        fallback
    }
}

pub fn project_mesh_edges_2d_core(
    vertices: &[f32],
    indices: &[u32],
    origin: [f64; 3],
    u_dir: [f64; 3],
    v_dir: [f64; 3],
    n_dir: [f64; 3],
    crease_deg: f64,
) -> (Vec<[f64; 4]>, Vec<[f64; 4]>) {
    let n_verts = vertices.len() / 3;
    if n_verts == 0 || indices.len() < 3 {
        return (Vec::new(), Vec::new());
    }

    let u = normalize3(u_dir, [1.0, 0.0, 0.0]);
    let v = normalize3(v_dir, [0.0, 1.0, 0.0]);
    let n = normalize3(n_dir, [0.0, 0.0, 1.0]);
    let cos_thresh = crease_deg.clamp(1.0, 179.0).to_radians().cos();

    let mut qmap: BTreeMap<(i64, i64, i64), usize> = BTreeMap::new();
    let mut weld_pts: Vec<[f64; 3]> = Vec::with_capacity(n_verts);
    let mut vert_to_weld: Vec<usize> = Vec::with_capacity(n_verts);

    for i in 0..n_verts {
        let px = vertices[3 * i] as f64;
        let py = vertices[3 * i + 1] as f64;
        let pz = vertices[3 * i + 2] as f64;
        if !px.is_finite() || !py.is_finite() || !pz.is_finite() {
            vert_to_weld.push(usize::MAX);
            continue;
        }
        let qk = (
            (px / 0.05).round() as i64,
            (py / 0.05).round() as i64,
            (pz / 0.05).round() as i64,
        );
        let wid = if let Some(&existing) = qmap.get(&qk) {
            existing
        } else {
            let id = weld_pts.len();
            qmap.insert(qk, id);
            weld_pts.push([px, py, pz]);
            id
        };
        vert_to_weld.push(wid);
    }

    let mut edge_normals: BTreeMap<(usize, usize), Vec<[f64; 3]>> = BTreeMap::new();
    for tri in indices.as_chunks::<3>().0 {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if i0 >= n_verts || i1 >= n_verts || i2 >= n_verts {
            continue;
        }
        let (w0, w1, w2) = (vert_to_weld[i0], vert_to_weld[i1], vert_to_weld[i2]);
        if w0 == usize::MAX || w1 == usize::MAX || w2 == usize::MAX {
            continue;
        }
        if w0 == w1 || w1 == w2 || w2 == w0 {
            continue;
        }
        let p0 = weld_pts[w0];
        let p1 = weld_pts[w1];
        let p2 = weld_pts[w2];
        let e1 = [p1[0] - p0[0], p1[1] - p0[1], p1[2] - p0[2]];
        let e2 = [p2[0] - p0[0], p2[1] - p0[1], p2[2] - p0[2]];
        let cross = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let area2 = (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt();
        if area2 <= 1e-12 || !area2.is_finite() {
            continue;
        }
        let tri_n = [cross[0] / area2, cross[1] / area2, cross[2] / area2];
        for (a, b) in [(w0, w1), (w1, w2), (w2, w0)] {
            let key = (a.min(b), a.max(b));
            edge_normals.entry(key).or_default().push(tri_n);
        }
    }

    let proj_2d = |p: [f64; 3]| -> (f64, f64) {
        let d = [p[0] - origin[0], p[1] - origin[1], p[2] - origin[2]];
        (dot3(d, u), dot3(d, v))
    };
    let q2 =
        |x: f64, y: f64| -> (i64, i64) { ((x / 0.05).round() as i64, (y / 0.05).round() as i64) };

    let mut seen_sil: BTreeSet<((i64, i64), (i64, i64))> = BTreeSet::new();
    let mut seen_crease: BTreeSet<((i64, i64), (i64, i64))> = BTreeSet::new();
    let mut sil_edges: Vec<[f64; 4]> = Vec::new();
    let mut crease_raw: Vec<[f64; 4]> = Vec::new();

    for ((wa, wb), norms) in edge_normals {
        if norms.is_empty() {
            continue;
        }
        let is_sil = if norms.len() == 1 {
            true
        } else {
            let has_pos = norms.iter().any(|tn| dot3(*tn, n) >= 0.0);
            let has_neg = norms.iter().any(|tn| dot3(*tn, n) < 0.0);
            has_pos && has_neg
        };
        let is_crease = if !is_sil && norms.len() >= 2 {
            let faces_cam = norms.iter().any(|tn| dot3(*tn, n) >= -1e-4);
            if !faces_cam {
                false
            } else {
                let mut sharp = false;
                for i in 0..norms.len() {
                    for j in (i + 1)..norms.len() {
                        if dot3(norms[i], norms[j]) < cos_thresh {
                            sharp = true;
                            break;
                        }
                    }
                    if sharp {
                        break;
                    }
                }
                sharp
            }
        } else {
            false
        };

        if !is_sil && !is_crease {
            continue;
        }

        let (u1, v1) = proj_2d(weld_pts[wa]);
        let (u2, v2) = proj_2d(weld_pts[wb]);
        let len2d = (u2 - u1).hypot(v2 - v1);
        if len2d < 0.15 || !len2d.is_finite() {
            continue;
        }
        let qa = q2(u1, v1);
        let qb = q2(u2, v2);
        let seg_key = if qa <= qb { (qa, qb) } else { (qb, qa) };
        if is_sil {
            if seen_sil.insert(seg_key) {
                sil_edges.push([u1, v1, u2, v2]);
            }
        } else if seen_crease.insert(seg_key) {
            crease_raw.push([u1, v1, u2, v2]);
        }
    }

    let mut crease_edges: Vec<[f64; 4]> = crease_raw
        .into_iter()
        .filter(|seg| {
            let qa = q2(seg[0], seg[1]);
            let qb = q2(seg[2], seg[3]);
            let seg_key = if qa <= qb { (qa, qb) } else { (qb, qa) };
            !seen_sil.contains(&seg_key)
        })
        .collect();

    let cap_edges = |edges: &mut Vec<[f64; 4]>| {
        const MAX_EDGES: usize = 1800;
        if edges.len() > MAX_EDGES {
            edges.sort_by(|a, b| {
                let la = (a[2] - a[0]).hypot(a[3] - a[1]);
                let lb = (b[2] - b[0]).hypot(b[3] - b[1]);
                lb.total_cmp(&la)
            });
            edges.truncate(MAX_EDGES);
        }
    };
    cap_edges(&mut sil_edges);
    cap_edges(&mut crease_edges);

    (sil_edges, crease_edges)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_json_sorts_keys_cleans_negative_zero_and_rejects_non_finite() {
        let (c1, h1) =
            canonicalize_workbench_json_core(r#"{"z": -0.0, "a": [1, -0, 2.5], "m": "ok"}"#)
                .expect("valid json");
        let (c2, h2) = canonicalize_workbench_json_core(r#"{"m":"ok","a":[1,0,2.5],"z":0.0}"#)
            .expect("valid json");
        assert_eq!(c1, c2);
        assert_eq!(h1, h2);
        assert!(!c1.contains("-0"));
        assert!(canonicalize_workbench_json_core(r#"{"x": NaN}"#).is_err());
    }

    #[test]
    fn render_section_panorama_and_comparison_emit_valid_svg() {
        let sec = render_section_svg_core(
            r#"{"section_id":"xz_0","title":"XZ Profile","plane_label":"Y=0","loops":[{"kind":"solid","closed":true,"points":[[0,0],[20,0],[20,10],[0,10]]},{"kind":"cavity","closed":true,"points":[[5,2],[15,2],[15,8],[5,8]]}],"dims":[{"p1":[0,0],"p2":[20,0],"label":"20.0 mm","offset_mm":-5.0}]}"#,
        )
        .expect("section svg");
        assert!(
            sec.starts_with("<svg ")
                && sec.contains("hk-solid")
                && sec.contains("hk-cavity")
                && sec.contains("20.0 mm")
        );

        let pano = render_panorama_svg_core(
            r#"{"package":"cr2032-battery-case","risk_class":"B","param_count":42,"step_count":4,"gates_passed":18,"gates_total":18,"plate_count":2}"#,
        )
        .expect("pano svg");
        assert!(pano.contains("hk-panorama-svg") && pano.contains("cr2032-battery-case"));

        let cmp = render_comparison_svg_core(
            r#"{"title":"优化效果对比","items":[{"name":"最大悬垂角","unit":"deg","baseline":62.0,"optimized":41.0,"higher_is_better":false}]}"#,
        )
        .expect("cmp svg");
        assert!(cmp.contains("hk-comparison-svg") && cmp.contains("-33.9%"));
    }

    #[test]
    fn canonical_json_linear_time_on_large_utf8_and_base64_strings() {
        let blob = "A".repeat(2_000_000);
        let raw = format!(r#"{{"note":"中文\n测试\"转义\"","blob":"{blob}","z":-0.0}}"#);
        let (canon, _) = canonicalize_workbench_json_core(&raw).expect("large json");
        assert!(canon.contains(r#""note":"中文\n测试\"转义\"""#));
        assert!(canon.ends_with(r#","z":0.0}"#));
        assert!(canon.len() > 2_000_000);
    }

    #[test]
    fn section_svg_supports_hatch_legend_reference_and_zero_header_overlap() {
        let long_title = "精密防弹级电池盒正交主截面剖视图与多零件装配间隙工程校核图（超长中文标题用于验证安全省略）";
        let spec = format!(
            r##"{{
                "section_id": "xz_multi",
                "title": "{long_title}",
                "plane_label": "Y=0.0 · O=(0,0,0)",
                "unit": "mm",
                "scale_note": "1:1",
                "legend": [
                    {{"part_key": "shell_top", "part_label": "上盖壳体", "color_hex": "#38bdf8", "hatch_angle_deg": 45.0, "is_reference": false}},
                    {{"part_key": "shell_bot", "part_label": "下底托架", "color_hex": "#34d399", "is_reference": false}},
                    {{"part_key": "ref_cell", "part_label": "CR2032 原物参照", "color_hex": "#fbbf24", "is_reference": true}}
                ],
                "loops": [
                    {{"kind": "solid", "closed": true, "part_key": "shell_top", "label": "上盖", "points": [[-50,0],[50,0],[50,25],[-50,25]]}},
                    {{"kind": "solid", "closed": true, "part_key": "shell_bot", "label": "底壳", "points": [[-50,-25],[50,-25],[50,-2],[-50,-2]]}},
                    {{"kind": "solid", "closed": false, "part_key": "shell_top", "label": "导引线", "points": [[-40,10],[40,10]]}},
                    {{"kind": "solid", "closed": true, "part_key": "ref_cell", "is_reference": true, "points": [[-10,-10],[10,-10],[10,10],[-10,10]]}},
                    {{"kind": "cavity", "closed": true, "label": "内腔", "points": [[-30,4],[30,4],[30,20],[-30,20]]}}
                ],
                "dims": [
                    {{"p1": [-50,25], "p2": [50,25], "label": "100.0 mm", "offset_mm": 8.0}},
                    {{"p1": [-45,25], "p2": [45,25], "label": "90.0 mm", "offset_mm": 8.0}}
                ]
            }}"##
        );
        let svg1 = render_section_svg_core(&spec).expect("multi-part section");
        let svg2 = render_section_svg_core(&spec).expect("deterministic repeat");
        assert_eq!(svg1, svg2);

        // Required classes, patterns, arrows, halos, legend, reference & theme vars
        for needle in [
            "hk-solid",
            "hk-cavity",
            "hk-reference",
            "hk-rulers",
            "hk-section-legend",
            "hk-legend-item",
            "hk-hatch-xz_multi-0",
            "hk-hatch-xz_multi-1",
            "hk-arr-start-xz_multi",
            "hk-arr-end-xz_multi",
            "UNIT: mm · 1:1",
            "data-part-key=\"shell_top\"",
            "data-color=\"#38bdf8\"",
            "fill=\"url(#hk-hatch-xz_multi-0)\"",
            "fill=\"none\"",
            "var(--hk-panel-bg",
            "var(--hk-card-bg",
            "var(--hk-text-color",
            "var(--hk-muted-color",
            "var(--hk-border-color",
            "var(--hk-dim-color",
            "var(--hk-dim-halo",
            "var(--hk-grid-color",
            "var(--hk-axis-color",
            "var(--hk-sec-cavity-fill",
            "var(--hk-sec-cavity-stroke",
            long_title, // preserved in <title>
        ] {
            assert!(
                svg1.contains(needle),
                "missing expected SVG fragment: {needle}"
            );
        }

        // Reference loop must NOT use solid hatch fill
        assert!(
            svg1.contains("id=\"sec-xz_multi-ref-3\"") && svg1.contains("CR2032 原物参照 (参考)")
        );

        // Header bar y must be strictly above ISO frame y (more negative in SVG Y-down)
        let hdr_rect_y =
            extract_attr_f64(&svg1, "class=\"hk-section-meta\"", " y=\"").expect("header rect y");
        let frame_rect_y =
            extract_attr_f64(&svg1, "class=\"hk-iso-frame\"", " y=\"").expect("frame rect y");
        assert!(
            hdr_rect_y < frame_rect_y,
            "header bar ({hdr_rect_y}) must sit strictly above drawing frame ({frame_rect_y})"
        );
    }

    #[test]
    fn section_svg_scales_hatch_cleanly_across_20mm_and_400mm_parts() {
        let small = render_section_svg_core(
            r#"{"section_id":"s20","title":"20mm","loops":[{"kind":"solid","closed":true,"points":[[0,0],[20,0],[20,12],[0,12]]}]}"#,
        )
        .expect("20mm");
        let large = render_section_svg_core(
            r#"{"section_id":"s400","title":"400mm","loops":[{"kind":"solid","closed":true,"points":[[0,0],[400,0],[400,240],[0,240]]}]}"#,
        )
        .expect("400mm");
        let w_small = extract_attr_f64(&small, "id=\"hk-hatch-s20-0\"", " width=\"")
            .expect("small hatch width");
        let w_large = extract_attr_f64(&large, "id=\"hk-hatch-s400-0\"", " width=\"")
            .expect("large hatch width");
        assert!(
            w_large > w_small * 10.0,
            "400mm hatch ({w_large}) should scale proportionally vs 20mm hatch ({w_small})"
        );
    }

    #[test]
    fn panorama_and_comparison_svgs_include_publication_features() {
        let pano = render_panorama_svg_core(
            r#"{"package":"cr2032-battery-case","risk_class":"B","param_count":42,"step_count":4,"gates_passed":17,"gates_total":18,"plate_count":2,"stock_summary":"PETG-CF 4卷锁定","traveler_summary":"S0~S8 已过","sync_status":"哈希一致"}"#,
        )
        .expect("pano");
        assert!(pano.contains("viewBox=\"0 0 1280 390\""));
        for needle in [
            "01",
            "02",
            "03",
            "04",
            "05",
            "参数驱动",
            "17/18",
            "94%",
            "Risk Tier B",
        ] {
            assert!(pano.contains(needle), "panorama missing {needle}");
        }

        let cmp = render_comparison_svg_core(
            r#"{"title":"优化效果对比","items":[{"name":"最大悬垂角","unit":"deg","baseline":62.0,"optimized":41.0,"higher_is_better":false},{"name":"安全系数","unit":"SF","baseline":1.45,"optimized":2.15,"higher_is_better":true}]}"#,
        )
        .expect("cmp");
        for needle in [
            "hk-comparison-svg",
            "hk-cmp-legend",
            "hk-cmp-grid",
            "↓ 改善 -33.9%",
            "↑ 提升 +48.3%",
            "62.0 deg",
            "41.0 deg",
            "1.45 SF",
            "2.15 SF",
        ] {
            assert!(cmp.contains(needle), "comparison missing {needle}");
        }
    }

    #[test]
    fn fdm_obsidian_palette_and_tight_section_viewport_occupancy() {
        let wide = render_section_svg_core(
            r#"{"section_id":"wide_lid","title":"Wide Lid","plane_label":"Y=0","loops":[{"kind":"solid","closed":true,"points":[[-50,0],[50,0],[50,15],[-50,15]]}]}"#,
        )
        .expect("wide section");
        for token in [
            "var(--hk-panel-bg, #0c0d14)",
            "var(--hk-card-bg, #0d0f17)",
            "var(--hk-border-color, rgba(39,39,42,0.9))",
            "var(--hk-grid-color, rgba(63,63,70,0.28))",
            "var(--hk-sky-color, #38bdf8)",
        ] {
            assert!(wide.contains(token), "section missing FDM token: {token}");
        }
        let frame_w =
            extract_attr_f64(&wide, "class=\"hk-iso-frame\"", " width=\"").expect("frame width");
        let frame_h =
            extract_attr_f64(&wide, "class=\"hk-iso-frame\"", " height=\"").expect("frame height");
        // Converged padding keeps 100mm x 15mm profile tightly framed (<120mm wide, <40mm tall)
        assert!(frame_w < 120.0, "frame_w too padded: {frame_w}");
        assert!(frame_h < 40.0, "frame_h too padded: {frame_h}");

        let pano = render_panorama_svg_core(
            r#"{"package":"demo","risk_class":"A","param_count":10,"step_count":2,"gates_passed":5,"gates_total":5,"plate_count":1}"#,
        )
        .expect("pano");
        assert!(pano.contains("hk-pano-bg-grid"));
        assert!(pano.contains("var(--hk-card-bg, #0d0f17)"));
        assert!(!pano.contains("fill-opacity=\"0.15\""));

        let cmp = render_comparison_svg_core(
            r#"{"title":"对比","items":[{"name":"重量","unit":"g","baseline":50.0,"optimized":40.0,"higher_is_better":false}]}"#,
        )
        .expect("cmp");
        assert!(cmp.contains("var(--hk-panel-bg, #0c0d14)"));
        assert!(cmp.contains("var(--hk-card-bg, #0d0f17)"));
        assert!(cmp.contains("rgba(63,63,70,0.28)"));
    }

    #[test]
    fn project_mesh_edges_2d_extracts_box_silhouette_and_creases_deterministically() {
        // Unit-ish 20x10x8 box centered at origin, viewed along +Z (n_dir=[0,0,1])
        let hx = 10.0_f32;
        let hy = 5.0_f32;
        let hz = 4.0_f32;
        let verts = vec![
            -hx, -hy, -hz, hx, -hy, -hz, hx, hy, -hz, -hx, hy, -hz, -hx, -hy, hz, hx, -hy, hz, hx,
            hy, hz, -hx, hy, hz,
        ];
        #[rustfmt::skip]
        let idxs: Vec<u32> = vec![
            0, 2, 1, 0, 3, 2, // bottom (-Z)
            4, 5, 6, 4, 6, 7, // top (+Z)
            0, 1, 5, 0, 5, 4, // front (-Y)
            1, 2, 6, 1, 6, 5, // right (+X)
            2, 3, 7, 2, 7, 6, // back (+Y)
            3, 0, 4, 3, 4, 7, // left (-X)
        ];
        let (sil1, cr1) = project_mesh_edges_2d_core(
            &verts,
            &idxs,
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            35.0,
        );
        let (sil2, cr2) = project_mesh_edges_2d_core(
            &verts,
            &idxs,
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            35.0,
        );
        assert_eq!(sil1, sil2);
        assert_eq!(cr1, cr2);
        // Box viewed along +Z projects to 4 outer edges (silhouette/crease); coplanar diagonals are ignored
        assert_eq!(sil1.len(), 4);
        assert!(cr1.is_empty());
    }

    #[test]
    fn section_svg_supports_projections_reference_clamping_and_callouts() {
        let spec = r##"{
            "section_id": "proj_test",
            "title": "支架与参照平板正交剖视图",
            "plane_label": "Y=0",
            "legend": [
                {"part_key": "base_bracket", "part_label": "主支撑底座 (PETG-CF)", "color_hex": "#38bdf8", "is_reference": false},
                {"part_key": "lift_arm", "part_label": "主升降臂", "color_hex": "#34d399", "is_reference": false},
                {"part_key": "ipad_13", "part_label": "13寸参照平板", "color_hex": "#fbbf24", "is_reference": true}
            ],
            "loops": [
                {"kind": "solid", "closed": true, "part_key": "base_bracket", "points": [[-40,0],[40,0],[40,20],[-40,20]]}
            ],
            "projections": [
                {"part_key": "lift_arm", "is_reference": false, "sil": [[-25,20,-25,65],[-25,65,25,65],[25,65,25,20]], "crease": [[-20,20,-20,60]]},
                {"part_key": "ipad_13", "is_reference": true, "sil": [[-140,65,140,65],[140,65,140,280],[-140,280,-140,65]]}
            ],
            "dims": [
                {"p1": [-40,0], "p2": [40,0], "label": "80.0 mm", "offset_mm": -6.0}
            ]
        }"##;
        let svg = render_section_svg_core(spec).expect("proj svg");
        for needle in [
            "hk-projection",
            "hk-callouts",
            "hk-callout-item",
            "主支撑底座",
            "主升降臂",
            "[1]",
            "[2]",
            "var(--hk-card-bg, #0d0f17)",
            "var(--hk-proj-sil",
            "var(--hk-proj-crease",
        ] {
            assert!(svg.contains(needle), "missing {needle}");
        }
        // Core span X is 80mm; reference 280mm must be clamped (frame width < 160mm instead of >300mm)
        let frame_w =
            extract_attr_f64(&svg, "class=\"hk-iso-frame\"", " width=\"").expect("frame_w");
        assert!(
            frame_w < 160.0,
            "giant reference inflated frame width: {frame_w}"
        );
    }

    fn extract_attr_f64(haystack: &str, anchor: &str, attr_prefix: &str) -> Option<f64> {
        let start = haystack.find(anchor)?;
        let rest = &haystack[start..];
        let attr_idx = rest.find(attr_prefix)? + attr_prefix.len();
        let val_str = &rest[attr_idx..];
        let end = val_str.find('"')?;
        val_str[..end].parse::<f64>().ok()
    }
}
