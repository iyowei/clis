//! Stock filament catalog, Bambu Studio preset whitelists, forbidden key registries,
//! and shared parsing/comparison helpers for static 3MF rule auditing.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use unicode_width::UnicodeWidthChar;

use crate::physics::round_n;

pub const FORBIDDEN_BAMBU_NAME_CHARS: &str = "<>:/\\|?*\"";

pub const MAX_FILAMENT_PRESET_NAME_CHARS: usize = 24;
pub const MAX_FILAMENT_PRESET_DISPLAY_COLS: usize = 28;
pub const MAX_PROCESS_PRESET_NAME_CHARS: usize = 24;
pub const MAX_PROCESS_PRESET_DISPLAY_COLS: usize = 28;

pub const GLOBAL_BASE_FILAMENT_PRESET_NAMES: &[&str] = &[
    "Custom Bambu PETG-CF",
    "Polymaker PETG",
    "Custom Bambu TPU 95A HF",
    "Bambu PETG-CF @BBL P2S 0.4 nozzle",
    "Generic PETG @BBL P2S",
    "Bambu PLA Basic @BBL P2S",
    "Bambu TPU 95A HF @BBL P2S",
    "Bambu PA6-CF @BBL P2S",
    "Bambu PPA-CF @BBL P2S",
];

pub const GLOBAL_BASE_PROCESS_PRESET_NAMES: &[&str] = &[
    "0.20mm Standard @BBL P2S",
    "0.20mm High Quality @BBL P2S",
    "0.16mm High Quality @BBL P2S",
    "0.12mm High Quality @BBL P2S",
    "Bambu PETG-CF 0.20mm High Quality P2S",
    "Polymaker PETG 0.20mm High Quality P2S",
    "Polymaker PETG 0.16mm High Quality P2S",
];

pub const KNOWN_P2S_FILAMENT_SYSTEM_PRESETS: &[&str] = &[
    "Bambu PETG-CF @BBL P2S 0.4 nozzle",
    "Bambu PETG-CF @BBL P2S 0.6 nozzle",
    "Bambu PETG-CF @BBL P2S 0.8 nozzle",
    "Bambu PETG Basic @BBL P2S 0.4 nozzle",
    "Bambu PETG HF @BBL P2S 0.4 nozzle",
    "Bambu PETG Matte @BBL P2S 0.4 nozzle",
    "Bambu PETG Translucent @BBL P2S 0.4 nozzle",
    "Generic PETG @BBL P2S",
    "Generic PETG HF @BBL P2S 0.4 nozzle",
    "Generic PETG HF @BBL P2S",
    "Generic PETG-CF @BBL P2S",
    "Generic ABS @BBL P2S",
    "Generic ASA @BBL P2S",
    "Generic PA-CF @BBL P2S",
    "Generic TPU @BBL P2S",
    "Bambu TPU 95A HF @BBL P2S",
    "Bambu PA6-CF @BBL P2S",
    "Bambu PPA-CF @BBL P2S",
];

pub const VALID_OVERHANG_FAN_THRESHOLDS: &[&str] = &["0%", "10%", "25%", "50%", "75%", "95%"];
pub const VALID_OVERHANG_FAN_THRESHOLDS_WITH_100: &[&str] =
    &["0%", "10%", "25%", "50%", "75%", "95%", "100%"];
pub const VALID_WALL_GENERATORS: &[&str] = &["classic", "arachne"];
pub const VALID_WALL_SEQUENCES: &[&str] = &[
    "inner wall/outer wall",
    "outer wall/inner wall",
    "inner-outer-inner wall",
];
pub const VALID_BRIM_TYPES: &[&str] = &[
    "auto_brim",
    "outer_only",
    "inner_only",
    "outer_and_inner",
    "no_brim",
    "painted",
];
pub const VALID_SCARF_SEAM_TYPES: &[&str] = &["none", "external", "all"];
pub const VALID_IRONING_PATTERNS: &[&str] = &["zig-zag", "concentric"];
pub const VALID_IRONING_TYPES: &[&str] = &["no ironing", "top", "topmost", "all"];
pub const VALID_TOP_ONE_WALL_TYPES: &[&str] = &["topmost", "all top", "not apply"];
pub const VALID_SURFACE_PATTERNS: &[&str] = &[
    "monotonic",
    "monotonicline",
    "concentric",
    "rectilinear",
    "alignedrectilinear",
    "hilbertcurve",
    "archimedeanchords",
    "octagramspiral",
];
pub const VALID_REDUCE_INFILL_RETRACTION_MODES: &[&str] = &["Disabled", "Auto", "Enabled"];

pub const FORBIDDEN_DROPPED_BAMBU_KEYS: &[&str] = &[
    "close_fan_the_first_layers",
    "filament_shrinkage_compensation",
    "internal_bridge_speed",
    "internal_solid_infill_acceleration",
    "nozzle_hrc",
    "nozzle_type",
];

pub const FORBIDDEN_ORCASLICER_KEYS: &[&str] = &[
    "elefant_foot_compensation_layers",
    "hole_to_polyhole",
    "ironing_angle",
    "overhang_reverse",
    "retract_lift_enforce",
    "slow_down_layers",
    "staggered_inner_seams",
    "wipe_on_loops",
];

pub const FORBIDDEN_CROSSING_INFILL_PATTERNS: &[&str] = &[
    "adaptivecubic",
    "cubic",
    "grid",
    "lightning",
    "rectilinear",
    "triangles",
];

pub const ALLOWED_STRUCTURAL_INFILL_PATTERNS: &[&str] = &["gyroid", "crosshatch", "3dhoneycomb"];

pub const SCARF_MIN_LENGTH_MM: f64 = 15.0;
pub const SCARF_MAX_LENGTH_MM: f64 = 25.0;
pub const SCARF_MIN_GAP_PCT: f64 = 8.0;
pub const SCARF_MAX_GAP_PCT_CF: f64 = 18.0;
pub const SCARF_MAX_GAP_PCT_GENERAL: f64 = 22.0;
pub const SCARF_MIN_STEPS: f64 = 15.0;
pub const SCARF_MIN_STEP_LENGTH_MM: f64 = 1.0;
pub const SCARF_SLOPE_MAX_ANGLE_CF_DEG: f64 = 0.75;
pub const SCARF_SLOPE_MAX_ANGLE_GENERAL_DEG: f64 = 0.85;
pub const SCARF_SLOPE_MIN_PERIMETER_MM: f64 = 45.0;
pub const SCARF_ANGLE_THRESHOLD_MIN_DEG: f64 = 90.0;
pub const SCARF_ANGLE_THRESHOLD_MAX_DEG: f64 = 125.0;
pub const SCARF_START_HEIGHT_MIN_PCT: f64 = 5.0;
pub const SCARF_START_HEIGHT_MIN_CF_VLH_PCT: f64 = 8.0;
pub const SCARF_START_HEIGHT_MAX_PCT: f64 = 15.0;
pub const SCARF_WIPE_DISTANCE_MIN_MM: f64 = 1.0;
pub const SCARF_WIPE_DISTANCE_MAX_MM_CF: f64 = 1.8;
pub const SCARF_WIPE_DISTANCE_MAX_MM_GENERAL: f64 = 2.0;
pub const SCARF_RETRACT_BEFORE_WIPE_MIN_PCT: f64 = 60.0;
pub const SCARF_RETRACT_BEFORE_WIPE_MAX_PCT: f64 = 85.0;
pub const THIN_LAYER_BRIDGE_MAX_E_MM: f64 = 1.0;

pub const PROJECT_SPEED_SLOT_KEYS: &[&str] = &[
    "initial_layer_speed",
    "initial_layer_infill_speed",
    "outer_wall_speed",
    "inner_wall_speed",
    "sparse_infill_speed",
    "internal_solid_infill_speed",
    "top_surface_speed",
    "gap_infill_speed",
    "bridge_speed",
    "overhang_1_4_speed",
    "overhang_2_4_speed",
    "inner_wall_acceleration",
];

pub const LAYER_RANGE_SPEED_KEYS: &[&str] = &[
    "bridge_speed",
    "internal_solid_infill_speed",
    "inner_wall_speed",
    "outer_wall_speed",
    "gap_infill_speed",
    "sparse_infill_speed",
    "top_surface_speed",
    "overhang_1_4_speed",
    "overhang_2_4_speed",
];

/// Ordered longest-key-first so `"PETG-CF"` matches before `"PETG"`, `"TPU 95A HF"` before `"TPU"`.
pub const MATERIAL_MAX_VOLUMETRIC_SPEED_04MM: &[(&str, f64)] = &[
    ("PETG-CF", 16.0),
    ("PETG", 22.0),
    ("PLA-CF", 20.0),
    ("PLA", 32.0),
    ("TPU 95A HF", 12.0),
    ("TPU HF", 12.0),
    ("TPU", 6.0),
    ("PA-CF", 16.0),
    ("PA6-CF", 16.0),
    ("PAHT-CF", 16.0),
    ("PPA-CF", 16.0),
    ("ABS", 24.0),
    ("ASA", 24.0),
    ("PC", 20.0),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StockFilamentSpec {
    pub key: &'static str,
    pub zh_name: &'static str,
    pub en_name: &'static str,
    pub brand: &'static str,
    pub material_type: &'static str,
    pub benchmark_key: &'static str,
    pub color_hex: &'static str,
    pub short_name: &'static str,
}

/// Physical 5-spool stock catalog (4x Bambu PETG-CF + 1x Polymaker PETG Black).
pub const FILAMENT_STOCK_CATALOG: &[StockFilamentSpec] = &[
    StockFilamentSpec {
        key: "black_petg_cf",
        zh_name: "黑色 Bambu PETG-CF",
        en_name: "Bambu PETG-CF Black",
        brand: "Bambu Lab",
        material_type: "PETG-CF",
        benchmark_key: "bambu_petg_cf",
        color_hex: "#232528",
        short_name: "PETG-CF 黑",
    },
    StockFilamentSpec {
        key: "brick_red_petg_cf",
        zh_name: "砖红 Bambu PETG-CF",
        en_name: "Bambu PETG-CF Brick Red",
        brand: "Bambu Lab",
        material_type: "PETG-CF",
        benchmark_key: "bambu_petg_cf",
        color_hex: "#8E4C46",
        short_name: "PETG-CF 砖红",
    },
    StockFilamentSpec {
        key: "titan_gray_petg_cf",
        zh_name: "钛灰 Bambu PETG-CF",
        en_name: "Bambu PETG-CF Titan Gray",
        brand: "Bambu Lab",
        material_type: "PETG-CF",
        benchmark_key: "bambu_petg_cf",
        color_hex: "#565656",
        short_name: "PETG-CF 钛灰",
    },
    StockFilamentSpec {
        key: "malachite_green_petg_cf",
        zh_name: "孔雀绿 Bambu PETG-CF",
        en_name: "Bambu PETG-CF Malachite Green",
        brand: "Bambu Lab",
        material_type: "PETG-CF",
        benchmark_key: "bambu_petg_cf",
        color_hex: "#166454",
        short_name: "PETG-CF 孔雀绿",
    },
    StockFilamentSpec {
        key: "black_petg",
        zh_name: "黑色 Polymaker PETG",
        en_name: "Polymaker PETG Black",
        brand: "Polymaker",
        material_type: "PETG",
        benchmark_key: "polymaker_petg",
        color_hex: "#1C1E21",
        short_name: "Poly PETG 黑",
    },
];

/// Display width matching Python `sum(2 if east_asian_width(ch) in ("W", "F") else 1 for ch in name)`.
pub fn preset_display_width(name: &str) -> usize {
    name.chars()
        .map(|ch| if ch.width().unwrap_or(1) >= 2 { 2 } else { 1 })
        .sum()
}

pub fn material_volumetric_cap(filament_type: &str, filament_name: &str) -> Option<f64> {
    let probe = format!("{filament_type} {filament_name}").to_uppercase();
    for &(key, cap) in MATERIAL_MAX_VOLUMETRIC_SPEED_04MM {
        if probe.contains(key) {
            return Some(cap);
        }
    }
    None
}

pub fn resolve_slot_bridge_material_key(filament_type: &str, filament_name: &str) -> String {
    let low_name = filament_name.trim().to_lowercase();
    let low_type = filament_type.trim().to_lowercase();
    let low_all = format!("{low_type} {low_name}");
    if (low_name.contains("polymaker")
        || low_name.contains("poly petg")
        || low_name.starts_with("poly "))
        && low_all.contains("petg")
        && !low_all.contains("-cf")
    {
        return "polymaker_petg".to_string();
    }
    if low_name.contains("bambu") {
        if low_all.contains("petg-cf") || low_all.contains("petg cf") {
            return "bambu_petg_cf".to_string();
        }
        if low_all.contains("pla-cf") || low_all.contains("pla cf") {
            return "bambu_pla_cf".to_string();
        }
        if low_all.contains("pla matte") {
            return "bambu_pla_matte".to_string();
        }
        if low_all.contains("pla basic") {
            return "bambu_pla_basic".to_string();
        }
        if low_all.contains("pa6-cf") || low_all.contains("pa6 cf") {
            return "bambu_pa6_cf".to_string();
        }
        if low_all.contains("tpu 95a hf") || low_all.contains("tpu-95a-hf") {
            return "bambu_tpu_95a_hf".to_string();
        }
        if low_all.contains("asa") {
            return "bambu_asa".to_string();
        }
        if low_all.contains("abs") {
            return "bambu_abs".to_string();
        }
    }
    let ft = filament_type.trim();
    if !ft.is_empty() {
        ft.to_string()
    } else if !filament_name.trim().is_empty() {
        filament_name.trim().to_string()
    } else {
        "PETG-CF".to_string()
    }
}

pub fn check_bambu_name(name: &str, context: &str) -> Option<String> {
    if name.trim().is_empty() {
        return Some(format!("{context}: 名称为空"));
    }
    let ctrl: Vec<String> = name
        .chars()
        .filter(|&c| (c as u32) < 0x20 || (c as u32) == 0x7F)
        .map(|c| format!("{c:?}"))
        .collect();
    if !ctrl.is_empty() {
        return Some(format!("{context} ({name:?}): 包含控制字符 {ctrl:?}"));
    }
    let mut bad: Vec<char> = name
        .chars()
        .filter(|&c| FORBIDDEN_BAMBU_NAME_CHARS.contains(c))
        .collect();
    bad.sort_unstable();
    bad.dedup();
    if !bad.is_empty() {
        return Some(format!(
            "{context} ({name:?}): 包含 Bambu Studio 禁用字符 {bad:?}"
        ));
    }
    None
}

pub fn compute_bambu_plate_centers(
    plate_ids: &[i32],
    bed_width_mm: f64,
    bed_depth_mm: f64,
    stride_scale: f64,
) -> BTreeMap<i32, (f64, f64)> {
    let mut ordered: Vec<i32> = plate_ids.to_vec();
    ordered.sort_unstable();
    let mut centers = BTreeMap::new();
    if ordered.is_empty() {
        return centers;
    }
    let n = ordered.len();
    let cols = (n as f64).sqrt().ceil() as usize;
    let half_w = 0.5 * bed_width_mm;
    let half_d = 0.5 * bed_depth_mm;
    let stride_x = bed_width_mm * stride_scale;
    let stride_y = bed_depth_mm * stride_scale;
    for (idx, pid) in ordered.into_iter().enumerate() {
        let col = idx % cols;
        let row = idx / cols;
        centers.insert(
            pid,
            (
                round_n(half_w + (col as f64) * stride_x, 4),
                round_n(half_d - (row as f64) * stride_y, 4),
            ),
        );
    }
    centers
}

pub fn parse_bed_dimensions(ps: &BTreeMap<String, Value>) -> (f64, f64) {
    if let Some(Value::Array(area)) = ps.get("printable_area") {
        let mut xs = Vec::new();
        let mut ys = Vec::new();
        for item in area {
            let s = value_to_trimmed_string(item).to_lowercase();
            let parts: Vec<&str> = s.split('x').collect();
            if parts.len() == 2
                && let (Some(xv), Some(yv)) = (parse_float_str(parts[0]), parse_float_str(parts[1]))
            {
                xs.push(xv);
                ys.push(yv);
            }
        }
        if xs.len() >= 2 && ys.len() >= 2 {
            let min_x = xs.iter().copied().fold(f64::INFINITY, f64::min);
            let max_x = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let min_y = ys.iter().copied().fold(f64::INFINITY, f64::min);
            let max_y = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let w = max_x - min_x;
            let d = max_y - min_y;
            if w > 50.0 && d > 50.0 {
                return (w, d);
            }
        }
    }
    (256.0, 256.0)
}

pub fn value_to_trimmed_string(val: &Value) -> String {
    match val {
        Value::Null => String::new(),
        Value::Bool(b) => {
            if *b {
                "True".to_string()
            } else {
                "False".to_string()
            }
        }
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.trim().to_string(),
        other => other.to_string(),
    }
}

/// Convert a JSON value to `Vec<String>` matching `bambu_audit._as_list` (does NOT split strings on comma).
pub fn as_list_exact(val: Option<&Value>) -> Vec<String> {
    let Some(v) = val else {
        return Vec::new();
    };
    match v {
        Value::Null => Vec::new(),
        Value::Array(arr) => arr.iter().map(value_to_trimmed_string).collect(),
        other => vec![value_to_trimmed_string(other)],
    }
}

/// Convert a JSON value to `Vec<String>` matching `six_pillars_audit._as_list` (splits comma-separated strings).
pub fn as_list_csv(val: Option<&Value>) -> Vec<String> {
    let Some(v) = val else {
        return Vec::new();
    };
    match v {
        Value::Null => Vec::new(),
        Value::Array(arr) => arr.iter().map(value_to_trimmed_string).collect(),
        Value::String(s) if s.contains(',') => s
            .split(',')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect(),
        other => vec![value_to_trimmed_string(other)],
    }
}

pub fn as_list_str_csv(raw: &str) -> Vec<String> {
    if raw.contains(',') {
        raw.split(',')
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect()
    } else {
        vec![raw.trim().to_string()]
    }
}

pub fn parse_float_str(s: &str) -> Option<f64> {
    let trimmed = s.trim().trim_end_matches('%').trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("nil") {
        return None;
    }
    let v: f64 = trimmed.parse().ok()?;
    if v.is_finite() { Some(v) } else { None }
}

pub fn parse_float_val(val: Option<&Value>) -> Option<f64> {
    let v = val?;
    match v {
        Value::Null | Value::Bool(_) => None,
        Value::Number(n) => {
            let f = n.as_f64()?;
            if f.is_finite() { Some(f) } else { None }
        }
        Value::String(s) => parse_float_str(s),
        _ => None,
    }
}

/// Strict float parser rejecting `%` suffix, `nil`, `bool`, and non-finite numbers.
pub fn parse_strict_float_str(s: &str) -> Option<f64> {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.contains('%') || trimmed.eq_ignore_ascii_case("nil") {
        return None;
    }
    let v: f64 = trimmed.parse().ok()?;
    if v.is_finite() { Some(v) } else { None }
}

pub fn parse_strict_float_val(val: Option<&Value>) -> Option<f64> {
    let v = val?;
    match v {
        Value::Null | Value::Bool(_) => None,
        Value::Number(n) => {
            let f = n.as_f64()?;
            if f.is_finite() { Some(f) } else { None }
        }
        Value::String(s) => parse_strict_float_str(s),
        _ => None,
    }
}

pub fn parse_percent_strict_str(raw: Option<&str>) -> Result<f64, String> {
    let Some(r) = raw else {
        return Err("缺失百分比值".to_string());
    };
    let txt = r.trim();
    if !txt.ends_with('%') {
        return Err(format!("非合法百分比格式 {r:?} (必须以 '%' 结尾)"));
    }
    let inner = txt[..txt.len() - 1].trim();
    match parse_float_str(inner) {
        Some(v) if (0.0..=100.0).contains(&v) => Ok(v),
        _ => Err(format!("非法百分比数值 {r:?}")),
    }
}

pub fn parse_percent_strict_val(raw: Option<&Value>) -> Result<f64, String> {
    let Some(v) = raw else {
        return Err("缺失百分比值".to_string());
    };
    if v.is_null() {
        return Err("缺失百分比值".to_string());
    }
    let s = value_to_trimmed_string(v);
    parse_percent_strict_str(Some(s.as_str()))
}

pub fn parse_strict_pct_opt(raw: Option<&str>) -> Option<f64> {
    let s = raw?.trim();
    if !s.ends_with('%') {
        return None;
    }
    parse_float_str(&s[..s.len() - 1])
}

pub fn is_true_flag_str(s: &str) -> bool {
    let low = s.trim().to_lowercase();
    low == "1" || low == "true"
}

pub fn is_true_flag_val(val: Option<&Value>) -> bool {
    match val {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_i64() == Some(1),
        Some(Value::String(s)) => is_true_flag_str(s),
        _ => false,
    }
}

pub fn dual_item_eq(a_raw: &str, b_raw: &str) -> bool {
    let sa = a_raw.trim();
    let sb = b_raw.trim();
    if sa.eq_ignore_ascii_case(sb) {
        return true;
    }
    if sa.ends_with('%') && sb.ends_with('%') {
        if let (Some(fa), Some(fb)) = (
            parse_float_str(&sa[..sa.len() - 1]),
            parse_float_str(&sb[..sb.len() - 1]),
        ) {
            return (fa - fb).abs() <= 1e-6;
        }
        return false;
    }
    if sa.ends_with('%') != sb.ends_with('%') {
        return false;
    }
    if let (Some(fa), Some(fb)) = (parse_float_str(sa), parse_float_str(sb)) {
        return (fa - fb).abs() <= 1e-6;
    }
    false
}

pub fn dual_vals_equal(a: Option<&Value>, b: Option<&Value>) -> bool {
    let la = as_list_exact(a);
    let lb = as_list_exact(b);
    dual_slices_equal(&la, &lb)
}

pub fn dual_vals_equal_csv(a: Option<&Value>, b: Option<&Value>) -> bool {
    let la = as_list_csv(a);
    let lb = as_list_csv(b);
    dual_slices_equal(&la, &lb)
}

pub fn dual_slices_equal(la: &[String], lb: &[String]) -> bool {
    if la.is_empty() && lb.is_empty() {
        return true;
    }
    if la.is_empty() || lb.is_empty() {
        return false;
    }
    if la.len() == lb.len() {
        return la.iter().zip(lb.iter()).all(|(x, y)| dual_item_eq(x, y));
    }
    if la.len() == 1 {
        return lb.iter().all(|y| dual_item_eq(&la[0], y));
    }
    if lb.len() == 1 {
        return la.iter().all(|x| dual_item_eq(x, &lb[0]));
    }
    false
}
