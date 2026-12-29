//! Deterministic Stage-2 slice-audit receipt generation, atomic persistence, and verification.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::archive::interop::MAX_3MF_BYTES_DEFAULT;
use crate::gcode::runner::{BambuFullAuditReport, require_slicer_backend};
use crate::io_util::{canonicalize_clean, read_bounded_bytes, write_file_atomic};
use crate::physics::round_n;
use crate::rules::profiles::BambuAuditPolicy;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SliceAuditReceiptReport {
    pub archive_path: PathBuf,
    pub receipt_path: PathBuf,
    pub passed: bool,
    pub failures: Vec<String>,
    pub archive_sha256: String,
    pub slicer_version: String,
    pub plates: Vec<i32>,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slicer_not_found: Option<String>,
}

pub fn build_slice_audit_receipt(
    report: &BambuFullAuditReport,
    archive_path: &Path,
    policy: &BambuAuditPolicy,
    profile_name: &str,
) -> Value {
    let abs = canonicalize_clean(archive_path);
    let raw = read_bounded_bytes(&abs, MAX_3MF_BYTES_DEFAULT).unwrap_or_default();
    let sha = if !report.archive_sha256.is_empty() {
        report.archive_sha256.clone()
    } else if !raw.is_empty() {
        let mut h = Sha256::new();
        h.update(&raw);
        h.finalize().iter().map(|b| format!("{b:02x}")).collect()
    } else {
        String::new()
    };

    let plates_payload: Vec<Value> = report
        .plates
        .iter()
        .map(|pl| {
            let mut m = serde_json::Map::new();
            m.insert("plate_id".into(), json!(pl.plate_id));
            m.insert("plate_title".into(), json!(pl.plate_title));
            m.insert("passed".into(), json!(pl.passed));
            m.insert("slice_returncode".into(), json!(pl.slice_returncode));
            m.insert("weight_g".into(), json!(pl.weight_g));
            m.insert("prediction_s".into(), json!(pl.prediction_s));
            m.insert("layer_count".into(), json!(pl.layer_count));
            m.insert(
                "gap_infill_pct".into(),
                json!(round_n(pl.gap_infill_pct, 6)),
            );
            m.insert(
                "thin_layer_bridge_count".into(),
                json!(pl.thin_layer_bridge_count),
            );
            m.insert(
                "thin_layer_bridge_e_mm".into(),
                json!(round_n(pl.thin_layer_bridge_e_mm, 6)),
            );
            m.insert("bridge_event_count".into(), json!(pl.bridge_events.len()));
            m.insert(
                "mid_air_segment_count".into(),
                json!(pl.mid_air_segment_count),
            );
            m.insert(
                "unhopped_outer_wall_crossings".into(),
                json!(pl.unhopped_outer_wall_crossings),
            );
            m.insert(
                "filament_change_count".into(),
                json!(pl.filament_change_count),
            );
            m.insert(
                "outer_wall_q_ratio".into(),
                json!(round_n(pl.outer_wall_q_ratio, 6)),
            );
            m.insert(
                "mean_inner_wall_weld_ratio".into(),
                json!(round_n(pl.mean_inner_wall_weld_ratio, 6)),
            );
            m.insert(
                "peak_volumetric_flow_mm3s".into(),
                json!(round_n(pl.peak_volumetric_flow_mm3s, 6)),
            );
            m.insert("min_layer_time_s".into(), json!(pl.min_layer_time_s));
            m.insert(
                "scarf_active_outer_loop_pct".into(),
                json!(round_n(pl.scarf_active_outer_loop_pct, 4)),
            );
            m.insert(
                "scarf_required_active_pct".into(),
                json!(round_n(pl.scarf_required_active_pct, 4)),
            );
            m.insert(
                "corner_tucked_outer_loops".into(),
                json!(pl.corner_tucked_outer_loops),
            );
            m.insert(
                "scarf_required_outer_loops".into(),
                json!(pl.scarf_required_outer_loops),
            );
            m.insert(
                "inner_wall_scarf_active_pct".into(),
                json!(round_n(pl.inner_wall_scarf_active_pct, 4)),
            );
            m.insert(
                "outer_scarf_median_step_mm".into(),
                json!(round_n(pl.outer_scarf_median_step_mm, 4)),
            );
            m.insert(
                "outer_scarf_straight_median_step_mm".into(),
                json!(round_n(pl.outer_scarf_straight_median_step_mm, 4)),
            );
            m.insert(
                "outer_scarf_straight_step_count".into(),
                json!(pl.outer_scarf_straight_step_count),
            );
            m.insert(
                "entire_loop_misuse_count".into(),
                json!(pl.entire_loop_misuse_count),
            );
            m.insert(
                "scarf_slope_large_loop_count".into(),
                json!(pl.scarf_slope_large_loop_count),
            );
            m.insert(
                "scarf_actual_length_p10_mm".into(),
                json!(round_n(pl.scarf_actual_length_p10_mm, 3)),
            );
            m.insert(
                "scarf_actual_length_median_mm".into(),
                json!(round_n(pl.scarf_actual_length_median_mm, 3)),
            );
            m.insert(
                "scarf_slope_angle_median_deg".into(),
                json!(round_n(pl.scarf_slope_angle_median_deg, 3)),
            );
            m.insert(
                "scarf_slope_angle_p90_deg".into(),
                json!(round_n(pl.scarf_slope_angle_p90_deg, 3)),
            );
            m.insert("long_travel_count".into(), json!(pl.long_travel_count));
            m.insert(
                "long_travel_retraction_coverage_pct".into(),
                json!(round_n(pl.long_travel_retraction_coverage_pct, 4)),
            );
            m.insert(
                "travel_speed_p50_mm_s".into(),
                json!(round_n(pl.travel_speed_p50_mm_s, 3)),
            );
            m.insert(
                "top_surface_q_p95_mm3s".into(),
                json!(round_n(pl.top_surface_q_p95_mm3s, 4)),
            );
            m.insert(
                "top_surface_shatter_reversals".into(),
                json!(pl.top_surface_shatter_reversals),
            );
            m.insert(
                "top_surface_shatter_reversal_pct".into(),
                json!(round_n(pl.top_surface_shatter_reversal_pct, 2)),
            );
            m.insert(
                "max_fan_changes_single_layer".into(),
                json!(pl.max_fan_changes_single_layer),
            );
            m.insert(
                "bottom_surface_q_p95_mm3s".into(),
                json!(round_n(pl.bottom_surface_q_p95_mm3s, 4)),
            );
            m.insert(
                "internal_solid_q_p95_mm3s".into(),
                json!(round_n(pl.internal_solid_q_p95_mm3s, 4)),
            );
            m.insert("concave_hole_count".into(), json!(pl.concave_hole_count));
            m.insert(
                "min_chord_pulling_sf".into(),
                json!(pl.min_chord_pulling_sf),
            );
            m.insert(
                "aux_fan_body_max_pct".into(),
                json!(round_n(pl.aux_fan_body_max_pct, 2)),
            );
            m.insert("airduct_mode_seen".into(), json!(pl.airduct_mode_seen));
            m.insert(
                "right_filter_fan_body_max_pct".into(),
                json!(round_n(pl.right_filter_fan_body_max_pct, 2)),
            );
            m.insert(
                "left_aux_fan_body_max_pct".into(),
                json!(round_n(pl.left_aux_fan_body_max_pct, 2)),
            );
            m.insert(
                "exhaust_fan_body_max_pct".into(),
                json!(round_n(pl.exhaust_fan_body_max_pct, 2)),
            );
            m.insert(
                "fake_end_macro_detected".into(),
                json!(pl.fake_end_macro_detected),
            );
            m.insert(
                "normal_layer_fan_p50_pct".into(),
                json!(round_n(pl.normal_layer_fan_p50_pct, 2)),
            );
            m.insert(
                "normal_layer_fan_p90_pct".into(),
                json!(round_n(pl.normal_layer_fan_p90_pct, 2)),
            );
            m.insert(
                "inner_wall_q_p95_mm3_s".into(),
                json!(round_n(pl.inner_wall_q_p95_mm3_s, 4)),
            );
            m.insert(
                "inner_wall_dt_core_c".into(),
                json!(pl.inner_wall_dt_core_c),
            );
            m.insert(
                "ila_as_printed_ratio".into(),
                json!(pl.ila_as_printed_ratio),
            );
            m.insert(
                "hull_line_max_jump_ratio".into(),
                json!(round_n(pl.hull_line_max_jump_ratio, 3)),
            );
            m.insert(
                "total_extrusion_len_m".into(),
                json!(round_n(pl.total_extrusion_len_m, 4)),
            );
            m.insert(
                "actual_wh_gt35_len_m".into(),
                json!(round_n(pl.actual_wh_gt35_len_m, 4)),
            );
            m.insert(
                "actual_wh_gt40_len_m".into(),
                json!(round_n(pl.actual_wh_gt40_len_m, 4)),
            );
            m.insert(
                "actual_lw_over_126dn_len_m".into(),
                json!(round_n(pl.actual_lw_over_126dn_len_m, 4)),
            );
            m.insert("actual_max_wh".into(), json!(round_n(pl.actual_max_wh, 3)));
            m.insert(
                "actual_max_lw_mm".into(),
                json!(round_n(pl.actual_max_lw_mm, 3)),
            );
            m.insert(
                "inner_wall_scarf_len_m".into(),
                json!(round_n(pl.inner_wall_scarf_len_m, 4)),
            );
            m.insert("wipe_block_count".into(), json!(pl.wipe_block_count));
            m.insert(
                "wipe_per_layer_p95".into(),
                json!(round_n(pl.wipe_per_layer_p95, 2)),
            );
            m.insert(
                "q_gt_82pct_mvs_len_m".into(),
                json!(round_n(pl.q_gt_82pct_mvs_len_m, 4)),
            );
            m.insert("q_gt_95_len_m".into(), json!(round_n(pl.q_gt_95_len_m, 4)));
            m.insert(
                "max_inner_wall_speed_mm_s".into(),
                json!(round_n(pl.max_inner_wall_speed_mm_s, 2)),
            );
            m.insert(
                "slope_prefix_solid_scrapes".into(),
                json!(pl.slope_prefix_solid_scrapes),
            );
            m.insert(
                "slope_prefix_solid_scrape_length_mm".into(),
                json!(round_n(pl.slope_prefix_solid_scrape_length_mm, 2)),
            );
            m.insert(
                "inner_wall_shear_p95_s_inv".into(),
                json!(round_n(pl.inner_wall_shear_p95_s_inv, 1)),
            );
            m.insert(
                "max_inner_wall_shear_s_inv".into(),
                json!(round_n(pl.max_inner_wall_shear_s_inv, 1)),
            );
            m.insert(
                "max_iw_speed_jump_mm_s".into(),
                json!(round_n(pl.max_iw_speed_jump_mm_s, 2)),
            );
            m.insert("slicer_warnings".into(), json!(pl.slicer_warnings));
            m.insert("failures".into(), json!(pl.failures));
            Value::Object(m)
        })
        .collect();

    let archive_name = abs
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();

    json!({
        "schema_version": 1,
        "archive_name": archive_name,
        "archive_sha256": sha,
        "archive_size_bytes": raw.len(),
        "profile": profile_name,
        "slicer_version": report.slicer_version,
        "policy_gates": {
            "max_gap_infill_pct": policy.max_gap_infill_pct,
            "max_gcode_filament_changes": policy.max_gcode_filament_changes,
            "max_unhopped_outer_wall_crossings": policy.max_unhopped_outer_wall_crossings,
            "forbid_thin_layer_bridges": policy.forbid_thin_layer_bridges,
            "forbid_thick_bridges": policy.forbid_thick_bridges,
            "enforce_bridge_flow_window": policy.enforce_bridge_flow_window,
            "max_bridge_speed_mm_s": policy.max_bridge_speed_mm_s,
            "enforce_bridge_sealing_protection": policy.enforce_bridge_sealing_protection,
            "enforce_post_bridge_narrow_lock_width": policy.enforce_post_bridge_narrow_lock_width,
            "forbid_mid_air_extrusion": policy.forbid_mid_air_extrusion,
            "enforce_machine_baseline": policy.enforce_machine_baseline,
            "enforce_stock_filaments": policy.enforce_stock_filaments,
            "enforce_gui_slot_resolution": policy.enforce_gui_slot_resolution,
            "max_scarf_slope_angle_deg": policy.max_scarf_slope_angle_deg,
            "min_scarf_actual_length_ratio": policy.min_scarf_actual_length_ratio,
            "scarf_slope_min_perimeter_mm": policy.scarf_slope_min_perimeter_mm,
            "enforce_panoramic_gates": policy.enforce_panoramic_gates,
            "enforce_vlh_curve_smoothing": policy.enforce_vlh_curve_smoothing,
            "enforce_seamless_bottom_fusion": policy.enforce_seamless_bottom_fusion,
            "enforce_cf_scarf_precision": policy.enforce_cf_scarf_precision,
            "enforce_heatset_insert_audit": policy.enforce_heatset_insert_audit,
            "enforce_interlayer_adhesion_window": policy.enforce_interlayer_adhesion_window,
            "enforce_delamination_safety": policy.enforce_delamination_safety,
            "enforce_overhang_cooling_coupling": policy.enforce_overhang_cooling_coupling,
            "enforce_top_surface_pattern_tree": policy.enforce_top_surface_pattern_tree,
        },
        "passed": report.passed,
        "failures": report.failures,
        "plates": plates_payload,
    })
}

pub fn write_slice_audit_receipt(
    report: &BambuFullAuditReport,
    archive_path: &Path,
    receipt_path: &Path,
    policy: &BambuAuditPolicy,
    profile_name: &str,
) -> Result<PathBuf, String> {
    let payload = build_slice_audit_receipt(report, archive_path, policy, profile_name);
    let mut text = serde_json::to_string_pretty(&payload)
        .map_err(|e| format!("failed to serialize receipt: {e}"))?;
    text.push('\n');
    write_file_atomic(receipt_path, text.as_bytes())?;
    Ok(receipt_path.to_path_buf())
}

pub fn verify_slice_audit_receipt(
    archive_path: &Path,
    receipt_path: &Path,
    expected_profile: Option<&str>,
    bambu_cli: Option<&Path>,
    check_slicer_version: bool,
) -> SliceAuditReceiptReport {
    let arch = canonicalize_clean(archive_path);
    let rpath = canonicalize_clean(receipt_path);
    let mut failures = Vec::new();
    let mut slicer_not_found: Option<String> = None;

    if check_slicer_version && let Err(missing_msg) = require_slicer_backend(bambu_cli) {
        slicer_not_found = Some(missing_msg.clone());
        return SliceAuditReceiptReport {
            archive_path: arch,
            receipt_path: rpath,
            passed: false,
            detail: missing_msg.clone(),
            failures: vec![missing_msg],
            archive_sha256: String::new(),
            slicer_version: String::new(),
            plates: Vec::new(),
            slicer_not_found,
        };
    }

    if !rpath.is_file() {
        failures.push(format!(
            "缺少首次切片回执 {} (请运行 Stage-2 切片审计)",
            rpath
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        ));
    }
    if !arch.is_file() {
        failures.push(format!(
            "缺少待检 3MF {}",
            arch.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        ));
    }
    if !failures.is_empty() {
        return SliceAuditReceiptReport {
            archive_path: arch,
            receipt_path: rpath,
            passed: false,
            detail: format!("切片回执校验失败: {} 项", failures.len()),
            failures,
            archive_sha256: String::new(),
            slicer_version: String::new(),
            plates: Vec::new(),
            slicer_not_found: None,
        };
    }

    let raw = match read_bounded_bytes(&arch, MAX_3MF_BYTES_DEFAULT) {
        Ok(b) => b,
        Err(e) => {
            failures.push(format!("无法读取 3MF: {e}"));
            Vec::new()
        }
    };
    let mut sha_h = Sha256::new();
    sha_h.update(&raw);
    let sha: String = sha_h
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();

    let rec: Value = match read_bounded_bytes(&rpath, 8 * 1024 * 1024)
        .and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|e| e.to_string()))
    {
        Ok(v) if v.is_object() => v,
        Ok(_) => {
            failures.push("切片回执必须为 JSON 对象".into());
            json!({})
        }
        Err(e) => {
            failures.push(format!("切片回执 JSON 解析失败: {e}"));
            json!({})
        }
    };

    if rec.get("schema_version").and_then(|v| v.as_i64()) != Some(1) {
        failures.push(format!(
            "切片回执 schema_version={:?} != 1",
            rec.get("schema_version")
        ));
    }
    let rec_sha = rec
        .get("archive_sha256")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    if rec_sha != sha {
        let sha_p = &sha[..sha.len().min(16)];
        let rec_p = &rec_sha[..rec_sha.len().min(16)];
        failures.push(format!(
            "3MF 内容已变更: 当前 SHA-256={sha_p}... != 回执 {rec_p}... (请重新跑 --audit-gcode)"
        ));
    }
    let rec_sz = rec
        .get("archive_size_bytes")
        .and_then(|v| v.as_i64())
        .unwrap_or(-1);
    if rec_sz != raw.len() as i64 {
        failures.push(format!(
            "3MF 文件大小变更: 当前 {} B != 回执 {rec_sz} B",
            raw.len()
        ));
    }
    let rec_passed = rec.get("passed").and_then(|v| v.as_bool()).unwrap_or(false);
    let rec_fails = rec
        .get("failures")
        .and_then(|v| v.as_array())
        .map(|a| !a.is_empty())
        .unwrap_or(false);
    if !rec_passed || rec_fails {
        failures.push(format!("切片回执记录为失败: {:?}", rec.get("failures")));
    }
    let arch_file_name = arch
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    if let Some(rec_arch_name) = rec.get("archive_name").and_then(|v| v.as_str())
        && !rec_arch_name.is_empty()
        && !arch_file_name.is_empty()
        && rec_arch_name != arch_file_name
    {
        failures.push(format!(
            "切片回执 archive_name={rec_arch_name:?} != 当前文件 {arch_file_name:?}"
        ));
    }
    if let Some(pg) = rec.get("policy_gates") {
        if let Some(pg_obj) = pg.as_object() {
            for (gk, gv) in pg_obj {
                if (gk.starts_with("enforce_") || gk.starts_with("forbid_")) && !gv.is_boolean() {
                    failures.push(format!("切片回执 policy_gates.{gk} 必须为布尔值"));
                }
            }
        } else {
            failures.push("切片回执 policy_gates 必须为 JSON 对象".into());
        }
    }
    if let Some(exp_prof) = expected_profile {
        let got_prof = rec.get("profile").and_then(|v| v.as_str()).unwrap_or("");
        if !got_prof.eq_ignore_ascii_case(exp_prof) {
            failures.push(format!(
                "切片回执策略档位 {got_prof:?} != 期望 {exp_prof:?}"
            ));
        }
    }

    let mut plate_ids = Vec::new();
    if let Some(arr) = rec.get("plates").and_then(|v| v.as_array()) {
        for (i, p) in arr.iter().enumerate() {
            let Some(pobj) = p.as_object() else {
                failures.push("切片回执 plate 项非对象".into());
                continue;
            };
            let pid = pobj
                .get("plate_id")
                .and_then(|v| v.as_i64())
                .unwrap_or((i + 1) as i64) as i32;
            plate_ids.push(pid);
            if !pobj
                .get("passed")
                .and_then(|v| v.as_bool())
                .unwrap_or(false)
            {
                failures.push(format!(
                    "盘 {pid} 在回执中为未通过: {:?}",
                    pobj.get("failures")
                ));
            }
            if let Some(sw) = pobj.get("slicer_warnings").and_then(|v| v.as_array())
                && !sw.is_empty()
            {
                let preview: Vec<&Value> = sw.iter().take(2).collect();
                failures.push(format!("盘 {pid} 回执残留切片告警: {preview:?}"));
            }
        }
    }
    if plate_ids.is_empty() {
        failures.push("切片回执缺少盘面记录".into());
    }

    let slicer_ver = rec
        .get("slicer_version")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    if check_slicer_version {
        match require_slicer_backend(bambu_cli) {
            Err(missing_msg) => {
                slicer_not_found = Some(missing_msg.clone());
                failures.push(missing_msg);
            }
            Ok(backend) => {
                let cur_ver = backend.query_version();
                if cur_ver.is_empty() {
                    failures.push(format!(
                        "无法读取 Bambu Studio 切片器 ({}) 版本号, 拒绝放行 --check-slicer-version",
                        backend.display_label()
                    ));
                } else if !slicer_ver.is_empty() && cur_ver != slicer_ver {
                    failures.push(format!(
                        "Bambu Studio 版本漂移: 当前 {cur_ver} != 回执 {slicer_ver} (请用当前版本重切并刷新回执)"
                    ));
                }
            }
        }
    }

    let passed = failures.is_empty();
    let arch_name = arch
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let sha_p = &sha[..sha.len().min(16)];
    let sv_s = if slicer_ver.is_empty() {
        "N/A"
    } else {
        slicer_ver.as_str()
    };
    let detail = format!(
        "{arch_name}: SHA-256={sha_p}... | 切片器={sv_s} | 盘={plate_ids:?} | {}",
        if passed { "PASS" } else { "FAIL" }
    );

    SliceAuditReceiptReport {
        archive_path: arch,
        receipt_path: rpath,
        passed,
        failures,
        archive_sha256: sha,
        slicer_version: slicer_ver,
        plates: plate_ids,
        detail,
        slicer_not_found,
    }
}
