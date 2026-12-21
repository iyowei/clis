use std::collections::{BTreeMap, HashSet};

use quick_xml::Reader;
use quick_xml::events::Event;

#[derive(Debug, Clone)]
pub struct XmlElement {
    /// Raw tag name (possibly prefixed, e.g. `p:component` or `object`).
    pub raw_tag: String,
    /// Local tag name stripped of any XML namespace prefix.
    pub local_name: String,
    /// Raw attributes in encounter order as `(raw_key, value)`.
    pub raw_attrs: Vec<(String, String)>,
    /// Attributes indexed by raw key.
    pub attrs: BTreeMap<String, String>,
    /// Attributes indexed by local name (last wins if distinct prefixes share local name).
    pub local_attrs: BTreeMap<String, String>,
    /// Direct child elements.
    pub children: Vec<XmlElement>,
    /// Concatenated text content of this element.
    pub text: String,
}

impl XmlElement {
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs.get(key).map(String::as_str)
    }

    pub fn attr_local(&self, local: &str) -> Option<&str> {
        self.local_attrs.get(local).map(String::as_str)
    }

    pub fn children_named<'a>(&'a self, local: &'a str) -> impl Iterator<Item = &'a XmlElement> {
        self.children.iter().filter(move |c| c.local_name == local)
    }

    pub fn children_by_local<'a>(&'a self, local: &'a str) -> impl Iterator<Item = &'a XmlElement> {
        self.children_named(local)
    }

    pub fn descendants_by_local<'a>(&'a self, local: &'a str) -> Vec<&'a XmlElement> {
        self.iter_all()
            .into_iter()
            .filter(|el| el.local_name == local)
            .collect()
    }

    pub fn find_child(&self, local: &str) -> Option<&XmlElement> {
        self.children.iter().find(|c| c.local_name == local)
    }

    /// Pre-order traversal over self and all descendants.
    pub fn iter_all(&self) -> Vec<&XmlElement> {
        let mut out = Vec::new();
        let mut stack = vec![self];
        while let Some(el) = stack.pop() {
            out.push(el);
            for ch in el.children.iter().rev() {
                stack.push(ch);
            }
        }
        out
    }
}

#[inline]
fn is_xml_name_start_char(ch: char) -> bool {
    ch.is_ascii_alphabetic()
        || ch == '_'
        || matches!(
            ch as u32,
            0x00C0..=0x00D6
                | 0x00D8..=0x00F6
                | 0x00F8..=0x02FF
                | 0x0370..=0x037D
                | 0x037F..=0x1FFF
                | 0x200C..=0x200D
                | 0x2070..=0x218F
                | 0x2C00..=0x2FEF
                | 0x3001..=0xD7FF
                | 0xF900..=0xFDCF
                | 0xFDF0..=0xFFFD
                | 0x10000..=0xEFFFF
        )
}

#[inline]
fn is_xml_name_char(ch: char) -> bool {
    is_xml_name_start_char(ch)
        || ch.is_ascii_digit()
        || ch == '-'
        || ch == '.'
        || matches!(ch as u32, 0x00B7 | 0x0300..=0x036F | 0x203F..=0x2040)
}

/// Fast ASCII check for valid XML 1.0 NCName segment; falls back to full Unicode rules if non-ASCII.
#[inline]
fn validate_ncname(part: &str, full_name: &str, source: &str, kind: &str) -> Result<(), String> {
    let bytes = part.as_bytes();
    if bytes.is_empty() {
        return Err(format!("{source}: 非法空段 XML {kind} 名称 {full_name:?}"));
    }
    let b0 = bytes[0];
    if b0 < 0x80 {
        if !(b0.is_ascii_alphabetic() || b0 == b'_') {
            return Err(format!(
                "{source}: 严格 XML 1.0 非法 {kind} 名称 {full_name:?} (段 {part:?} 首字符 {:?} 非法)",
                b0 as char
            ));
        }
        if bytes[1..]
            .iter()
            .all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
        {
            return Ok(());
        }
    }
    let mut chars = part.chars();
    let Some(first) = chars.next() else {
        return Err(format!("{source}: 非法空段 XML {kind} 名称 {full_name:?}"));
    };
    if !is_xml_name_start_char(first) {
        return Err(format!(
            "{source}: 严格 XML 1.0 非法 {kind} 名称 {full_name:?} (段 {part:?} 首字符 {first:?} 非法)"
        ));
    }
    for ch in chars {
        if !is_xml_name_char(ch) {
            return Err(format!(
                "{source}: 严格 XML 1.0 非法 {kind} 名称 {full_name:?} (含非法字符 {ch:?})"
            ));
        }
    }
    Ok(())
}

/// Strictly validate an XML 1.0 + Namespaces QName (`NCName` or `NCName:NCName`).
/// Notably rejects illegal digit-leading local names such as `BambuStudio:3mfVersion`.
#[inline]
fn validate_qname(name: &str, source: &str, kind: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err(format!("{source}: 空 XML {kind} 名称"));
    }
    if let Some((pfx, rest)) = name.split_once(':') {
        if rest.contains(':') {
            return Err(format!("{source}: 非法多冒号 XML {kind} 名称 {name:?}"));
        }
        validate_ncname(pfx, name, source, kind)?;
        validate_ncname(rest, name, source, kind)
    } else {
        validate_ncname(name, name, source, kind)
    }
}

#[inline]
fn split_local(raw: &str) -> &str {
    match raw.rsplit_once(':') {
        Some((_, local)) => local,
        None => raw,
    }
}

/// Zero-allocation duplicate attribute detector for typical XML tags (<= 16 attrs on stack).
#[inline]
fn validate_element_attrs_strict(
    e: &quick_xml::events::BytesStart<'_>,
    qname: &str,
    empty_tag: bool,
    source: &str,
) -> Result<(), String> {
    let mut seen_stack: [&[u8]; 16] = [b""; 16];
    let mut seen_len = 0usize;
    let mut seen_overflow: Option<HashSet<&[u8]>> = None;

    for attr_res in e.attributes() {
        let attr = attr_res.map_err(|err| format!("{source}: 属性语法错误: {err}"))?;
        let key_bytes = attr.key.into_inner();
        let k = std::str::from_utf8(key_bytes).map_err(|_| format!("{source}: 属性名非 UTF-8"))?;
        validate_qname(k, source, "属性")?;

        let is_dup = if let Some(ref mut set) = seen_overflow {
            !set.insert(key_bytes)
        } else if seen_stack[..seen_len].contains(&key_bytes) {
            true
        } else if seen_len < seen_stack.len() {
            seen_stack[seen_len] = key_bytes;
            seen_len += 1;
            false
        } else {
            let mut set: HashSet<&[u8]> = seen_stack.iter().copied().collect();
            let dup = !set.insert(key_bytes);
            seen_overflow = Some(set);
            dup
        };
        if is_dup {
            return Err(if empty_tag {
                format!("{source}: 元素 <{qname}/> 存在重复属性 {k:?}")
            } else {
                format!("{source}: 元素 <{qname}> 存在重复属性 {k:?}")
            });
        }
        let _ = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map_err(|err| format!("{source}: 属性 {k:?} 转义错误: {err}"))?;
    }
    Ok(())
}

/// Fast anti-XXE prologue check matching Python `_parse_safe_xml`.
fn check_anti_xxe(data: &[u8], source: &str) -> Result<(), String> {
    let probe_len = data.len().min(65_536);
    let upper = data[..probe_len].to_ascii_uppercase();
    if upper.windows(9).any(|w| w == b"<!DOCTYPE") || upper.windows(8).any(|w| w == b"<!ENTITY") {
        return Err(format!("{source}: 拒绝包含 DOCTYPE 或 ENTITY 的 XML"));
    }
    Ok(())
}

fn is_valid_uuid36_str(val: Option<&str>) -> bool {
    let Some(s) = val else {
        return false;
    };
    let b = s.as_bytes();
    if b.len() != 36 {
        return false;
    }
    for (idx, &ch) in b.iter().enumerate() {
        if matches!(idx, 8 | 13 | 18 | 23) {
            if ch != b'-' {
                return false;
            }
        } else if !ch.is_ascii_hexdigit() {
            return false;
        }
    }
    true
}

/// Streaming strict XML 1.0 validator (zero DOM allocation; used for large `.model` mesh files).
pub fn validate_strict_xml_bytes(data: &[u8], source: &str) -> Result<(), String> {
    check_anti_xxe(data, source)?;
    let _ = std::str::from_utf8(data).map_err(|e| format!("{source}: 非法 UTF-8 XML: {e}"))?;

    let mut reader = Reader::from_reader(data);
    reader.config_mut().check_end_names = true;
    reader.config_mut().check_comments = true;

    let mut buf = Vec::with_capacity(4096);
    let mut depth: usize = 0;
    let mut saw_root = false;

    loop {
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(Event::DocType(_)) => {
                return Err(format!("{source}: 拒绝包含 DOCTYPE 或 ENTITY 的 XML"));
            }
            Ok(Event::Start(ref e)) => {
                if depth == 0 {
                    if saw_root {
                        return Err(format!("{source}: XML 包含多个根元素"));
                    }
                    saw_root = true;
                }
                let qname_raw = e.name();
                let qname = std::str::from_utf8(qname_raw.as_ref())
                    .map_err(|_| format!("{source}: 元素名非 UTF-8"))?;
                validate_qname(qname, source, "元素")?;
                validate_element_attrs_strict(e, qname, false, source)?;
                depth += 1;
            }
            Ok(Event::Empty(ref e)) => {
                if depth == 0 {
                    if saw_root {
                        return Err(format!("{source}: XML 包含多个根元素"));
                    }
                    saw_root = true;
                }
                let qname_raw = e.name();
                let qname = std::str::from_utf8(qname_raw.as_ref())
                    .map_err(|_| format!("{source}: 元素名非 UTF-8"))?;
                validate_qname(qname, source, "元素")?;
                validate_element_attrs_strict(e, qname, true, source)?;
            }
            Ok(Event::End(_)) => {
                if depth == 0 {
                    return Err(format!("{source}: 多余结束标签"));
                }
                depth -= 1;
            }
            Ok(Event::Text(ref t)) => {
                let _ = t
                    .xml_content(quick_xml::XmlVersion::Implicit1_0)
                    .map_err(|err| format!("{source}: XML 文本节点解码错误: {err}"))?;
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => return Err(format!("{source}: XML 1.0 语法错误: {e}")),
        }
    }

    if !saw_root {
        return Err(format!("{source}: 空 XML 文档"));
    }
    if depth != 0 {
        return Err(format!("{source}: XML 标签未闭合 (depth={depth})"));
    }
    Ok(())
}

/// Single-pass streaming strict XML 1.0 validation + 3MF Production Extension sub-model header check.
/// Returns `Ok(core_production_issues)` if XML 1.0 is strictly valid, or `Err(xml_error)` otherwise.
pub fn validate_strict_xml_submodel_bytes(
    data: &[u8],
    source: &str,
    ns_production: &str,
) -> Result<Vec<String>, String> {
    check_anti_xxe(data, source)?;
    let _ = std::str::from_utf8(data).map_err(|e| format!("{source}: 非法 UTF-8 XML: {e}"))?;

    let mut core_issues: Vec<String> = Vec::new();
    let head_len = data.len().min(4096);
    if !data[..head_len]
        .windows(ns_production.len())
        .any(|w| w == ns_production.as_bytes())
    {
        core_issues.push(format!(
            "{source}: 缺少 Production Extension 命名空间声明 xmlns:p"
        ));
    }

    let mut reader = Reader::from_reader(data);
    reader.config_mut().check_end_names = true;
    reader.config_mut().check_comments = true;

    let mut buf = Vec::with_capacity(4096);
    let mut depth: usize = 0;
    let mut saw_root = false;
    let mut seen_sub_ids: HashSet<String> = HashSet::new();
    let mut prod_prefixes: Vec<String> = Vec::new();

    let inspect_header = |e: &quick_xml::events::BytesStart<'_>,
                          local: &str,
                          core_issues: &mut Vec<String>,
                          seen_sub_ids: &mut HashSet<String>,
                          prod_prefixes: &mut Vec<String>| {
        let mut attrs: BTreeMap<String, String> = BTreeMap::new();
        for a in e.attributes().flatten() {
            if let (Ok(k), Ok(v)) = (
                std::str::from_utf8(a.key.as_ref()),
                a.normalized_value(quick_xml::XmlVersion::Implicit1_0),
            ) {
                attrs.insert(k.to_string(), v.into_owned());
            }
        }
        match local {
            "model" => {
                for (k, v) in &attrs {
                    if v == ns_production
                        && let Some(pfx) = k.strip_prefix("xmlns:")
                    {
                        prod_prefixes.push(pfx.to_string());
                    }
                }
                let unit = attrs.get("unit").map(String::as_str);
                if unit != Some("millimeter") {
                    core_issues.push(format!("{source}: unit={unit:?} != 'millimeter'"));
                }
                let has_p = attrs
                    .get("requiredextensions")
                    .is_some_and(|s| s.split_whitespace().any(|tok| tok == "p"));
                if !has_p {
                    core_issues.push(format!("{source}: <model> 缺少 requiredextensions='p'"));
                }
            }
            "object" => {
                let oid = attrs.get("id").map(String::as_str).unwrap_or("");
                if oid.is_empty() || !seen_sub_ids.insert(oid.to_string()) {
                    core_issues.push(format!("{source}: 缺失或重复对象 id={oid:?}"));
                }
                let uuid_v = prod_prefixes
                    .iter()
                    .find_map(|p| attrs.get(&format!("{p}:UUID")).map(String::as_str))
                    .or_else(|| attrs.get("p:UUID").map(String::as_str));
                if !is_valid_uuid36_str(uuid_v) {
                    core_issues.push(format!(
                        "{source}: <object id={oid:?}> 缺少合法 36 位 p:UUID"
                    ));
                }
            }
            "component" => {
                core_issues.push(format!(
                    "{source}: 禁止二级嵌套外部组件引用 (外部引用深度必须严格为 1 层)"
                ));
            }
            "build" => {
                let uuid_v = prod_prefixes
                    .iter()
                    .find_map(|p| attrs.get(&format!("{p}:UUID")).map(String::as_str))
                    .or_else(|| attrs.get("p:UUID").map(String::as_str));
                if !is_valid_uuid36_str(uuid_v) {
                    core_issues.push(format!("{source}: <build> 缺少合法 36 位 p:UUID"));
                }
            }
            _ => {}
        }
    };

    loop {
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(Event::DocType(_)) => {
                return Err(format!("{source}: 拒绝包含 DOCTYPE 或 ENTITY 的 XML"));
            }
            Ok(Event::Start(ref e)) => {
                if depth == 0 {
                    if saw_root {
                        return Err(format!("{source}: XML 包含多个根元素"));
                    }
                    saw_root = true;
                }
                let qname_raw = e.name();
                let qname = std::str::from_utf8(qname_raw.as_ref())
                    .map_err(|_| format!("{source}: 元素名非 UTF-8"))?;
                validate_qname(qname, source, "元素")?;
                validate_element_attrs_strict(e, qname, false, source)?;
                let local = split_local(qname);
                if matches!(local, "model" | "object" | "component" | "build") {
                    inspect_header(
                        e,
                        local,
                        &mut core_issues,
                        &mut seen_sub_ids,
                        &mut prod_prefixes,
                    );
                }
                depth += 1;
            }
            Ok(Event::Empty(ref e)) => {
                if depth == 0 {
                    if saw_root {
                        return Err(format!("{source}: XML 包含多个根元素"));
                    }
                    saw_root = true;
                }
                let qname_raw = e.name();
                let qname = std::str::from_utf8(qname_raw.as_ref())
                    .map_err(|_| format!("{source}: 元素名非 UTF-8"))?;
                validate_qname(qname, source, "元素")?;
                validate_element_attrs_strict(e, qname, true, source)?;
                let local = split_local(qname);
                if matches!(local, "model" | "object" | "component" | "build") {
                    inspect_header(
                        e,
                        local,
                        &mut core_issues,
                        &mut seen_sub_ids,
                        &mut prod_prefixes,
                    );
                }
            }
            Ok(Event::End(_)) => {
                if depth == 0 {
                    return Err(format!("{source}: 多余结束标签"));
                }
                depth -= 1;
            }
            Ok(Event::Text(ref t)) => {
                let _ = t
                    .xml_content(quick_xml::XmlVersion::Implicit1_0)
                    .map_err(|err| format!("{source}: XML 文本节点解码错误: {err}"))?;
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => return Err(format!("{source}: XML 1.0 语法错误: {e}")),
        }
    }

    if !saw_root {
        return Err(format!("{source}: 空 XML 文档"));
    }
    if depth != 0 {
        return Err(format!("{source}: XML 标签未闭合 (depth={depth})"));
    }
    Ok(core_issues)
}

/// Strictly parse an XML document into an owned DOM tree (`XmlElement`).
pub fn parse_safe_xml(data: &[u8], source: &str) -> Result<XmlElement, String> {
    check_anti_xxe(data, source)?;
    let _ = std::str::from_utf8(data).map_err(|e| format!("{source}: 非法 UTF-8 XML: {e}"))?;

    let mut reader = Reader::from_reader(data);
    reader.config_mut().check_end_names = true;
    reader.config_mut().check_comments = true;

    let mut buf = Vec::with_capacity(4096);
    let mut stack: Vec<XmlElement> = Vec::new();
    let mut root: Option<XmlElement> = None;

    let build_elem = |e: &quick_xml::events::BytesStart<'_>| -> Result<XmlElement, String> {
        let qname_raw = e.name();
        let qname = std::str::from_utf8(qname_raw.as_ref())
            .map_err(|_| format!("{source}: 元素名非 UTF-8"))?;
        validate_qname(qname, source, "元素")?;
        let mut raw_attrs = Vec::new();
        let mut attrs = BTreeMap::new();
        let mut local_attrs = BTreeMap::new();
        let mut seen = HashSet::new();
        for attr_res in e.attributes() {
            let attr = attr_res.map_err(|err| format!("{source}: 属性语法错误: {err}"))?;
            let k = std::str::from_utf8(attr.key.as_ref())
                .map_err(|_| format!("{source}: 属性名非 UTF-8"))?;
            validate_qname(k, source, "属性")?;
            if !seen.insert(k.to_string()) {
                return Err(format!("{source}: 元素 <{qname}> 存在重复属性 {k:?}"));
            }
            let val = attr
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .map_err(|err| format!("{source}: 属性 {k:?} 转义错误: {err}"))?
                .into_owned();
            raw_attrs.push((k.to_string(), val.clone()));
            attrs.insert(k.to_string(), val.clone());
            local_attrs.insert(split_local(k).to_string(), val);
        }
        Ok(XmlElement {
            raw_tag: qname.to_string(),
            local_name: split_local(qname).to_string(),
            raw_attrs,
            attrs,
            local_attrs,
            children: Vec::new(),
            text: String::new(),
        })
    };

    loop {
        buf.clear();
        match reader.read_event_into(&mut buf) {
            Ok(Event::DocType(_)) => {
                return Err(format!("{source}: 拒绝包含 DOCTYPE 或 ENTITY 的 XML"));
            }
            Ok(Event::Start(ref e)) => {
                let elem = build_elem(e)?;
                stack.push(elem);
            }
            Ok(Event::Empty(ref e)) => {
                let elem = build_elem(e)?;
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(elem);
                } else if root.is_none() {
                    root = Some(elem);
                } else {
                    return Err(format!("{source}: XML 包含多个根元素"));
                }
            }
            Ok(Event::End(_)) => {
                let Some(elem) = stack.pop() else {
                    return Err(format!("{source}: 多余结束标签"));
                };
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(elem);
                } else if root.is_none() {
                    root = Some(elem);
                } else {
                    return Err(format!("{source}: XML 包含多个根元素"));
                }
            }
            Ok(Event::Text(ref t)) => {
                if let Some(cur) = stack.last_mut() {
                    let s = t
                        .xml_content(quick_xml::XmlVersion::Implicit1_0)
                        .map_err(|err| format!("{source}: XML 文本节点解码错误: {err}"))?;
                    cur.text.push_str(&s);
                }
            }
            Ok(Event::CData(ref c)) => {
                if let Some(cur) = stack.last_mut() {
                    let s = std::str::from_utf8(c.as_ref())
                        .map_err(|_| format!("{source}: CDATA 非 UTF-8"))?;
                    cur.text.push_str(s);
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(e) => return Err(format!("{source}: XML 1.0 语法错误: {e}")),
        }
    }

    if !stack.is_empty() {
        return Err(format!("{source}: XML 标签未闭合"));
    }
    root.ok_or_else(|| format!("{source}: 空 XML 文档"))
}
