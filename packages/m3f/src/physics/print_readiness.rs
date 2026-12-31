use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{Local, NaiveDate};
use serde::{Deserialize, Serialize};
use tempfile::NamedTempFile;

use crate::physics::ambient::{
    AmbientEnvironment, ambient_from_snapshot, resolve_ambient_state,
    solve_ambient_hygro_dry_window, validate_ambient_snapshot_dict,
};
use crate::physics::materials::{find_family_profile, lookup_benchmark_defaults};
use crate::physics::round_n;

pub const PRINT_READINESS_RELPATH: &str = "docs/print_readiness.json";
pub const PROJECT_READINESS_RELPATH: &str = "docs/print_readiness.json";
pub const READINESS_SCHEMA_VERSION: u32 = 1;
const MAX_READINESS_FILE_BYTES: u64 = 2 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrinterBaselineSpec {
    pub key: String,
    pub printer_model: String,
    pub printer_settings_id: String,
    pub nozzle_diameter_mm: f64,
    pub nozzle_volume_type: String,
    pub nozzle_material: String,
    pub min_nozzle_hrc: i32,
    pub bed_type: String,
    #[serde(default = "default_true")]
    pub auto_bed_leveling: bool,
    #[serde(default)]
    pub notes: String,
}

fn default_true() -> bool {
    true
}

pub fn p2s_carbide_04_engineering_baseline() -> PrinterBaselineSpec {
    PrinterBaselineSpec {
        key: "p2s_carbide_hf04_engineering".into(),
        printer_model: "Bambu Lab P2S".into(),
        printer_settings_id: "P2S 0.4".into(),
        nozzle_diameter_mm: 0.40,
        nozzle_volume_type: "High Flow".into(),
        nozzle_material: "Tungsten Carbide".into(),
        min_nozzle_hrc: 40,
        bed_type: "Engineering Plate".into(),
        auto_bed_leveling: true,
        notes: "全仓锁定底层机台: P2S + 碳化钨高流量 0.4 mm 喷嘴 + 工程打印板 + 自动调平默认开启"
            .into(),
    }
}

impl Default for PrinterBaselineSpec {
    fn default() -> Self {
        p2s_carbide_04_engineering_baseline()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FilamentDryRecord {
    pub filament_key: String,
    #[serde(default)]
    pub dried_at: Option<String>,
    #[serde(default = "default_dry_temp")]
    pub drying_temp_c: f64,
    #[serde(default = "default_dry_hours")]
    pub drying_hours: f64,
    #[serde(default)]
    pub spool_batch: String,
    #[serde(default = "default_true")]
    pub sealed_container: bool,
    #[serde(default)]
    pub note: String,
}

fn default_dry_temp() -> f64 {
    65.0
}
fn default_dry_hours() -> f64 {
    6.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FlowPaCalibrationRecord {
    pub material_type: String,
    #[serde(default)]
    pub calibrated_at: Option<String>,
    #[serde(default = "default_interval_days")]
    pub interval_days: i32,
    #[serde(default = "default_flow_ratio")]
    pub flow_ratio: f64,
    #[serde(default = "default_pa_k")]
    pub pressure_advance_k: f64,
    #[serde(default = "default_mvs")]
    pub max_volumetric_speed_mm3s: f64,
    #[serde(default = "default_source")]
    pub source: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub calibrated_nozzle_temp_c: Option<f64>,
    #[serde(default)]
    pub spool_batch: String,
    #[serde(default = "default_true")]
    pub flow_verified_physical: bool,
}

fn default_interval_days() -> i32 {
    180
}
fn default_flow_ratio() -> f64 {
    0.95
}
fn default_pa_k() -> f64 {
    0.027
}
fn default_mvs() -> f64 {
    11.5
}
fn default_source() -> String {
    "P2S_HF04_FILAMENT_BENCHMARKS".into()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrintReadinessManifest {
    #[serde(default = "p2s_carbide_04_engineering_baseline")]
    pub printer_baseline: PrinterBaselineSpec,
    #[serde(default = "default_dry_max_age_days")]
    pub dry_max_age_days: i32,
    #[serde(default)]
    pub filament_dry_records: BTreeMap<String, FilamentDryRecord>,
    #[serde(default)]
    pub flow_pa_calibrations: BTreeMap<String, FlowPaCalibrationRecord>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub spool_flow_pa_calibrations: BTreeMap<String, FlowPaCalibrationRecord>,
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub notes: String,
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub machine_maintenance: serde_json::Map<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_filament_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub required_materials: Vec<String>,
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub ambient_snapshot: serde_json::Map<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub shop_floor_context: serde_json::Map<String, serde_json::Value>,
}

fn default_dry_max_age_days() -> i32 {
    30
}
fn default_schema_version() -> u32 {
    READINESS_SCHEMA_VERSION
}

impl Default for PrintReadinessManifest {
    fn default() -> Self {
        Self {
            printer_baseline: p2s_carbide_04_engineering_baseline(),
            dry_max_age_days: 30,
            filament_dry_records: BTreeMap::new(),
            flow_pa_calibrations: BTreeMap::new(),
            spool_flow_pa_calibrations: BTreeMap::new(),
            schema_version: READINESS_SCHEMA_VERSION,
            notes: String::new(),
            machine_maintenance: serde_json::Map::new(),
            required_filament_keys: Vec::new(),
            required_materials: Vec::new(),
            ambient_snapshot: serde_json::Map::new(),
            shop_floor_context: serde_json::Map::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrintReadinessReport {
    pub manifest_path: String,
    pub passed: bool,
    pub print_ready: bool,
    pub baseline_ok: bool,
    pub failures: Vec<String>,
    pub warnings: Vec<String>,
    pub dry_status: BTreeMap<String, String>,
    pub calibration_status: BTreeMap<String, String>,
    pub detail: String,
    pub project_manifest_path: Option<String>,
    pub merged_project_manifest: bool,
    pub temperature_coupling_status: BTreeMap<String, String>,
    pub spool_calibration_status: BTreeMap<String, String>,
    pub effective_dry_max_age_days: BTreeMap<String, f64>,
    pub ambient_summary: BTreeMap<String, serde_json::Value>,
}

pub fn parse_iso_date(raw: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d").ok()
}

pub fn material_type_for_stock_spool(spool_key: &str) -> Option<&'static str> {
    match spool_key.trim().to_ascii_lowercase().as_str() {
        "black_petg_cf"
        | "titan_gray_petg_cf"
        | "brick_red_petg_cf"
        | "malachite_green_petg_cf"
        // Legacy compatibility aliases
        | "indigo_blue_petg_cf"
        | "violet_purple_petg_cf" => Some("PETG-CF"),
        "black_petg" | "polymaker_petg_gray" => Some("PETG"),
        _ => None,
    }
}

pub fn spool_age_batch_for_stock(spool_key: &str) -> &'static str {
    match spool_key.trim().to_ascii_lowercase().as_str() {
        "black_petg_cf" | "titan_gray_petg_cf" | "violet_purple_petg_cf" => "new_2026_12_19",
        "brick_red_petg_cf" | "malachite_green_petg_cf" | "indigo_blue_petg_cf" => "older_batch",
        "black_petg" | "polymaker_petg_gray" => "unknown",
        _ => "unknown",
    }
}

pub fn is_provisional_dry_note(note: &str) -> bool {
    let low = note.to_ascii_lowercase();
    low.contains("provisional") || note.contains("待失重") || note.contains("未满")
}

pub fn is_strong_hygro_material(mat: &str) -> bool {
    let up = mat.trim().to_ascii_uppercase();
    up.contains("PETG")
        || up.contains("PA")
        || up.contains("PC")
        || up.contains("TPU")
        || up.contains("NYLON")
        || up.contains("PVA")
        || up.contains("BVOH")
}

pub fn has_contradictory_unverified_note(note: &str) -> bool {
    let low = note.to_ascii_lowercase();
    note.contains("非新实测")
        || note.contains("待实测")
        || note.contains("沿用")
        || low.contains("provisional")
        || low.contains("unverified")
}

fn process_nozzle_temp_for_material(material_type: &str) -> Option<f64> {
    let key = material_type.trim().to_ascii_uppercase();
    if let Some(bm) = lookup_benchmark_defaults(&key) {
        return Some(bm.nozzle_temp_c);
    }
    if let Some(prof) = find_family_profile(&key) {
        return Some(prof.recommended_temp_c);
    }
    None
}

pub fn resolve_print_readiness_path(source: &Path) -> PathBuf {
    if source.is_dir() {
        source.join("docs").join("print_readiness.json")
    } else {
        source.to_path_buf()
    }
}

pub fn resolve_project_root(start: Option<&Path>) -> PathBuf {
    let base = match start {
        Some(p) => std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf()),
        None => std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
    };
    let cur = if base.is_dir() {
        base
    } else {
        base.parent().unwrap_or(&base).to_path_buf()
    };
    let chain: Vec<PathBuf> = cur.ancestors().map(|p| p.to_path_buf()).collect();
    for cand in &chain {
        if cand.join(".git").exists() {
            return cand.clone();
        }
    }
    for cand in &chain {
        let py = cand.join("pyproject.toml");
        if py.is_file()
            && let Ok(txt) = crate::io_util::read_bounded_utf8(&py, 512 * 1024)
            && txt.contains("[tool.uv.workspace]")
        {
            return cand.clone();
        }
    }
    for cand in &chain {
        if cand.join("pyproject.toml").is_file() {
            return cand.clone();
        }
    }
    cur
}

pub fn find_project_readiness_manifest(start: Option<&Path>) -> Option<PathBuf> {
    let root = resolve_project_root(start);
    let cand = root.join("docs").join("print_readiness.json");
    if cand.is_file() { Some(cand) } else { None }
}

pub fn load_print_readiness_manifest(source: &Path) -> Result<PrintReadinessManifest, String> {
    let path = resolve_print_readiness_path(source);
    let raw = crate::io_util::read_bounded_utf8(&path, MAX_READINESS_FILE_BYTES as usize)
        .map_err(|e| format!("无法读取 {}: {e}", path.display()))?;
    let val: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|e| format!("{}: JSON 解析失败: {e}", path.display()))?;
    if !val.is_object() {
        return Err(format!("{}: manifest 必须为 JSON 对象", path.display()));
    }
    let mut m: PrintReadinessManifest = serde_json::from_value(val)
        .map_err(|e| format!("{}: manifest 字段解析失败: {e}", path.display()))?;
    for (k, v) in &mut m.filament_dry_records {
        if v.filament_key.is_empty() {
            v.filament_key = k.clone();
        }
    }
    for (k, v) in &mut m.flow_pa_calibrations {
        if v.material_type.is_empty() {
            v.material_type = k.clone();
        }
    }
    Ok(m)
}

/// Cross-platform atomic write of print_readiness.json via NamedTempFile in target parent directory.
pub fn save_print_readiness_manifest(
    manifest: &PrintReadinessManifest,
    target: &Path,
) -> Result<PathBuf, String> {
    let path = resolve_print_readiness_path(target);
    let parent = path
        .parent()
        .ok_or_else(|| format!("目标路径无父目录: {}", path.display()))?;
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("无法创建目录 {}: {e}", parent.display()))?;

    let mut payload =
        serde_json::to_string_pretty(manifest).map_err(|e| format!("序列化 manifest 失败: {e}"))?;
    payload.push('\n');

    let mut tmp = NamedTempFile::new_in(parent)
        .map_err(|e| format!("创建临时文件失败 ({}): {e}", parent.display()))?;
    tmp.write_all(payload.as_bytes())
        .map_err(|e| format!("写入临时文件失败: {e}"))?;
    tmp.as_file()
        .sync_all()
        .map_err(|e| format!("落盘 sync_all 失败: {e}"))?;
    tmp.persist(&path)
        .map_err(|e| format!("原子替换 {} 失败: {e}", path.display()))?;
    Ok(path)
}

pub fn merge_print_readiness_manifests(
    package_manifest: &PrintReadinessManifest,
    project_manifest: Option<&PrintReadinessManifest>,
) -> (PrintReadinessManifest, Vec<String>) {
    let Some(proj) = project_manifest else {
        return (package_manifest.clone(), Vec::new());
    };
    let mut warnings = Vec::new();
    let mut dry_merged = package_manifest.filament_dry_records.clone();
    for (key, rec) in &proj.filament_dry_records {
        if let Some(existing) = dry_merged.get(key)
            && existing != rec
        {
            warnings.push(format!(
                "包级烘干记录 {key:?} 与全项目共享真源不一致, 已采用项目级真源 (请清理包级重复)"
            ));
        }
        dry_merged.insert(key.clone(), rec.clone());
    }

    let mut cal_merged = package_manifest.flow_pa_calibrations.clone();
    for (mat, rec) in &proj.flow_pa_calibrations {
        if let Some(existing) = cal_merged.get(mat)
            && existing != rec
        {
            warnings.push(format!(
                "包级 Flow/PA 校准 {mat:?} 与全项目共享真源不一致, 已采用项目级真源 (请清理包级重复)"
            ));
        }
        cal_merged.insert(mat.clone(), rec.clone());
    }

    let mut spool_cal_merged = package_manifest.spool_flow_pa_calibrations.clone();
    for (sk, rec) in &proj.spool_flow_pa_calibrations {
        if let Some(existing) = spool_cal_merged.get(sk)
            && existing != rec
        {
            warnings.push(format!(
                "包级分卷 Flow/PA 校准 {sk:?} 与全项目共享真源不一致, 已采用项目级真源 (请清理包级重复)"
            ));
        }
        spool_cal_merged.insert(sk.clone(), rec.clone());
    }

    let merged = PrintReadinessManifest {
        printer_baseline: proj.printer_baseline.clone(),
        dry_max_age_days: proj.dry_max_age_days,
        filament_dry_records: dry_merged,
        flow_pa_calibrations: cal_merged,
        spool_flow_pa_calibrations: spool_cal_merged,
        schema_version: proj.schema_version,
        notes: if !package_manifest.notes.is_empty() {
            package_manifest.notes.clone()
        } else {
            proj.notes.clone()
        },
        machine_maintenance: if !proj.machine_maintenance.is_empty() {
            proj.machine_maintenance.clone()
        } else {
            package_manifest.machine_maintenance.clone()
        },
        required_filament_keys: if !package_manifest.required_filament_keys.is_empty() {
            package_manifest.required_filament_keys.clone()
        } else {
            proj.required_filament_keys.clone()
        },
        required_materials: if !package_manifest.required_materials.is_empty() {
            package_manifest.required_materials.clone()
        } else {
            proj.required_materials.clone()
        },
        ambient_snapshot: if !package_manifest.ambient_snapshot.is_empty() {
            package_manifest.ambient_snapshot.clone()
        } else {
            proj.ambient_snapshot.clone()
        },
        shop_floor_context: if !package_manifest.shop_floor_context.is_empty() {
            package_manifest.shop_floor_context.clone()
        } else {
            proj.shop_floor_context.clone()
        },
    };
    (merged, warnings)
}

fn baseline_diffs(actual: &PrinterBaselineSpec, expected: &PrinterBaselineSpec) -> Vec<String> {
    let mut diffs = Vec::new();
    if actual.printer_model != expected.printer_model {
        diffs.push(format!(
            "printer_model={:?} (期望 {:?})",
            actual.printer_model, expected.printer_model
        ));
    }
    if actual.printer_settings_id != expected.printer_settings_id {
        diffs.push(format!(
            "printer_settings_id={:?} (期望 {:?})",
            actual.printer_settings_id, expected.printer_settings_id
        ));
    }
    if (actual.nozzle_diameter_mm - expected.nozzle_diameter_mm).abs() > 1e-6 {
        diffs.push(format!(
            "nozzle_diameter_mm={} (期望 {})",
            actual.nozzle_diameter_mm, expected.nozzle_diameter_mm
        ));
    }
    if actual.nozzle_volume_type != expected.nozzle_volume_type {
        diffs.push(format!(
            "nozzle_volume_type={:?} (期望 {:?})",
            actual.nozzle_volume_type, expected.nozzle_volume_type
        ));
    }
    if actual.nozzle_material != expected.nozzle_material {
        diffs.push(format!(
            "nozzle_material={:?} (期望 {:?})",
            actual.nozzle_material, expected.nozzle_material
        ));
    }
    if actual.min_nozzle_hrc != expected.min_nozzle_hrc {
        diffs.push(format!(
            "min_nozzle_hrc={} (期望 {})",
            actual.min_nozzle_hrc, expected.min_nozzle_hrc
        ));
    }
    if actual.bed_type != expected.bed_type {
        diffs.push(format!(
            "bed_type={:?} (期望 {:?})",
            actual.bed_type, expected.bed_type
        ));
    }
    if actual.auto_bed_leveling != expected.auto_bed_leveling {
        diffs.push(format!(
            "auto_bed_leveling={} (期望 {})",
            actual.auto_bed_leveling, expected.auto_bed_leveling
        ));
    }
    diffs
}

pub struct ValidateReadinessOptions<'a> {
    pub as_of: Option<NaiveDate>,
    pub required_filament_keys: &'a [String],
    pub required_materials: &'a [String],
    pub require_dry: bool,
    pub require_calibration_date: bool,
    pub expected_baseline: PrinterBaselineSpec,
    pub project_manifest_path: Option<&'a Path>,
    pub use_project_manifest: bool,
    pub ambient: Option<&'a AmbientEnvironment>,
}

impl Default for ValidateReadinessOptions<'_> {
    fn default() -> Self {
        Self {
            as_of: None,
            required_filament_keys: &[],
            required_materials: &[],
            require_dry: false,
            require_calibration_date: false,
            expected_baseline: p2s_carbide_04_engineering_baseline(),
            project_manifest_path: None,
            use_project_manifest: true,
            ambient: None,
        }
    }
}

pub fn validate_print_readiness_manifest(
    manifest_in: &PrintReadinessManifest,
    manifest_label: &str,
    project_manifest: Option<(&PrintReadinessManifest, &Path)>,
    opts: &ValidateReadinessOptions<'_>,
) -> PrintReadinessReport {
    let mut failures = Vec::new();
    let mut warnings = Vec::new();

    let (manifest, merged_project, project_path_str) = if let Some((proj, ppath)) = project_manifest
    {
        let (m, mw) = merge_print_readiness_manifests(manifest_in, Some(proj));
        warnings.extend(mw);
        (m, true, Some(ppath.display().to_string()))
    } else {
        (manifest_in.clone(), false, None)
    };

    let now = opts.as_of.unwrap_or_else(|| Local::now().date_naive());

    if manifest.schema_version != READINESS_SCHEMA_VERSION {
        failures.push(format!(
            "print_readiness schema_version={} != {READINESS_SCHEMA_VERSION}",
            manifest.schema_version
        ));
    }
    if manifest.dry_max_age_days <= 0 {
        failures.push(format!(
            "dry_max_age_days={} 必须为正整数",
            manifest.dry_max_age_days
        ));
    }

    let bdiffs = baseline_diffs(&manifest.printer_baseline, &opts.expected_baseline);
    let baseline_ok = bdiffs.is_empty();
    if !baseline_ok {
        failures.push(format!(
            "机台基线偏离 {}: {}",
            opts.expected_baseline.key,
            bdiffs.join("; ")
        ));
    }

    // Ambient snapshot PII & physical range validation (AMB-02)
    let mut snap_ambient: Option<AmbientEnvironment> = None;
    if !manifest.ambient_snapshot.is_empty() {
        let snap_errors = validate_ambient_snapshot_dict(&manifest.ambient_snapshot);
        if !snap_errors.is_empty() {
            for se in snap_errors {
                failures.push(format!("ambient_snapshot 脱敏/校验失败: {se}"));
            }
        } else if opts.ambient.is_none()
            && let Ok(env) = ambient_from_snapshot(&manifest.ambient_snapshot)
        {
            snap_ambient = Some(env);
        }
    }
    let effective_ambient = opts.ambient.or(snap_ambient.as_ref());

    let mut ambient_summary = BTreeMap::new();
    if let Some(amb) = effective_ambient
        && let Ok(res_amb) = resolve_ambient_state(Some(amb), 70.0)
    {
        ambient_summary.insert("t_ambient_c".into(), serde_json::json!(res_amb.t_ambient_c));
        ambient_summary.insert(
            "rh_ambient_pct".into(),
            serde_json::json!(res_amb.rh_ambient_pct),
        );
        ambient_summary.insert("t_chamber_c".into(), serde_json::json!(res_amb.t_chamber_c));
        ambient_summary.insert(
            "rh_chamber_pct".into(),
            serde_json::json!(res_amb.rh_chamber_pct),
        );
        ambient_summary.insert("dew_point_c".into(), serde_json::json!(res_amb.dew_point_c));
        ambient_summary.insert("ams_rh_pct".into(), serde_json::json!(res_amb.ams_rh_pct));
        ambient_summary.insert("hvac_mode".into(), serde_json::json!(res_amb.hvac_mode));
        ambient_summary.insert(
            "enclosure_type".into(),
            serde_json::json!(res_amb.enclosure_type),
        );
        ambient_summary.insert("source".into(), serde_json::json!(res_amb.source));
        ambient_summary.insert(
            "observed_at_utc".into(),
            serde_json::json!(res_amb.observed_at_utc),
        );
        ambient_summary.insert("confidence".into(), serde_json::json!(res_amb.confidence));
        ambient_summary.insert(
            "is_live_verified".into(),
            serde_json::json!(res_amb.is_live_verified),
        );
        ambient_summary.insert("is_nominal".into(), serde_json::json!(res_amb.is_nominal));
    }

    // Dry records
    let mut req_dry: BTreeSet<String> = opts.required_filament_keys.iter().cloned().collect();
    req_dry.extend(manifest.required_filament_keys.iter().cloned());
    let dry_keys: Vec<String> = if !req_dry.is_empty() {
        req_dry.into_iter().collect()
    } else {
        manifest.filament_dry_records.keys().cloned().collect()
    };

    let mut dry_status = BTreeMap::new();
    let mut effective_dry_max_age_days = BTreeMap::new();
    let mut dry_all_ok = true;
    for key in &dry_keys {
        let Some(rec) = manifest.filament_dry_records.get(key) else {
            dry_status.insert(key.clone(), "missing".into());
            dry_all_ok = false;
            let msg =
                format!("耗材 {key:?} 缺少干燥档案 (请先烘干并用 record-dry 登记日期/温度/时长)");
            if opts.require_dry {
                failures.push(msg);
            } else {
                warnings.push(msg);
            }
            continue;
        };
        if rec.drying_temp_c + 1e-6 < 60.0 || rec.drying_hours + 1e-6 < 4.0 {
            dry_status.insert(key.clone(), "insufficient_recipe".into());
            dry_all_ok = false;
            let msg = format!(
                "耗材 {key:?} 烘干参数不足 (temp={}°C, hours={}h; 要求 >=60°C 且 >=4h)",
                rec.drying_temp_c, rec.drying_hours
            );
            if opts.require_dry {
                failures.push(msg);
            } else {
                warnings.push(msg);
            }
            continue;
        }
        let Some(raw_date) = rec.dried_at.as_deref().filter(|s| !s.is_empty()) else {
            dry_status.insert(key.clone(), "needs-physical".into());
            dry_all_ok = false;
            let msg = format!("耗材 {key:?} 尚未登记烘干日期 (needs-physical, 禁止编造实测)");
            if opts.require_dry {
                failures.push(msg);
            } else {
                warnings.push(msg);
            }
            continue;
        };
        let Some(parsed) = parse_iso_date(raw_date) else {
            dry_status.insert(key.clone(), "invalid_date".into());
            dry_all_ok = false;
            let msg = format!("耗材 {key:?} 烘干日期 {raw_date:?} 非法 (需 YYYY-MM-DD)");
            if opts.require_dry {
                failures.push(msg);
            } else {
                warnings.push(msg);
            }
            continue;
        };
        let age = (now - parsed).num_days();
        let mut max_age_eff = manifest.dry_max_age_days as f64;
        let mut used_conservative_prov = false;
        let sp_mat_dry = material_type_for_stock_spool(key).unwrap_or("PETG-CF");
        let sp_batch_dry = spool_age_batch_for_stock(key);
        let is_prov_short = is_strong_hygro_material(sp_mat_dry)
            && (rec.drying_hours + 1e-6 < 18.0 || is_provisional_dry_note(&rec.note));
        if let Some(amb) = effective_ambient
            && let Ok(res_amb_dry) = resolve_ambient_state(Some(amb), 70.0)
        {
            if res_amb_dry.is_nominal && rec.sealed_container && !is_prov_short {
                max_age_eff = manifest.dry_max_age_days as f64;
                effective_dry_max_age_days.insert(key.clone(), round_n(max_age_eff, 3));
            } else if res_amb_dry.is_nominal && rec.sealed_container && is_prov_short {
                let cons_amb = AmbientEnvironment {
                    indoor_temp_c: Some(23.0),
                    indoor_rh_pct: Some(60.0),
                    ..AmbientEnvironment::nominal()
                };
                let eff_batch = if matches!(sp_batch_dry, "older_batch" | "unknown") {
                    "older_batch"
                } else {
                    sp_batch_dry
                };
                if let Ok(dw_rep) = solve_ambient_hygro_dry_window(
                    sp_mat_dry,
                    Some(&cons_amb),
                    rec.sealed_container,
                    rec.drying_hours,
                    eff_batch,
                    Some(manifest.dry_max_age_days),
                    70.0,
                ) {
                    max_age_eff = dw_rep.effective_dry_max_age_days;
                    effective_dry_max_age_days.insert(key.clone(), round_n(max_age_eff, 3));
                    used_conservative_prov = matches!(sp_batch_dry, "older_batch" | "unknown");
                }
                if rec.drying_hours + 1e-6 < 18.0 {
                    warnings.push(format!(
                        "DRY-PROV-01: 耗材 {key:?} ({sp_batch_dry}) 烘干时长 {}h < 18h (标态下按 23°C/60%RH 保守基准收紧有效窗至 {max_age_eff:.2}d)",
                        rec.drying_hours
                    ));
                }
            } else if let Ok(dw_rep) = solve_ambient_hygro_dry_window(
                sp_mat_dry,
                Some(amb),
                rec.sealed_container,
                rec.drying_hours,
                sp_batch_dry,
                Some(manifest.dry_max_age_days),
                70.0,
            ) {
                max_age_eff = dw_rep.effective_dry_max_age_days;
                effective_dry_max_age_days.insert(key.clone(), round_n(max_age_eff, 3));
            }
        } else if matches!(sp_batch_dry, "older_batch" | "unknown") && is_prov_short {
            let cons_amb = AmbientEnvironment {
                indoor_temp_c: Some(23.0),
                indoor_rh_pct: Some(60.0),
                ..AmbientEnvironment::nominal()
            };
            if let Ok(dw_rep) = solve_ambient_hygro_dry_window(
                sp_mat_dry,
                Some(&cons_amb),
                rec.sealed_container,
                rec.drying_hours,
                "older_batch",
                Some(manifest.dry_max_age_days),
                70.0,
            ) {
                max_age_eff = dw_rep.effective_dry_max_age_days;
                effective_dry_max_age_days.insert(key.clone(), round_n(max_age_eff, 3));
                used_conservative_prov = true;
            }
        }
        if age < 0 {
            dry_status.insert(key.clone(), "future_date".into());
            dry_all_ok = false;
            let msg = format!("耗材 {key:?} 烘干日期 {raw_date} 晚于基准日 {now}");
            if opts.require_dry {
                failures.push(msg);
            } else {
                warnings.push(msg);
            }
        } else if (age as f64) > max_age_eff + 1e-9 {
            let max_age_str = if (max_age_eff - max_age_eff.round()).abs() < 1e-6 {
                format!("{}d", max_age_eff.round() as i64)
            } else {
                format!("{max_age_eff:.2}d")
            };
            if used_conservative_prov {
                dry_status.insert(key.clone(), format!("needs-redry({age}d>{max_age_str})"));
                dry_all_ok = false;
                let msg = format!(
                    "DRY-PROV-01: 耗材 {key:?} ({sp_batch_dry}, {}h<18h/provisional) 无实时快照按 23°C/60%RH 保守基准已过期 {age} 天 (> {max_age_str}), 判定 needs-redry 强阻断 (请 >=18h@65-70°C 重烘并登记)",
                    rec.drying_hours
                );
                if opts.require_dry {
                    failures.push(msg);
                } else {
                    warnings.push(msg);
                }
            } else {
                dry_status.insert(key.clone(), format!("expired({age}d>{max_age_str})"));
                dry_all_ok = false;
                let msg = format!(
                    "耗材 {key:?} 烘干日期 {raw_date} 已过期 {age} 天 (> 环境等效有效窗 {max_age_str}, 清单静态上限 {} 天), 请重新烘干并登记",
                    manifest.dry_max_age_days
                );
                if opts.require_dry {
                    failures.push(msg);
                } else {
                    warnings.push(msg);
                }
            }
        } else {
            dry_status.insert(key.clone(), format!("ok({age}d)"));
        }
    }

    // Flow / PA calibrations
    let mut req_cal: BTreeSet<String> = opts.required_materials.iter().cloned().collect();
    req_cal.extend(manifest.required_materials.iter().cloned());
    let cal_materials: Vec<String> = if !req_cal.is_empty() {
        req_cal.into_iter().collect()
    } else {
        manifest.flow_pa_calibrations.keys().cloned().collect()
    };

    let mut calibration_status = BTreeMap::new();
    let mut cal_all_ok = true;
    for mat in &cal_materials {
        let Some(rec) = manifest.flow_pa_calibrations.get(mat) else {
            calibration_status.insert(mat.clone(), "missing".into());
            cal_all_ok = false;
            let msg = format!("材质 {mat:?} 缺少 Flow/PA 校准档案");
            if opts.require_calibration_date {
                failures.push(msg);
            } else {
                warnings.push(msg);
            }
            continue;
        };
        if rec.interval_days <= 0 || rec.interval_days > 183 {
            calibration_status.insert(mat.clone(), "invalid_interval".into());
            cal_all_ok = false;
            failures.push(format!(
                "材质 {mat:?} 校准周期 {} 天非法 (要求 1..183 天, 默认半年 180 天)",
                rec.interval_days
            ));
            continue;
        }
        if rec.flow_ratio <= 0.0
            || rec.pressure_advance_k < 0.0
            || rec.max_volumetric_speed_mm3s <= 0.0
        {
            calibration_status.insert(mat.clone(), "invalid_values".into());
            cal_all_ok = false;
            failures.push(format!("材质 {mat:?} 的 Flow/PA/MVS 参数必须为正数"));
            continue;
        }
        let Some(cal_at) = rec.calibrated_at.as_deref().filter(|s| !s.is_empty()) else {
            calibration_status.insert(mat.clone(), "needs-physical".into());
            cal_all_ok = false;
            let msg = format!("材质 {mat:?} 尚未登记上次 Flow/PA 校准日期 (needs-physical)");
            if opts.require_calibration_date {
                failures.push(msg);
            } else {
                warnings.push(msg);
            }
            continue;
        };
        let Some(parsed) = parse_iso_date(cal_at) else {
            calibration_status.insert(mat.clone(), "invalid_date".into());
            cal_all_ok = false;
            let msg = format!("材质 {mat:?} 校准日期 {cal_at:?} 非法 (需 YYYY-MM-DD)");
            if opts.require_calibration_date {
                failures.push(msg);
            } else {
                warnings.push(msg);
            }
            continue;
        };
        let age = (now - parsed).num_days();
        let mut st = if age < 0 {
            cal_all_ok = false;
            let msg = format!("材质 {mat:?} 校准日期 {cal_at} 晚于基准日 {now}");
            if opts.require_calibration_date {
                failures.push(msg);
            } else {
                warnings.push(msg);
            }
            "future_date".to_string()
        } else if age > rec.interval_days as i64 {
            cal_all_ok = false;
            let msg = format!(
                "材质 {mat:?} Flow/PA 校准时隔 {age} 天超过 {} 天有效期, 请重标",
                rec.interval_days
            );
            if opts.require_calibration_date {
                failures.push(msg);
            } else {
                warnings.push(msg);
            }
            format!("expired({age}d>{}d)", rec.interval_days)
        } else {
            format!("ok({age}d<={}d)", rec.interval_days)
        };
        if rec.flow_verified_physical && has_contradictory_unverified_note(&rec.note) {
            st = format!("{st}; cal_consist_contradiction");
            cal_all_ok = false;
            failures.push(format!(
                "CAL-CONSIST-01: 材质 {mat:?} 账本标记 flow_verified_physical=true 但备注自相矛盾 ({:?}), 严禁脏账本假绿",
                rec.note
            ));
        }
        if !rec.flow_verified_physical {
            st = format!("{st}; flow_official_default_pending_s7");
            warnings.push(format!(
                "材质 {mat:?} flow_ratio={} 为官方默认设定 (flow_verified_physical=false): flow_official_default_pending_s7 (待 S7 流量校准卡实打验证, 非新实测标定)",
                rec.flow_ratio
            ));
        }
        calibration_status.insert(mat.clone(), st);
    }

    // Temperature coupling status
    let mut temperature_coupling_status = BTreeMap::new();
    for mat in &cal_materials {
        let Some(rec) = manifest.flow_pa_calibrations.get(mat) else {
            temperature_coupling_status.insert(mat.clone(), "missing_calibration_record".into());
            continue;
        };
        let expected_temp = process_nozzle_temp_for_material(mat);
        match (rec.calibrated_nozzle_temp_c, expected_temp) {
            (None, _) => {
                temperature_coupling_status
                    .insert(mat.clone(), "missing_calibrated_nozzle_temp_c".into());
                warnings.push(format!(
                    "材质 {mat:?} 校准记录缺 calibrated_nozzle_temp_c, 无法判定温度联动/待重标"
                ));
            }
            (Some(ct), None) => {
                temperature_coupling_status.insert(
                    mat.clone(),
                    format!("unknown_process_temp(calibrated={ct})"),
                );
            }
            (Some(ct), Some(et)) if (ct - et).abs() > 1e-6 => {
                let tag = format!("recalibration_required({mat}:{ct}->{et})");
                temperature_coupling_status.insert(mat.clone(), tag.clone());
                let prev = calibration_status
                    .get(mat)
                    .cloned()
                    .unwrap_or_else(|| "unknown".into());
                calibration_status.insert(mat.clone(), format!("{prev}; {tag}"));
                warnings.push(format!(
                    "材质 {mat:?} Flow/PA 标定温度 {ct}°C != 当前工艺温度 {et}°C: recalibration_required (需按 {et}°C 实打重标; 不伪填标定温度)"
                ));
            }
            (Some(ct), Some(et)) => {
                temperature_coupling_status
                    .insert(mat.clone(), format!("ok(calibrated={ct}==工艺{et})"));
            }
        }
    }

    // Per-spool Flow/PA calibration status
    let mut spool_keys: BTreeSet<String> = opts.required_filament_keys.iter().cloned().collect();
    spool_keys.extend(manifest.filament_dry_records.keys().cloned());
    spool_keys.extend(manifest.spool_flow_pa_calibrations.keys().cloned());

    let mut spool_calibration_status = BTreeMap::new();
    let mut spool_all_ok = true;
    for spool in &spool_keys {
        let Some(srec) = manifest.spool_flow_pa_calibrations.get(spool) else {
            let fb_mat = material_type_for_stock_spool(spool).unwrap_or("unknown");
            spool_calibration_status.insert(spool.clone(), format!("material_fallback({fb_mat})"));
            continue;
        };
        let sp_mat = if !srec.material_type.is_empty() {
            srec.material_type.as_str()
        } else {
            material_type_for_stock_spool(spool).unwrap_or("unknown")
        };
        if srec.interval_days <= 0 || srec.interval_days > 183 {
            spool_calibration_status.insert(spool.clone(), "invalid_interval".into());
            spool_all_ok = false;
            failures.push(format!(
                "分卷 {spool:?} 校准周期 {} 天非法 (要求 1..183 天)",
                srec.interval_days
            ));
            continue;
        }
        if srec.flow_ratio <= 0.0
            || srec.pressure_advance_k < 0.0
            || srec.max_volumetric_speed_mm3s <= 0.0
        {
            spool_calibration_status.insert(spool.clone(), "invalid_values".into());
            spool_all_ok = false;
            failures.push(format!("分卷 {spool:?} 的 Flow/PA/MVS 参数必须为正数"));
            continue;
        }
        let Some(cal_at) = srec.calibrated_at.as_deref().filter(|s| !s.is_empty()) else {
            spool_calibration_status.insert(spool.clone(), "needs-physical".into());
            spool_all_ok = false;
            let msg = format!("分卷 {spool:?} 尚未登记上次 Flow/PA 校准日期 (needs-physical)");
            if opts.require_calibration_date {
                failures.push(msg);
            } else {
                warnings.push(msg);
            }
            continue;
        };
        let Some(parsed) = parse_iso_date(cal_at) else {
            spool_calibration_status.insert(spool.clone(), "invalid_date".into());
            spool_all_ok = false;
            failures.push(format!(
                "分卷 {spool:?} 校准日期 {cal_at:?} 非法 (需 YYYY-MM-DD)"
            ));
            continue;
        };
        let s_age = (now - parsed).num_days();
        if s_age < 0 {
            spool_calibration_status.insert(spool.clone(), "future_date".into());
            spool_all_ok = false;
            failures.push(format!("分卷 {spool:?} 校准日期 {cal_at} 晚于基准日 {now}"));
            continue;
        }
        if s_age > srec.interval_days as i64 {
            spool_calibration_status.insert(
                spool.clone(),
                format!("expired({s_age}d>{}d)", srec.interval_days),
            );
            spool_all_ok = false;
            let msg = format!(
                "分卷 {spool:?} Flow/PA 校准时隔 {s_age} 天超过 {} 天有效期, 请重标",
                srec.interval_days
            );
            if opts.require_calibration_date {
                failures.push(msg);
            } else {
                warnings.push(msg);
            }
            continue;
        }
        let mut sp_status = format!("ok({s_age}d<={}d)", srec.interval_days);
        let expected_sp = process_nozzle_temp_for_material(sp_mat);
        match (srec.calibrated_nozzle_temp_c, expected_sp) {
            (None, _) => {
                sp_status = format!("{sp_status}; missing_calibrated_nozzle_temp_c");
                warnings.push(format!(
                    "分卷 {spool:?} 校准记录缺 calibrated_nozzle_temp_c, 无法判定温度联动/待重标"
                ));
            }
            (Some(_), None) => {
                sp_status = format!("{sp_status}; unknown_process_temp");
            }
            (Some(ct), Some(et)) if (ct - et).abs() > 1e-6 => {
                let sp_tag = format!("recalibration_required(spool:{spool}:{ct}->{et})");
                sp_status = format!("{sp_status}; {sp_tag}");
                warnings.push(format!(
                    "分卷 {spool:?} Flow/PA 标定温度 {ct}°C != 当前工艺温度 {et}°C: recalibration_required (需按 {et}°C 实打重标; 不伪填标定温度)"
                ));
            }
            (Some(ct), Some(et)) => {
                sp_status = format!("{sp_status}; ok(calibrated={ct}==工艺{et})");
            }
        }
        spool_calibration_status.insert(spool.clone(), sp_status);
    }

    let passed = failures.is_empty();
    let print_ready = passed && dry_all_ok && cal_all_ok && spool_all_ok;
    let detail = format!(
        "{manifest_label}: passed={passed} | print_ready={print_ready} | baseline_ok={baseline_ok}"
    );
    PrintReadinessReport {
        manifest_path: manifest_label.to_string(),
        passed,
        print_ready,
        baseline_ok,
        failures,
        warnings,
        dry_status,
        calibration_status,
        detail,
        project_manifest_path: project_path_str,
        merged_project_manifest: merged_project,
        temperature_coupling_status,
        spool_calibration_status,
        effective_dry_max_age_days,
        ambient_summary,
    }
}

pub fn validate_print_readiness_path(
    source: &Path,
    opts: &ValidateReadinessOptions<'_>,
) -> Result<PrintReadinessReport, String> {
    let manifest_path = resolve_print_readiness_path(source);
    let mut project_path: Option<PathBuf> = if let Some(p) = opts.project_manifest_path {
        Some(p.to_path_buf())
    } else if opts.use_project_manifest {
        find_project_readiness_manifest(Some(source))
    } else {
        None
    };

    if let Some(pp) = &project_path
        && let (Ok(a), Ok(b)) = (
            std::fs::canonicalize(pp),
            std::fs::canonicalize(&manifest_path),
        )
        && a == b
    {
        project_path = None;
    }

    let mut extra_failures = Vec::new();
    let mut extra_warnings = Vec::new();
    let mut project_manifest: Option<(PrintReadinessManifest, PathBuf)> = None;

    if let Some(pp) = project_path {
        if pp.is_file() {
            match load_print_readiness_manifest(&pp) {
                Ok(pm) => project_manifest = Some((pm, pp)),
                Err(e) => {
                    extra_failures.push(format!(
                        "全项目共享准备度清单读取失败 ({}): {e}",
                        pp.display()
                    ));
                }
            }
        } else if opts.project_manifest_path.is_some() {
            extra_failures.push(format!(
                "指定的全项目共享准备度清单不存在: {}",
                pp.display()
            ));
        }
    }

    let pkg_manifest = if !manifest_path.is_file() {
        if let Some((_, ref pp)) = project_manifest {
            extra_warnings.push(format!(
                "包级清单缺失 ({}), 已使用全项目共享真源 ({}) 校验",
                manifest_path.display(),
                pp.display()
            ));
            PrintReadinessManifest::default()
        } else {
            return Err(format!("准备度清单不存在: {}", manifest_path.display()));
        }
    } else {
        load_print_readiness_manifest(&manifest_path)?
    };

    let proj_ref = project_manifest.as_ref().map(|(m, p)| (m, p.as_path()));
    let mut rep = validate_print_readiness_manifest(
        &pkg_manifest,
        &manifest_path.display().to_string(),
        proj_ref,
        opts,
    );
    if !extra_failures.is_empty() {
        extra_failures.extend(rep.failures);
        rep.failures = extra_failures;
        rep.passed = false;
        rep.print_ready = false;
    }
    if !extra_warnings.is_empty() {
        extra_warnings.extend(rep.warnings);
        rep.warnings = extra_warnings;
    }
    Ok(rep)
}
