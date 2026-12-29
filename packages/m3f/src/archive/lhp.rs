//! Bambu Studio native `Metadata/layer_heights_profile.txt` (and legacy
//! `Metadata/Slic3r_PE_layer_heights_profile.txt`) parser & serializer.
//!
//! Format (one object per line, 1-based `<build><item>` object ID):
//! `object_id=<id>|z0;h0;z1;h1;...`

use std::collections::BTreeMap;

pub const LHP_ZIP_PATH: &str = "Metadata/layer_heights_profile.txt";
pub const LHP_LEGACY_ZIP_PATH: &str = "Metadata/Slic3r_PE_layer_heights_profile.txt";

/// Parse Bambu Studio `layer_heights_profile.txt` content into
/// `object_id (1-based) -> sorted (z_mm, layer_height_mm)` knots.
pub fn parse_layer_heights_profile(
    bytes: &[u8],
) -> Result<BTreeMap<usize, Vec<(f64, f64)>>, String> {
    let text = std::str::from_utf8(bytes)
        .map_err(|e| format!("layer_heights_profile.txt 非合法 UTF-8: {e}"))?;
    let mut out: BTreeMap<usize, Vec<(f64, f64)>> = BTreeMap::new();
    for (line_no, raw_line) in text.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((lhs, rhs)) = line.split_once('|') else {
            return Err(format!(
                "layer_heights_profile.txt 第 {} 行缺少 '|' 分隔符: {line:?}",
                line_no + 1
            ));
        };
        let lhs_t = lhs.trim();
        let id_str = lhs_t
            .strip_prefix("object_id=")
            .ok_or_else(|| {
                format!(
                    "layer_heights_profile.txt 第 {} 行缺少 object_id= 前缀: {lhs_t:?}",
                    line_no + 1
                )
            })?
            .trim();
        let oid: usize = id_str.parse().map_err(|_| {
            format!(
                "layer_heights_profile.txt 第 {} 行 object_id={id_str:?} 非正整数",
                line_no + 1
            )
        })?;
        if oid == 0 {
            return Err(format!(
                "layer_heights_profile.txt 第 {} 行 object_id 必须为 1-based (>=1)",
                line_no + 1
            ));
        }
        let toks: Vec<&str> = rhs
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if toks.is_empty() || !toks.len().is_multiple_of(2) {
            return Err(format!(
                "layer_heights_profile.txt 第 {} 行 object_id={oid} z;h 序列长度必须为正偶数 (实际 {})",
                line_no + 1,
                toks.len()
            ));
        }
        let mut knots: Vec<(f64, f64)> = Vec::with_capacity(toks.len() / 2);
        let (pairs, _) = toks.as_chunks::<2>();
        for pair in pairs {
            let z: f64 = pair[0].parse().map_err(|_| {
                format!(
                    "layer_heights_profile.txt 第 {} 行非法 z={:?}",
                    line_no + 1,
                    pair[0]
                )
            })?;
            let h: f64 = pair[1].parse().map_err(|_| {
                format!(
                    "layer_heights_profile.txt 第 {} 行非法 h={:?}",
                    line_no + 1,
                    pair[1]
                )
            })?;
            if !z.is_finite() || !h.is_finite() || z < -1e-6 || h <= 0.0 || h > 2.0 {
                return Err(format!(
                    "layer_heights_profile.txt 第 {} 行越界 knot (z={z}, h={h})",
                    line_no + 1
                ));
            }
            knots.push((z.max(0.0), h));
        }
        knots.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.insert(oid, knots);
    }
    Ok(out)
}

/// Serialize `object_id (1-based) -> (z_mm, layer_height_mm)` knots in deterministic sorted order.
#[must_use]
pub fn serialize_layer_heights_profile(profiles: &BTreeMap<usize, Vec<(f64, f64)>>) -> Vec<u8> {
    let mut out = String::new();
    for (&oid, knots) in profiles {
        if oid == 0 || knots.is_empty() {
            continue;
        }
        let mut sorted = knots.clone();
        sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
        out.push_str(&format!("object_id={oid}|"));
        for (i, &(z, h)) in sorted.iter().enumerate() {
            if i > 0 {
                out.push(';');
            }
            out.push_str(&format!("{z:.3};{h:.3}"));
        }
        out.push('\n');
    }
    out.into_bytes()
}

/// Sample piecewise-linear interpolated layer height at `z_mm` from sorted knots.
#[must_use]
pub fn sample_lhp_height_at(knots: &[(f64, f64)], z_mm: f64) -> Option<f64> {
    if knots.is_empty() {
        return None;
    }
    if z_mm <= knots[0].0 {
        return Some(knots[0].1);
    }
    for w in knots.windows(2) {
        let (z0, h0) = w[0];
        let (z1, h1) = w[1];
        if z_mm <= z1 {
            let dz = (z1 - z0).max(1e-9);
            let t = ((z_mm - z0) / dz).clamp(0.0, 1.0);
            return Some(h0 + t * (h1 - h0));
        }
    }
    knots.last().map(|k| k.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_reject_malformed_lhp() {
        let mut map = BTreeMap::new();
        map.insert(
            5usize,
            vec![(0.0, 0.20), (10.0, 0.20), (12.0, 0.12), (20.0, 0.12)],
        );
        let bytes = serialize_layer_heights_profile(&map);
        let parsed = parse_layer_heights_profile(&bytes).expect("valid lhp");
        assert_eq!(parsed[&5].len(), 4);
        assert!((sample_lhp_height_at(&parsed[&5], 11.0).unwrap() - 0.16).abs() < 1e-3);
        assert!(parse_layer_heights_profile(b"object_id=0|0.0;0.2\n").is_err());
        assert!(parse_layer_heights_profile(b"object_id=1|0.0;0.2;1.0\n").is_err());
        assert!(parse_layer_heights_profile(b"badline\n").is_err());
    }
}
