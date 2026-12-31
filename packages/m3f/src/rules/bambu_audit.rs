//! Static 3MF audit orchestrator:
//! - GUI slot resolution & short-preset isolation (`audit_bambu_3mf_gui_slot_resolution`)
//! - Full static audit (`audit_bambu_3mf_static`) integrating interop, naming, mesh isolation,
//!   plate grid bounds, speed slot uniformity, LCR ranges, machine baseline, stock filaments,
//!   enums, `SC-01..09`, `VLH-*`, `BRG-*`, `STR-01..07`, `AST-01..05`, `RPL-01..03`, `SRF-01..05`,
//!   `CHD-01..05`, ambient tightening, Pillars 10-16 (`six_pillars`), `BSP`/`IRN`, and `panoramic`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::archive::context::ThreeMFArchiveContext;
use crate::archive::interop::{
    InteropCheckOptions, MAX_3MF_BYTES_DEFAULT, ThreeMFInteropReport, audit_3mf_interop_bundle,
};
use crate::archive::xml::parse_safe_xml;
use crate::geometry::heatset_holes::{
    DeclaredFastenerObject, HeatsetObjectInput, audit_all_objects_heatset_holes,
    parse_declared_fasteners,
};
use crate::geometry::mesh_integrity::{
    IndexedMeshIntegrityReport, audit_3mf_mesh_structural_integrity,
};
use crate::geometry::seam_contour::analyze_3mf_seam_contours;
use crate::geometry::surface_patterns::{
    IRN_INSET_RANGE_MM, IRN_SPACING_RANGE_MM, TSP_MAX_RADIAL_RUNOUT_DELTA_R, TSP_MIN_CIRCULARITY,
    audit_bottom_surface_pattern_carriers_with_opts, audit_ironing_carriers,
    audit_top_surface_pattern_carriers_with_opts,
};
use crate::physics::ambient::{AmbientEnvironment, solve_ambient_process_adjustments};
use crate::physics::ilf_buildup::{
    BottomFusionParams, InitialLayerFlowParams, solve_anti_buildup_process_budget,
    solve_anti_stringing_budget, solve_bottom_fusion_budget, solve_initial_layer_flow,
    solve_surface_finish_budget,
};
use crate::physics::interlayer_adhesion::get_interlayer_adhesion_spec;
use crate::physics::materials::{
    MetalStickiness, classify_material_metal_stickiness, get_build_plate_profile,
    get_material_profile,
};
use crate::physics::mechanics_speed::{
    calc_post_bridge_dwell_recovery_speed, calc_vlh_min_safe_layer_height_mm,
    calc_vlh_squeeze_speed_cap, calc_vlh_thin_layer_widths,
};
use crate::physics::print_readiness::p2s_carbide_04_engineering_baseline;
use crate::physics::thermal_bridge::{
    FlowRatioMode, solve_bridge_physics, solve_optimal_bridge_band_width,
};
use crate::physics::vlh_smoothing::{
    CF_SCARF_MIN_STEP_DZ_UM, VLH_SMOOTH_MAX_OW_SPEED_STEP_MM_S, VLH_SMOOTH_MAX_OW_WIDTH_STEP_MM,
};
use crate::physics::{
    ONE_MINUS_PI_OVER_4, VLH_MAX_ADJACENT_STEP_RATIO, VLH_SCARF_MIN_CLEARANCE_CF_UM,
    VLH_SCARF_MIN_CLEARANCE_NEAT_UM, VLH_SCARF_THIN_MAX_PCT, VLH_THIN_LAYER_MAX_H_NOZZLE_RATIO,
    round_n,
};
use crate::rules::panoramic::audit_panoramic_3mf_static;
use crate::rules::profiles::BambuAuditPolicy;
use crate::rules::six_pillars::{
    DeclaredThreadBand, SixPillarsStaticOptions, audit_six_pillars_static,
};
use crate::rules::stock_catalog::{
    FILAMENT_STOCK_CATALOG, FORBIDDEN_CROSSING_INFILL_PATTERNS, FORBIDDEN_ORCASLICER_KEYS,
    GLOBAL_BASE_FILAMENT_PRESET_NAMES, GLOBAL_BASE_PROCESS_PRESET_NAMES,
    KNOWN_P2S_FILAMENT_SYSTEM_PRESETS, LAYER_RANGE_SPEED_KEYS, MAX_FILAMENT_PRESET_DISPLAY_COLS,
    MAX_FILAMENT_PRESET_NAME_CHARS, MAX_PROCESS_PRESET_DISPLAY_COLS, MAX_PROCESS_PRESET_NAME_CHARS,
    PROJECT_SPEED_SLOT_KEYS, SCARF_ANGLE_THRESHOLD_MIN_DEG, SCARF_MAX_GAP_PCT_CF,
    SCARF_MAX_GAP_PCT_GENERAL, SCARF_MAX_LENGTH_MM, SCARF_MIN_GAP_PCT, SCARF_MIN_LENGTH_MM,
    SCARF_MIN_STEPS, SCARF_RETRACT_BEFORE_WIPE_MAX_PCT, SCARF_RETRACT_BEFORE_WIPE_MIN_PCT,
    SCARF_START_HEIGHT_MAX_PCT, SCARF_START_HEIGHT_MIN_CF_VLH_PCT, SCARF_START_HEIGHT_MIN_PCT,
    SCARF_WIPE_DISTANCE_MAX_MM_CF, SCARF_WIPE_DISTANCE_MAX_MM_GENERAL, SCARF_WIPE_DISTANCE_MIN_MM,
    VALID_BRIM_TYPES, VALID_IRONING_PATTERNS, VALID_IRONING_TYPES, VALID_OVERHANG_FAN_THRESHOLDS,
    VALID_REDUCE_INFILL_RETRACTION_MODES, VALID_SCARF_SEAM_TYPES, VALID_SURFACE_PATTERNS,
    VALID_TOP_ONE_WALL_TYPES, VALID_WALL_GENERATORS, VALID_WALL_SEQUENCES, as_list_exact,
    check_bambu_name, compute_bambu_plate_centers, dual_slices_equal, dual_vals_equal,
    is_true_flag_str, is_true_flag_val, material_volumetric_cap, parse_bed_dimensions,
    parse_float_str, parse_float_val, parse_percent_strict_str, parse_percent_strict_val,
    parse_strict_float_str, parse_strict_pct_opt, preset_display_width,
    resolve_slot_bridge_material_key, value_to_trimmed_string,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilamentSlotVolumetricInfo {
    pub slot_index: usize,
    pub filament_type: String,
    pub filament_name: String,
    pub raw_values: Vec<String>,
    pub numeric_values: Vec<f64>,
    pub max_declared_mm3s: Option<f64>,
    pub material_cap_mm3s: Option<f64>,
    pub has_missing_slot: bool,
    pub is_unit_error: bool,
    pub used_by_plates: Vec<i32>,
    pub max_flow_ratio: Option<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuiSlotPrediction {
    pub slot_index: usize,
    pub declared_name: String,
    pub inherits: String,
    pub filament_type: String,
    pub filament_id: String,
    pub filament_vendor: String,
    pub snapshot_present: bool,
    pub predicted_display_name: String,
    pub fallback_triggered: bool,
    pub fallback_target: Option<String>,
    pub issues: Vec<String>,
    pub resolved: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BambuGuiSlotAuditReport {
    pub archive_path: PathBuf,
    pub default_filament_profile: Vec<String>,
    pub slots: Vec<GuiSlotPrediction>,
    pub failures: Vec<String>,
    pub passed: bool,
    pub process_preset_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObjectAuditSummary {
    pub plate_id: i32,
    pub object_id: i64,
    pub name: String,
    pub extruders: Vec<usize>,
    pub wall_loops: usize,
    pub top_region_class: String,
    pub bottom_region_class: String,
    pub effective_top_surface_pattern: String,
    pub effective_bottom_surface_pattern: String,
    pub effective_top_one_wall_type: String,
    #[serde(default)]
    pub part_count: usize,
    #[serde(default)]
    pub lcr_range_count: usize,
    pub mesh_verified: bool,
    #[serde(default)]
    pub lcr_binding_verified: bool,
    #[serde(default)]
    pub vlh_audited: bool,
    #[serde(default)]
    pub strength_audited: bool,
    #[serde(default)]
    pub seam_scarf_audited: bool,
    #[serde(default)]
    pub anti_stringing_audited: bool,
    #[serde(default)]
    pub surface_finish_audited: bool,
    #[serde(default)]
    pub chord_overhang_audited: bool,
    #[serde(default)]
    pub six_pillars_audited: bool,
    #[serde(default)]
    pub panoramic_audited: bool,
    pub tsp_audited: bool,
    pub bsp_audited: bool,
    #[serde(default)]
    pub irn_audited: bool,
    #[serde(default)]
    pub heatset_inserts_audited: bool,
    #[serde(default)]
    pub heatset_audit_mode: String,
    #[serde(default)]
    pub heatset_bores_found: usize,
    #[serde(default)]
    pub heatset_self_tapping_suspects: usize,
    #[serde(default)]
    pub heatset_min_boss_wall_mm: Option<f64>,
    #[serde(default)]
    pub rule_domains_checked: usize,
    #[serde(default)]
    pub rule_domains_total: usize,
    #[serde(default)]
    pub missing_domains: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlateAuditSummary {
    pub plate_id: i32,
    pub title: String,
    pub object_count: usize,
    pub objects: Vec<ObjectAuditSummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BambuStaticAuditReport {
    pub archive_path: PathBuf,
    pub plate_ids: Vec<i32>,
    pub plate_titles: BTreeMap<i32, String>,
    #[serde(default)]
    pub plate_count: usize,
    #[serde(default)]
    pub total_object_count: usize,
    #[serde(default)]
    pub audited_object_count: usize,
    #[serde(default)]
    pub plates_inventory: Vec<PlateAuditSummary>,
    pub object_names: Vec<String>,
    pub wall_generator: String,
    pub brim_type: String,
    pub object_brim_overrides: BTreeMap<String, String>,
    pub enable_support: bool,
    pub object_support_overrides: BTreeMap<String, bool>,
    pub filament_slots: Vec<FilamentSlotVolumetricInfo>,
    pub overhang_fan_thresholds: Vec<String>,
    pub fan_min_speeds: Vec<String>,
    pub fan_max_speeds: Vec<String>,
    pub overhang_fan_speeds: Vec<String>,
    pub name_violations: Vec<String>,
    pub shared_mesh_violations: Vec<String>,
    pub orphan_model_files: Vec<String>,
    pub speed_slot_violations: Vec<String>,
    pub speed_asymmetry_warnings: Vec<String>,
    pub layer_range_issues: Vec<String>,
    pub layer_range_count: usize,
    pub layer_range_heights: Vec<f64>,
    pub failures: Vec<String>,
    pub passed: bool,
    pub plate_grid_violations: Vec<String>,
    pub enum_violations: Vec<String>,
    pub seam_and_bed_violations: Vec<String>,
    pub gui_slot_predictions: Vec<GuiSlotPrediction>,
    pub gui_slot_violations: Vec<String>,
    pub interop: Option<ThreeMFInteropReport>,
    pub ambient_warnings: Vec<String>,
    pub nozzle_diameter_mm: f64,
    pub brim_required_object_names: Vec<String>,
    pub brim_exempt_plate_ids: Vec<i32>,
    pub declared_thread_bands: Vec<DeclaredThreadBand>,
    pub min_warping_sf: Option<f64>,
    pub min_tipping_sf: Option<f64>,
    pub provenance_present: bool,
    pub provenance_sha_valid: bool,
    pub min_dlm_sf: Option<f64>,
    pub min_ila_ratio: Option<f64>,
    pub top_surface_pattern_passed: bool,
    #[serde(default)]
    pub surface_warnings: Vec<String>,
    #[serde(default)]
    pub fix_actions: Vec<crate::rules::fix_actions::FixAction>,
}

/// Resolve the active extruder nozzle variant index (`0=Standard`, `1=High Flow`, `2=E3D High Flow`)
/// from `nozzle_volume_type` / `extruder_nozzle_volume_type` and `print_extruder_variant`.
/// Returns `None` when ambiguous or missing (callers MUST then audit ALL variants fail-closed).
fn resolve_active_nozzle_variant_idx(ps: &BTreeMap<String, Value>) -> Option<usize> {
    let raw_vt = as_list_exact(ps.get("extruder_nozzle_volume_type"))
        .into_iter()
        .chain(as_list_exact(ps.get("nozzle_volume_type")))
        .find(|s| !s.trim().is_empty())?;
    let vt_low = raw_vt.trim().to_ascii_lowercase();
    let variants = as_list_exact(ps.get("print_extruder_variant"));
    if !variants.is_empty() {
        for (idx, v) in variants.iter().enumerate() {
            let vl = v.to_ascii_lowercase();
            if vt_low.contains("e3d") && vl.contains("e3d") {
                return Some(idx);
            }
            if vt_low.contains("high flow")
                && !vt_low.contains("e3d")
                && vl.contains("high flow")
                && !vl.contains("e3d")
            {
                return Some(idx);
            }
            if vt_low.contains("standard") && vl.contains("standard") {
                return Some(idx);
            }
        }
    }
    if vt_low.contains("e3d") {
        Some(2)
    } else if vt_low.contains("high flow") {
        Some(1)
    } else if vt_low.contains("standard") {
        Some(0)
    } else {
        None
    }
}

/// Extract machine fallback value(s) respecting `resolve_active_nozzle_variant_idx(ps)`.
fn machine_variant_fallbacks(ps: &BTreeMap<String, Value>, mach_key: &str) -> Vec<String> {
    let arr = as_list_exact(ps.get(mach_key));
    if arr.is_empty() {
        return Vec::new();
    }
    match resolve_active_nozzle_variant_idx(ps) {
        Some(vidx) if vidx < arr.len() => vec![arr[vidx].clone()],
        Some(_) => vec![arr[arr.len() - 1].clone()],
        None => arr,
    }
}

/// Resolve per-slot filament array entries at the active nozzle variant index (strict stride handling).
fn resolve_slot_variant_effective(
    ps: &BTreeMap<String, Value>,
    fil_key: &str,
    mach_key: &str,
    slot_idx0: usize,
    n_fil: usize,
) -> Vec<String> {
    let raw_f = as_list_exact(ps.get(fil_key));
    let mach_fbs = machine_variant_fallbacks(ps, mach_key);
    let act_v = resolve_active_nozzle_variant_idx(ps);
    if !raw_f.is_empty() && n_fil > 0 {
        let per = if raw_f.len() >= n_fil && raw_f.len().is_multiple_of(n_fil) {
            raw_f.len() / n_fil
        } else {
            1
        };
        let start = slot_idx0 * per;
        if start < raw_f.len() {
            let end = (start + per).min(raw_f.len());
            let seg = &raw_f[start..end];
            if per > 1
                && let Some(vidx) = act_v
                && vidx < seg.len()
            {
                let rv = &seg[vidx];
                if is_explicit_override(rv) {
                    return vec![rv.clone()];
                }
                return mach_fbs;
            }
            let mut out = Vec::new();
            for rv in seg {
                if is_explicit_override(rv) {
                    out.push(rv.clone());
                } else {
                    out.extend(mach_fbs.iter().cloned());
                }
            }
            if !out.is_empty() {
                return out;
            }
        }
    }
    mach_fbs
}

pub fn default_bambu_system_filaments_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(env_bin) = std::env::var("M3F_SLICER_BIN")
        && !env_bin.trim().is_empty()
    {
        let p = PathBuf::from(env_bin.trim());
        if let Some(dir) = p.parent() {
            candidates.push(dir.join("resources/profiles/BBL/filament"));
            if let Some(contents) = dir.parent() {
                candidates.push(contents.join("Resources/profiles/BBL/filament"));
            }
        }
    }
    if cfg!(target_os = "macos") {
        candidates.push(PathBuf::from(
            "/Applications/BambuStudio.app/Contents/Resources/profiles/BBL/filament",
        ));
        if let Ok(home) = std::env::var("HOME") {
            candidates.push(
                PathBuf::from(home)
                    .join("Applications/BambuStudio.app/Contents/Resources/profiles/BBL/filament"),
            );
        }
    } else if cfg!(target_os = "windows") {
        candidates.push(PathBuf::from(
            r"C:\Program Files\Bambu Studio\resources\profiles\BBL\filament",
        ));
        candidates.push(PathBuf::from(
            r"C:\Program Files (x86)\Bambu Studio\resources\profiles\BBL\filament",
        ));
        if let Ok(local_app) = std::env::var("LOCALAPPDATA") {
            candidates.push(
                PathBuf::from(local_app)
                    .join("Programs")
                    .join("Bambu Studio")
                    .join("resources")
                    .join("profiles")
                    .join("BBL")
                    .join("filament"),
            );
        }
    } else {
        candidates.push(PathBuf::from(
            "/usr/share/BambuStudio/resources/profiles/BBL/filament",
        ));
        candidates.push(PathBuf::from(
            "/opt/BambuStudio/resources/profiles/BBL/filament",
        ));
    }
    candidates.into_iter().find(|p| p.exists())
}

#[allow(clippy::too_many_arguments)]
pub fn evaluate_gui_slot_resolution_from_parsed(
    archive_path: &Path,
    ps: &BTreeMap<String, Value>,
    fil_snaps: &BTreeMap<usize, BTreeMap<String, Value>>,
    proc_snap: Option<&BTreeMap<String, Value>>,
    snap_parse_errors: &[String],
    referenced_extruders: Option<&BTreeSet<usize>>,
    system_filaments_dir: Option<&Path>,
    check_preset_naming: bool,
    max_filament_name_chars: usize,
    max_filament_display_cols: usize,
    max_process_name_chars: usize,
    max_process_display_cols: usize,
) -> BambuGuiSlotAuditReport {
    let mut failures: Vec<String> = snap_parse_errors.to_vec();
    let def_prof: Vec<String> = as_list_exact(ps.get("default_filament_profile"));
    if def_prof.is_empty() || def_prof.iter().any(|d| d.is_empty()) {
        failures.push(
            "project_settings.default_filament_profile 为空或缺失, GUI 缺失匹配时将退回机器默认 PLA Basic"
                .to_string(),
        );
    }
    for dp in &def_prof {
        if dp.to_ascii_lowercase().contains("pla") {
            failures.push(format!(
                "project_settings.default_filament_profile={def_prof:?} 含 PLA 模板, 任一槽位解析异常时 Bambu Studio GUI 将直接回退为 PLA Basic"
            ));
        }
    }

    let fil_names = as_list_exact(ps.get("filament_settings_id"));
    let fil_types = as_list_exact(ps.get("filament_type"));
    let fil_ids = as_list_exact(ps.get("filament_ids"));
    let fil_vendors = as_list_exact(ps.get("filament_vendor"));
    let fil_colours = as_list_exact(ps.get("filament_colour"));
    let fil_multi_colours = as_list_exact(ps.get("filament_multi_colour"));
    let raw_vol = as_list_exact(ps.get("filament_max_volumetric_speed"));
    let n_fil = fil_names.len().max(fil_types.len()).max(1);
    let inh_group = as_list_exact(ps.get("inherits_group"));
    let expected_slot_inherits: Vec<String> = if inh_group.len() > n_fil {
        inh_group[1..1 + n_fil].to_vec()
    } else {
        Vec::new()
    };
    let diff_to_sys = as_list_exact(ps.get("different_settings_to_system"));
    let printer_target = ps
        .get("printer_settings_id")
        .map(value_to_trimmed_string)
        .unwrap_or_default();
    let printer_model = ps
        .get("printer_model")
        .map(value_to_trimmed_string)
        .unwrap_or_default();

    for (key_label, arr) in [
        ("filament_settings_id", &fil_names),
        ("filament_type", &fil_types),
        ("filament_ids", &fil_ids),
        ("filament_vendor", &fil_vendors),
        ("filament_colour", &fil_colours),
        ("filament_multi_colour", &fil_multi_colours),
    ] {
        let invalid_elem = arr.iter().any(|v| {
            let s = v.trim();
            s.is_empty() || s.eq_ignore_ascii_case("nil") || s.eq_ignore_ascii_case("none")
        });
        if arr.len() != n_fil || invalid_elem {
            failures.push(format!(
                "project_settings.{key_label} 长度/内容无效 ({arr:?}), 与 {n_fil} 槽不匹配"
            ));
        }
    }

    if inh_group.len() != n_fil + 2 {
        failures.push(format!(
            "project_settings.inherits_group 长度 {} != 期望 {} ([process, *filaments, machine])",
            inh_group.len(),
            n_fil + 2
        ));
    }
    if !diff_to_sys.is_empty() && diff_to_sys.len() != n_fil + 2 {
        failures.push(format!(
            "project_settings.different_settings_to_system 长度 {} != 期望 {}",
            diff_to_sys.len(),
            n_fil + 2
        ));
    }

    for spec_s in as_list_exact(ps.get("filament_dev_value_count")) {
        if let Some((k, cnts)) = spec_s.split_once(':')
            && let Some(Value::Array(arr)) = ps.get(k)
        {
            let mut sum = 0usize;
            let mut ok = true;
            for c in cnts.split(',') {
                let cs = c.trim();
                if cs.is_empty() {
                    continue;
                }
                match cs.parse::<usize>() {
                    Ok(v) => sum += v,
                    Err(_) => {
                        ok = false;
                        break;
                    }
                }
            }
            if !ok {
                failures.push(format!("filament_dev_value_count 格式非法: {spec_s:?}"));
            } else if sum != arr.len() {
                failures.push(format!(
                    "filament_dev_value_count {k}: 计数和 {sum} != 数组长度 {}",
                    arr.len()
                ));
            }
        }
    }

    if let Some(ref_exts) = referenced_extruders {
        for &ex in ref_exts {
            if ex < 1 || ex > n_fil {
                failures.push(format!(
                    "model_settings 引用了越界挤出机槽位 extruder={ex} (总槽数 {n_fil})"
                ));
            }
        }
    }

    let n_var = match ps.get("print_extruder_variant") {
        Some(Value::Array(arr)) if !arr.is_empty() => arr.len(),
        _ => 1,
    };
    if !raw_vol.is_empty() && raw_vol.len() != n_fil && raw_vol.len() != n_fil * n_var {
        failures.push(format!(
            "filament_max_volumetric_speed 长度 {} 与 {n_fil}×{n_var} 不一致",
            raw_vol.len()
        ));
    }

    let check_sys_dir = system_filaments_dir.filter(|p| p.exists());
    let mut seen_names: BTreeMap<String, usize> = BTreeMap::new();
    let mut predictions = Vec::new();
    let fallback_label = def_prof
        .first()
        .cloned()
        .unwrap_or_else(|| "Bambu PLA Basic @BBL P2S".to_string());

    for idx in 0..n_fil {
        let slot_num = idx + 1;
        let fname = fil_names
            .get(idx)
            .map(|s| s.trim())
            .unwrap_or("")
            .to_string();
        let ftype = fil_types
            .get(idx)
            .map(|s| s.trim())
            .unwrap_or("")
            .to_string();
        let fid = fil_ids.get(idx).map(|s| s.trim()).unwrap_or("").to_string();
        let fvendor = fil_vendors
            .get(idx)
            .map(|s| s.trim())
            .unwrap_or("")
            .to_string();
        let slot_inh = expected_slot_inherits
            .get(idx)
            .map(|s| s.trim())
            .unwrap_or("")
            .to_string();
        let snap_key = format!("Metadata/filament_settings_{slot_num}.config");
        let snap = fil_snaps.get(&slot_num);
        let mut slot_issues = Vec::new();

        if fname.is_empty() {
            slot_issues.push("filament_settings_id 为空".to_string());
        } else if let Some(&prev_slot) = seen_names.get(&fname) {
            slot_issues.push(format!(
                "与槽 {prev_slot} 名称重复 ({fname:?}), PresetBundle 同名冲突会导致槽 {slot_num} 丢弃"
            ));
        } else {
            seen_names.insert(fname.clone(), slot_num);
            if check_preset_naming {
                if GLOBAL_BASE_FILAMENT_PRESET_NAMES.contains(&fname.as_str())
                    || fname.to_ascii_lowercase().contains("@bbl")
                {
                    slot_issues.push(format!(
                        "耗材名 {fname:?} 直接复用或撞名 Bambu Studio 通用底座预设, 应基于通用底座派生独立项目短名避免跨工程污染"
                    ));
                }
                if fname.to_ascii_lowercase().contains(".3mf") {
                    slot_issues.push(format!("耗材名 {fname:?} 含 .3mf 文件名后缀"));
                }
                let f_chars = fname.chars().count();
                let f_cols = preset_display_width(&fname);
                if f_chars > max_filament_name_chars || f_cols > max_filament_display_cols {
                    slot_issues.push(format!(
                        "耗材名过长 {fname:?} ({f_chars} 字符/{f_cols} 列 > 上限 {max_filament_name_chars} 字符/{max_filament_display_cols} 列)"
                    ));
                }
            }
        }

        if ftype.is_empty() || ftype.eq_ignore_ascii_case("UNKNOWN") {
            slot_issues.push("project_settings.filament_type 缺失".to_string());
        }
        if fid.is_empty() || fid.eq_ignore_ascii_case("none") {
            slot_issues.push("project_settings.filament_ids 缺失".to_string());
        }
        if fvendor.is_empty() || fvendor.eq_ignore_ascii_case("none") {
            slot_issues.push("project_settings.filament_vendor 缺失".to_string());
        }

        if slot_inh.is_empty() {
            slot_issues.push("inherits_group 对应基预设为空, GUI 无法回溯系统预设".to_string());
        } else if slot_inh.to_ascii_lowercase().contains("pla") {
            slot_issues.push(format!("inherits_group 指向 PLA 基预设 ({slot_inh:?})"));
        } else if let Some(sys_dir) = check_sys_dir
            && (slot_inh.contains("@BBL P2S") || printer_model.contains("P2S"))
        {
            let sys_json = sys_dir.join(format!("{slot_inh}.json"));
            if !sys_json.exists() {
                slot_issues.push(format!(
                    "继承预设 {slot_inh:?} 在 Bambu Studio P2S 系统预设目录中不存在 ({}), GUI 打开将找不到基预设而回退 PLA Basic",
                    sys_json.file_name().and_then(|s| s.to_str()).unwrap_or("")
                ));
            } else {
                match crate::io_util::read_bounded_utf8(&sys_json, 4 * 1024 * 1024)
                    .and_then(|txt| serde_json::from_str::<Value>(&txt).map_err(|e| e.to_string()))
                {
                    Ok(sdata) => {
                        let compat = as_list_exact(sdata.get("compatible_printers"));
                        if !compat.is_empty()
                            && !printer_model.is_empty()
                            && !compat.iter().any(|c| c.contains(&printer_model))
                        {
                            slot_issues.push(format!(
                                "基预设 {slot_inh:?} 的 compatible_printers={compat:?} 不兼容 {printer_model:?}"
                            ));
                        }
                    }
                    Err(exc) => {
                        slot_issues.push(format!(
                            "读取系统预设 {} 失败: {exc}",
                            sys_json.file_name().and_then(|s| s.to_str()).unwrap_or("")
                        ));
                    }
                }
            }
        } else if (printer_model.contains("P2S") || printer_target.contains("P2S"))
            && !KNOWN_P2S_FILAMENT_SYSTEM_PRESETS.contains(&slot_inh.as_str())
        {
            slot_issues.push(format!(
                "基预设 {slot_inh:?} 不在已知 Bambu Studio P2S 官方预设白名单中"
            ));
        }

        if !raw_vol.is_empty() && raw_vol.len() == n_fil * n_var {
            let seg: Vec<String> = raw_vol[idx * n_var..(idx + 1) * n_var]
                .iter()
                .map(|v| v.trim().to_ascii_lowercase())
                .collect();
            if seg
                .iter()
                .any(|v| v.is_empty() || v == "nil" || v == "none")
            {
                slot_issues.push(format!(
                    "filament_max_volumetric_speed 含 nil/空槽 ({seg:?})"
                ));
            }
        }

        match snap {
            None => {
                slot_issues.push(format!(
                    "缺少内嵌快照 {snap_key}, GUI 脱离本地用户预设即失去项目级耗材绑定"
                ));
            }
            Some(smap) => {
                let s_from = smap
                    .get("from")
                    .map(value_to_trimmed_string)
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if s_from != "project" {
                    slot_issues.push(format!("{snap_key}.from={s_from:?} 非 'project'"));
                }
                let s_name = smap
                    .get("name")
                    .map(value_to_trimmed_string)
                    .unwrap_or_default();
                let s_ids = as_list_exact(smap.get("filament_settings_id"));
                if s_name != fname || s_ids != vec![fname.clone()] {
                    slot_issues.push(format!(
                        "{snap_key} 名称/ID 失配 (name={s_name:?}, id={s_ids:?} vs 期望 {fname:?})"
                    ));
                }
                let s_inh = smap
                    .get("inherits")
                    .map(value_to_trimmed_string)
                    .unwrap_or_default();
                if s_inh != slot_inh || s_inh.is_empty() {
                    slot_issues.push(format!(
                        "{snap_key}.inherits={s_inh:?} 与 inherits_group={slot_inh:?} 不一致"
                    ));
                }
                let s_fid = smap
                    .get("filament_id")
                    .map(value_to_trimmed_string)
                    .unwrap_or_default();
                if s_fid.is_empty() || s_fid.eq_ignore_ascii_case("none") {
                    slot_issues.push(format!("{snap_key}.filament_id 缺失或为 null"));
                } else if !fid.is_empty() && s_fid != fid {
                    slot_issues.push(format!(
                        "{snap_key}.filament_id={s_fid:?} 与 project_settings {fid:?} 冲突"
                    ));
                }
                let s_types: Vec<String> = as_list_exact(smap.get("filament_type"))
                    .into_iter()
                    .filter(|x| !x.is_empty())
                    .collect();
                if s_types.is_empty() {
                    slot_issues.push(format!("{snap_key}.filament_type 缺失或为空"));
                } else if !ftype.is_empty() && s_types != vec![ftype.clone()] {
                    slot_issues.push(format!(
                        "{snap_key}.filament_type={s_types:?} 与 project_settings {ftype:?} 冲突"
                    ));
                }
                let s_vendors: Vec<String> = as_list_exact(smap.get("filament_vendor"))
                    .into_iter()
                    .filter(|x| !x.is_empty())
                    .collect();
                if s_vendors.is_empty() {
                    slot_issues.push(format!("{snap_key}.filament_vendor 缺失或为空"));
                } else if !fvendor.is_empty() && s_vendors != vec![fvendor.clone()] {
                    slot_issues.push(format!(
                        "{snap_key}.filament_vendor={s_vendors:?} 与 project_settings {fvendor:?} 冲突"
                    ));
                }
                let s_compat: Vec<String> = as_list_exact(smap.get("compatible_printers"))
                    .into_iter()
                    .filter(|x| !x.is_empty())
                    .collect();
                if s_compat.is_empty() {
                    slot_issues.push(format!(
                        "{snap_key}.compatible_printers 缺失, GUI 将判定当前机型不兼容并回退默认预设"
                    ));
                }
            }
        }

        let has_pla_default = def_prof.is_empty()
            || def_prof
                .iter()
                .any(|d| d.to_ascii_lowercase().contains("pla"));
        let fallback_triggered = !slot_issues.is_empty() || has_pla_default;
        let resolved = slot_issues.is_empty() && !has_pla_default;
        let predicted = if !slot_issues.is_empty() || fname.is_empty() {
            fallback_label.clone()
        } else {
            fname.clone()
        };
        let slot_label = if !fname.is_empty() {
            fname.as_str()
        } else if !ftype.is_empty() {
            ftype.as_str()
        } else {
            "未命名"
        };
        for si in &slot_issues {
            failures.push(format!("GUI 槽位 {slot_num} ({slot_label}): {si}"));
        }
        predictions.push(GuiSlotPrediction {
            slot_index: slot_num,
            declared_name: fname,
            inherits: slot_inh,
            filament_type: ftype,
            filament_id: fid,
            filament_vendor: fvendor,
            snapshot_present: snap.is_some(),
            predicted_display_name: predicted,
            fallback_triggered,
            fallback_target: if !slot_issues.is_empty() {
                Some(fallback_label.clone())
            } else {
                None
            },
            issues: slot_issues,
            resolved,
        });
    }

    let proc_id = ps
        .get("print_settings_id")
        .map(value_to_trimmed_string)
        .unwrap_or_default();
    if check_preset_naming {
        if proc_id.is_empty() {
            failures.push("工艺预设: project_settings.print_settings_id 为空".to_string());
        } else {
            if GLOBAL_BASE_PROCESS_PRESET_NAMES.contains(&proc_id.as_str())
                || proc_id.to_ascii_lowercase().contains("@bbl")
            {
                failures.push(format!(
                    "工艺名 {proc_id:?} 直接复用或撞名 Bambu Studio 通用底座预设, 应使用独立项目专属短名"
                ));
            }
            if proc_id.to_ascii_lowercase().contains(".3mf") {
                failures.push(format!("工艺名 {proc_id:?} 含 .3mf 文件名后缀"));
            }
            let p_chars = proc_id.chars().count();
            let p_cols = preset_display_width(&proc_id);
            if p_chars > max_process_name_chars || p_cols > max_process_display_cols {
                failures.push(format!(
                    "工艺名过长 {proc_id:?} ({p_chars} 字符/{p_cols} 列 > 上限 {max_process_name_chars} 字符/{max_process_display_cols} 列)"
                ));
            }
        }
        match proc_snap {
            None => {
                failures.push(
                    "工艺预设: 缺少内嵌快照 Metadata/process_settings_1.config, 项目工艺未与本机通用工艺底座物理隔离"
                        .to_string(),
                );
            }
            Some(pmap) => {
                let p_from = pmap
                    .get("from")
                    .map(value_to_trimmed_string)
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if p_from != "project" {
                    failures.push(format!(
                        "Metadata/process_settings_1.config.from={p_from:?} 非 'project'"
                    ));
                }
                let p_name = pmap
                    .get("name")
                    .map(value_to_trimmed_string)
                    .unwrap_or_default();
                let p_pid = pmap
                    .get("print_settings_id")
                    .map(value_to_trimmed_string)
                    .unwrap_or_default();
                if !proc_id.is_empty()
                    && (p_name != proc_id || (!p_pid.is_empty() && p_pid != proc_id))
                {
                    failures.push(format!(
                        "Metadata/process_settings_1.config 名称失配 (name={p_name:?}, print_settings_id={p_pid:?} vs 期望 {proc_id:?})"
                    ));
                }
                let p_inh = pmap
                    .get("inherits")
                    .map(value_to_trimmed_string)
                    .unwrap_or_default();
                if p_inh.is_empty() {
                    failures.push("Metadata/process_settings_1.config.inherits 为空".to_string());
                }
            }
        }
    }

    BambuGuiSlotAuditReport {
        archive_path: archive_path.to_path_buf(),
        default_filament_profile: def_prof,
        slots: predictions,
        passed: failures.is_empty(),
        failures,
        process_preset_name: proc_id,
    }
}

pub fn audit_bambu_3mf_gui_slot_resolution(
    archive_path: &Path,
    system_filaments_dir: Option<&Path>,
    check_preset_naming: bool,
) -> Result<BambuGuiSlotAuditReport, String> {
    let ctx = ThreeMFArchiveContext::open(archive_path)?;
    let mut ref_ext = BTreeSet::new();
    for om in ctx.model_settings.objects.values() {
        ref_ext.extend(om.extruders.iter().copied());
    }
    let default_dir = default_bambu_system_filaments_dir();
    let eff_dir = system_filaments_dir.or(default_dir.as_deref());
    Ok(evaluate_gui_slot_resolution_from_parsed(
        archive_path,
        &ctx.project_settings,
        &ctx.filament_settings,
        ctx.process_settings.as_ref(),
        &ctx.snap_parse_errors,
        Some(&ref_ext),
        eff_dir,
        check_preset_naming,
        MAX_FILAMENT_PRESET_NAME_CHARS,
        MAX_FILAMENT_PRESET_DISPLAY_COLS,
        MAX_PROCESS_PRESET_NAME_CHARS,
        MAX_PROCESS_PRESET_DISPLAY_COLS,
    ))
}

fn check_speed_slots_project(
    ps: &BTreeMap<String, Value>,
    require_uniform: bool,
) -> (Vec<String>, Vec<String>) {
    let mut violations = Vec::new();
    let mut asymmetries = Vec::new();

    let expected_slots = match ps.get("print_extruder_variant") {
        Some(Value::Array(arr)) if arr.len() >= 2 => Some(arr.len()),
        _ => None,
    };

    for &key in PROJECT_SPEED_SLOT_KEYS {
        let Some(raw_val) = ps.get(key) else {
            continue;
        };
        let allow_zero = key.ends_with("_acceleration") || key == "overhang_1_4_speed";
        if let Value::Array(arr) = raw_val {
            let vals: Vec<String> = arr.iter().map(value_to_trimmed_string).collect();
            if let Some(exp) = expected_slots
                && vals.len() != exp
            {
                violations.push(format!(
                    "project_settings.{key}: 喷嘴槽数 {} != 期望 {exp} ({vals:?})",
                    vals.len()
                ));
            }
            let mut nums = Vec::new();
            let mut bad_slots = Vec::new();
            for (idx, v) in vals.iter().enumerate() {
                match parse_float_str(v) {
                    Some(fv) if (if allow_zero { fv >= 0.0 } else { fv > 0.0 }) => nums.push(fv),
                    _ => bad_slots.push(idx),
                }
            }
            if !bad_slots.is_empty() {
                violations.push(format!(
                    "project_settings.{key}: 喷嘴槽 {bad_slots:?} 缺失/为 nil 或非法值 ({vals:?})"
                ));
            } else if nums.len() >= 2 {
                let mx = nums.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                let mn = nums.iter().copied().fold(f64::INFINITY, f64::min);
                if mx - mn > 1e-6 {
                    let msg = format!("project_settings.{key}: 3 喷嘴槽速度不对称 ({vals:?})");
                    asymmetries.push(msg.clone());
                    if require_uniform {
                        violations.push(msg);
                    }
                }
            }
        } else {
            let s = value_to_trimmed_string(raw_val);
            if let Some(exp) = expected_slots
                && exp >= 2
                && s.contains(',')
            {
                let parts: Vec<&str> = s.split(',').map(str::trim).collect();
                if parts.len() != exp || parts.iter().any(|p| parse_float_str(p).is_none()) {
                    violations.push(format!("project_settings.{key}: 速度槽格式异常 ({s:?})"));
                }
            } else {
                let fv = parse_float_str(&s);
                if fv.is_none_or(|v| if allow_zero { v < 0.0 } else { v <= 0.0 }) {
                    violations.push(format!("project_settings.{key}: 速度值非法 ({s:?})"));
                }
            }
        }
    }
    (violations, asymmetries)
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn check_layer_config_ranges(
    xml_bytes: Option<&[u8]>,
    build_item_count: usize,
    expected_slots: usize,
    require_uniform: bool,
    ps: &BTreeMap<String, Value>,
    max_thin_layer_aspect_w_h: Option<f64>,
    thin_layer_max_h_mm: f64,
    enforce_anti_buildup_budget: bool,
) -> Result<
    (
        Vec<String>,
        Vec<String>,
        usize,
        Vec<f64>,
        BTreeMap<usize, Vec<BTreeMap<String, String>>>,
    ),
    String,
> {
    let Some(bytes) = xml_bytes else {
        return Ok((Vec::new(), Vec::new(), 0, Vec::new(), BTreeMap::new()));
    };
    let root = parse_safe_xml(bytes, "Metadata/layer_config_ranges.xml")?;

    let mut issues = Vec::new();
    let mut asymmetries = Vec::new();
    let mut range_count = 0usize;
    let mut heights_set: BTreeSet<i64> = BTreeSet::new();
    let mut obj_ranges_map: BTreeMap<usize, Vec<BTreeMap<String, String>>> = BTreeMap::new();

    let global_iw = parse_float_val(ps.get("inner_wall_line_width"));
    let global_sol = parse_float_val(ps.get("internal_solid_infill_line_width"));
    let global_sp = parse_float_val(ps.get("sparse_infill_line_width"));
    let global_ow = parse_float_val(ps.get("outer_wall_line_width"));
    let noz_lcr = as_list_exact(ps.get("nozzle_diameter"))
        .iter()
        .filter_map(|x| parse_float_str(x))
        .find(|&v| v > 0.0)
        .unwrap_or(0.40);

    let mut seen_lcr_oids: BTreeSet<usize> = BTreeSet::new();
    for obj_el in root.children_named("object") {
        let oid_raw = obj_el.attr("id").unwrap_or("").trim();
        let Ok(oid) = oid_raw.parse::<usize>() else {
            issues.push(format!("layer_config_ranges: 非法 object id={oid_raw:?}"));
            continue;
        };
        if !seen_lcr_oids.insert(oid) {
            issues.push(format!(
                "ENUM-02: layer_config_ranges.xml 存在重复 <object id=\"{oid}\"> 定义 (后段可能静默覆盖前段变层高规则)"
            ));
        }
        if oid < 1 || (build_item_count > 0 && oid > build_item_count) {
            issues.push(format!(
                "ENUM-02: layer_config_ranges: object id={oid} 越出 <build><item> 1-based 索引范围 1..{build_item_count}"
            ));
        }
        for rng in obj_el.children_named("range") {
            range_count += 1;
            let min_z = rng.attr("min_z").and_then(parse_float_str);
            let max_z = rng.attr("max_z").and_then(parse_float_str);
            if min_z.is_none() || max_z.is_none() || max_z.unwrap() <= min_z.unwrap() {
                issues.push(format!(
                    "layer_config_ranges object[{oid}]: 非法高度区间 min_z={:?}, max_z={:?}",
                    rng.attr("min_z"),
                    rng.attr("max_z")
                ));
            }
            let mut opts: BTreeMap<String, String> = BTreeMap::new();
            for opt in rng.children_named("option") {
                let k = opt.attr("opt_key").unwrap_or("").trim();
                let v = opt.text.trim();
                if !k.is_empty() {
                    opts.insert(k.to_string(), v.to_string());
                }
            }
            let mut rec_opts = opts.clone();
            if let Some(mz) = min_z {
                rec_opts.insert("__min_z__".to_string(), mz.to_string());
            }
            if let Some(xz) = max_z {
                rec_opts.insert("__max_z__".to_string(), xz.to_string());
            }
            obj_ranges_map.entry(oid).or_default().push(rec_opts);

            if !opts.contains_key("extruder") {
                issues.push(format!(
                    "layer_config_ranges object[{oid}] [{min_z:?}..{max_z:?}]: 缺少必需基线键 extruder"
                ));
            }
            let mut lh = None;
            match opts.get("layer_height") {
                None => issues.push(format!(
                    "layer_config_ranges object[{oid}] [{min_z:?}..{max_z:?}]: 缺少必需基线键 layer_height"
                )),
                Some(lh_s) => match parse_float_str(lh_s) {
                    Some(v) if v > 0.0 => {
                        lh = Some(v);
                        heights_set.insert((round_n(v, 3) * 1000.0).round() as i64);
                    }
                    _ => issues.push(format!(
                        "layer_config_ranges object[{oid}]: 非法 layer_height={lh_s:?}"
                    )),
                },
            }

            if let (Some(max_ar), Some(lh_v)) = (max_thin_layer_aspect_w_h, lh)
                && lh_v >= 0.06
                && lh_v <= thin_layer_max_h_mm + 1e-6
            {
                let w_in_lim = (0.90 * noz_lcr).max(max_ar * lh_v);
                let w_ow_lim = (0.95 * noz_lcr).max(max_ar * lh_v);
                let eff_iw = opts
                    .get("inner_wall_line_width")
                    .and_then(|s| parse_float_str(s))
                    .or(global_iw);
                if let Some(w) = eff_iw
                    && w > w_in_lim + 1e-6
                {
                    issues.push(format!(
                        "layer_config_ranges object[{oid}] [{min_z:?}..{max_z:?}] (H={lh_v:.2} mm): 内墙线宽 {w:.2} mm > 上限 {w_in_lim:.3} mm (薄层宽扁比 W/H={:.2}), 易诱发喷嘴平底刨料粘挂",
                        w / lh_v
                    ));
                }
                let eff_sol = opts
                    .get("internal_solid_infill_line_width")
                    .and_then(|s| parse_float_str(s))
                    .or(global_sol);
                if let Some(w) = eff_sol
                    && w > w_in_lim + 1e-6
                {
                    issues.push(format!(
                        "layer_config_ranges object[{oid}] [{min_z:?}..{max_z:?}] (H={lh_v:.2} mm): 内部实心线宽 {w:.2} mm > 上限 {w_in_lim:.3} mm (薄层宽扁比 W/H={:.2}), 易诱发薄层刨料起球",
                        w / lh_v
                    ));
                }
                if enforce_anti_buildup_budget {
                    let eff_sp = opts
                        .get("sparse_infill_line_width")
                        .and_then(|s| parse_float_str(s))
                        .or(global_sp);
                    if let Some(w) = eff_sp
                        && w > w_in_lim + 1e-6
                    {
                        issues.push(format!(
                            "layer_config_ranges object[{oid}] [{min_z:?}..{max_z:?}] (H={lh_v:.2} mm): 稀疏填充线宽 {w:.2} mm > 上限 {w_in_lim:.3} mm (薄层宽扁比 W/H={:.2}), 易诱发薄层稀疏填充刨料积料",
                            w / lh_v
                        ));
                    }
                    let eff_ow = opts
                        .get("outer_wall_line_width")
                        .and_then(|s| parse_float_str(s))
                        .or(global_ow);
                    if let Some(w) = eff_ow
                        && w > w_ow_lim + 1e-6
                    {
                        issues.push(format!(
                            "layer_config_ranges object[{oid}] [{min_z:?}..{max_z:?}] (H={lh_v:.2} mm): 外墙线宽 {w:.2} mm > 上限 {w_ow_lim:.3} mm (薄层宽扁比 W/H={:.2}), 易诱发薄层外墙刨料",
                            w / lh_v
                        ));
                    }
                }
            }

            for &skey in LAYER_RANGE_SPEED_KEYS {
                let Some(sval) = opts.get(skey) else {
                    continue;
                };
                let allow_zero = skey == "overhang_1_4_speed";
                let parts: Vec<&str> = sval.split(',').map(str::trim).collect();
                if expected_slots >= 2 {
                    if parts.len() != expected_slots {
                        issues.push(format!(
                            "layer_config_ranges object[{oid}].{skey}={sval:?}: 必须覆盖全部 {expected_slots} 个喷嘴槽"
                        ));
                        continue;
                    }
                    let mut nums = Vec::new();
                    let mut bad_idx = Vec::new();
                    for (idx, p) in parts.iter().enumerate() {
                        match parse_float_str(p) {
                            Some(fv) if (if allow_zero { fv >= 0.0 } else { fv > 0.0 }) => {
                                nums.push(fv);
                            }
                            _ => bad_idx.push(idx),
                        }
                    }
                    if !bad_idx.is_empty() {
                        issues.push(format!(
                            "layer_config_ranges object[{oid}].{skey}={sval:?}: 喷嘴槽 {bad_idx:?} 为 nil 或非法 (标准喷嘴降速将静默失效)"
                        ));
                    } else if nums.len() >= 2 {
                        let mx = nums.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                        let mn = nums.iter().copied().fold(f64::INFINITY, f64::min);
                        if mx - mn > 1e-6 {
                            let msg = format!(
                                "layer_config_ranges object[{oid}].{skey}={sval:?}: 3 喷嘴槽速度不对称"
                            );
                            asymmetries.push(msg.clone());
                            if require_uniform {
                                issues.push(msg);
                            }
                        }
                    }
                } else {
                    let fv = parse_float_str(sval);
                    if fv.is_none_or(|v| if allow_zero { v < 0.0 } else { v <= 0.0 }) {
                        issues.push(format!(
                            "layer_config_ranges object[{oid}].{skey}={sval:?}: 非法速度值"
                        ));
                    }
                }
            }
        }
    }

    let heights: Vec<f64> = heights_set
        .into_iter()
        .map(|m| round_n(m as f64 / 1000.0, 3))
        .collect();
    Ok((issues, asymmetries, range_count, heights, obj_ranges_map))
}

fn is_explicit_override(val: &str) -> bool {
    let s = val.trim();
    !s.is_empty() && !s.eq_ignore_ascii_case("nil") && !s.eq_ignore_ascii_case("none")
}

pub fn audit_bambu_3mf_static(
    archive_path: &Path,
    policy: Option<&BambuAuditPolicy>,
    ambient: Option<&AmbientEnvironment>,
    ironing_scenario: &str,
    enclosure_state: Option<&str>,
) -> Result<BambuStaticAuditReport, String> {
    let default_pol = BambuAuditPolicy::default();
    let pol = policy.unwrap_or(&default_pol);
    let meta = std::fs::metadata(archive_path)
        .map_err(|e| format!("无法读取 3MF {}: {e}", archive_path.display()))?;
    if meta.len() as usize > MAX_3MF_BYTES_DEFAULT {
        return Err(format!(
            "3MF 文件大小 {} B 超出上限 {MAX_3MF_BYTES_DEFAULT} B",
            meta.len()
        ));
    }
    let raw = crate::io_util::read_bounded_bytes(archive_path, MAX_3MF_BYTES_DEFAULT)
        .map_err(|e| format!("读取 3MF 失败 {}: {e}", archive_path.display()))?;
    audit_bambu_3mf_static_bytes(
        archive_path,
        &raw,
        pol,
        ambient,
        ironing_scenario,
        enclosure_state,
    )
}

pub fn audit_bambu_3mf_static_bytes(
    archive_path: &Path,
    raw: &[u8],
    pol: &BambuAuditPolicy,
    ambient: Option<&AmbientEnvironment>,
    ironing_scenario: &str,
    enclosure_state: Option<&str>,
) -> Result<BambuStaticAuditReport, String> {
    audit_bambu_3mf_static_bytes_with_seal(
        archive_path,
        raw,
        pol,
        ambient,
        ironing_scenario,
        enclosure_state,
        None,
    )
}

pub(crate) fn audit_bambu_3mf_static_bytes_with_seal(
    archive_path: &Path,
    raw: &[u8],
    pol: &BambuAuditPolicy,
    ambient: Option<&AmbientEnvironment>,
    ironing_scenario: &str,
    enclosure_state: Option<&str>,
    fasteners_sealed_override: Option<bool>,
) -> Result<BambuStaticAuditReport, String> {
    let (interop_rep, ctx_res) = if pol.enforce_3mf_interop {
        let opts = InteropCheckOptions {
            max_uncompressed_bytes: pol.max_uncompressed_bytes,
            ..Default::default()
        };
        let label = archive_path.to_string_lossy();
        let bundle = audit_3mf_interop_bundle(&label, raw.to_vec(), &opts, true);
        let ir = bundle.report.clone();
        let ctx_r = ThreeMFArchiveContext::from_interop_bundle(archive_path.to_path_buf(), bundle);
        (Some(ir), ctx_r)
    } else {
        (
            None,
            ThreeMFArchiveContext::from_bytes(archive_path.to_path_buf(), raw.to_vec()),
        )
    };

    let ctx = match ctx_res {
        Ok(c) => c,
        Err(exc) => {
            let err_list = if let Some(ref ir) = interop_rep
                && !ir.failures.is_empty()
            {
                ir.failures.clone()
            } else {
                vec![format!("严格 XML/3MF 解析失败: {exc}")]
            };
            let err_actions = crate::rules::fix_actions::build_fix_actions(&err_list, &[]);
            return Ok(BambuStaticAuditReport {
                archive_path: archive_path.to_path_buf(),
                plate_ids: Vec::new(),
                plate_titles: BTreeMap::new(),
                plate_count: 0,
                total_object_count: 0,
                audited_object_count: 0,
                plates_inventory: Vec::new(),
                object_names: Vec::new(),
                wall_generator: String::new(),
                brim_type: String::new(),
                object_brim_overrides: BTreeMap::new(),
                enable_support: false,
                object_support_overrides: BTreeMap::new(),
                filament_slots: Vec::new(),
                overhang_fan_thresholds: Vec::new(),
                fan_min_speeds: Vec::new(),
                fan_max_speeds: Vec::new(),
                overhang_fan_speeds: Vec::new(),
                name_violations: Vec::new(),
                shared_mesh_violations: Vec::new(),
                orphan_model_files: Vec::new(),
                speed_slot_violations: Vec::new(),
                speed_asymmetry_warnings: Vec::new(),
                layer_range_issues: Vec::new(),
                layer_range_count: 0,
                layer_range_heights: Vec::new(),
                failures: err_list,
                passed: false,
                plate_grid_violations: Vec::new(),
                enum_violations: Vec::new(),
                seam_and_bed_violations: Vec::new(),
                gui_slot_predictions: Vec::new(),
                gui_slot_violations: Vec::new(),
                interop: interop_rep,
                ambient_warnings: Vec::new(),
                nozzle_diameter_mm: 0.40,
                brim_required_object_names: Vec::new(),
                brim_exempt_plate_ids: Vec::new(),
                declared_thread_bands: Vec::new(),
                min_warping_sf: None,
                min_tipping_sf: None,
                provenance_present: false,
                provenance_sha_valid: false,
                min_dlm_sf: None,
                min_ila_ratio: None,
                top_surface_pattern_passed: true,
                surface_warnings: Vec::new(),
                fix_actions: err_actions,
            });
        }
    };

    if !ctx.member_names.contains("3D/3dmodel.model") {
        return Err(format!(
            "3MF 缺少 3D/3dmodel.model: {}",
            archive_path.display()
        ));
    }
    if !ctx.member_names.contains("Metadata/model_settings.config") {
        return Err(format!(
            "3MF 缺少 Metadata/model_settings.config: {}",
            archive_path.display()
        ));
    }

    let ps = &ctx.project_settings;
    let proc_snap = ctx.process_settings.as_ref();
    let fil_snaps = &ctx.filament_settings;
    let disk_object_models: Vec<String> = ctx
        .member_names
        .iter()
        .filter(|n| n.starts_with("3D/Objects/") && n.ends_with(".model"))
        .cloned()
        .collect();

    // 1. Parse 3D/3dmodel.model object->component paths, build items, and world (tx, ty)
    let mut obj_to_model_paths: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut obj_to_build_xy: BTreeMap<String, Vec<(f64, f64)>> = BTreeMap::new();
    let mut build_idx_to_oid_str: BTreeMap<usize, String> = BTreeMap::new();
    let mut referenced_models: BTreeSet<String> = BTreeSet::new();
    let mut build_item_count = 0usize;

    if let Some(root_pm) = ctx.parsed_models.get("3D/3dmodel.model") {
        for (oid, comps) in &root_pm.components {
            for comp in comps {
                if let Some(ref p) = comp.path {
                    let rel = p.trim_start_matches('/').to_string();
                    obj_to_model_paths
                        .entry(oid.clone())
                        .or_default()
                        .insert(rel.clone());
                    referenced_models.insert(rel);
                }
            }
        }
        for (idx0, item) in root_pm.build_items.iter().enumerate() {
            build_item_count += 1;
            build_idx_to_oid_str.insert(idx0 + 1, item.object_id.clone());
            if let Some(ref tf_str) = item.raw_transform {
                let parts: Vec<&str> = tf_str.split_whitespace().collect();
                if parts.len() == 12
                    && let (Some(tx), Some(ty)) =
                        (parse_float_str(parts[9]), parse_float_str(parts[10]))
                {
                    obj_to_build_xy
                        .entry(item.object_id.clone())
                        .or_default()
                        .push((tx, ty));
                }
            }
        }
    }

    // 2. Model settings metadata extraction
    let mut name_violations = Vec::new();
    let mut object_names = Vec::new();
    let mut obj_id_to_name: BTreeMap<String, String> = BTreeMap::new();
    let mut obj_id_to_meta: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut obj_id_to_own_meta: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    type PartMetaList = Vec<(String, BTreeMap<String, String>)>;
    let mut obj_id_to_part_metas: BTreeMap<String, PartMetaList> = BTreeMap::new();
    let mut object_brim_overrides: BTreeMap<String, String> = BTreeMap::new();
    let mut object_brim_overrides_by_id: BTreeMap<i64, (String, String)> = BTreeMap::new();
    let mut part_brim_overrides: Vec<(Option<i64>, String, String)> = Vec::new();
    let mut object_support_overrides: BTreeMap<String, bool> = BTreeMap::new();
    let mut object_enum_overrides: Vec<(String, String, String)> = Vec::new();
    let mut obj_to_extruders: BTreeMap<String, BTreeSet<usize>> = BTreeMap::new();

    for &oid_i64 in &ctx.model_settings.object_order {
        let Some(om) = ctx.model_settings.objects.get(&oid_i64) else {
            continue;
        };
        let oid = om.object_id_str.clone();
        let oname = om.name.clone();
        object_names.push(oname.clone());
        obj_id_to_name.insert(oid.clone(), oname.clone());
        obj_id_to_own_meta.insert(oid.clone(), om.own_meta.clone());
        let mut merged_obj_meta = om.own_meta.clone();
        let mut part_metas_list = Vec::new();

        if let Some(err) = check_bambu_name(&oname, &format!("对象 object[{oid}]")) {
            name_violations.push(err);
        }
        if let Some(bt) = om.own_meta.get("brim_type") {
            object_brim_overrides.insert(oname.clone(), bt.clone());
            object_brim_overrides_by_id.insert(oid_i64, (oname.clone(), bt.clone()));
        }
        if let Some(es) = om.own_meta.get("enable_support") {
            object_support_overrides.insert(oname.clone(), is_true_flag_str(es));
        }
        for ek in [
            "top_one_wall_type",
            "top_surface_pattern",
            "bottom_surface_pattern",
        ] {
            if let Some(ev) = om.own_meta.get(ek)
                && !ev.is_empty()
            {
                object_enum_overrides.push((oname.clone(), ek.to_string(), ev.clone()));
            }
        }
        if let Some(ex) = om
            .own_meta
            .get("extruder")
            .and_then(|s| s.trim().parse::<usize>().ok())
        {
            obj_to_extruders.entry(oid.clone()).or_default().insert(ex);
        }

        for part in &om.parts {
            part_metas_list.push((part.name.clone(), part.meta.clone()));
            if let Some(pn) = part.meta.get("name")
                && !pn.is_empty()
                && let Some(perr) =
                    check_bambu_name(pn, &format!("零件 object[{oid}]/part[{}]", part.part_id))
            {
                name_violations.push(perr);
            }
            if let Some(ex) = part
                .meta
                .get("extruder")
                .and_then(|s| s.trim().parse::<usize>().ok())
            {
                obj_to_extruders.entry(oid.clone()).or_default().insert(ex);
            }
            if let Some(pbt) = part.meta.get("brim_type") {
                part_brim_overrides.push((Some(oid_i64), oname.clone(), pbt.clone()));
                object_brim_overrides.insert(oname.clone(), pbt.clone());
                object_brim_overrides_by_id.insert(oid_i64, (oname.clone(), pbt.clone()));
            }
            for (k, v) in &part.meta {
                if k != "name" && k != "matrix" && k != "source_file" {
                    merged_obj_meta.insert(k.clone(), v.clone());
                }
            }
        }
        obj_id_to_meta.insert(oid.clone(), merged_obj_meta);
        obj_id_to_part_metas.insert(oid, part_metas_list);
    }

    let mut plate_titles: BTreeMap<i32, String> = BTreeMap::new();
    let mut plate_to_objs: BTreeMap<i32, Vec<String>> = BTreeMap::new();
    let mut plate_to_obj_instances: BTreeMap<i32, Vec<(String, usize)>> = BTreeMap::new();
    let mut extruder_to_plates: BTreeMap<usize, BTreeSet<i32>> = BTreeMap::new();

    for (&pid_i64, pl) in &ctx.model_settings.plates {
        let pid = pid_i64 as i32;
        plate_titles.insert(pid, pl.title.clone());
        if !pl.title.is_empty()
            && let Some(terr) = check_bambu_name(&pl.title, &format!("盘 {pid} 标题"))
        {
            name_violations.push(terr);
        }
        for &(oid_i64, inst_idx) in &pl.object_instances {
            let oid = oid_i64.to_string();
            plate_to_objs.entry(pid).or_default().push(oid.clone());
            plate_to_obj_instances
                .entry(pid)
                .or_default()
                .push((oid.clone(), inst_idx));
            if let Some(exts) = obj_to_extruders.get(&oid)
                && !exts.is_empty()
            {
                for &ex in exts {
                    extruder_to_plates.entry(ex).or_default().insert(pid);
                }
            } else {
                extruder_to_plates.entry(1).or_default().insert(pid);
            }
        }
    }
    let plate_ids: Vec<i32> = plate_titles.keys().copied().collect();

    // 2b. Plate grid bounds check
    let mut plate_grid_violations = Vec::new();
    let (bed_w, bed_d) = parse_bed_dimensions(ps);
    let expected_centers = compute_bambu_plate_centers(&plate_ids, bed_w, bed_d, 1.2);
    if !plate_ids.is_empty() {
        let lim_x = 0.5 * bed_w + 2.0;
        let lim_y = 0.5 * bed_d + 2.0;
        for &pid in &plate_ids {
            let (cx, cy) = expected_centers[&pid];
            if let Some(insts) = plate_to_obj_instances.get(&pid) {
                for (oid, inst_idx) in insts {
                    let Some(coords) = obj_to_build_xy.get(oid) else {
                        continue;
                    };
                    if coords.is_empty() {
                        continue;
                    }
                    let (tx, ty) = coords[*inst_idx.min(&(coords.len() - 1))];
                    if (tx - cx).abs() > lim_x || (ty - cy).abs() > lim_y {
                        let nm = obj_id_to_name.get(oid).map(String::as_str).unwrap_or(oid);
                        plate_grid_violations.push(format!(
                            "盘 {pid} 对象 {oid} ({nm}) 坐标 ({tx:.1}, {ty:.1}) 越出 Bambu {} 盘自动排盘网格中心 ({cx:.1}, {cy:.1}) ±({:.0}, {:.0}) mm (打开或 CLI 切片将触发 rc=206 越界)",
                            plate_ids.len(),
                            bed_w / 2.0,
                            bed_d / 2.0
                        ));
                    }
                }
            }
        }
    }

    // 3. Shared mesh across plates & orphan models
    let mut model_to_plates: BTreeMap<String, BTreeSet<i32>> = BTreeMap::new();
    for (&pid, oids) in &plate_to_objs {
        for oid in oids {
            if let Some(paths) = obj_to_model_paths.get(oid) {
                for mp in paths {
                    model_to_plates.entry(mp.clone()).or_default().insert(pid);
                }
            }
        }
    }
    let mut shared_mesh_violations = Vec::new();
    for (mp, pids) in &model_to_plates {
        if pids.len() > 1 {
            let list: Vec<i32> = pids.iter().copied().collect();
            shared_mesh_violations.push(format!(
                "多盘共享同一网格文件 {mp}: 同时被盘 {list:?} 引用 (违背多盘网格隔离铁律)"
            ));
        }
    }
    let orphan_models: Vec<String> = disk_object_models
        .into_iter()
        .filter(|m| !referenced_models.contains(m))
        .collect();

    // 4. Filament volumetric slots (scale 0.4 mm MVS baseline by (nozzle_d / 0.40)^2 for larger bores)
    let declared_noz_mm = as_list_exact(ps.get("nozzle_diameter"))
        .first()
        .and_then(|s| parse_float_str(s))
        .filter(|&v| v > 0.05 && v <= 2.0)
        .unwrap_or(0.40);
    let mvs_bore_scale = (declared_noz_mm / 0.40).powi(2).max(1.0);
    let fil_types = as_list_exact(ps.get("filament_type"));
    let fil_names = as_list_exact(ps.get("filament_settings_id"));
    let raw_vol = as_list_exact(ps.get("filament_max_volumetric_speed"));
    let raw_flow_all = as_list_exact(ps.get("filament_flow_ratio"));
    let n_fil = fil_types.len().max(fil_names.len()).max(1);
    let slots_per_fil = if raw_vol.len() >= n_fil && raw_vol.len().is_multiple_of(n_fil) {
        raw_vol.len() / n_fil
    } else {
        1
    };
    let flow_slots_per_fil =
        if raw_flow_all.len() >= n_fil && raw_flow_all.len().is_multiple_of(n_fil) {
            raw_flow_all.len() / n_fil
        } else {
            1
        };

    let mut filament_slots = Vec::with_capacity(n_fil);
    for i in 0..n_fil {
        let ftype = fil_types
            .get(i)
            .cloned()
            .unwrap_or_else(|| "UNKNOWN".to_string());
        let fname = fil_names.get(i).cloned().unwrap_or_default();
        let seg: Vec<String> = if !raw_vol.is_empty() && i * slots_per_fil < raw_vol.len() {
            raw_vol[i * slots_per_fil..((i + 1) * slots_per_fil).min(raw_vol.len())].to_vec()
        } else {
            Vec::new()
        };
        let fseg: Vec<String> =
            if !raw_flow_all.is_empty() && i * flow_slots_per_fil < raw_flow_all.len() {
                raw_flow_all
                    [i * flow_slots_per_fil..((i + 1) * flow_slots_per_fil).min(raw_flow_all.len())]
                    .to_vec()
            } else {
                Vec::new()
            };
        let max_flow_r = fseg
            .iter()
            .filter_map(|x| parse_float_str(x))
            .filter(|&v| v > 0.0)
            .reduce(f64::max);
        let mut nums = Vec::new();
        let mut has_missing = false;
        for item in &seg {
            match parse_float_str(item) {
                Some(fv) if fv > 0.0 => nums.push(fv),
                _ => has_missing = true,
            }
        }
        let max_decl = nums.iter().copied().reduce(f64::max);
        let mat_cap = material_volumetric_cap(&ftype, &fname).map(|c| c * mvs_bore_scale);
        let max_decl_cap = pol.max_declared_volumetric_speed_mm3s * mvs_bore_scale;
        let mut unit_err = false;
        if let Some(md) = max_decl {
            if md > max_decl_cap {
                unit_err = true;
            } else if pol.enforce_material_volumetric_caps
                && let Some(mc) = mat_cap
                && md > mc * 1.25
            {
                unit_err = true;
            }
        }
        let used_plates: Vec<i32> = extruder_to_plates
            .get(&(i + 1))
            .map(|s| s.iter().copied().collect())
            .unwrap_or_default();
        filament_slots.push(FilamentSlotVolumetricInfo {
            slot_index: i + 1,
            filament_type: ftype,
            filament_name: fname,
            raw_values: seg,
            numeric_values: nums,
            max_declared_mm3s: max_decl,
            material_cap_mm3s: mat_cap,
            has_missing_slot: has_missing,
            is_unit_error: unit_err,
            used_by_plates: used_plates,
            max_flow_ratio: max_flow_r,
        });
    }

    // 5. Speed slots & LCR checks
    let expected_slots = match ps.get("print_extruder_variant") {
        Some(Value::Array(arr)) if arr.len() >= 2 => arr.len(),
        _ => 1,
    };
    let (speed_violations, mut speed_asym) =
        check_speed_slots_project(ps, pol.require_uniform_nozzle_speeds);
    let (lcr_issues, lcr_asym, lcr_count, lcr_heights, lcr_obj_ranges) =
        match check_layer_config_ranges(
            ctx.raw_layer_config_ranges_xml.as_deref(),
            build_item_count,
            expected_slots,
            pol.require_uniform_nozzle_speeds,
            ps,
            pol.max_thin_layer_aspect_w_h,
            pol.thin_layer_aspect_max_layer_h_mm,
            pol.enforce_anti_buildup_budget,
        ) {
            Ok(res) => res,
            Err(e) => (
                vec![format!("layer_config_ranges.xml 解析失败: {e}")],
                Vec::new(),
                0,
                Vec::new(),
                BTreeMap::new(),
            ),
        };
    speed_asym.extend(lcr_asym);

    let wall_generator = ps
        .get("wall_generator")
        .map(value_to_trimmed_string)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "classic".to_string())
        .to_ascii_lowercase();
    let brim_type = ps
        .get("brim_type")
        .map(value_to_trimmed_string)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "auto_brim".to_string());
    let enable_support = is_true_flag_val(ps.get("enable_support"));
    let ov_thresh = as_list_exact(ps.get("overhang_fan_threshold"));
    let fan_min = as_list_exact(ps.get("fan_min_speed"));
    let fan_max = as_list_exact(ps.get("fan_max_speed"));
    let ov_fan = as_list_exact(ps.get("overhang_fan_speed"));

    // 6. Aggregate static gate failures
    let mut failures: Vec<String> = Vec::new();
    let mut enum_violations: Vec<String> = Vec::new();
    let mut seam_and_bed_violations: Vec<String> = Vec::new();

    failures.extend(name_violations.iter().cloned());
    if pol.forbid_shared_mesh_across_plates {
        failures.extend(shared_mesh_violations.iter().cloned());
    }
    if pol.forbid_orphan_object_models && !orphan_models.is_empty() {
        failures.push(format!("存在未被引用的孤儿网格文件: {orphan_models:?}"));
    }
    if pol.enforce_plate_grid_bounds {
        failures.extend(plate_grid_violations.iter().cloned());
    }
    failures.extend(speed_violations.iter().cloned());
    failures.extend(lcr_issues.iter().cloned());

    // 6a. Machine baseline lock
    if pol.enforce_machine_baseline {
        let b = p2s_carbide_04_engineering_baseline();
        let actual_bed = ps
            .get("curr_bed_type")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        if actual_bed != b.bed_type {
            failures.push(format!(
                "机台基线偏离: curr_bed_type={actual_bed:?}, 要求 {:?} (工程打印板)",
                b.bed_type
            ));
        }
        let actual_model = ps
            .get("printer_model")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        if actual_model != b.printer_model {
            failures.push(format!(
                "机台基线偏离: printer_model={actual_model:?}, 要求 {:?}",
                b.printer_model
            ));
        }
        let actual_pid = ps
            .get("printer_settings_id")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        if actual_pid != b.printer_settings_id {
            failures.push(format!(
                "机台基线偏离: printer_settings_id={actual_pid:?}, 要求 {:?}",
                b.printer_settings_id
            ));
        }
        for key in ["nozzle_diameter", "extruder_nozzle_diameter"] {
            let vals = as_list_exact(ps.get(key));
            let nums: Vec<Option<f64>> = vals.iter().map(|x| parse_float_str(x)).collect();
            if nums.is_empty()
                || nums
                    .iter()
                    .any(|v| v.is_none_or(|x| (x - b.nozzle_diameter_mm).abs() > 1e-6))
            {
                failures.push(format!(
                    "机台基线偏离: {key}={vals:?}, 要求全部 {} mm 碳化钨高流量喷嘴",
                    b.nozzle_diameter_mm
                ));
            }
        }
        for key in ["nozzle_volume_type", "extruder_nozzle_volume_type"] {
            let vals = as_list_exact(ps.get(key));
            if vals.is_empty() || vals.iter().any(|v| v.as_str() != b.nozzle_volume_type) {
                failures.push(format!(
                    "机台基线偏离: {key}={vals:?}, 要求全部 {:?} 高流量喷嘴",
                    b.nozzle_volume_type
                ));
            }
        }
        let start_gcode = ps
            .get("machine_start_gcode")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        if b.auto_bed_leveling
            && (!start_gcode.contains("G29") || !start_gcode.contains("G29.2 S1"))
        {
            failures.push(
                "机台基线偏离: machine_start_gcode 缺少 G29 自动调平 / G29.2 S1 启用指令"
                    .to_string(),
            );
        }
        let hrc_raw = as_list_exact(ps.get("required_nozzle_HRC"));
        for idx in 0..n_fil {
            let ftype = fil_types
                .get(idx)
                .map(|s| s.trim().to_uppercase())
                .unwrap_or_default();
            let hrc = hrc_raw.get(idx).and_then(|s| parse_float_str(s));
            if ftype.contains("CF") && hrc.is_none_or(|v| v + 1e-6 < b.min_nozzle_hrc as f64) {
                failures.push(format!(
                    "机台基线偏离: 耗材槽 {} ({ftype}) required_nozzle_HRC={hrc:?} < {} (碳化钨/硬化高流量喷嘴红线)",
                    idx + 1,
                    b.min_nozzle_hrc
                ));
            }
        }
    }

    // Stock filaments check
    if pol.enforce_stock_filaments {
        let allowed_pairs: BTreeSet<(String, String)> = FILAMENT_STOCK_CATALOG
            .iter()
            .map(|s| (s.material_type.to_uppercase(), s.color_hex.to_uppercase()))
            .collect();
        let def_prof = as_list_exact(ps.get("default_filament_profile"));
        for dp in &def_prof {
            if dp.to_ascii_lowercase().contains("pla") {
                failures.push(format!(
                    "default_filament_profile={def_prof:?} 残留 PLA 默认模板, 易致 Bambu Studio GUI 退回 PLA Basic"
                ));
            }
        }
        let mut seen_names: BTreeMap<String, usize> = BTreeMap::new();
        let fil_colours = as_list_exact(ps.get("filament_colour"));
        for idx in 0..n_fil {
            let ftype = fil_types
                .get(idx)
                .map(|s| s.trim().to_uppercase())
                .unwrap_or_default();
            let fcol = fil_colours
                .get(idx)
                .map(|s| s.trim().to_uppercase())
                .unwrap_or_default();
            let fname = fil_names.get(idx).map(|s| s.trim()).unwrap_or("");
            if !fname.is_empty() {
                if let Some(&prev) = seen_names.get(fname) {
                    failures.push(format!(
                        "耗材槽 {} 与槽 {prev} 名称重复 ({fname:?}), 同名 preset 会触发 Bambu Studio GUI 退回 PLA Basic",
                        idx + 1
                    ));
                }
                seen_names.insert(fname.to_string(), idx + 1);
            }
            if ftype.contains("PLA") || !allowed_pairs.contains(&(ftype.clone(), fcol.clone())) {
                let lbl = if !fname.is_empty() { fname } else { &ftype };
                failures.push(format!(
                    "耗材槽 {} ({lbl}): 材质/色号 ({ftype:?}, {fcol:?}) 不在真实在库 5 卷 (4×PETG-CF + 1×Poly PETG 测试件) 清单 {allowed_pairs:?} 中, 严禁使用未入库耗材或 PLA",
                    idx + 1
                ));
            }
            if let Some(snap_obj) = fil_snaps.get(&(idx + 1)) {
                let snap_types: Vec<String> = as_list_exact(snap_obj.get("filament_type"))
                    .into_iter()
                    .map(|s| s.to_uppercase())
                    .collect();
                let snap_inh = snap_obj
                    .get("inherits")
                    .map(value_to_trimmed_string)
                    .unwrap_or_default();
                if snap_types.iter().any(|st| st.contains("PLA"))
                    || snap_inh.to_ascii_lowercase().contains("pla")
                {
                    failures.push(format!(
                        "Metadata/filament_settings_{}.config 含禁用 PLA 继承/类型 ({snap_types:?}, inherits={snap_inh:?})",
                        idx + 1
                    ));
                }
            }
        }
    }

    for slot in &filament_slots {
        if slot.has_missing_slot {
            failures.push(format!(
                "耗材槽 {} ({}): filament_max_volumetric_speed 存在 nil/空槽 ({:?})",
                slot.slot_index, slot.filament_type, slot.raw_values
            ));
        }
        if slot.is_unit_error {
            failures.push(format!(
                "耗材槽 {} ({}): 最大体积速度 {:?} mm³/s 超出物理安全上限 (通用上限 {}, 材料上限 {:?}), 疑似 mm/s 单位错填",
                slot.slot_index,
                slot.filament_type,
                slot.max_declared_mm3s,
                pol.max_declared_volumetric_speed_mm3s,
                slot.material_cap_mm3s
            ));
        }
        if let (Some(lim), Some(md)) = (pol.max_volumetric_flow_mm3s, slot.max_declared_mm3s)
            && md > lim + 1e-6
        {
            failures.push(format!(
                "耗材槽 {} ({}): 声明最大体积速度 {md} mm³/s > 策略上限 {lim} mm³/s",
                slot.slot_index, slot.filament_type
            ));
        }
    }

    // 6b. Enum whitelists
    for (idx, raw_ov) in ov_thresh.iter().enumerate() {
        if !raw_ov.is_empty() && !VALID_OVERHANG_FAN_THRESHOLDS.contains(&raw_ov.as_str()) {
            enum_violations.push(format!(
                "耗材槽 {}: overhang_fan_threshold={raw_ov:?} 非 Bambu Studio 合法枚举值 {VALID_OVERHANG_FAN_THRESHOLDS:?}, 打开 3MF 将弹窗报错并被静默替换",
                idx + 1
            ));
        }
    }
    if !VALID_WALL_GENERATORS.contains(&wall_generator.as_str()) {
        enum_violations.push(format!(
            "wall_generator={wall_generator:?} 非 Bambu Studio 合法枚举值 {VALID_WALL_GENERATORS:?}"
        ));
    }
    let wall_sequence = ps
        .get("wall_sequence")
        .map(value_to_trimmed_string)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "inner wall/outer wall".to_string());
    if !wall_sequence.is_empty() && !VALID_WALL_SEQUENCES.contains(&wall_sequence.as_str()) {
        enum_violations.push(format!(
            "wall_sequence={wall_sequence:?} 非 Bambu Studio 合法枚举值 {VALID_WALL_SEQUENCES:?}"
        ));
    }
    if !VALID_BRIM_TYPES.contains(&brim_type.as_str()) {
        enum_violations.push(format!(
            "brim_type={brim_type:?} 非 Bambu Studio 合法枚举值 {VALID_BRIM_TYPES:?}"
        ));
    }
    for (&oid_b, (oname, obrim)) in &object_brim_overrides_by_id {
        if !VALID_BRIM_TYPES.contains(&obrim.as_str()) {
            enum_violations.push(format!(
                "对象 object[{oid_b}] ({oname:?}): brim_type={obrim:?} 非 Bambu Studio 合法枚举值 {VALID_BRIM_TYPES:?}"
            ));
        }
    }
    for (oid_p, oname, pbrim) in &part_brim_overrides {
        if !VALID_BRIM_TYPES.contains(&pbrim.as_str()) {
            enum_violations.push(format!(
                "对象 object[{oid_p:?}] ({oname:?}) <part>: brim_type={pbrim:?} 非 Bambu Studio 合法枚举值 {VALID_BRIM_TYPES:?}"
            ));
        }
    }
    let scarf_types = as_list_exact(ps.get("filament_scarf_seam_type"));
    for (idx, stype) in scarf_types.iter().enumerate() {
        if !stype.is_empty() && !VALID_SCARF_SEAM_TYPES.contains(&stype.as_str()) {
            enum_violations.push(format!(
                "耗材槽 {}: filament_scarf_seam_type={stype:?} 非 Bambu Studio 合法枚举值 {VALID_SCARF_SEAM_TYPES:?}",
                idx + 1
            ));
        }
    }
    let top_one_wall = ps
        .get("top_one_wall_type")
        .map(value_to_trimmed_string)
        .unwrap_or_default();
    if !top_one_wall.is_empty() && !VALID_TOP_ONE_WALL_TYPES.contains(&top_one_wall.as_str()) {
        enum_violations.push(format!(
            "top_one_wall_type={top_one_wall:?} 非 Bambu Studio 合法枚举值 {VALID_TOP_ONE_WALL_TYPES:?}"
        ));
    }
    for pat_key in ["top_surface_pattern", "bottom_surface_pattern"] {
        let pat_val = ps
            .get(pat_key)
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        if !pat_val.is_empty() && !VALID_SURFACE_PATTERNS.contains(&pat_val.as_str()) {
            enum_violations.push(format!(
                "{pat_key}={pat_val:?} 非 Bambu Studio 合法枚举值 {VALID_SURFACE_PATTERNS:?}"
            ));
        }
    }
    for (oname, ek, ev) in &object_enum_overrides {
        let allowed = if ek == "top_one_wall_type" {
            VALID_TOP_ONE_WALL_TYPES
        } else {
            VALID_SURFACE_PATTERNS
        };
        if !allowed.contains(&ev.as_str()) {
            enum_violations.push(format!(
                "对象 {oname:?}: {ek}={ev:?} 非 Bambu Studio 合法枚举值 {allowed:?}"
            ));
        }
    }
    if ps.contains_key("reduce_infill_retraction_mode") {
        let ps_rmode = ps
            .get("reduce_infill_retraction_mode")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        if !VALID_REDUCE_INFILL_RETRACTION_MODES.contains(&ps_rmode.as_str()) {
            enum_violations.push(format!(
                "project_settings.reduce_infill_retraction_mode={ps_rmode:?} 非合法枚举 {VALID_REDUCE_INFILL_RETRACTION_MODES:?}"
            ));
        }
    }
    if let Some(p) = proc_snap
        && p.contains_key("reduce_infill_retraction_mode")
    {
        let snap_rmode = p
            .get("reduce_infill_retraction_mode")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        if !VALID_REDUCE_INFILL_RETRACTION_MODES.contains(&snap_rmode.as_str()) {
            enum_violations.push(format!(
                "process_settings_1.reduce_infill_retraction_mode={snap_rmode:?} 非合法枚举 {VALID_REDUCE_INFILL_RETRACTION_MODES:?}"
            ));
        }
    }
    for (oid_k, ometa) in &obj_id_to_meta {
        if let Some(orm) = ometa.get("reduce_infill_retraction_mode") {
            let s = orm.trim();
            if !VALID_REDUCE_INFILL_RETRACTION_MODES.contains(&s) {
                let nm = obj_id_to_name
                    .get(oid_k)
                    .map(String::as_str)
                    .unwrap_or(oid_k);
                enum_violations.push(format!(
                    "对象 {nm:?}: reduce_infill_retraction_mode={s:?} 非合法枚举 {VALID_REDUCE_INFILL_RETRACTION_MODES:?}"
                ));
            }
        }
    }
    for (&bidx_k, rlist) in &lcr_obj_ranges {
        for ropts in rlist {
            if let Some(rrm) = ropts.get("reduce_infill_retraction_mode") {
                let s = rrm.trim();
                if !VALID_REDUCE_INFILL_RETRACTION_MODES.contains(&s) {
                    enum_violations.push(format!(
                        "layer_config_ranges object[{bidx_k}]: reduce_infill_retraction_mode={s:?} 非合法枚举 {VALID_REDUCE_INFILL_RETRACTION_MODES:?}"
                    ));
                }
            }
        }
    }
    failures.extend(enum_violations.iter().cloned());

    // Dual-carrier helper closures
    let check_proc_dual_carrier = |prefix: &str,
                                   required_keys: &[&str],
                                   optional_keys: &[&str],
                                   target: &mut Vec<String>| {
        let Some(p) = proc_snap else {
            return;
        };
        for &dk in required_keys {
            if !ps.contains_key(dk) {
                continue;
            }
            if !p.contains_key(dk) {
                target.push(format!(
                        "{prefix} 双载体缺失 ({dk}): process_settings_1.config 缺少受控键 {dk:?} (project_settings={:?})",
                        ps.get(dk)
                    ));
            } else if !dual_vals_equal(ps.get(dk), p.get(dk)) {
                target.push(format!(
                    "{prefix} 双载体分裂 ({dk}): project_settings={:?} != process_settings_1={:?}",
                    ps.get(dk),
                    p.get(dk)
                ));
            }
        }
        for &dk in optional_keys {
            if ps.contains_key(dk) && p.contains_key(dk) && !dual_vals_equal(ps.get(dk), p.get(dk))
            {
                target.push(format!(
                    "{prefix} 双载体分裂 ({dk}): project_settings={:?} != process_settings_1={:?}",
                    ps.get(dk),
                    p.get(dk)
                ));
            }
        }
    };

    let check_filament_dual_carrier =
        |prefix: &str,
         slot_idx: usize,
         keys: &[&str],
         required_when_set: &[&str],
         target: &mut Vec<String>| {
            let Some(snap_f) = fil_snaps.get(&slot_idx) else {
                return;
            };
            let idx0_f = slot_idx - 1;
            for &fk in keys {
                let raw_ps = as_list_exact(ps.get(fk));
                let ps_seg: Vec<String> =
                    if raw_ps.len() >= n_fil && raw_ps.len().is_multiple_of(n_fil) {
                        let per = raw_ps.len() / n_fil;
                        raw_ps[idx0_f * per..(idx0_f + 1) * per].to_vec()
                    } else if idx0_f < raw_ps.len() {
                        vec![raw_ps[idx0_f].clone()]
                    } else {
                        Vec::new()
                    };
                if snap_f.contains_key(fk) {
                    let snap_seg = as_list_exact(snap_f.get(fk));
                    if !ps_seg.is_empty() && !dual_slices_equal(&ps_seg, &snap_seg) {
                        target.push(format!(
                        "{prefix} 耗材双载体分裂 (槽{slot_idx} {fk}): project_settings={ps_seg:?} != filament_settings_{slot_idx}={snap_seg:?}"
                    ));
                    }
                } else if required_when_set.contains(&fk)
                    && ps_seg.iter().any(|x| is_explicit_override(x))
                {
                    target.push(format!(
                    "{prefix} 耗材双载体缺失 (槽{slot_idx} {fk}): filament_settings_{slot_idx}.config 缺少受控键 {fk:?} (project_settings={ps_seg:?})"
                ));
                }
            }
        };

    // 6c. Elephant foot / precise outer wall / Scarf seam SC-01..09 / bed temp drop
    if pol.forbid_double_elephant_foot
        && let Some(efc) = parse_float_val(ps.get("elefant_foot_compensation"))
        && efc > 1e-6
    {
        seam_and_bed_violations.push(format!(
            "禁止双重象脚补偿: elefant_foot_compensation={efc} mm (> 0), 与 CAD 底缘倒角叠加易致第 2 层悬空抽弦"
        ));
    }
    if pol.forbid_precise_outer_wall && is_true_flag_val(ps.get("precise_outer_wall")) {
        seam_and_bed_violations.push(
            "precise_outer_wall=1 会削弱薄壁内凹圆环内外墙咬合并诱发抽弦, 策略要求关闭 ('0')"
                .to_string(),
        );
    }

    if pol.enforce_scarf_seam_quality {
        // Audit ALL defined filament slots (including unused AMS spare slots like Slot 5).
        let used_slot_indices: Vec<usize> = if !filament_slots.is_empty() {
            (0..filament_slots.len()).collect()
        } else if !scarf_types.is_empty() {
            (0..scarf_types.len()).collect()
        } else {
            Vec::new()
        };
        let spare_tag = |slot_idx: usize| -> &'static str {
            if filament_slots
                .get(slot_idx)
                .is_some_and(|sl| sl.used_by_plates.is_empty())
            {
                " [spare_slot]"
            } else {
                ""
            }
        };
        let is_cf_slot = |slot_idx: usize| -> bool {
            filament_slots.get(slot_idx).is_some_and(|sl| {
                let tag = format!("{} {}", sl.filament_type, sl.filament_name).to_uppercase();
                tag.contains("-CF") || tag.contains("-GF")
            })
        };
        let is_pla_slot = |slot_idx: usize| -> bool {
            filament_slots.get(slot_idx).is_some_and(|sl| {
                let tag = format!("{} {}", sl.filament_type, sl.filament_name).to_uppercase();
                tag.contains("PLA")
            })
        };
        let slot_mat_family = |slot_idx: usize| -> &'static str {
            if is_cf_slot(slot_idx) {
                return "CF";
            }
            let tag = format!(
                "{} {}",
                fil_types.get(slot_idx).map(String::as_str).unwrap_or(""),
                fil_names.get(slot_idx).map(String::as_str).unwrap_or("")
            )
            .to_uppercase();
            if tag.contains("TPU") {
                "TPU"
            } else if tag.contains("PLA") {
                "PLA"
            } else if tag.contains("ABS") || tag.contains("ASA") {
                "ABS"
            } else if tag.contains("PA") {
                "PA"
            } else {
                "PETG"
            }
        };

        for &bad_k in FORBIDDEN_ORCASLICER_KEYS {
            if ps.contains_key(bad_k) {
                seam_and_bed_violations.push(format!(
                    "project_settings.config 包含 Bambu Studio 不支持的 OrcaSlicer 专有键 {bad_k:?}"
                ));
            }
            if let Some(p) = proc_snap
                && p.contains_key(bad_k)
            {
                seam_and_bed_violations.push(format!(
                    "process_settings_1.config 包含 Bambu Studio 不支持的 OrcaSlicer 专有键 {bad_k:?}"
                ));
            }
        }

        let scarf_gaps = as_list_exact(ps.get("filament_scarf_gap"));
        let scarf_lens = as_list_exact(ps.get("filament_scarf_length"));
        let scarf_heights = as_list_exact(ps.get("filament_scarf_height"));
        let proc_start_h_raw = ps
            .get("seam_slope_start_height")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        let proc_gap_raw = ps
            .get("seam_slope_gap")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        let proc_slope_type = ps
            .get("seam_slope_type")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        let steps_v = ps
            .get("seam_slope_steps")
            .map(value_to_trimmed_string)
            .and_then(|s| parse_strict_float_str(&s));
        let raw_min_len = ps.get("seam_slope_min_length");
        let min_len_v = raw_min_len
            .map(value_to_trimmed_string)
            .and_then(|s| parse_strict_float_str(&s));
        let ovr_scarf_str = ps
            .get("override_filament_scarf_seam_setting")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        if ovr_scarf_str != "0" && ovr_scarf_str != "1" {
            seam_and_bed_violations.push(format!(
                "工艺层 override_filament_scarf_seam_setting={:?} 缺失或非合法开关 ('0'/'1') (SC-09e fail-closed)",
                ps.get("override_filament_scarf_seam_setting")
            ));
        }
        let global_ovr_scarf = ovr_scarf_str == "1";
        let has_thin_vlh_archive = lcr_heights.iter().any(|&h| h < 0.15 - 1e-6);
        let has_used_cf_slot = used_slot_indices.iter().any(|&idx| is_cf_slot(idx));
        let primary_slot_idx = used_slot_indices.first().copied().unwrap_or(0);
        let primary_mat_family = slot_mat_family(primary_slot_idx);

        let proc_gap_pct = parse_strict_pct_opt(Some(&proc_gap_raw));
        let proc_gap_max = if has_used_cf_slot {
            SCARF_MAX_GAP_PCT_CF
        } else {
            SCARF_MAX_GAP_PCT_GENERAL
        };
        match proc_gap_pct {
            None => seam_and_bed_violations.push(format!(
                "工艺层 seam_slope_gap={proc_gap_raw:?} 必须为合法百分比字符串 (如 '15%')"
            )),
            Some(v) if v < SCARF_MIN_GAP_PCT - 1e-6 || v > proc_gap_max + 1e-6 => {
                seam_and_bed_violations.push(format!(
                    "工艺层 seam_slope_gap={proc_gap_raw:?} 越出双边安全窗 [{SCARF_MIN_GAP_PCT}%, {proc_gap_max}%] (过低易鼓脊、过高易挖坑)"
                ));
            }
            _ => {}
        }

        let ph_v = parse_strict_pct_opt(Some(&proc_start_h_raw));
        let sh_lo_global = if has_used_cf_slot && has_thin_vlh_archive {
            SCARF_START_HEIGHT_MIN_CF_VLH_PCT
        } else {
            SCARF_START_HEIGHT_MIN_PCT
        };
        let g_lh_sc = parse_float_val(ps.get("layer_height")).unwrap_or(0.20);
        let noz_d_g_sc = as_list_exact(ps.get("nozzle_diameter"))
            .iter()
            .filter_map(|x| parse_float_str(x))
            .find(|&v| v > 0.0)
            .unwrap_or(0.40);
        let g_has_high_stick = used_slot_indices.iter().any(|&idx| {
            filament_slots.get(idx).is_some_and(|sl| {
                classify_material_metal_stickiness(&resolve_slot_bridge_material_key(
                    &sl.filament_type,
                    &sl.filament_name,
                )) == MetalStickiness::High
            })
        });
        let g_thin_high_stick = (0.04..=VLH_THIN_LAYER_MAX_H_NOZZLE_RATIO * noz_d_g_sc + 1e-6)
            .contains(&g_lh_sc)
            && g_has_high_stick;
        let mut sh_hi_global = SCARF_START_HEIGHT_MAX_PCT;
        if g_thin_high_stick && g_lh_sc > 0.0 {
            let h0_g = if has_used_cf_slot {
                VLH_SCARF_MIN_CLEARANCE_CF_UM
            } else {
                VLH_SCARF_MIN_CLEARANCE_NEAT_UM
            };
            sh_hi_global = VLH_SCARF_THIN_MAX_PCT.max((h0_g / (g_lh_sc * 10.0)).ceil().min(40.0));
        }
        match ph_v {
            None => seam_and_bed_violations.push(format!(
                "工艺层 seam_slope_start_height={proc_start_h_raw:?} 必须为合法百分比字符串 (如 '10%')"
            )),
            Some(v) if v < sh_lo_global - 1e-6 || v > sh_hi_global + 1e-6 => {
                seam_and_bed_violations.push(format!(
                    "工艺层 seam_slope_start_height={proc_start_h_raw:?} 越出合法起坡高度窗 [{sh_lo_global}%, {sh_hi_global}%]"
                ));
            }
            _ => {}
        }

        match min_len_v {
            None => seam_and_bed_violations.push(format!(
                "工艺层 seam_slope_min_length={raw_min_len:?} 缺失或非合法毫米数值 (SC-09c fail-closed, 要求 [{SCARF_MIN_LENGTH_MM}, {SCARF_MAX_LENGTH_MM}] mm)"
            )),
            Some(v) if v < SCARF_MIN_LENGTH_MM - 1e-6 || v > SCARF_MAX_LENGTH_MM + 1e-6 => {
                seam_and_bed_violations.push(format!(
                    "工艺层 seam_slope_min_length={raw_min_len:?} mm 越出斜接缝目标弧长窗 [{SCARF_MIN_LENGTH_MM}, {SCARF_MAX_LENGTH_MM}] mm (SC-09a 拦截: 低于 15 mm 将静默截短斜坡致 0.20 mm 层高坡角超限发毛)"
                ));
            }
            _ => {}
        }

        for &idx in &used_slot_indices {
            let is_cf = is_cf_slot(idx);
            let same_family_as_primary =
                idx == primary_slot_idx || slot_mat_family(idx) == primary_mat_family;
            let stype = scarf_types.get(idx).map(String::as_str).unwrap_or("");
            if stype.is_empty() || stype == "none" {
                seam_and_bed_violations.push(format!(
                    "耗材槽 {}: 未开启隐形斜接缝 (filament_scarf_seam_type={stype:?}), 将退化为显眼垂直竖疤接缝, 策略要求启用 'all' (或 'external')",
                    idx + 1
                ));
                continue;
            }
            let raw_gap = scarf_gaps.get(idx).map(String::as_str);
            let gap_v = parse_strict_pct_opt(raw_gap);
            let slot_gap_max = if is_cf {
                SCARF_MAX_GAP_PCT_CF
            } else {
                SCARF_MAX_GAP_PCT_GENERAL
            };
            match gap_v {
                None => seam_and_bed_violations.push(format!(
                    "耗材槽 {}: 斜接缝间隙 filament_scarf_gap={raw_gap:?} 非合法百分比格式 (fail-closed, 需带 '%')",
                    idx + 1
                )),
                Some(v) if v < SCARF_MIN_GAP_PCT - 1e-6 => seam_and_bed_violations.push(format!(
                    "耗材槽 {}: 斜接缝间隙 filament_scarf_gap={raw_gap:?} < {SCARF_MIN_GAP_PCT}%, 易在圆柱外壁形成叠挤鼓包接缝",
                    idx + 1
                )),
                Some(v) if v > slot_gap_max + 1e-6 => seam_and_bed_violations.push(format!(
                    "耗材槽 {}: 斜接缝间隙 filament_scarf_gap={raw_gap:?} > {slot_gap_max}% 上限 (准流量下无过挤余料回填, 易挖出明显断口凹坑)",
                    idx + 1
                )),
                Some(v) => {
                    if pol.enforce_cf_scarf_precision && v > 12.0 + 1e-6 {
                        let is_high_sticky_non_tpu = filament_slots.get(idx).is_some_and(|sl| {
                            let ft = sl.filament_type.to_ascii_uppercase();
                            !ft.contains("TPU")
                                && classify_material_metal_stickiness(
                                    &resolve_slot_bridge_material_key(
                                        &sl.filament_type,
                                        &sl.filament_name,
                                    ),
                                ) == MetalStickiness::High
                        });
                        if is_cf_slot(idx) || is_high_sticky_non_tpu {
                            let f_arr = as_list_exact(ps.get("filament_flow_ratio"));
                            let stride = if f_arr.len() >= n_fil
                                && n_fil > 0
                                && f_arr.len().is_multiple_of(n_fil)
                            {
                                f_arr.len() / n_fil
                            } else {
                                1
                            };
                            let slot_fcal = f_arr
                                .get(idx * stride..((idx + 1) * stride).min(f_arr.len()))
                                .and_then(|sl| {
                                    sl.iter()
                                        .filter_map(|s| parse_float_str(s))
                                        .filter(|&x| x > 0.0)
                                        .reduce(f64::min)
                                })
                                .unwrap_or(0.95);
                            if slot_fcal <= 0.985 + 1e-6 {
                                let mat_lbl = if is_cf_slot(idx) {
                                    "碳纤耗材槽"
                                } else {
                                    "高粘纯料槽"
                                };
                                seam_and_bed_violations.push(format!(
                                    "SC-11: {mat_lbl} {} 低流量 (flow={slot_fcal:.4}) 下斜接缝间隙 filament_scarf_gap={raw_gap:?} > 12% (低离模膨胀+瘦流量下过宽间隙将在斜接端头挖出水平微缝, 建议 8%~10%)",
                                    idx + 1
                                ));
                            }
                        }
                    }
                    if let Some(pg) = proc_gap_pct
                        && (global_ovr_scarf || same_family_as_primary)
                        && (v - pg).abs() > 1e-6
                    {
                        seam_and_bed_violations.push(format!(
                            "耗材槽 {}: 进程↔耗材斜接缝间隙分裂 (filament_scarf_gap={raw_gap:?} != seam_slope_gap={proc_gap_raw:?}, SC-09b 拦截)",
                            idx + 1
                        ));
                    }
                }
            }

            let raw_len = scarf_lens.get(idx).map(String::as_str);
            let len_v = raw_len.and_then(parse_strict_float_str);
            if len_v
                .is_none_or(|v| v < SCARF_MIN_LENGTH_MM - 1e-6 || v > SCARF_MAX_LENGTH_MM + 1e-6)
            {
                seam_and_bed_violations.push(format!(
                    "耗材槽 {}: 斜接缝长度 filament_scarf_length={raw_len:?} 越出合法窗 [{SCARF_MIN_LENGTH_MM}, {SCARF_MAX_LENGTH_MM}] mm, 斜坡过短难以隐形且易诱发碎步烤亮",
                    idx + 1
                ));
            } else if let Some(lv) = len_v {
                if let Some(mlv) = min_len_v
                    && (global_ovr_scarf || idx == primary_slot_idx)
                    && (lv - mlv).abs() > 1e-6
                {
                    seam_and_bed_violations.push(format!(
                        "耗材槽 {}: 进程↔耗材斜接缝长度分裂 (filament_scarf_length={raw_len:?} mm != seam_slope_min_length={raw_min_len:?} mm, SC-09a 拦截)",
                        idx + 1
                    ));
                }
                let eff_step_len_base = match min_len_v {
                    Some(mlv) if mlv > 0.0 => lv.min(mlv),
                    _ => lv,
                };
                if let Some(st) = steps_v
                    && st > 0.0
                {
                    let step_len_mm = eff_step_len_base / st;
                    if step_len_mm < pol.min_scarf_step_length_mm - 1e-6 {
                        seam_and_bed_violations.push(format!(
                            "耗材槽 {}: 斜接缝真实生效单步长 min({lv},{})/{st}={step_len_mm:.3} mm < {} mm (SC-09d 拦截: 短于加减速包络与 0.4 mm 喷嘴平底宽, 易导致哑光表面碎步烤亮)",
                            idx + 1,
                            min_len_v.unwrap_or(lv),
                            pol.min_scarf_step_length_mm
                        ));
                    }
                }
            }

            let raw_fh = scarf_heights.get(idx).map(String::as_str);
            let fh_v = parse_strict_pct_opt(raw_fh);
            match fh_v {
                None => seam_and_bed_violations.push(format!(
                    "耗材槽 {}: 斜接缝起坡高度 filament_scarf_height={raw_fh:?} 非合法百分比格式",
                    idx + 1
                )),
                Some(v) => {
                    if v < SCARF_START_HEIGHT_MIN_PCT - 1e-6 || v > sh_hi_global + 1e-6 {
                        seam_and_bed_violations.push(format!(
                            "耗材槽 {}: 斜接缝起坡高度 filament_scarf_height={raw_fh:?} 越出 [{SCARF_START_HEIGHT_MIN_PCT}%, {sh_hi_global}%]",
                            idx + 1
                        ));
                    }
                    if is_cf && has_thin_vlh_archive && v < SCARF_START_HEIGHT_MIN_CF_VLH_PCT - 1e-6
                    {
                        seam_and_bed_violations.push(format!(
                            "耗材槽 {} (CF+薄层 VLH): filament_scarf_height={raw_fh:?} < {SCARF_START_HEIGHT_MIN_CF_VLH_PCT}% (0.12 mm 层高下起坡清隙低于短切碳纤单丝径 7-10 μm 易拖毛)",
                            idx + 1
                        ));
                    }
                    if let Some(pv) = ph_v
                        && (global_ovr_scarf || same_family_as_primary)
                        && (v - pv).abs() > 1e-6
                    {
                        seam_and_bed_violations.push(format!(
                            "耗材槽 {}: 斜接缝起坡高度不自洽 (filament_scarf_height={raw_fh:?} != seam_slope_start_height={proc_start_h_raw:?})",
                            idx + 1
                        ));
                    }
                }
            }
        }

        // SC-04..SC-08
        let cond_on = is_true_flag_val(ps.get("seam_slope_conditional"));
        let angle_thresh_v = parse_float_val(ps.get("scarf_angle_threshold"));
        if cond_on {
            match angle_thresh_v {
                None => seam_and_bed_violations.push(
                    "seam_slope_conditional=1 但未显式写入 scarf_angle_threshold (Bambu 默认 155° 将静默跳过所有 45° 倒角 135° 轮廓!), 策略要求显式置 [90, 125] (推荐 120)"
                        .to_string(),
                ),
                Some(v)
                    if v < SCARF_ANGLE_THRESHOLD_MIN_DEG - 1e-6
                        || v > pol.scarf_angle_threshold_max_deg + 1e-6 =>
                {
                    seam_and_bed_violations.push(format!(
                        "seam_slope_conditional=1 时 scarf_angle_threshold={:?}° 越出安全窗 [{SCARF_ANGLE_THRESHOLD_MIN_DEG}°, {}°] (高于 125° 会漏掉 45° 倒角 135° 棱面)",
                        ps.get("scarf_angle_threshold"),
                        pol.scarf_angle_threshold_max_deg
                    ));
                }
                _ => {}
            }
        }
        if !is_true_flag_val(ps.get("has_scarf_joint_seam")) {
            seam_and_bed_violations
                .push("has_scarf_joint_seam 未置 '1', 与耗材斜接缝配置不自洽".to_string());
        }
        if proc_slope_type.is_empty() || proc_slope_type == "none" {
            seam_and_bed_violations.push(format!(
                "工艺层 seam_slope_type={proc_slope_type:?} 为关闭态, 与耗材斜接缝配置不自洽 (应置 'all')"
            ));
        }
        if steps_v.is_none_or(|v| v < SCARF_MIN_STEPS - 1e-6) {
            seam_and_bed_violations.push(format!(
                "斜接缝步数 seam_slope_steps={:?} < {SCARF_MIN_STEPS}, 阶梯感明显",
                ps.get("seam_slope_steps")
            ));
        }
        if !is_true_flag_val(ps.get("apply_scarf_seam_on_circles")) {
            seam_and_bed_violations.push(
                "未开启 apply_scarf_seam_on_circles=1, 圆形/圆柱外表面将跳过斜接缝".to_string(),
            );
        }
        if !is_true_flag_val(ps.get("seam_placement_away_from_overhangs")) {
            seam_and_bed_violations.push(
                "未开启 seam_placement_away_from_overhangs=1, 接缝落入悬垂面易下垂起瘤".to_string(),
            );
        }
        if !is_true_flag_val(ps.get("role_base_wipe_speed")) {
            seam_and_bed_violations
                .push("未开启 role_base_wipe_speed=1, 接缝擦料速度突跳易拉伤外墙光泽".to_string());
        }

        let wl_global = parse_float_val(ps.get("wall_loops"));
        let g_is_high_stick_all = used_slot_indices.iter().any(|&idx| {
            filament_slots.get(idx).is_some_and(|sl| {
                classify_material_metal_stickiness(&resolve_slot_bridge_material_key(
                    &sl.filament_type,
                    &sl.filament_name,
                )) == MetalStickiness::High
            })
        });
        if g_is_high_stick_all && is_true_flag_val(ps.get("seam_slope_inner_walls")) {
            seam_and_bed_violations.push(
                "SCARF-STICKY-IW-01: 高粘附材料 (PETG/PETG-CF/PETG-GF/TPU) 全局严禁开启 seam_slope_inner_walls='1' (全层高内墙斜接缝碳纤微米刨削将诱发严重热端积料)".to_string(),
            );
        }
        if pol.enforce_seam_inner_walls_for_thick_wall
            && !g_has_high_stick
            && let Some(wl) = wl_global
            && wl >= 3.0 - 1e-6
            && !g_thin_high_stick
            && !is_true_flag_val(ps.get("seam_slope_inner_walls"))
        {
            seam_and_bed_violations.push(format!(
                "wall_loops={} >= 3 且开启斜接缝, 必须设置 seam_slope_inner_walls='1' (当前 {:?}), 否则内墙直缝叠挤顶出外墙可见微脊 (SC-05 拦截)",
                wl.round() as i64,
                ps.get("seam_slope_inner_walls")
            ));
        }

        // SC-08 wipe chain
        let rbw_vals = as_list_exact(ps.get("retract_before_wipe"));
        if rbw_vals.is_empty() {
            seam_and_bed_violations.push("缺少工艺层 retract_before_wipe 配置".to_string());
        } else {
            for rv in &rbw_vals {
                let p = parse_strict_pct_opt(Some(rv));
                if p.is_none_or(|v| {
                    v < SCARF_RETRACT_BEFORE_WIPE_MIN_PCT - 1e-6
                        || v > SCARF_RETRACT_BEFORE_WIPE_MAX_PCT + 1e-6
                }) {
                    seam_and_bed_violations.push(format!(
                        "擦料前回抽 retract_before_wipe={rbw_vals:?} 越出安全窗 [{SCARF_RETRACT_BEFORE_WIPE_MIN_PCT}%, {SCARF_RETRACT_BEFORE_WIPE_MAX_PCT}%]"
                    ));
                    break;
                }
            }
        }
        let f_wipe_arr = as_list_exact(ps.get("filament_wipe"));
        let f_wd_arr = as_list_exact(ps.get("filament_wipe_distance"));
        let f_rbw_arr = as_list_exact(ps.get("filament_retract_before_wipe"));
        let act_var_sc = resolve_active_nozzle_variant_idx(ps);
        let slot_variant_slice = |arr: &[String], idx: usize| -> Vec<String> {
            if arr.is_empty() || n_fil == 0 {
                return Vec::new();
            }
            let per = if arr.len() >= n_fil && arr.len().is_multiple_of(n_fil) {
                arr.len() / n_fil
            } else {
                1
            };
            let start = idx * per;
            if start >= arr.len() {
                return Vec::new();
            }
            let end = (start + per).min(arr.len());
            let seg = &arr[start..end];
            if per > 1
                && let Some(vi) = act_var_sc
                && vi < seg.len()
            {
                return vec![seg[vi].clone()];
            }
            seg.to_vec()
        };
        let cf_inherits_proc_wipe = used_slot_indices.iter().any(|&idx| {
            is_cf_slot(idx)
                && !slot_variant_slice(&f_wd_arr, idx)
                    .iter()
                    .any(|v| is_explicit_override(v))
        });
        let proc_wd_max = if cf_inherits_proc_wipe {
            SCARF_WIPE_DISTANCE_MAX_MM_CF
        } else {
            SCARF_WIPE_DISTANCE_MAX_MM_GENERAL
        };
        let wd_vals = as_list_exact(ps.get("wipe_distance"));
        if wd_vals.is_empty() {
            seam_and_bed_violations.push("缺少工艺层 wipe_distance 配置".to_string());
        } else {
            for wv in &wd_vals {
                match parse_float_str(wv) {
                    None => {
                        seam_and_bed_violations.push(format!(
                            "接缝擦料距离 wipe_distance={wd_vals:?} 存在 < {SCARF_WIPE_DISTANCE_MIN_MM} mm 槽位, 难以剪断熔尾抹平余压"
                        ));
                        break;
                    }
                    Some(v) if v < SCARF_WIPE_DISTANCE_MIN_MM - 1e-6 => {
                        seam_and_bed_violations.push(format!(
                            "接缝擦料距离 wipe_distance={wd_vals:?} 存在 < {SCARF_WIPE_DISTANCE_MIN_MM} mm 槽位, 难以剪断熔尾抹平余压"
                        ));
                        break;
                    }
                    Some(v) if v > proc_wd_max + 1e-6 => {
                        seam_and_bed_violations.push(format!(
                            "接缝擦料距离 wipe_distance={wd_vals:?} 存在 > {proc_wd_max} mm 槽位 (长距高温平底干拖易在哑光面留熨亮痕并刮起粘料)"
                        ));
                        break;
                    }
                    _ => {}
                }
            }
        }

        for &idx in &used_slot_indices {
            let is_cf = is_cf_slot(idx);
            let is_pla = is_pla_slot(idx);
            let slot_wd_min = if is_pla {
                0.8
            } else {
                SCARF_WIPE_DISTANCE_MIN_MM
            };
            let slot_wd_max = if is_cf || is_pla {
                SCARF_WIPE_DISTANCE_MAX_MM_CF
            } else {
                SCARF_WIPE_DISTANCE_MAX_MM_GENERAL
            };
            let snap_f = fil_snaps.get(&(idx + 1));

            let mut fw_cands: Vec<(String, String)> = Vec::new();
            for v in slot_variant_slice(&f_wipe_arr, idx) {
                if is_explicit_override(&v) {
                    fw_cands.push(("project_settings.filament_wipe".to_string(), v));
                }
            }
            if let Some(sf) = snap_f
                && sf.contains_key("filament_wipe")
            {
                for sv in as_list_exact(sf.get("filament_wipe")) {
                    if is_explicit_override(&sv) {
                        fw_cands.push((format!("filament_settings_{}.filament_wipe", idx + 1), sv));
                    }
                }
            }
            for (src_lbl, fw_v) in fw_cands {
                let low = fw_v.trim().to_ascii_lowercase();
                if low == "0" || low == "false" {
                    seam_and_bed_violations.push(format!(
                        "耗材槽 {}{}: {src_lbl}={fw_v:?} 偷关擦料功能 (SC-08 拦截)",
                        idx + 1,
                        spare_tag(idx)
                    ));
                }
            }

            let mut wd_cands: Vec<(String, String)> = Vec::new();
            for v in slot_variant_slice(&f_wd_arr, idx) {
                if is_explicit_override(&v) {
                    wd_cands.push(("project_settings.filament_wipe_distance".to_string(), v));
                }
            }
            if let Some(sf) = snap_f
                && sf.contains_key("filament_wipe_distance")
            {
                for sv in as_list_exact(sf.get("filament_wipe_distance")) {
                    if is_explicit_override(&sv) {
                        wd_cands.push((
                            format!("filament_settings_{}.filament_wipe_distance", idx + 1),
                            sv,
                        ));
                    }
                }
            }
            for (src_lbl, wd_v) in wd_cands {
                let wdf = parse_float_str(&wd_v);
                if wdf.is_none_or(|v| v < slot_wd_min - 1e-6 || v > slot_wd_max + 1e-6) {
                    seam_and_bed_violations.push(format!(
                        "耗材槽 {}{}: {src_lbl}={wd_v:?} 越出双边安全窗 [{slot_wd_min}, {slot_wd_max}] mm (SC-08 拦截)",
                        idx + 1,
                        spare_tag(idx)
                    ));
                }
            }

            let mut rbw_cands: Vec<(String, String)> = Vec::new();
            for v in slot_variant_slice(&f_rbw_arr, idx) {
                if is_explicit_override(&v) {
                    rbw_cands.push((
                        "project_settings.filament_retract_before_wipe".to_string(),
                        v,
                    ));
                }
            }
            if let Some(sf) = snap_f
                && sf.contains_key("filament_retract_before_wipe")
            {
                for sv in as_list_exact(sf.get("filament_retract_before_wipe")) {
                    if is_explicit_override(&sv) {
                        rbw_cands.push((
                            format!("filament_settings_{}.filament_retract_before_wipe", idx + 1),
                            sv,
                        ));
                    }
                }
            }
            for (src_lbl, rbw_v) in rbw_cands {
                let rbwf = parse_strict_pct_opt(Some(&rbw_v));
                if rbwf.is_none_or(|v| {
                    v < SCARF_RETRACT_BEFORE_WIPE_MIN_PCT - 1e-6
                        || v > SCARF_RETRACT_BEFORE_WIPE_MAX_PCT + 1e-6
                }) {
                    seam_and_bed_violations.push(format!(
                        "耗材槽 {}{}: {src_lbl}={rbw_v:?} 越出安全窗 [{SCARF_RETRACT_BEFORE_WIPE_MIN_PCT}%, {SCARF_RETRACT_BEFORE_WIPE_MAX_PCT}%] (SC-08 拦截)",
                        idx + 1,
                        spare_tag(idx)
                    ));
                }
            }
        }

        // SC-09 dual carrier
        let mut sc_req_keys = vec![
            "has_scarf_joint_seam",
            "seam_slope_type",
            "seam_slope_conditional",
            "seam_slope_inner_walls",
            "seam_slope_entire_loop",
            "seam_slope_gap",
            "seam_slope_start_height",
            "seam_slope_steps",
            "seam_slope_min_length",
            "override_filament_scarf_seam_setting",
            "apply_scarf_seam_on_circles",
            "role_base_wipe_speed",
        ];
        let mut sc_opt_keys = vec!["wipe_distance", "retract_before_wipe"];
        if cond_on {
            sc_req_keys.push("scarf_angle_threshold");
        } else {
            sc_opt_keys.push("scarf_angle_threshold");
        }
        check_proc_dual_carrier(
            "SC-09",
            &sc_req_keys,
            &sc_opt_keys,
            &mut seam_and_bed_violations,
        );
        for &idx in &used_slot_indices {
            check_filament_dual_carrier(
                "SC-09",
                idx + 1,
                &[
                    "filament_scarf_seam_type",
                    "filament_scarf_gap",
                    "filament_scarf_length",
                    "filament_scarf_height",
                    "filament_wipe",
                    "filament_wipe_distance",
                    "filament_retract_before_wipe",
                ],
                &[
                    "filament_scarf_seam_type",
                    "filament_scarf_gap",
                    "filament_scarf_length",
                    "filament_scarf_height",
                ],
                &mut seam_and_bed_violations,
            );
        }

        let sc_full_ovr_keys = [
            "seam_slope_min_length",
            "seam_slope_gap",
            "seam_slope_start_height",
            "seam_slope_steps",
        ];
        let check_scarf_override_bounds =
            |label: &str,
             mapping: &BTreeMap<String, String>,
             obj_is_cf: bool,
             effective_mapping: Option<&BTreeMap<String, String>>,
             forbid_override_toggle: bool,
             allow_thin_vlh_start_height: bool,
             thin_vlh_max_start_height_pct: f64,
             out: &mut Vec<String>| {
                let gap_hi = if obj_is_cf {
                    SCARF_MAX_GAP_PCT_CF
                } else {
                    SCARF_MAX_GAP_PCT_GENERAL
                };
                let eff_m = effective_mapping.unwrap_or(mapping);
                if let Some(ov_raw) = mapping.get("override_filament_scarf_seam_setting") {
                    let ov_val = ov_raw.trim();
                    if forbid_override_toggle {
                        out.push(format!(
                            "{label} 严禁偷写 override_filament_scarf_seam_setting={ov_val:?} (SC-09e/j 拦截)"
                        ));
                    } else if ov_val != "0" && ov_val != "1" {
                        out.push(format!(
                            "{label} 非法 override_filament_scarf_seam_setting={ov_val:?} (SC-09e 拦截)"
                        ));
                    } else if ov_val == "1" {
                        let missing_k: Vec<&str> = sc_full_ovr_keys
                            .iter()
                            .copied()
                            .filter(|k| eff_m.get(*k).map(|s| s.trim().is_empty()).unwrap_or(true))
                            .collect();
                        if !missing_k.is_empty() {
                            out.push(format!(
                                "{label} 启用 override_filament_scarf_seam_setting='1' 但缺失必带四键 {missing_k:?} (SC-09e/h 拦截: 落空将退回默认 10 mm 静默截短斜坡)"
                            ));
                        }
                    }
                }
                if let Some(og_s) = mapping.get("seam_slope_gap") {
                    let og_v = parse_strict_pct_opt(Some(og_s));
                    if og_v.is_none_or(|v| v < SCARF_MIN_GAP_PCT - 1e-6 || v > gap_hi + 1e-6) {
                        out.push(format!(
                            "{label} 偷改 seam_slope_gap={og_s:?} 越出安全窗 [{SCARF_MIN_GAP_PCT}%, {gap_hi}%] (SC-01/09 拦截)"
                        ));
                    } else if obj_is_cf
                        && pol.enforce_cf_scarf_precision
                        && og_v.is_some_and(|v| v > 12.0 + 1e-6)
                    {
                        out.push(format!(
                            "{label} 碳纤对象级/区间级 seam_slope_gap={og_s:?} > 12% (SC-11 拦截: 低离模膨胀下过宽间隙将在斜接端头挖出微缝)"
                        ));
                    }
                }
                if let Some(oh_s) = mapping.get("seam_slope_start_height") {
                    let oh_v = parse_strict_pct_opt(Some(oh_s));
                    let sh_lo = if obj_is_cf && has_thin_vlh_archive {
                        SCARF_START_HEIGHT_MIN_CF_VLH_PCT
                    } else {
                        SCARF_START_HEIGHT_MIN_PCT
                    };
                    let sh_hi = if allow_thin_vlh_start_height {
                        thin_vlh_max_start_height_pct
                    } else {
                        SCARF_START_HEIGHT_MAX_PCT
                    };
                    if oh_v.is_none_or(|v| v < sh_lo - 1e-6 || v > sh_hi + 1e-6) {
                        out.push(format!(
                            "{label} 偷改 seam_slope_start_height={oh_s:?} 越出 [{sh_lo}%, {sh_hi}%] (SC-09h 拦截)"
                        ));
                    }
                }
                let mut ost = None;
                if let Some(st_s) = mapping.get("seam_slope_steps") {
                    ost = parse_strict_float_str(st_s);
                    let min_st_allowed = if allow_thin_vlh_start_height {
                        8.0
                    } else {
                        SCARF_MIN_STEPS
                    };
                    if ost.is_none_or(|v| v < min_st_allowed - 1e-6) {
                        out.push(format!(
                            "{label} 偷降 seam_slope_steps={st_s:?} < {min_st_allowed} (SC-03/09 拦截)"
                        ));
                    }
                }
                let mut oml = None;
                if let Some(ml_s) = mapping.get("seam_slope_min_length") {
                    oml = parse_strict_float_str(ml_s);
                    if oml.is_none_or(|v| {
                        v < SCARF_MIN_LENGTH_MM - 1e-6 || v > SCARF_MAX_LENGTH_MM + 1e-6
                    }) {
                        out.push(format!(
                            "{label} 偷改 seam_slope_min_length='{ml_s}' 越出 [{SCARF_MIN_LENGTH_MM}, {SCARF_MAX_LENGTH_MM}] mm (SC-09h 拦截)"
                        ));
                    }
                }
                if mapping.contains_key("seam_slope_steps")
                    || mapping.contains_key("seam_slope_min_length")
                    || mapping.contains_key("seam_slope_start_height")
                {
                    let eff_l = oml
                        .or_else(|| {
                            eff_m
                                .get("seam_slope_min_length")
                                .and_then(|s| parse_strict_float_str(s))
                        })
                        .or(min_len_v);
                    let eff_st = ost
                        .or_else(|| {
                            eff_m
                                .get("seam_slope_steps")
                                .and_then(|s| parse_strict_float_str(s))
                        })
                        .or(steps_v);
                    if let (Some(l), Some(st)) = (eff_l, eff_st)
                        && st > 0.0
                    {
                        let ov_step_len = l / st;
                        if ov_step_len < pol.min_scarf_step_length_mm - 1e-6 {
                            out.push(format!(
                                "{label} 覆写导致斜接缝单步长 {l}/{st}={ov_step_len:.3} mm < {} mm (SC-09h/SC-12 拦截)",
                                pol.min_scarf_step_length_mm
                            ));
                        }
                        if obj_is_cf && pol.enforce_cf_scarf_precision {
                            let eff_lh_sc = eff_m
                                .get("layer_height")
                                .and_then(|s| parse_strict_float_str(s))
                                .unwrap_or(g_lh_sc);
                            let eff_pct_sc = eff_m
                                .get("seam_slope_start_height")
                                .and_then(|s| parse_strict_pct_opt(Some(s)))
                                .or(ph_v)
                                .unwrap_or(15.0);
                            let dz_step_um =
                                eff_lh_sc * (1.0 - eff_pct_sc / 100.0).max(0.1) * 1000.0 / st;
                            // Check conservative 0.16 mm transition layer height when global object has VLH
                            let eff_h_min_chk = if eff_lh_sc >= 0.18 && has_thin_vlh_archive {
                                eff_lh_sc.min(0.16)
                            } else {
                                eff_lh_sc
                            };
                            let dz_step_chk_um =
                                eff_h_min_chk * (1.0 - eff_pct_sc / 100.0).max(0.1) * 1000.0 / st;
                            if dz_step_um.min(dz_step_chk_um) < CF_SCARF_MIN_STEP_DZ_UM - 0.1 {
                                out.push(format!(
                                    "SC-12: {label} 碳纤斜接缝单步抬升 Δz={:.2} μm (H={eff_h_min_chk:.2}, steps={st:.0}, start={eff_pct_sc:.0}%) < {CF_SCARF_MIN_STEP_DZ_UM} μm (请将 seam_slope_steps 降至 <= 15)",
                                    dz_step_um.min(dz_step_chk_um)
                                ));
                            }
                        }
                    }
                }
            };

        let mut entire_loop_obj_ids: BTreeSet<i64> = BTreeSet::new();
        let mut obj_bridge_lcr_ranges: BTreeMap<i64, Vec<(f64, f64)>> = BTreeMap::new();
        if let Some(ref err) = ctx.lcr_parse_error {
            seam_and_bed_violations.push(format!(
                "layer_config_ranges.xml 解析失败 (SC fail-closed): {err}"
            ));
        } else {
            for (&bidx, ranges) in &ctx.layer_config_ranges {
                let mapped_oid = build_idx_to_oid_str.get(&bidx);
                let lcr_obj_exts: BTreeSet<usize> = match mapped_oid {
                    Some(moid) => obj_to_extruders
                        .get(moid)
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .unwrap_or_else(|| [1usize].into_iter().collect()),
                    None => {
                        let s: BTreeSet<usize> = used_slot_indices.iter().map(|i| i + 1).collect();
                        if s.is_empty() {
                            [1usize].into_iter().collect()
                        } else {
                            s
                        }
                    }
                };
                let lcr_ometa = mapped_oid.and_then(|m| obj_id_to_meta.get(m));
                for rng in ranges {
                    let rng_exts: BTreeSet<usize> = rng
                        .options
                        .get("extruder")
                        .and_then(|s| parse_float_str(s))
                        .map(|v| v.round() as i64)
                        .filter(|&v| v >= 1)
                        .map(|v| [v as usize].into_iter().collect())
                        .unwrap_or_else(|| lcr_obj_exts.clone());
                    let rng_is_cf = rng_exts.iter().any(|&ex| is_cf_slot(ex - 1));
                    let rng_is_elastomer = rng_exts.iter().any(|&ex| {
                        filament_slots.get(ex - 1).is_some_and(|sl| {
                            let u = sl.filament_type.to_ascii_uppercase();
                            u.contains("TPU") || u.contains("TPE")
                        })
                    });
                    let rng_is_high_stick = rng_exts.iter().any(|&ex| {
                        filament_slots.get(ex - 1).is_some_and(|sl| {
                            classify_material_metal_stickiness(&resolve_slot_bridge_material_key(
                                &sl.filament_type,
                                &sl.filament_name,
                            )) == MetalStickiness::High
                        })
                    });
                    let rng_lh = rng
                        .options
                        .get("layer_height")
                        .and_then(|s| parse_float_str(s));
                    let is_thin_high_stick_lcr = rng_lh.is_some_and(|h| {
                        h >= 0.06 && h <= VLH_THIN_LAYER_MAX_H_NOZZLE_RATIO * noz_d_g_sc + 1e-6
                    }) && rng_is_high_stick;
                    let mut thin_sh_max = VLH_SCARF_THIN_MAX_PCT;
                    if is_thin_high_stick_lcr
                        && let Some(h) = rng_lh
                        && h > 0.0
                    {
                        let h0_need = if rng_is_cf || !rng_is_elastomer {
                            VLH_SCARF_MIN_CLEARANCE_CF_UM
                        } else {
                            VLH_SCARF_MIN_CLEARANCE_NEAT_UM
                        };
                        thin_sh_max =
                            VLH_SCARF_THIN_MAX_PCT.max((h0_need / (h * 10.0)).ceil().min(40.0));
                    }
                    let rng_wl_eff = rng
                        .options
                        .get("wall_loops")
                        .and_then(|s| parse_float_str(s))
                        .or_else(|| {
                            lcr_ometa
                                .and_then(|m| m.get("wall_loops"))
                                .and_then(|s| parse_float_str(s))
                        })
                        .or(wl_global);

                    for &bad_k in FORBIDDEN_ORCASLICER_KEYS {
                        if rng.options.contains_key(bad_k) {
                            seam_and_bed_violations.push(format!(
                                "layer_config_ranges.xml object[{bidx}] 包含不支持的 OrcaSlicer 专有键 {bad_k:?}"
                            ));
                        }
                    }
                    if let Some(el_v) = rng.options.get("seam_slope_entire_loop") {
                        seam_and_bed_violations.push(format!(
                            "layer_config_ranges.xml object[{bidx}] 严禁写入 seam_slope_entire_loop={el_v:?}: Bambu Studio 02.09.02.65 实测静默忽略高度范围级整圈斜接 (SC-06 拦截)"
                        ));
                    }
                    if let Some(ra_s) = rng.options.get("scarf_angle_threshold") {
                        let ra_v = parse_float_str(ra_s);
                        if ra_v.is_none_or(|v| {
                            v > pol.scarf_angle_threshold_max_deg + 1e-6
                                || v < SCARF_ANGLE_THRESHOLD_MIN_DEG - 1e-6
                        }) {
                            seam_and_bed_violations.push(format!(
                                "layer_config_ranges.xml object[{bidx}] 拔高/越界 scarf_angle_threshold={ra_s:?}"
                            ));
                        }
                    }
                    if let Some(iw_s) = rng.options.get("seam_slope_inner_walls") {
                        if rng_is_high_stick && is_true_flag_str(iw_s) {
                            seam_and_bed_violations.push(format!(
                                "SCARF-STICKY-IW-01: layer_config_ranges.xml object[{bidx}] 高粘附区间严禁开启 seam_slope_inner_walls='1'"
                            ));
                        } else if rng_wl_eff.is_some_and(|w| w >= 3.0 - 1e-6)
                            && !rng_is_high_stick
                            && !is_thin_high_stick_lcr
                            && !is_true_flag_str(iw_s)
                        {
                            seam_and_bed_violations.push(format!(
                                "layer_config_ranges.xml object[{bidx}] 偷关 seam_slope_inner_walls='0' (SC-05 拦截)"
                            ));
                        }
                    }
                    if rng.options.get("seam_slope_type").map(String::as_str) == Some("none")
                        || rng.options.get("has_scarf_joint_seam").map(String::as_str) == Some("0")
                    {
                        seam_and_bed_violations.push(format!(
                            "layer_config_ranges.xml object[{bidx}] 偷关斜接缝 (seam_slope_type={:?}, has_scarf_joint_seam={:?}) (SC-09j 拦截)",
                            rng.options.get("seam_slope_type"),
                            rng.options.get("has_scarf_joint_seam")
                        ));
                    }
                    check_scarf_override_bounds(
                        &format!("layer_config_ranges.xml object[{bidx}]"),
                        &rng.options,
                        rng_is_cf,
                        None,
                        true,
                        is_thin_high_stick_lcr,
                        thin_sh_max,
                        &mut seam_and_bed_violations,
                    );
                    if (rng.options.contains_key("bridge_speed")
                        || rng.options.contains_key("bridge_flow"))
                        && let Some(oid_i) = mapped_oid.and_then(|s| s.parse::<i64>().ok())
                    {
                        obj_bridge_lcr_ranges
                            .entry(oid_i)
                            .or_default()
                            .push((rng.min_z, rng.max_z));
                    }
                }
            }
        }

        for (oid_str, ometa) in &obj_id_to_meta {
            let oname = obj_id_to_name
                .get(oid_str)
                .map(String::as_str)
                .unwrap_or(oid_str);
            let own_meta = obj_id_to_own_meta.get(oid_str).unwrap_or(ometa);
            let obj_exts_sc: BTreeSet<usize> = obj_to_extruders
                .get(oid_str)
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or_else(|| [1usize].into_iter().collect());
            let obj_is_cf = obj_exts_sc.iter().any(|&ex| is_cf_slot(ex - 1));
            let obj_is_high_stick = obj_exts_sc.iter().any(|&ex| {
                filament_slots.get(ex - 1).is_some_and(|sl| {
                    classify_material_metal_stickiness(&resolve_slot_bridge_material_key(
                        &sl.filament_type,
                        &sl.filament_name,
                    )) == MetalStickiness::High
                })
            });
            let obj_eff_lh = own_meta
                .get("layer_height")
                .and_then(|s| parse_float_str(s))
                .unwrap_or(g_lh_sc);
            let obj_thin_high_stick = (0.04..=VLH_THIN_LAYER_MAX_H_NOZZLE_RATIO * noz_d_g_sc
                + 1e-6)
                .contains(&obj_eff_lh)
                && obj_is_high_stick;
            let mut obj_thin_sh_max = VLH_SCARF_THIN_MAX_PCT;
            if obj_thin_high_stick && obj_eff_lh > 0.0 {
                let h0_o = if obj_is_cf {
                    VLH_SCARF_MIN_CLEARANCE_CF_UM
                } else {
                    VLH_SCARF_MIN_CLEARANCE_NEAT_UM
                };
                obj_thin_sh_max =
                    VLH_SCARF_THIN_MAX_PCT.max((h0_o / (obj_eff_lh * 10.0)).ceil().min(40.0));
            }
            for &bad_k in FORBIDDEN_ORCASLICER_KEYS {
                if own_meta.contains_key(bad_k) {
                    seam_and_bed_violations.push(format!(
                        "对象 {oname:?} model_settings.config 包含不支持的 OrcaSlicer 专有键 {bad_k:?}"
                    ));
                }
            }
            if own_meta.get("seam_slope_type").map(|s| s.trim()) == Some("none")
                || own_meta.get("has_scarf_joint_seam").map(|s| s.trim()) == Some("0")
            {
                seam_and_bed_violations.push(format!(
                    "对象 {oname:?} model_settings.config 偷关斜接缝 (seam_slope_type={:?}, has_scarf_joint_seam={:?}) (SC-09 拦截)",
                    own_meta.get("seam_slope_type"),
                    own_meta.get("has_scarf_joint_seam")
                ));
            }
            check_scarf_override_bounds(
                &format!("对象 {oname:?} model_settings.config"),
                own_meta,
                obj_is_cf,
                Some(own_meta),
                false,
                obj_thin_high_stick,
                obj_thin_sh_max,
                &mut seam_and_bed_violations,
            );
            if let Some(oa_s) = own_meta.get("scarf_angle_threshold") {
                let oa_v = parse_float_str(oa_s);
                if oa_v.is_none_or(|v| {
                    v < SCARF_ANGLE_THRESHOLD_MIN_DEG - 1e-6
                        || v > pol.scarf_angle_threshold_max_deg + 1e-6
                }) {
                    seam_and_bed_violations.push(format!(
                        "对象 {oname:?} model_settings.config 拔高/越界 scarf_angle_threshold={oa_s:?}° (要求 [{SCARF_ANGLE_THRESHOLD_MIN_DEG}°, {}°]) (SC-04 拦截)",
                        pol.scarf_angle_threshold_max_deg
                    ));
                }
            }
            let obj_wl = own_meta
                .get("wall_loops")
                .and_then(|s| parse_float_str(s))
                .or(wl_global);
            if let Some(iw_s) = own_meta.get("seam_slope_inner_walls") {
                if obj_is_high_stick && is_true_flag_str(iw_s) {
                    seam_and_bed_violations.push(format!(
                        "SCARF-STICKY-IW-01: 对象 {oname:?} model_settings.config 高粘附料严禁开启 seam_slope_inner_walls='1'"
                    ));
                } else if pol.enforce_seam_inner_walls_for_thick_wall
                    && !obj_is_high_stick
                    && obj_wl.is_some_and(|w| w >= 3.0 - 1e-6)
                    && !obj_thin_high_stick
                    && !is_true_flag_str(iw_s)
                {
                    seam_and_bed_violations.push(format!(
                        "对象 {oname:?} (wall_loops={}>=3) model_settings.config 偷关 seam_slope_inner_walls='0' (SC-05 拦截)",
                        obj_wl.unwrap().round() as i64
                    ));
                }
            }

            let mut part_has_entire_loop = false;
            if let Some(parts) = obj_id_to_part_metas.get(oid_str) {
                for (part_lbl, pmeta) in parts {
                    let plabel = format!("对象 {oname:?}/{part_lbl} model_settings.config");
                    let part_is_cf = pmeta
                        .get("extruder")
                        .and_then(|s| s.trim().parse::<usize>().ok())
                        .filter(|&e| e >= 1)
                        .map(|e| is_cf_slot(e - 1))
                        .unwrap_or(obj_is_cf);
                    for &bad_k in FORBIDDEN_ORCASLICER_KEYS {
                        if pmeta.contains_key(bad_k) {
                            seam_and_bed_violations
                                .push(format!("{plabel} 包含不支持的 OrcaSlicer 专有键 {bad_k:?}"));
                        }
                    }
                    if pmeta.get("seam_slope_type").map(|s| s.trim()) == Some("none")
                        || pmeta.get("has_scarf_joint_seam").map(|s| s.trim()) == Some("0")
                    {
                        seam_and_bed_violations.push(format!(
                            "{plabel} 偷关斜接缝 (seam_slope_type={:?}, has_scarf_joint_seam={:?}) (SC-09i 拦截)",
                            pmeta.get("seam_slope_type"),
                            pmeta.get("has_scarf_joint_seam")
                        ));
                    }
                    let mut eff_part_map = own_meta.clone();
                    for (k, v) in pmeta {
                        eff_part_map.insert(k.clone(), v.clone());
                    }
                    check_scarf_override_bounds(
                        &plabel,
                        pmeta,
                        part_is_cf,
                        Some(&eff_part_map),
                        false,
                        false,
                        VLH_SCARF_THIN_MAX_PCT,
                        &mut seam_and_bed_violations,
                    );
                    if let Some(pa_s) = pmeta.get("scarf_angle_threshold") {
                        let pa_v = parse_float_str(pa_s);
                        if pa_v.is_none_or(|v| {
                            v < SCARF_ANGLE_THRESHOLD_MIN_DEG - 1e-6
                                || v > pol.scarf_angle_threshold_max_deg + 1e-6
                        }) {
                            seam_and_bed_violations.push(format!(
                                "{plabel} 拔高/越界 scarf_angle_threshold={pa_s:?}° (要求 [{SCARF_ANGLE_THRESHOLD_MIN_DEG}°, {}°]) (SC-04/09i 拦截)",
                                pol.scarf_angle_threshold_max_deg
                            ));
                        }
                    }
                    let part_wl = pmeta
                        .get("wall_loops")
                        .and_then(|s| parse_float_str(s))
                        .or(obj_wl);
                    if let Some(iw_s) = pmeta.get("seam_slope_inner_walls") {
                        if obj_is_high_stick && is_true_flag_str(iw_s) {
                            seam_and_bed_violations.push(format!(
                                "SCARF-STICKY-IW-01: {plabel} 高粘附料严禁开启 seam_slope_inner_walls='1'"
                            ));
                        } else if pol.enforce_seam_inner_walls_for_thick_wall
                            && !obj_is_high_stick
                            && part_wl.is_some_and(|w| w >= 3.0 - 1e-6)
                            && !is_true_flag_str(iw_s)
                        {
                            seam_and_bed_violations.push(format!(
                                "{plabel} (wall_loops={}>=3) 偷关 seam_slope_inner_walls='0' (SC-05/09i 拦截)",
                                part_wl.unwrap().round() as i64
                            ));
                        }
                    }
                    if pmeta
                        .get("seam_slope_entire_loop")
                        .is_some_and(|s| is_true_flag_str(s))
                    {
                        part_has_entire_loop = true;
                    }
                }
            }
            if (own_meta
                .get("seam_slope_entire_loop")
                .is_some_and(|s| is_true_flag_str(s))
                || part_has_entire_loop)
                && let Ok(oid_i) = oid_str.parse::<i64>()
            {
                entire_loop_obj_ids.insert(oid_i);
            }
        }

        let global_entire_on = is_true_flag_val(ps.get("seam_slope_entire_loop"))
            || proc_snap.is_some_and(|p| is_true_flag_val(p.get("seam_slope_entire_loop")));
        if pol.enforce_entire_loop_geometry_guard
            && (global_entire_on || !entire_loop_obj_ids.is_empty())
        {
            let check_ids = if global_entire_on {
                None
            } else {
                Some(&entire_loop_obj_ids)
            };
            match analyze_3mf_seam_contours(ctx_ref(&ctx), check_ids, 0.5, 120.0, 150.0) {
                Ok(contour_map) => {
                    if contour_map.is_empty() {
                        seam_and_bed_violations.push(
                            "开启 seam_slope_entire_loop=1 但未能解析任何对象网格以验证 6 项几何安全判据 (SC-06 拦截)"
                                .to_string(),
                        );
                    }
                    for (cid, crep) in &contour_map {
                        if !crep.entire_loop_eligible {
                            seam_and_bed_violations.push(format!(
                                "对象 {:?} (id={cid}) 开启 seam_slope_entire_loop=1 但未通过 Stage-1 6 项几何安全判据 (SC-06 拦截): {}",
                                crep.object_name,
                                crep.entire_loop_rejection_reasons.join("; ")
                            ));
                        }
                        if let Some(brg_ranges) = obj_bridge_lcr_ranges.get(cid) {
                            let ometa_c = obj_id_to_meta.get(&cid.to_string());
                            let nom_h_c = ometa_c
                                .and_then(|m| m.get("layer_height"))
                                .and_then(|s| parse_float_str(s))
                                .or_else(|| parse_float_val(ps.get("layer_height")))
                                .unwrap_or(0.20);
                            let top_l_c = ometa_c
                                .and_then(|m| m.get("top_shell_layers"))
                                .and_then(|s| parse_float_str(s))
                                .or_else(|| parse_float_val(ps.get("top_shell_layers")))
                                .unwrap_or(4.0);
                            let top_t_c = ometa_c
                                .and_then(|m| m.get("top_shell_thickness"))
                                .and_then(|s| parse_float_str(s))
                                .or_else(|| parse_float_val(ps.get("top_shell_thickness")))
                                .unwrap_or(0.0);
                            let eff_top_t_c = top_t_c.max(top_l_c * nom_h_c);
                            let roof_band_floor_z =
                                crep.z_max_mm - eff_top_t_c - 2.0 * nom_h_c - 1e-6;
                            for &(r_min_z, r_max_z) in brg_ranges {
                                if !(crep.entire_loop_eligible && r_min_z >= roof_band_floor_z) {
                                    seam_and_bed_violations.push(format!(
                                        "对象 {:?} (id={cid}) 存在非顶壳内桥的高度范围修改器 ([{r_min_z:.2}, {r_max_z:.2}] mm, 顶壳内桥带起算 {roof_band_floor_z:.2} mm), 严禁同时开启 seam_slope_entire_loop=1 (SC-06 拦截)",
                                        crep.object_name
                                    ));
                                    break;
                                }
                            }
                        }
                    }
                }
                Err(exc) => {
                    seam_and_bed_violations.push(format!(
                        "开启 seam_slope_entire_loop=1 的 Stage-1 几何安全校验失败 (fail-closed): {exc}"
                    ));
                }
            }
        }
    }

    if pol.forbid_bed_temp_drop {
        for (init_key, run_key, label) in [
            (
                "textured_plate_temp_initial_layer",
                "textured_plate_temp",
                "纹理 PEI 板",
            ),
            (
                "eng_plate_temp_initial_layer",
                "eng_plate_temp",
                "工程打印板",
            ),
            (
                "hot_plate_temp_initial_layer",
                "hot_plate_temp",
                "高温光滑板",
            ),
        ] {
            let init_arr = as_list_exact(ps.get(init_key));
            let run_arr = as_list_exact(ps.get(run_key));
            for (idx, slot) in filament_slots.iter().enumerate() {
                if slot.used_by_plates.is_empty() && filament_slots.len() != 1 {
                    continue;
                }
                if let (Some(ti_s), Some(tr_s)) = (init_arr.get(idx), run_arr.get(idx))
                    && let (Some(t_init), Some(t_run)) =
                        (parse_float_str(ti_s), parse_float_str(tr_s))
                    && t_init > 0.0
                    && (t_init - t_run).abs() > 0.5
                {
                    seam_and_bed_violations.push(format!(
                        "耗材槽 {} ({}): {label} 发生中途变温 ({init_key}={t_init}°C -> {run_key}={t_run}°C), 易诱发温差翘曲开裂, 策略要求全程恒温",
                        slot.slot_index, slot.filament_name
                    ));
                }
            }
        }
    }
    failures.extend(seam_and_bed_violations.iter().cloned());

    // 6d. Fragmented top surface, sticky retraction skip, flow windows, anti-buildup, VLH, bridges
    if pol.forbid_fragmented_top_surface {
        let top_pat = ps
            .get("top_surface_pattern")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        if top_pat == "monotonicline" {
            failures.push(
                "top_surface_pattern='monotonicline' 易在台阶/细肩顶面产生断头碎线与线间空隙, 策略要求改用 'monotonic'"
                    .to_string(),
            );
        }
        if top_one_wall == "all top" {
            failures.push(
                "top_one_wall_type='all top' 会令中层台阶退化单墙并诱发顶面微缝, 策略要求改用 'topmost'"
                    .to_string(),
            );
        }
    }

    let all_defined_slot_indices: Vec<usize> = (0..filament_slots.len()).collect();
    let used_slot_indices_list: Vec<usize> = {
        let u: Vec<usize> = filament_slots
            .iter()
            .enumerate()
            .filter(|(_, sl)| !sl.used_by_plates.is_empty())
            .map(|(i, _)| i)
            .collect();
        if u.is_empty() {
            (0..filament_slots.len()).collect()
        } else {
            u
        }
    };
    let slot_stickiness_by_idx: BTreeMap<usize, MetalStickiness> = filament_slots
        .iter()
        .map(|sl| {
            (
                sl.slot_index,
                classify_material_metal_stickiness(&format!(
                    "{} {}",
                    sl.filament_type, sl.filament_name
                )),
            )
        })
        .collect();

    // 6d-1. Sticky infill retraction skip forbid (all defined slots incl. spare AMS slots)
    if pol.forbid_sticky_infill_retraction_skip {
        let has_sticky_used = all_defined_slot_indices.iter().any(|&i| {
            matches!(
                slot_stickiness_by_idx
                    .get(&filament_slots[i].slot_index)
                    .copied()
                    .unwrap_or(MetalStickiness::High),
                MetalStickiness::High | MetalStickiness::Medium
            )
        });
        if is_true_flag_val(ps.get("reduce_infill_retraction")) {
            failures.push(
                "project_settings 存在遗留冲突键 reduce_infill_retraction='1' (严禁跳过填充回抽)"
                    .to_string(),
            );
        }
        if proc_snap.is_some_and(|p| is_true_flag_val(p.get("reduce_infill_retraction"))) {
            failures.push(
                "process_settings_1 存在遗留冲突键 reduce_infill_retraction='1' (严禁跳过填充回抽)"
                    .to_string(),
            );
        }
        for (oid_k, ometa) in &obj_id_to_meta {
            if ometa
                .get("reduce_infill_retraction")
                .is_some_and(|s| is_true_flag_str(s))
            {
                let nm = obj_id_to_name
                    .get(oid_k)
                    .map(String::as_str)
                    .unwrap_or(oid_k);
                failures.push(format!(
                    "对象 {nm:?}: 存在遗留冲突键 reduce_infill_retraction='1'"
                ));
            }
        }
        for (&bidx_k, rlist) in &lcr_obj_ranges {
            for ropts in rlist {
                if ropts
                    .get("reduce_infill_retraction")
                    .is_some_and(|s| is_true_flag_str(s))
                {
                    failures.push(format!(
                        "layer_config_ranges object[{bidx_k}]: 存在遗留冲突键 reduce_infill_retraction='1'"
                    ));
                }
            }
        }

        let ps_rmode = ps
            .get("reduce_infill_retraction_mode")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        if !VALID_REDUCE_INFILL_RETRACTION_MODES.contains(&ps_rmode.as_str()) {
            failures.push(format!(
                "project_settings 缺少合法 reduce_infill_retraction_mode (当前 {ps_rmode:?}, 要求 'Disabled')"
            ));
        }
        let snap_rmode = proc_snap.map(|p| {
            p.get("reduce_infill_retraction_mode")
                .map(value_to_trimmed_string)
                .unwrap_or_default()
        });
        if let Some(ref sr) = snap_rmode
            && sr != &ps_rmode
        {
            failures.push(format!(
                "双载体分裂: project_settings.reduce_infill_retraction_mode={ps_rmode:?} != process_settings_1.reduce_infill_retraction_mode={sr:?}"
            ));
        }
        if has_sticky_used {
            if ps_rmode != "Disabled" {
                failures.push(format!(
                    "粘性耗材在用槽强制 reduce_infill_retraction_mode='Disabled' (当前 {ps_rmode:?}; 'Enabled' 会全程跳过填充回抽致热端积料, 'Auto' 遇缺失/None 的 filament_metal_stickiness 会静默降级)"
                ));
            }
            if let Some(ref sr) = snap_rmode
                && sr != "Disabled"
            {
                failures.push(format!(
                    "process_settings_1 粘性耗材强制 reduce_infill_retraction_mode='Disabled' (当前 {sr:?})"
                ));
            }
        } else if ps_rmode == "Enabled" {
            failures.push(
                "reduce_infill_retraction_mode='Enabled' 强制所有材料跳过填充回抽, 策略要求低粘料使用 'Auto' 或 'Disabled'"
                    .to_string(),
            );
        } else if ps_rmode == "Auto" {
            let raw_ms = as_list_exact(ps.get("filament_metal_stickiness"));
            if raw_ms.len() < n_fil {
                failures.push(format!(
                    "reduce_infill_retraction_mode='Auto' 时 filament_metal_stickiness 长度 {} < 槽数 {n_fil}",
                    raw_ms.len()
                ));
            }
        }

        for (oid_k, ometa) in &obj_id_to_meta {
            if let Some(orm_raw) = ometa.get("reduce_infill_retraction_mode") {
                let orm = orm_raw.trim();
                let exts: BTreeSet<usize> = obj_to_extruders
                    .get(oid_k)
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .unwrap_or_else(|| [1usize].into_iter().collect());
                let obj_sticky = exts.iter().any(|&ex| {
                    matches!(
                        slot_stickiness_by_idx
                            .get(&ex)
                            .copied()
                            .unwrap_or(MetalStickiness::High),
                        MetalStickiness::High | MetalStickiness::Medium
                    )
                });
                let nm = obj_id_to_name
                    .get(oid_k)
                    .map(String::as_str)
                    .unwrap_or(oid_k);
                if obj_sticky && orm != "Disabled" {
                    failures.push(format!(
                        "对象 {nm:?} (粘性槽 {exts:?}): 对象级覆写 reduce_infill_retraction_mode={orm:?} 非法, 粘性料强制 'Disabled'"
                    ));
                } else if !obj_sticky && orm == "Enabled" {
                    failures.push(format!(
                        "对象 {nm:?}: 对象级覆写 reduce_infill_retraction_mode='Enabled' 非法"
                    ));
                }
            }
        }
        for (&bidx_k, rlist) in &lcr_obj_ranges {
            let exts: BTreeSet<usize> = build_idx_to_oid_str
                .get(&bidx_k)
                .and_then(|oid| obj_to_extruders.get(oid))
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or_else(|| {
                    used_slot_indices_list
                        .iter()
                        .map(|&i| filament_slots[i].slot_index)
                        .collect()
                });
            let rng_sticky = exts.iter().any(|&ex| {
                matches!(
                    slot_stickiness_by_idx
                        .get(&ex)
                        .copied()
                        .unwrap_or(MetalStickiness::High),
                    MetalStickiness::High | MetalStickiness::Medium
                )
            });
            for ropts in rlist {
                if let Some(rrm_raw) = ropts.get("reduce_infill_retraction_mode") {
                    let rrm = rrm_raw.trim();
                    if rng_sticky && rrm != "Disabled" {
                        failures.push(format!(
                            "layer_config_ranges object[{bidx_k}]: 区间覆写 reduce_infill_retraction_mode={rrm:?} 非法, 粘性料强制 'Disabled'"
                        ));
                    } else if !rng_sticky && rrm == "Enabled" {
                        failures.push(format!(
                            "layer_config_ranges object[{bidx_k}]: 区间覆写 reduce_infill_retraction_mode='Enabled' 非法"
                        ));
                    }
                }
            }
        }
    }

    // 6d-2. Cruise flow & top-surface effective flow & PETG-CF sticky combo
    let flow_gate_active = pol.min_cf_filament_flow_ratio.is_some()
        || pol.max_cf_filament_flow_ratio.is_some()
        || pol.max_sticky_filament_flow_ratio.is_some()
        || pol.min_top_surface_effective_flow.is_some()
        || pol.max_top_surface_effective_flow.is_some()
        || pol.max_sticky_top_surface_effective_flow.is_some()
        || pol.min_top_solid_infill_flow_ratio.is_some()
        || pol.max_top_solid_infill_flow_ratio.is_some()
        || pol.forbid_petg_cf_sticky_combo
        || pol.enforce_anti_buildup_budget;

    let mut slot_flow_nums: BTreeMap<usize, Vec<f64>> = BTreeMap::new();
    for (idx, slot) in filament_slots.iter().enumerate() {
        let f_seg: &[String] =
            if !raw_flow_all.is_empty() && idx * flow_slots_per_fil < raw_flow_all.len() {
                &raw_flow_all[idx * flow_slots_per_fil
                    ..((idx + 1) * flow_slots_per_fil).min(raw_flow_all.len())]
            } else {
                &[]
            };
        slot_flow_nums.insert(
            slot.slot_index,
            f_seg.iter().filter_map(|x| parse_float_str(x)).collect(),
        );
    }

    if flow_gate_active {
        let raw_top_flow = as_list_exact(ps.get("top_solid_infill_flow_ratio"));
        let top_flow_parsed: Vec<Option<f64>> =
            raw_top_flow.iter().map(|x| parse_float_str(x)).collect();
        if !raw_top_flow.is_empty() && pol.enforce_anti_buildup_budget {
            if expected_slots >= 2 && raw_top_flow.len() != expected_slots {
                failures.push(format!(
                    "project_settings.top_solid_infill_flow_ratio={raw_top_flow:?}: 长度 {} != 喷嘴槽数 {expected_slots} (Bambu Studio 02.09 标量/槽数不齐会静默失效)",
                    raw_top_flow.len()
                ));
            }
            if top_flow_parsed.iter().any(Option::is_none) {
                failures.push(format!(
                    "project_settings.top_solid_infill_flow_ratio={raw_top_flow:?} 含非法非数值槽"
                ));
            }
        }
        let mut top_flow_nums: Vec<f64> = top_flow_parsed.into_iter().flatten().collect();
        if top_flow_nums.is_empty() {
            top_flow_nums.push(1.0);
        }
        let top_min = top_flow_nums.iter().copied().fold(f64::INFINITY, f64::min);
        let top_max = top_flow_nums
            .iter()
            .copied()
            .fold(f64::NEG_INFINITY, f64::max);
        if let Some(mn_lim) = pol.min_top_solid_infill_flow_ratio
            && top_min < mn_lim - 1e-6
        {
            failures.push(format!(
                "project_settings.top_solid_infill_flow_ratio={top_flow_nums:?} 低于下限 {mn_lim:.2}"
            ));
        }
        if let Some(mx_lim) = pol.max_top_solid_infill_flow_ratio
            && top_max > mx_lim + 1e-6
        {
            failures.push(format!(
                "project_settings.top_solid_infill_flow_ratio={top_flow_nums:?} 高于防积料上限 {mx_lim:.2}"
            ));
        }

        let raw_noz_t = as_list_exact(ps.get("nozzle_temperature"));
        let noz_slots_per_fil = if raw_noz_t.len() >= n_fil && raw_noz_t.len().is_multiple_of(n_fil)
        {
            raw_noz_t.len() / n_fil
        } else {
            1
        };
        let raw_ret_len = as_list_exact(ps.get("filament_retraction_length"));
        let ret_slots_per_fil =
            if raw_ret_len.len() >= n_fil && raw_ret_len.len().is_multiple_of(n_fil) {
                raw_ret_len.len() / n_fil
            } else {
                1
            };
        let has_fine_layers = lcr_heights.iter().any(|&h| h <= 0.14 + 1e-6)
            || parse_float_val(ps.get("layer_height")).unwrap_or(0.20) <= 0.14 + 1e-6;

        for (idx, slot) in filament_slots.iter().enumerate() {
            if slot.used_by_plates.is_empty() && filament_slots.len() != 1 {
                continue;
            }
            let tag_u = format!("{} {}", slot.filament_type, slot.filament_name).to_uppercase();
            let is_cf = tag_u.contains("-CF") || tag_u.contains("-GF");
            let is_petg_cf = tag_u.contains("PETG-CF");
            let is_sticky = slot_stickiness_by_idx
                .get(&slot.slot_index)
                .copied()
                .unwrap_or(MetalStickiness::High)
                == MetalStickiness::High;
            let f_seg: &[String] =
                if !raw_flow_all.is_empty() && idx * flow_slots_per_fil < raw_flow_all.len() {
                    &raw_flow_all[idx * flow_slots_per_fil
                        ..((idx + 1) * flow_slots_per_fil).min(raw_flow_all.len())]
                } else {
                    &[]
                };
            let f_nums = slot_flow_nums
                .get(&slot.slot_index)
                .cloned()
                .unwrap_or_default();
            let f_min = f_nums.iter().copied().reduce(f64::min);
            let f_max = f_nums.iter().copied().reduce(f64::max);

            if let Some(lim) = pol.min_cf_filament_flow_ratio
                && is_cf
                && (f_nums.is_empty()
                    || f_nums.len() != f_seg.len()
                    || f_min.is_none_or(|v| v < lim - 1e-6))
            {
                failures.push(format!(
                    "耗材槽 {} ({}): filament_flow_ratio={f_seg:?} 低于碳纤慢速防欠料下限 {lim:.2} (易致顶面走线间露缝)",
                    slot.slot_index, slot.filament_type
                ));
            }
            if let Some(lim) = pol.max_cf_filament_flow_ratio
                && is_cf
                && (f_nums.is_empty()
                    || f_nums.len() != f_seg.len()
                    || f_max.is_none_or(|v| v > lim + 1e-6))
            {
                failures.push(format!(
                    "耗材槽 {} ({}): filament_flow_ratio={f_seg:?} 高于碳纤防过挤积料上限 {lim:.2} (严防历史 1.045 过挤回归)",
                    slot.slot_index, slot.filament_type
                ));
            }
            if let Some(lim) = pol.max_sticky_filament_flow_ratio
                && is_sticky
                && !is_cf
                && let Some(mx) = f_max
                && mx > lim + 1e-6
            {
                let mut verified_ok = false;
                let mut reject_reason: Option<String> = None;
                if let Some(vlim) = pol.max_verified_sticky_filament_flow_ratio {
                    if mx <= vlim + 1e-6 {
                        let start_dir = if archive_path.is_file() {
                            archive_path.parent().unwrap_or(archive_path)
                        } else {
                            archive_path
                        };
                        // 沿归档自身祖先收集全部 docs/print_readiness.json (严禁回退 cwd),
                        // 由近及远收集后反序合并 (项目根级共享真源优先覆盖包级声明-only 文件).
                        let readiness_paths: Vec<std::path::PathBuf> = start_dir
                            .ancestors()
                            .map(|a| a.join("docs").join("print_readiness.json"))
                            .filter(|p| p.is_file())
                            .collect();
                        if !readiness_paths.is_empty() {
                            let mut merged_cals: std::collections::BTreeMap<
                                String,
                                crate::physics::print_readiness::FlowPaCalibrationRecord,
                            > = std::collections::BTreeMap::new();
                            let mut load_err: Option<String> = None;
                            for rp in readiness_paths.iter().rev() {
                                match crate::physics::print_readiness::load_print_readiness_manifest(
                                    rp,
                                ) {
                                    Ok(m) => {
                                        // 仅在加载到非空校准或覆盖同键时写入; 项目级(先遍历)为权威, 包级不覆盖项目级已有键.
                                        for (k, r) in m.flow_pa_calibrations {
                                            merged_cals.entry(k).or_insert(r);
                                        }
                                    }
                                    Err(e) => {
                                        load_err = Some(e);
                                    }
                                }
                            }
                            if merged_cals.is_empty()
                                && let Some(e) = load_err
                            {
                                reject_reason = Some(format!("读取准备度账本失败: {e}"));
                            } else {
                                let mat_u = slot.filament_type.trim().to_ascii_uppercase();
                                let rec_opt = merged_cals
                                    .iter()
                                    .find(|(k, r)| {
                                        k.trim().eq_ignore_ascii_case(&mat_u)
                                            || r.material_type.trim().eq_ignore_ascii_case(&mat_u)
                                    })
                                    .map(|(_, r)| r);
                                let today = chrono::Local::now().date_naive();
                                let t_seg: &[String] = if !raw_noz_t.is_empty()
                                    && idx * noz_slots_per_fil < raw_noz_t.len()
                                {
                                    &raw_noz_t[idx * noz_slots_per_fil
                                        ..((idx + 1) * noz_slots_per_fil).min(raw_noz_t.len())]
                                } else {
                                    &[]
                                };
                                let t_vals: Vec<f64> =
                                    t_seg.iter().filter_map(|x| parse_float_str(x)).collect();
                                match rec_opt {
                                    None => {
                                        reject_reason =
                                            Some(format!("账本缺少 {mat_u} 实测标定记录"));
                                    }
                                    Some(rec) => {
                                        let date_ok = rec
                                            .calibrated_at
                                            .as_deref()
                                            .and_then(
                                                crate::physics::print_readiness::parse_iso_date,
                                            )
                                            .is_some_and(|d| {
                                                (today - d).num_days()
                                                    <= i64::from(rec.interval_days)
                                            });
                                        let note_clean = !crate::physics::print_readiness::has_contradictory_unverified_note(&rec.note);
                                        let flow_match = f_nums
                                            .iter()
                                            .all(|&fv| (fv - rec.flow_ratio).abs() <= 0.005 + 1e-9);
                                        let temp_ok = match rec.calibrated_nozzle_temp_c {
                                            Some(cal_t) => {
                                                !t_vals.is_empty()
                                                    && t_vals
                                                        .iter()
                                                        .all(|&tv| (tv - cal_t).abs() <= 5.0 + 1e-6)
                                            }
                                            None => false,
                                        };
                                        if rec.flow_verified_physical
                                            && date_ok
                                            && note_clean
                                            && flow_match
                                            && temp_ok
                                        {
                                            verified_ok = true;
                                        } else {
                                            reject_reason = Some(format!(
                                                "verified={}, date_ok={date_ok}, note_clean={note_clean}, flow_match={flow_match}(ledger={:.4}), temp_ok={temp_ok}(cal={:?},slot={t_vals:?})",
                                                rec.flow_verified_physical,
                                                rec.flow_ratio,
                                                rec.calibrated_nozzle_temp_c
                                            ));
                                        }
                                    }
                                }
                            }
                        } else {
                            reject_reason = Some("未找到关联 docs/print_readiness.json".into());
                        }
                    } else {
                        reject_reason = Some(format!("仍高于实测标定硬天花板 {vlim:.3}"));
                    }
                }
                if !verified_ok {
                    let suffix = reject_reason.map(|r| format!(" ({r})")).unwrap_or_default();
                    failures.push(format!(
                        "耗材槽 {} ({}): filament_flow_ratio={f_seg:?} 高于高粘纯料防过挤上限 {lim:.3}{suffix}",
                        slot.slot_index, slot.filament_type
                    ));
                }
            }
            if let (Some(lim), Some(fm)) = (pol.min_top_surface_effective_flow, f_min)
                && is_cf
            {
                let eff_top = fm * top_min;
                if eff_top < lim - 1e-6 {
                    failures.push(format!(
                        "耗材槽 {} ({}): 顶面等效流量 {fm:.3}×{top_min:.3}={eff_top:.3} < {lim:.2}, 碳纤顶面易欠料露缝",
                        slot.slot_index, slot.filament_type
                    ));
                }
            }
            if let (Some(lim), Some(fx)) = (pol.max_top_surface_effective_flow, f_max)
                && is_cf
            {
                let eff_top_max = fx * top_max;
                if eff_top_max > lim + 1e-6 {
                    failures.push(format!(
                        "耗材槽 {} ({}): 顶面等效流量 {fx:.3}×{top_max:.3}={eff_top_max:.3} > {lim:.2}, 碳纤顶面易过挤积料",
                        slot.slot_index, slot.filament_type
                    ));
                }
            }
            if pol.forbid_petg_cf_sticky_combo && is_petg_cf {
                let t_seg: &[String] =
                    if !raw_noz_t.is_empty() && idx * noz_slots_per_fil < raw_noz_t.len() {
                        &raw_noz_t[idx * noz_slots_per_fil
                            ..((idx + 1) * noz_slots_per_fil).min(raw_noz_t.len())]
                    } else {
                        &[]
                    };
                let t_max = t_seg
                    .iter()
                    .filter_map(|x| parse_float_str(x))
                    .reduce(f64::max);
                let fmax_v = fan_max.get(idx).and_then(|s| parse_float_str(s));
                if has_fine_layers
                    && let (Some(tm), Some(fm)) = (t_max, fmax_v)
                    && tm >= 260.0 - 1e-6
                    && fm <= 22.0 + 1e-6
                {
                    failures.push(format!(
                        "耗材槽 {} (PETG-CF): 含 <=0.14 mm 精细变层高却配置高温低风组合 ({tm}°C + fan_max={fm}%), 烘干 PETG-CF 极易粘嘴挂料成球, 建议 255°C + fan 15%~35%",
                        slot.slot_index
                    ));
                }
                let r_seg: &[String] =
                    if !raw_ret_len.is_empty() && idx * ret_slots_per_fil < raw_ret_len.len() {
                        &raw_ret_len[idx * ret_slots_per_fil
                            ..((idx + 1) * ret_slots_per_fil).min(raw_ret_len.len())]
                    } else {
                        &[]
                    };
                let r_nums: Vec<f64> = r_seg.iter().filter_map(|x| parse_float_str(x)).collect();
                if r_seg.is_empty()
                    || r_nums.len() != r_seg.len()
                    || r_nums
                        .iter()
                        .copied()
                        .reduce(f64::min)
                        .is_none_or(|v| v < 0.9 - 1e-6)
                {
                    failures.push(format!(
                        "耗材槽 {} (PETG-CF): filament_retraction_length={r_seg:?} 含 nil 或 < 0.9 mm, 细缝空移易渗料拉毛刺, 建议显式锁定 >= 1.0 mm @ 40 mm/s",
                        slot.slot_index
                    ));
                }
            }
        }

        if pol.enforce_anti_buildup_budget {
            for (oid_k, ometa) in &obj_id_to_meta {
                let oname = obj_id_to_name
                    .get(oid_k)
                    .map(String::as_str)
                    .unwrap_or(oid_k);
                let eff_top_vals: Vec<f64> = if let Some(raw_otop_s) =
                    ometa.get("top_solid_infill_flow_ratio")
                {
                    let raw_otop: Vec<&str> = raw_otop_s
                        .split(',')
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .collect();
                    let parsed_otop: Vec<Option<f64>> =
                        raw_otop.iter().map(|p| parse_float_str(p)).collect();
                    if (expected_slots >= 2 && raw_otop.len() != expected_slots)
                        || raw_otop.is_empty()
                        || parsed_otop.iter().any(Option::is_none)
                    {
                        failures.push(format!(
                            "对象 {oname:?}: 对象级 top_solid_infill_flow_ratio={raw_otop_s:?} 非完整 {expected_slots} 槽数值列表"
                        ));
                        continue;
                    }
                    parsed_otop.into_iter().flatten().collect()
                } else {
                    top_flow_nums.clone()
                };
                let ot_min = eff_top_vals.iter().copied().fold(f64::INFINITY, f64::min);
                let ot_max = eff_top_vals
                    .iter()
                    .copied()
                    .fold(f64::NEG_INFINITY, f64::max);
                if let Some(lim) = pol.min_top_solid_infill_flow_ratio
                    && ot_min < lim - 1e-6
                {
                    failures.push(format!(
                        "对象 {oname:?}: top_solid_infill_flow_ratio={eff_top_vals:?} < {lim:.2}"
                    ));
                }
                if let Some(lim) = pol.max_top_solid_infill_flow_ratio
                    && ot_max > lim + 1e-6
                {
                    failures.push(format!(
                        "对象 {oname:?}: top_solid_infill_flow_ratio={eff_top_vals:?} > {lim:.2}"
                    ));
                }
                let exts: BTreeSet<usize> = obj_to_extruders
                    .get(oid_k)
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .unwrap_or_else(|| [1usize].into_iter().collect());
                for ex in exts {
                    let Some(sl) = filament_slots.get(ex - 1) else {
                        continue;
                    };
                    let Some(f_nums) = slot_flow_nums.get(&ex) else {
                        continue;
                    };
                    if f_nums.is_empty() {
                        continue;
                    }
                    let f_min = f_nums.iter().copied().fold(f64::INFINITY, f64::min);
                    let f_max = f_nums.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    let tag_u = format!("{} {}", sl.filament_type, sl.filament_name).to_uppercase();
                    let is_cf = tag_u.contains("-CF") || tag_u.contains("-GF");
                    let is_sticky = slot_stickiness_by_idx
                        .get(&ex)
                        .copied()
                        .unwrap_or(MetalStickiness::High)
                        == MetalStickiness::High;
                    if is_cf {
                        if let Some(lim) = pol.min_top_surface_effective_flow
                            && f_min * ot_min < lim - 1e-6
                        {
                            failures.push(format!(
                                "对象 {oname:?} (槽{ex} {}): 顶面等效流量 {f_min:.3}×{ot_min:.3} < {lim:.2}",
                                sl.filament_type
                            ));
                        }
                        if let Some(lim) = pol.max_top_surface_effective_flow
                            && f_max * ot_max > lim + 1e-6
                        {
                            failures.push(format!(
                                "对象 {oname:?} (槽{ex} {}): 顶面等效流量 {f_max:.3}×{ot_max:.3} > {lim:.2}",
                                sl.filament_type
                            ));
                        }
                    } else if is_sticky
                        && let Some(lim) = pol.max_sticky_top_surface_effective_flow
                        && f_max * ot_max > lim + 1e-6
                    {
                        failures.push(format!(
                            "对象 {oname:?} (槽{ex} {}): 粘性纯料顶面等效流量 {f_max:.3}×{ot_max:.3} > {lim:.2}",
                            sl.filament_type
                        ));
                    }
                }
            }
        }
    }

    // 6d-3. Anti-buildup process budget & PF-20261221 VLH gates
    let noz_d_brg = as_list_exact(ps.get("nozzle_diameter"))
        .iter()
        .filter_map(|x| parse_float_str(x))
        .find(|&v| v > 0.0)
        .unwrap_or(0.40);
    let g_lh_brg = parse_float_val(ps.get("layer_height")).unwrap_or(0.20);
    let raw_noz_temp_brg = as_list_exact(ps.get("nozzle_temperature"));
    let noz_temp_per_fil =
        if raw_noz_temp_brg.len() >= n_fil && raw_noz_temp_brg.len().is_multiple_of(n_fil) {
            raw_noz_temp_brg.len() / n_fil
        } else {
            1
        };

    let mut noz_warnings: Vec<String> = Vec::new();
    if pol.enforce_anti_buildup_budget {
        let raw_bed = ps
            .get("curr_bed_type")
            .map(value_to_trimmed_string)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Engineering Plate".to_string());
        let plate_prof = get_build_plate_profile(&raw_bed)
            .unwrap_or_else(|_| get_build_plate_profile("Engineering Plate").unwrap());
        let noz_d = noz_d_brg;
        let g_lh = g_lh_brg;
        let g_w1 = parse_float_val(ps.get("initial_layer_line_width")).unwrap_or(0.50);
        let g_h1 = parse_float_val(ps.get("initial_layer_print_height")).unwrap_or(0.20);
        let g_iw = parse_float_val(ps.get("inner_wall_line_width"));
        let g_sp = parse_float_val(ps.get("sparse_infill_line_width"));
        let g_sol = parse_float_val(ps.get("internal_solid_infill_line_width"));
        let g_ow = parse_float_val(ps.get("outer_wall_line_width"));
        let g_wl = parse_float_val(ps.get("wall_loops"))
            .filter(|&v| v >= 1.0)
            .map(|v| v.round() as usize)
            .unwrap_or(2);

        if let Some(max_ar) = pol.max_thin_layer_aspect_w_h
            && g_lh >= 0.06
            && g_lh <= pol.thin_layer_aspect_max_layer_h_mm + 1e-6
        {
            let g_w_in_lim = (0.90 * noz_d).max(max_ar * g_lh);
            let g_w_ow_lim = (0.95 * noz_d).max(max_ar * g_lh);
            for (label_w, val_w, lim_w) in [
                ("inner_wall_line_width", g_iw, g_w_in_lim),
                ("internal_solid_infill_line_width", g_sol, g_w_in_lim),
                ("sparse_infill_line_width", g_sp, g_w_in_lim),
                ("outer_wall_line_width", g_ow, g_w_ow_lim),
            ] {
                if let Some(vw) = val_w
                    && vw > lim_w + 1e-6
                {
                    failures.push(format!(
                        "全局薄层 (layer_height={g_lh:.2} mm): {label_w}={vw:.2} mm > 上限 {lim_w:.3} mm (宽扁比 W/H={:.2}), 易诱发薄层刨料积料",
                        vw / g_lh
                    ));
                }
            }
        }

        let g_k1 = if ps.contains_key("initial_layer_flow_ratio") {
            match parse_float_val(ps.get("initial_layer_flow_ratio")) {
                Some(v) if v > 0.0 => v,
                _ => {
                    failures.push(format!(
                        "project_settings.initial_layer_flow_ratio={:?} 非法",
                        ps.get("initial_layer_flow_ratio")
                    ));
                    1.0
                }
            }
        } else {
            1.0
        };
        let g_ov_pct = match parse_percent_strict_val(ps.get("infill_wall_overlap")) {
            Ok(v) => Some(v),
            Err(e) => {
                failures.push(format!(
                    "project_settings.infill_wall_overlap {e} (禁止静默放行)"
                ));
                None
            }
        };
        let raw_noz_init = {
            let a = as_list_exact(ps.get("nozzle_temperature_initial_layer"));
            if a.is_empty() {
                raw_noz_temp_brg.clone()
            } else {
                a
            }
        };
        let noz_init_per_fil =
            if raw_noz_init.len() >= n_fil && raw_noz_init.len().is_multiple_of(n_fil) {
                raw_noz_init.len() / n_fil
            } else {
                1
            };

        let mut oid_to_range_heights: BTreeMap<String, Vec<f64>> = BTreeMap::new();
        for (&bidx_k, rlist) in &lcr_obj_ranges {
            if let Some(mapped_oid) = build_idx_to_oid_str.get(&bidx_k) {
                for ropts in rlist {
                    if let Some(rlh) = ropts
                        .get("layer_height")
                        .and_then(|s| parse_float_str(s))
                        .filter(|&v| v > 0.0)
                    {
                        oid_to_range_heights
                            .entry(mapped_oid.clone())
                            .or_default()
                            .push(rlh);
                    }
                }
            }
        }

        let empty_meta = BTreeMap::new();
        type AuditTarget<'a> = (
            String,
            String,
            &'a BTreeMap<String, String>,
            BTreeSet<usize>,
        );
        let audit_targets: Vec<AuditTarget<'_>> = if !obj_id_to_meta.is_empty() {
            obj_id_to_meta
                .iter()
                .map(|(oid_k, ometa)| {
                    let exts = obj_to_extruders
                        .get(oid_k)
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .unwrap_or_else(|| [1usize].into_iter().collect());
                    let nm = obj_id_to_name
                        .get(oid_k)
                        .cloned()
                        .unwrap_or_else(|| oid_k.clone());
                    (oid_k.clone(), nm, ometa, exts)
                })
                .collect()
        } else {
            vec![(
                String::new(),
                "<global>".to_string(),
                &empty_meta,
                used_slot_indices_list
                    .iter()
                    .map(|&i| filament_slots[i].slot_index)
                    .collect(),
            )]
        };

        for (oid_k, oname, ometa, exts) in &audit_targets {
            let eff_k1 = if let Some(s) = ometa.get("initial_layer_flow_ratio") {
                match parse_float_str(s) {
                    Some(v) if v > 0.0 => v,
                    _ => {
                        failures.push(format!(
                            "对象 {oname:?}: initial_layer_flow_ratio={s:?} 非法"
                        ));
                        g_k1
                    }
                }
            } else {
                g_k1
            };
            let eff_ov_pct = if let Some(s) = ometa.get("infill_wall_overlap") {
                match parse_percent_strict_str(Some(s)) {
                    Ok(v) => Some(v),
                    Err(e) => {
                        failures.push(format!("对象 {oname:?}: infill_wall_overlap {e}"));
                        None
                    }
                }
            } else {
                g_ov_pct
            };
            let eff_wl = ometa
                .get("wall_loops")
                .and_then(|s| parse_float_str(s))
                .filter(|&v| v >= 1.0)
                .map(|v| v.round() as usize)
                .unwrap_or(g_wl);
            let eff_nom_h = ometa
                .get("layer_height")
                .and_then(|s| parse_float_str(s))
                .filter(|&v| v > 0.0)
                .unwrap_or(g_lh);
            let eff_min_h = oid_to_range_heights
                .get(oid_k)
                .map(|hs| hs.iter().copied().fold(eff_nom_h, f64::min))
                .unwrap_or(eff_nom_h);
            let eff_iw = ometa
                .get("inner_wall_line_width")
                .and_then(|s| parse_float_str(s))
                .or(g_iw);
            let eff_sp = ometa
                .get("sparse_infill_line_width")
                .and_then(|s| parse_float_str(s))
                .or(g_sp);
            let eff_sol = ometa
                .get("internal_solid_infill_line_width")
                .and_then(|s| parse_float_str(s))
                .or(g_sol);
            let eff_ow = ometa
                .get("outer_wall_line_width")
                .and_then(|s| parse_float_str(s))
                .or(g_ow);

            if let Some(max_ar) = pol.max_thin_layer_aspect_w_h
                && eff_nom_h >= 0.06
                && eff_nom_h <= pol.thin_layer_aspect_max_layer_h_mm + 1e-6
            {
                let o_w_in_lim = (0.90 * noz_d).max(max_ar * eff_nom_h);
                let o_w_ow_lim = (0.95 * noz_d).max(max_ar * eff_nom_h);
                for (lw_name, lw_val, lim_w) in [
                    ("inner_wall_line_width", eff_iw, o_w_in_lim),
                    ("internal_solid_infill_line_width", eff_sol, o_w_in_lim),
                    ("sparse_infill_line_width", eff_sp, o_w_in_lim),
                    ("outer_wall_line_width", eff_ow, o_w_ow_lim),
                ] {
                    if let Some(v) = lw_val
                        && v > lim_w + 1e-6
                    {
                        failures.push(format!(
                            "对象 {oname:?} (薄层 H={eff_nom_h:.2} mm): {lw_name}={v:.2} mm > 上限 {lim_w:.3} mm (宽扁比 W/H={:.2})",
                            v / eff_nom_h
                        ));
                    }
                }
            }

            for &ex in exts {
                let Some(sl) = filament_slots.get(ex - 1) else {
                    continue;
                };
                let mat_tag = format!("{} {}", sl.filament_type, sl.filament_name)
                    .trim()
                    .to_string();
                let tag_u = mat_tag.to_uppercase();
                let is_cf = tag_u.contains("-CF") || tag_u.contains("-GF");
                let stickiness = slot_stickiness_by_idx
                    .get(&ex)
                    .copied()
                    .unwrap_or(MetalStickiness::High);
                let f_cal_max = slot_flow_nums
                    .get(&ex)
                    .and_then(|v| v.iter().copied().reduce(f64::max));

                let t1_val = if !raw_noz_init.is_empty()
                    && (ex - 1) * noz_init_per_fil < raw_noz_init.len()
                {
                    raw_noz_init[(ex - 1) * noz_init_per_fil
                        ..(ex * noz_init_per_fil).min(raw_noz_init.len())]
                        .iter()
                        .filter_map(|x| parse_float_str(x))
                        .reduce(f64::max)
                } else {
                    None
                };
                let mat_id_arg = if !sl.filament_type.is_empty() {
                    sl.filament_type.as_str()
                } else {
                    mat_tag.as_str()
                };
                let mut ilf_p =
                    InitialLayerFlowParams::defaults_for(mat_id_arg, plate_prof.plate_id);
                ilf_p.nozzle_diameter_mm = noz_d;
                ilf_p.initial_layer_line_width_mm = g_w1;
                ilf_p.initial_layer_height_mm = g_h1;
                ilf_p.nozzle_temp_c = t1_val;
                ilf_p.initial_layer_temp_c = t1_val;
                ilf_p.filament_flow_ratio = f_cal_max;
                let k_cap_raw = match solve_initial_layer_flow(&ilf_p) {
                    Ok(rep) => rep.k_plow_cap + 0.005,
                    Err(_) => {
                        let base_c = if tag_u.contains("TPU") {
                            1.030
                        } else if stickiness == MetalStickiness::High {
                            1.040
                        } else {
                            1.065
                        };
                        base_c + plate_prof.textured_cap_bonus + 0.005
                    }
                };
                // Physical plowing depends on effective bottom extrusion E1 = f_cal * k1;
                // when f_cal < 1.0 (e.g. 0.95), allow k1 up to min(1.12, k_cap_raw / f_cal)
                // while still strictly enforcing the physical E1 <= eff_ilf_cap gate below.
                let k_cap_allowed = if let Some(fc) = f_cal_max
                    && fc > 0.50
                    && fc < 0.995
                {
                    (k_cap_raw / fc).min(1.12)
                } else {
                    k_cap_raw
                };
                if eff_k1 > k_cap_allowed + 1e-6 {
                    failures.push(format!(
                        "对象 {oname:?} (槽{ex} {}, {}): initial_layer_flow_ratio={eff_k1:.3} 超出首层防铲料上限 {k_cap_allowed:.3}",
                        sl.filament_type, plate_prof.plate_id
                    ));
                }
                if let Some(fc) = f_cal_max {
                    let eff_ilf_cap = if is_cf {
                        (1.050 + plate_prof.textured_cap_bonus)
                            .min(pol.max_cf_filament_flow_ratio.unwrap_or(1.00) * k_cap_raw)
                    } else if stickiness == MetalStickiness::High {
                        (if tag_u.contains("TPU") { 1.035 } else { 1.050 })
                            + plate_prof.textured_cap_bonus
                    } else {
                        1.070 + plate_prof.textured_cap_bonus
                    };
                    if fc * eff_k1 > eff_ilf_cap + 1e-6 {
                        failures.push(format!(
                            "对象 {oname:?} (槽{ex} {}): 等效首层流量 {fc:.4}×{eff_k1:.3}={:.4} > 上限 {eff_ilf_cap:.3} (混槽未隔离或首层过挤铲料风险)",
                            sl.filament_type,
                            fc * eff_k1
                        ));
                    }
                }

                if let Ok(budget) = solve_anti_buildup_process_budget(
                    mat_id_arg,
                    noz_d,
                    eff_nom_h,
                    Some(eff_min_h),
                    eff_wl,
                    f_cal_max,
                    0.65,
                    None,
                    plate_prof.plate_id,
                    None,
                ) {
                    if let Some(ov) = eff_ov_pct {
                        if ov > budget.max_infill_wall_overlap_pct as f64 + 1e-6 {
                            failures.push(format!(
                                "对象 {oname:?} (槽{ex} {}, wl={eff_wl}, min_H={eff_min_h} mm): infill_wall_overlap={ov}% > 防积料硬上限 {}%",
                                sl.filament_type, budget.max_infill_wall_overlap_pct
                            ));
                        }
                        if let Some(sp_w) = eff_sp {
                            let pen_mm = (ov / 100.0) * sp_w;
                            if pen_mm > budget.max_overlap_penetration_mm + 1e-6 {
                                failures.push(format!(
                                    "对象 {oname:?} (槽{ex} {}): 墙-填充交界穿透 Δ_ov={ov}%×{sp_w}={pen_mm:.4} mm > 上限 {:.4} mm",
                                    sl.filament_type, budget.max_overlap_penetration_mm
                                ));
                            }
                        }
                    }
                    if let Some(iw) = eff_iw
                        && iw > budget.max_inner_wall_line_width_mm + 1e-6
                    {
                        failures.push(format!(
                            "对象 {oname:?} (槽{ex} {}): inner_wall_line_width={iw} mm > 防积料上限 {} mm",
                            sl.filament_type, budget.max_inner_wall_line_width_mm
                        ));
                    }
                    if let Some(sp_w) = eff_sp
                        && sp_w > budget.max_sparse_infill_line_width_mm + 1e-6
                    {
                        failures.push(format!(
                            "对象 {oname:?} (槽{ex} {}): sparse_infill_line_width={sp_w} mm > 防积料上限 {} mm",
                            sl.filament_type, budget.max_sparse_infill_line_width_mm
                        ));
                    }
                    if let Some(sol) = eff_sol
                        && sol > budget.max_internal_solid_infill_line_width_mm + 1e-6
                    {
                        failures.push(format!(
                            "对象 {oname:?} (槽{ex} {}): internal_solid_infill_line_width={sol} mm > 防积料上限 {} mm",
                            sl.filament_type, budget.max_internal_solid_infill_line_width_mm
                        ));
                    }
                }
            }
        }

        // NOZ-01 / NOZ-02 / STR-08: Anti-nozzle-buildup & inter-line weld maximization closure
        {
            const VALID_INTERNAL_SOLID_PATTERNS: &[&str] = &[
                "monotonic",
                "monotonicline",
                "zig-zag",
                "concentric",
                "alignedrectilinear",
            ];
            let has_sticky_slot = used_slot_indices_list.iter().any(|&si| {
                let ex = filament_slots[si].slot_index;
                slot_stickiness_by_idx
                    .get(&ex)
                    .copied()
                    .unwrap_or(MetalStickiness::Low)
                    == MetalStickiness::High
            });

            // NOZ-01: internal_solid_infill_pattern anti-crossing & monotonic advisory
            for (src_lbl, raw_pat_opt) in [
                (
                    "project_settings",
                    ps.get("internal_solid_infill_pattern")
                        .map(value_to_trimmed_string),
                ),
                (
                    "process_settings_1",
                    proc_snap
                        .and_then(|p| p.get("internal_solid_infill_pattern"))
                        .map(value_to_trimmed_string),
                ),
            ] {
                if let Some(pat_s) = raw_pat_opt
                    && !pat_s.is_empty()
                {
                    let pat_l = pat_s.to_ascii_lowercase();
                    if !VALID_INTERNAL_SOLID_PATTERNS.contains(&pat_l.as_str()) {
                        failures.push(format!(
                            "NOZ-01: {src_lbl}.internal_solid_infill_pattern={pat_s:?} 属于交叉/易起脊或非往返兼容实心填充 (允许 {VALID_INTERNAL_SOLID_PATTERNS:?}), 实心层迎头碰脊极易刮料粘热端, 请设为 'monotonic'"
                        ));
                    } else if src_lbl == "project_settings" && has_sticky_slot && pat_l == "zig-zag"
                    {
                        noz_warnings.push(
                            "NOZ-01: 高粘附耗材 internal_solid_infill_pattern='zig-zag' 在孔洞周边存在相向汇合微脊风险, 建议改为 'monotonic' 以进一步降低热端粘料风险".to_string(),
                        );
                    }
                }
            }

            // NOZ-02b: bottom_solid_infill_flow_ratio bilateral anti-plowing window
            for (src_lbl, raw_bf_val) in [
                ("project_settings", ps.get("bottom_solid_infill_flow_ratio")),
                (
                    "process_settings_1",
                    proc_snap.and_then(|p| p.get("bottom_solid_infill_flow_ratio")),
                ),
            ] {
                if let Some(v_raw) = raw_bf_val {
                    let parts = as_list_exact(Some(v_raw));
                    let nums: Vec<Option<f64>> = parts.iter().map(|s| parse_float_str(s)).collect();
                    if nums.is_empty() || nums.iter().any(Option::is_none) {
                        failures.push(format!(
                            "NOZ-02: {src_lbl}.bottom_solid_infill_flow_ratio={parts:?} 非法"
                        ));
                    } else {
                        let vals: Vec<f64> = nums.into_iter().flatten().collect();
                        let mn = vals.iter().copied().fold(f64::INFINITY, f64::min);
                        let mx = vals.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                        if mn < 0.92 - 1e-6 || mx > 1.05 + 1e-6 {
                            failures.push(format!(
                                "NOZ-02: {src_lbl}.bottom_solid_infill_flow_ratio={vals:?} 越出底层防铲料双边窗 [0.92, 1.05] (过高与首层流量叠乘必致刮料粘热端)"
                            ));
                        }
                        for &si in &used_slot_indices_list {
                            let ex = filament_slots[si].slot_index;
                            if let Some(fc) = slot_flow_nums
                                .get(&ex)
                                .and_then(|v| v.iter().copied().reduce(f64::max))
                            {
                                let eff_ilf_cap = (if slot_stickiness_by_idx.get(&ex).copied()
                                    == Some(MetalStickiness::High)
                                {
                                    1.050
                                } else {
                                    1.070
                                }) + plate_prof.textured_cap_bonus;
                                if fc * g_k1 * mx > eff_ilf_cap + 0.015 + 1e-6 {
                                    failures.push(format!(
                                        "NOZ-02: 槽{ex} 底层叠乘流量 {fc:.3}×k1({g_k1:.3})×bottom_flow({mx:.3})={:.4} > 防铲料上限 {:.3} (首层+底面双重过挤必粘热端)",
                                        fc * g_k1 * mx,
                                        eff_ilf_cap + 0.015
                                    ));
                                }
                            }
                        }
                    }
                }
            }

            // NOZ-02c: retract_lift_below silent Z-hop shutoff guard on ALL sticky slots (incl. spare AMS slots)
            let max_model_z_mm = ctx
                .object_bed_meshes
                .values()
                .filter_map(|m| m.bbox().map(|(_, mx)| mx[2]))
                .fold(0.0_f64, f64::max);
            if max_model_z_mm > 2.0 {
                for &si in &all_defined_slot_indices {
                    let sl = &filament_slots[si];
                    let ex = sl.slot_index;
                    if slot_stickiness_by_idx.get(&ex).copied() != Some(MetalStickiness::High) {
                        continue;
                    }
                    let spare_lbl = if sl.used_by_plates.is_empty() {
                        " [spare_slot]"
                    } else {
                        ""
                    };
                    let idx0 = ex - 1;
                    let eff_rlb_vals = resolve_slot_variant_effective(
                        ps,
                        "filament_retract_lift_below",
                        "retract_lift_below",
                        idx0,
                        n_fil,
                    );
                    for raw_v in &eff_rlb_vals {
                        if let Some(rlb_mm) = parse_float_str(raw_v)
                            && rlb_mm > 1e-6
                            && rlb_mm < max_model_z_mm - 0.50
                        {
                            failures.push(format!(
                                "NOZ-02: 槽{ex}{spare_lbl} ({}) retract_lift_below={rlb_mm:.2} mm < 模型顶高 {max_model_z_mm:.2} mm (高于 {rlb_mm:.2} mm 处 Z-hop 将静默关闭导致喷嘴贴面刮料粘热端, 请设 '0' 或 >= 249)",
                                sl.filament_type
                            ));
                            break;
                        }
                    }
                }
            }

            // NOZ-02d: sticky-material nozzle wipe mandatory guard across ALL defined slots (incl. spare AMS slots)
            for &si in &all_defined_slot_indices {
                let sl = &filament_slots[si];
                let ex = sl.slot_index;
                if slot_stickiness_by_idx.get(&ex).copied() != Some(MetalStickiness::High) {
                    continue;
                }
                let spare_lbl = if sl.used_by_plates.is_empty() {
                    " [spare_slot]"
                } else {
                    ""
                };
                let idx0 = ex - 1;
                let eff_wipe_vals =
                    resolve_slot_variant_effective(ps, "filament_wipe", "wipe", idx0, n_fil);
                if eff_wipe_vals.is_empty() || eff_wipe_vals.iter().any(|v| !is_true_flag_str(v)) {
                    failures.push(format!(
                        "NOZ-02: 槽{ex}{spare_lbl} ({}) 高粘附料未开启回抽擦料 wipe={eff_wipe_vals:?} (喷嘴末端残珠易挂壁积聚在热端上, 请设 wipe='1')",
                        sl.filament_type
                    ));
                }
                let eff_wd_vals = resolve_slot_variant_effective(
                    ps,
                    "filament_wipe_distance",
                    "wipe_distance",
                    idx0,
                    n_fil,
                );
                if eff_wd_vals.is_empty()
                    || eff_wd_vals
                        .iter()
                        .any(|v| parse_float_str(v).is_none_or(|x| x <= 0.10))
                {
                    failures.push(format!(
                        "NOZ-02: 槽{ex}{spare_lbl} ({}) 高粘附料有效擦料距离 wipe_distance={eff_wd_vals:?} <= 0.10 mm (请设 1.0–2.0 mm 防热端挂珠)",
                        sl.filament_type
                    ));
                }

                // NOZ-02e: retract_lift_above <= 0.40 mm & retraction_minimum_travel <= 0.80 mm
                let eff_rla_vals = resolve_slot_variant_effective(
                    ps,
                    "filament_retract_lift_above",
                    "retract_lift_above",
                    idx0,
                    n_fil,
                );
                if eff_rla_vals
                    .iter()
                    .any(|v| parse_float_str(v).is_some_and(|x| x > 0.40 + 1e-6))
                {
                    failures.push(format!(
                        "NOZ-02e: 槽{ex}{spare_lbl} ({}) 高粘附料有效 retract_lift_above={eff_rla_vals:?} > 0.40 mm (低空段将跳过 Z-hop 擦刮粘料)",
                        sl.filament_type
                    ));
                }
                let eff_rmt_vals = resolve_slot_variant_effective(
                    ps,
                    "filament_retraction_minimum_travel",
                    "retraction_minimum_travel",
                    idx0,
                    n_fil,
                );
                if eff_rmt_vals
                    .iter()
                    .any(|v| parse_float_str(v).is_none_or(|x| x > 0.80 + 1e-6))
                {
                    failures.push(format!(
                        "NOZ-02e: 槽{ex}{spare_lbl} ({}) 高粘附料有效 retraction_minimum_travel={eff_rmt_vals:?} > 0.80 mm (短距空移跳过回抽与抬升易拖刮积料)",
                        sl.filament_type
                    ));
                }
            }

            // STR-08: Nominal-layer (H >= 0.45*D_n) line-width weld-neck floor
            if pol.enforce_structural_slicing_strength && g_lh >= 0.45 * noz_d - 1e-6 {
                let min_iw_weld = round_n(1.00 * noz_d, 3);
                let min_ow_sol_weld = round_n(0.95 * noz_d, 3);
                if let Some(iw) = g_iw
                    && iw < min_iw_weld - 1e-6
                {
                    failures.push(format!(
                        "STR-08: 全局常规层 (H={g_lh:.2} mm) inner_wall_line_width={iw:.2} mm < 焊颈下限 {min_iw_weld:.2} mm (走线间与层间平焊颈过窄削弱强度)"
                    ));
                }
                if let Some(ow) = g_ow
                    && ow < min_ow_sol_weld - 1e-6
                {
                    failures.push(format!(
                        "STR-08: 全局常规层 (H={g_lh:.2} mm) outer_wall_line_width={ow:.2} mm < 焊颈下限 {min_ow_sol_weld:.2} mm"
                    ));
                }
                if let Some(sol) = g_sol
                    && sol < min_ow_sol_weld - 1e-6
                {
                    failures.push(format!(
                        "STR-08: 全局常规层 (H={g_lh:.2} mm) internal_solid_infill_line_width={sol:.2} mm < 焊颈下限 {min_ow_sol_weld:.2} mm"
                    ));
                }
            }
        }

        // LCR range anti-buildup + VLH-CF-MIN-01 / VLH-SQZ-01 / VLH-W-01 / SCARF-VLH-01 / VLH-BUF-01 / BRG-DWELL-01 / VLH-STEP-01
        for (&bidx_k, rlist) in &lcr_obj_ranges {
            let mapped_oid = build_idx_to_oid_str.get(&bidx_k);
            let ometa = mapped_oid
                .and_then(|oid| obj_id_to_meta.get(oid))
                .unwrap_or(&empty_meta);
            let base_exts: BTreeSet<usize> = mapped_oid
                .and_then(|oid| obj_to_extruders.get(oid))
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or_else(|| {
                    used_slot_indices_list
                        .iter()
                        .map(|&i| filament_slots[i].slot_index)
                        .collect()
                });
            for ropts in rlist {
                let rlh = ropts
                    .get("layer_height")
                    .and_then(|s| parse_float_str(s))
                    .unwrap_or(g_lh);
                let exts: BTreeSet<usize> = ropts
                    .get("extruder")
                    .and_then(|s| parse_float_str(s))
                    .map(|v| v.round() as i64)
                    .filter(|&v| v >= 1)
                    .map(|v| [v as usize].into_iter().collect())
                    .unwrap_or_else(|| base_exts.clone());

                if [
                    "infill_wall_overlap",
                    "wall_loops",
                    "sparse_infill_line_width",
                    "inner_wall_line_width",
                    "internal_solid_infill_line_width",
                ]
                .iter()
                .any(|k| ropts.contains_key(*k))
                {
                    let r_ov = if let Some(s) = ropts.get("infill_wall_overlap") {
                        match parse_percent_strict_str(Some(s)) {
                            Ok(v) => Some(v),
                            Err(e) => {
                                failures.push(format!(
                                    "layer_config_ranges object[{bidx_k}]: infill_wall_overlap {e}"
                                ));
                                None
                            }
                        }
                    } else if let Some(s) = ometa.get("infill_wall_overlap") {
                        parse_percent_strict_str(Some(s)).ok()
                    } else {
                        g_ov_pct
                    };
                    let r_wl = ropts
                        .get("wall_loops")
                        .and_then(|s| parse_float_str(s))
                        .or_else(|| ometa.get("wall_loops").and_then(|s| parse_float_str(s)))
                        .filter(|&v| v >= 1.0)
                        .map(|v| v.round() as usize)
                        .unwrap_or(g_wl);
                    let r_sp = ropts
                        .get("sparse_infill_line_width")
                        .and_then(|s| parse_float_str(s))
                        .or(g_sp);
                    let r_iw = ropts
                        .get("inner_wall_line_width")
                        .and_then(|s| parse_float_str(s));
                    let r_sol = ropts
                        .get("internal_solid_infill_line_width")
                        .and_then(|s| parse_float_str(s));
                    for &ex in &exts {
                        let Some(sl) = filament_slots.get(ex - 1) else {
                            continue;
                        };
                        let mkey =
                            resolve_slot_bridge_material_key(&sl.filament_type, &sl.filament_name);
                        if let Ok(rbudget) = solve_anti_buildup_process_budget(
                            &mkey,
                            noz_d,
                            g_lh.max(rlh),
                            Some(g_lh.min(rlh)),
                            r_wl,
                            None,
                            0.65,
                            None,
                            plate_prof.plate_id,
                            None,
                        ) {
                            if let Some(ov) = r_ov {
                                if ov > rbudget.max_infill_wall_overlap_pct as f64 + 1e-6 {
                                    failures.push(format!(
                                        "layer_config_ranges object[{bidx_k}] (H={rlh} mm, wl={r_wl}, 槽{ex} {}): 区间 infill_wall_overlap={ov}% > 防积料上限 {}%",
                                        sl.filament_type, rbudget.max_infill_wall_overlap_pct
                                    ));
                                }
                                if let Some(sp) = r_sp {
                                    let r_pen = (ov / 100.0) * sp;
                                    if r_pen > rbudget.max_overlap_penetration_mm + 1e-6 {
                                        failures.push(format!(
                                            "layer_config_ranges object[{bidx_k}] (H={rlh} mm): 区间交界穿透 Δ_ov={r_pen:.4} mm > 上限 {:.4} mm",
                                            rbudget.max_overlap_penetration_mm
                                        ));
                                    }
                                }
                            }
                            if let Some(iw) = r_iw
                                && iw > rbudget.max_inner_wall_line_width_mm + 1e-6
                            {
                                failures.push(format!(
                                    "layer_config_ranges object[{bidx_k}] (H={rlh} mm, 槽{ex}): 区间 inner_wall_line_width={iw} mm > 防积料上限 {} mm",
                                    rbudget.max_inner_wall_line_width_mm
                                ));
                            }
                            if ropts.contains_key("sparse_infill_line_width")
                                && let Some(sp) = r_sp
                                && sp > rbudget.max_sparse_infill_line_width_mm + 1e-6
                            {
                                failures.push(format!(
                                    "layer_config_ranges object[{bidx_k}] (H={rlh} mm, 槽{ex}): 区间 sparse_infill_line_width={sp} mm > 防积料上限 {} mm",
                                    rbudget.max_sparse_infill_line_width_mm
                                ));
                            }
                            if let Some(sol) = r_sol
                                && sol > rbudget.max_internal_solid_infill_line_width_mm + 1e-6
                            {
                                failures.push(format!(
                                    "layer_config_ranges object[{bidx_k}] (H={rlh} mm, 槽{ex}): 区间 internal_solid_infill_line_width={sol} mm > 防积料上限 {} mm",
                                    rbudget.max_internal_solid_infill_line_width_mm
                                ));
                            }
                        }
                    }
                }
                if let Some(rk1_s) = ropts.get("initial_layer_flow_ratio") {
                    let rk1 = parse_float_str(rk1_s);
                    if rk1.is_none_or(|v| v > 1.045 + plate_prof.textured_cap_bonus + 1e-6) {
                        failures.push(format!(
                            "layer_config_ranges object[{bidx_k}]: 区间覆写 initial_layer_flow_ratio={rk1_s:?} 超限或非法"
                        ));
                    }
                }

                // PF-20261221-0863965D VLH gates
                let r_min_z = ropts.get("__min_z__").and_then(|s| parse_float_str(s));
                let r_max_z = ropts.get("__max_z__").and_then(|s| parse_float_str(s));
                let h_init_g = ometa
                    .get("initial_layer_print_height")
                    .and_then(|s| parse_float_str(s))
                    .or_else(|| parse_float_val(ps.get("initial_layer_print_height")))
                    .unwrap_or(g_lh);
                let k1_g = ometa
                    .get("initial_layer_flow_ratio")
                    .and_then(|s| parse_float_str(s))
                    .or_else(|| parse_float_val(ps.get("initial_layer_flow_ratio")))
                    .unwrap_or(1.0);
                let rwl_chk = ropts
                    .get("wall_loops")
                    .and_then(|s| parse_float_str(s))
                    .or_else(|| ometa.get("wall_loops").and_then(|s| parse_float_str(s)))
                    .filter(|&v| v >= 1.0)
                    .map(|v| v.round() as usize)
                    .unwrap_or(g_wl);

                let resolve_eff_speed = |key_name: &str| -> (Option<f64>, bool) {
                    let (vals, explicit): (Vec<f64>, bool) = if let Some(s) = ropts.get(key_name) {
                        (
                            s.split(',')
                                .filter_map(parse_float_str)
                                .filter(|&v| v > 0.0)
                                .collect(),
                            true,
                        )
                    } else if let Some(s) = ometa.get(key_name) {
                        (
                            s.split(',')
                                .filter_map(parse_float_str)
                                .filter(|&v| v > 0.0)
                                .collect(),
                            true,
                        )
                    } else {
                        (
                            as_list_exact(ps.get(key_name))
                                .iter()
                                .flat_map(|x| {
                                    x.split(',').filter_map(parse_float_str).collect::<Vec<_>>()
                                })
                                .filter(|&v| v > 0.0)
                                .collect(),
                            false,
                        )
                    };
                    if explicit && vals.is_empty() {
                        return (None, true);
                    }
                    (vals.into_iter().reduce(f64::max), false)
                };

                let resolve_eff_width = |key_name: &str| -> (Option<f64>, bool) {
                    if let Some(s) = ropts.get(key_name) {
                        return match parse_float_str(s) {
                            Some(v) if v > 0.0 => (Some(v), false),
                            _ => (None, true),
                        };
                    }
                    if let Some(s) = ometa.get(key_name) {
                        return match parse_float_str(s) {
                            Some(v) if v > 0.0 => (Some(v), false),
                            _ => (None, true),
                        };
                    }
                    let v = parse_float_val(ps.get(key_name)).filter(|&x| x > 0.0);
                    (v, false)
                };

                let is_thin_vlh_rng =
                    rlh >= 0.06 && rlh <= VLH_THIN_LAYER_MAX_H_NOZZLE_RATIO * noz_d + 1e-6;
                let base_h_for_sqz = ometa
                    .get("layer_height")
                    .and_then(|s| parse_float_str(s))
                    .unwrap_or(g_lh);
                let is_below_base_vlh = rlh >= 0.06 && rlh < base_h_for_sqz - 0.004;
                let is_locked_brg_rng = ropts.contains_key("bridge_speed")
                    || ropts.contains_key("bridge_flow")
                    || ropts.contains_key("thick_bridges");
                // VLH-ZMAX-01: forbid LCR overshoot above bed-aligned mesh z_max + 0.15 mm and sub-layer slivers
                let obj_mesh_zmax = mapped_oid
                    .and_then(|s| s.parse::<i64>().ok())
                    .and_then(|oid_i| ctx.object_bed_meshes.get(&oid_i))
                    .and_then(|m| m.bbox().map(|(_, mx)| mx[2]))
                    .or_else(|| {
                        interop_rep
                            .as_ref()
                            .and_then(|ir| ir.item_bboxes_mm.get(bidx_k.saturating_sub(1)))
                            .map(|(_, dims)| dims[2])
                            .filter(|&z| z > 0.0)
                    });
                if let (Some(mz), Some(xz)) = (r_min_z, r_max_z) {
                    if let Some(zmax_m) = obj_mesh_zmax
                        && xz > zmax_m + 0.15 + 1e-6
                    {
                        failures.push(format!(
                            "VLH-ZMAX-01: layer_config_ranges object[{bidx_k}] [{mz:.2}..{xz:.2}] mm 越出对象实际床高 z_max={zmax_m:.2} mm (+0.15 mm 容差)"
                        ));
                    }
                    if !is_locked_brg_rng && (xz - mz) < 1.8 * rlh - 1e-4 {
                        failures.push(format!(
                            "VLH-ZMAX-01: layer_config_ranges object[{bidx_k}] [{mz:.2}..{xz:.2}] mm (H={rlh:.2} mm) 区间厚度 {:.2} mm < 1.8×H ({:.2} mm) 亚层薄片",
                            xz - mz,
                            1.8 * rlh
                        ));
                    }
                }
                for &ex in &exts {
                    let Some(sl) = filament_slots.get(ex - 1) else {
                        continue;
                    };
                    let mat_k =
                        resolve_slot_bridge_material_key(&sl.filament_type, &sl.filament_name);
                    let stick_k = classify_material_metal_stickiness(&mat_k);
                    let is_cf_k = sl.filament_type.to_uppercase().contains("CF")
                        || sl.filament_name.to_uppercase().contains("CF")
                        || get_material_profile(&mat_k)
                            .map(|m| m.fiber_volume_fraction > 0.0)
                            .unwrap_or(false);
                    if let Ok(h_min_safe_k) = calc_vlh_min_safe_layer_height_mm(&mat_k, noz_d)
                        && rlh < h_min_safe_k - 1e-6
                    {
                        failures.push(format!(
                            "layer_config_ranges object[{bidx_k}] (H={rlh} mm, 槽{ex} {}): 层高低于喷嘴 D_n={noz_d} mm 下该材质最低安全层高 {h_min_safe_k} mm ({}) (VLH-CF-MIN-01 拦截)",
                            sl.filament_type,
                            if is_cf_k {
                                "短切纤维易卡滞与超压铲料"
                            } else {
                                "低于稳态挤出下限"
                            }
                        ));
                    }
                    // Continuous VLH-SQZ-01: enforce gamma_max and monotonic V_f(H) <= V_base,f for ALL H < base_h
                    if is_below_base_vlh {
                        for (skey, feat_k) in [
                            ("inner_wall_speed", "inner_wall"),
                            ("internal_solid_infill_speed", "internal_solid"),
                            ("sparse_infill_speed", "sparse_infill"),
                            ("outer_wall_speed", "outer_wall"),
                            ("gap_infill_speed", "gap_infill"),
                        ] {
                            let (eff_v, v_bad) = resolve_eff_speed(skey);
                            if v_bad {
                                failures.push(format!(
                                    "layer_config_ranges object[{bidx_k}] (H={rlh} mm): {skey} 值非法/非有限 (VLH-SQZ-01 fail-closed)"
                                ));
                                continue;
                            }
                            if let Ok(Some(v_cap)) =
                                calc_vlh_squeeze_speed_cap(&mat_k, rlh, noz_d, feat_k)
                                && let Some(ev) = eff_v
                                && ev > v_cap + 1.5
                            {
                                failures.push(format!(
                                    "layer_config_ranges object[{bidx_k}] (H={rlh} mm, 槽{ex} {}): {skey}={ev} mm/s > 连续挤压润滑上限 {v_cap} mm/s (γ̇={:.0} s⁻¹, 易诱发喷嘴平底铲料积料) (VLH-SQZ-01 拦截)",
                                    sl.filament_type,
                                    ev / rlh
                                ));
                            }
                            // Monotonic envelope: internal features must never exceed base-layer speed
                            if feat_k != "outer_wall"
                                && let Some(ev) = eff_v
                            {
                                let base_v_opt = ometa
                                    .get(skey)
                                    .and_then(|s| {
                                        s.split(',').filter_map(parse_float_str).reduce(f64::max)
                                    })
                                    .or_else(|| {
                                        as_list_exact(ps.get(skey))
                                            .iter()
                                            .flat_map(|x| {
                                                x.split(',')
                                                    .filter_map(parse_float_str)
                                                    .collect::<Vec<_>>()
                                            })
                                            .reduce(f64::max)
                                    });
                                if let Some(bv) = base_v_opt
                                    && bv > 0.0
                                    && ev > bv + 1.5
                                {
                                    failures.push(format!(
                                        "layer_config_ranges object[{bidx_k}] (H={rlh} mm, 槽{ex} {}): {skey}={ev} mm/s 反超基准层速度 {bv} mm/s (VLH-SQZ-01 单调包络拦截)",
                                        sl.filament_type
                                    ));
                                }
                            }
                        }
                    }
                    if is_thin_vlh_rng {
                        if matches!(stick_k, MetalStickiness::High | MetalStickiness::Medium)
                            && let Ok(w_caps) = calc_vlh_thin_layer_widths(
                                &mat_k,
                                rlh,
                                noz_d,
                                round_n(1.125 * noz_d, 3),
                                round_n(1.25 * noz_d, 3),
                                round_n(1.125 * noz_d, 3),
                                round_n(1.125 * noz_d, 3),
                            )
                        {
                            for wkey in [
                                "outer_wall_line_width",
                                "inner_wall_line_width",
                                "internal_solid_infill_line_width",
                                "sparse_infill_line_width",
                            ] {
                                let (eff_w, w_bad) = resolve_eff_width(wkey);
                                if w_bad {
                                    failures.push(format!(
                                        "layer_config_ranges object[{bidx_k}] (H={rlh} mm): {wkey} 值非法/非有限 (VLH-W-01 fail-closed)"
                                    ));
                                    continue;
                                }
                                if let (Some(ew), Some(&w_lim)) = (eff_w, w_caps.get(wkey))
                                    && ew > w_lim + 0.015
                                {
                                    failures.push(format!(
                                        "layer_config_ranges object[{bidx_k}] (H={rlh} mm, 槽{ex} {}): {wkey}={ew} mm (W/H={:.2}) > {stick_k:?}粘附薄层上限 {w_lim} mm (易致喷嘴平底外缘侧挤挂料) (VLH-W-01 拦截)",
                                        sl.filament_type,
                                        ew / rlh
                                    ));
                                }
                            }
                        }
                        if stick_k == MetalStickiness::High && pol.enforce_scarf_seam_quality {
                            let eff_inner_scarf = ropts
                                .get("seam_slope_inner_walls")
                                .cloned()
                                .or_else(|| ometa.get("seam_slope_inner_walls").cloned())
                                .unwrap_or_else(|| {
                                    ps.get("seam_slope_inner_walls")
                                        .map(value_to_trimmed_string)
                                        .unwrap_or_else(|| "0".to_string())
                                });
                            if rwl_chk >= 2 && is_true_flag_str(&eff_inner_scarf) {
                                failures.push(format!(
                                    "layer_config_ranges object[{bidx_k}] (H={rlh} mm, 槽{ex} {}): 高粘附薄层未关闭 seam_slope_inner_walls='0', 不可见内墙斜接缝高速微米刨削极易堆料 (SCARF-VLH-01 拦截)",
                                    sl.filament_type
                                ));
                            }
                            let sh_raw = ropts
                                .get("seam_slope_start_height")
                                .cloned()
                                .or_else(|| ometa.get("seam_slope_start_height").cloned())
                                .unwrap_or_else(|| {
                                    ps.get("seam_slope_start_height")
                                        .map(value_to_trimmed_string)
                                        .unwrap_or_default()
                                });
                            let sh_pct = parse_strict_pct_opt(Some(&sh_raw));
                            let h0_min_um = if is_cf_k {
                                VLH_SCARF_MIN_CLEARANCE_CF_UM
                            } else {
                                VLH_SCARF_MIN_CLEARANCE_NEAT_UM
                            };
                            if !sh_raw.is_empty() && sh_pct.is_none() {
                                failures.push(format!(
                                    "layer_config_ranges object[{bidx_k}] (H={rlh} mm): seam_slope_start_height={sh_raw:?} 格式非法 (SCARF-VLH-01 fail-closed)"
                                ));
                            } else if let Some(pct) = sh_pct {
                                let h0_actual_um = (pct / 100.0) * rlh * 1000.0;
                                if h0_actual_um < h0_min_um - 0.5 {
                                    failures.push(format!(
                                        "layer_config_ranges object[{bidx_k}] (H={rlh} mm, 槽{ex} {}): 斜接缝起步阶高 {sh_raw:?} 对应绝对清隙 {h0_actual_um:.1} μm < 下限 {h0_min_um} μm (请在薄层 LCR 显式设置 seam_slope_start_height>={}%) (SCARF-VLH-01 拦截)",
                                        sl.filament_type,
                                        (h0_min_um / (rlh * 10.0)).ceil() as i64
                                    ));
                                }
                                if pol.enforce_cf_scarf_precision && is_cf_k {
                                    let eff_steps = ropts
                                        .get("seam_slope_steps")
                                        .and_then(|s| parse_float_str(s))
                                        .or_else(|| {
                                            ometa
                                                .get("seam_slope_steps")
                                                .and_then(|s| parse_float_str(s))
                                        })
                                        .or_else(|| parse_float_val(ps.get("seam_slope_steps")))
                                        .unwrap_or(15.0)
                                        .max(1.0);
                                    let dz_step_um =
                                        rlh * (1.0 - pct / 100.0).max(0.1) * 1000.0 / eff_steps;
                                    if dz_step_um < CF_SCARF_MIN_STEP_DZ_UM - 0.1 {
                                        failures.push(format!(
                                            "SC-12: layer_config_ranges object[{bidx_k}] (H={rlh} mm, 槽{ex} {}): 薄层斜接缝单步抬升 Δz={dz_step_um:.2} μm (steps={eff_steps:.0}, start={pct:.0}%) < 碳纤防刨碎下限 {CF_SCARF_MIN_STEP_DZ_UM} μm (请在该薄层 LCR 将 seam_slope_steps 降至 <= {})",
                                            sl.filament_type,
                                            ((rlh * (1.0 - pct / 100.0) * 1000.0) / 8.5).floor().clamp(8.0, 15.0) as i64
                                        ));
                                    }
                                }
                            }
                        }
                        if stick_k == MetalStickiness::High
                            && k1_g > 1.005
                            && let Some(mz) = r_min_z
                        {
                            let z_buf_min = h_init_g + 2.0 * g_lh - 0.02;
                            if mz < z_buf_min {
                                failures.push(format!(
                                    "layer_config_ranges object[{bidx_k}] (H={rlh} mm, min_z={mz} mm, 槽{ex} {}): 首层流量 k_first={k1_g:.3} > 1.005 时禁止在 Z < {:.2} mm 内零缓冲直切高粘附薄层 (易在 L2-L3 铲起首层溢料起种, 请用 >=0.16 mm 缓冲至 Z>=0.60 mm) (VLH-BUF-01 拦截)",
                                    sl.filament_type,
                                    z_buf_min + 0.02
                                ));
                            }
                        }
                    }

                    // BRG-DWELL-01: Do NOT skip ranges merely because `bridge_speed` is co-present;
                    // a range thicker than 1.5*H that throttles `internal_solid_infill_speed` below
                    // the thermal-penetration recovery floor slow-cooks the sealing layers.
                    if stick_k == MetalStickiness::High
                        && ropts.contains_key("internal_solid_infill_speed")
                        && let (Some(mz), Some(xz)) = (r_min_z, r_max_z)
                        && (xz - mz) > 1.5 * rlh + 1e-6
                    {
                        let (rec_w, _) = resolve_eff_width("internal_solid_infill_line_width");
                        let (rec_v, _) = resolve_eff_speed("internal_solid_infill_speed");
                        if let (Some(rw), Some(rv)) = (rec_w, rec_v)
                            && rw >= 0.42
                            && let Ok(v_dwell) =
                                calc_post_bridge_dwell_recovery_speed(&mat_k, rlh, noz_d, 0.36)
                            && rv < v_dwell - 0.5
                        {
                            failures.push(format!(
                                "layer_config_ranges object[{bidx_k}] [{mz}..{xz}] (W={rw} mm, 槽{ex} {}): 桥后恢复封顶层仍以 {rv} mm/s 长滞留慢烤 (< 热穿透下限 {v_dwell} mm/s 易软化粘料), 请按热穿透方程阶梯提速至 >= {v_dwell} mm/s (BRG-DWELL-01 拦截)",
                                sl.filament_type
                            ));
                        }
                    }
                }
            }

            // VLH-STEP-01
            let base_h_obj = ometa
                .get("layer_height")
                .and_then(|s| parse_float_str(s))
                .unwrap_or(g_lh);
            let mut z_sorted_ranges: Vec<(f64, f64, f64)> = rlist
                .iter()
                .map(|r| {
                    (
                        r.get("__min_z__")
                            .and_then(|s| parse_float_str(s))
                            .unwrap_or(0.0),
                        r.get("__max_z__")
                            .and_then(|s| parse_float_str(s))
                            .unwrap_or(0.0),
                        r.get("layer_height")
                            .and_then(|s| parse_float_str(s))
                            .unwrap_or(base_h_obj),
                    )
                })
                .collect();
            z_sorted_ranges.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.total_cmp(&b.1)));
            let mut prev_z_end = ometa
                .get("initial_layer_print_height")
                .and_then(|s| parse_float_str(s))
                .or_else(|| parse_float_val(ps.get("initial_layer_print_height")))
                .unwrap_or(base_h_obj);
            let mut prev_h = base_h_obj;
            for (rz0, rz1, rlh_cur) in z_sorted_ranges {
                if rz0 - prev_z_end > 0.15 {
                    let step_exit = prev_h.max(base_h_obj) / prev_h.min(base_h_obj).max(1e-9);
                    if step_exit > VLH_MAX_ADJACENT_STEP_RATIO + 1e-6 {
                        failures.push(format!(
                            "layer_config_ranges object[{bidx_k}] Z={prev_z_end} mm: 区间退出层高直接跳变 {prev_h}->{base_h_obj} mm (比值 {step_exit:.2}x > {VLH_MAX_ADJACENT_STEP_RATIO}x, 请在退出处插入过渡层高消除阶跃冲击) (VLH-STEP-01 拦截)"
                        ));
                    }
                    let step_enter = base_h_obj.max(rlh_cur) / base_h_obj.min(rlh_cur).max(1e-9);
                    if step_enter > VLH_MAX_ADJACENT_STEP_RATIO + 1e-6 {
                        failures.push(format!(
                            "layer_config_ranges object[{bidx_k}] Z={rz0} mm: 相邻层高直接跳变 {base_h_obj}->{rlh_cur} mm (比值 {step_enter:.2}x > {VLH_MAX_ADJACENT_STEP_RATIO}x, 请在中间插入过渡层高如 0.12 mm 消除粗糙度与流量冲击) (VLH-STEP-01 拦截)"
                        ));
                    }
                } else {
                    let step_r = prev_h.max(rlh_cur) / prev_h.min(rlh_cur).max(1e-9);
                    if step_r > VLH_MAX_ADJACENT_STEP_RATIO + 1e-6 {
                        failures.push(format!(
                            "layer_config_ranges object[{bidx_k}] Z={rz0} mm: 相邻层高直接跳变 {prev_h}->{rlh_cur} mm (比值 {step_r:.2}x > {VLH_MAX_ADJACENT_STEP_RATIO}x, 请在中间插入过渡层高如 0.12 mm 消除粗糙度与流量冲击) (VLH-STEP-01 拦截)"
                        ));
                    }
                }
                prev_z_end = prev_z_end.max(rz1);
                prev_h = rlh_cur;
            }
            let obj_z_max_step = interop_rep
                .as_ref()
                .and_then(|ir| ir.item_bboxes_mm.get(bidx_k.saturating_sub(1)))
                .map(|(_, dims)| dims[2])
                .filter(|&z| z > 0.0)
                .or_else(|| {
                    mapped_oid
                        .and_then(|s| s.parse::<i64>().ok())
                        .and_then(|oid_i| ctx.object_bed_meshes.get(&oid_i))
                        .and_then(|m| m.bbox().map(|(_, mx)| mx[2]))
                });
            if let Some(zmax) = obj_z_max_step
                && prev_z_end < zmax - 0.15
            {
                let step_tail = prev_h.max(base_h_obj) / prev_h.min(base_h_obj).max(1e-9);
                if step_tail > VLH_MAX_ADJACENT_STEP_RATIO + 1e-6 {
                    failures.push(format!(
                        "layer_config_ranges object[{bidx_k}] Z={prev_z_end} mm (顶高 {zmax:.2} mm): 尾段退出层高直接跳变 {prev_h}->{base_h_obj} mm (比值 {step_tail:.2}x > {VLH_MAX_ADJACENT_STEP_RATIO}x, 请补齐过渡区间直至顶高) (VLH-STEP-01 拦截)"
                    ));
                }
            }

            // VLH-CHURN-01 (Stage-1): non-monotonic high-frequency layer-height oscillation within 5.0 mm Z window
            {
                let non_brg_seq: Vec<(f64, f64)> = rlist
                    .iter()
                    .filter(|r| {
                        !(r.contains_key("bridge_speed")
                            || r.contains_key("bridge_flow")
                            || r.contains_key("thick_bridges"))
                    })
                    .filter_map(|r| {
                        let z0 = r.get("__min_z__").and_then(|s| parse_float_str(s))?;
                        let h = r
                            .get("layer_height")
                            .and_then(|s| parse_float_str(s))
                            .unwrap_or(base_h_obj);
                        Some((z0, h))
                    })
                    .collect();
                let mut churn_pts = non_brg_seq;
                churn_pts.sort_by(|a, b| a.0.total_cmp(&b.0));
                if churn_pts.len() >= 7 {
                    let mut churn_reported = false;
                    for i in 0..churn_pts.len() {
                        if churn_reported {
                            break;
                        }
                        let z_start = churn_pts[i].0;
                        let mut switches = 0usize;
                        let mut rev = 0usize;
                        let mut last_dir: i32 = 0;
                        let mut prev_h_w = churn_pts[i].1;
                        let mut z_end = z_start;
                        for &(zj, hj) in churn_pts.iter().skip(i + 1) {
                            if zj - z_start > 5.0 + 1e-6 {
                                break;
                            }
                            let dh = hj - prev_h_w;
                            if dh.abs() >= 0.008 {
                                switches += 1;
                                let dir = if dh > 0.0 { 1 } else { -1 };
                                if last_dir != 0 && dir != last_dir {
                                    rev += 1;
                                }
                                last_dir = dir;
                                prev_h_w = hj;
                                z_end = zj;
                            }
                        }
                        if switches >= 6 && rev >= 2 {
                            failures.push(format!(
                                "VLH-CHURN-01: layer_config_ranges object[{bidx_k}] Z=[{z_start:.2}..{z_end:.2}] mm (<=5 mm 窗内) 检出 {switches} 次层高往返震荡 (方向翻转 {rev} 次, 易引发连续压力失稳与表面振纹)"
                            ));
                            churn_reported = true;
                        }
                    }
                }
            }

            // VLH-SMOOTH-01 / VLH-SMOOTH-02: smooth variable layer height curve & coupled width/speed continuity
            if pol.enforce_vlh_curve_smoothing && !rlist.is_empty() {
                let smooth_ratio_lim = pol.max_vlh_smooth_step_ratio.clamp(1.08, 2.0);
                let smooth_delta_lim =
                    round_n(pol.max_vlh_smooth_step_delta_mm * (noz_d / 0.40), 4).max(0.015);
                let unlocked_delta_lim = round_n(0.030 * (noz_d / 0.40), 4).max(0.015);
                let fine_ceiling_h = round_n(0.205 * (noz_d / 0.40), 4);
                let g_v_ow_sm = as_list_exact(ps.get("outer_wall_speed"))
                    .first()
                    .and_then(|s| parse_float_str(s))
                    .unwrap_or(45.0);
                let base_v_ow_sm = ometa
                    .get("outer_wall_speed")
                    .and_then(|s| s.split(',').next().and_then(parse_float_str))
                    .unwrap_or(g_v_ow_sm);
                let base_w_ow_sm = ometa
                    .get("outer_wall_line_width")
                    .and_then(|s| parse_float_str(s))
                    .or(g_ow)
                    .unwrap_or(round_n(1.125 * noz_d, 3));

                let read_speed_key = |r: &BTreeMap<String, String>, k: &str, base_v: f64| -> f64 {
                    r.get(k)
                        .and_then(|s| s.split(',').next().and_then(parse_float_str))
                        .unwrap_or(base_v)
                };
                let base_v_iw_sm = ometa
                    .get("inner_wall_speed")
                    .and_then(|s| s.split(',').next().and_then(parse_float_str))
                    .or_else(|| {
                        as_list_exact(ps.get("inner_wall_speed"))
                            .first()
                            .and_then(|s| parse_float_str(s))
                    })
                    .unwrap_or(95.0);
                let base_v_sol_sm = ometa
                    .get("internal_solid_infill_speed")
                    .and_then(|s| s.split(',').next().and_then(parse_float_str))
                    .or_else(|| {
                        as_list_exact(ps.get("internal_solid_infill_speed"))
                            .first()
                            .and_then(|s| parse_float_str(s))
                    })
                    .unwrap_or(90.0);
                let base_v_sp_sm = ometa
                    .get("sparse_infill_speed")
                    .and_then(|s| s.split(',').next().and_then(parse_float_str))
                    .or_else(|| {
                        as_list_exact(ps.get("sparse_infill_speed"))
                            .first()
                            .and_then(|s| parse_float_str(s))
                    })
                    .unwrap_or(110.0);
                let base_v_gap_sm = ometa
                    .get("gap_infill_speed")
                    .and_then(|s| s.split(',').next().and_then(parse_float_str))
                    .or_else(|| {
                        as_list_exact(ps.get("gap_infill_speed"))
                            .first()
                            .and_then(|s| parse_float_str(s))
                    })
                    .unwrap_or(85.0);

                #[derive(Clone, Copy)]
                struct SmRangeItem {
                    z0: f64,
                    z1: f64,
                    lh: f64,
                    v_ow: f64,
                    w_ow: f64,
                    v_iw: f64,
                    v_sol: f64,
                    v_sp: f64,
                    v_gap: f64,
                    is_brg: bool,
                }
                let mut sm_ranges: Vec<SmRangeItem> = rlist
                    .iter()
                    .map(|r| {
                        let z0 = r
                            .get("__min_z__")
                            .and_then(|s| parse_float_str(s))
                            .unwrap_or(0.0);
                        let z1 = r
                            .get("__max_z__")
                            .and_then(|s| parse_float_str(s))
                            .unwrap_or(0.0);
                        let lh_r = r
                            .get("layer_height")
                            .and_then(|s| parse_float_str(s))
                            .unwrap_or(base_h_obj);
                        let v_ow_r = read_speed_key(r, "outer_wall_speed", base_v_ow_sm);
                        let w_ow_r = r
                            .get("outer_wall_line_width")
                            .and_then(|s| parse_float_str(s))
                            .unwrap_or(base_w_ow_sm);
                        let is_brg_lock = r.contains_key("bridge_speed")
                            || r.contains_key("bridge_flow")
                            || r.contains_key("thick_bridges")
                            || r.contains_key("sparse_infill_density");
                        SmRangeItem {
                            z0,
                            z1,
                            lh: lh_r,
                            v_ow: v_ow_r,
                            w_ow: w_ow_r,
                            v_iw: read_speed_key(r, "inner_wall_speed", base_v_iw_sm),
                            v_sol: read_speed_key(r, "internal_solid_infill_speed", base_v_sol_sm),
                            v_sp: read_speed_key(r, "sparse_infill_speed", base_v_sp_sm),
                            v_gap: read_speed_key(r, "gap_infill_speed", base_v_gap_sm),
                            is_brg: is_brg_lock,
                        }
                    })
                    .collect();
                sm_ranges.sort_by(|a, b| a.z0.total_cmp(&b.z0).then_with(|| a.z1.total_cmp(&b.z1)));

                let mut check_smooth_jump =
                    |z_at: f64,
                     a: SmRangeItem,
                     b: SmRangeItem,
                     is_locked_pair: bool,
                     kind: &str| {
                        let (h_a, h_b) = (a.lh, b.lh);
                        let sr = h_a.max(h_b) / h_a.min(h_b).max(1e-9);
                        let sd = (h_a - h_b).abs();
                        let is_unlocked_fine_interior =
                            !is_locked_pair && z_at > 0.65 && h_a.max(h_b) <= fine_ceiling_h + 1e-4;
                        let eff_delta_lim = if is_unlocked_fine_interior {
                            unlocked_delta_lim
                        } else {
                            smooth_delta_lim
                        };
                        if sr > smooth_ratio_lim + 1e-4 || sd > eff_delta_lim + 1e-4 {
                            let mut reasons = Vec::new();
                            if sr > smooth_ratio_lim + 1e-4 {
                                reasons.push(format!("比值 {sr:.2}x>{smooth_ratio_lim:.2}x"));
                            }
                            if sd > eff_delta_lim + 1e-4 {
                                reasons.push(format!("ΔH={sd:.3}>{eff_delta_lim:.3} mm"));
                            }
                            let reason_str = reasons.join(" 且 ");
                            failures.push(format!(
                            "VLH-SMOOTH-01: layer_config_ranges object[{bidx_k}] Z={z_at:.2} mm ({kind}): 层高未平滑直接阶跃 {h_a:.2}->{h_b:.2} mm ({reason_str}, 易产生明显色带分割与刮料, 请运行 `m3f solve vlh-smooth` 插入余弦平滑过渡层高)"
                        ));
                        }
                        let dv = (a.v_ow - b.v_ow).abs();
                        let dw = (a.w_ow - b.w_ow).abs();
                        let smooth_w_lim =
                            (VLH_SMOOTH_MAX_OW_WIDTH_STEP_MM * (noz_d / 0.40)).max(0.025);
                        if dv > VLH_SMOOTH_MAX_OW_SPEED_STEP_MM_S + 0.5 || dw > smooth_w_lim + 0.005
                        {
                            failures.push(format!(
                            "VLH-SMOOTH-02: layer_config_ranges object[{bidx_k}] Z={z_at:.2} mm ({kind}): 外墙速度/线宽突跳 V_ow={:.1}->{:.1} mm/s (Δ={dv:.1}), W_ow={:.3}->{:.3} mm (Δ={dw:.3}), 易致光泽断层与背压冲击刮料",
                            a.v_ow, b.v_ow, a.w_ow, b.w_ow
                        ));
                        }
                        // Check ALL 4 internal feature speeds continuity (|ΔV_iw/sol/gap| <= 22, |ΔV_sp| <= 25)
                        if !is_locked_pair {
                            for (lbl, va, vb, lim) in [
                                ("V_iw", a.v_iw, b.v_iw, 22.0),
                                ("V_sol", a.v_sol, b.v_sol, 22.0),
                                ("V_gap", a.v_gap, b.v_gap, 22.0),
                                ("V_sp", a.v_sp, b.v_sp, 25.0),
                            ] {
                                let d_int = (va - vb).abs();
                                if d_int > lim + 0.5 {
                                    failures.push(format!(
                                        "VLH-SMOOTH-02: layer_config_ranges object[{bidx_k}] Z={z_at:.2} mm ({kind}): 内部速度突跳 {lbl}={va:.1}->{vb:.1} mm/s (Δ={d_int:.1} > {lim:.0} mm/s)"
                                    ));
                                }
                            }
                        }
                    };

                let base_item = SmRangeItem {
                    z0: 0.0,
                    z1: 0.0,
                    lh: base_h_obj,
                    v_ow: base_v_ow_sm,
                    w_ow: base_w_ow_sm,
                    v_iw: base_v_iw_sm,
                    v_sol: base_v_sol_sm,
                    v_sp: base_v_sp_sm,
                    v_gap: base_v_gap_sm,
                    is_brg: false,
                };
                let mut sm_prev_z = ometa
                    .get("initial_layer_print_height")
                    .and_then(|s| parse_float_str(s))
                    .or_else(|| parse_float_val(ps.get("initial_layer_print_height")))
                    .unwrap_or(base_h_obj);
                let mut sm_prev = base_item;
                let mut sm_orphan_failures: Vec<String> = Vec::new();
                for (idx_sm, &cur_sm) in sm_ranges.iter().enumerate() {
                    let (rz0, rz1, rlh, rbrg) = (cur_sm.z0, cur_sm.z1, cur_sm.lh, cur_sm.is_brg);
                    if !rbrg
                        && rz0 >= 0.55
                        && (rz1 - rz0) < 1.35 * rlh
                        && base_h_obj - rlh >= unlocked_delta_lim - 1e-4
                    {
                        let left_h = if rz0 - sm_prev_z > 0.15 {
                            base_h_obj
                        } else {
                            sm_prev.lh
                        };
                        let right_h = sm_ranges
                            .get(idx_sm + 1)
                            .map(|nxt| {
                                if nxt.z0 - rz1 > 0.15 {
                                    base_h_obj
                                } else {
                                    nxt.lh
                                }
                            })
                            .unwrap_or(base_h_obj);
                        if left_h >= rlh + unlocked_delta_lim - 1e-4
                            && right_h >= rlh + unlocked_delta_lim - 1e-4
                        {
                            sm_orphan_failures.push(format!(
                                "VLH-SMOOTH-01: layer_config_ranges object[{bidx_k}] [{rz0:.2}..{rz1:.2}] mm (H={rlh:.2} mm): 检出孤立单层变层高碎片 (<1.35×H 且两侧均为粗层 {left_h:.2}/{right_h:.2} mm), 请移除冗余细层碎片或扩展为平滑过渡带"
                            ));
                        }
                    }
                    if rz0 - sm_prev_z > 0.15 {
                        if (sm_prev.lh - base_h_obj).abs() > 0.004 {
                            check_smooth_jump(
                                sm_prev_z,
                                sm_prev,
                                base_item,
                                sm_prev.is_brg,
                                "退出至基准层高",
                            );
                        }
                        if (base_h_obj - rlh).abs() > 0.004 {
                            check_smooth_jump(rz0, base_item, cur_sm, rbrg, "切入变层高");
                        }
                    } else if (sm_prev.lh - rlh).abs() > 0.004 {
                        check_smooth_jump(
                            rz0,
                            sm_prev,
                            cur_sm,
                            sm_prev.is_brg || rbrg,
                            "相邻区间切换",
                        );
                    }
                    sm_prev_z = sm_prev_z.max(rz1);
                    sm_prev = cur_sm;
                }
                if let Some(zmax) = obj_z_max_step
                    && sm_prev_z < zmax - 0.15
                    && (sm_prev.lh - base_h_obj).abs() > 0.004
                {
                    check_smooth_jump(
                        sm_prev_z,
                        sm_prev,
                        base_item,
                        sm_prev.is_brg,
                        "尾段回归基准",
                    );
                }
                failures.extend(sm_orphan_failures);
            }
        }

        // VLH-LHP-01: Reject uncoupled Metadata/layer_heights_profile.txt on high-stickiness objects
        if let Some(ref lhp_err) = ctx.lhp_parse_error {
            failures.push(format!(
                "VLH-LHP-01: layer_heights_profile.txt 解析失败: {lhp_err}"
            ));
        }
        for (&lhp_oid, knots) in &ctx.layer_heights_profiles {
            let mapped_oid = build_idx_to_oid_str.get(&lhp_oid);
            let obj_exts_lhp: BTreeSet<usize> = mapped_oid
                .and_then(|oid| obj_to_extruders.get(oid))
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or_else(|| {
                    all_defined_slot_indices
                        .iter()
                        .map(|&i| filament_slots[i].slot_index)
                        .collect()
                });
            let is_hs_lhp = obj_exts_lhp
                .iter()
                .any(|&ex| slot_stickiness_by_idx.get(&ex).copied() == Some(MetalStickiness::High));
            if !is_hs_lhp {
                continue;
            }
            let base_h_lhp = mapped_oid
                .and_then(|oid| obj_id_to_meta.get(oid))
                .and_then(|m| m.get("layer_height"))
                .and_then(|s| parse_float_str(s))
                .unwrap_or(g_lh);
            let lcr_for_obj = lcr_obj_ranges.get(&lhp_oid);
            for w in knots.windows(2) {
                let (z0, h0) = w[0];
                let (z1, h1) = w[1];
                let min_h_span = h0.min(h1);
                if min_h_span >= base_h_lhp - 0.015 || z1 - z0 < 0.05 {
                    continue;
                }
                let zm = 0.5 * (z0 + z1);
                let covered_by_coupled_lcr = lcr_for_obj.is_some_and(|rlist| {
                    rlist.iter().any(|r| {
                        let rz0 = r
                            .get("__min_z__")
                            .and_then(|s| parse_float_str(s))
                            .unwrap_or(0.0);
                        let rz1 = r
                            .get("__max_z__")
                            .and_then(|s| parse_float_str(s))
                            .unwrap_or(0.0);
                        if !(rz0 <= zm + 0.05 && rz1 >= zm - 0.05) {
                            return false;
                        }
                        let has_width = r.contains_key("outer_wall_line_width")
                            || r.contains_key("inner_wall_line_width");
                        let has_speed = r.contains_key("inner_wall_speed")
                            || r.contains_key("outer_wall_speed");
                        let lcr_h = r
                            .get("layer_height")
                            .and_then(|s| parse_float_str(s))
                            .unwrap_or(base_h_lhp);
                        has_width && has_speed && lcr_h <= min_h_span + 0.025
                    })
                });
                if !covered_by_coupled_lcr {
                    failures.push(format!(
                        "VLH-LHP-01: layer_heights_profile.txt object[{lhp_oid}] Z=[{z0:.2}..{z1:.2}] mm (min H={min_h_span:.3} mm < 基准 {base_h_lhp:.2} mm) 缺少同步耦合的 layer_config_ranges.xml 工艺包络 (线宽/速度钳位), 严禁孤立使用变层高样条"
                    ));
                    break;
                }
            }
        }

        // OHC-06 & WALL-PACK-01: Overhang speed/cooling coupling and Arachne wall packing guard
        {
            let g_wdc = parse_float_val(ps.get("wall_distribution_count")).unwrap_or(1.0);
            let g_narrow_solid = is_true_flag_val(ps.get("detect_narrow_internal_solid_infill"));
            let g_no_slow_arr = as_list_exact(ps.get("no_slow_down_for_cooling_on_outwalls"));
            let g_ov14_fbs = machine_variant_fallbacks(ps, "overhang_1_4_speed");
            for (oid_s, oname_g, ometa_g, exts_g) in &audit_targets {
                let is_hs_obj = exts_g.iter().any(|&ex| {
                    slot_stickiness_by_idx.get(&ex).copied() == Some(MetalStickiness::High)
                });
                if !is_hs_obj {
                    continue;
                }
                let eff_obj_lh_wp = ometa_g
                    .get("layer_height")
                    .and_then(|s| parse_float_str(s))
                    .unwrap_or(g_lh);
                let bidx_obj = build_idx_to_oid_str
                    .iter()
                    .find(|(_, v)| v.as_str() == oid_s.as_str())
                    .map(|(&k, _)| k);
                let has_thin_vlh_obj = eff_obj_lh_wp <= 0.14 + 1e-6
                    || bidx_obj
                        .and_then(|bk| lcr_obj_ranges.get(&bk))
                        .is_some_and(|rlist| {
                            rlist.iter().any(|r| {
                                r.get("layer_height")
                                    .and_then(|s| parse_float_str(s))
                                    .is_some_and(|h| (0.06..=0.14 + 1e-6).contains(&h))
                            })
                        });
                if has_thin_vlh_obj {
                    let eff_wdc = ometa_g
                        .get("wall_distribution_count")
                        .and_then(|s| parse_float_str(s))
                        .unwrap_or(g_wdc);
                    let eff_narrow = ometa_g
                        .get("detect_narrow_internal_solid_infill")
                        .map(|s| is_true_flag_str(s))
                        .unwrap_or(g_narrow_solid);
                    if eff_wdc > 1.0 + 1e-6 {
                        failures.push(format!(
                            "WALL-PACK-01: 高粘附薄层 VLH 对象 {oname_g:?} wall_distribution_count={eff_wdc:.0} > 1 (Arachne 2 圈联合膨胀将把 0.12 mm 外墙/内墙吹爆至 W/H>4.5, 请在对象级设为 1)"
                        ));
                    }
                    if eff_narrow {
                        failures.push(format!(
                            "WALL-PACK-01: 高粘附薄层 VLH 对象 {oname_g:?} 开启 detect_narrow_internal_solid_infill='1' (窄实心将在薄层吹宽至 0.65 mm / W/H>5.4, 请在对象级设为 0)"
                        ));
                    }
                }
                // Compute >30 deg overhang area from bed-aligned mesh for OHC-06
                if let Ok(oid_i) = oid_s.parse::<i64>()
                    && let Some(mesh) = ctx.object_bed_meshes.get(&oid_i)
                {
                    let mut ov_gt30 = 0.0_f64;
                    for &[i0, i1, i2] in &mesh.tris {
                        let p0 = mesh.verts[i0 as usize];
                        let p1 = mesh.verts[i1 as usize];
                        let p2 = mesh.verts[i2 as usize];
                        let ux = p1[0] - p0[0];
                        let uy = p1[1] - p0[1];
                        let uz = p1[2] - p0[2];
                        let vx = p2[0] - p0[0];
                        let vy = p2[1] - p0[1];
                        let vz = p2[2] - p0[2];
                        let cx_n = uy * vz - uz * vy;
                        let cy_n = uz * vx - ux * vz;
                        let cz_n = ux * vy - uy * vx;
                        let len = (cx_n * cx_n + cy_n * cy_n + cz_n * cz_n).sqrt();
                        if len > 1e-10 {
                            let nz = cz_n / len;
                            if nz < -0.50 && nz > -0.985 {
                                ov_gt30 += 0.5 * len;
                            }
                        }
                    }
                    if ov_gt30 >= 100.0 {
                        let eff_ov14_vals: Vec<f64> =
                            if let Some(s) = ometa_g.get("overhang_1_4_speed") {
                                s.split(',').filter_map(parse_float_str).collect()
                            } else {
                                g_ov14_fbs
                                    .iter()
                                    .filter_map(|s| parse_float_str(s))
                                    .collect()
                            };
                        if eff_ov14_vals.is_empty()
                            || eff_ov14_vals.iter().any(|&v| v <= 0.0 || v > 40.0 + 1e-6)
                        {
                            failures.push(format!(
                                "OHC-06: 高粘附/CF 大悬垂对象 {oname_g:?} (>30° 悬垂面积 {ov_gt30:.1} mm² >= 100 mm²) overhang_1_4_speed={eff_ov14_vals:?} 非法 (禁止设为 0 或 >40 mm/s, 建议 35 mm/s)"
                            ));
                        }
                        for &ex in exts_g {
                            let idx0 = ex.saturating_sub(1);
                            let slot_ns = g_no_slow_arr
                                .get(idx0)
                                .or_else(|| g_no_slow_arr.first())
                                .map(|s| is_true_flag_str(s))
                                .unwrap_or(false);
                            if slot_ns {
                                failures.push(format!(
                                    "OHC-06: 高粘附/CF 大悬垂对象 {oname_g:?} (>30° 悬垂面积 {ov_gt30:.1} mm²) 所在槽{ex} 开启了 no_slow_down_for_cooling_on_outwalls='1' (大悬垂件禁止关闭外墙冷却降速, 小件点缀槽可按槽隔离保留)"
                                ));
                            }
                        }
                    }
                }
            }
        }

        // Global/object thin-layer checks even when no LCR exists
        for (oid_s, oname_g, ometa_g, exts_g) in &audit_targets {
            let eff_obj_lh = ometa_g
                .get("layer_height")
                .and_then(|s| parse_float_str(s))
                .unwrap_or(g_lh);
            if !(0.04..=VLH_THIN_LAYER_MAX_H_NOZZLE_RATIO * noz_d + 1e-6).contains(&eff_obj_lh) {
                continue;
            }
            let owl_g = ometa_g
                .get("wall_loops")
                .and_then(|s| parse_float_str(s))
                .filter(|&v| v >= 1.0)
                .map(|v| v.round() as usize)
                .unwrap_or(g_wl);
            for &ex in exts_g {
                let Some(sl) = filament_slots.get(ex - 1) else {
                    continue;
                };
                let mat_k = resolve_slot_bridge_material_key(&sl.filament_type, &sl.filament_name);
                let stick_k = classify_material_metal_stickiness(&mat_k);
                if let Ok(h_min_k) = calc_vlh_min_safe_layer_height_mm(&mat_k, noz_d)
                    && eff_obj_lh < h_min_k - 1e-6
                {
                    failures.push(format!(
                        "对象 {oname_g:?} 全局/对象层高 H={eff_obj_lh} mm < {} 最低安全层高 {h_min_k} mm (VLH-CF-MIN-01 拦截)",
                        sl.filament_type
                    ));
                }
                for (skey, feat_k) in [
                    ("inner_wall_speed", "inner_wall"),
                    ("internal_solid_infill_speed", "internal_solid"),
                    ("sparse_infill_speed", "sparse_infill"),
                    ("outer_wall_speed", "outer_wall"),
                    ("gap_infill_speed", "gap_infill"),
                ] {
                    let explicit_s = ometa_g.contains_key(skey) || ps.contains_key(skey);
                    let s_vals: Vec<f64> = if let Some(s) = ometa_g.get(skey) {
                        s.split(',')
                            .filter_map(parse_float_str)
                            .filter(|&v| v > 0.0)
                            .collect()
                    } else {
                        as_list_exact(ps.get(skey))
                            .iter()
                            .flat_map(|x| {
                                x.split(',').filter_map(parse_float_str).collect::<Vec<_>>()
                            })
                            .filter(|&v| v > 0.0)
                            .collect()
                    };
                    if explicit_s && s_vals.is_empty() {
                        failures.push(format!(
                            "对象 {oname_g:?} 全局/对象薄层 (H={eff_obj_lh} mm): {skey} 非合法正数值 (VLH-SQZ-01 fail-closed)"
                        ));
                        continue;
                    }
                    if let (Some(eff_sv), Ok(Some(v_cap))) = (
                        s_vals.into_iter().reduce(f64::max),
                        calc_vlh_squeeze_speed_cap(&mat_k, eff_obj_lh, noz_d, feat_k),
                    ) && eff_sv > v_cap + 1.5
                    {
                        failures.push(format!(
                            "对象 {oname_g:?} 全局/对象薄层 (H={eff_obj_lh} mm, 槽{ex}): {skey}={eff_sv} mm/s > 薄层挤压上限 {v_cap} mm/s (VLH-SQZ-01 拦截)"
                        ));
                    }
                }
                if matches!(stick_k, MetalStickiness::High | MetalStickiness::Medium)
                    && let Ok(w_caps) = calc_vlh_thin_layer_widths(
                        &mat_k,
                        eff_obj_lh,
                        noz_d,
                        round_n(1.125 * noz_d, 3),
                        round_n(1.25 * noz_d, 3),
                        round_n(1.125 * noz_d, 3),
                        round_n(1.125 * noz_d, 3),
                    )
                {
                    for wkey in [
                        "outer_wall_line_width",
                        "inner_wall_line_width",
                        "internal_solid_infill_line_width",
                        "sparse_infill_line_width",
                    ] {
                        let explicit_w = ometa_g.contains_key(wkey) || ps.contains_key(wkey);
                        let eff_w = ometa_g
                            .get(wkey)
                            .and_then(|s| parse_float_str(s))
                            .or_else(|| parse_float_val(ps.get(wkey)));
                        if explicit_w && eff_w.is_none_or(|v| v <= 0.0) {
                            failures.push(format!(
                                "对象 {oname_g:?} 全局/对象薄层 (H={eff_obj_lh} mm): {wkey} 非合法正数值 (VLH-W-01 fail-closed)"
                            ));
                            continue;
                        }
                        if let (Some(ew), Some(&cap)) = (eff_w, w_caps.get(wkey))
                            && ew > cap + 0.015
                        {
                            failures.push(format!(
                                "对象 {oname_g:?} 全局/对象薄层 (H={eff_obj_lh} mm, 槽{ex}): {wkey}={ew} mm > 上限 {cap} mm (VLH-W-01 拦截)"
                            ));
                        }
                    }
                }
                if stick_k == MetalStickiness::High {
                    let k1_g_obj = ometa_g
                        .get("initial_layer_flow_ratio")
                        .and_then(|s| parse_float_str(s))
                        .or_else(|| parse_float_val(ps.get("initial_layer_flow_ratio")))
                        .unwrap_or(1.0);
                    let h1_g_obj = ometa_g
                        .get("initial_layer_print_height")
                        .and_then(|s| parse_float_str(s))
                        .or_else(|| parse_float_val(ps.get("initial_layer_print_height")))
                        .unwrap_or(0.20);
                    if k1_g_obj > 1.005 {
                        let z_buf_need = h1_g_obj + 2.0 * 0.20 - 0.02;
                        let mut has_buf_lcr = false;
                        for (&bk_buf, rl_buf) in &lcr_obj_ranges {
                            if !oid_s.is_empty()
                                && build_idx_to_oid_str.get(&bk_buf).map(String::as_str)
                                    != Some(oid_s.as_str())
                            {
                                continue;
                            }
                            for ro_buf in rl_buf {
                                let b0 = ro_buf
                                    .get("__min_z__")
                                    .and_then(|s| parse_float_str(s))
                                    .unwrap_or(0.0);
                                let b1 = ro_buf
                                    .get("__max_z__")
                                    .and_then(|s| parse_float_str(s))
                                    .unwrap_or(0.0);
                                let bh = ro_buf
                                    .get("layer_height")
                                    .and_then(|s| parse_float_str(s))
                                    .unwrap_or(0.0);
                                if b0 <= h1_g_obj + 0.05 && b1 >= z_buf_need && bh >= 0.16 - 1e-6 {
                                    has_buf_lcr = true;
                                    break;
                                }
                            }
                        }
                        if !has_buf_lcr {
                            failures.push(format!(
                                "对象 {oname_g:?} 全局/对象薄层 (H={eff_obj_lh} mm, 槽{ex} {}): 首层流量 k_first={k1_g_obj:.3} > 1.005 时全局直打高粘附薄层缺少底 2 层缓冲 (VLH-BUF-01 拦截)",
                                sl.filament_type
                            ));
                        }
                    }
                    let sc_iw_g = ometa_g
                        .get("seam_slope_inner_walls")
                        .cloned()
                        .unwrap_or_else(|| {
                            ps.get("seam_slope_inner_walls")
                                .map(value_to_trimmed_string)
                                .unwrap_or_else(|| "0".to_string())
                        });
                    if owl_g >= 2 && is_true_flag_str(&sc_iw_g) {
                        failures.push(format!(
                            "对象 {oname_g:?} 全局/对象薄层 (H={eff_obj_lh} mm, 槽{ex} {}): 高粘附薄层未关闭内墙斜接缝 seam_slope_inner_walls='0' (SCARF-VLH-01 拦截)",
                            sl.filament_type
                        ));
                    }
                    let sh_raw_g = ometa_g
                        .get("seam_slope_start_height")
                        .cloned()
                        .unwrap_or_else(|| {
                            ps.get("seam_slope_start_height")
                                .map(value_to_trimmed_string)
                                .unwrap_or_default()
                        });
                    let sh_pct_g = parse_strict_pct_opt(Some(&sh_raw_g));
                    let is_cf_g = sl.filament_type.to_uppercase().contains("CF")
                        || sl.filament_name.to_uppercase().contains("CF")
                        || sl.filament_type.to_uppercase().contains("GF");
                    let h0_min_g = if is_cf_g {
                        VLH_SCARF_MIN_CLEARANCE_CF_UM
                    } else {
                        VLH_SCARF_MIN_CLEARANCE_NEAT_UM
                    };
                    if !sh_raw_g.is_empty() && sh_pct_g.is_none() {
                        failures.push(format!(
                            "对象 {oname_g:?} 全局/对象薄层 (H={eff_obj_lh} mm): seam_slope_start_height={sh_raw_g:?} 格式非法 (SCARF-VLH-01 fail-closed)"
                        ));
                    } else if let Some(pct) = sh_pct_g {
                        let h0_act_g = (pct / 100.0) * eff_obj_lh * 1000.0;
                        if h0_act_g < h0_min_g - 0.5 {
                            failures.push(format!(
                                "对象 {oname_g:?} 全局/对象薄层 (H={eff_obj_lh} mm, 槽{ex} {}): 斜接缝起步阶高 {sh_raw_g:?} 对应绝对清隙 {h0_act_g:.1} μm < 下限 {h0_min_g} μm (SCARF-VLH-01 拦截)",
                                sl.filament_type
                            ));
                        }
                    }
                }
            }
        }

        if let Some(p) = proc_snap {
            for dc_key in [
                "infill_wall_overlap",
                "initial_layer_flow_ratio",
                "internal_solid_infill_line_width",
            ] {
                if let (Some(pv), Some(psv)) = (p.get(dc_key), ps.get(dc_key))
                    && value_to_trimmed_string(pv) != value_to_trimmed_string(psv)
                {
                    failures.push(format!(
                        "双载体分裂: project_settings.{dc_key}={psv} != process_settings_1.{dc_key}={pv}"
                    ));
                }
            }
        }
    }

    // 6d-4. Bridges & bridge_flow window
    if pol.forbid_thick_bridges {
        if is_true_flag_val(ps.get("thick_bridges")) {
            failures.push(
                "project_settings.thick_bridges='1' 违反禁厚桥门禁 (厚桥强拉 D_n 粗圆丝易压垮/撞击并破坏桥接流量耦合)"
                    .to_string(),
            );
        }
        if proc_snap.is_some_and(|p| is_true_flag_val(p.get("thick_bridges"))) {
            failures.push("process_settings_1.thick_bridges='1' 违反禁厚桥门禁".to_string());
        }
        for (oid_k, ometa) in &obj_id_to_meta {
            if ometa
                .get("thick_bridges")
                .is_some_and(|s| is_true_flag_str(s))
            {
                let nm = obj_id_to_name
                    .get(oid_k)
                    .map(String::as_str)
                    .unwrap_or(oid_k);
                failures.push(format!("对象 {nm:?}: thick_bridges='1' 违反禁厚桥门禁"));
            }
        }
        for (&bidx_k, rlist) in &lcr_obj_ranges {
            for ropts in rlist {
                if ropts
                    .get("thick_bridges")
                    .is_some_and(|s| is_true_flag_str(s))
                {
                    failures.push(format!(
                        "layer_config_ranges object[{bidx_k}]: 区间覆写 thick_bridges='1' 违反禁厚桥门禁"
                    ));
                }
            }
        }
    }

    if let Some(max_bs) = pol.max_bridge_speed_mm_s {
        let raw_bs_list = as_list_exact(ps.get("bridge_speed"));
        if let Some(p) = proc_snap
            && p.contains_key("bridge_speed")
            && ps.contains_key("bridge_speed")
            && as_list_exact(p.get("bridge_speed")) != raw_bs_list
        {
            failures.push(format!(
                "双载体分裂: project_settings.bridge_speed={raw_bs_list:?} != process_settings_1.bridge_speed={:?}",
                as_list_exact(p.get("bridge_speed"))
            ));
        }
        for (sidx, sv) in raw_bs_list.iter().enumerate() {
            if let Some(bv) = parse_float_str(sv)
                && bv > max_bs + 1e-6
            {
                failures.push(format!(
                    "project_settings.bridge_speed 槽{sidx}={bv} mm/s > 上限 {max_bs} mm/s (高速桥接易拉断下垂)"
                ));
            }
        }
        for (oid_k, ometa) in &obj_id_to_meta {
            if let Some(bs_s) = ometa.get("bridge_speed") {
                let nm = obj_id_to_name
                    .get(oid_k)
                    .map(String::as_str)
                    .unwrap_or(oid_k);
                for sv in bs_s.split(',') {
                    if let Some(bv) = parse_float_str(sv)
                        && bv > max_bs + 1e-6
                    {
                        failures.push(format!(
                            "对象 {nm:?}: bridge_speed={bv} mm/s > 上限 {max_bs} mm/s"
                        ));
                    }
                }
            }
        }
        for (&bidx_k, rlist) in &lcr_obj_ranges {
            for ropts in rlist {
                if let Some(bs_s) = ropts.get("bridge_speed") {
                    for sv in bs_s.split(',') {
                        if let Some(bv) = parse_float_str(sv)
                            && bv > max_bs + 1e-6
                        {
                            failures.push(format!(
                                "layer_config_ranges object[{bidx_k}]: bridge_speed={bv} mm/s > 上限 {max_bs} mm/s"
                            ));
                        }
                    }
                }
            }
        }
    }

    if pol.enforce_bridge_flow_window {
        if let Some(p) = proc_snap
            && let (Some(pv), Some(psv)) = (p.get("bridge_flow"), ps.get("bridge_flow"))
            && value_to_trimmed_string(pv) != value_to_trimmed_string(psv)
        {
            failures.push(format!(
                "双载体分裂: project_settings.bridge_flow={psv} != process_settings_1.bridge_flow={pv}"
            ));
        }
        let min_global_sol = round_n(1.00 * noz_d_brg, 4);
        let min_range_sol = round_n(0.80 * noz_d_brg, 4);
        let max_range_sol = round_n(1.125 * noz_d_brg, 4);
        if let Some(g_sol_brg) = parse_float_val(ps.get("internal_solid_infill_line_width"))
            && g_sol_brg < min_global_sol - 1e-6
        {
            failures.push(format!(
                "project_settings.internal_solid_infill_line_width={g_sol_brg} mm < {min_global_sol} mm (桥接窄线宽严禁泄漏至全局实心填充, 仅允许在 layer_config_ranges 桥接+封顶区间局部收窄)"
            ));
        }
        for (oid_k, ometa) in &obj_id_to_meta {
            if let Some(osol) = ometa
                .get("internal_solid_infill_line_width")
                .and_then(|s| parse_float_str(s))
                && osol < min_global_sol - 1e-6
            {
                let nm = obj_id_to_name
                    .get(oid_k)
                    .map(String::as_str)
                    .unwrap_or(oid_k);
                failures.push(format!(
                    "对象 {nm:?}: 对象级 internal_solid_infill_line_width={osol} mm < {min_global_sol} mm (窄线宽严禁泄漏至整对象)"
                ));
            }
        }
        for (&bidx_k, rlist) in &lcr_obj_ranges {
            for ropts in rlist {
                if let Some(rsol_s) = ropts.get("internal_solid_infill_line_width") {
                    let rsol = parse_float_str(rsol_s);
                    if rsol.is_none_or(|v| v < min_range_sol - 1e-6 || v > max_range_sol + 1e-6) {
                        failures.push(format!(
                            "layer_config_ranges object[{bidx_k}]: internal_solid_infill_line_width={rsol_s:?} 越出安全区间 [{min_range_sol}, {max_range_sol}] mm"
                        ));
                    }
                }
            }
        }

        let bridge_flow_bounds =
            |slot_idxs: &[usize], lh_val: f64, solid_width_mm: Option<f64>| -> Option<(f64, f64)> {
                let min_valid_h = (0.25 * noz_d_brg).min(0.18);
                let max_valid_h = (0.80 * noz_d_brg).max(0.28);
                let eff_h = if (min_valid_h..=max_valid_h).contains(&lh_val) {
                    lh_val
                } else {
                    (0.50 * noz_d_brg).clamp(0.08, 0.40)
                };
                let mut los = Vec::new();
                let mut his = Vec::new();
                for &si in slot_idxs {
                    let Some(sl) = filament_slots.get(si) else {
                        continue;
                    };
                    let mkey =
                        resolve_slot_bridge_material_key(&sl.filament_type, &sl.filament_name);
                    let Ok(mprof) = get_material_profile(&mkey) else {
                        continue;
                    };
                    if mprof.is_elastomer {
                        continue;
                    }
                    let is_cf_sl = mprof.fiber_volume_fraction > 0.0
                        || mprof.material_id.to_uppercase().contains("-CF");
                    let f_cal_sl = slot_flow_nums
                        .get(&sl.slot_index)
                        .and_then(|v| v.iter().copied().reduce(f64::max))
                        .unwrap_or(if is_cf_sl { 0.95 } else { 1.0 });
                    let t_sl = if !raw_noz_temp_brg.is_empty()
                        && (sl.slot_index - 1) * noz_temp_per_fil < raw_noz_temp_brg.len()
                    {
                        raw_noz_temp_brg[(sl.slot_index - 1) * noz_temp_per_fil
                            ..(sl.slot_index * noz_temp_per_fil).min(raw_noz_temp_brg.len())]
                            .iter()
                            .filter_map(|x| parse_float_str(x))
                            .filter(|&v| v > 100.0)
                            .reduce(f64::max)
                    } else {
                        None
                    };
                    let eff_w = if let Some(sw) = solid_width_mm
                        && sw > eff_h + 0.02
                    {
                        sw
                    } else if (eff_h - 0.50 * noz_d_brg).abs() <= 0.015 {
                        round_n(0.825 * noz_d_brg, 3)
                    } else {
                        match solve_optimal_bridge_band_width(
                            eff_h,
                            &mkey,
                            noz_d_brg,
                            t_sl,
                            f_cal_sl,
                            FlowRatioMode::Calibrated,
                        ) {
                            Ok(r) => r.solid_infill_width_mm,
                            Err(_) => continue,
                        }
                    };
                    if let Ok(brg_rep) = solve_bridge_physics(
                        &mkey,
                        noz_d_brg,
                        eff_h,
                        eff_w,
                        None,
                        f_cal_sl,
                        FlowRatioMode::Calibrated,
                        t_sl,
                        None,
                        None,
                    ) {
                        los.push(round_n(brg_rep.coupled_tangent_flow - 0.03, 4));
                        his.push(round_n(
                            brg_rep
                                .coupled_tangent_flow
                                .max(brg_rep.gcode_coupled_tangent_flow)
                                + 0.03,
                            4,
                        ));
                    }
                }
                if los.is_empty() {
                    None
                } else {
                    Some((
                        los.into_iter().reduce(f64::min).unwrap(),
                        his.into_iter().reduce(f64::max).unwrap(),
                    ))
                }
            };

        if ps.contains_key("bridge_flow") {
            let g_bf = parse_float_val(ps.get("bridge_flow"));
            let g_brg_h = if (noz_d_brg - 0.40).abs() <= 0.01 {
                0.20
            } else {
                g_lh_brg
            };
            let g_bounds = bridge_flow_bounds(
                &used_slot_indices_list,
                g_brg_h,
                Some(round_n(0.825 * noz_d_brg, 3)),
            );
            match g_bf {
                None => failures.push(format!(
                    "project_settings.bridge_flow={:?} 非法",
                    ps.get("bridge_flow")
                )),
                Some(v) if v <= 0.0 => failures.push(format!(
                    "project_settings.bridge_flow={:?} 非法",
                    ps.get("bridge_flow")
                )),
                Some(v) => {
                    if let Some((lo, hi)) = g_bounds
                        && !(lo - 1e-6..=hi + 1e-6).contains(&v)
                    {
                        failures.push(format!(
                            "project_settings.bridge_flow={v} 越出热膨胀相切双边窗 [{lo:.2}, {hi:.2}] (H={g_brg_h:.2} mm, 过低丝间漏缝/过高结瘤积料)"
                        ));
                    }
                }
            }
        }
        for (oid_k, ometa) in &obj_id_to_meta {
            if let Some(obf_s) = ometa.get("bridge_flow") {
                let obf = parse_float_str(obf_s);
                let exts: Vec<usize> = obj_to_extruders
                    .get(oid_k)
                    .filter(|s| !s.is_empty())
                    .map(|s| {
                        s.iter()
                            .filter(|&&e| e >= 1 && e <= filament_slots.len())
                            .map(|&e| e - 1)
                            .collect()
                    })
                    .filter(|v: &Vec<usize>| !v.is_empty())
                    .unwrap_or_else(|| used_slot_indices_list.clone());
                let o_lh = ometa
                    .get("layer_height")
                    .and_then(|s| parse_float_str(s))
                    .unwrap_or(g_lh_brg);
                let o_w = ometa
                    .get("internal_solid_infill_line_width")
                    .and_then(|s| parse_float_str(s));
                let o_bounds = bridge_flow_bounds(&exts, o_lh, o_w);
                let nm = obj_id_to_name
                    .get(oid_k)
                    .map(String::as_str)
                    .unwrap_or(oid_k);
                match obf {
                    Some(v) if v > 0.0 => {
                        if let Some((lo, hi)) = o_bounds
                            && !(lo - 1e-6..=hi + 1e-6).contains(&v)
                        {
                            failures.push(format!(
                                "对象 {nm:?}: bridge_flow={v} 越出双边窗 [{lo:.2}, {hi:.2}]"
                            ));
                        }
                    }
                    _ => failures.push(format!("对象 {nm:?}: bridge_flow={obf_s:?} 非法")),
                }
            }
        }
        for (&bidx_k, rlist) in &lcr_obj_ranges {
            let mapped_oid = build_idx_to_oid_str.get(&bidx_k);
            let base_exts: Vec<usize> = mapped_oid
                .and_then(|oid| obj_to_extruders.get(oid))
                .filter(|s| !s.is_empty())
                .map(|s| {
                    s.iter()
                        .filter(|&&e| e >= 1 && e <= filament_slots.len())
                        .map(|&e| e - 1)
                        .collect()
                })
                .filter(|v: &Vec<usize>| !v.is_empty())
                .unwrap_or_else(|| used_slot_indices_list.clone());
            for ropts in rlist {
                if let Some(rbf_s) = ropts.get("bridge_flow") {
                    let r_slots: Vec<usize> = ropts
                        .get("extruder")
                        .and_then(|s| parse_float_str(s))
                        .map(|v| v.round() as i64)
                        .filter(|&v| v >= 1 && (v as usize) <= filament_slots.len())
                        .map(|v| vec![(v - 1) as usize])
                        .unwrap_or_else(|| base_exts.clone());
                    let rbf = parse_float_str(rbf_s);
                    let r_lh = ropts
                        .get("layer_height")
                        .and_then(|s| parse_float_str(s))
                        .unwrap_or(g_lh_brg);
                    let r_w = ropts
                        .get("internal_solid_infill_line_width")
                        .and_then(|s| parse_float_str(s));
                    let r_bounds = bridge_flow_bounds(&r_slots, r_lh, r_w);
                    match rbf {
                        Some(v) if v > 0.0 => {
                            if let Some((lo, hi)) = r_bounds
                                && !(lo - 1e-6..=hi + 1e-6).contains(&v)
                            {
                                failures.push(format!(
                                    "layer_config_ranges object[{bidx_k}] (H={r_lh} mm, W={r_w:?}): bridge_flow={v} 越出双边窗 [{lo:.2}, {hi:.2}]"
                                ));
                            }
                        }
                        _ => failures.push(format!(
                            "layer_config_ranges object[{bidx_k}]: bridge_flow={rbf_s:?} 非法"
                        )),
                    }
                }
            }
        }
    }

    // 6d-5. Ambient hydrothermal tightening (only when ambient is explicitly provided)
    let mut ambient_warnings: Vec<String> = noz_warnings;
    if let Some(amb) = ambient {
        let raw_bed_amb = ps
            .get("curr_bed_type")
            .map(value_to_trimmed_string)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Engineering Plate".to_string());
        let plate_prof_amb = get_build_plate_profile(&raw_bed_amb)
            .unwrap_or_else(|_| get_build_plate_profile("Engineering Plate").unwrap());
        let max_part_z_mm = interop_rep
            .as_ref()
            .and_then(|ir| {
                ir.item_bboxes_mm
                    .iter()
                    .map(|(_, bb)| bb[2])
                    .reduce(f64::max)
            })
            .unwrap_or(50.0);
        let raw_exhaust = {
            let a = as_list_exact(ps.get("during_print_exhaust_fan_speed"));
            if a.is_empty() {
                as_list_exact(ps.get("during_print_exhaust_fan_speed_num"))
            } else {
                a
            }
        };
        let active_bed_key = match plate_prof_amb.plate_id {
            "Textured PEI" | "Textured PEI Plate" => "textured_plate_temp",
            "Smooth PEI" => "hot_plate_temp",
            "Cool Plate SuperTack" | "CryoGrip Pro" => "supertack_plate_temp",
            "Cool Plate" => "cool_plate_temp",
            _ => "eng_plate_temp",
        };
        let raw_bed_temps = {
            let mut v = as_list_exact(ps.get(active_bed_key));
            for fallback in [
                "supertack_plate_temp",
                "cool_plate_temp",
                "eng_plate_temp",
                "textured_plate_temp",
                "hot_plate_temp",
            ] {
                if v.is_empty() {
                    v = as_list_exact(ps.get(fallback));
                }
            }
            v
        };

        let mut slot_adj_cache = BTreeMap::new();
        for &si in &used_slot_indices_list {
            let sl = &filament_slots[si];
            let mkey = resolve_slot_bridge_material_key(&sl.filament_type, &sl.filament_name);
            let idx0 = sl.slot_index - 1;
            let eff_bed_t = raw_bed_temps
                .get(idx0)
                .and_then(|s| parse_float_str(s))
                .filter(|&v| v > 0.0)
                .unwrap_or(70.0);
            let Ok(adj) = solve_ambient_process_adjustments(
                &mkey,
                Some(amb),
                Some(max_part_z_mm),
                None,
                true,
                18.0,
                "unknown",
                eff_bed_t,
                6.0,
            ) else {
                continue;
            };
            for aw in &adj.warnings {
                let tagged = format!("[ambient 槽{} {}] {aw}", sl.slot_index, sl.filament_type);
                if !ambient_warnings.contains(&tagged) {
                    ambient_warnings.push(tagged);
                }
            }
            for af in &adj.failures {
                failures.push(format!(
                    "[ambient 槽{} {}] {af}",
                    sl.slot_index, sl.filament_type
                ));
            }
            if adj.require_full_exhaust_fan {
                let ex_v = raw_exhaust.get(idx0).and_then(|s| parse_float_str(s));
                if ex_v.is_none_or(|v| v < 100.0 - 1e-6) {
                    failures.push(format!(
                        "[ambient 槽{} {}] 排风扇 during_print_exhaust_fan_speed={:?}% < 100% (当前腔温 {}°C 要求 100% 满排风防热蠕变)",
                        sl.slot_index, sl.filament_type, ex_v, adj.resolved.t_chamber_c
                    ));
                }
            }
            if let Some(req_ov_min) = adj.required_overhang_fan_min_pct
                && let Some(ov_v) = ov_fan.get(idx0).and_then(|s| parse_float_str(s))
                && ov_v < (req_ov_min as f64) - 1e-6
            {
                let reason = if !adj.cold_warp_risk {
                    format!(
                        "高温腔温 {}°C 要求悬垂风 >= {req_ov_min}% 防桥接/悬垂塌陷",
                        adj.resolved.t_chamber_c
                    )
                } else {
                    format!("严禁为防翘曲调低悬垂风至 {req_ov_min}% 以下")
                };
                failures.push(format!(
                    "[ambient 槽{} {}] 悬垂风 {ov_v}% < 下限 {req_ov_min}% ({reason})",
                    sl.slot_index, sl.filament_type
                ));
            }
            if adj.flow_cap_tighten > 0.0 {
                let tag_u_sl = format!("{} {}", sl.filament_type, sl.filament_name).to_uppercase();
                let is_cf_sl = tag_u_sl.contains("-CF") || tag_u_sl.contains("-GF");
                let base_flow_cap = if is_cf_sl {
                    pol.max_cf_filament_flow_ratio.unwrap_or(1.00)
                } else {
                    pol.max_sticky_filament_flow_ratio.unwrap_or(1.02)
                };
                let tight_cap = round_n(base_flow_cap - adj.flow_cap_tighten, 4);
                if let Some(fmax) = slot_flow_nums
                    .get(&sl.slot_index)
                    .and_then(|v| v.iter().copied().reduce(f64::max))
                    && fmax > tight_cap + 1e-6
                {
                    failures.push(format!(
                        "[ambient 槽{} {}] 高温高湿环境收紧流量上限至 {tight_cap:.3}, 当前 filament_flow_ratio={fmax:.4} 超限",
                        sl.slot_index, sl.filament_type
                    ));
                }
            }
            if adj.cold_warp_risk {
                for (bt_init_key, bt_other_key) in [
                    ("eng_plate_temp_initial_layer", "eng_plate_temp"),
                    ("textured_plate_temp_initial_layer", "textured_plate_temp"),
                    ("hot_plate_temp_initial_layer", "hot_plate_temp"),
                ] {
                    let b_init_l = as_list_exact(ps.get(bt_init_key));
                    let b_oth_l = as_list_exact(ps.get(bt_other_key));
                    if let (Some(bi), Some(bo)) = (
                        b_init_l.get(idx0).and_then(|s| parse_float_str(s)),
                        b_oth_l.get(idx0).and_then(|s| parse_float_str(s)),
                    ) && bi - bo > 1e-6
                    {
                        failures.push(format!(
                            "[ambient 槽{} {}] 低温/高件翘曲风险期严禁热床中途降温 ({bt_init_key}={bi}°C -> {bt_other_key}={bo}°C)",
                            sl.slot_index, sl.filament_type
                        ));
                    }
                }
            }
            slot_adj_cache.insert(sl.slot_index, adj);
        }

        // B11 per-object ambient tightening
        let g_ov_amb = parse_percent_strict_val(ps.get("infill_wall_overlap")).ok();
        let g_wl_amb = parse_float_val(ps.get("wall_loops"))
            .filter(|&v| v >= 1.0)
            .map(|v| v.round() as usize)
            .unwrap_or(2);
        let g_k1_amb = parse_float_val(ps.get("initial_layer_flow_ratio"))
            .filter(|&v| v > 0.0)
            .unwrap_or(1.0);
        let mut amb_oid_range_heights: BTreeMap<String, Vec<f64>> = BTreeMap::new();
        for (&bidx_k, rlist) in &lcr_obj_ranges {
            if let Some(mapped_oid) = build_idx_to_oid_str.get(&bidx_k) {
                for ropts in rlist {
                    if let Some(rlh) = ropts
                        .get("layer_height")
                        .and_then(|s| parse_float_str(s))
                        .filter(|&v| v > 0.0)
                    {
                        amb_oid_range_heights
                            .entry(mapped_oid.clone())
                            .or_default()
                            .push(rlh);
                    }
                }
            }
        }
        let empty_m = BTreeMap::new();
        type AmbTarget<'a> = (
            String,
            String,
            &'a BTreeMap<String, String>,
            BTreeSet<usize>,
        );
        let amb_targets: Vec<AmbTarget<'_>> = if !obj_id_to_meta.is_empty() {
            obj_id_to_meta
                .iter()
                .map(|(oid_k, ometa)| {
                    let exts = obj_to_extruders
                        .get(oid_k)
                        .filter(|s| !s.is_empty())
                        .cloned()
                        .unwrap_or_else(|| [1usize].into_iter().collect());
                    let nm = obj_id_to_name
                        .get(oid_k)
                        .cloned()
                        .unwrap_or_else(|| oid_k.clone());
                    (oid_k.clone(), nm, ometa, exts)
                })
                .collect()
        } else {
            vec![(
                String::new(),
                "<global>".to_string(),
                &empty_m,
                used_slot_indices_list
                    .iter()
                    .map(|&i| filament_slots[i].slot_index)
                    .collect(),
            )]
        };
        for (oid_k, oname, ometa, exts) in amb_targets {
            let eff_ov_amb = if let Some(s) = ometa.get("infill_wall_overlap") {
                parse_percent_strict_str(Some(s)).ok()
            } else {
                g_ov_amb
            };
            let eff_wl_amb = ometa
                .get("wall_loops")
                .and_then(|s| parse_float_str(s))
                .filter(|&v| v >= 1.0)
                .map(|v| v.round() as usize)
                .unwrap_or(g_wl_amb);
            let eff_k1_amb = ometa
                .get("initial_layer_flow_ratio")
                .and_then(|s| parse_float_str(s))
                .filter(|&v| v > 0.0)
                .unwrap_or(g_k1_amb);
            let eff_nom_h_amb = ometa
                .get("layer_height")
                .and_then(|s| parse_float_str(s))
                .filter(|&v| v > 0.0)
                .unwrap_or(g_lh_brg);
            let eff_min_h_amb = amb_oid_range_heights
                .get(&oid_k)
                .map(|hs| hs.iter().copied().fold(eff_nom_h_amb, f64::min))
                .unwrap_or(eff_nom_h_amb);
            for ex in exts {
                let (Some(sl), Some(adj)) = (filament_slots.get(ex - 1), slot_adj_cache.get(&ex))
                else {
                    continue;
                };
                if adj.overlap_cap_tighten_pct > 0 || adj.ilf_cap_tighten > 0.0 {
                    let mkey =
                        resolve_slot_bridge_material_key(&sl.filament_type, &sl.filament_name);
                    if let Ok(amb_budget) = solve_anti_buildup_process_budget(
                        &mkey,
                        noz_d_brg,
                        eff_nom_h_amb,
                        Some(eff_min_h_amb),
                        eff_wl_amb,
                        None,
                        0.65,
                        None,
                        plate_prof_amb.plate_id,
                        Some(amb),
                    ) {
                        if adj.overlap_cap_tighten_pct > 0
                            && let Some(ov) = eff_ov_amb
                            && ov > amb_budget.max_infill_wall_overlap_pct as f64 + 1e-6
                        {
                            failures.push(format!(
                                "[ambient 对象 {oname:?} 槽{ex} {}] 高温高湿环境收紧 infill_wall_overlap 上限至 {}%, 当前 {ov}% 超限",
                                sl.filament_type, amb_budget.max_infill_wall_overlap_pct
                            ));
                        }
                        let fcal_amb = slot_flow_nums
                            .get(&sl.slot_index)
                            .and_then(|arr| arr.iter().copied().reduce(f64::max))
                            .unwrap_or(1.0);
                        let amb_k1_cap = if fcal_amb > 0.50 && fcal_amb < 0.995 {
                            (amb_budget.max_initial_layer_flow_ratio / fcal_amb).min(1.12)
                        } else {
                            amb_budget.max_initial_layer_flow_ratio
                        };
                        if adj.ilf_cap_tighten > 0.0 && eff_k1_amb > amb_k1_cap + 1e-6 {
                            failures.push(format!(
                                "[ambient 对象 {oname:?} 槽{ex} {}] 高温高湿环境收紧首层防铲料上限至 {amb_k1_cap:.3}, 当前 initial_layer_flow_ratio={eff_k1_amb:.3} 超限",
                                sl.filament_type
                            ));
                        }
                    }
                }
            }
        }
    }

    // 6d-6. Pillar A (STR-01..07)
    let pillar_a_active = pol.enforce_structural_slicing_strength
        || pol.min_wall_loops.is_some()
        || pol.min_perimeter_wall_mm.is_some()
        || pol.min_top_shell_layers.is_some()
        || pol.min_bottom_shell_layers.is_some()
        || pol.min_top_shell_thickness_mm.is_some()
        || pol.min_bottom_shell_thickness_mm.is_some()
        || !pol.allowed_structural_infill_patterns.is_empty()
        || pol.forbid_crossing_infill_patterns
        || pol.min_sparse_infill_density_pct.is_some()
        || pol.max_layer_height_nozzle_ratio.is_some()
        || pol.enforce_nozzle_temp_fusion_floor
        || pol.enforce_normal_fan_strength_cap
        || pol.enforce_infill_wall_overlap_floor
        || pol.enforce_3mf_mesh_structural_integrity;

    let mut precomputed_mesh_integrity: Option<BTreeMap<i64, IndexedMeshIntegrityReport>> = None;
    if pillar_a_active {
        let g_lh_str = parse_float_val(ps.get("layer_height")).unwrap_or(0.20);
        let g_h1_str = parse_float_val(ps.get("initial_layer_print_height")).unwrap_or(g_lh_str);
        let g_wl_str = parse_float_val(ps.get("wall_loops"));
        let g_ow_str = parse_float_val(ps.get("outer_wall_line_width")).unwrap_or(0.45);
        let g_iw_str = parse_float_val(ps.get("inner_wall_line_width")).unwrap_or(0.45);
        let g_top_l_str = parse_float_val(ps.get("top_shell_layers"));
        let g_bot_l_str = parse_float_val(ps.get("bottom_shell_layers"));
        let g_top_t_str = parse_float_val(ps.get("top_shell_thickness"));
        let g_bot_t_str = parse_float_val(ps.get("bottom_shell_thickness"));
        let g_pat_str = ps
            .get("sparse_infill_pattern")
            .map(value_to_trimmed_string)
            .unwrap_or_default()
            .to_ascii_lowercase();

        if pol.enforce_structural_slicing_strength {
            check_proc_dual_carrier(
                "STR",
                &[
                    "wall_loops",
                    "top_shell_layers",
                    "bottom_shell_layers",
                    "sparse_infill_pattern",
                    "sparse_infill_density",
                    "layer_height",
                ],
                &["top_shell_thickness", "bottom_shell_thickness"],
                &mut failures,
            );
        }

        // STR-01
        if let Some(min_wl) = pol.min_wall_loops
            && g_wl_str.is_none_or(|v| v < (min_wl as f64) - 1e-6)
        {
            failures.push(format!(
                "STR-01: 全局 wall_loops={:?} < 最小承力墙圈数 {min_wl}",
                ps.get("wall_loops")
            ));
        }
        if let (Some(min_tw), Some(wl)) = (pol.min_perimeter_wall_mm, g_wl_str)
            && wl >= 1.0
        {
            let t_wall_g = g_ow_str
                + ((wl.round() as i64 - 1) as f64) * (g_iw_str - g_lh_str * ONE_MINUS_PI_OVER_4);
            if t_wall_g < min_tw - 1e-4 {
                failures.push(format!(
                    "STR-01: 全局单侧有效壁厚 {t_wall_g:.3} mm (wl={}, W_o={g_ow_str}, W_i={g_iw_str}, H={g_lh_str}) < 下限 {min_tw:.2} mm",
                    wl.round() as i64
                ));
            }
        }
        for (oid_k, ometa) in &obj_id_to_meta {
            let oname = obj_id_to_name
                .get(oid_k)
                .map(String::as_str)
                .unwrap_or(oid_k);
            let owl = if ometa.contains_key("wall_loops") {
                ometa.get("wall_loops").and_then(|s| parse_float_str(s))
            } else {
                g_wl_str
            };
            let olh = ometa
                .get("layer_height")
                .and_then(|s| parse_float_str(s))
                .unwrap_or(g_lh_str);
            let oow = ometa
                .get("outer_wall_line_width")
                .and_then(|s| parse_float_str(s))
                .unwrap_or(g_ow_str);
            let oiw = ometa
                .get("inner_wall_line_width")
                .and_then(|s| parse_float_str(s))
                .unwrap_or(g_iw_str);
            if let Some(min_wl) = pol.min_wall_loops
                && ometa.contains_key("wall_loops")
                && owl.is_none_or(|v| v < (min_wl as f64) - 1e-6)
            {
                failures.push(format!(
                    "STR-01: 对象 {oname:?} wall_loops={:?} < {min_wl}",
                    ometa.get("wall_loops")
                ));
            }
            if let (Some(min_tw), Some(w)) = (pol.min_perimeter_wall_mm, owl)
                && (ometa.contains_key("wall_loops")
                    || ometa.contains_key("outer_wall_line_width")
                    || ometa.contains_key("inner_wall_line_width"))
                && w >= 1.0
            {
                let t_wall_o =
                    oow + ((w.round() as i64 - 1) as f64) * (oiw - olh * ONE_MINUS_PI_OVER_4);
                if t_wall_o < min_tw - 1e-4 {
                    failures.push(format!(
                        "STR-01: 对象 {oname:?} 单侧有效壁厚 {t_wall_o:.3} mm < 下限 {min_tw:.2} mm"
                    ));
                }
            }
        }
        for (&bidx_k, rlist) in &lcr_obj_ranges {
            let ometa_l = build_idx_to_oid_str
                .get(&bidx_k)
                .and_then(|oid| obj_id_to_meta.get(oid));
            let base_wl = ometa_l
                .and_then(|m| m.get("wall_loops"))
                .and_then(|s| parse_float_str(s))
                .or(g_wl_str);
            let base_ow = ometa_l
                .and_then(|m| m.get("outer_wall_line_width"))
                .and_then(|s| parse_float_str(s))
                .unwrap_or(g_ow_str);
            let base_iw = ometa_l
                .and_then(|m| m.get("inner_wall_line_width"))
                .and_then(|s| parse_float_str(s))
                .unwrap_or(g_iw_str);
            for ropts in rlist {
                let rwl = if ropts.contains_key("wall_loops") {
                    ropts.get("wall_loops").and_then(|s| parse_float_str(s))
                } else {
                    base_wl
                };
                let rlh = ropts
                    .get("layer_height")
                    .and_then(|s| parse_float_str(s))
                    .unwrap_or(g_lh_str);
                let row = ropts
                    .get("outer_wall_line_width")
                    .and_then(|s| parse_float_str(s))
                    .unwrap_or(base_ow);
                let riw = ropts
                    .get("inner_wall_line_width")
                    .and_then(|s| parse_float_str(s))
                    .unwrap_or(base_iw);
                if let Some(min_wl) = pol.min_wall_loops
                    && ropts.contains_key("wall_loops")
                    && rwl.is_none_or(|v| v < (min_wl as f64) - 1e-6)
                {
                    failures.push(format!(
                        "STR-01: layer_config_ranges object[{bidx_k}] wall_loops={:?} < {min_wl}",
                        ropts.get("wall_loops")
                    ));
                }
                if let (Some(min_tw), Some(w)) = (pol.min_perimeter_wall_mm, rwl)
                    && (ropts.contains_key("wall_loops")
                        || ropts.contains_key("outer_wall_line_width")
                        || ropts.contains_key("inner_wall_line_width"))
                    && w >= 1.0
                {
                    let t_wall_r =
                        row + ((w.round() as i64 - 1) as f64) * (riw - rlh * ONE_MINUS_PI_OVER_4);
                    if t_wall_r < min_tw - 1e-4 {
                        failures.push(format!(
                            "STR-01: layer_config_ranges object[{bidx_k}] 单侧有效壁厚 {t_wall_r:.3} mm < 下限 {min_tw:.2} mm"
                        ));
                    }
                }
            }
        }

        // STR-02
        let mut check_shell_caps = |label: &str,
                                    top_l: Option<f64>,
                                    bot_l: Option<f64>,
                                    top_t: Option<f64>,
                                    bot_t: Option<f64>,
                                    h_nom: f64| {
            if let Some(min_tl) = pol.min_top_shell_layers
                && top_l.is_none_or(|v| v < (min_tl as f64) - 1e-6)
            {
                failures.push(format!(
                    "STR-02: {label} top_shell_layers={top_l:?} < {min_tl}"
                ));
            }
            if let Some(min_bl) = pol.min_bottom_shell_layers
                && bot_l.is_none_or(|v| v < (min_bl as f64) - 1e-6)
            {
                failures.push(format!(
                    "STR-02: {label} bottom_shell_layers={bot_l:?} < {min_bl}"
                ));
            }
            if let Some(min_tt) = pol.min_top_shell_thickness_mm {
                let t_eff = top_t.unwrap_or(0.0).max(top_l.unwrap_or(0.0) * h_nom);
                if t_eff < min_tt - 1e-4 {
                    failures.push(format!(
                            "STR-02: {label} 顶壳有效厚度 {t_eff:.3} mm (layers={top_l:?}, cfg={top_t:?}, H={h_nom}) < {min_tt:.2} mm"
                        ));
                }
            }
            if let Some(min_bt) = pol.min_bottom_shell_thickness_mm {
                let b_eff = bot_t.unwrap_or(0.0).max(bot_l.unwrap_or(0.0) * h_nom);
                if b_eff < min_bt - 1e-4 {
                    failures.push(format!(
                            "STR-02: {label} 底壳有效厚度 {b_eff:.3} mm (layers={bot_l:?}, cfg={bot_t:?}, H={h_nom}) < {min_bt:.2} mm"
                        ));
                }
            }
        };
        check_shell_caps(
            "全局",
            g_top_l_str,
            g_bot_l_str,
            g_top_t_str,
            g_bot_t_str,
            g_lh_str,
        );
        for (oid_k, ometa) in &obj_id_to_meta {
            if [
                "top_shell_layers",
                "bottom_shell_layers",
                "top_shell_thickness",
                "bottom_shell_thickness",
            ]
            .iter()
            .any(|k| ometa.contains_key(*k))
            {
                let oname = obj_id_to_name
                    .get(oid_k)
                    .map(String::as_str)
                    .unwrap_or(oid_k);
                let olh = ometa
                    .get("layer_height")
                    .and_then(|s| parse_float_str(s))
                    .unwrap_or(g_lh_str);
                check_shell_caps(
                    &format!("对象 {oname:?}"),
                    if ometa.contains_key("top_shell_layers") {
                        ometa
                            .get("top_shell_layers")
                            .and_then(|s| parse_float_str(s))
                    } else {
                        g_top_l_str
                    },
                    if ometa.contains_key("bottom_shell_layers") {
                        ometa
                            .get("bottom_shell_layers")
                            .and_then(|s| parse_float_str(s))
                    } else {
                        g_bot_l_str
                    },
                    if ometa.contains_key("top_shell_thickness") {
                        ometa
                            .get("top_shell_thickness")
                            .and_then(|s| parse_float_str(s))
                    } else {
                        g_top_t_str
                    },
                    if ometa.contains_key("bottom_shell_thickness") {
                        ometa
                            .get("bottom_shell_thickness")
                            .and_then(|s| parse_float_str(s))
                    } else {
                        g_bot_t_str
                    },
                    olh,
                );
            }
        }
        for (&bidx_k, rlist) in &lcr_obj_ranges {
            let ometa_l = build_idx_to_oid_str
                .get(&bidx_k)
                .and_then(|oid| obj_id_to_meta.get(oid));
            for ropts in rlist {
                if [
                    "top_shell_layers",
                    "bottom_shell_layers",
                    "top_shell_thickness",
                    "bottom_shell_thickness",
                ]
                .iter()
                .any(|k| ropts.contains_key(*k))
                {
                    let rlh = ropts
                        .get("layer_height")
                        .and_then(|s| parse_float_str(s))
                        .unwrap_or(g_lh_str);
                    check_shell_caps(
                        &format!("layer_config_ranges object[{bidx_k}]"),
                        if ropts.contains_key("top_shell_layers") {
                            ropts
                                .get("top_shell_layers")
                                .and_then(|s| parse_float_str(s))
                        } else if let Some(m) = ometa_l.and_then(|x| x.get("top_shell_layers")) {
                            parse_float_str(m)
                        } else {
                            g_top_l_str
                        },
                        if ropts.contains_key("bottom_shell_layers") {
                            ropts
                                .get("bottom_shell_layers")
                                .and_then(|s| parse_float_str(s))
                        } else if let Some(m) = ometa_l.and_then(|x| x.get("bottom_shell_layers")) {
                            parse_float_str(m)
                        } else {
                            g_bot_l_str
                        },
                        if ropts.contains_key("top_shell_thickness") {
                            ropts
                                .get("top_shell_thickness")
                                .and_then(|s| parse_float_str(s))
                        } else {
                            g_top_t_str
                        },
                        if ropts.contains_key("bottom_shell_thickness") {
                            ropts
                                .get("bottom_shell_thickness")
                                .and_then(|s| parse_float_str(s))
                        } else {
                            g_bot_t_str
                        },
                        rlh,
                    );
                }
            }
        }

        // STR-03
        let allowed_pats_lower: BTreeSet<String> = pol
            .allowed_structural_infill_patterns
            .iter()
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .collect();
        let mut check_infill_spec = |label: &str,
                                     pat_raw: Option<&str>,
                                     den_raw: Option<&str>,
                                     den_present: bool| {
            let mut den_v = None;
            if den_present {
                match parse_percent_strict_str(den_raw) {
                    Err(e) => failures.push(format!("STR-03: {label} sparse_infill_density {e}")),
                    Ok(dv) => {
                        den_v = Some(dv);
                        if let Some(min_den) = pol.min_sparse_infill_density_pct
                            && dv < min_den - 1e-6
                        {
                            failures.push(format!(
                                "STR-03: {label} sparse_infill_density={dv}% < 下限 {min_den}%"
                            ));
                        }
                    }
                }
            }
            if let Some(p_raw) = pat_raw {
                let p_low = p_raw.trim().to_ascii_lowercase();
                if pol.forbid_crossing_infill_patterns
                    && FORBIDDEN_CROSSING_INFILL_PATTERNS.contains(&p_low.as_str())
                {
                    failures.push(format!(
                            "STR-03: {label} sparse_infill_pattern={p_raw:?} 属于禁止的自交叉/弱剪切填充 {FORBIDDEN_CROSSING_INFILL_PATTERNS:?}, 必须改用 gyroid/crosshatch/3dhoneycomb"
                        ));
                }
                if !allowed_pats_lower.is_empty() && !allowed_pats_lower.contains(&p_low) {
                    let is_full_solid = den_v.is_some_and(|v| v >= 99.9);
                    if !(is_full_solid && (p_low == "alignedrectilinear" || p_low == "monotonic")) {
                        failures.push(format!(
                                "STR-03: {label} sparse_infill_pattern={p_raw:?} 不在承力填充白名单 {allowed_pats_lower:?}"
                            ));
                    }
                }
            }
        };
        let ps_den_s = ps.get("sparse_infill_density").map(value_to_trimmed_string);
        check_infill_spec("全局", Some(&g_pat_str), ps_den_s.as_deref(), true);
        for (oid_k, ometa) in &obj_id_to_meta {
            if ometa.contains_key("sparse_infill_pattern")
                || ometa.contains_key("sparse_infill_density")
            {
                let oname = obj_id_to_name
                    .get(oid_k)
                    .map(String::as_str)
                    .unwrap_or(oid_k);
                check_infill_spec(
                    &format!("对象 {oname:?}"),
                    ometa.get("sparse_infill_pattern").map(String::as_str),
                    ometa
                        .get("sparse_infill_density")
                        .map(String::as_str)
                        .or(ps_den_s.as_deref()),
                    ometa.contains_key("sparse_infill_density"),
                );
            }
        }
        for (&bidx_k, rlist) in &lcr_obj_ranges {
            for ropts in rlist {
                if ropts.contains_key("sparse_infill_pattern")
                    || ropts.contains_key("sparse_infill_density")
                {
                    check_infill_spec(
                        &format!("layer_config_ranges object[{bidx_k}]"),
                        ropts.get("sparse_infill_pattern").map(String::as_str),
                        ropts
                            .get("sparse_infill_density")
                            .map(String::as_str)
                            .or(ps_den_s.as_deref()),
                        ropts.contains_key("sparse_infill_density"),
                    );
                }
            }
        }

        // STR-04
        if let Some(max_hr) = pol.max_layer_height_nozzle_ratio
            && noz_d_brg > 0.0
        {
            let max_h_allow = max_hr * noz_d_brg;
            if g_lh_str > max_h_allow + 1e-6 {
                failures.push(format!(
                    "STR-04: 全局 layer_height={g_lh_str} mm ({:.2}*D_n) > 上限 {max_hr}*D_n ({max_h_allow:.3} mm)",
                    g_lh_str / noz_d_brg
                ));
            }
            if g_h1_str > max_h_allow + 1e-6 {
                failures.push(format!(
                    "STR-04: 首层 initial_layer_print_height={g_h1_str} mm ({:.2}*D_n) > 上限 {max_hr}*D_n ({max_h_allow:.3} mm)",
                    g_h1_str / noz_d_brg
                ));
            }
            for (oid_k, ometa) in &obj_id_to_meta {
                if let Some(olh) = ometa.get("layer_height").and_then(|s| parse_float_str(s))
                    && olh > max_h_allow + 1e-6
                {
                    let nm = obj_id_to_name
                        .get(oid_k)
                        .map(String::as_str)
                        .unwrap_or(oid_k);
                    failures.push(format!(
                        "STR-04: 对象 {nm:?} layer_height={olh} mm > 上限 {max_h_allow:.3} mm"
                    ));
                }
            }
            for (&bidx_k, rlist) in &lcr_obj_ranges {
                for ropts in rlist {
                    if let Some(rlh) = ropts.get("layer_height").and_then(|s| parse_float_str(s))
                        && rlh > max_h_allow + 1e-6
                    {
                        failures.push(format!(
                            "STR-04: layer_config_ranges object[{bidx_k}] layer_height={rlh} mm > 上限 {max_h_allow:.3} mm"
                        ));
                    }
                }
            }
        }

        // STR-05
        let raw_noz_init_str = as_list_exact(ps.get("nozzle_temperature_initial_layer"));
        let noz_init_slots_str =
            if raw_noz_init_str.len() >= n_fil && raw_noz_init_str.len().is_multiple_of(n_fil) {
                raw_noz_init_str.len() / n_fil
            } else {
                1
            };
        for &si in &all_defined_slot_indices {
            let sl = &filament_slots[si];
            let idx0 = sl.slot_index - 1;
            let mkey = resolve_slot_bridge_material_key(&sl.filament_type, &sl.filament_name);
            let Ok(mprof) = get_material_profile(&mkey) else {
                continue;
            };
            if pol.enforce_nozzle_temp_fusion_floor {
                let t_floor = mprof.temp_window_c.0;
                let t_reg_seg: &[String] = if !raw_noz_temp_brg.is_empty()
                    && idx0 * noz_temp_per_fil < raw_noz_temp_brg.len()
                {
                    &raw_noz_temp_brg[idx0 * noz_temp_per_fil
                        ..((idx0 + 1) * noz_temp_per_fil).min(raw_noz_temp_brg.len())]
                } else {
                    &[]
                };
                let t_ini_seg: &[String] = if !raw_noz_init_str.is_empty()
                    && idx0 * noz_init_slots_str < raw_noz_init_str.len()
                {
                    &raw_noz_init_str[idx0 * noz_init_slots_str
                        ..((idx0 + 1) * noz_init_slots_str).min(raw_noz_init_str.len())]
                } else {
                    &[]
                };
                for (lbl_t, seg_t) in [
                    ("nozzle_temperature", t_reg_seg),
                    ("nozzle_temperature_initial_layer", t_ini_seg),
                ] {
                    if let Some(tmin) = seg_t
                        .iter()
                        .filter_map(|x| parse_float_str(x))
                        .reduce(f64::min)
                        && tmin < t_floor - 1e-6
                    {
                        failures.push(format!(
                            "STR-05: 耗材槽 {} ({}) {lbl_t}={seg_t:?} 低于熔合下限 {t_floor}°C, 层间 Z 向焊合强度不足易脆断",
                            sl.slot_index, sl.filament_type
                        ));
                    }
                }
            }
            if pol.enforce_normal_fan_strength_cap {
                let raw_fmin_s = fan_min.get(idx0).map(|s| s.trim()).unwrap_or("");
                let raw_fmax_s = fan_max.get(idx0).map(|s| s.trim()).unwrap_or("");
                let fmin_v = if raw_fmin_s.ends_with('%') {
                    None
                } else {
                    parse_float_str(raw_fmin_s)
                };
                let fmax_v = if raw_fmax_s.ends_with('%') {
                    None
                } else {
                    parse_float_str(raw_fmax_s)
                };
                if !raw_fmin_s.is_empty() && fmin_v.is_none_or(|v| !(0.0..=100.0).contains(&v)) {
                    failures.push(format!(
                        "STR-05: 耗材槽 {} ({}) fan_min_speed={raw_fmin_s:?} 非合法 [0, 100] 纯数值 (fail-closed)",
                        sl.slot_index, sl.filament_type
                    ));
                }
                if !raw_fmax_s.is_empty() && fmax_v.is_none_or(|v| !(0.0..=100.0).contains(&v)) {
                    failures.push(format!(
                        "STR-05: 耗材槽 {} ({}) fan_max_speed={raw_fmax_s:?} 非合法 [0, 100] 纯数值 (fail-closed)",
                        sl.slot_index, sl.filament_type
                    ));
                }
                let mprof_cap = f64::from(mprof.max_normal_fan_speed_pct);
                let ila_cap = get_interlayer_adhesion_spec(&mkey)
                    .map(|s| s.u_fan_max_cap)
                    .unwrap_or(mprof_cap);
                let unified_fan_cap = mprof_cap.min(ila_cap);
                if let Some(fm) = fmax_v
                    && fm > unified_fan_cap + 1e-6
                {
                    failures.push(format!(
                        "STR-05: 耗材槽 {} ({}) fan_max_speed={fm}% > 层间强度风扇上限 {unified_fan_cap}% (过冷导致层间分层)",
                        sl.slot_index, sl.filament_type
                    ));
                }
                if let (Some(mn), Some(mx)) = (fmin_v, fmax_v)
                    && mn > mx + 1e-6
                {
                    failures.push(format!(
                        "STR-05: 耗材槽 {} ({}) fan_min_speed={mn}% > fan_max_speed={mx}%",
                        sl.slot_index, sl.filament_type
                    ));
                }
            }
            if pol.enforce_nozzle_temp_fusion_floor || pol.enforce_normal_fan_strength_cap {
                check_filament_dual_carrier(
                    "STR-05",
                    sl.slot_index,
                    &[
                        "nozzle_temperature",
                        "nozzle_temperature_initial_layer",
                        "fan_min_speed",
                        "fan_max_speed",
                    ],
                    &["fan_min_speed", "fan_max_speed"],
                    &mut failures,
                );
            }
        }

        // STR-06
        if pol.enforce_infill_wall_overlap_floor {
            let g_ov_f = match parse_percent_strict_val(ps.get("infill_wall_overlap")) {
                Ok(v) => Some(v),
                Err(e) => {
                    failures.push(format!("STR-06: project_settings.infill_wall_overlap {e}"));
                    None
                }
            };
            let slot_ov_floor = |sl: &FilamentSlotVolumetricInfo| -> f64 {
                let tu = format!("{} {}", sl.filament_type, sl.filament_name).to_uppercase();
                if tu.contains("-CF") || tu.contains("-GF") {
                    pol.infill_wall_overlap_floor_cf_pct
                } else {
                    pol.infill_wall_overlap_floor_general_pct
                }
            };
            let empty_m = BTreeMap::new();
            let str_targets: Vec<(String, &BTreeMap<String, String>, BTreeSet<usize>)> =
                if !obj_id_to_meta.is_empty() {
                    obj_id_to_meta
                        .iter()
                        .map(|(oid_k, ometa)| {
                            let exts = obj_to_extruders
                                .get(oid_k)
                                .filter(|s| !s.is_empty())
                                .cloned()
                                .unwrap_or_else(|| [1usize].into_iter().collect());
                            let nm = obj_id_to_name
                                .get(oid_k)
                                .cloned()
                                .unwrap_or_else(|| oid_k.clone());
                            (nm, ometa, exts)
                        })
                        .collect()
                } else {
                    vec![(
                        "<global>".to_string(),
                        &empty_m,
                        used_slot_indices_list
                            .iter()
                            .map(|&i| filament_slots[i].slot_index)
                            .collect(),
                    )]
                };
            for (oname, ometa, exts) in str_targets {
                let eff_ov = if let Some(s) = ometa.get("infill_wall_overlap") {
                    match parse_percent_strict_str(Some(s)) {
                        Ok(v) => Some(v),
                        Err(e) => {
                            failures
                                .push(format!("STR-06: 对象 {oname:?} infill_wall_overlap {e}"));
                            continue;
                        }
                    }
                } else {
                    g_ov_f
                };
                let Some(ov) = eff_ov else { continue };
                for ex in exts {
                    let Some(sl) = filament_slots.get(ex - 1) else {
                        continue;
                    };
                    let ov_min = slot_ov_floor(sl);
                    if ov < ov_min - 1e-6 {
                        failures.push(format!(
                            "STR-06: 对象 {oname:?} (槽{ex} {}) infill_wall_overlap={ov}% < 最小结合下限 {ov_min}% (墙与填充脱粘空心)",
                            sl.filament_type
                        ));
                    }
                }
            }
            for (&bidx_k, rlist) in &lcr_obj_ranges {
                let base_exts: BTreeSet<usize> = build_idx_to_oid_str
                    .get(&bidx_k)
                    .and_then(|oid| obj_to_extruders.get(oid))
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .unwrap_or_else(|| {
                        used_slot_indices_list
                            .iter()
                            .map(|&i| filament_slots[i].slot_index)
                            .collect()
                    });
                for ropts in rlist {
                    let Some(ov_s) = ropts.get("infill_wall_overlap") else {
                        continue;
                    };
                    let r_ov = match parse_percent_strict_str(Some(ov_s)) {
                        Ok(v) => v,
                        Err(e) => {
                            failures.push(format!(
                                "STR-06: layer_config_ranges object[{bidx_k}] infill_wall_overlap {e}"
                            ));
                            continue;
                        }
                    };
                    let exts: BTreeSet<usize> = ropts
                        .get("extruder")
                        .and_then(|s| parse_float_str(s))
                        .map(|v| v.round() as i64)
                        .filter(|&v| v >= 1)
                        .map(|v| [v as usize].into_iter().collect())
                        .unwrap_or_else(|| base_exts.clone());
                    for ex in exts {
                        let Some(sl) = filament_slots.get(ex - 1) else {
                            continue;
                        };
                        let ov_min = slot_ov_floor(sl);
                        if r_ov < ov_min - 1e-6 {
                            failures.push(format!(
                                "STR-06: layer_config_ranges object[{bidx_k}] (槽{ex} {}) infill_wall_overlap={r_ov}% < 下限 {ov_min}%",
                                sl.filament_type
                            ));
                        }
                    }
                }
            }
        }

        // STR-07: Embedded 3MF mesh structural integrity
        if pol.enforce_3mf_mesh_structural_integrity {
            let brim_w_val = parse_float_val(ps.get("brim_width")).unwrap_or(5.0);
            match audit_3mf_mesh_structural_integrity(
                &ctx, noz_d_brg, &brim_type, brim_w_val, 1.0, 0.10, 1.0, true, 2000, None,
            ) {
                Ok(mesh_rep) => {
                    failures.extend(mesh_rep.failures);
                    precomputed_mesh_integrity = Some(mesh_rep.raw_by_object_id);
                }
                Err(exc) => failures.push(format!(
                    "STR-07: 3MF 内嵌网格结构完整性体检异常 (fail-closed): {exc}"
                )),
            }
        }
    }

    // 6d-7. Pillar B (AST-01..05)
    if pol.enforce_anti_stringing_controls {
        for bad_k in ["retract_lift_enforce"] {
            if ps.contains_key(bad_k) {
                failures.push(format!(
                    "AST: project_settings 包含 Bambu Studio 不支持的 OrcaSlicer 专有键 {bad_k:?}"
                ));
            }
            if proc_snap.is_some_and(|p| p.contains_key(bad_k)) {
                failures.push(format!(
                    "AST: process_settings_1 包含不支持的 OrcaSlicer 专有键 {bad_k:?}"
                ));
            }
            for (oid_k, ometa) in &obj_id_to_meta {
                if ometa.contains_key(bad_k) {
                    let nm = obj_id_to_name
                        .get(oid_k)
                        .map(String::as_str)
                        .unwrap_or(oid_k);
                    failures.push(format!("AST: 对象 {nm:?} 包含不支持键 {bad_k:?}"));
                }
            }
            for (&bidx_k, rlist) in &lcr_obj_ranges {
                for ropts in rlist {
                    if ropts.contains_key(bad_k) {
                        failures.push(format!(
                            "AST: layer_config_ranges object[{bidx_k}] 包含不支持键 {bad_k:?}"
                        ));
                    }
                }
            }
        }

        let resolve_slot_array_effective =
            |fil_key: &str, mach_key: &str, slot_idx0: usize| -> Vec<String> {
                resolve_slot_variant_effective(ps, fil_key, mach_key, slot_idx0, n_fil)
            };

        let raw_noz_init_ast = as_list_exact(ps.get("nozzle_temperature_initial_layer"));
        let noz_init_slots_ast =
            if raw_noz_init_ast.len() >= n_fil && raw_noz_init_ast.len().is_multiple_of(n_fil) {
                raw_noz_init_ast.len() / n_fil
            } else {
                1
            };
        let mut min_travel_speed_req = 0.0_f64;
        let mut min_travel_accel_req = 0.0_f64;

        for &si in &all_defined_slot_indices {
            let sl = &filament_slots[si];
            let idx0 = sl.slot_index - 1;
            let mkey = resolve_slot_bridge_material_key(&sl.filament_type, &sl.filament_name);
            let Ok(asb) = solve_anti_stringing_budget(&mkey) else {
                continue;
            };
            min_travel_speed_req = if min_travel_speed_req <= 0.0 {
                asb.min_travel_speed_mm_s
            } else {
                min_travel_speed_req.min(asb.min_travel_speed_mm_s)
            };
            min_travel_accel_req = if min_travel_accel_req <= 0.0 {
                asb.min_travel_accel_mm_s2
            } else {
                min_travel_accel_req.min(asb.min_travel_accel_mm_s2)
            };

            let t_hi = asb.temp_range_c.1;
            let t_reg_seg: &[String] = if !raw_noz_temp_brg.is_empty()
                && idx0 * noz_temp_per_fil < raw_noz_temp_brg.len()
            {
                &raw_noz_temp_brg[idx0 * noz_temp_per_fil
                    ..((idx0 + 1) * noz_temp_per_fil).min(raw_noz_temp_brg.len())]
            } else {
                &[]
            };
            let t_ini_seg: &[String] = if !raw_noz_init_ast.is_empty()
                && idx0 * noz_init_slots_ast < raw_noz_init_ast.len()
            {
                &raw_noz_init_ast[idx0 * noz_init_slots_ast
                    ..((idx0 + 1) * noz_init_slots_ast).min(raw_noz_init_ast.len())]
            } else {
                &[]
            };
            for (lbl_t, seg_t) in [
                ("nozzle_temperature", t_reg_seg),
                ("nozzle_temperature_initial_layer", t_ini_seg),
            ] {
                if let Some(tmax) = seg_t
                    .iter()
                    .filter_map(|x| parse_float_str(x))
                    .reduce(f64::max)
                    && tmax > t_hi + 1e-6
                {
                    failures.push(format!(
                        "AST-01: 耗材槽 {} ({}) {lbl_t}={seg_t:?} > 防垂流上限 {t_hi}°C (过温导致干料严重流涎拉丝)",
                        sl.slot_index, sl.filament_type
                    ));
                }
            }

            let eff_rlen = resolve_slot_array_effective(
                "filament_retraction_length",
                "retraction_length",
                idx0,
            );
            let (r_lo, r_hi) = asb.retraction_length_range_mm;
            let rlen_nums: Vec<Option<f64>> = eff_rlen.iter().map(|x| parse_float_str(x)).collect();
            if rlen_nums.is_empty()
                || rlen_nums
                    .iter()
                    .any(|v| v.is_none_or(|x| x < r_lo - 1e-6 || x > r_hi + 1e-6))
            {
                failures.push(format!(
                    "AST-02: 耗材槽 {} ({}) 有效回抽长度 {eff_rlen:?} 越出安全窗 [{r_lo}, {r_hi}] mm",
                    sl.slot_index, sl.filament_type
                ));
            }

            let eff_rspd =
                resolve_slot_array_effective("filament_retraction_speed", "retraction_speed", idx0);
            let (rs_lo, rs_hi) = asb.retraction_speed_range_mm_s;
            let rspd_nums: Vec<Option<f64>> = eff_rspd.iter().map(|x| parse_float_str(x)).collect();
            if rspd_nums.is_empty()
                || rspd_nums
                    .iter()
                    .any(|v| v.is_none_or(|x| x < rs_lo - 1e-6 || x > rs_hi + 1e-6))
            {
                failures.push(format!(
                    "AST-02: 耗材槽 {} ({}) 有效回抽速度 {eff_rspd:?} 越出安全窗 [{rs_lo}, {rs_hi}] mm/s",
                    sl.slot_index, sl.filament_type
                ));
            }

            let eff_dspd = resolve_slot_array_effective(
                "filament_deretraction_speed",
                "deretraction_speed",
                idx0,
            );
            for dv_raw in &eff_dspd {
                let dv = parse_float_str(dv_raw);
                if dv.is_none_or(|v| v > 1e-6 && v < asb.min_deretraction_speed_mm_s - 1e-6) {
                    failures.push(format!(
                        "AST-02: 耗材槽 {} ({}) 有效补抽速度 {eff_dspd:?} 低于下限 {} mm/s (允许 '0' 跟随回抽速度)",
                        sl.slot_index, sl.filament_type, asb.min_deretraction_speed_mm_s
                    ));
                    break;
                }
            }

            let eff_rmt = resolve_slot_array_effective(
                "filament_retraction_minimum_travel",
                "retraction_minimum_travel",
                idx0,
            );
            for mv_raw in &eff_rmt {
                let mv = parse_float_str(mv_raw);
                if mv.is_none_or(|v| v > asb.max_retraction_min_travel_mm + 1e-6) {
                    failures.push(format!(
                        "AST-02: 耗材槽 {} ({}) 有效最小回抽空移距离 {eff_rmt:?} > 上限 {} mm (短空移不回抽易拉丝)",
                        sl.slot_index, sl.filament_type, asb.max_retraction_min_travel_mm
                    ));
                    break;
                }
            }

            let eff_rwcl = resolve_slot_array_effective(
                "filament_retract_when_changing_layer",
                "retract_when_changing_layer",
                idx0,
            );
            if eff_rwcl.is_empty() || eff_rwcl.iter().any(|v| !is_true_flag_str(v)) {
                failures.push(format!(
                    "AST-02: 耗材槽 {} ({}) 换层回抽 retract_when_changing_layer={eff_rwcl:?} 未开启 ('1')",
                    sl.slot_index, sl.filament_type
                ));
            }

            let eff_zhop = resolve_slot_array_effective("filament_z_hop", "z_hop", idx0);
            let (zh_lo, zh_hi) = asb.z_hop_range_mm;
            let zh_nums: Vec<Option<f64>> = eff_zhop.iter().map(|x| parse_float_str(x)).collect();
            if zh_nums.is_empty()
                || zh_nums
                    .iter()
                    .any(|v| v.is_none_or(|x| x < zh_lo - 1e-6 || x > zh_hi + 1e-6))
            {
                failures.push(format!(
                    "AST-03: 耗材槽 {} ({}) 有效 Z-hop={eff_zhop:?} 越出安全窗 [{zh_lo}, {zh_hi}] mm (注意 filament_z_hop='nil' 将回落机器默认 2.0 mm 诱发直拔拉丝!)",
                    sl.slot_index, sl.filament_type
                ));
            }
            let eff_ztype =
                resolve_slot_array_effective("filament_z_hop_types", "z_hop_types", idx0);
            if asb.forbid_normal_lift
                && eff_ztype
                    .iter()
                    .any(|v| v.trim().eq_ignore_ascii_case("normal lift"))
            {
                failures.push(format!(
                    "AST-03: 耗材槽 {} ({}) Z-hop 类型 {eff_ztype:?} 含禁止的 'Normal Lift' (粘性料垂直直拔极易拉出拉丝柱, 请用 'Slope Lift')",
                    sl.slot_index, sl.filament_type
                ));
            }
            // Stage-1 static parity with Stage-2 AST-08 (PF-20261226-4BE0908D):
            // On sticky/CF materials (PETG/PETG-CF/PA/PA-CF, excluding TPU), both 'Spiral Lift'
            // and 'Auto Lift' (which Bambu Studio delegates to Spiral Lift on outer walls) swing
            // outside the perimeter into open air and whip whiskers onto the outer wall; require 'Slope Lift'.
            let is_tpu_slot = sl.filament_type.to_ascii_uppercase().contains("TPU");
            if asb.forbid_normal_lift
                && !is_tpu_slot
                && (pol.enforce_cf_scarf_precision || pol.enforce_panoramic_gates)
                && eff_ztype.iter().any(|v| {
                    let lv = v.trim();
                    lv.eq_ignore_ascii_case("spiral lift") || lv.eq_ignore_ascii_case("auto lift")
                })
            {
                failures.push(format!(
                    "AST-08: 耗材槽 {} ({}) Z-hop 类型 {eff_ztype:?} 含高粘附/碳纤料禁用的 'Spiral Lift'/'Auto Lift' (外墙螺旋抬刀甩出外壁至空中拉出硬胡须与积料坨, 请改为 'Slope Lift')",
                    sl.slot_index, sl.filament_type
                ));
            }
            // AST-09: High-stickiness explicit deretraction_speed (<= retraction_speed, forbid 'nil')
            // and neat high-stickiness wipe/retract_before_wipe/retraction_length floor (PF-20261229-114521CF).
            let slot_stick = classify_material_metal_stickiness(&mkey);
            let slot_is_cf_ast = {
                let tag_u =
                    format!("{} {}", sl.filament_type, sl.filament_name).to_ascii_uppercase();
                tag_u.contains("-CF") || tag_u.contains("-GF") || tag_u.contains("CARBON")
            };
            if slot_stick == MetalStickiness::High && !is_tpu_slot {
                let raw_dspd_all = as_list_exact(ps.get("filament_deretraction_speed"));
                let d_stride = if raw_dspd_all.len() >= n_fil
                    && n_fil > 0
                    && raw_dspd_all.len().is_multiple_of(n_fil)
                {
                    raw_dspd_all.len() / n_fil
                } else {
                    1
                };
                let raw_d_seg: &[String] = if !raw_dspd_all.is_empty()
                    && idx0 * d_stride < raw_dspd_all.len()
                {
                    &raw_dspd_all[idx0 * d_stride..((idx0 + 1) * d_stride).min(raw_dspd_all.len())]
                } else {
                    &[]
                };
                let eff_rspd_min = rspd_nums.iter().filter_map(|&v| v).reduce(f64::min);
                if raw_d_seg.is_empty()
                    || raw_d_seg.iter().any(|s| {
                        let t = s.trim();
                        t.is_empty()
                            || t.eq_ignore_ascii_case("nil")
                            || parse_float_str(t).is_none()
                    })
                {
                    failures.push(format!(
                        "AST-09: 耗材槽 {} ({}) 高粘附料 filament_deretraction_speed={raw_d_seg:?} 留空或为 'nil' (将静默回退机台 50 mm/s > 回抽速 40 mm/s 泵入气泡瘤, 请显式设定 <= 回抽速)",
                        sl.slot_index, sl.filament_type
                    ));
                } else if let Some(r_min) = eff_rspd_min {
                    for s in raw_d_seg {
                        if let Some(dv) = parse_float_str(s)
                            && dv > 1e-6
                            && dv > r_min + 1e-6
                        {
                            failures.push(format!(
                                "AST-09: 耗材槽 {} ({}) 高粘附料补抽速度 filament_deretraction_speed={dv} mm/s > 回抽速度 {r_min} mm/s (复挤过快泵出瘤粒, 请设为 <= {r_min} mm/s)",
                                sl.slot_index, sl.filament_type
                            ));
                            break;
                        }
                    }
                }
                if !slot_is_cf_ast {
                    let eff_wipe = resolve_slot_array_effective("filament_wipe", "wipe", idx0);
                    if eff_wipe.is_empty() || eff_wipe.iter().any(|v| !is_true_flag_str(v)) {
                        failures.push(format!(
                            "AST-09: 耗材槽 {} ({}) 高粘非碳纤纯料未开启 filament_wipe='1' ({eff_wipe:?})",
                            sl.slot_index, sl.filament_type
                        ));
                    }
                    let eff_wd = resolve_slot_array_effective(
                        "filament_wipe_distance",
                        "wipe_distance",
                        idx0,
                    );
                    if eff_wd.is_empty()
                        || eff_wd
                            .iter()
                            .any(|v| parse_float_str(v).is_none_or(|x| x < 1.2 - 1e-6))
                    {
                        failures.push(format!(
                            "AST-09: 耗材槽 {} ({}) 高粘非碳纤纯料 filament_wipe_distance={eff_wd:?} < 1.2 mm",
                            sl.slot_index, sl.filament_type
                        ));
                    }
                    let eff_rbw = resolve_slot_array_effective(
                        "filament_retract_before_wipe",
                        "retract_before_wipe",
                        idx0,
                    );
                    if eff_rbw.is_empty()
                        || eff_rbw.iter().any(|v| {
                            parse_strict_pct_opt(Some(v))
                                .is_none_or(|x| x < 75.0 - 1e-6 || x > 85.0 + 1e-6)
                        })
                    {
                        failures.push(format!(
                            "AST-09: 耗材槽 {} ({}) 高粘非碳纤纯料 filament_retract_before_wipe={eff_rbw:?} 越出 [75%, 85%] 安全窗 (需兼顾残压释放与 SC-08 <=85%)",
                            sl.slot_index, sl.filament_type
                        ));
                    }
                    if rlen_nums.is_empty()
                        || rlen_nums.iter().any(|v| v.is_none_or(|x| x < 1.0 - 1e-6))
                    {
                        failures.push(format!(
                            "AST-09: 耗材槽 {} ({}) 高粘非碳纤纯料 filament_retraction_length={eff_rlen:?} < 1.0 mm",
                            sl.slot_index, sl.filament_type
                        ));
                    }
                }
            }
            // PA-02: Enforce explicit matching `M900 K<val>` in `filament_start_gcode` whenever `enable_pressure_advance=1`.
            {
                let epa_arr = as_list_exact(ps.get("enable_pressure_advance"));
                let pa_arr = as_list_exact(ps.get("pressure_advance"));
                let fsg_arr = as_list_exact(ps.get("filament_start_gcode"));
                let epa_on = epa_arr.get(idx0).is_some_and(|s| is_true_flag_str(s));
                let pa_val_opt = pa_arr.get(idx0).and_then(|s| parse_float_str(s));
                if epa_on
                    && let Some(pa_k) = pa_val_opt
                    && pa_k >= 0.0
                {
                    let fsg_str = fsg_arr.get(idx0).map(String::as_str).unwrap_or("");
                    let m900_ok = fsg_str.lines().any(|ln| {
                        let code = ln.split(';').next().unwrap_or("").trim();
                        if !code.starts_with("M900") && !code.contains(" M900 ") {
                            return false;
                        }
                        code.split_ascii_whitespace().any(|tok| {
                            tok.strip_prefix('K')
                                .and_then(parse_float_str)
                                .is_some_and(|kv| (kv - pa_k).abs() <= 0.001 + 1e-9)
                        })
                    });
                    if !m900_ok {
                        failures.push(format!(
                            "PA-02: 耗材槽 {} ({}) 已开启 enable_pressure_advance=1 (pressure_advance={pa_k}), 但 filament_start_gcode 缺少匹配的 M900 K{pa_k:.4} (偏差容限 <=0.001)",
                            sl.slot_index, sl.filament_type
                        ));
                    }
                    if let Some(fsnap) = fil_snaps.get(&sl.slot_index)
                        && let Some(snap_fsg_val) = fsnap.get("filament_start_gcode")
                    {
                        let snap_fsg = as_list_exact(Some(snap_fsg_val))
                            .first()
                            .cloned()
                            .unwrap_or_default();
                        if snap_fsg.trim() != fsg_str.trim() {
                            failures.push(format!(
                                "PA-02: 耗材槽 {} ({}) 双载体 filament_start_gcode 不一致 (project_settings vs filament_settings_{}.config)",
                                sl.slot_index, sl.filament_type, sl.slot_index
                            ));
                        }
                    }
                }
            }
            check_filament_dual_carrier(
                "AST",
                sl.slot_index,
                &[
                    "nozzle_temperature",
                    "nozzle_temperature_initial_layer",
                    "filament_retraction_length",
                    "filament_retraction_speed",
                    "filament_deretraction_speed",
                    "filament_retraction_minimum_travel",
                    "filament_retract_when_changing_layer",
                    "filament_z_hop",
                    "filament_z_hop_types",
                ],
                &[],
                &mut failures,
            );
        }

        if min_travel_speed_req <= 0.0 {
            min_travel_speed_req = 300.0;
        }
        if min_travel_accel_req <= 0.0 {
            min_travel_accel_req = 5000.0;
        }
        let raw_tspd = as_list_exact(ps.get("travel_speed"));
        let tspd_nums: Vec<Option<f64>> = raw_tspd.iter().map(|x| parse_float_str(x)).collect();
        if tspd_nums.is_empty()
            || tspd_nums
                .iter()
                .any(|v| v.is_none_or(|x| x < min_travel_speed_req - 1e-6))
        {
            failures.push(format!(
                "AST-04: project_settings.travel_speed={raw_tspd:?} < 防拉丝空移速度下限 {min_travel_speed_req} mm/s"
            ));
        }
        let raw_tacc = as_list_exact(ps.get("travel_acceleration"));
        let tacc_nums: Vec<Option<f64>> = raw_tacc.iter().map(|x| parse_float_str(x)).collect();
        if tacc_nums.is_empty()
            || tacc_nums
                .iter()
                .any(|v| v.is_none_or(|x| x < min_travel_accel_req - 1e-6))
        {
            failures.push(format!(
                "AST-04: project_settings.travel_acceleration={:?} < 下限 {min_travel_accel_req} mm/s²",
                ps.get("travel_acceleration")
            ));
        }

        let validate_detour_str = |label: &str, raw_detour_val: &str, target: &mut Vec<String>| {
            let rd = raw_detour_val.trim();
            if rd.is_empty() {
                target.push(format!(
                    "AST-04: {label} reduce_crossing_wall='1' 但缺少 max_travel_detour_distance (无界绕行将拉长空移诱发拉丝)"
                ));
            } else if rd.ends_with('%') {
                match parse_percent_strict_str(Some(rd)) {
                    Ok(dpct) if dpct > 0.0 && dpct <= 200.0 + 1e-6 => {}
                    _ => target.push(format!(
                        "AST-04: {label} max_travel_detour_distance={rd:?} 越出安全百分比窗 (0%, 200%]"
                    )),
                }
            } else {
                let dmm = parse_float_str(rd);
                if dmm.is_none_or(|v| v < 15.0 - 1e-6 || v > 80.0 + 1e-6) {
                    target.push(format!(
                        "AST-04: {label} max_travel_detour_distance={rd:?} 越出安全距离窗 [15, 80] mm (严禁置 '0' 无上限绕行)"
                    ));
                }
            }
        };

        let rcw_on = is_true_flag_val(ps.get("reduce_crossing_wall"));
        let ps_detour = ps
            .get("max_travel_detour_distance")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        if rcw_on {
            validate_detour_str("全局", &ps_detour, &mut failures);
        }

        let mut check_ast_override = |label: &str, mapping: &BTreeMap<String, String>| {
            if let Some(ts) = mapping.get("travel_speed") {
                let nums: Vec<Option<f64>> = ts
                    .split(',')
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .map(parse_float_str)
                    .collect();
                if nums.is_empty()
                    || nums
                        .iter()
                        .any(|v| v.is_none_or(|x| x < min_travel_speed_req - 1e-6))
                {
                    failures.push(format!(
                        "AST-04: {label} travel_speed={ts:?} < 防拉丝空移速度下限 {min_travel_speed_req} mm/s"
                    ));
                }
            }
            if let Some(ta) = mapping.get("travel_acceleration") {
                let nums: Vec<Option<f64>> = ta
                    .split(',')
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .map(parse_float_str)
                    .collect();
                if nums.is_empty()
                    || nums
                        .iter()
                        .any(|v| v.is_none_or(|x| x < min_travel_accel_req - 1e-6))
                {
                    failures.push(format!(
                        "AST-04: {label} travel_acceleration={ta:?} < 下限 {min_travel_accel_req} mm/s²"
                    ));
                }
            }
            let local_rcw = mapping
                .get("reduce_crossing_wall")
                .map(|s| is_true_flag_str(s))
                .unwrap_or(rcw_on);
            if let Some(md) = mapping.get("max_travel_detour_distance") {
                if local_rcw {
                    validate_detour_str(label, md, &mut failures);
                }
            } else if mapping.contains_key("reduce_crossing_wall") && local_rcw && !rcw_on {
                validate_detour_str(label, &ps_detour, &mut failures);
            }
        };
        for (oid_k, ometa) in &obj_id_to_meta {
            let nm = obj_id_to_name
                .get(oid_k)
                .map(String::as_str)
                .unwrap_or(oid_k);
            check_ast_override(&format!("对象 {nm:?}"), ometa);
        }
        for (&bidx_k, rlist) in &lcr_obj_ranges {
            for ropts in rlist {
                check_ast_override(&format!("layer_config_ranges object[{bidx_k}]"), ropts);
            }
        }
        let ast_req: &[&str] = if rcw_on {
            &["reduce_crossing_wall", "max_travel_detour_distance"]
        } else {
            &["reduce_crossing_wall"]
        };
        let ast_opt: &[&str] = if rcw_on {
            &["travel_speed", "travel_acceleration"]
        } else {
            &[
                "max_travel_detour_distance",
                "travel_speed",
                "travel_acceleration",
            ]
        };
        check_proc_dual_carrier("AST", ast_req, ast_opt, &mut failures);
    }

    // 6d-8. Pillar C (RPL-01..03, SRF-01..05)
    let mut deferred_multiwall_rim_tow: Vec<(i64, String, String)> = Vec::new();
    if pol.enforce_surface_finish_quality {
        if ps.contains_key("ironing_angle") {
            failures.push(
                "SRF-05: project_settings 包含 OrcaSlicer 专有键 'ironing_angle' (Bambu 原生键为 'ironing_direction')"
                    .to_string(),
            );
        }
        if proc_snap.is_some_and(|p| p.contains_key("ironing_angle")) {
            failures.push(
                "SRF-05: process_settings_1 包含不支持的 OrcaSlicer 专有键 'ironing_angle'"
                    .to_string(),
            );
        }
        for (oid_k, ometa) in &obj_id_to_meta {
            if ometa.contains_key("ironing_angle") {
                let nm = obj_id_to_name
                    .get(oid_k)
                    .map(String::as_str)
                    .unwrap_or(oid_k);
                failures.push(format!("SRF-05: 对象 {nm:?} 包含不支持键 'ironing_angle'"));
            }
        }
        for (&bidx_k, rlist) in &lcr_obj_ranges {
            for ropts in rlist {
                if ropts.contains_key("ironing_angle") {
                    failures.push(format!(
                        "SRF-05: layer_config_ranges object[{bidx_k}] 包含不支持键 'ironing_angle'"
                    ));
                }
            }
        }

        let mut sfb_list: Vec<_> = used_slot_indices_list
            .iter()
            .filter_map(|&si| {
                let sl = &filament_slots[si];
                solve_surface_finish_budget(&resolve_slot_bridge_material_key(
                    &sl.filament_type,
                    &sl.filament_name,
                ))
                .ok()
            })
            .collect();
        if sfb_list.is_empty()
            && let Ok(b) = solve_surface_finish_budget("bambu_petg_cf")
        {
            sfb_list.push(b);
        }
        let mut elastomer_slots: BTreeSet<usize> = BTreeSet::new();
        for &si in &used_slot_indices_list {
            let sl = &filament_slots[si];
            let mkey = resolve_slot_bridge_material_key(&sl.filament_type, &sl.filament_name);
            let is_el = get_material_profile(&mkey)
                .map(|m| m.is_elastomer)
                .unwrap_or_else(|_| {
                    format!("{} {}", sl.filament_type, sl.filament_name)
                        .to_uppercase()
                        .contains("TPU")
                });
            if is_el {
                elastomer_slots.insert(sl.slot_index);
            }
        }
        let has_elastomer_slot = !elastomer_slots.is_empty();

        let (mut ir_flow_lo, mut ir_flow_hi) = (
            sfb_list
                .iter()
                .map(|b| b.ironing_flow_range_pct.0 as f64)
                .fold(f64::NEG_INFINITY, f64::max),
            sfb_list
                .iter()
                .map(|b| b.ironing_flow_range_pct.1 as f64)
                .fold(f64::INFINITY, f64::min),
        );
        if ir_flow_lo > ir_flow_hi {
            ir_flow_lo = sfb_list[0].ironing_flow_range_pct.0 as f64;
            ir_flow_hi = sfb_list[0].ironing_flow_range_pct.1 as f64;
        }
        let (mut ir_spd_lo, mut ir_spd_hi) = (
            sfb_list
                .iter()
                .map(|b| b.ironing_speed_range_mm_s.0)
                .fold(f64::NEG_INFINITY, f64::max),
            sfb_list
                .iter()
                .map(|b| b.ironing_speed_range_mm_s.1)
                .fold(f64::INFINITY, f64::min),
        );
        if ir_spd_lo > ir_spd_hi {
            ir_spd_lo = sfb_list[0].ironing_speed_range_mm_s.0;
            ir_spd_hi = sfb_list[0].ironing_speed_range_mm_s.1;
        }
        let init_infill_max = sfb_list
            .iter()
            .map(|b| b.initial_layer_infill_speed_max_mm_s)
            .fold(f64::INFINITY, f64::min);

        let min_h1_rpl = round_n((0.50 * noz_d_brg).min(0.20), 3);
        let h1_srf = parse_float_val(ps.get("initial_layer_print_height"));
        let w1_srf = parse_float_val(ps.get("initial_layer_line_width"));
        if h1_srf.is_none_or(|v| v < min_h1_rpl - 1e-6) {
            failures.push(format!(
                "RPL-01: initial_layer_print_height={:?} < {min_h1_rpl:.2} mm (过薄首层易被床面微起伏放大成波浪纹)",
                ps.get("initial_layer_print_height")
            ));
        }
        if let (Some(h1), Some(w1)) = (h1_srf, w1_srf)
            && h1 > 0.0
            && (w1 / h1) > 3.0 + 1e-6
        {
            failures.push(format!(
                "RPL-01: 首层宽扁比 W_1/H_1={w1}/{h1}={:.2} > 3.00 (首层过扁侧挤起波浪纹)",
                w1 / h1
            ));
        }
        for sv in as_list_exact(ps.get("initial_layer_speed")) {
            if parse_float_str(&sv).is_none_or(|v| v > 50.0 + 1e-6) {
                failures.push(format!(
                    "RPL-02: initial_layer_speed={:?} > 50 mm/s",
                    ps.get("initial_layer_speed")
                ));
                break;
            }
        }
        for sv in as_list_exact(ps.get("initial_layer_infill_speed")) {
            if parse_float_str(&sv).is_none_or(|v| v > init_infill_max + 1e-6) {
                failures.push(format!(
                    "RPL-02: initial_layer_infill_speed={:?} > {init_infill_max} mm/s",
                    ps.get("initial_layer_infill_speed")
                ));
                break;
            }
        }
        if pol.enforce_seamless_bottom_fusion {
            let v1_wall_max = as_list_exact(ps.get("initial_layer_speed"))
                .iter()
                .filter_map(|s| parse_float_str(s))
                .fold(0.0_f64, f64::max)
                .max(20.0);
            let v1_inf_max = as_list_exact(ps.get("initial_layer_infill_speed"))
                .iter()
                .filter_map(|s| parse_float_str(s))
                .fold(0.0_f64, f64::max);
            let v1_inf_seamless_cap = (1.40 * v1_wall_max).clamp(35.0, 48.0);
            if v1_inf_max > v1_inf_seamless_cap + 1e-6 {
                failures.push(format!(
                    "BTM-GAP-02: initial_layer_infill_speed={v1_inf_max:.1} mm/s > 1.40×initial_layer_speed ({v1_inf_seamless_cap:.1} mm/s, 短距底面折返填充在 PA 作用下易欠挤留缝, 建议降至 <= 35 mm/s)"
                ));
            }
            if let Some(bsd_raw) = ps.get("bottom_surface_density") {
                let bsd_s = value_to_trimmed_string(bsd_raw);
                if let Some(pct) = parse_strict_pct_opt(Some(&bsd_s))
                    && pct < 99.5
                {
                    failures.push(format!(
                        "BTM-GAP-01: bottom_surface_density={bsd_s:?} < 100% (底面密度不足必然产生走线间隙)"
                    ));
                }
            }
            let k1_btm = parse_float_val(ps.get("initial_layer_flow_ratio")).unwrap_or(1.0);
            let h1_btm = h1_srf.unwrap_or(0.20).max(0.08);
            let w1_btm = w1_srf
                .unwrap_or(round_n(1.25 * noz_d_brg, 3))
                .max(h1_btm + 0.04);
            let raw_bed_btm = ps
                .get("curr_bed_type")
                .map(value_to_trimmed_string)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Engineering Plate".into());
            for &si in &used_slot_indices_list {
                let sl = &filament_slots[si];
                let fcal_sl = slot_flow_nums
                    .get(&sl.slot_index)
                    .and_then(|arr| arr.iter().copied().reduce(f64::min))
                    .unwrap_or(1.0);
                let mkey_btm =
                    resolve_slot_bridge_material_key(&sl.filament_type, &sl.filament_name);
                let mut bp = BottomFusionParams::defaults_for(&mkey_btm, &raw_bed_btm);
                bp.nozzle_diameter_mm = noz_d_brg;
                bp.initial_layer_line_width_mm = w1_btm;
                bp.initial_layer_height_mm = h1_btm;
                bp.initial_layer_speed_mm_s = v1_wall_max;
                bp.initial_layer_infill_speed_mm_s = v1_inf_max.max(v1_wall_max);
                bp.filament_flow_ratio = Some(fcal_sl);
                bp.initial_layer_flow_ratio = Some(k1_btm);
                bp.ambient = ambient;
                if let Ok(brep) = solve_bottom_fusion_budget(&bp)
                    && brep.effective_bottom_flow < brep.effective_bottom_flow_seamless_min - 1e-4
                {
                    failures.push(format!(
                        "BTM-GAP-01: 耗材槽 {} ({}) 等效底面流量 f_cal×k_1={fcal_sl:.4}×{k1_btm:.3}={:.4} < 无缝融合下限 {:.3} (底面走线尖隙未闭合易现纵向细缝, 建议首层流量比 >= {:.3} 并核验巡航流量校准)",
                        sl.slot_index,
                        sl.filament_type,
                        brep.effective_bottom_flow,
                        brep.effective_bottom_flow_seamless_min,
                        brep.k_seamless_recommended
                    ));
                }
            }
        }
        let raw_a1_srf = as_list_exact(ps.get("initial_layer_acceleration"));
        let a1_nums: Vec<Option<f64>> = raw_a1_srf.iter().map(|x| parse_float_str(x)).collect();
        if a1_nums.is_empty()
            || a1_nums
                .iter()
                .any(|v| v.is_none_or(|x| x <= 0.0 || x > 1000.0 + 1e-6))
        {
            failures.push(format!(
                "RPL-02: initial_layer_acceleration={:?} 须在 (0, 1000] mm/s² 内",
                ps.get("initial_layer_acceleration")
            ));
        }

        let raw_cf_layers = as_list_exact(ps.get("close_fan_the_first_x_layers"));
        let raw_ff_layers = as_list_exact(ps.get("full_fan_speed_layer"));
        for &si in &all_defined_slot_indices {
            let sl = &filament_slots[si];
            let idx0 = sl.slot_index - 1;
            let Ok(sfb) = solve_surface_finish_budget(&resolve_slot_bridge_material_key(
                &sl.filament_type,
                &sl.filament_name,
            )) else {
                continue;
            };
            let cf_v = raw_cf_layers.get(idx0).and_then(|s| parse_float_str(s));
            let ff_v = raw_ff_layers.get(idx0).and_then(|s| parse_float_str(s));
            let fmax_v = fan_max.get(idx0).and_then(|s| parse_float_str(s));
            if cf_v.is_none_or(|v| v < (sfb.close_fan_first_layers as f64) - 1e-6) {
                failures.push(format!(
                    "RPL-03: 耗材槽 {} ({}) close_fan_the_first_x_layers={cf_v:?} < {} 层 (过早吹风导致首层冷却卷边起波纹)",
                    sl.slot_index, sl.filament_type, sfb.close_fan_first_layers
                ));
            }
            if fmax_v.is_none_or(|v| v > 0.0)
                && let Some(cv) = cf_v
                && ff_v.is_none_or(|v| v <= cv + 1e-6)
            {
                failures.push(format!(
                    "RPL-03: 耗材槽 {} ({}) full_fan_speed_layer={ff_v:?} 必须严格大于 close_fan_the_first_x_layers={cv} (防断崖吹风阶跃)",
                    sl.slot_index, sl.filament_type
                ));
            }
            check_filament_dual_carrier(
                "RPL-03",
                sl.slot_index,
                &["close_fan_the_first_x_layers", "full_fan_speed_layer"],
                &["close_fan_the_first_x_layers"],
                &mut failures,
            );
        }

        let bot_pat = ps
            .get("bottom_surface_pattern")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        if bot_pat != "monotonic" {
            failures.push(format!(
                "SRF-01: bottom_surface_pattern={bot_pat:?} != 'monotonic'"
            ));
        }
        let top_pat_srf = ps
            .get("top_surface_pattern")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        if top_pat_srf != "monotonic" {
            failures.push(format!(
                "SRF-01: top_surface_pattern={top_pat_srf:?} != 'monotonic'"
            ));
        }
        if top_one_wall != "topmost" {
            failures.push(format!(
                "SRF-01: top_one_wall_type={top_one_wall:?} != 'topmost'"
            ));
        }
        let top_lw_lo = round_n(0.95 * noz_d_brg, 3);
        let top_lw_hi = round_n(1.10 * noz_d_brg, 3);
        let top_lw = parse_float_val(ps.get("top_surface_line_width"));
        if top_lw.is_none_or(|v| v < top_lw_lo - 1e-6 || v > top_lw_hi + 1e-6) {
            failures.push(format!(
                "SRF-02: top_surface_line_width={:?} 越出非熨烫极致顶面窗 [{top_lw_lo:.2}, {top_lw_hi:.2}] mm",
                ps.get("top_surface_line_width")
            ));
        }
        for sv in as_list_exact(ps.get("top_surface_speed")) {
            if parse_float_str(&sv).is_none_or(|v| v < 30.0 - 1e-6 || v > 55.0 + 1e-6) {
                failures.push(format!(
                    "SRF-02: 全局 top_surface_speed={:?} 越出 [30, 55] mm/s 稳定光泽窗",
                    ps.get("top_surface_speed")
                ));
                break;
            }
        }
        let raw_top_acc = as_list_exact(ps.get("top_surface_acceleration"));
        let top_acc_nums: Vec<Option<f64>> =
            raw_top_acc.iter().map(|x| parse_float_str(x)).collect();
        if top_acc_nums.is_empty()
            || top_acc_nums
                .iter()
                .any(|v| v.is_none_or(|x| x <= 0.0 || x > 2000.0 + 1e-6))
        {
            failures.push(format!(
                "SRF-02: top_surface_acceleration={:?} 须在 (0, 2000] mm/s² 内",
                ps.get("top_surface_acceleration")
            ));
        }

        let ir_type = ps
            .get("ironing_type")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        if !VALID_IRONING_TYPES.contains(&ir_type.as_str()) {
            failures.push(format!(
                "SRF-04: project_settings.ironing_type={ir_type:?} 非合法枚举 {VALID_IRONING_TYPES:?}"
            ));
        } else if ir_type != "no ironing" {
            if has_elastomer_slot {
                failures.push(format!(
                    "SRF-04: 弹性体耗材 (槽 {elastomer_slots:?}) 严禁开启熨烫 ironing_type={ir_type:?} (软弹体高温平底干熨必卷边撕皮)"
                ));
            } else if !pol.allow_ironing {
                failures.push(format!(
                    "SRF-04: 策略默认关闭熨烫 (allow_ironing=False), 但 project_settings.ironing_type={ir_type:?} != 'no ironing'"
                ));
            }
        }

        let global_tsp = ps
            .get("top_surface_pattern")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        let mut check_surface_and_ironing_override =
            |label: &str,
             mapping: &BTreeMap<String, String>,
             allow_armor_matte_hilbert: bool,
             is_object_scope: bool,
             obj_id_for_defer: Option<(i64, &str)>,
             bound_extruders: &BTreeSet<usize>| {
                if let Some(tss) = mapping.get("top_surface_speed") {
                    for sv in tss.split(',') {
                        if let Some(tv) = parse_float_str(sv)
                            && tv > 60.0 + 1e-6
                        {
                            failures.push(format!(
                                "SRF-02: {label} top_surface_speed={tv} mm/s > 60 mm/s"
                            ));
                            break;
                        }
                    }
                }
                if let Some(bp_raw) = mapping.get("bottom_surface_pattern") {
                    let bp = bp_raw.trim();
                    let is_delegated_to_bsp = is_object_scope
                        && pol.enforce_top_surface_pattern_tree
                        && (bp == "concentric" || bp == "archimedeanchords");
                    if bp != "monotonic" && !is_delegated_to_bsp {
                        failures.push(format!(
                            "SRF-01: {label} bottom_surface_pattern={bp:?} != 'monotonic'"
                        ));
                    }
                }
                if let Some(tp_raw) = mapping.get("top_surface_pattern") {
                    let tp = tp_raw.trim();
                    let is_sanctioned_armor_matte = allow_armor_matte_hilbert
                        && tp == "hilbertcurve"
                        && mapping
                            .get("fuzzy_skin")
                            .is_some_and(|s| s.trim().eq_ignore_ascii_case("contour"));
                    let is_delegated_to_tsp = is_object_scope
                        && pol.enforce_top_surface_pattern_tree
                        && (tp == "concentric" || tp == "archimedeanchords");
                    if tp != "monotonic" && !is_sanctioned_armor_matte && !is_delegated_to_tsp {
                        failures.push(format!(
                            "SRF-01: {label} top_surface_pattern={tp:?} != 'monotonic'"
                        ));
                    }
                }
                if let Some(tow_raw) = mapping.get("top_one_wall_type") {
                    let tow = tow_raw.trim();
                    let is_delegated_concentric_walls = is_object_scope
                        && pol.enforce_top_surface_pattern_tree
                        && tow == "not apply"
                        && mapping
                            .get("top_surface_pattern")
                            .is_some_and(|s| s.trim() == "concentric");
                    // Multi-wall (>=6 loops) object keeping global/object monotonic pattern may set
                    // object-level top_one_wall_type='not apply' ONLY when TSP confirms it is a true
                    // circular annular rim (is_annulus && C_out >= TSP_MIN_CIRCULARITY &&
                    // delta_R <= TSP_MAX_RADIAL_RUNOUT_DELTA_R), so 'topmost' single-wall stripping
                    // does not carve a narrow circular rim into diagonal sawtooth (SRF-GC-01).
                    // Global scope, non-circular objects, and 'all top' remain strictly prohibited.
                    let candidate_multiwall_rim = is_object_scope
                        && pol.enforce_top_surface_pattern_tree
                        && tow == "not apply"
                        && match mapping.get("top_surface_pattern") {
                            Some(s) => s.trim() == "monotonic",
                            None => global_tsp == "monotonic",
                        }
                        && mapping
                            .get("wall_loops")
                            .and_then(|s| parse_float_str(s))
                            .is_some_and(|w| w >= 6.0);
                    if candidate_multiwall_rim && let Some((oid_num, nm_str)) = obj_id_for_defer {
                        deferred_multiwall_rim_tow.push((
                            oid_num,
                            label.to_string(),
                            format!("{nm_str} top_one_wall_type={tow:?} != 'topmost'"),
                        ));
                    } else if tow != "topmost" && !is_delegated_concentric_walls {
                        failures.push(format!(
                            "SRF-01: {label} top_one_wall_type={tow:?} != 'topmost'"
                        ));
                    }
                }
                if let Some(olw_s) = mapping.get("top_surface_line_width") {
                    let olw = parse_float_str(olw_s);
                    if olw.is_none_or(|v| v < top_lw_lo - 1e-6 || v > top_lw_hi + 1e-6) {
                        failures.push(format!(
                            "SRF-02: {label} top_surface_line_width={olw_s:?} 越出 [{top_lw_lo:.2}, {top_lw_hi:.2}] mm"
                        ));
                    }
                }
                if let Some(ta_s) = mapping.get("top_surface_acceleration") {
                    let t_nums: Vec<Option<f64>> = ta_s
                        .split(',')
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .map(parse_float_str)
                        .collect();
                    if t_nums.is_empty()
                        || t_nums
                            .iter()
                            .any(|v| v.is_none_or(|x| x <= 0.0 || x > 2000.0 + 1e-6))
                    {
                        failures.push(format!(
                            "SRF-02: {label} top_surface_acceleration={ta_s:?} 须在 (0, 2000] mm/s² 内"
                        ));
                    }
                }
                if mapping.contains_key("initial_layer_print_height")
                    || mapping.contains_key("initial_layer_line_width")
                {
                    let oh1 = if mapping.contains_key("initial_layer_print_height") {
                        mapping
                            .get("initial_layer_print_height")
                            .and_then(|s| parse_float_str(s))
                    } else {
                        h1_srf
                    };
                    let ow1 = if mapping.contains_key("initial_layer_line_width") {
                        mapping
                            .get("initial_layer_line_width")
                            .and_then(|s| parse_float_str(s))
                    } else {
                        w1_srf
                    };
                    if let Some(h1_s) = mapping.get("initial_layer_print_height")
                        && oh1.is_none_or(|v| v < min_h1_rpl - 1e-6)
                    {
                        failures.push(format!(
                            "RPL-01: {label} initial_layer_print_height={h1_s:?} < {min_h1_rpl:.2} mm"
                        ));
                    }
                    if let (Some(h1), Some(w1)) = (oh1, ow1)
                        && h1 > 0.0
                        && (w1 / h1) > 3.0 + 1e-6
                    {
                        failures.push(format!(
                            "RPL-01: {label} 首层宽扁比 W_1/H_1={w1}/{h1}={:.2} > 3.00",
                            w1 / h1
                        ));
                    }
                }
                if let Some(ils) = mapping.get("initial_layer_speed") {
                    for sv in ils.split(',') {
                        if parse_float_str(sv).is_none_or(|v| v > 50.0 + 1e-6) {
                            failures.push(format!(
                                "RPL-02: {label} initial_layer_speed={ils:?} > 50 mm/s"
                            ));
                            break;
                        }
                    }
                }
                if let Some(ilis) = mapping.get("initial_layer_infill_speed") {
                    for sv in ilis.split(',') {
                        if parse_float_str(sv).is_none_or(|v| v > init_infill_max + 1e-6) {
                            failures.push(format!(
                                "RPL-02: {label} initial_layer_infill_speed={ilis:?} > {init_infill_max} mm/s"
                            ));
                            break;
                        }
                    }
                }
                if let Some(ila) = mapping.get("initial_layer_acceleration") {
                    let a_nums: Vec<Option<f64>> = ila
                        .split(',')
                        .map(str::trim)
                        .filter(|p| !p.is_empty())
                        .map(parse_float_str)
                        .collect();
                    if a_nums.is_empty()
                        || a_nums
                            .iter()
                            .any(|v| v.is_none_or(|x| x <= 0.0 || x > 1000.0 + 1e-6))
                    {
                        failures.push(format!(
                            "RPL-02: {label} initial_layer_acceleration={ila:?} 须在 (0, 1000] mm/s² 内"
                        ));
                    }
                }
                if let Some(oit_raw) = mapping.get("ironing_type") {
                    let oit = oit_raw.trim();
                    if !VALID_IRONING_TYPES.contains(&oit) {
                        failures.push(format!("SRF-04: {label} ironing_type={oit:?} 非合法枚举"));
                    } else if oit != "no ironing" {
                        let el_hit: Vec<usize> = bound_extruders
                            .intersection(&elastomer_slots)
                            .copied()
                            .collect();
                        if !el_hit.is_empty() {
                            failures.push(format!(
                                "SRF-04: {label} 绑定弹性体耗材槽 {el_hit:?}, 严禁开启熨烫 ironing_type={oit:?}"
                            ));
                        } else if !pol.allow_ironing {
                            failures.push(format!(
                                "SRF-04: {label} 偷开熨烫 ironing_type={oit:?} (allow_ironing=False)"
                            ));
                        }
                    }
                }
                if let Some(ip_raw) = mapping.get("ironing_pattern")
                    && !VALID_IRONING_PATTERNS.contains(&ip_raw.trim())
                {
                    failures.push(format!(
                        "SRF-05: {label} ironing_pattern={ip_raw:?} 不在 0/0 往返合法枚举 {VALID_IRONING_PATTERNS:?}"
                    ));
                }
                if let Some(id_raw) = mapping.get("ironing_direction")
                    && parse_float_str(id_raw).is_none()
                {
                    failures.push(format!("SRF-05: {label} ironing_direction={id_raw:?} 非法"));
                }
                if let Some(if_raw) = mapping.get("ironing_flow") {
                    match parse_percent_strict_str(Some(if_raw)) {
                        Ok(v) if v >= ir_flow_lo - 1e-6 && v <= ir_flow_hi + 1e-6 => {}
                        _ => failures.push(format!(
                            "SRF-05: {label} ironing_flow={if_raw:?} 越出 Ironing-Ready 窗 [{ir_flow_lo}%, {ir_flow_hi}%]"
                        )),
                    }
                }
                if let Some(is_raw) = mapping.get("ironing_speed") {
                    let ois = parse_float_str(is_raw);
                    if ois.is_none_or(|v| v < ir_spd_lo - 1e-6 || v > ir_spd_hi + 1e-6) {
                        failures.push(format!(
                            "SRF-05: {label} ironing_speed={is_raw:?} 越出 [{ir_spd_lo}, {ir_spd_hi}] mm/s"
                        ));
                    }
                }
                if let Some(isp_raw) = mapping.get("ironing_spacing") {
                    let oisp = parse_float_str(isp_raw);
                    if oisp.is_none_or(|v| {
                        v < IRN_SPACING_RANGE_MM.0 - 1e-6 || v > IRN_SPACING_RANGE_MM.1 + 1e-6
                    }) {
                        failures.push(format!(
                            "SRF-05: {label} ironing_spacing={isp_raw:?} 越出 [{}, {}] mm",
                            IRN_SPACING_RANGE_MM.0, IRN_SPACING_RANGE_MM.1
                        ));
                    }
                }
                if let Some(iin_raw) = mapping.get("ironing_inset") {
                    let oiin = parse_float_str(iin_raw);
                    if oiin.is_none_or(|v| {
                        v < IRN_INSET_RANGE_MM.0 - 1e-6 || v > IRN_INSET_RANGE_MM.1 + 1e-6
                    }) {
                        failures.push(format!(
                            "SRF-05: {label} ironing_inset={iin_raw:?} 越出 [{}, {}] mm",
                            IRN_INSET_RANGE_MM.0, IRN_INSET_RANGE_MM.1
                        ));
                    }
                }
            };

        for (oid_k, ometa) in &obj_id_to_meta {
            let nm = obj_id_to_name
                .get(oid_k)
                .map(String::as_str)
                .unwrap_or(oid_k);
            let exts: BTreeSet<usize> = obj_to_extruders
                .get(oid_k)
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or_else(|| [1usize].into_iter().collect());
            let obj_id_pair = oid_k.parse::<i64>().ok().map(|v| (v, nm));
            check_surface_and_ironing_override(
                &format!("对象 {nm:?}"),
                ometa,
                true,
                true,
                obj_id_pair,
                &exts,
            );
        }
        for (&bidx_k, rlist) in &lcr_obj_ranges {
            let base_exts: BTreeSet<usize> = build_idx_to_oid_str
                .get(&bidx_k)
                .and_then(|oid| obj_to_extruders.get(oid))
                .filter(|s| !s.is_empty())
                .cloned()
                .unwrap_or_else(|| {
                    used_slot_indices_list
                        .iter()
                        .map(|&i| filament_slots[i].slot_index)
                        .collect()
                });
            for ropts in rlist {
                let r_exts: BTreeSet<usize> = ropts
                    .get("extruder")
                    .and_then(|s| parse_float_str(s))
                    .map(|v| v.round() as i64)
                    .filter(|&v| v >= 1)
                    .map(|v| [v as usize].into_iter().collect())
                    .unwrap_or_else(|| base_exts.clone());
                check_surface_and_ironing_override(
                    &format!("layer_config_ranges object[{bidx_k}]"),
                    ropts,
                    false,
                    false,
                    None,
                    &r_exts,
                );
            }
        }

        let ir_pat = ps
            .get("ironing_pattern")
            .map(value_to_trimmed_string)
            .unwrap_or_default();
        if !VALID_IRONING_PATTERNS.contains(&ir_pat.as_str()) {
            failures.push(format!(
                "SRF-05: project_settings.ironing_pattern={ir_pat:?} 不在 Bambu CLI 0/0 往返合法枚举 {VALID_IRONING_PATTERNS:?} ('rectilinear' 会被静默替换为 'zig-zag'!)"
            ));
        }
        if parse_float_val(ps.get("ironing_direction")).is_none() {
            failures.push(format!(
                "SRF-05: project_settings.ironing_direction={:?} 缺失或非法 (须显式写入如 '45')",
                ps.get("ironing_direction")
            ));
        }
        match parse_percent_strict_val(ps.get("ironing_flow")) {
            Ok(v) if v >= ir_flow_lo - 1e-6 && v <= ir_flow_hi + 1e-6 => {}
            _ => failures.push(format!(
                "SRF-05: project_settings.ironing_flow={:?} 越出 Ironing-Ready 安全窗 [{ir_flow_lo}%, {ir_flow_hi}%] (高于上限在 PETG/PETG-CF 上极易推泥翻车)",
                ps.get("ironing_flow")
            )),
        }
        if parse_float_val(ps.get("ironing_speed"))
            .is_none_or(|v| v < ir_spd_lo - 1e-6 || v > ir_spd_hi + 1e-6)
        {
            failures.push(format!(
                "SRF-05: project_settings.ironing_speed={:?} 越出 [{ir_spd_lo}, {ir_spd_hi}] mm/s",
                ps.get("ironing_speed")
            ));
        }
        if parse_float_val(ps.get("ironing_spacing"))
            .is_none_or(|v| v < IRN_SPACING_RANGE_MM.0 - 1e-6 || v > IRN_SPACING_RANGE_MM.1 + 1e-6)
        {
            failures.push(format!(
                "SRF-05: project_settings.ironing_spacing={:?} 越出 [{}, {}] mm",
                ps.get("ironing_spacing"),
                IRN_SPACING_RANGE_MM.0,
                IRN_SPACING_RANGE_MM.1
            ));
        }
        if parse_float_val(ps.get("ironing_inset"))
            .is_none_or(|v| v < IRN_INSET_RANGE_MM.0 - 1e-6 || v > IRN_INSET_RANGE_MM.1 + 1e-6)
        {
            failures.push(format!(
                "SRF-05: project_settings.ironing_inset={:?} 越出 [{}, {}] mm",
                ps.get("ironing_inset"),
                IRN_INSET_RANGE_MM.0,
                IRN_INSET_RANGE_MM.1
            ));
        }

        check_proc_dual_carrier(
            "SRF",
            &[
                "bottom_surface_pattern",
                "top_surface_pattern",
                "top_one_wall_type",
                "top_surface_line_width",
                "top_surface_speed",
                "top_surface_acceleration",
                "initial_layer_speed",
                "initial_layer_infill_speed",
                "initial_layer_line_width",
                "initial_layer_print_height",
                "initial_layer_acceleration",
                "ironing_type",
                "ironing_pattern",
                "ironing_direction",
                "ironing_flow",
                "ironing_speed",
                "ironing_spacing",
                "ironing_inset",
            ],
            &[],
            &mut failures,
        );
    }

    // 6d-9. Pillar D (CHD-01..05)
    let pillar_d_active = pol.enforce_anti_chord_pulling
        || pol.forbid_outer_first_wall_sequence
        || pol.forbid_overhang_1_4_speed_above_outer_wall;
    if pillar_d_active {
        for bad_k in [
            "slow_down_layers",
            "elefant_foot_compensation_layers",
            "overhang_reverse",
            "hole_to_polyhole",
        ] {
            if ps.contains_key(bad_k) {
                failures.push(format!(
                    "CHD: project_settings 包含 Bambu Studio 不支持的 OrcaSlicer 专有键 {bad_k:?}"
                ));
            }
            if proc_snap.is_some_and(|p| p.contains_key(bad_k)) {
                failures.push(format!(
                    "CHD: process_settings_1 包含不支持的 OrcaSlicer 专有键 {bad_k:?}"
                ));
            }
            for (oid_k, ometa) in &obj_id_to_meta {
                if ometa.contains_key(bad_k) {
                    let nm = obj_id_to_name
                        .get(oid_k)
                        .map(String::as_str)
                        .unwrap_or(oid_k);
                    failures.push(format!("CHD: 对象 {nm:?} 包含不支持键 {bad_k:?}"));
                }
            }
            for (&bidx_k, rlist) in &lcr_obj_ranges {
                for ropts in rlist {
                    if ropts.contains_key(bad_k) {
                        failures.push(format!(
                            "CHD: layer_config_ranges object[{bidx_k}] 包含不支持键 {bad_k:?}"
                        ));
                    }
                }
            }
        }

        if pol.forbid_outer_first_wall_sequence || pol.enforce_anti_chord_pulling {
            if wall_sequence.eq_ignore_ascii_case("outer wall/inner wall") {
                failures.push(
                    "CHD-01: project_settings.wall_sequence='outer wall/inner wall' 令内凹圆孔首打悬空无侧向内墙锚固, 极易整圈抽弦"
                        .to_string(),
                );
            }
            if let Some(p) = proc_snap
                && let Some(ws_v) = p.get("wall_sequence")
            {
                let snap_ws = value_to_trimmed_string(ws_v);
                if snap_ws.eq_ignore_ascii_case("outer wall/inner wall") {
                    failures.push(
                        "CHD-01: process_settings_1.wall_sequence='outer wall/inner wall' 禁止"
                            .to_string(),
                    );
                } else if snap_ws != wall_sequence {
                    failures.push(format!(
                        "CHD-01 双载体分裂 (wall_sequence): project_settings={wall_sequence:?} != process_settings_1={snap_ws:?}"
                    ));
                }
            }
            for (oid_k, ometa) in &obj_id_to_meta {
                if ometa
                    .get("wall_sequence")
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case("outer wall/inner wall"))
                {
                    let nm = obj_id_to_name
                        .get(oid_k)
                        .map(String::as_str)
                        .unwrap_or(oid_k);
                    failures.push(format!(
                        "CHD-01: 对象 {nm:?} wall_sequence='outer wall/inner wall' 禁止"
                    ));
                }
            }
            for (&bidx_k, rlist) in &lcr_obj_ranges {
                for ropts in rlist {
                    if ropts
                        .get("wall_sequence")
                        .is_some_and(|s| s.trim().eq_ignore_ascii_case("outer wall/inner wall"))
                    {
                        failures.push(format!(
                            "CHD-01: layer_config_ranges object[{bidx_k}] wall_sequence='outer wall/inner wall' 禁止"
                        ));
                    }
                }
            }
        }

        if pol.enforce_anti_chord_pulling {
            check_proc_dual_carrier(
                "CHD",
                &[
                    "wall_sequence",
                    "precise_outer_wall",
                    "elefant_foot_compensation",
                    "overhang_1_4_speed",
                    "outer_wall_speed",
                ],
                &[],
                &mut failures,
            );
            if is_true_flag_val(ps.get("precise_outer_wall")) {
                failures.push(
                    "CHD-01: precise_outer_wall='1' 削弱内凹孔侧向咬合, 策略要求置 '0'".to_string(),
                );
            }
            if let Some(efc_chd) = parse_float_val(ps.get("elefant_foot_compensation"))
                && efc_chd > 1e-6
            {
                failures.push(format!(
                    "CHD-02: elefant_foot_compensation={efc_chd} mm > 0 令第 2 层内凹圆孔净悬空抽弦 (须置 '0')"
                ));
            }
            for (oid_k, ometa) in &obj_id_to_meta {
                let oname = obj_id_to_name
                    .get(oid_k)
                    .map(String::as_str)
                    .unwrap_or(oid_k);
                if ometa
                    .get("precise_outer_wall")
                    .is_some_and(|s| is_true_flag_str(s))
                {
                    failures.push(format!(
                        "CHD-01: 对象 {oname:?} precise_outer_wall='1' 禁止"
                    ));
                }
                if let Some(oefc) = ometa
                    .get("elefant_foot_compensation")
                    .and_then(|s| parse_float_str(s))
                    && oefc > 1e-6
                {
                    failures.push(format!(
                        "CHD-02: 对象 {oname:?} elefant_foot_compensation={oefc} mm > 0 禁止"
                    ));
                }
            }
            for (&bidx_k, rlist) in &lcr_obj_ranges {
                for ropts in rlist {
                    if ropts
                        .get("precise_outer_wall")
                        .is_some_and(|s| is_true_flag_str(s))
                    {
                        failures.push(format!(
                            "CHD-01: layer_config_ranges object[{bidx_k}] precise_outer_wall='1' 禁止"
                        ));
                    }
                    if let Some(refc) = ropts
                        .get("elefant_foot_compensation")
                        .and_then(|s| parse_float_str(s))
                        && refc > 1e-6
                    {
                        failures.push(format!(
                            "CHD-02: layer_config_ranges object[{bidx_k}] elefant_foot_compensation={refc} mm > 0 禁止"
                        ));
                    }
                }
            }

            let raw_bed_chd = ps
                .get("curr_bed_type")
                .map(value_to_trimmed_string)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Engineering Plate".to_string());
            let k1_min_chd = if raw_bed_chd.to_ascii_lowercase().contains("textured") {
                1.02
            } else {
                1.00
            };
            if let Some(k1_g) = parse_float_val(ps.get("initial_layer_flow_ratio"))
                && k1_g < k1_min_chd - 1e-6
            {
                failures.push(format!(
                    "CHD-03: 热床 {raw_bed_chd:?} 上 initial_layer_flow_ratio={k1_g} < 压实粘附下限 {k1_min_chd:.2}, 首层内凹圆孔压实不足极易抽弦起翘"
                ));
            }
            for (oid_k, ometa) in &obj_id_to_meta {
                if let Some(ok1) = ometa
                    .get("initial_layer_flow_ratio")
                    .and_then(|s| parse_float_str(s))
                    && ok1 < k1_min_chd - 1e-6
                {
                    let nm = obj_id_to_name
                        .get(oid_k)
                        .map(String::as_str)
                        .unwrap_or(oid_k);
                    failures.push(format!(
                        "CHD-03: 对象 {nm:?} initial_layer_flow_ratio={ok1} < {k1_min_chd:.2}"
                    ));
                }
            }
            for (&bidx_k, rlist) in &lcr_obj_ranges {
                for ropts in rlist {
                    if let Some(rk1) = ropts
                        .get("initial_layer_flow_ratio")
                        .and_then(|s| parse_float_str(s))
                        && rk1 < k1_min_chd - 1e-6
                    {
                        failures.push(format!(
                            "CHD-03: layer_config_ranges object[{bidx_k}] initial_layer_flow_ratio={rk1} < {k1_min_chd:.2}"
                        ));
                    }
                }
            }
        }

        if pol.forbid_overhang_1_4_speed_above_outer_wall || pol.enforce_anti_chord_pulling {
            let mut check_ov14_vs_ow =
                |label: &str, ov_raw_list: &[String], ow_raw_list: &[String]| {
                    if ov_raw_list.is_empty() || ow_raw_list.is_empty() {
                        return;
                    }
                    for (sidx, ov_s) in ov_raw_list.iter().enumerate() {
                        let Some(ov_v) = parse_float_str(ov_s) else {
                            continue;
                        };
                        if ov_v <= 0.0 {
                            continue;
                        }
                        let ow_s = ow_raw_list.get(sidx).unwrap_or(&ow_raw_list[0]);
                        if let Some(ow_v) = parse_float_str(ow_s)
                            && ow_v > 0.0
                            && ov_v > ow_v + 1e-6
                        {
                            failures.push(format!(
                                "CHD-05: {label} 槽{sidx} overhang_1_4_speed={ov_v} mm/s > outer_wall_speed={ow_v} mm/s (悬垂段反超外墙速会瞬间引爆内凹斜壁抽弦)"
                            ));
                            break;
                        }
                    }
                };
            let g_ov14_list = as_list_exact(ps.get("overhang_1_4_speed"));
            let g_ow_list = as_list_exact(ps.get("outer_wall_speed"));
            check_ov14_vs_ow("全局 project_settings", &g_ov14_list, &g_ow_list);
            if let Some(p) = proc_snap
                && p.contains_key("overhang_1_4_speed")
            {
                let p_ow = as_list_exact(p.get("outer_wall_speed"));
                check_ov14_vs_ow(
                    "process_settings_1",
                    &as_list_exact(p.get("overhang_1_4_speed")),
                    if p_ow.is_empty() { &g_ow_list } else { &p_ow },
                );
            }
            for (oid_k, ometa) in &obj_id_to_meta {
                if ometa.contains_key("overhang_1_4_speed")
                    || ometa.contains_key("outer_wall_speed")
                {
                    let o_ov14: Vec<String> = ometa
                        .get("overhang_1_4_speed")
                        .map(|s| {
                            s.split(',')
                                .map(|x| x.trim().to_string())
                                .filter(|x| !x.is_empty())
                                .collect()
                        })
                        .filter(|v: &Vec<String>| !v.is_empty())
                        .unwrap_or_else(|| g_ov14_list.clone());
                    let o_ow: Vec<String> = ometa
                        .get("outer_wall_speed")
                        .map(|s| {
                            s.split(',')
                                .map(|x| x.trim().to_string())
                                .filter(|x| !x.is_empty())
                                .collect()
                        })
                        .filter(|v: &Vec<String>| !v.is_empty())
                        .unwrap_or_else(|| g_ow_list.clone());
                    let nm = obj_id_to_name
                        .get(oid_k)
                        .map(String::as_str)
                        .unwrap_or(oid_k);
                    check_ov14_vs_ow(&format!("对象 {nm:?}"), &o_ov14, &o_ow);
                }
            }
            for (&bidx_k, rlist) in &lcr_obj_ranges {
                let ometa_c = build_idx_to_oid_str
                    .get(&bidx_k)
                    .and_then(|oid| obj_id_to_meta.get(oid));
                let base_ov14: Vec<String> = ometa_c
                    .and_then(|m| m.get("overhang_1_4_speed"))
                    .map(|s| {
                        s.split(',')
                            .map(|x| x.trim().to_string())
                            .filter(|x| !x.is_empty())
                            .collect()
                    })
                    .filter(|v: &Vec<String>| !v.is_empty())
                    .unwrap_or_else(|| g_ov14_list.clone());
                let base_ow: Vec<String> = ometa_c
                    .and_then(|m| m.get("outer_wall_speed"))
                    .map(|s| {
                        s.split(',')
                            .map(|x| x.trim().to_string())
                            .filter(|x| !x.is_empty())
                            .collect()
                    })
                    .filter(|v: &Vec<String>| !v.is_empty())
                    .unwrap_or_else(|| g_ow_list.clone());
                for ropts in rlist {
                    if ropts.contains_key("overhang_1_4_speed")
                        || ropts.contains_key("outer_wall_speed")
                    {
                        let r_ov14: Vec<String> = ropts
                            .get("overhang_1_4_speed")
                            .map(|s| {
                                s.split(',')
                                    .map(|x| x.trim().to_string())
                                    .filter(|x| !x.is_empty())
                                    .collect()
                            })
                            .filter(|v: &Vec<String>| !v.is_empty())
                            .unwrap_or_else(|| base_ov14.clone());
                        let r_ow: Vec<String> = ropts
                            .get("outer_wall_speed")
                            .map(|s| {
                                s.split(',')
                                    .map(|x| x.trim().to_string())
                                    .filter(|x| !x.is_empty())
                                    .collect()
                            })
                            .filter(|v: &Vec<String>| !v.is_empty())
                            .unwrap_or_else(|| base_ow.clone());
                        check_ov14_vs_ow(
                            &format!("layer_config_ranges object[{bidx_k}]"),
                            &r_ov14,
                            &r_ow,
                        );
                    }
                }
            }
        }
    }

    if let Some(min_ov_thr) = pol.min_overhang_fan_threshold_pct {
        for (idx, raw_th) in ov_thresh.iter().enumerate() {
            let th_val = parse_float_str(raw_th);
            let fmax_val = fan_max.get(idx).and_then(|s| parse_float_str(s));
            let ov_val = ov_fan.get(idx).and_then(|s| parse_float_str(s));
            if let Some(tv) = th_val
                && tv < min_ov_thr
                && (fmax_val.is_none()
                    || ov_val.is_none()
                    || (ov_val.unwrap() - fmax_val.unwrap()) > 15.0)
            {
                failures.push(format!(
                    "耗材槽 {}: 悬垂风扇阈值 overhang_fan_threshold={raw_th} 过低 (< {min_ov_thr}%, 常规风 {fmax_val:?}% -> 悬垂风 {ov_val:?}%), 极易引发斜壁风控狂飙",
                    idx + 1
                ));
            }
        }
    }

    // Pillars 10-16 + OHC + TSP/ILA/DLM
    let six_opts = SixPillarsStaticOptions {
        plate_centers: &expected_centers,
        bed_width_mm: bed_w,
        bed_depth_mm: bed_d,
        enforce_warping_thermal_shock: pol.enforce_warping_thermal_shock,
        min_warping_sf: pol.min_warping_sf,
        enforce_tipping_stability: pol.enforce_tipping_stability,
        min_tipping_sf: pol.min_tipping_sf,
        max_unbrimmed_slenderness_h_over_d: pol.max_unbrimmed_slenderness_h_over_d,
        enforce_min_layer_time_cooling: pol.enforce_min_layer_time_cooling,
        enforce_plate_layout_safety: pol.enforce_plate_layout_safety,
        forbid_single_color_prime_tower: pol.forbid_single_color_prime_tower,
        enforce_dimensional_precision: pol.enforce_dimensional_precision,
        strict_precision_shrink_window: pol.strict_precision_shrink_window,
        enforce_cf_hardened_nozzle: pol.enforce_cf_hardened_nozzle,
        enforce_provenance_integrity: pol.enforce_provenance_integrity,
        enforce_safe_speed_bounds: pol.enforce_safe_speed_bounds,
        forbid_bridge_speedup: pol.forbid_bridge_speedup,
        max_spd_outer_wall_speed_mm_s: pol.max_spd_outer_wall_speed_mm_s,
        max_spd_outer_wall_accel_mm_s2: pol.max_spd_outer_wall_accel_mm_s2,
        max_spd_internal_mvs_ratio: pol.max_spd_internal_mvs_ratio,
        enforce_overhang_cooling_coupling: pol.enforce_overhang_cooling_coupling,
        max_overhang_cantilever_for_50pct_fan: pol.max_overhang_cantilever_for_50pct_fan,
        overhang_cooling_min_area_mm2: pol.overhang_cooling_min_area_mm2,
        require_detect_overhang_wall: pol.require_detect_overhang_wall,
        enforce_top_surface_pattern_tree: pol.enforce_top_surface_pattern_tree,
        enforce_seamless_bottom_fusion: pol.enforce_seamless_bottom_fusion,
        enforce_interlayer_adhesion_window: pol.enforce_interlayer_adhesion_window,
        enforce_delamination_safety: pol.enforce_delamination_safety,
        min_dlm_safety_factor: pol.min_dlm_safety_factor,
        min_ila_as_printed_ratio: pol.min_ila_as_printed_ratio,
        max_inner_wall_core_temp_drop_c: pol.max_inner_wall_core_temp_drop_c,
        forbid_brim: pol.forbid_brim,
        ambient,
        precomputed_mesh_integrity: precomputed_mesh_integrity.as_ref(),
    };
    // Run read-only heavy static audit suites concurrently across cores, merging in exact deterministic order.
    let all_ext_for_gui: BTreeSet<usize> = obj_to_extruders
        .values()
        .flat_map(|s| s.iter().copied())
        .collect();
    let run_gui = pol.enforce_gui_slot_resolution || pol.enforce_project_preset_naming;

    let (six_rep, (((tsp_opt, bsp_opt), irn_opt), (pano_opt, gui_opt))) = rayon::join(
        || audit_six_pillars_static(&ctx, &six_opts),
        || {
            rayon::join(
                || {
                    if pol.enforce_top_surface_pattern_tree {
                        let ((t, b), ir) = rayon::join(
                            || {
                                rayon::join(
                                    || {
                                        audit_top_surface_pattern_carriers_with_opts(
                                            &ctx,
                                            true,
                                            0.05,
                                            20.0,
                                            pol.enforce_seamless_bottom_fusion,
                                        )
                                    },
                                    || {
                                        audit_bottom_surface_pattern_carriers_with_opts(
                                            &ctx,
                                            0.05,
                                            1.0,
                                            pol.enforce_seamless_bottom_fusion,
                                        )
                                    },
                                )
                            },
                            || audit_ironing_carriers(&ctx, 0.05, 1.0, ironing_scenario),
                        );
                        ((Some(t), Some(b)), Some(ir))
                    } else {
                        ((None, None), None)
                    }
                },
                || {
                    rayon::join(
                        || {
                            pol.enforce_panoramic_gates.then(|| {
                                audit_panoramic_3mf_static(
                                    &ctx,
                                    enclosure_state,
                                    pol.forbid_double_elephant_foot,
                                )
                            })
                        },
                        || {
                            run_gui.then(|| {
                                let sys_dir = default_bambu_system_filaments_dir();
                                evaluate_gui_slot_resolution_from_parsed(
                                    archive_path,
                                    ps,
                                    fil_snaps,
                                    proc_snap,
                                    &ctx.snap_parse_errors,
                                    Some(&all_ext_for_gui),
                                    sys_dir.as_deref(),
                                    pol.enforce_project_preset_naming,
                                    pol.max_filament_preset_name_chars,
                                    pol.max_filament_preset_display_cols,
                                    pol.max_process_preset_name_chars,
                                    pol.max_process_preset_display_cols,
                                )
                            })
                        },
                    )
                },
            )
        },
    );

    for sf_msg in &six_rep.failures {
        if !failures.contains(sf_msg) {
            failures.push(sf_msg.clone());
        }
    }

    // Track-1 TSP + BSP + IRN sync & Exhaustive Per-Plate × Per-Object × Per-Part Audit Matrix (ENUM-01 / ENUM-02)
    let mut surface_warnings: Vec<String> = Vec::new();
    if let Some(ref tsp_t1) = tsp_opt {
        for tf in &tsp_t1.failures {
            if !failures.contains(tf) {
                failures.push(tf.clone());
            }
        }
        for tw in &tsp_t1.warnings {
            if !surface_warnings.contains(tw) {
                surface_warnings.push(tw.clone());
            }
        }
    }
    for (oid_num, label, _detail) in &deferred_multiwall_rim_tow {
        let is_circular_annular_rim = tsp_opt.is_some()
            && ctx.object_world_meshes.get(oid_num).is_some_and(|mesh| {
                let base_w_top = (noz_d_brg * 1.05).clamp(0.38, 0.60);
                crate::geometry::mesh_topology::analyze_top_surface_regions_core(
                    &mesh.verts,
                    &mesh.tris,
                    0.05,
                    base_w_top,
                    20.0,
                )
                .is_ok_and(|topo| {
                    topo.regions.iter().any(|r| {
                        r.is_annulus
                            && r.outer_circularity >= TSP_MIN_CIRCULARITY - 1e-9
                            && r.radial_runout_delta_r <= TSP_MAX_RADIAL_RUNOUT_DELTA_R + 1e-9
                    })
                })
            });
        if !is_circular_annular_rim {
            failures.push(format!(
                "SRF-01: {label} top_one_wall_type=\"not apply\" != 'topmost' (仅允许含同心圆环窄缘 C_out>={TSP_MIN_CIRCULARITY:.2}, delta_R<={TSP_MAX_RADIAL_RUNOUT_DELTA_R:.2} 且 wall_loops>=6 的对象保留多墙)"
            ));
        }
    }
    if let Some(ref bsp_t1) = bsp_opt {
        for bf in &bsp_t1.failures {
            if !failures.contains(bf) {
                failures.push(bf.clone());
            }
        }
    }
    let irn_audited_oids: BTreeSet<i64> = irn_opt
        .as_ref()
        .map(|ir| ir.audited_object_ids.clone())
        .unwrap_or_default();
    if let Some(irn_t1) = irn_opt {
        for irf in irn_t1.failures {
            if !failures.contains(&irf) {
                failures.push(irf);
            }
        }
    }
    let pano_audited_oids: BTreeSet<i64> = pano_opt
        .as_ref()
        .map(|p| p.audited_object_ids.clone())
        .unwrap_or_default();

    // Exhaustive per-object × per-<part> × per-LCR anti-shadowing sweep:
    // Guarantees that NO individual <part> inside a multi-part object and NO LCR range
    // can shadow another part or smuggle illegal overrides past ANY rule family.
    let mut oid_to_lcr_count: BTreeMap<i64, usize> = BTreeMap::new();
    let mut lcr_binding_bad_oids: BTreeSet<i64> = BTreeSet::new();
    for (&bidx_k, rlist) in &lcr_obj_ranges {
        if let Some(oid_str) = build_idx_to_oid_str.get(&bidx_k)
            && let Ok(oid_i) = oid_str.parse::<i64>()
        {
            *oid_to_lcr_count.entry(oid_i).or_insert(0) += rlist.len();
        } else {
            let msg = format!(
                "ENUM-02: layer_config_ranges.xml object[{bidx_k}] 未映射到任何有效的 3D/3dmodel.model <build><item> / model_settings 对象"
            );
            if !failures.contains(&msg) {
                failures.push(msg);
            }
        }
    }
    // Verify <build><item> <-> model_settings.objects bijection (ENUM-02)
    let mut build_oids_set: BTreeSet<i64> = BTreeSet::new();
    let mut oid_to_bidx: BTreeMap<i64, usize> = BTreeMap::new();
    for (&bidx_i, oid_str) in &build_idx_to_oid_str {
        if let Ok(oid_i) = oid_str.parse::<i64>() {
            build_oids_set.insert(oid_i);
            oid_to_bidx.insert(oid_i, bidx_i);
            if !ctx.model_settings.objects.contains_key(&oid_i) {
                let msg = format!(
                    "ENUM-02: 3D/3dmodel.model <build><item objectid=\"{oid_i}\"> 在 model_settings.config 中无对应 <object> 记录"
                );
                if !failures.contains(&msg) {
                    failures.push(msg);
                }
            }
        }
    }

    let g_lh_part = parse_float_val(ps.get("layer_height")).unwrap_or(0.20);
    let g_ow_part = parse_float_val(ps.get("outer_wall_line_width")).unwrap_or(0.45);
    let g_iw_part = parse_float_val(ps.get("inner_wall_line_width")).unwrap_or(0.45);
    let mut vlh_audited_oids: BTreeSet<i64> = BTreeSet::new();
    let mut strength_audited_oids: BTreeSet<i64> = BTreeSet::new();
    let mut seam_scarf_audited_oids: BTreeSet<i64> = BTreeSet::new();
    let mut anti_stringing_audited_oids: BTreeSet<i64> = BTreeSet::new();
    let mut surface_finish_audited_oids: BTreeSet<i64> = BTreeSet::new();
    let mut chord_overhang_audited_oids: BTreeSet<i64> = BTreeSet::new();

    let mut push_unique_fail = |msg: String| {
        if !failures.contains(&msg) {
            failures.push(msg);
        }
    };

    // Unified Per-Object Full-Carrier Audit Engine (ENUM-01/02 + zero carrier blind spots):
    // Visits EVERY non-modifier object across ALL plates and audits ALL 3 carrier levels
    // (<object>, EVERY <part>, AND EVERY bound LCR <range>) across ALL 6 core rule domains
    // (Strength, Seam/Scarf, Anti-Stringing, Surface Finish, Chord/Overhang/Bridge, VLH).
    // Each domain records `*_audited_oids.insert(oid)` ONLY after its own full-carrier pass completes.
    for (&oid, om) in &ctx.model_settings.objects {
        if om.is_modifier_only {
            continue;
        }
        let oname = &om.name;
        if !build_oids_set.contains(&oid) {
            lcr_binding_bad_oids.insert(oid);
            push_unique_fail(format!(
                "ENUM-02: model_settings 对象 object_id={oid} ({oname:?}) 在 3D/3dmodel.model <build> 中无对应 <item>"
            ));
        }

        // Resolve whether this object uses a CF/GF filament slot (for scarf clearance & gap bounds).
        let ftypes_carrier = as_list_exact(ps.get("filament_type"));
        let obj_ex_list: Vec<usize> = {
            let mut exs = BTreeSet::new();
            if let Some(ex_s) = om.own_meta.get("extruder")
                && let Ok(ex_i) = ex_s.trim().parse::<usize>()
                && ex_i >= 1
            {
                exs.insert(ex_i - 1);
            }
            for part in &om.parts {
                if let Some(ex_s) = part.meta.get("extruder")
                    && let Ok(ex_i) = ex_s.trim().parse::<usize>()
                    && ex_i >= 1
                {
                    exs.insert(ex_i - 1);
                }
            }
            if exs.is_empty() {
                exs.insert(0);
            }
            exs.into_iter().collect()
        };
        let obj_is_cf = obj_ex_list.iter().any(|&idx| {
            ftypes_carrier.get(idx).is_some_and(|ft| {
                let ftu = ft.to_ascii_uppercase();
                ftu.contains("CF") || ftu.contains("GF")
            })
        });
        let obj_is_sticky = obj_ex_list.iter().any(|&idx| {
            slot_stickiness_by_idx
                .get(&(idx + 1))
                .copied()
                .unwrap_or(MetalStickiness::Low)
                == MetalStickiness::High
        });
        let obj_scarf_gap_max = if obj_is_cf {
            SCARF_MAX_GAP_PCT_CF
        } else {
            SCARF_MAX_GAP_PCT_GENERAL
        };

        // Collect all carriers for this object: <object>, every <part>, and every bound LCR <range>.
        #[allow(clippy::type_complexity)]
        let mut carriers: Vec<(String, &BTreeMap<String, String>, Option<f64>, bool)> = Vec::new();
        carriers.push((
            format!("对象 object[{oid}] ({oname:?})"),
            &om.own_meta,
            None,
            false,
        ));
        for part in &om.parts {
            carriers.push((
                format!("对象 object[{oid}] ({oname:?}) / part[{}]", part.part_id),
                &part.meta,
                None,
                false,
            ));
        }
        if let Some(&bidx_obj) = oid_to_bidx.get(&oid)
            && let Some(rlist) = lcr_obj_ranges.get(&bidx_obj)
        {
            for (ridx, ropts) in rlist.iter().enumerate() {
                let r_lh = ropts.get("layer_height").and_then(|s| parse_float_str(s));
                let z0 = ropts.get("__min_z__").map(String::as_str).unwrap_or("?");
                let z1 = ropts.get("__max_z__").map(String::as_str).unwrap_or("?");
                carriers.push((
                    format!(
                        "对象 object[{oid}] ({oname:?}) / layer_config_ranges[{bidx_obj}][{ridx}][{z0}..{z1}]"
                    ),
                    ropts,
                    r_lh,
                    true,
                ));
            }
        }

        // ---- Domain 1: Strength (STR-01..08) & Anti-Buildup (NOZ-02) across <object>, every <part>, every <range> ----
        let g_wl_part_dom = parse_float_val(ps.get("wall_loops"))
            .filter(|&v| v >= 1.0)
            .map(|v| v.round() as usize)
            .unwrap_or(2);
        for (clbl, cm, r_lh, is_lcr) in &carriers {
            if let Some(min_wl) = pol.min_wall_loops
                && let Some(raw_pwl) = cm.get("wall_loops")
            {
                let pwl = parse_float_str(raw_pwl);
                if pwl.is_none_or(|v| v < (min_wl as f64) - 1e-6) {
                    push_unique_fail(format!("STR-01: {clbl} wall_loops={raw_pwl:?} < {min_wl}"));
                }
                if let (Some(min_tw), Some(w)) = (pol.min_perimeter_wall_mm, pwl)
                    && w >= 1.0
                {
                    let plh = r_lh
                        .or_else(|| cm.get("layer_height").and_then(|s| parse_float_str(s)))
                        .unwrap_or(g_lh_part);
                    let pow = cm
                        .get("outer_wall_line_width")
                        .and_then(|s| parse_float_str(s))
                        .unwrap_or(g_ow_part);
                    let piw = cm
                        .get("inner_wall_line_width")
                        .and_then(|s| parse_float_str(s))
                        .unwrap_or(g_iw_part);
                    let tw =
                        pow + ((w.round() as i64 - 1) as f64) * (piw - plh * ONE_MINUS_PI_OVER_4);
                    if tw < min_tw - 1e-4 {
                        push_unique_fail(format!(
                            "STR-01: {clbl} 单侧有效壁厚 {tw:.3} mm < 下限 {min_tw:.2} mm"
                        ));
                    }
                }
            }
            if let Some(min_tl) = pol.min_top_shell_layers
                && let Some(raw_ptl) = cm.get("top_shell_layers")
                && parse_float_str(raw_ptl).is_none_or(|v| v < (min_tl as f64) - 1e-6)
            {
                push_unique_fail(format!(
                    "STR-02: {clbl} top_shell_layers={raw_ptl:?} < {min_tl}"
                ));
            }
            if let Some(min_bl) = pol.min_bottom_shell_layers
                && let Some(raw_pbl) = cm.get("bottom_shell_layers")
                && parse_float_str(raw_pbl).is_none_or(|v| v < (min_bl as f64) - 1e-6)
            {
                push_unique_fail(format!(
                    "STR-02: {clbl} bottom_shell_layers={raw_pbl:?} < {min_bl}"
                ));
            }
            if let Some(ppat) = cm.get("sparse_infill_pattern") {
                let ppl = ppat.trim().to_ascii_lowercase();
                if pol.forbid_crossing_infill_patterns
                    && FORBIDDEN_CROSSING_INFILL_PATTERNS
                        .iter()
                        .any(|b| b.eq_ignore_ascii_case(&ppl))
                {
                    push_unique_fail(format!(
                        "STR-03: {clbl} 禁止自交叉填充 sparse_infill_pattern={ppat:?}"
                    ));
                }
                if !pol.allowed_structural_infill_patterns.is_empty()
                    && !pol
                        .allowed_structural_infill_patterns
                        .iter()
                        .any(|a| a.eq_ignore_ascii_case(&ppl))
                {
                    push_unique_fail(format!(
                        "STR-03: {clbl} sparse_infill_pattern={ppat:?} 不在白名单"
                    ));
                }
            }
            if let Some(min_den) = pol.min_sparse_infill_density_pct
                && let Some(pden) = cm.get("sparse_infill_density")
                && parse_percent_strict_str(Some(pden))
                    .ok()
                    .is_none_or(|v| v < min_den - 1e-6)
            {
                push_unique_fail(format!(
                    "STR-03: {clbl} sparse_infill_density={pden:?} < {min_den}%"
                ));
            }
            if let Some(max_hr) = pol.max_layer_height_nozzle_ratio
                && let Some(plh_s) = cm.get("layer_height")
                && let Some(plh) = parse_float_str(plh_s)
                && plh / noz_d_brg > max_hr + 1e-6
            {
                push_unique_fail(format!(
                    "STR-04: {clbl} layer_height={plh} mm > {max_hr}*D_n"
                ));
            }
            if (pol.enforce_infill_wall_overlap_floor || pol.enforce_anti_buildup_budget)
                && let Some(raw_ov) = cm.get("infill_wall_overlap")
            {
                let ov_floor = if obj_is_cf {
                    pol.infill_wall_overlap_floor_cf_pct
                } else {
                    pol.infill_wall_overlap_floor_general_pct
                };
                match parse_percent_strict_str(Some(raw_ov)) {
                    Err(_) => {
                        push_unique_fail(format!(
                            "STR-06: {clbl} infill_wall_overlap={raw_ov:?} 非法百分比"
                        ));
                    }
                    Ok(v) => {
                        if pol.enforce_infill_wall_overlap_floor && v < ov_floor - 1e-6 {
                            push_unique_fail(format!(
                                "STR-06: {clbl} infill_wall_overlap={raw_ov:?} < {ov_floor}% 咬合底线"
                            ));
                        }
                        if pol.enforce_anti_buildup_budget {
                            let eff_wl_c = cm
                                .get("wall_loops")
                                .and_then(|s| parse_float_str(s))
                                .filter(|&x| x >= 1.0)
                                .map(|x| x.round() as usize)
                                .unwrap_or(g_wl_part_dom);
                            let ov_cap: f64 = if obj_is_cf {
                                if eff_wl_c >= 4 { 15.0 } else { 18.0 }
                            } else if obj_is_sticky {
                                18.0
                            } else {
                                22.0
                            };
                            if v > ov_cap + 1e-6 {
                                push_unique_fail(format!(
                                    "NOZ-02: {clbl} infill_wall_overlap={raw_ov:?} > 防积料上限 {ov_cap:.0}% (墙-填充交界过挤凸脊易刮粘热端)"
                                ));
                            }
                        }
                    }
                }
            }
            // STR-08: Nominal-layer (H >= 0.45*D_n) line-width weld-neck floor across ALL carriers
            if pol.enforce_structural_slicing_strength {
                let eff_h_c = r_lh
                    .or_else(|| cm.get("layer_height").and_then(|s| parse_float_str(s)))
                    .unwrap_or(g_lh_part);
                if eff_h_c >= 0.45 * noz_d_brg - 1e-6 {
                    let min_iw_w = round_n(1.00 * noz_d_brg, 3);
                    let min_ow_w = round_n(0.95 * noz_d_brg, 3);
                    if let Some(s) = cm.get("inner_wall_line_width")
                        && let Some(vw) = parse_float_str(s)
                        && vw > 0.0
                        && vw < min_iw_w - 1e-6
                    {
                        push_unique_fail(format!(
                            "STR-08: {clbl} (H={eff_h_c:.2} mm) inner_wall_line_width={vw:.2} mm < 焊颈下限 {min_iw_w:.2} mm"
                        ));
                    }
                    if let Some(s) = cm.get("outer_wall_line_width")
                        && let Some(vw) = parse_float_str(s)
                        && vw > 0.0
                        && vw < min_ow_w - 1e-6
                    {
                        push_unique_fail(format!(
                            "STR-08: {clbl} (H={eff_h_c:.2} mm) outer_wall_line_width={vw:.2} mm < 焊颈下限 {min_ow_w:.2} mm"
                        ));
                    }
                    // Allow narrow post-bridge sealing LCR rules (which carry bridge_flow/bridge_speed
                    // or slow bridge-sealing internal_solid_infill_speed <= 45 mm/s).
                    let is_bridge_sealing_lcr = *is_lcr
                        && (cm.contains_key("bridge_flow")
                            || cm.contains_key("bridge_speed")
                            || cm.contains_key("top_surface_speed")
                            || cm
                                .get("internal_solid_infill_speed")
                                .and_then(|s| parse_float_str(s.split(',').next().unwrap_or("")))
                                .is_some_and(|v| v > 0.0 && v <= 45.0));
                    if !is_bridge_sealing_lcr
                        && let Some(s) = cm.get("internal_solid_infill_line_width")
                        && let Some(vw) = parse_float_str(s)
                        && vw > 0.0
                        && vw < min_ow_w - 1e-6
                    {
                        push_unique_fail(format!(
                            "STR-08: {clbl} (H={eff_h_c:.2} mm) internal_solid_infill_line_width={vw:.2} mm < 焊颈下限 {min_ow_w:.2} mm"
                        ));
                    }
                }
            }
        }
        strength_audited_oids.insert(oid);

        // ---- Domain 2: Seam & Scarf (SC-01..11 / SCARF-CF-01) across ALL carriers ----
        if pol.enforce_scarf_seam_quality {
            for (clbl, cm, r_lh, is_lcr) in &carriers {
                if let Some(sst) = cm.get("seam_slope_type") {
                    let sstl = sst.trim().to_ascii_lowercase();
                    if sstl.is_empty() || sstl == "none" {
                        push_unique_fail(format!(
                            "SC-01: {clbl} 偷关斜接缝 seam_slope_type={sst:?} (策略禁止退化为直缝)"
                        ));
                    } else if !VALID_SCARF_SEAM_TYPES.contains(&sstl.as_str()) {
                        push_unique_fail(format!(
                            "SC-01: {clbl} seam_slope_type={sst:?} 非合法斜接缝枚举"
                        ));
                    }
                }
                if let Some(raw_len) = cm.get("seam_slope_min_length")
                    && parse_strict_float_str(raw_len).is_none_or(|v| {
                        v < SCARF_MIN_LENGTH_MM - 1e-6 || v > SCARF_MAX_LENGTH_MM + 1e-6
                    })
                {
                    push_unique_fail(format!(
                        "SC-09a: {clbl} seam_slope_min_length={raw_len:?} 越出 [{SCARF_MIN_LENGTH_MM}, {SCARF_MAX_LENGTH_MM}] mm"
                    ));
                }
                if let Some(raw_st) = cm.get("seam_slope_steps") {
                    let eff_h = r_lh
                        .or_else(|| cm.get("layer_height").and_then(|s| parse_float_str(s)))
                        .unwrap_or(g_lh_part);
                    // On thin CF or high-stickiness LCR bands (<= 0.36 * nozzle_d, e.g. 0.144 mm @ 0.40, 0.216 mm @ 0.60),
                    // vlh_smoothing intentionally lowers steps (>= 6) to keep vertical step clearance >= 7.5 um
                    // and outer scarf median step length >= 0.95 mm (SC-13).
                    let min_steps_req = if *is_lcr
                        && (obj_is_cf || obj_is_sticky)
                        && eff_h <= VLH_THIN_LAYER_MAX_H_NOZZLE_RATIO * noz_d_brg + 0.001
                    {
                        6.0
                    } else {
                        SCARF_MIN_STEPS
                    };
                    if parse_float_str(raw_st).is_none_or(|v| v < min_steps_req - 1e-6) {
                        push_unique_fail(format!(
                            "SC-04: {clbl} seam_slope_steps={raw_st:?} < {min_steps_req}"
                        ));
                    }
                }
                if let Some(raw_gap) = cm.get("seam_slope_gap")
                    && parse_strict_pct_opt(Some(raw_gap)).is_none_or(|v| {
                        v < SCARF_MIN_GAP_PCT - 1e-6 || v > obj_scarf_gap_max + 1e-6
                    })
                {
                    push_unique_fail(format!(
                        "SC-09b: {clbl} seam_slope_gap={raw_gap:?} 越出 [{SCARF_MIN_GAP_PCT}%, {obj_scarf_gap_max}%]"
                    ));
                }
                if let Some(raw_sh) = cm.get("seam_slope_start_height") {
                    let eff_h = r_lh
                        .or_else(|| cm.get("layer_height").and_then(|s| parse_float_str(s)))
                        .unwrap_or(g_lh_part);
                    match parse_strict_pct_opt(Some(raw_sh)) {
                        None => push_unique_fail(format!(
                            "SCARF-CF-01: {clbl} seam_slope_start_height={raw_sh:?} 非合法百分比"
                        )),
                        Some(pct) => {
                            if obj_is_cf
                                && (pct / 100.0) * eff_h * 1000.0
                                    < VLH_SCARF_MIN_CLEARANCE_CF_UM - 0.5
                            {
                                push_unique_fail(format!(
                                    "SCARF-CF-01: {clbl} (H={eff_h:.2}mm) seam_slope_start_height={raw_sh:?} 清隙低于 {VLH_SCARF_MIN_CLEARANCE_CF_UM} μm"
                                ));
                            }
                        }
                    }
                }
                if cm
                    .get("seam_placement_away_from_overhangs")
                    .is_some_and(|s| !is_true_flag_str(s))
                {
                    push_unique_fail(format!(
                        "SC-05: {clbl} 偷关 seam_placement_away_from_overhangs='0'"
                    ));
                }
                if cm
                    .get("role_base_wipe_speed")
                    .is_some_and(|s| !is_true_flag_str(s))
                {
                    push_unique_fail(format!("SC-06: {clbl} 偷关 role_base_wipe_speed='0'"));
                }
                if cm
                    .get("apply_scarf_seam_on_circles")
                    .is_some_and(|s| !is_true_flag_str(s))
                {
                    push_unique_fail(format!(
                        "SC-04: {clbl} 偷关 apply_scarf_seam_on_circles='0'"
                    ));
                }
            }
        }
        seam_scarf_audited_oids.insert(oid);

        // ---- Domain 3: Anti-Stringing (AST-01..07) across ALL carriers ----
        for (clbl, cm, _r_lh, _is_lcr) in &carriers {
            if let Some(rm) = cm.get("reduce_infill_retraction_mode")
                && !VALID_REDUCE_INFILL_RETRACTION_MODES.contains(&rm.trim())
            {
                push_unique_fail(format!(
                    "{clbl}: reduce_infill_retraction_mode={rm:?} 非合法枚举"
                ));
            }
            if pol.forbid_sticky_infill_retraction_skip {
                let is_skip = cm
                    .get("reduce_infill_retraction")
                    .is_some_and(|s| is_true_flag_str(s))
                    || cm
                        .get("reduce_infill_retraction_mode")
                        .is_some_and(|s| s.trim().eq_ignore_ascii_case("enabled"));
                if is_skip {
                    push_unique_fail(format!(
                        "AST-04: {clbl} 偷开粘性料填充跳过回抽 (reduce_infill_retraction)"
                    ));
                }
            }
            if pol.enforce_anti_stringing_controls
                && let Some(raw_wd) = cm.get("wipe_distance")
            {
                let wd_max = if obj_is_cf {
                    SCARF_WIPE_DISTANCE_MAX_MM_CF
                } else {
                    SCARF_WIPE_DISTANCE_MAX_MM_GENERAL
                };
                for seg in raw_wd.split(',') {
                    if parse_float_str(seg)
                        .is_none_or(|v| v < SCARF_WIPE_DISTANCE_MIN_MM - 1e-6 || v > wd_max + 1e-6)
                    {
                        push_unique_fail(format!(
                            "AST-03: {clbl} wipe_distance={raw_wd:?} 越出 [{SCARF_WIPE_DISTANCE_MIN_MM}, {wd_max}] mm"
                        ));
                        break;
                    }
                }
            }
            if pol.enforce_anti_stringing_controls
                && let Some(raw_rbw) = cm.get("retract_before_wipe")
            {
                for seg in raw_rbw.split(',') {
                    if parse_strict_pct_opt(Some(seg)).is_none_or(|v| {
                        v < SCARF_RETRACT_BEFORE_WIPE_MIN_PCT - 1e-6
                            || v > SCARF_RETRACT_BEFORE_WIPE_MAX_PCT + 1e-6
                    }) {
                        push_unique_fail(format!(
                            "AST-03: {clbl} retract_before_wipe={raw_rbw:?} 越出 [{SCARF_RETRACT_BEFORE_WIPE_MIN_PCT}%, {SCARF_RETRACT_BEFORE_WIPE_MAX_PCT}%]"
                        ));
                        break;
                    }
                }
            }
        }
        anti_stringing_audited_oids.insert(oid);

        // ---- Domain 4: Surface Finish & Guardrails (SRF-01..06) across ALL carriers ----
        for (clbl, cm, _r_lh, _is_lcr) in &carriers {
            for &bad_k in FORBIDDEN_ORCASLICER_KEYS {
                if cm.contains_key(bad_k) {
                    push_unique_fail(format!(
                        "{clbl} 包含 OrcaSlicer 专有键 {bad_k:?} (Bambu Studio CLI 往返丢弃, 严禁写入)"
                    ));
                }
            }
            for ek in [
                "top_one_wall_type",
                "top_surface_pattern",
                "bottom_surface_pattern",
            ] {
                if let Some(ev) = cm.get(ek)
                    && !ev.trim().is_empty()
                {
                    let allowed = if ek == "top_one_wall_type" {
                        VALID_TOP_ONE_WALL_TYPES
                    } else {
                        VALID_SURFACE_PATTERNS
                    };
                    if !allowed.contains(&ev.trim()) {
                        push_unique_fail(format!(
                            "{clbl}: {ek}={ev:?} 非 Bambu Studio 合法枚举值 {allowed:?}"
                        ));
                    }
                }
            }
            if let Some(pwg) = cm.get("wall_generator")
                && !VALID_WALL_GENERATORS.contains(&pwg.trim())
            {
                push_unique_fail(format!("SRF-01: {clbl}: wall_generator={pwg:?} 非合法枚举"));
            }
            if pol.forbid_support
                && cm
                    .get("enable_support")
                    .is_some_and(|s| is_true_flag_str(s))
            {
                push_unique_fail(format!("{clbl} 启用了支撑覆写: enable_support=1"));
            }
            if pol.enforce_surface_finish_quality {
                if cm
                    .get("z_direction_outwall_speed_continuous")
                    .is_some_and(|s| !is_true_flag_str(s))
                {
                    push_unique_fail(format!(
                        "SRF-02: {clbl} 偷关 z_direction_outwall_speed_continuous='0'"
                    ));
                }
                if cm
                    .get("smooth_speed_discontinuity_area")
                    .is_some_and(|s| !is_true_flag_str(s))
                {
                    push_unique_fail(format!(
                        "SRF-02: {clbl} 偷关 smooth_speed_discontinuity_area='0'"
                    ));
                }
            }
            if let Some(raw_tsf) = cm.get("top_solid_infill_flow_ratio") {
                let vals: Vec<Option<f64>> = raw_tsf.split(',').map(parse_float_str).collect();
                if vals.is_empty() || vals.iter().any(Option::is_none) {
                    push_unique_fail(format!(
                        "{clbl}: top_solid_infill_flow_ratio={raw_tsf:?} 非法"
                    ));
                } else {
                    let nums: Vec<f64> = vals.into_iter().flatten().collect();
                    let mn = nums.iter().copied().fold(f64::INFINITY, f64::min);
                    let mx = nums.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                    if let Some(lim) = pol.min_top_solid_infill_flow_ratio
                        && mn < lim - 1e-6
                    {
                        push_unique_fail(format!(
                            "{clbl}: top_solid_infill_flow_ratio={nums:?} < {lim:.2}"
                        ));
                    }
                    if let Some(lim) = pol.max_top_solid_infill_flow_ratio
                        && mx > lim + 1e-6
                    {
                        push_unique_fail(format!(
                            "{clbl}: top_solid_infill_flow_ratio={nums:?} > {lim:.2}"
                        ));
                    }
                }
            }
            if pol.enforce_anti_buildup_budget {
                if let Some(isp_raw) = cm.get("internal_solid_infill_pattern")
                    && !isp_raw.trim().is_empty()
                {
                    let ispl = isp_raw.trim().to_ascii_lowercase();
                    if !matches!(
                        ispl.as_str(),
                        "monotonic"
                            | "monotonicline"
                            | "zig-zag"
                            | "concentric"
                            | "alignedrectilinear"
                    ) {
                        push_unique_fail(format!(
                            "NOZ-01: {clbl} internal_solid_infill_pattern={isp_raw:?} 属于禁止的交叉/起脊实心填充 (请设为 'monotonic')"
                        ));
                    }
                }
                if let Some(raw_bsf) = cm.get("bottom_solid_infill_flow_ratio") {
                    let vals: Vec<Option<f64>> = raw_bsf.split(',').map(parse_float_str).collect();
                    if vals.is_empty() || vals.iter().any(Option::is_none) {
                        push_unique_fail(format!(
                            "NOZ-02: {clbl}: bottom_solid_infill_flow_ratio={raw_bsf:?} 非法"
                        ));
                    } else {
                        let nums: Vec<f64> = vals.into_iter().flatten().collect();
                        let mn = nums.iter().copied().fold(f64::INFINITY, f64::min);
                        let mx = nums.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                        if mn < 0.92 - 1e-6 || mx > 1.05 + 1e-6 {
                            push_unique_fail(format!(
                                "NOZ-02: {clbl}: bottom_solid_infill_flow_ratio={nums:?} 越出 [0.92, 1.05]"
                            ));
                        }
                    }
                }
            }
        }
        surface_finish_audited_oids.insert(oid);

        // ---- Domain 5: Chord Pulling / Overhang / Bridge (CHD-01..05 + BRG) across ALL carriers ----
        for (clbl, cm, _r_lh, _is_lcr) in &carriers {
            if (pol.forbid_outer_first_wall_sequence || pol.enforce_anti_chord_pulling)
                && cm
                    .get("wall_sequence")
                    .is_some_and(|s| s.trim().eq_ignore_ascii_case("outer wall/inner wall"))
            {
                push_unique_fail(format!(
                    "CHD-01: {clbl} wall_sequence='outer wall/inner wall' 禁止"
                ));
            }
            if (pol.forbid_precise_outer_wall || pol.enforce_anti_chord_pulling)
                && cm
                    .get("precise_outer_wall")
                    .is_some_and(|s| is_true_flag_str(s))
            {
                push_unique_fail(format!("CHD-01: {clbl} 偷开 precise_outer_wall='1' 禁止"));
            }
            if (pol.forbid_double_elephant_foot || pol.enforce_anti_chord_pulling)
                && let Some(pefc) = cm
                    .get("elefant_foot_compensation")
                    .and_then(|s| parse_float_str(s))
                && pefc > 1e-6
            {
                push_unique_fail(format!(
                    "CHD-02: {clbl} elefant_foot_compensation={pefc} mm > 0 禁止"
                ));
            }
            if pol.require_detect_overhang_wall
                && cm
                    .get("detect_overhang_wall")
                    .is_some_and(|s| !is_true_flag_str(s))
            {
                push_unique_fail(format!("OHC-01: {clbl} 偷关 detect_overhang_wall='0'"));
            }
            if pol.forbid_thick_bridges
                && cm.get("thick_bridges").is_some_and(|s| is_true_flag_str(s))
            {
                push_unique_fail(format!("{clbl} 偷开 thick_bridges='1' (禁厚桥门禁拦截)"));
            }
        }
        chord_overhang_audited_oids.insert(oid);

        // ---- Domain 6: VLH carrier integrity & effective layer_height sanity ----
        for (clbl, cm, _r_lh, _is_lcr) in &carriers {
            if let Some(raw_lh) = cm.get("layer_height")
                && parse_float_str(raw_lh).is_none_or(|v| v <= 0.0)
            {
                push_unique_fail(format!("VLH-01: {clbl} layer_height={raw_lh:?} 非法"));
            }
        }
        vlh_audited_oids.insert(oid);
    }

    let global_tp_inv = ps
        .get("top_surface_pattern")
        .map(value_to_trimmed_string)
        .unwrap_or_default();
    let global_bp_inv = ps
        .get("bottom_surface_pattern")
        .map(value_to_trimmed_string)
        .unwrap_or_default();
    let global_tow_inv = ps
        .get("top_one_wall_type")
        .map(value_to_trimmed_string)
        .unwrap_or_default();
    let base_walls_inv = parse_float_val(ps.get("wall_loops"))
        .unwrap_or(3.0)
        .round()
        .max(1.0) as usize;

    // ---- Domain 14: Per-Object Heat-Set Insert Screw-Hole Audit (HSI-01..06) ----
    // Provenance-sealed `mode="none"` skips 3D mesh bore scan in O(1); declared `heatset`/`clearance_only`
    // and ALL undeclared objects run compiled-Rust concave cylindrical bore extraction + BVH boss wall audit.
    let declared_fasteners: Vec<DeclaredFastenerObject> =
        match parse_declared_fasteners(ctx.fasteners_raw.as_ref()) {
            Ok(v) => v,
            Err(err) => {
                if pol.enforce_heatset_insert_audit {
                    let msg = format!("PRV-06: {err}");
                    if !failures.contains(&msg) {
                        failures.push(msg);
                    }
                }
                Vec::new()
            }
        };
    let mut heatset_inputs: Vec<HeatsetObjectInput<'_>> = Vec::new();
    for (&oid, om) in &ctx.model_settings.objects {
        if om.is_modifier_only {
            continue;
        }
        let pid_i32 = ctx
            .model_settings
            .object_to_plate
            .get(&oid)
            .copied()
            .unwrap_or(1) as i32;
        let bidx_opt = oid_to_bidx.get(&oid).copied();
        let mut eff_wl = om
            .own_meta
            .get("wall_loops")
            .and_then(|s| parse_float_str(s))
            .map(|v| v.round().max(1.0) as usize)
            .unwrap_or(base_walls_inv);
        for part in &om.parts {
            if let Some(w_p) = part
                .meta
                .get("wall_loops")
                .and_then(|s| parse_float_str(s))
                .map(|v| v.round().max(1.0) as usize)
            {
                eff_wl = eff_wl.min(w_p);
            }
        }
        let mut lcr_wl: Vec<(f64, f64, usize)> = Vec::new();
        if let Some(bidx) = bidx_opt
            && let Some(rlist) = ctx.layer_config_ranges.get(&bidx)
        {
            for r in rlist {
                if let Some(w_r) = r
                    .options
                    .get("wall_loops")
                    .and_then(|s| parse_float_str(s))
                    .map(|v| v.round().max(1.0) as usize)
                {
                    lcr_wl.push((r.min_z, r.max_z, w_r));
                }
            }
        }
        let decl_match = declared_fasteners.iter().find(|d| {
            (d.object_id != 0 && d.object_id == oid)
                || (d.object_index != 0 && bidx_opt == Some(d.object_index))
                || (!d.object_name.is_empty()
                    && d.object_name == om.name
                    && (d.plate_id == 0 || d.plate_id as i32 == pid_i32))
        });
        heatset_inputs.push(HeatsetObjectInput {
            object_id: oid,
            build_idx: bidx_opt,
            plate_id: pid_i32,
            object_name: om.name.clone(),
            mesh: ctx.object_bed_meshes.get(&oid),
            effective_wall_loops: eff_wl,
            lcr_min_wall_loops: lcr_wl,
            declared: decl_match,
        });
    }
    let eff_fasteners_sealed = fasteners_sealed_override.unwrap_or(six_rep.fasteners_sealed);
    let heatset_rep = audit_all_objects_heatset_holes(
        &heatset_inputs,
        eff_fasteners_sealed,
        pol.enforce_heatset_insert_audit,
    );
    for hf in &heatset_rep.failures {
        if !failures.contains(hf) {
            failures.push(hf.clone());
        }
    }
    for hw in &heatset_rep.warnings {
        if !ambient_warnings.contains(hw) {
            ambient_warnings.push(hw.clone());
        }
    }

    let mut plates_inventory: Vec<PlateAuditSummary> = Vec::new();
    let mut mapped_oids: BTreeSet<i64> = BTreeSet::new();
    let mut audited_object_count: usize = 0;

    for (&pid_i64, pinfo) in &ctx.model_settings.plates {
        let pid_i32 = pid_i64 as i32;
        let mut p_objs: Vec<ObjectAuditSummary> = Vec::new();
        let mut seen_on_plate: BTreeSet<i64> = BTreeSet::new();
        for &(oid, _inst) in &pinfo.object_instances {
            if !seen_on_plate.insert(oid) {
                continue;
            }
            mapped_oids.insert(oid);
            let om_opt = ctx.model_settings.objects.get(&oid);
            let oname = om_opt
                .map(|o| o.name.clone())
                .unwrap_or_else(|| format!("object_{oid}"));
            let extruders: Vec<usize> = om_opt
                .map(|o| o.extruders.iter().copied().collect())
                .unwrap_or_default();
            let ometa = om_opt.map(|o| &o.own_meta);
            let wl = ometa
                .and_then(|m| m.get("wall_loops"))
                .and_then(|s| parse_float_str(s))
                .map(|v| v.round().max(1.0) as usize)
                .unwrap_or(base_walls_inv);
            let eff_tp = ometa
                .and_then(|m| m.get("top_surface_pattern"))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|| global_tp_inv.clone());
            let eff_bp = ometa
                .and_then(|m| m.get("bottom_surface_pattern"))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|| global_bp_inv.clone());
            let eff_tow = ometa
                .and_then(|m| m.get("top_one_wall_type"))
                .map(|s| s.trim().to_string())
                .unwrap_or_else(|| global_tow_inv.clone());
            let part_count = om_opt.map(|o| o.parts.len()).unwrap_or(0);
            let lcr_range_count = oid_to_lcr_count.get(&oid).copied().unwrap_or(0);
            let mesh_verified = ctx
                .object_world_meshes
                .get(&oid)
                .is_some_and(|m| !m.tris.is_empty())
                && ctx
                    .object_bed_meshes
                    .get(&oid)
                    .is_some_and(|m| !m.tris.is_empty());
            let lcr_binding_verified =
                build_oids_set.contains(&oid) && !lcr_binding_bad_oids.contains(&oid);
            let vlh_audited = vlh_audited_oids.contains(&oid);
            let strength_audited = strength_audited_oids.contains(&oid);
            let seam_scarf_audited = seam_scarf_audited_oids.contains(&oid);
            let anti_stringing_audited = anti_stringing_audited_oids.contains(&oid);
            let surface_finish_audited = surface_finish_audited_oids.contains(&oid);
            let chord_overhang_audited = chord_overhang_audited_oids.contains(&oid);
            let six_pillars_audited = six_rep.audited_object_ids.contains(&oid);
            let panoramic_audited =
                !pol.enforce_panoramic_gates || pano_audited_oids.contains(&oid);
            let tsp_budget = tsp_opt
                .as_ref()
                .and_then(|t| t.object_budgets_by_id.get(&oid));
            let bsp_budget = bsp_opt
                .as_ref()
                .and_then(|b| b.object_budgets_by_id.get(&oid));
            let tsp_audited = tsp_budget.is_some();
            let bsp_audited = bsp_budget.is_some();
            let irn_audited =
                !pol.enforce_top_surface_pattern_tree || irn_audited_oids.contains(&oid);
            let heatset_res = heatset_rep.per_object.get(&oid);
            let heatset_inserts_audited = heatset_rep.audited_object_ids.contains(&oid);
            let is_mod_only = om_opt.is_some_and(|o| o.is_modifier_only);

            let six_pillars_active = pol.enforce_warping_thermal_shock
                || pol.enforce_tipping_stability
                || pol.enforce_min_layer_time_cooling
                || pol.enforce_plate_layout_safety
                || pol.forbid_single_color_prime_tower
                || pol.enforce_dimensional_precision
                || pol.enforce_cf_hardened_nozzle
                || pol.enforce_provenance_integrity
                || pol.enforce_safe_speed_bounds
                || pol.forbid_bridge_speedup
                || pol.enforce_overhang_cooling_coupling
                || pol.require_detect_overhang_wall
                || pol.enforce_top_surface_pattern_tree
                || pol.enforce_interlayer_adhesion_window
                || pol.enforce_delamination_safety;
            let mut domain_checks: Vec<(&str, bool)> = vec![
                ("mesh", mesh_verified),
                ("lcr_binding", lcr_binding_verified),
                ("vlh", vlh_audited),
                ("strength", strength_audited),
                ("seam_scarf", seam_scarf_audited),
                ("anti_stringing", anti_stringing_audited),
                ("surface_finish", surface_finish_audited),
                ("chord_overhang", chord_overhang_audited),
                ("heatset_inserts", heatset_inserts_audited),
            ];
            if six_pillars_active {
                domain_checks.push(("six_pillars", six_pillars_audited));
            }
            if pol.enforce_panoramic_gates {
                domain_checks.push(("panoramic", panoramic_audited));
            }
            if pol.enforce_top_surface_pattern_tree {
                domain_checks.push(("tsp", tsp_audited));
                domain_checks.push(("bsp", bsp_audited));
                domain_checks.push(("irn", irn_audited));
            }
            let rule_domains_total = domain_checks.len();
            let missing_domains: Vec<String> = if is_mod_only {
                Vec::new()
            } else {
                domain_checks
                    .iter()
                    .filter(|(_, ok)| !*ok)
                    .map(|(k, _)| (*k).to_string())
                    .collect()
            };
            let rule_domains_checked = rule_domains_total.saturating_sub(missing_domains.len());
            let fully_audited = is_mod_only || missing_domains.is_empty();
            if fully_audited {
                audited_object_count += 1;
            } else {
                let msg = format!(
                    "ENUM-01: plate={pid_i32} object_id={oid} ({oname:?}) 未完成全规则域 100% 穷举扫描 ({rule_domains_checked}/{rule_domains_total}, 缺失域={missing_domains:?})"
                );
                if !failures.contains(&msg) {
                    failures.push(msg);
                }
            }
            p_objs.push(ObjectAuditSummary {
                plate_id: pid_i32,
                object_id: oid,
                name: oname,
                extruders,
                wall_loops: wl,
                top_region_class: tsp_budget
                    .map(|b| b.region_class.clone())
                    .unwrap_or_else(|| "N/A".into()),
                bottom_region_class: bsp_budget
                    .map(|b| b.region_class.clone())
                    .unwrap_or_else(|| "N/A".into()),
                effective_top_surface_pattern: eff_tp,
                effective_bottom_surface_pattern: eff_bp,
                effective_top_one_wall_type: eff_tow,
                part_count,
                lcr_range_count,
                mesh_verified,
                lcr_binding_verified,
                vlh_audited,
                strength_audited,
                seam_scarf_audited,
                anti_stringing_audited,
                surface_finish_audited,
                chord_overhang_audited,
                six_pillars_audited,
                panoramic_audited,
                tsp_audited,
                bsp_audited,
                irn_audited,
                heatset_inserts_audited,
                heatset_audit_mode: heatset_res
                    .map(|r| r.audit_mode.clone())
                    .unwrap_or_else(|| "skipped_modifier".into()),
                heatset_bores_found: heatset_res.map(|r| r.heatset_bores_found).unwrap_or(0),
                heatset_self_tapping_suspects: heatset_res
                    .map(|r| r.self_tapping_suspects)
                    .unwrap_or(0),
                heatset_min_boss_wall_mm: heatset_res.and_then(|r| r.min_boss_wall_mm),
                rule_domains_checked,
                rule_domains_total,
                missing_domains,
            });
        }
        if p_objs.is_empty() {
            let msg = format!("ENUM-01: plate={pid_i32} 为空盘 (0 个对象)");
            if !failures.contains(&msg) {
                failures.push(msg);
            }
        }
        plates_inventory.push(PlateAuditSummary {
            plate_id: pid_i32,
            title: pinfo.title.clone(),
            object_count: p_objs.len(),
            objects: p_objs,
        });
    }
    let total_object_count = ctx.model_settings.objects.len();
    for (&oid, om) in &ctx.model_settings.objects {
        if !mapped_oids.contains(&oid) && !om.is_modifier_only {
            let msg = format!(
                "ENUM-01: object_id={oid} ({:?}) 未绑定到任何 <plate> 分盘, 存在漏审对象风险",
                om.name
            );
            if !failures.contains(&msg) {
                failures.push(msg);
            }
        }
    }
    if plates_inventory.is_empty() && total_object_count > 0 {
        let msg = format!(
            "ENUM-01: 3MF 含 {total_object_count} 个对象但 model_settings.config 未声明任何 <plate>"
        );
        if !failures.contains(&msg) {
            failures.push(msg);
        }
    }
    let plate_count_inv = plates_inventory.len();

    // Panoramic 3MF v2 static gates
    if let Some(pano_t1) = pano_opt {
        for pf in pano_t1.failures {
            if !failures.contains(&pf) {
                failures.push(pf);
            }
        }
        for pw in pano_t1.warnings {
            if !ambient_warnings.contains(&pw) {
                ambient_warnings.push(pw);
            }
        }
    }

    // Forbid brim with tall-slender/warping object_id exemption (R-P15-3)
    if pol.forbid_brim {
        if brim_type != "no_brim" {
            failures.push(format!(
                "全局裙边未关闭: brim_type={brim_type:?} (策略要求 'no_brim')"
            ));
        }
        let mut checked_brim_names: BTreeSet<String> = BTreeSet::new();
        for (&oid_b, (oname, obrim)) in &object_brim_overrides_by_id {
            checked_brim_names.insert(oname.clone());
            if obrim != "no_brim" {
                if (pol.enforce_tipping_stability || pol.enforce_warping_thermal_shock)
                    && six_rep.brim_required_object_ids.contains(&oid_b)
                    && obrim == "outer_only"
                {
                    continue;
                }
                failures.push(format!(
                    "对象 object[{oid_b}] ({oname:?}) 残留对象级裙边覆写: brim_type={obrim:?}"
                ));
            }
        }
        for (oname, obrim) in &object_brim_overrides {
            if checked_brim_names.contains(oname) {
                continue;
            }
            if obrim != "no_brim" {
                failures.push(format!(
                    "对象 {oname:?} 残留对象级裙边覆写: brim_type={obrim:?}"
                ));
            }
        }
        for (oid_p, oname, pbrim) in &part_brim_overrides {
            if pbrim != "no_brim" {
                let msg_p = format!(
                    "对象 object[{oid_p:?}] ({oname:?}) <part> 残留非法裙边覆写: brim_type={pbrim:?}"
                );
                if !failures.contains(&msg_p) {
                    failures.push(msg_p);
                }
            }
        }
    }

    if pol.forbid_support {
        if enable_support {
            failures.push("全局支撑未关闭: enable_support=1 (策略要求零支撑)".to_string());
        }
        for (oname, &osup) in &object_support_overrides {
            if osup {
                failures.push(format!("对象 {oname:?} 启用了支撑覆写: enable_support=1"));
            }
        }
    }

    if pol.require_variable_layer_height && lcr_count == 0 {
        failures.push(
            "策略要求配置原生变层高高度范围修改器, 但 layer_config_ranges.xml 中无任何区间"
                .to_string(),
        );
    }

    let mut gui_slot_predictions = Vec::new();
    let mut gui_slot_violations = Vec::new();
    if let Some(gui_rep) = gui_opt {
        gui_slot_predictions = gui_rep.slots;
        gui_slot_violations = gui_rep.failures;
        for gf in &gui_slot_violations {
            if !failures.contains(gf) {
                failures.push(gf.clone());
            }
        }
    } else if !ctx.snap_parse_errors.is_empty() {
        failures.extend(ctx.snap_parse_errors.iter().cloned());
    }

    if let Some(ref ir) = interop_rep
        && !ir.passed
    {
        failures.extend(ir.failures.iter().cloned());
    }

    let passed = failures.is_empty();
    let fix_actions = crate::rules::fix_actions::build_fix_actions(&failures, &surface_warnings);
    Ok(BambuStaticAuditReport {
        archive_path: archive_path.to_path_buf(),
        plate_ids,
        plate_titles,
        plate_count: plate_count_inv,
        total_object_count,
        audited_object_count,
        plates_inventory,
        object_names,
        wall_generator,
        brim_type,
        object_brim_overrides,
        enable_support,
        object_support_overrides,
        filament_slots,
        overhang_fan_thresholds: ov_thresh,
        fan_min_speeds: fan_min,
        fan_max_speeds: fan_max,
        overhang_fan_speeds: ov_fan,
        name_violations,
        shared_mesh_violations,
        orphan_model_files: orphan_models,
        speed_slot_violations: speed_violations,
        speed_asymmetry_warnings: speed_asym,
        layer_range_issues: lcr_issues,
        layer_range_count: lcr_count,
        layer_range_heights: lcr_heights,
        failures,
        passed,
        plate_grid_violations,
        enum_violations,
        seam_and_bed_violations,
        gui_slot_predictions,
        gui_slot_violations,
        interop: interop_rep,
        ambient_warnings,
        nozzle_diameter_mm: noz_d_brg,
        brim_required_object_names: six_rep.brim_required_object_names.into_iter().collect(),
        brim_exempt_plate_ids: six_rep
            .brim_exempt_plate_ids
            .into_iter()
            .map(|x| x as i32)
            .collect(),
        declared_thread_bands: six_rep.thread_bands,
        min_warping_sf: six_rep.min_warping_sf,
        min_tipping_sf: six_rep.min_tipping_sf,
        provenance_present: six_rep.provenance_present,
        provenance_sha_valid: six_rep.provenance_sha_valid,
        min_dlm_sf: six_rep.min_dlm_sf,
        min_ila_ratio: six_rep.min_ila_ratio,
        top_surface_pattern_passed: six_rep.top_surface_pattern_passed,
        surface_warnings,
        fix_actions,
    })
}

fn ctx_ref(ctx: &ThreeMFArchiveContext) -> &ThreeMFArchiveContext {
    ctx
}
