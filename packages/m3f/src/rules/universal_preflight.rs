//! Cross-filament universal 3MF preflight & fail-closed prerequisite interrogation engine.
//!
//! 1-to-1 faithful port of `solidware/packages/hardware-kit/src/hardware_kit/audit_3mf.py`.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{Local, NaiveDate};
use flate2::Compression;
use flate2::write::DeflateEncoder;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::archive::context::ThreeMFArchiveContext;
use crate::archive::zip::{ZipArchive, ZipReadLimits};
use crate::geometry::surface_patterns::{
    audit_bottom_surface_pattern_carriers_with_opts, audit_ironing_carriers,
    audit_top_surface_pattern_carriers_with_opts,
};
use crate::physics::ambient::{
    AmbientEnvironment, ambient_from_snapshot, fetch_or_resolve_ambient_environment,
    solve_ambient_hygro_dry_window,
};
use crate::physics::ilf_buildup::{
    InitialLayerFlowParams, derive_scarf_physics_closed_form, solve_anti_buildup_process_budget,
    solve_initial_layer_flow,
};
use crate::physics::materials::{
    MaterialResolutionTier, MaterialThermalProfile, get_material_profile,
    resolve_material_profile_with_tier,
};
use crate::physics::mechanics_speed::{
    SafeSpeedParams, solve_overhang_cooling_coupling, solve_safe_speed_budget,
};
use crate::physics::print_readiness::{
    FilamentDryRecord, FlowPaCalibrationRecord, PrintReadinessManifest,
    has_contradictory_unverified_note, is_provisional_dry_note, is_strong_hygro_material,
    load_print_readiness_manifest, parse_iso_date, save_print_readiness_manifest,
    spool_age_batch_for_stock,
};
use crate::physics::round_n;
use crate::physics::thermal_bridge::{
    FlowRatioMode, evaluate_chamber_thermal_gate, evaluate_hdt_service_gate, solve_bridge_physics,
};

pub fn material_ref_bed_temp_c(material_id: &str) -> f64 {
    match material_id {
        "bambu_petg_cf" | "PETG-CF" | "polymaker_petg" | "PETG" => 70.0,
        "PLA" | "PLA-CF" => 55.0,
        "ABS" => 90.0,
        "ASA" => 95.0,
        "PA" | "PA-CF" => 100.0,
        "TPU" => 35.0,
        _ => 60.0,
    }
}
use crate::rules::bambu_audit::{
    PlateAuditSummary, audit_bambu_3mf_static_bytes, audit_bambu_3mf_static_bytes_with_seal,
};
use crate::rules::fix_actions::{FixAction, build_fix_actions};
use crate::rules::panoramic::audit_panoramic_3mf_static;
use crate::rules::profiles::{make_package_audit_policy, make_universal_preflight_policy};
use crate::rules::six_pillars::{SixPillarsStaticOptions, audit_six_pillars_static};
use crate::rules::stock_catalog::{
    as_list_exact, parse_float_str, parse_float_val, value_to_trimmed_string,
};

pub const EXIT_PASS_VERIFIED: i32 = 0;
pub const EXIT_FAIL: i32 = 1;
pub const EXIT_PASS_PROVISIONAL_UNCALIBRATED: i32 = 2;
pub const EXIT_NEEDS_PREREQUISITES: i32 = 3;

pub const ENCLOSURE_FRESHNESS_MAX_DAYS: i64 = 30;
pub const CALIBRATION_TEMP_COUPLING_MAX_DELTA_C: f64 = 5.0;

pub const VALID_ENCLOSURE_STATES: &[&str] = &[
    "door_open_or_lid_vented",
    "enclosed_exhaust_100",
    "enclosed_sealed_warm",
    "open_frame",
];

pub const VALID_PRINT_INTENTS: &[&str] = &[
    "prototype_fit_test",
    "functional_indoor",
    "functional_outdoor_warm",
    "functional_high_temp",
];

pub fn environment_profile_service_temp_c(profile: &str) -> Option<f64> {
    match profile {
        "indoor_desktop"
        | "indoor_ambient_reference"
        | "indoor_ambient_paint_mist"
        | "pocket_daily_carry" => Some(40.0),
        "indoor_backpack_drop" => Some(42.0),
        "indoor_near_printer" => Some(45.0),
        "outdoor_vibration_uv" | "handheld_motor_vibration_warm" => Some(55.0),
        "outdoor_thermal_near_flame" => Some(60.0),
        "in_car_summer_reference" => Some(70.0),
        _ => None,
    }
}

pub fn print_intent_service_temp_c(intent: &str) -> f64 {
    match intent {
        "prototype_fit_test" => 35.0,
        "functional_indoor" => 40.0,
        "functional_outdoor_warm" => 60.0,
        "functional_high_temp" => 75.0,
        _ => 40.0,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetectedFilamentSlot {
    pub slot_index: usize,
    pub filament_type: String,
    pub filament_name: String,
    pub material_key: String,
    pub base_material_id: String,
    pub resolution_tier: String,
    pub nozzle_temp_c: Option<f64>,
    pub bed_temp_c: Option<f64>,
    pub flow_ratio: Option<f64>,
    #[serde(default)]
    pub pressure_advance_k: Option<f64>,
    pub mvs_mm3s: Option<f64>,
    pub aux_fan_pct: Option<f64>,
    pub is_fiber_filled: bool,
    pub is_elastomer: bool,
    pub requires_hardened_nozzle: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrerequisiteOption {
    pub value: String,
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrerequisiteQuestion {
    pub question_id: String,
    pub category: String,
    pub blocking: bool,
    pub prompt_zh: String,
    pub physics_reason: String,
    pub affected_gates: Vec<String>,
    pub options: Vec<PrerequisiteOption>,
    pub record_hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UniversalThreeMFAuditReport {
    pub archive_path: String,
    pub track: String,
    pub verdict: String,
    pub exit_code: i32,
    pub auto_extracted: Map<String, Value>,
    pub missing_prerequisites: Vec<PrerequisiteQuestion>,
    pub unverified_calibrations: Vec<String>,
    pub chamber_reports: Vec<Value>,
    pub hdt_reports: Vec<Value>,
    pub static_audit_passed: Option<bool>,
    pub static_audit_failures: Vec<String>,
    pub static_audit_warnings: Vec<String>,
    pub six_pillars_passed: Option<bool>,
    pub six_pillars_failures: Vec<String>,
    pub tsp_passed: Option<bool>,
    pub tsp_failures: Vec<String>,
    pub bsp_passed: Option<bool>,
    pub bsp_failures: Vec<String>,
    pub irn_passed: Option<bool>,
    pub irn_failures: Vec<String>,
    pub material_recommendations: Vec<Value>,
    pub failures: Vec<String>,
    pub warnings: Vec<String>,
    pub detail: String,
    pub fix_actions: Vec<FixAction>,
    pub panoramic_checked_gates: Vec<String>,
    #[serde(default)]
    pub plate_count: usize,
    #[serde(default)]
    pub total_object_count: usize,
    #[serde(default)]
    pub audited_object_count: usize,
    #[serde(default)]
    pub plates_inventory: Vec<PlateAuditSummary>,
}

#[derive(Debug, Clone, Default)]
pub struct PreflightOptions<'a> {
    pub track: &'a str,
    pub context_path: Option<&'a Path>,
    pub package_dir: Option<&'a Path>,
    pub enclosure_state: Option<&'a str>,
    pub print_intent: Option<&'a str>,
    pub ironing_scenario: Option<&'a str>,
    pub allow_uncalibrated_trial: bool,
    pub ambient: Option<AmbientEnvironment>,
    pub offline_ambient: bool,
    pub today: Option<NaiveDate>,
}

impl<'a> PreflightOptions<'a> {
    pub fn universal() -> Self {
        Self {
            track: "universal_preflight",
            ..Self::default()
        }
    }
}

fn find_repo_root(start: &Path) -> Option<PathBuf> {
    let cur = crate::io_util::canonicalize_clean(start);
    let dir = if cur.is_file() {
        cur.parent().unwrap_or(&cur)
    } else {
        cur.as_path()
    };
    for cand in dir.ancestors() {
        if cand.join(".git").exists() {
            return Some(cand.to_path_buf());
        }
    }
    for cand in dir.ancestors() {
        if cand.join("docs").join("print_readiness.json").is_file() {
            return Some(cand.to_path_buf());
        }
    }
    None
}

pub fn resolve_default_context_path(
    archive_path: &Path,
    explicit_context: Option<&Path>,
) -> PathBuf {
    if let Some(p) = explicit_context {
        return crate::io_util::canonicalize_clean(p);
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if let Some(repo) = find_repo_root(archive_path).or_else(|| find_repo_root(&cwd)) {
        let cand = repo.join("docs").join("print_readiness.json");
        if cand.is_file() {
            return cand;
        }
    }
    cwd.join("docs").join("print_readiness.json")
}

fn detect_package_dir(archive_path: &Path, explicit_package: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = explicit_package {
        let abs = crate::io_util::canonicalize_clean(p);
        return abs.is_dir().then_some(abs);
    }
    let abs = crate::io_util::canonicalize_clean(archive_path);
    for parent in abs.ancestors().skip(1) {
        if parent
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            == Some("packages")
            && parent.join("docs").join("traveler.json").is_file()
        {
            return Some(parent.to_path_buf());
        }
    }
    None
}

fn infer_package_service_temp(pkg_dir: Option<&Path>) -> (Option<String>, Option<f64>) {
    let Some(dir) = pkg_dir else {
        return (None, None);
    };
    let tpath = dir.join("docs").join("traveler.json");
    let Ok(raw) = crate::io_util::read_bounded_utf8(&tpath, 2 * 1024 * 1024) else {
        return (None, None);
    };
    let Ok(v) = serde_json::from_str::<Value>(&raw) else {
        return (None, None);
    };
    let env_prof = v
        .get("environment_profile")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .unwrap_or("");
    if let Some(t) = environment_profile_service_temp_c(env_prof) {
        return (Some(env_prof.to_string()), Some(t));
    }
    (None, None)
}

fn extract_bed_temp_for_slot(
    ps: &BTreeMap<String, Value>,
    idx0: usize,
    n_fil: usize,
) -> Option<f64> {
    let bed_type = ps
        .get("curr_bed_type")
        .map(value_to_trimmed_string)
        .unwrap_or_default()
        .to_ascii_lowercase();
    let keys: &[&str] = if bed_type.contains("textured") {
        &["textured_plate_temp", "textured_plate_temp_initial_layer"]
    } else if bed_type.contains("smooth")
        || bed_type.contains("high temp")
        || bed_type.contains("hot")
    {
        &["hot_plate_temp", "hot_plate_temp_initial_layer"]
    } else if bed_type.contains("cool") {
        &["cool_plate_temp", "cool_plate_temp_initial_layer"]
    } else {
        &[
            "eng_plate_temp",
            "eng_plate_temp_initial_layer",
            "hot_plate_temp",
            "textured_plate_temp",
        ]
    };
    for &k in keys {
        let vals = as_list_exact(ps.get(k));
        if vals.is_empty() {
            continue;
        }
        let stride = if n_fil > 0 && vals.len() >= n_fil && vals.len().is_multiple_of(n_fil) {
            vals.len() / n_fil
        } else {
            1
        };
        let seg = if idx0 * stride < vals.len() {
            &vals[idx0 * stride..((idx0 + 1) * stride).min(vals.len())]
        } else {
            &vals[..1]
        };
        for x in seg {
            if let Some(fv) = parse_float_str(x)
                && fv > 0.0
            {
                return Some(fv);
            }
        }
    }
    None
}

fn extract_used_slots_from_ctx(ctx: &ThreeMFArchiveContext) -> Vec<usize> {
    let mut used: BTreeSet<usize> = BTreeSet::new();
    for om in ctx.model_settings.objects.values() {
        if let Some(s) = om.own_meta.get("extruder")
            && let Some(v) = parse_float_str(s)
            && v >= 1.0
        {
            used.insert(v as usize);
        }
        for part in &om.parts {
            if let Some(s) = part.meta.get("extruder")
                && let Some(v) = parse_float_str(s)
                && v >= 1.0
            {
                used.insert(v as usize);
            }
        }
    }
    if used.is_empty() && !as_list_exact(ctx.project_settings.get("filament_type")).is_empty() {
        used.insert(1);
    }
    used.into_iter().collect()
}

fn extract_custom_materials(
    manifest: &PrintReadinessManifest,
) -> BTreeMap<String, Map<String, Value>> {
    let mut out = BTreeMap::new();
    if let Some(cm_obj) = manifest
        .shop_floor_context
        .get("custom_materials")
        .and_then(|v| v.as_object())
    {
        for (k, v) in cm_obj {
            if let Some(m) = v.as_object() {
                out.insert(k.trim().to_ascii_lowercase(), m.clone());
            }
        }
    }
    out
}

fn extract_3mf_auto_facts(
    ctx: &ThreeMFArchiveContext,
    custom_map: &BTreeMap<String, Map<String, Value>>,
) -> Result<(Map<String, Value>, Vec<DetectedFilamentSlot>), String> {
    if !ctx.snap_parse_errors.is_empty() || ctx.project_settings.is_empty() {
        return Err(format!(
            "3MF 配置解析失败 (fail-closed): {}",
            if ctx.snap_parse_errors.is_empty() {
                "缺少 project_settings.config".to_string()
            } else {
                ctx.snap_parse_errors.join("; ")
            }
        ));
    }
    let ps = &ctx.project_settings;
    let used_slots = extract_used_slots_from_ctx(ctx);
    let ftypes = as_list_exact(ps.get("filament_type"));
    let fnames = as_list_exact(ps.get("filament_settings_id"));
    let fvendors = as_list_exact(ps.get("filament_vendor"));
    let n_fil = ftypes
        .len()
        .max(fnames.len())
        .max(used_slots.iter().copied().max().unwrap_or(1));

    let noz_temps = as_list_exact(ps.get("nozzle_temperature"));
    let flows = as_list_exact(ps.get("filament_flow_ratio"));
    let pa_list = as_list_exact(ps.get("pressure_advance"));
    let mvs_list = as_list_exact(ps.get("filament_max_volumetric_speed"));
    let aux_list = as_list_exact(ps.get("additional_cooling_fan_speed"));

    let slot_val = |lst: &[String], idx0: usize| -> Option<f64> {
        if lst.is_empty() {
            return None;
        }
        let stride = if n_fil > 0 && lst.len() >= n_fil && lst.len().is_multiple_of(n_fil) {
            lst.len() / n_fil
        } else {
            1
        };
        let pos = idx0 * stride;
        if pos < lst.len() {
            parse_float_str(&lst[pos])
        } else {
            parse_float_str(&lst[0])
        }
    };

    let mut detected = Vec::new();
    for slot_idx in used_slots {
        let idx0 = slot_idx - 1;
        let ftype = ftypes
            .get(idx0)
            .or_else(|| ftypes.first())
            .cloned()
            .unwrap_or_default();
        let fname = fnames.get(idx0).cloned().unwrap_or_default();
        let fvendor = fvendors.get(idx0).cloned().unwrap_or_default();
        let (prof_opt, tier) = resolve_material_profile_with_tier(&ftype, &fname, &fvendor);

        let (mkey, base_id, is_fiber, is_elas, res_tier) = if let Some(prof) = prof_opt {
            let tier_str = match tier {
                MaterialResolutionTier::BrandTds => "brand_tds",
                MaterialResolutionTier::PolymerFamilyTds => "polymer_family_tds",
                MaterialResolutionTier::CustomLedger => "custom_ledger",
                MaterialResolutionTier::Unknown => "unknown",
            };
            (
                prof.brand_key
                    .clone()
                    .unwrap_or_else(|| prof.material_id.clone()),
                prof.material_id.clone(),
                prof.fiber_volume_fraction > 0.0,
                prof.is_elastomer,
                tier_str.to_string(),
            )
        } else if let Some(c_hit) = custom_map
            .get(&fname.trim().to_ascii_lowercase())
            .or_else(|| custom_map.get(&ftype.trim().to_ascii_lowercase()))
        {
            let base_fam = c_hit
                .get("base_family")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("PLA");
            let fam_prof = get_material_profile(base_fam)?;
            let k = c_hit
                .get("key")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    if !fname.trim().is_empty() {
                        fname.trim().to_string()
                    } else {
                        ftype.trim().to_string()
                    }
                });
            let fib = c_hit
                .get("is_fiber_filled")
                .and_then(|v| v.as_bool())
                .unwrap_or(fam_prof.fiber_volume_fraction > 0.0);
            let ela = c_hit
                .get("is_elastomer")
                .and_then(|v| v.as_bool())
                .unwrap_or(fam_prof.is_elastomer);
            (
                k,
                fam_prof.material_id.to_string(),
                fib,
                ela,
                "custom_ledger".to_string(),
            )
        } else {
            let k = if !fname.trim().is_empty() {
                fname.trim().to_string()
            } else if !ftype.trim().is_empty() {
                ftype.trim().to_string()
            } else {
                format!("slot_{slot_idx}")
            };
            let combo = format!("{ftype} {fname}").to_ascii_lowercase();
            (
                k,
                "UNKNOWN".to_string(),
                combo.contains("-cf") || combo.contains("-gf"),
                combo.contains("tpu"),
                "unknown".to_string(),
            )
        };

        detected.push(DetectedFilamentSlot {
            slot_index: slot_idx,
            filament_type: ftype,
            filament_name: fname,
            material_key: mkey,
            base_material_id: base_id,
            resolution_tier: res_tier,
            nozzle_temp_c: slot_val(&noz_temps, idx0),
            bed_temp_c: extract_bed_temp_for_slot(ps, idx0, n_fil),
            flow_ratio: slot_val(&flows, idx0),
            pressure_advance_k: slot_val(&pa_list, idx0),
            mvs_mm3s: slot_val(&mvs_list, idx0),
            aux_fan_pct: slot_val(&aux_list, idx0),
            is_fiber_filled: is_fiber,
            is_elastomer: is_elas,
            requires_hardened_nozzle: is_fiber,
        });
    }

    let noz_d = as_list_exact(ps.get("nozzle_diameter"))
        .first()
        .and_then(|s| parse_float_str(s))
        .filter(|&v| v > 0.0)
        .unwrap_or(0.4);

    let mut facts = Map::new();
    facts.insert(
        "printer_settings_id".into(),
        Value::String(
            ps.get("printer_settings_id")
                .map(value_to_trimmed_string)
                .unwrap_or_default(),
        ),
    );
    facts.insert(
        "curr_bed_type".into(),
        Value::String(
            ps.get("curr_bed_type")
                .map(value_to_trimmed_string)
                .unwrap_or_default(),
        ),
    );
    facts.insert("nozzle_diameter_mm".into(), json!(noz_d));
    facts.insert(
        "layer_height_mm".into(),
        json!(parse_float_val(ps.get("layer_height")).unwrap_or(0.20)),
    );
    facts.insert(
        "initial_layer_print_height_mm".into(),
        json!(parse_float_val(ps.get("initial_layer_print_height")).unwrap_or(0.20)),
    );
    facts.insert(
        "initial_layer_line_width_mm".into(),
        json!(parse_float_val(ps.get("initial_layer_line_width")).unwrap_or(0.50)),
    );
    facts.insert(
        "outer_wall_line_width_mm".into(),
        json!(parse_float_val(ps.get("outer_wall_line_width")).unwrap_or(0.45)),
    );
    facts.insert(
        "wall_loops".into(),
        json!(parse_float_val(ps.get("wall_loops")).unwrap_or(3.0) as i64),
    );
    let irn_t = ps
        .get("ironing_type")
        .map(value_to_trimmed_string)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "no ironing".to_string());
    facts.insert("ironing_type".into(), Value::String(irn_t));
    facts.insert("detected_filaments".into(), json!(detected));

    Ok((facts, detected))
}

fn lookup_dry_record<'a>(
    manifest: &'a PrintReadinessManifest,
    slot: &DetectedFilamentSlot,
) -> Option<(&'a str, &'a FilamentDryRecord)> {
    let recs = &manifest.filament_dry_records;
    let cands = [
        slot.material_key.clone(),
        slot.material_key.to_ascii_lowercase(),
        slot.filament_name.trim().to_string(),
        slot.base_material_id.clone(),
    ];
    for c in &cands {
        if let Some((k, v)) = recs.get_key_value(c) {
            return Some((k.as_str(), v));
        }
    }
    let low_name = slot.filament_name.to_ascii_lowercase();
    for (k, rec) in recs {
        let kl = k.to_ascii_lowercase();
        if slot.material_key == "bambu_petg_cf" {
            if (low_name.contains("钛灰") || low_name.contains("titan"))
                && kl.contains("titan_gray")
            {
                return Some((k.as_str(), rec));
            }
            if (low_name.contains("砖红") || low_name.contains("brick")) && kl.contains("brick_red")
            {
                return Some((k.as_str(), rec));
            }
            if (low_name.contains("孔雀绿") || low_name.contains("malachite"))
                && kl.contains("malachite")
            {
                return Some((k.as_str(), rec));
            }
            if (low_name.contains("黑") || low_name.contains("black")) && kl == "black_petg_cf" {
                return Some((k.as_str(), rec));
            }
        }
        if slot.material_key == "polymaker_petg" && kl == "black_petg" {
            return Some((k.as_str(), rec));
        }
    }
    None
}

fn lookup_calibration_record<'a>(
    manifest: &'a PrintReadinessManifest,
    slot: &DetectedFilamentSlot,
) -> Option<(&'a str, &'a FlowPaCalibrationRecord)> {
    let cands = [
        slot.material_key.clone(),
        slot.material_key.to_ascii_lowercase(),
        slot.filament_name.trim().to_string(),
        slot.base_material_id.clone(),
        slot.filament_type.trim().to_string(),
    ];
    for store in [
        &manifest.spool_flow_pa_calibrations,
        &manifest.flow_pa_calibrations,
    ] {
        for c in &cands {
            if !c.is_empty()
                && let Some((k, v)) = store.get_key_value(c)
            {
                return Some((k.as_str(), v));
            }
        }
    }
    None
}

#[derive(Debug, Clone)]
struct EffectiveMaterialOverlay {
    profile: MaterialThermalProfile,
    phys_key: String,
    temp_window_c: (f64, f64),
    recommended_temp_c: f64,
    hdt_045mpa_c: Option<f64>,
    mvs_04mm: f64,
}

fn resolve_effective_profile(
    slot: &DetectedFilamentSlot,
    custom_map: &BTreeMap<String, Map<String, Value>>,
) -> Result<EffectiveMaterialOverlay, String> {
    if slot.resolution_tier != "custom_ledger" {
        let prof = get_material_profile(&slot.material_key)?;
        let phys_key = prof
            .brand_key
            .clone()
            .unwrap_or_else(|| prof.material_id.clone());
        return Ok(EffectiveMaterialOverlay {
            temp_window_c: prof.temp_window_c,
            recommended_temp_c: prof.recommended_temp_c,
            hdt_045mpa_c: prof.hdt_045mpa_c,
            mvs_04mm: prof.max_volumetric_speed_04mm,
            profile: prof,
            phys_key,
        });
    }
    let c_hit = custom_map
        .get(&slot.material_key.trim().to_ascii_lowercase())
        .or_else(|| custom_map.get(&slot.filament_name.trim().to_ascii_lowercase()))
        .or_else(|| custom_map.get(&slot.filament_type.trim().to_ascii_lowercase()));
    let base_fam = c_hit
        .and_then(|m| m.get("base_family"))
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| {
            if slot.base_material_id.is_empty() {
                "PLA"
            } else {
                &slot.base_material_id
            }
        });
    let base_prof = get_material_profile(base_fam)?;
    let (temp_win, t_rec) = if let Some(arr) = c_hit
        .and_then(|m| m.get("temp_window_c"))
        .and_then(|v| v.as_array())
        && arr.len() == 2
        && let (Some(a), Some(b)) = (arr[0].as_f64(), arr[1].as_f64())
    {
        let lo = a.min(b);
        let hi = a.max(b);
        ((lo, hi), round_n(0.5 * (lo + hi), 1))
    } else if let (Some(a), Some(b)) = (
        c_hit
            .and_then(|m| m.get("temp_min_c"))
            .and_then(|v| v.as_f64()),
        c_hit
            .and_then(|m| m.get("temp_max_c"))
            .and_then(|v| v.as_f64()),
    ) {
        let lo = a.min(b);
        let hi = a.max(b);
        ((lo, hi), round_n(0.5 * (lo + hi), 1))
    } else {
        (base_prof.temp_window_c, base_prof.recommended_temp_c)
    };
    let hdt_val = c_hit
        .and_then(|m| m.get("hdt_045mpa_c"))
        .and_then(|v| v.as_f64())
        .or(base_prof.hdt_045mpa_c);
    let mvs_val = c_hit
        .and_then(|m| m.get("mvs_04mm"))
        .and_then(|v| v.as_f64())
        .or_else(|| {
            c_hit
                .and_then(|m| m.get("max_volumetric_speed_04mm"))
                .and_then(|v| v.as_f64())
        })
        .unwrap_or(base_prof.max_volumetric_speed_04mm);
    let phys_key = base_prof.material_id.to_string();
    Ok(EffectiveMaterialOverlay {
        profile: base_prof,
        phys_key,
        temp_window_c: temp_win,
        recommended_temp_c: t_rec,
        hdt_045mpa_c: hdt_val,
        mvs_04mm: mvs_val,
    })
}

fn build_custom_family_proxy_zip_bytes(
    raw_in: &[u8],
    slot_base_family_map: &BTreeMap<usize, String>,
) -> Result<Vec<u8>, String> {
    let zin = ZipArchive::from_bytes(raw_in.to_vec(), &ZipReadLimits::default())
        .map_err(|e| format!("failed to open ZIP for custom proxy: {e}"))?;
    let mut out = Vec::new();
    let mut central = Vec::new();
    let mut count = 0u16;

    for name in zin.entries().keys() {
        let mut data = zin
            .read_entry(name, 256 * 1024 * 1024)
            .map_err(|e| format!("failed to read {name}: {e}"))?;
        if name == "Metadata/project_settings.config" {
            if let Ok(mut v) = serde_json::from_slice::<Value>(&data)
                && let Some(obj) = v.as_object_mut()
            {
                let mut ftypes = as_list_exact(obj.get("filament_type"));
                for (&slot_idx, base_fam) in slot_base_family_map {
                    let idx0 = slot_idx.saturating_sub(1);
                    if idx0 < ftypes.len() {
                        ftypes[idx0] = base_fam.clone();
                    }
                }
                if !ftypes.is_empty() {
                    obj.insert("filament_type".into(), json!(ftypes));
                }
                if let Ok(ser) = serde_json::to_vec_pretty(&v) {
                    data = ser;
                }
            }
        } else if let Some(rest) = name
            .strip_prefix("Metadata/filament_settings_")
            .and_then(|s| s.strip_suffix(".config"))
            && let Ok(slot_idx) = rest.parse::<usize>()
            && let Some(base_fam) = slot_base_family_map.get(&slot_idx)
            && let Ok(mut v) = serde_json::from_slice::<Value>(&data)
            && let Some(obj) = v.as_object_mut()
        {
            obj.insert("filament_type".into(), json!([base_fam]));
            if let Ok(ser) = serde_json::to_vec_pretty(&v) {
                data = ser;
            }
        }

        let offset = out.len() as u32;
        let crc = crc32fast::hash(&data);
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::fast());
        enc.write_all(&data)
            .map_err(|e| format!("deflate error: {e}"))?;
        let comp = enc.finish().map_err(|e| format!("deflate finish: {e}"))?;
        let nb = name.as_bytes();

        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(nb);
        out.extend_from_slice(&comp);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&8u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(nb);
        count = count.saturating_add(1);
    }

    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
pub fn collect_missing_prerequisites(
    detected_slots: &[DetectedFilamentSlot],
    facts: &Map<String, Value>,
    manifest: &PrintReadinessManifest,
    ambient: &AmbientEnvironment,
    today: NaiveDate,
    enclosure_state: Option<&str>,
    print_intent: Option<&str>,
    package_env_profile: Option<&str>,
    package_service_temp_c: Option<f64>,
    ironing_scenario: Option<&str>,
    allow_uncalibrated_trial: bool,
    context_path: &Path,
) -> (
    Vec<PrerequisiteQuestion>,
    Vec<String>,
    Option<String>,
    Option<String>,
) {
    let mut questions = Vec::new();
    let mut unverified_cals = Vec::new();
    let ctx_flag = format!("--context {}", context_path.display());
    let custom_map = extract_custom_materials(manifest);

    // 0) Unknown material TDS
    let mut seen_unknown = BTreeSet::new();
    for sl in detected_slots {
        if sl.resolution_tier == "unknown" && seen_unknown.insert(sl.material_key.clone()) {
            let disp = if !sl.filament_name.is_empty() {
                &sl.filament_name
            } else {
                &sl.filament_type
            };
            questions.push(PrerequisiteQuestion {
                question_id: format!("Q_UNKNOWN_MATERIAL_TDS:{}", sl.material_key),
                category: "material_tds".into(),
                blocking: true,
                prompt_zh: format!(
                    "3MF 检测到未收录耗材「{disp}」, 请提供它的基材家族与官方 TDS 关键参数 (基材/HDT/推荐喷头温窗/MVS/是否含短切纤维)。"
                ),
                physics_reason: "所有热耦合、首层流量、悬垂凝固与 HDT 门禁均由热物性方程求解, 严禁静默回退 PETG-CF 默认值。".into(),
                affected_gates: vec![
                    "ALL_PHYSICS".into(),
                    "CHAMBER-01".into(),
                    "HDT-01".into(),
                    "OHC-01".into(),
                    "ILA-01".into(),
                ],
                options: vec![
                    PrerequisiteOption { value: "PLA".into(), label: "PLA 基材族 (HDT~57°C, 低温快冷)".into() },
                    PrerequisiteOption { value: "PETG".into(), label: "PETG 基材族 (HDT~78°C, 中温)".into() },
                    PrerequisiteOption { value: "ABS".into(), label: "ABS 基材族 (HDT~87°C, 高温闷仓)".into() },
                    PrerequisiteOption { value: "ASA".into(), label: "ASA 基材族 (HDT~100°C, 户外耐候闷仓)".into() },
                    PrerequisiteOption { value: "PA-CF".into(), label: "PA-CF 碳纤尼龙族 (高刚高吸湿)".into() },
                    PrerequisiteOption { value: "TPU".into(), label: "TPU 弹性体族 (直供低回抽)".into() },
                ],
                record_hint: format!(
                    "m3f record {ctx_flag} --custom-material {:?} --base-family PLA --hdt 57 --temp-min 190 --temp-max 230 --mvs 21",
                    sl.material_key
                ),
            });
        }
    }

    // 1) Drying records (Fick-Arrhenius effective window)
    let mut seen_dry = BTreeSet::new();
    for sl in detected_slots {
        if sl.resolution_tier == "unknown" {
            continue;
        }
        let found = lookup_dry_record(manifest, sl);
        let dry_key = found.map(|(k, _)| k);
        let dry_rec = found.map(|(_, r)| r);
        let spool_id = dry_key
            .map(str::to_string)
            .or_else(|| {
                let n = sl.filament_name.trim();
                (!n.is_empty()).then(|| n.to_string())
            })
            .unwrap_or_else(|| sl.material_key.clone());
        if !seen_dry.insert(spool_id) {
            continue;
        }
        let bed_t = sl
            .bed_temp_c
            .unwrap_or_else(|| material_ref_bed_temp_c(&sl.base_material_id));
        let sealed = dry_rec.map(|r| r.sealed_container).unwrap_or(true);
        let dry_hours = dry_rec.map(|r| r.drying_hours).unwrap_or(8.0);
        let dry_batch = dry_key.map(spool_age_batch_for_stock).unwrap_or("unknown");
        let is_prov_short = dry_rec.is_some_and(|r| {
            is_strong_hygro_material(&sl.base_material_id)
                && (r.drying_hours + 1e-6 < 18.0 || is_provisional_dry_note(&r.note))
        });
        let mut eff_days = solve_ambient_hygro_dry_window(
            &sl.base_material_id,
            Some(ambient),
            sealed,
            dry_hours,
            dry_batch,
            Some(manifest.dry_max_age_days),
            bed_t,
        )
        .map(|w| w.effective_dry_max_age_days)
        .unwrap_or(30.0);
        let mut prov_dry_blocked = false;
        if is_prov_short && matches!(dry_batch, "older_batch" | "unknown") {
            let cons_amb = AmbientEnvironment {
                indoor_temp_c: Some(23.0),
                indoor_rh_pct: Some(60.0),
                ..AmbientEnvironment::nominal()
            };
            let cons_days = solve_ambient_hygro_dry_window(
                &sl.base_material_id,
                Some(&cons_amb),
                sealed,
                dry_hours,
                "older_batch",
                Some(manifest.dry_max_age_days),
                bed_t,
            )
            .map(|w| w.effective_dry_max_age_days)
            .unwrap_or(eff_days);
            eff_days = eff_days.min(cons_days);
            prov_dry_blocked = true;
        }

        let mut need_dry_q = false;
        let mut reason_tail = "账本中尚无该卷耗材的烘干/拆封干燥记录".to_string();
        match dry_rec.and_then(|r| r.dried_at.as_deref()) {
            None => need_dry_q = true,
            Some(raw_dt) => match parse_iso_date(raw_dt) {
                None => {
                    need_dry_q = true;
                    reason_tail = format!("烘干日期 {raw_dt:?} 无法解析");
                }
                Some(d_at) => {
                    let age = (today - d_at).num_days() as f64;
                    if age > eff_days + 1e-6 {
                        need_dry_q = true;
                        let tag = if prov_dry_blocked {
                            "DRY-PROV-01 needs-redry: "
                        } else {
                            ""
                        };
                        reason_tail = format!(
                            "{tag}上次烘干距今 {} 天 ({dry_hours}h, batch={dry_batch}) > 保守等效有效窗 {eff_days:.2} 天 ({})",
                            age as i64,
                            dry_key.unwrap_or(&sl.material_key)
                        );
                    }
                }
            },
        }
        if need_dry_q {
            let rec_temp = if sl.base_material_id.starts_with("PLA") {
                55
            } else if matches!(sl.base_material_id.as_str(), "ABS" | "ASA" | "PA" | "PA-CF") {
                80
            } else {
                65
            };
            let rec_hours = if sl.base_material_id.starts_with("PLA") {
                8
            } else if is_strong_hygro_material(&sl.base_material_id) {
                18
            } else {
                12
            };
            let target_key = dry_key.unwrap_or(&sl.material_key);
            let mut aff_gates = vec!["AST-01".into(), "ABU-01".into(), "HYGRO-DRY".into()];
            if prov_dry_blocked {
                aff_gates.push("DRY-PROV-01".into());
            }
            questions.push(PrerequisiteQuestion {
                question_id: format!("Q_FILAMENT_DRYING_STATE:{target_key}"),
                category: "drying".into(),
                blocking: true,
                prompt_zh: format!(
                    "耗材卷「{target_key}」({reason_tail}): 请确认当前烘干/防潮状态 (建议 {rec_temp}°C × {rec_hours}h, 当前保守湿度下密封有效期 {eff_days:.2} 天)。"
                ),
                physics_reason: "Fick-Arrhenius 吸湿动力学表明湿料微泡汽化会虚增模口膨胀并诱发拉丝/热端积料; 代码无法直接测含水率, 必须由人类确认真实干燥状态。".into(),
                affected_gates: aff_gates,
                options: vec![
                    PrerequisiteOption {
                        value: "dried_sealed".into(),
                        label: format!("已按 {rec_temp}°C×{rec_hours}h 烘干并密封保存 (登记今日日期)"),
                    },
                    PrerequisiteOption {
                        value: "fresh_vacuum_sealed".into(),
                        label: "刚拆真空新卷且存储干燥 (登记今日基准)".into(),
                    },
                    PrerequisiteOption {
                        value: "not_dried".into(),
                        label: "尚未烘干 (先烘干后再打印)".into(),
                    },
                ],
                record_hint: format!(
                    "m3f record {ctx_flag} --dry {target_key} --dry-date {} --dry-temp {rec_temp} --dry-hours {rec_hours} --sealed",
                    today.format("%Y-%m-%d")
                ),
            });
        }
    }

    // 2) Flow / PA calibration
    let mut seen_cal = BTreeSet::new();
    for sl in detected_slots {
        if sl.resolution_tier == "unknown" || !seen_cal.insert(sl.material_key.clone()) {
            continue;
        }
        let found = lookup_calibration_record(manifest, sl);
        let cal_key = found.map(|(k, _)| k);
        let cal_rec = found.map(|(_, r)| r);
        let cal_issue: Option<String> = match cal_rec {
            None => Some("尚无该耗材的实测 K 值与巡航流量标定记录".into()),
            Some(rec) => match rec.calibrated_at.as_deref() {
                None => Some("尚无该耗材的实测 K 值与巡航流量标定记录".into()),
                Some(raw_dt) => match parse_iso_date(raw_dt) {
                    None => Some(format!("校准日期 {raw_dt:?} 无法解析")),
                    Some(c_at) => {
                        let age = (today - c_at).num_days();
                        if age > i64::from(rec.interval_days) {
                            Some(format!(
                                "校准已过 {age} 天 > 有效期 {} 天 ({})",
                                rec.interval_days,
                                cal_key.unwrap_or(&sl.material_key)
                            ))
                        } else if let (Some(cal_t), Some(sl_t)) =
                            (rec.calibrated_nozzle_temp_c, sl.nozzle_temp_c)
                            && (sl_t - cal_t).abs() > CALIBRATION_TEMP_COUPLING_MAX_DELTA_C
                        {
                            Some(format!(
                                "3MF 喷头温度 {sl_t}°C 偏离标定温度 {cal_t}°C 超过 ±{CALIBRATION_TEMP_COUPLING_MAX_DELTA_C}°C (需重校 Flow/PA)"
                            ))
                        } else if rec.flow_verified_physical
                            && has_contradictory_unverified_note(&rec.note)
                        {
                            Some(format!(
                                "CAL-CONSIST-01: 账本 {} 标记 flow_verified_physical=true 但备注自相矛盾 ({:?})",
                                cal_key.unwrap_or(&sl.material_key),
                                rec.note
                            ))
                        } else if !rec.flow_verified_physical {
                            Some(format!(
                                "账本记录 {} 当前使用官方默认流量 (flow_verified_physical=False, 待实打校准卡验证)",
                                cal_key.unwrap_or(&sl.material_key)
                            ))
                        } else {
                            None
                        }
                    }
                },
            },
        };
        if let Some(issue) = cal_issue {
            if allow_uncalibrated_trial {
                unverified_cals.push(format!(
                    "{}: {issue} -> 已按 --allow-uncalibrated-trial 试打放行 (建议打印后补测 1 次 Flow + PA 校准卡并回填账本)",
                    sl.material_key
                ));
            } else {
                let ov = resolve_effective_profile(sl, &custom_map).ok();
                let def_flow = sl.flow_ratio.unwrap_or(0.98);
                let def_temp = sl
                    .nozzle_temp_c
                    .or_else(|| ov.as_ref().map(|o| o.recommended_temp_c))
                    .unwrap_or(220.0);
                let def_mvs = sl
                    .mvs_mm3s
                    .or_else(|| ov.as_ref().map(|o| o.mvs_04mm))
                    .unwrap_or(15.0);
                questions.push(PrerequisiteQuestion {
                    question_id: format!("Q_FLOW_PA_CALIBRATION:{}", sl.material_key),
                    category: "calibration".into(),
                    blocking: true,
                    prompt_zh: format!(
                        "耗材「{}」({issue}): 请提供该卷料实测的 PA K 值与巡航流量, 或显式选择「按官方默认基准试打」。",
                        sl.material_key
                    ),
                    physics_reason: "斜接缝间隙、首层防铲料流量 k_first 与防积料门禁强依赖真实稳态流量与 PA 压力提前; 未实测时不允许签发 VERIFIED 正式量产通过。".into(),
                    affected_gates: vec![
                        "ABU-01".into(),
                        "SC-01".into(),
                        "SRF-01".into(),
                        "FLOW-CAL".into(),
                        "CAL-CONSIST-01".into(),
                    ],
                    options: vec![
                        PrerequisiteOption {
                            value: "record_measured".into(),
                            label: "填写实测 K 值 + 巡航流量并写入持久化账本 (正式通过)".into(),
                        },
                        PrerequisiteOption {
                            value: "allow_uncalibrated_trial".into(),
                            label: "先按官方默认基准试打 (--allow-uncalibrated-trial, 标定未验证)".into(),
                        },
                    ],
                    record_hint: format!(
                        "m3f record {ctx_flag} --calibration {} --material-type {} --flow {def_flow} --pa-k 0.020 --nozzle-temp {def_temp} --mvs {def_mvs} --verified-physical",
                        sl.material_key, sl.base_material_id
                    ),
                });
            }
        }
    }

    // 3) Enclosure state
    let mut resolved_enclosure = enclosure_state.map(str::to_string);
    if resolved_enclosure.is_none()
        && let Some(saved_enc) = manifest
            .shop_floor_context
            .get("enclosure_state")
            .and_then(|v| v.as_str())
            .map(str::trim)
        && VALID_ENCLOSURE_STATES.contains(&saved_enc)
    {
        let fresh = manifest
            .shop_floor_context
            .get("enclosure_updated_at")
            .and_then(|v| v.as_str())
            .and_then(parse_iso_date)
            .map(|d| (today - d).num_days() <= ENCLOSURE_FRESHNESS_MAX_DAYS)
            .unwrap_or(true);
        if fresh {
            resolved_enclosure = Some(saved_enc.to_string());
        }
    }

    let needs_enclosure_check = detected_slots.iter().any(|sl| {
        sl.resolution_tier != "unknown"
            && (sl.is_elastomer
                || matches!(
                    sl.base_material_id.as_str(),
                    "PLA" | "PLA-CF" | "ABS" | "ASA" | "PA" | "PA-CF"
                ))
    });
    if needs_enclosure_check && resolved_enclosure.is_none() {
        let mats: BTreeSet<&str> = detected_slots
            .iter()
            .map(|s| s.material_key.as_str())
            .collect();
        let mats_label: Vec<&str> = mats.into_iter().collect();
        questions.push(PrerequisiteQuestion {
            question_id: "Q_ENCLOSURE_STATE".into(),
            category: "enclosure".into(),
            blocking: true,
            prompt_zh: format!(
                "本次打印含箱温敏感耗材 ({}): 请确认打印机当前箱门/顶盖与排风状态?",
                mats_label.join(", ")
            ),
            physics_reason: "PLA/PLA-CF/TPU 闭仓闷热易引发热蠕变堵头 (T_ch > Tg - 15K); ABS/ASA/PA 敞门低温则必然翘曲层裂 (T_ch < 40°C), 切片文件本身无法得知物理门盖开关态。".into(),
            affected_gates: vec![
                "CHAMBER-01".into(),
                "CHAMBER-02".into(),
                "WRP-01".into(),
                "OHC-01".into(),
            ],
            options: vec![
                PrerequisiteOption { value: "door_open_or_lid_vented".into(), label: "开门或掀开顶盖通风 (推荐 PLA / PLA-CF / TPU)".into() },
                PrerequisiteOption { value: "enclosed_exhaust_100".into(), label: "关门 + 100% 机箱排风 (推荐 PETG / PETG-CF)".into() },
                PrerequisiteOption { value: "enclosed_sealed_warm".into(), label: "关门闷仓预热保温 (推荐 ABS / ASA / PA6-CF)".into() },
                PrerequisiteOption { value: "open_frame".into(), label: "开放式无箱体机台".into() },
            ],
            record_hint: format!("m3f record {ctx_flag} --enclosure door_open_or_lid_vented"),
        });
    }

    // 4) Print intent vs service temperature
    let mut resolved_intent = print_intent.map(str::to_string);
    if resolved_intent.is_none()
        && let Some(saved_intent) = manifest
            .shop_floor_context
            .get("default_print_intent")
            .and_then(|v| v.as_str())
            .map(str::trim)
        && VALID_PRINT_INTENTS.contains(&saved_intent)
    {
        resolved_intent = Some(saved_intent.to_string());
    }

    let mut has_low_hdt_conflict = false;
    if let Some(pkg_t) = package_service_temp_c {
        for sl in detected_slots {
            if sl.resolution_tier == "unknown" || sl.is_elastomer {
                continue;
            }
            if let Ok(ov) = resolve_effective_profile(sl, &custom_map) {
                let hdt = ov
                    .hdt_045mpa_c
                    .unwrap_or(ov.profile.glass_transition_c - 3.0);
                if hdt - pkg_t < 10.0 {
                    has_low_hdt_conflict = true;
                    break;
                }
            }
        }
    }

    if resolved_intent.is_none() && (has_low_hdt_conflict || package_service_temp_c.is_none()) {
        let env_desc = if has_low_hdt_conflict {
            format!(
                "模型原设计服役环境 {} (最高温 {}°C), 但当前所选耗材 HDT 裕度不足 10K",
                package_env_profile.unwrap_or(""),
                package_service_temp_c.unwrap_or(40.0)
            )
        } else {
            "该 3MF 未关联仓内环境剖面 (traveler.json), 引擎无法获知零件真实服役温度".into()
        };
        questions.push(PrerequisiteQuestion {
            question_id: "Q_PRINT_INTENT".into(),
            category: "intent".into(),
            blocking: true,
            prompt_zh: format!("{env_desc}: 请确认本次打印的真实用途/服役温区?"),
            physics_reason: "HDT-01 门禁需校验耗材官方 HDT(0.45 MPa) 与服役温度的安全裕度 (>= 10K), 区分试装打样与正式服役。".into(),
            affected_gates: vec!["HDT-01".into()],
            options: vec![
                PrerequisiteOption { value: "prototype_fit_test".into(), label: "仅尺寸/装配试打 (不投入高温实服, 豁免 HDT 硬拦截)".into() },
                PrerequisiteOption { value: "functional_indoor".into(), label: "正式室内常规服役 (<= 40°C)".into() },
                PrerequisiteOption { value: "functional_outdoor_warm".into(), label: "正式户外/近热源服役 (<= 60°C)".into() },
                PrerequisiteOption { value: "functional_high_temp".into(), label: "正式车内暴晒/高温服役 (> 65°C)".into() },
            ],
            record_hint: "--intent prototype_fit_test (或在本次命令传 --intent functional_indoor)".into(),
        });
    }

    // 5) Hardware: hardened nozzle for CF/GF & direct feed for TPU
    let has_abrasive = detected_slots.iter().any(|s| s.requires_hardened_nozzle);
    if has_abrasive && manifest.printer_baseline.min_nozzle_hrc < 40 {
        questions.push(PrerequisiteQuestion {
            question_id: "Q_HARDWARE_NOZZLE_CHECK".into(),
            category: "hardware".into(),
            blocking: true,
            prompt_zh:
                "检测到含短切纤维耗材 (CF/GF), 请确认当前安装的是硬化钢/碳化钨耐磨喷嘴 (HRC >= 40)?"
                    .into(),
            physics_reason: "黄铜/不锈钢软喷嘴打短纤料数小时即扩孔失真, 导致挤出宽/流量全线漂移。"
                .into(),
            affected_gates: vec!["CFN-01".into()],
            options: vec![
                PrerequisiteOption {
                    value: "hardened_or_carbide".into(),
                    label: "已确认硬化钢 / 碳化钨喷嘴 (HRC >= 40)".into(),
                },
                PrerequisiteOption {
                    value: "brass_abort".into(),
                    label: "当前是黄铜/不锈钢喷嘴 (请更换后再打)".into(),
                },
            ],
            record_hint: format!("m3f record {ctx_flag} --nozzle-hrc 60"),
        });
    }

    let has_tpu = detected_slots.iter().any(|s| s.is_elastomer);
    let tpu_ext = manifest
        .shop_floor_context
        .get("external_spool_for_tpu")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    if has_tpu && !tpu_ext {
        questions.push(PrerequisiteQuestion {
            question_id: "Q_TPU_DIRECT_FEED".into(),
            category: "hardware".into(),
            blocking: true,
            prompt_zh: "检测到柔性料 TPU (95A HF), 请确认已改走「外挂料盘直供」且未接入 AMS?"
                .into(),
            physics_reason: "TPU 弹性体在 AMS 长导管推力下极易屈曲卡丝, 必须外挂料架直供挤出机。"
                .into(),
            affected_gates: vec!["HW-TPU-01".into()],
            options: vec![
                PrerequisiteOption {
                    value: "external_spool".into(),
                    label: "已确认走外挂料盘直供 (不经 AMS)".into(),
                },
                PrerequisiteOption {
                    value: "ams_abort".into(),
                    label: "还在 AMS 里 (请先卸下改外挂直供)".into(),
                },
            ],
            record_hint: format!("m3f record {ctx_flag} --tpu-external-spool"),
        });
    }

    // 6) Ironing scenario
    let irn_type = facts
        .get("ironing_type")
        .and_then(|v| v.as_str())
        .unwrap_or("no ironing")
        .trim()
        .to_ascii_lowercase();
    if irn_type != "no ironing" && ironing_scenario.is_none_or(|s| s.trim().is_empty()) {
        questions.push(PrerequisiteQuestion {
            question_id: "Q_IRONING_INTENT".into(),
            category: "ironing".into(),
            blocking: true,
            prompt_zh: format!("3MF 已开启顶面熨烫 ({irn_type}), 请确认开启熨烫的工程场景意图?"),
            physics_reason: "IRN 决策树仅对 slide / seal / cosmetic_flat (A>=400mm²) 放行熨烫并按场景校验热容与纤维禁令。".into(),
            affected_gates: vec!["IRN-01".into(), "IRN-02".into(), "IRN-03".into(), "IRN-04".into()],
            options: vec![
                PrerequisiteOption { value: "slide".into(), label: "低摩擦滑轨/导向接触面 (slide)".into() },
                PrerequisiteOption { value: "seal".into(), label: "平面密封/防尘压合面 (seal)".into() },
                PrerequisiteOption { value: "cosmetic_flat".into(), label: "无纤大平面 A 级外观面 (cosmetic_flat, >=400mm²)".into() },
            ],
            record_hint: "--ironing-scenario cosmetic_flat".into(),
        });
    }

    (
        questions,
        unverified_cals,
        resolved_enclosure,
        resolved_intent,
    )
}

fn compute_material_recommendations(
    detected_slots: &[DetectedFilamentSlot],
    facts: &Map<String, Value>,
    ambient: &AmbientEnvironment,
    custom_map: &BTreeMap<String, Map<String, Value>>,
) -> Vec<Value> {
    let mut recs = Vec::new();
    let mut seen = BTreeSet::new();
    let bed_type = facts
        .get("curr_bed_type")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Engineering Plate");
    let noz_d = facts
        .get("nozzle_diameter_mm")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.4);
    let lh = facts
        .get("layer_height_mm")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.20);
    let lh_init = facts
        .get("initial_layer_print_height_mm")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.20);
    let w_init = facts
        .get("initial_layer_line_width_mm")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.50);
    let w_ow = facts
        .get("outer_wall_line_width_mm")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.45);
    let wl = facts
        .get("wall_loops")
        .and_then(|v| v.as_u64())
        .unwrap_or(3) as usize;

    for sl in detected_slots {
        if sl.resolution_tier == "unknown" || !seen.insert(sl.material_key.clone()) {
            continue;
        }
        let Ok(ov) = resolve_effective_profile(sl, custom_map) else {
            continue;
        };
        let t_noz = sl.nozzle_temp_c.unwrap_or(ov.recommended_temp_c);
        let flow = sl.flow_ratio.unwrap_or(0.98);

        let mut ilf_p = InitialLayerFlowParams::defaults_for(&ov.phys_key, bed_type);
        ilf_p.nozzle_diameter_mm = noz_d;
        ilf_p.initial_layer_line_width_mm = w_init;
        ilf_p.initial_layer_height_mm = lh_init;
        ilf_p.nozzle_temp_c = Some(t_noz);
        ilf_p.filament_flow_ratio = Some(flow);
        ilf_p.ambient = Some(ambient);
        let Ok(ilf) = solve_initial_layer_flow(&ilf_p) else {
            continue;
        };
        let Ok(abu) = solve_anti_buildup_process_budget(
            &ov.phys_key,
            noz_d,
            lh,
            None,
            wl,
            None,
            0.65,
            None,
            "Engineering Plate",
            None,
        ) else {
            continue;
        };
        let Ok(sc) = derive_scarf_physics_closed_form(
            &ov.phys_key,
            lh,
            None,
            w_ow,
            20.0,
            noz_d,
            Some(t_noz),
            45.0,
            Some(flow),
            false,
        ) else {
            continue;
        };
        let mut spd_p = SafeSpeedParams::defaults_for(&ov.phys_key);
        spd_p.layer_height_mm = lh;
        spd_p.outer_wall_line_width_mm = w_ow;
        spd_p.bed_type = bed_type;
        spd_p.max_volumetric_speed_mm3s = Some(ov.mvs_04mm);
        spd_p.ambient = Some(ambient);
        let Ok(spd) = solve_safe_speed_budget(&spd_p) else {
            continue;
        };
        let Ok(ohc) = solve_overhang_cooling_coupling(
            &ov.phys_key,
            45.0,
            lh,
            w_ow,
            25.0,
            45.0,
            noz_d,
            Some(t_noz),
            None,
            None,
            Some(ambient),
        ) else {
            continue;
        };

        let mut row = json!({
            "material_key": sl.material_key,
            "base_material_id": ov.profile.material_id,
            "resolution_tier": sl.resolution_tier,
            "recommended_temp_c": ov.recommended_temp_c,
            "temp_window_c": [ov.temp_window_c.0, ov.temp_window_c.1],
            "hdt_045mpa_c": ov.hdt_045mpa_c,
            "mvs_04mm_cap": ov.mvs_04mm,
            "initial_layer_flow_k_final": ilf.k_final,
            "reduce_infill_retraction_mode": abu.reduce_infill_retraction_mode,
            "recommended_infill_wall_overlap_pct": abu.recommended_infill_wall_overlap_pct,
            "scarf_gap_recommended_pct": sc.gap_recommended_pct,
            "scarf_start_height_recommended_pct": sc.start_height_recommended_pct,
            "scarf_steps_recommended": sc.recommended_steps,
            "safe_outer_wall_speed_mm_s": spd.outer_wall_speed_mm_s,
            "safe_inner_wall_speed_mm_s": spd.inner_wall_speed_mm_s,
            "overhang_fan_threshold_recommended": ohc.recommended_overhang_fan_threshold,
            "overhang_fan_speed_recommended_pct": ohc.recommended_overhang_fan_speed_pct,
        });
        if !ov.profile.is_elastomer
            && let Ok(brg) = solve_bridge_physics(
                &ov.phys_key,
                noz_d,
                lh,
                0.33,
                None,
                flow,
                FlowRatioMode::Calibrated,
                Some(t_noz),
                None,
                Some(ambient),
            )
            && let Some(m) = row.as_object_mut()
        {
            m.insert(
                "bridge_coupled_tangent_flow".into(),
                json!(round_n(brg.coupled_tangent_flow, 4)),
            );
        }
        recs.push(row);
    }
    recs
}

fn dedup_preserve(items: Vec<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::with_capacity(items.len());
    for s in items {
        if seen.insert(s.clone()) {
            out.push(s);
        }
    }
    out
}

pub fn audit_3mf_preflight(
    archive_path: &Path,
    opts: &PreflightOptions<'_>,
) -> Result<UniversalThreeMFAuditReport, String> {
    let path = crate::io_util::canonicalize_clean(archive_path);
    if !path.is_file() {
        return Err(format!("3MF 文件不存在: {}", path.display()));
    }
    let track = if opts.track.is_empty() {
        "universal_preflight"
    } else {
        opts.track
    };
    let cur_day = opts.today.unwrap_or_else(|| Local::now().date_naive());
    let ctx_path = resolve_default_context_path(&path, opts.context_path);
    let manifest = if ctx_path.is_file() {
        load_print_readiness_manifest(&ctx_path)?
    } else {
        PrintReadinessManifest::default()
    };
    let pkg_dir = detect_package_dir(&path, opts.package_dir);
    let (pkg_env_prof, pkg_srv_temp) = infer_package_service_temp(pkg_dir.as_deref());

    let amb = if let Some(a) = opts.ambient.clone() {
        a
    } else if opts.offline_ambient {
        if !manifest.ambient_snapshot.is_empty()
            && let Ok(snap_amb) = ambient_from_snapshot(&manifest.ambient_snapshot)
        {
            snap_amb
        } else {
            fetch_or_resolve_ambient_environment(None, true, None, None)
        }
    } else {
        let resolved = fetch_or_resolve_ambient_environment(None, false, None, None);
        if resolved.source == "nominal_default"
            && !manifest.ambient_snapshot.is_empty()
            && let Ok(snap_amb) = ambient_from_snapshot(&manifest.ambient_snapshot)
        {
            snap_amb
        } else {
            resolved
        }
    };

    let raw_bytes =
        crate::io_util::read_bounded_bytes(&path, crate::archive::interop::MAX_3MF_BYTES_DEFAULT)
            .map_err(|e| format!("读取 3MF 失败 {}: {e}", path.display()))?;
    let ctx = ThreeMFArchiveContext::from_bytes(path.clone(), raw_bytes.clone())?;
    let custom_map = extract_custom_materials(&manifest);
    let (mut facts, detected_slots) = extract_3mf_auto_facts(&ctx, &custom_map)?;
    facts.insert(
        "context_ledger_path".into(),
        Value::String(ctx_path.to_string_lossy().into_owned()),
    );
    facts.insert(
        "package_dir".into(),
        match pkg_dir {
            Some(ref d) => Value::String(d.to_string_lossy().into_owned()),
            None => Value::Null,
        },
    );
    facts.insert(
        "package_environment_profile".into(),
        match pkg_env_prof {
            Some(ref s) => Value::String(s.clone()),
            None => Value::Null,
        },
    );
    facts.insert("package_service_temp_max_c".into(), json!(pkg_srv_temp));
    facts.insert("ambient_source".into(), Value::String(amb.source.clone()));
    facts.insert("ambient_outdoor_temp_c".into(), json!(amb.outdoor_temp_c));
    facts.insert("ambient_outdoor_rh_pct".into(), json!(amb.outdoor_rh_pct));

    let (missing_qs, unverified_cals, resolved_enc, resolved_intent) =
        collect_missing_prerequisites(
            &detected_slots,
            &facts,
            &manifest,
            &amb,
            cur_day,
            opts.enclosure_state,
            opts.print_intent,
            pkg_env_prof.as_deref(),
            pkg_srv_temp,
            opts.ironing_scenario,
            opts.allow_uncalibrated_trial,
            &ctx_path,
        );
    facts.insert("resolved_enclosure_state".into(), json!(resolved_enc));
    facts.insert("resolved_print_intent".into(), json!(resolved_intent));

    let arch_name = path
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();

    // CAL-CONSIST-01 cross-check: ledger cleanliness, 3MF vs ledger flow/PA parity, and unverified flow ceiling
    let mut cal_consist_failures = Vec::new();
    let is_prod_track = matches!(
        track,
        "production" | "production_strict" | "repo_production"
    );
    let mut seen_cal_chk = BTreeSet::new();
    for sl in &detected_slots {
        if sl.resolution_tier == "unknown" || !seen_cal_chk.insert(sl.material_key.clone()) {
            continue;
        }
        let Some((cal_k, rec)) = lookup_calibration_record(&manifest, sl) else {
            continue;
        };
        if rec.flow_verified_physical && has_contradictory_unverified_note(&rec.note) {
            cal_consist_failures.push(format!(
                "CAL-CONSIST-01: 账本 {cal_k:?} 标记 flow_verified_physical=true 但备注自相矛盾 ({:?}), 严禁脏账本假绿",
                rec.note
            ));
        }
        if let Some(sl_flow) = sl.flow_ratio
            && (sl_flow - rec.flow_ratio).abs() > 0.005 + 1e-9
        {
            cal_consist_failures.push(format!(
                "CAL-CONSIST-01: 3MF 槽 {} ({}) filament_flow_ratio={sl_flow:.4} 与账本 {cal_k:?} ({:.4}) 偏差 > 0.005",
                sl.slot_index, sl.material_key, rec.flow_ratio
            ));
        }
        if let Some(sl_pa) = sl.pressure_advance_k
            && (sl_pa - rec.pressure_advance_k).abs() > 0.003 + 1e-9
        {
            cal_consist_failures.push(format!(
                "CAL-CONSIST-01: 3MF 槽 {} ({}) pressure_advance={sl_pa:.4} 与账本 {cal_k:?} ({:.4}) 偏差 > 0.003",
                sl.slot_index, sl.material_key, rec.pressure_advance_k
            ));
        }
        if is_prod_track
            && !rec.flow_verified_physical
            && let Some(sl_flow) = sl.flow_ratio
            && sl_flow > 0.96 + 1e-6
            && matches!(sl.base_material_id.as_str(), "PETG" | "PETG-CF")
        {
            cal_consist_failures.push(format!(
                "CAL-CONSIST-01: 生产轨下账本 {cal_k:?} 未实测 (flow_verified_physical=false), 3MF 槽 {} ({}) filament_flow_ratio={sl_flow:.4} > 防过挤天花板 0.96",
                sl.slot_index, sl.material_key
            ));
        }
    }

    if !missing_qs.is_empty() {
        let cal_fix = if cal_consist_failures.is_empty() {
            Vec::new()
        } else {
            build_fix_actions(&cal_consist_failures, &[])
        };
        return Ok(UniversalThreeMFAuditReport {
            archive_path: path.to_string_lossy().into_owned(),
            track: track.to_string(),
            verdict: "NEEDS_PREREQUISITES".into(),
            exit_code: EXIT_NEEDS_PREREQUISITES,
            auto_extracted: facts,
            detail: format!(
                "[NEEDS_PREREQUISITES] {arch_name}: 缺少 {} 项不得不由人类确认的最前置信息{}, 已拒绝盲猜兜底, 请先回答 missing_prerequisites 并写入账本或传参后复检",
                missing_qs.len(),
                if cal_consist_failures.is_empty() {
                    String::new()
                } else {
                    format!(
                        " 且触发 {} 项 CAL-CONSIST-01 账本/3MF 不一致",
                        cal_consist_failures.len()
                    )
                }
            ),
            missing_prerequisites: missing_qs,
            unverified_calibrations: unverified_cals,
            chamber_reports: Vec::new(),
            hdt_reports: Vec::new(),
            static_audit_passed: None,
            static_audit_failures: Vec::new(),
            static_audit_warnings: Vec::new(),
            six_pillars_passed: None,
            six_pillars_failures: Vec::new(),
            tsp_passed: None,
            tsp_failures: Vec::new(),
            bsp_passed: None,
            bsp_failures: Vec::new(),
            irn_passed: None,
            irn_failures: Vec::new(),
            material_recommendations: Vec::new(),
            failures: cal_consist_failures,
            warnings: Vec::new(),
            fix_actions: cal_fix,
            panoramic_checked_gates: Vec::new(),
            plate_count: 0,
            total_object_count: 0,
            audited_object_count: 0,
            plates_inventory: Vec::new(),
        });
    }

    // Step 2: Full-stack physics & 3MF static gates
    let mut all_failures = cal_consist_failures;
    let mut all_warnings = unverified_cals.clone();
    let mut chamber_reps = Vec::new();
    let mut hdt_reps = Vec::new();

    let eff_intent = resolved_intent.as_deref().unwrap_or("functional_indoor");
    let mut eff_srv_temp = pkg_srv_temp.unwrap_or_else(|| print_intent_service_temp_c(eff_intent));
    if matches!(
        eff_intent,
        "functional_outdoor_warm" | "functional_high_temp"
    ) {
        eff_srv_temp = eff_srv_temp.max(print_intent_service_temp_c(eff_intent));
    }

    let mut seen_gate_mats = BTreeSet::new();
    for sl in &detected_slots {
        if sl.resolution_tier == "unknown" || !seen_gate_mats.insert(sl.material_key.clone()) {
            continue;
        }
        let ov = resolve_effective_profile(sl, &custom_map)?;
        let bed_t = sl
            .bed_temp_c
            .unwrap_or_else(|| material_ref_bed_temp_c(&ov.profile.material_id));
        let enc_use = resolved_enc.as_deref().unwrap_or("enclosed_exhaust_100");
        let ch_rep = evaluate_chamber_thermal_gate(
            &ov.phys_key,
            bed_t,
            enc_use,
            Some(&amb),
            sl.aux_fan_pct,
        )?;
        all_failures.extend(ch_rep.failures.iter().cloned());
        all_warnings.extend(ch_rep.warnings.iter().cloned());
        chamber_reps.push(serde_json::to_value(&ch_rep).unwrap_or(Value::Null));

        if sl.resolution_tier == "custom_ledger"
            && let Some(hdt_v) = ov.hdt_045mpa_c
            && !ov.profile.is_elastomer
        {
            let margin_c = round_n(hdt_v - eff_srv_temp, 2);
            if margin_c < 10.0 - 1e-6 && eff_intent != "prototype_fit_test" {
                let msg = format!(
                    "HDT-01: 自定义耗材 {} 申报 HDT(0.45MPa)={hdt_v}°C 相对服役最高温 {eff_srv_temp}°C 裕度仅 {margin_c:+.1}K < 10K",
                    sl.material_key
                );
                hdt_reps.push(json!({
                    "material_id": ov.profile.material_id,
                    "brand_key": sl.material_key,
                    "hdt_045mpa_c": hdt_v,
                    "service_temp_max_c": eff_srv_temp,
                    "print_intent": eff_intent,
                    "thermal_margin_c": margin_c,
                    "min_required_margin_c": 10.0,
                    "passed": false,
                    "gate_code": "HDT-01",
                    "failures": [msg],
                    "warnings": [],
                    "detail": format!("[FAIL:HDT-01] {msg}"),
                }));
                all_failures.push(msg);
            } else {
                let warn = if margin_c < 10.0 - 1e-6 {
                    vec![format!(
                        "HDT-01-PROTOTYPE-EXEMPT: 自定义耗材 {} HDT={hdt_v}°C 按试装放行",
                        sl.material_key
                    )]
                } else {
                    Vec::new()
                };
                hdt_reps.push(json!({
                    "material_id": ov.profile.material_id,
                    "brand_key": sl.material_key,
                    "hdt_045mpa_c": hdt_v,
                    "service_temp_max_c": eff_srv_temp,
                    "print_intent": eff_intent,
                    "thermal_margin_c": margin_c,
                    "min_required_margin_c": 10.0,
                    "passed": true,
                    "gate_code": if warn.is_empty() { "HDT-OK" } else { "HDT-01-PROTOTYPE-EXEMPT" },
                    "failures": [],
                    "warnings": warn,
                    "detail": format!("[PASS] {} HDT={hdt_v}°C vs T_srv={eff_srv_temp}°C (Δ={margin_c:+.1}K)", sl.material_key),
                }));
                all_warnings.extend(warn);
            }
        } else {
            let hdt_rep = evaluate_hdt_service_gate(&ov.phys_key, eff_srv_temp, eff_intent, 10.0)?;
            all_failures.extend(hdt_rep.failures.iter().cloned());
            all_warnings.extend(hdt_rep.warnings.iter().cloned());
            hdt_reps.push(serde_json::to_value(&hdt_rep).unwrap_or(Value::Null));
        }

        if sl.resolution_tier == "custom_ledger" {
            if let Some(nt) = sl.nozzle_temp_c
                && (nt < ov.temp_window_c.0 - 1e-6 || nt > ov.temp_window_c.1 + 1e-6)
            {
                all_failures.push(format!(
                    "CUSTOM-TDS-01: 自定义耗材 {} 喷头温度 {nt}°C 越出申报温窗 [{}, {}]°C",
                    sl.material_key, ov.temp_window_c.0, ov.temp_window_c.1
                ));
            }
            if let Some(mv) = sl.mvs_mm3s
                && mv > ov.mvs_04mm + 1e-6
            {
                all_failures.push(format!(
                    "CUSTOM-TDS-02: 自定义耗材 {} MVS={mv} mm³/s > 申报上限 {} mm³/s",
                    sl.material_key, ov.mvs_04mm
                ));
            }
        }
    }

    let irn_on = !facts
        .get("ironing_type")
        .and_then(|v| v.as_str())
        .unwrap_or("no ironing")
        .trim()
        .eq_ignore_ascii_case("no ironing");
    let pol = if track == "repo_production" {
        let Some(ref pd) = pkg_dir else {
            return Err(
                "repo_production track requires a resolvable package directory (refusing silent downgrade to universal preflight policy)"
                    .to_string(),
            );
        };
        let Some(pkg_name) = pd.file_name().and_then(|n| n.to_str()) else {
            return Err(format!(
                "repo_production track failed to resolve package name from {}",
                pd.display()
            ));
        };
        make_package_audit_policy(pkg_name, Some(false))?
    } else {
        make_universal_preflight_policy(irn_on, false, false, false)
    };

    let custom_slot_map: BTreeMap<usize, String> = detected_slots
        .iter()
        .filter(|sl| sl.resolution_tier == "custom_ledger")
        .map(|sl| (sl.slot_index, sl.base_material_id.clone()))
        .collect();
    let eff_irn_scenario = opts.ironing_scenario.unwrap_or("slide");

    let (st_rep, tsp_rep, bsp_rep, irn_rep, pano_rep) = if !custom_slot_map.is_empty() {
        let orig_fasteners_sealed = if pol.enforce_provenance_integrity {
            let empty_centers = BTreeMap::new();
            let orig_opts = SixPillarsStaticOptions {
                plate_centers: &empty_centers,
                bed_width_mm: 256.0,
                bed_depth_mm: 256.0,
                enforce_warping_thermal_shock: false,
                min_warping_sf: None,
                enforce_tipping_stability: false,
                min_tipping_sf: None,
                max_unbrimmed_slenderness_h_over_d: None,
                enforce_min_layer_time_cooling: false,
                enforce_plate_layout_safety: false,
                forbid_single_color_prime_tower: false,
                enforce_dimensional_precision: false,
                strict_precision_shrink_window: false,
                enforce_cf_hardened_nozzle: false,
                enforce_provenance_integrity: true,
                enforce_safe_speed_bounds: false,
                forbid_bridge_speedup: false,
                max_spd_outer_wall_speed_mm_s: None,
                max_spd_outer_wall_accel_mm_s2: None,
                max_spd_internal_mvs_ratio: None,
                enforce_overhang_cooling_coupling: false,
                max_overhang_cantilever_for_50pct_fan: None,
                overhang_cooling_min_area_mm2: 50.0,
                require_detect_overhang_wall: false,
                enforce_top_surface_pattern_tree: false,
                enforce_seamless_bottom_fusion: false,
                enforce_interlayer_adhesion_window: false,
                enforce_delamination_safety: false,
                min_dlm_safety_factor: None,
                min_ila_as_printed_ratio: None,
                max_inner_wall_core_temp_drop_c: None,
                forbid_brim: false,
                ambient: Some(&amb),
                precomputed_mesh_integrity: None,
            };
            let orig_prv = audit_six_pillars_static(&ctx, &orig_opts);
            all_failures.extend(orig_prv.failures);
            orig_prv.fasteners_sealed
        } else {
            let (_present, _sha_ok, sealed, _prv_fails) =
                crate::rules::six_pillars::verify_provenance_integrity_core(&ctx);
            sealed
        };
        let mut pol_proxy = pol.clone();
        pol_proxy.enforce_provenance_integrity = false;
        let proxy_bytes = build_custom_family_proxy_zip_bytes(&raw_bytes, &custom_slot_map)?;
        let proxy_ctx = ThreeMFArchiveContext::from_bytes(path.clone(), proxy_bytes.clone())?;
        let (st_res, ((irn_r, tsp_r), (bsp_r, pano_r))) = rayon::join(
            || {
                audit_bambu_3mf_static_bytes_with_seal(
                    &path,
                    &proxy_bytes,
                    &pol_proxy,
                    Some(&amb),
                    eff_irn_scenario,
                    resolved_enc.as_deref(),
                    Some(orig_fasteners_sealed),
                )
            },
            || {
                rayon::join(
                    || {
                        rayon::join(
                            || {
                                (!pol_proxy.enforce_top_surface_pattern_tree).then(|| {
                                    audit_ironing_carriers(&proxy_ctx, 0.05, 20.0, eff_irn_scenario)
                                })
                            },
                            || {
                                (!pol_proxy.enforce_top_surface_pattern_tree).then(|| {
                                    audit_top_surface_pattern_carriers_with_opts(
                                        &proxy_ctx, true, 0.05, 20.0, true,
                                    )
                                })
                            },
                        )
                    },
                    || {
                        rayon::join(
                            || {
                                (!pol_proxy.enforce_top_surface_pattern_tree).then(|| {
                                    audit_bottom_surface_pattern_carriers_with_opts(
                                        &proxy_ctx,
                                        0.05,
                                        20.0,
                                        pol_proxy.enforce_seamless_bottom_fusion,
                                    )
                                })
                            },
                            || {
                                (!pol_proxy.enforce_panoramic_gates).then(|| {
                                    audit_panoramic_3mf_static(
                                        &proxy_ctx,
                                        resolved_enc.as_deref(),
                                        pol_proxy.forbid_double_elephant_foot,
                                    )
                                })
                            },
                        )
                    },
                )
            },
        );
        let st_r = st_res?;
        (st_r, tsp_r, bsp_r, irn_r, pano_r)
    } else {
        let (st_res, ((irn_r, tsp_r), (bsp_r, pano_r))) = rayon::join(
            || {
                audit_bambu_3mf_static_bytes(
                    &path,
                    &raw_bytes,
                    &pol,
                    Some(&amb),
                    eff_irn_scenario,
                    resolved_enc.as_deref(),
                )
            },
            || {
                rayon::join(
                    || {
                        rayon::join(
                            || {
                                (!pol.enforce_top_surface_pattern_tree).then(|| {
                                    audit_ironing_carriers(&ctx, 0.05, 20.0, eff_irn_scenario)
                                })
                            },
                            || {
                                (!pol.enforce_top_surface_pattern_tree).then(|| {
                                    audit_top_surface_pattern_carriers_with_opts(
                                        &ctx, true, 0.05, 20.0, true,
                                    )
                                })
                            },
                        )
                    },
                    || {
                        rayon::join(
                            || {
                                (!pol.enforce_top_surface_pattern_tree).then(|| {
                                    audit_bottom_surface_pattern_carriers_with_opts(
                                        &ctx,
                                        0.05,
                                        20.0,
                                        pol.enforce_seamless_bottom_fusion,
                                    )
                                })
                            },
                            || {
                                (!pol.enforce_panoramic_gates).then(|| {
                                    audit_panoramic_3mf_static(
                                        &ctx,
                                        resolved_enc.as_deref(),
                                        pol.forbid_double_elephant_foot,
                                    )
                                })
                            },
                        )
                    },
                )
            },
        );
        let st_r = st_res?;
        (st_r, tsp_r, bsp_r, irn_r, pano_r)
    };

    let mut st_warnings = st_rep.ambient_warnings.clone();
    st_warnings.extend(st_rep.speed_asymmetry_warnings.iter().cloned());
    st_warnings.extend(st_rep.surface_warnings.iter().cloned());
    all_failures.extend(st_rep.failures.iter().cloned());
    all_warnings.extend(st_warnings.iter().cloned());
    if let Some(ref pr) = pano_rep {
        all_failures.extend(pr.failures.iter().cloned());
        all_warnings.extend(pr.warnings.iter().cloned());
    }

    const PILLAR_PREFIXES: &[&str] = &[
        "WRP-",
        "TIP-",
        "MLT-",
        "LAY-",
        "DIM-",
        "CFN-",
        "PRV-",
        "SPD-",
        "OHC-",
        "ILA-",
        "DLM-",
        "TSP-",
        "BSP-",
        "IRN-",
        "VLH-",
        "SCARF-VLH-",
        "SCARF-CF-",
        "SCARF-STICKY-",
        "DRY-PROV-",
        "CAL-CONSIST-",
        "BRG-DWELL-",
        "BYOBJ-",
        "PLW-",
        "MMU-",
        "SUP-",
        "ARC-",
        "TML-",
        "HULL-",
        "EFC-",
        "SMF-",
        "VFA-",
        "PA-",
        "STR-",
        "AST-",
        "HSI-",
        "NOZ-",
        "ENUM-",
        "BTM-GAP-",
        "SC-",
        "BRG-",
        "RPL-",
        "SRF-",
        "CHD-",
    ];
    let sp_failures: Vec<String> = st_rep
        .failures
        .iter()
        .chain(pano_rep.iter().flat_map(|p| p.failures.iter()))
        .filter(|f| {
            PILLAR_PREFIXES
                .iter()
                .any(|p| f.starts_with(p) || f.contains(&format!("({p}")))
        })
        .cloned()
        .collect();
    let sp_passed = sp_failures.is_empty();

    if let Some(ref tr) = tsp_rep {
        all_failures.extend(tr.failures.iter().cloned());
        all_warnings.extend(tr.warnings.iter().cloned());
    }
    if let Some(ref br) = bsp_rep {
        all_failures.extend(br.failures.iter().cloned());
        all_warnings.extend(br.warnings.iter().cloned());
    }
    if let Some(ref ir) = irn_rep {
        all_failures.extend(ir.failures.iter().cloned());
        all_warnings.extend(ir.warnings.iter().cloned());
    }

    let recs = compute_material_recommendations(&detected_slots, &facts, &amb, &custom_map);
    let dedup_failures = dedup_preserve(all_failures);
    let dedup_warnings = dedup_preserve(all_warnings);
    let fix_actions = build_fix_actions(&dedup_failures, &dedup_warnings);

    let tsp_fail_t: Vec<String> = match tsp_rep {
        Some(ref r) => r.failures.clone(),
        None => st_rep
            .failures
            .iter()
            .filter(|f| f.starts_with("TSP-") || f.contains("(TSP-"))
            .cloned()
            .collect(),
    };
    let tsp_pass_b = tsp_rep
        .as_ref()
        .map(|r| r.passed)
        .unwrap_or(tsp_fail_t.is_empty());

    let bsp_fail_t: Vec<String> = match bsp_rep {
        Some(ref r) => r.failures.clone(),
        None => st_rep
            .failures
            .iter()
            .filter(|f| f.starts_with("BSP-") || f.contains("(BSP-"))
            .cloned()
            .collect(),
    };
    let bsp_pass_b = bsp_rep
        .as_ref()
        .map(|r| r.passed)
        .unwrap_or(bsp_fail_t.is_empty());

    let irn_fail_t: Vec<String> = match irn_rep {
        Some(ref r) => r.failures.clone(),
        None => st_rep
            .failures
            .iter()
            .filter(|f| f.starts_with("IRN-") || f.contains("(IRN-"))
            .cloned()
            .collect(),
    };
    let irn_pass_b = irn_rep
        .as_ref()
        .map(|r| r.passed)
        .unwrap_or(irn_fail_t.is_empty());

    let pano_checked: Vec<String> = match pano_rep {
        Some(ref r) => r.checked_gates.clone(),
        None => vec![
            "BYOBJ-01..02",
            "PLW-01",
            "MMU-01..03",
            "SUP-01..03",
            "ARC-01..02",
            "TML-01",
            "STR-03b",
            "SMF-01",
            "VFA-01",
            "EFC-01",
            "WRP-05",
            "SCARF-CF-01",
            "OHC-05",
            "AST-07",
        ]
        .into_iter()
        .map(String::from)
        .collect(),
    };

    let (verdict, exit_code, detail) = if !dedup_failures.is_empty() {
        (
            "FAIL".to_string(),
            EXIT_FAIL,
            format!(
                "[FAIL] {arch_name} ({track}): {} 项物理/切片门禁阻断",
                dedup_failures.len()
            ),
        )
    } else if !unverified_cals.is_empty() {
        (
            "PASS_PROVISIONAL_UNCALIBRATED".to_string(),
            EXIT_PASS_PROVISIONAL_UNCALIBRATED,
            format!(
                "[PASS_PROVISIONAL_UNCALIBRATED] {arch_name} ({track}): 全部物理与 3MF 门禁通过, 含 {} 项未校准试打提示",
                unverified_cals.len()
            ),
        )
    } else {
        (
            "PASS_VERIFIED".to_string(),
            EXIT_PASS_VERIFIED,
            format!(
                "[PASS_VERIFIED] {arch_name} ({track}): 全部最前置条件与全栈物理门禁 100% 通过"
            ),
        )
    };

    Ok(UniversalThreeMFAuditReport {
        archive_path: path.to_string_lossy().into_owned(),
        track: track.to_string(),
        verdict,
        exit_code,
        auto_extracted: facts,
        missing_prerequisites: Vec::new(),
        unverified_calibrations: unverified_cals,
        chamber_reports: chamber_reps,
        hdt_reports: hdt_reps,
        static_audit_passed: Some(st_rep.passed),
        static_audit_failures: st_rep.failures,
        static_audit_warnings: st_warnings,
        six_pillars_passed: Some(sp_passed),
        six_pillars_failures: sp_failures,
        tsp_passed: Some(tsp_pass_b),
        tsp_failures: tsp_fail_t,
        bsp_passed: Some(bsp_pass_b),
        bsp_failures: bsp_fail_t,
        irn_passed: Some(irn_pass_b),
        irn_failures: irn_fail_t,
        material_recommendations: recs,
        failures: dedup_failures,
        warnings: dedup_warnings,
        detail,
        fix_actions,
        panoramic_checked_gates: pano_checked,
        plate_count: st_rep.plate_count,
        total_object_count: st_rep.total_object_count,
        audited_object_count: st_rep.audited_object_count,
        plates_inventory: st_rep.plates_inventory,
    })
}

#[derive(Debug, Clone, Default)]
pub struct LedgerUpdateRequest {
    pub dry_key: Option<String>,
    pub dry_date: Option<String>,
    pub dry_temp_c: f64,
    pub dry_hours: f64,
    pub sealed_container: bool,
    pub cal_key: Option<String>,
    pub cal_material_type: Option<String>,
    pub cal_flow_ratio: Option<f64>,
    pub cal_pa_k: Option<f64>,
    pub cal_temp_c: Option<f64>,
    pub cal_mvs_mm3s: Option<f64>,
    pub cal_verified_physical: bool,
    pub enclosure_state: Option<String>,
    pub active_build_plate: Option<String>,
    pub print_intent: Option<String>,
    pub tpu_external_spool: Option<bool>,
    pub nozzle_hrc: Option<i32>,
    pub custom_material: Option<Map<String, Value>>,
    pub today: Option<NaiveDate>,
}

pub fn update_print_context_ledger(
    context_path: &Path,
    req: &LedgerUpdateRequest,
) -> Result<PathBuf, String> {
    let path = crate::io_util::canonicalize_clean(context_path);
    let cur_day = req
        .today
        .unwrap_or_else(|| Local::now().date_naive())
        .format("%Y-%m-%d")
        .to_string();
    let mut manifest = if path.is_file() {
        load_print_readiness_manifest(&path)?
    } else {
        PrintReadinessManifest::default()
    };

    if let Some(ref dk) = req.dry_key {
        let rec = FilamentDryRecord {
            filament_key: dk.clone(),
            dried_at: Some(req.dry_date.clone().unwrap_or_else(|| cur_day.clone())),
            drying_temp_c: req.dry_temp_c,
            drying_hours: req.dry_hours,
            spool_batch: String::new(),
            sealed_container: req.sealed_container,
            note: format!("source=m3f_record; recorded_at={cur_day}"),
        };
        manifest.filament_dry_records.insert(dk.clone(), rec);
    }

    if let Some(ref ck) = req.cal_key {
        let (Some(flow), Some(pa_k)) = (req.cal_flow_ratio, req.cal_pa_k) else {
            return Err("--calibration 必须同时提供 --flow 与 --pa-k".into());
        };
        let mtype = req.cal_material_type.clone().unwrap_or_else(|| ck.clone());
        let rec = FlowPaCalibrationRecord {
            material_type: mtype,
            calibrated_at: Some(cur_day.clone()),
            interval_days: 180,
            flow_ratio: flow,
            pressure_advance_k: pa_k,
            max_volumetric_speed_mm3s: req.cal_mvs_mm3s.unwrap_or(15.0),
            source: "m3f_user_calibration".into(),
            note: format!("recorded_at={cur_day}"),
            calibrated_nozzle_temp_c: req.cal_temp_c,
            spool_batch: String::new(),
            flow_verified_physical: req.cal_verified_physical,
        };
        manifest.spool_flow_pa_calibrations.insert(ck.clone(), rec);
    }

    if let Some(ref enc) = req.enclosure_state {
        if !VALID_ENCLOSURE_STATES.contains(&enc.as_str()) {
            return Err(format!(
                "enclosure_state 必须属于 {VALID_ENCLOSURE_STATES:?}, 收到 {enc:?}"
            ));
        }
        manifest
            .shop_floor_context
            .insert("enclosure_state".into(), Value::String(enc.clone()));
        manifest
            .shop_floor_context
            .insert("enclosure_updated_at".into(), Value::String(cur_day));
    }
    if let Some(ref plate) = req.active_build_plate {
        manifest
            .shop_floor_context
            .insert("active_build_plate".into(), Value::String(plate.clone()));
    }
    if let Some(ref intent) = req.print_intent {
        if !VALID_PRINT_INTENTS.contains(&intent.as_str()) {
            return Err(format!(
                "print_intent 必须属于 {VALID_PRINT_INTENTS:?}, 收到 {intent:?}"
            ));
        }
        manifest
            .shop_floor_context
            .insert("default_print_intent".into(), Value::String(intent.clone()));
    }
    if let Some(tpu_ext) = req.tpu_external_spool {
        manifest
            .shop_floor_context
            .insert("external_spool_for_tpu".into(), Value::Bool(tpu_ext));
    }
    if let Some(ref cm) = req.custom_material {
        let cm_key = cm
            .get("key")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "custom_material 必须含非空 key".to_string())?
            .to_string();
        let entry = manifest
            .shop_floor_context
            .entry("custom_materials".to_string())
            .or_insert_with(|| Value::Object(Map::new()));
        if let Some(map) = entry.as_object_mut() {
            map.insert(cm_key, Value::Object(cm.clone()));
        }
    }
    if let Some(hrc) = req.nozzle_hrc {
        manifest.printer_baseline.min_nozzle_hrc = hrc;
    }

    save_print_readiness_manifest(&manifest, &path)?;
    Ok(path)
}
