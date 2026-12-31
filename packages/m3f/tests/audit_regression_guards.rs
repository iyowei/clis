//! Regression guards for SRF-01 circular-rim gating, OHC-GC-01 motion-flushed
//! fan counting, VLH-SMOOTH-01/03 diagnostic messages, mbp16-proled-case registry,
//! and universal-track provenance sealing (including custom-filament proxy ZIPs).

use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use flate2::Compression;
use flate2::write::DeflateEncoder;
use m3f::archive::zip::{ZipArchive, ZipReadLimits};
use m3f::gcode::analyze::{AnalyzeGcodeInput, analyze_gcode_text};
use m3f::rules::bambu_audit::audit_bambu_3mf_static_bytes;
use m3f::rules::profiles::{
    AuditProfile, BambuAuditPolicy, make_package_audit_policy, package_audit_policy_names,
    package_audit_profile,
};
use m3f::rules::universal_preflight::{
    LedgerUpdateRequest, PreflightOptions, audit_3mf_preflight, update_print_context_ledger,
};

fn solidware_root() -> PathBuf {
    if let Ok(env_p) = std::env::var("M3F_SOLIDWARE_ROOT") {
        let pb = PathBuf::from(env_p);
        return if pb.is_dir() { pb } else { PathBuf::new() };
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .map(|p| p.join("solidware"))
        .filter(|p| p.is_dir())
        .unwrap_or_default()
}

fn mutate_zip_bytes(
    raw: &[u8],
    mut mutate: impl FnMut(&str, Vec<u8>) -> Option<Vec<u8>>,
) -> Vec<u8> {
    let limits = ZipReadLimits::default();
    let zin = ZipArchive::from_bytes(raw.to_vec(), &limits).expect("open zip");
    let names: Vec<String> = zin.entry_names().into_iter().map(str::to_string).collect();
    let mut entries = Vec::with_capacity(names.len());
    for name in names {
        let data = zin
            .read_entry(&name, limits.max_uncompressed_bytes)
            .expect("read entry");
        if let Some(new_data) = mutate(&name, data) {
            entries.push((name, new_data));
        }
    }
    build_zip_bytes(&entries)
}

fn build_zip_bytes(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32fast::hash(data);
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::fast());
        enc.write_all(data).unwrap();
        let comp = enc.finish().unwrap();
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
    }
    let cd_offset = out.len() as u32;
    let cd_size = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[test]
fn mbp16_proled_case_registered_and_unknown_pkg_rejected() {
    assert!(package_audit_policy_names().contains(&"mbp16-proled-case"));
    assert_eq!(
        package_audit_profile("mbp16-proled-case").unwrap(),
        AuditProfile::PrecisionCf
    );
    let pol = make_package_audit_policy("mbp16-proled-case", None).unwrap();
    assert!(pol.enforce_stock_filaments);
    assert!(!pol.forbid_brim);
    assert!(package_audit_profile("nonexistent-pkg-xyz").is_err());
    assert!(make_package_audit_policy("nonexistent-pkg-xyz", None).is_err());
}

#[test]
fn ohc_gc_01_handles_m107_feedrate_only_and_g2_arc_motion() {
    let pol = BambuAuditPolicy {
        enforce_overhang_cooling_coupling: true,
        ..BambuAuditPolicy::default()
    };
    let inp = AnalyzeGcodeInput::with_policy(1, &pol);

    // Zero-motion M107 P1 / M106 S... with feedrate-only G1 F1800 between them must collapse.
    let mut g_zero = String::from(
        "M83\n; CHANGE_LAYER\n; Z_HEIGHT: 0.20\n; LAYER_HEIGHT: 0.20\n; FEATURE: Outer wall\nG1 X0 Y0 F1800\nG1 X10 Y0 E0.5 F1800\n",
    );
    g_zero.push_str("; CHANGE_LAYER\n; Z_HEIGHT: 5.00\n; LAYER_HEIGHT: 0.20\nM106 S229.5\n");
    for i in 0..100 {
        let x = (i as f64) * 0.4;
        g_zero.push_str(&format!(
            "G1 X{x:.2} Y0 E0.05 F1800\nM107 P1\nG1 F1200\nM106 S229.5\n"
        ));
    }
    let rep_zero = analyze_gcode_text(&g_zero, &inp);
    assert_eq!(rep_zero.max_fan_changes_single_layer, 0);
    assert!(!rep_zero.failures.iter().any(|f| f.contains("OHC-GC-01")));

    // Real G2 arc-separated fan thrashing must still trigger OHC-GC-01 (> 80/layer).
    let mut g_arc = String::from(
        "M83\n; CHANGE_LAYER\n; Z_HEIGHT: 0.20\n; LAYER_HEIGHT: 0.20\n; FEATURE: Outer wall\nG1 X0 Y0 F1800\nG1 X10 Y0 E0.5 F1800\n",
    );
    g_arc.push_str("; CHANGE_LAYER\n; Z_HEIGHT: 5.00\n; LAYER_HEIGHT: 0.20\n");
    for i in 0..90 {
        let pwm = if i % 2 == 0 { "229.5" } else { "25.5" };
        let x = ((i % 2) as f64) * 2.0;
        g_arc.push_str(&format!(
            "M106 P1 S{pwm}\nG2 X{x:.2} Y2.0 I1.0 J0.0 E0.05 F1800\n"
        ));
    }
    let rep_arc = analyze_gcode_text(&g_arc, &inp);
    assert!(rep_arc.max_fan_changes_single_layer > 80);
    assert!(rep_arc.failures.iter().any(|f| f.contains("OHC-GC-01")));
}

#[test]
fn vlh_smooth_03_prints_only_violated_condition() {
    let pol = BambuAuditPolicy {
        enforce_vlh_curve_smoothing: true,
        ..BambuAuditPolicy::default()
    };
    let inp = AnalyzeGcodeInput::with_policy(1, &pol);

    // Default limits are 1.28x and 0.030mm:
    // Ratio-only: 0.08->0.11 gives ratio=1.375x (>1.28x) and delta=0.030mm (<=0.030mm), above Z=0.65mm!
    let g_ratio = "M83\n; CHANGE_LAYER\n; Z_HEIGHT: 0.20\n; LAYER_HEIGHT: 0.20\nG1 X0 Y0 F1800\nG1 X10 Y0 E0.5\n\
        ; CHANGE_LAYER\n; Z_HEIGHT: 1.00\n; LAYER_HEIGHT: 0.08\nG1 X10 Y10 E0.2\n\
        ; CHANGE_LAYER\n; Z_HEIGHT: 1.11\n; LAYER_HEIGHT: 0.11\nG1 X0 Y10 E0.2\n";
    let rep_r = analyze_gcode_text(g_ratio, &inp);
    let r_msg = rep_r
        .failures
        .iter()
        .find(|f| f.contains("VLH-SMOOTH-03"))
        .expect("ratio-only VLH-SMOOTH-03 should trigger");
    assert!(r_msg.contains("最大比"), "got {r_msg}");
    assert!(
        !r_msg.contains("ΔH="),
        "must not mention ΔH= when only ratio violated: {r_msg}"
    );

    // Delta-only: 0.16->0.20 gives ratio=1.25x (<=1.28x) and delta=0.040mm (>0.030mm), above Z=0.65mm!
    let g_delta = "M83\n; CHANGE_LAYER\n; Z_HEIGHT: 0.20\n; LAYER_HEIGHT: 0.20\nG1 X0 Y0 F1800\nG1 X10 Y0 E0.5\n\
        ; CHANGE_LAYER\n; Z_HEIGHT: 1.16\n; LAYER_HEIGHT: 0.16\nG1 X10 Y10 E0.2\n\
        ; CHANGE_LAYER\n; Z_HEIGHT: 1.36\n; LAYER_HEIGHT: 0.20\nG1 X0 Y10 E0.2\n";
    let rep_d = analyze_gcode_text(g_delta, &inp);
    let d_msg = rep_d
        .failures
        .iter()
        .find(|f| f.contains("VLH-SMOOTH-03"))
        .expect("delta-only VLH-SMOOTH-03 should trigger");
    assert!(d_msg.contains("ΔH="), "got {d_msg}");
    assert!(
        !d_msg.contains("最大比"),
        "must not mention 最大比 when only delta violated: {d_msg}"
    );
}

#[test]
fn srf_01_blocks_non_circular_multiwall_not_apply_and_allows_cr2032_cap() {
    let sw = solidware_root();
    if !sw.is_dir() {
        eprintln!("skipping: solidware repo not present");
        return;
    }

    // 1. Clean cr2032-battery-case.bambu.3mf (capsule_cap/capsule_cap_p1 are true circular annular rims) passes SRF-01.
    //    Upgrade the in-memory fixture for PF-20261229-114521CF new gates (PA-02/AST-09/SCARF-STICKY-02) after
    //    proving the un-migrated archive on disk triggers them.
    let cr_path = sw.join("packages/cr2032-battery-case/models/cr2032-battery-case.bambu.3mf");
    let cr_raw_disk = std::fs::read(&cr_path).expect("read cr2032 3mf");
    let cr_pol = make_package_audit_policy("cr2032-battery-case", Some(false)).unwrap();
    let cr_raw_disk_rep =
        audit_bambu_3mf_static_bytes(&cr_path, &cr_raw_disk, &cr_pol, None, "slide", None).unwrap();
    assert!(
        !cr_raw_disk_rep
            .failures
            .iter()
            .any(|f| f.contains("SRF-01")),
        "cr2032 clean must have 0 SRF-01 failures, got {:?}",
        cr_raw_disk_rep.failures
    );
    let cr_raw = mutate_zip_bytes(&cr_raw_disk, |name, data| {
        if name == "Metadata/project_settings.config" {
            let mut v: serde_json::Value = serde_json::from_slice(&data).unwrap();
            let pa_len = v["pressure_advance"].as_array().map_or(1, |a| a.len());
            let mut fsg = Vec::new();
            for i in 0..pa_len {
                let k: f64 = v["pressure_advance"][i]
                    .as_str()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0.027);
                fsg.push(serde_json::json!(format!(
                    "; filament start gcode\nM900 K{k:.4} L1000 M10\n"
                )));
            }
            v["filament_start_gcode"] = serde_json::Value::Array(fsg);
            let n_var = v["filament_retraction_speed"]
                .as_array()
                .map_or(3, |a| a.len());
            v["filament_deretraction_speed"] =
                serde_json::Value::Array(vec![serde_json::json!("35"); n_var]);
            v["filament_retract_before_wipe"] =
                serde_json::Value::Array(vec![serde_json::json!("80%"); n_var]);
            v["filament_retraction_length"] =
                serde_json::Value::Array(vec![serde_json::json!("1.2"); n_var]);
            v["seam_slope_start_height"] = serde_json::json!("15%");
            v["filament_scarf_height"] =
                serde_json::Value::Array(vec![serde_json::json!("15%"); pa_len]);
            v["filament_scarf_gap"] =
                serde_json::Value::Array(vec![serde_json::json!("10%"); pa_len]);
            v["seam_slope_gap"] = serde_json::json!("10%");
            Some(serde_json::to_vec_pretty(&v).unwrap())
        } else if name.starts_with("Metadata/filament_settings_") && name.ends_with(".config") {
            let mut v: serde_json::Value = serde_json::from_slice(&data).unwrap();
            let k: f64 = v["pressure_advance"][0]
                .as_str()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0.027);
            v["filament_start_gcode"] =
                serde_json::json!([format!("; filament start gcode\nM900 K{k:.4} L1000 M10\n")]);
            if let Some(arr) = v
                .get("filament_retraction_speed")
                .and_then(|a| a.as_array())
            {
                v["filament_deretraction_speed"] =
                    serde_json::Value::Array(vec![serde_json::json!("35"); arr.len()]);
            }
            if let Some(arr) = v
                .get("filament_retract_before_wipe")
                .and_then(|a| a.as_array())
            {
                v["filament_retract_before_wipe"] =
                    serde_json::Value::Array(vec![serde_json::json!("80%"); arr.len()]);
            }
            if let Some(arr) = v
                .get("filament_retraction_length")
                .and_then(|a| a.as_array())
            {
                v["filament_retraction_length"] =
                    serde_json::Value::Array(vec![serde_json::json!("1.2"); arr.len()]);
            }
            if v.get("filament_scarf_height").is_some() {
                v["filament_scarf_height"] = serde_json::json!(["15%"]);
            }
            if v.get("filament_scarf_gap").is_some() {
                v["filament_scarf_gap"] = serde_json::json!(["10%"]);
            }
            Some(serde_json::to_vec_pretty(&v).unwrap())
        } else if name == "Metadata/process_settings_1.config" {
            let mut v: serde_json::Value = serde_json::from_slice(&data).unwrap();
            v["seam_slope_start_height"] = serde_json::json!("15%");
            v["seam_slope_gap"] = serde_json::json!("10%");
            Some(serde_json::to_vec_pretty(&v).unwrap())
        } else if name == "Metadata/layer_config_ranges.xml" {
            let txt = String::from_utf8(data).unwrap();
            let patched = txt
                .replace(
                    "opt_key=\"seam_slope_start_height\" opt_value=\"8%\"",
                    "opt_key=\"seam_slope_start_height\" opt_value=\"15%\"",
                )
                .replace(
                    "opt_key=\"seam_slope_start_height\" opt_value=\"15%\"",
                    "opt_key=\"seam_slope_start_height\" opt_value=\"20%\"",
                )
                .replace(
                    "opt_key=\"seam_slope_start_height\" opt_value=\"17%\"",
                    "opt_key=\"seam_slope_start_height\" opt_value=\"20%\"",
                )
                .replace(
                    "seam_slope_start_height\" value=\"8%\"",
                    "seam_slope_start_height\" value=\"20%\"",
                )
                .replace(
                    "seam_slope_start_height\" value=\"15%\"",
                    "seam_slope_start_height\" value=\"20%\"",
                )
                .replace(
                    "seam_slope_start_height\" value=\"17%\"",
                    "seam_slope_start_height\" value=\"20%\"",
                );
            Some(patched.into_bytes())
        } else {
            Some(data)
        }
    });
    let cr_clean =
        audit_bambu_3mf_static_bytes(&cr_path, &cr_raw, &cr_pol, None, "slide", None).unwrap();
    assert!(
        !cr_clean.failures.iter().any(|f| f.contains("SRF-01")),
        "cr2032 clean must have 0 SRF-01 failures, got {:?}",
        cr_clean.failures
    );

    // 2. Rectangular flat_base_pocket (wall_loops=10) with top_one_wall_type="not apply" MUST fail SRF-01.
    let cr_rect = mutate_zip_bytes(&cr_raw, |name, data| {
        if name == "Metadata/model_settings.config" {
            let txt = String::from_utf8(data).unwrap();
            let marker = "<metadata key=\"name\" value=\"flat_base_pocket\" />";
            assert!(txt.contains(marker), "marker missing");
            let patched = txt.replacen(
                marker,
                &format!(
                    "{marker}\n    <metadata key=\"top_one_wall_type\" value=\"not apply\" />"
                ),
                1,
            );
            Some(patched.into_bytes())
        } else {
            Some(data)
        }
    });
    let cr_rect_rep =
        audit_bambu_3mf_static_bytes(&cr_path, &cr_rect, &cr_pol, None, "slide", None).unwrap();
    assert!(
        cr_rect_rep
            .failures
            .iter()
            .any(|f| f.contains("SRF-01") && f.contains("flat_base_pocket")),
        "rectangular wl=10 not-apply must fail SRF-01, got {:?}",
        cr_rect_rep.failures
    );

    // 3. Rectangular slot_fit_test (wall_loops=6) with top_one_wall_type="not apply" MUST fail SRF-01.
    let bph_path = sw.join("packages/build-plate-holder/models/build-plate-holder.bambu.3mf");
    let bph_raw = std::fs::read(&bph_path).expect("read bph 3mf");
    let bph_pol = make_package_audit_policy("build-plate-holder", Some(false)).unwrap();
    let bph_rect = mutate_zip_bytes(&bph_raw, |name, data| {
        if name == "Metadata/model_settings.config" {
            let txt = String::from_utf8(data).unwrap();
            let marker = "<metadata key=\"name\" value=\"slot_fit_test\" />";
            assert!(txt.contains(marker), "bph marker missing");
            let patched = txt.replacen(
                marker,
                &format!(
                    "{marker}\n    <metadata key=\"wall_loops\" value=\"6\" />\n    <metadata key=\"top_one_wall_type\" value=\"not apply\" />"
                ),
                1,
            );
            Some(patched.into_bytes())
        } else {
            Some(data)
        }
    });
    let bph_rep =
        audit_bambu_3mf_static_bytes(&bph_path, &bph_rect, &bph_pol, None, "slide", None).unwrap();
    assert!(
        bph_rep
            .failures
            .iter()
            .any(|f| f.contains("SRF-01") && f.contains("slot_fit_test")),
        "rectangular wl=6 not-apply must fail SRF-01, got {:?}",
        bph_rep.failures
    );

    // 4. 'all top' on capsule_cap MUST still fail SRF-01.
    let cr_alltop = mutate_zip_bytes(&cr_raw, |name, data| {
        if name == "Metadata/model_settings.config" {
            let txt = String::from_utf8(data).unwrap();
            let patched = txt.replacen(
                "<metadata key=\"top_one_wall_type\" value=\"not apply\" />",
                "<metadata key=\"top_one_wall_type\" value=\"all top\" />",
                1,
            );
            Some(patched.into_bytes())
        } else {
            Some(data)
        }
    });
    let cr_alltop_rep =
        audit_bambu_3mf_static_bytes(&cr_path, &cr_alltop, &cr_pol, None, "slide", None).unwrap();
    assert!(
        cr_alltop_rep.failures.iter().any(|f| f.contains("SRF-01")),
        "all top must fail SRF-01, got {:?}",
        cr_alltop_rep.failures
    );

    // 5. Global top_one_wall_type='not apply' MUST still fail SRF-01.
    let cr_glob = mutate_zip_bytes(&cr_raw, |name, data| {
        if name == "Metadata/project_settings.config" {
            let mut v: serde_json::Value = serde_json::from_slice(&data).unwrap();
            v["top_one_wall_type"] = serde_json::json!("not apply");
            Some(serde_json::to_vec_pretty(&v).unwrap())
        } else {
            Some(data)
        }
    });
    let cr_glob_rep =
        audit_bambu_3mf_static_bytes(&cr_path, &cr_glob, &cr_pol, None, "slide", None).unwrap();
    assert!(
        cr_glob_rep.failures.iter().any(|f| f.contains("SRF-01")),
        "global not-apply must fail SRF-01, got {:?}",
        cr_glob_rep.failures
    );
}

#[test]
fn universal_track_preserves_provenance_seal_and_catches_tampering_including_proxy() {
    let sw = solidware_root();
    if !sw.is_dir() {
        eprintln!("skipping: solidware repo not present");
        return;
    }
    let src_path =
        sw.join("packages/gridfinity-screw-box/models/screw-kits/bins-m2-torx.bambu.3mf");
    let raw_disk = std::fs::read(&src_path).expect("read bins-m2-torx");
    let raw = mutate_zip_bytes(&raw_disk, |name, data| {
        if name == "Metadata/project_settings.config" {
            let mut v: serde_json::Value = serde_json::from_slice(&data).unwrap();
            let pa_len = v["pressure_advance"].as_array().map_or(1, |a| a.len());
            let fsg: Vec<serde_json::Value> = (0..pa_len)
                .map(|i| {
                    let k: f64 = v["pressure_advance"][i]
                        .as_str()
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(0.027);
                    serde_json::json!(format!("; filament start gcode\nM900 K{k:.4} L1000 M10\n"))
                })
                .collect();
            v["filament_start_gcode"] = serde_json::Value::Array(fsg);
            let n_var = v["filament_retraction_speed"]
                .as_array()
                .map_or(3, |a| a.len());
            v["filament_deretraction_speed"] =
                serde_json::Value::Array(vec![serde_json::json!("35"); n_var]);
            Some(serde_json::to_vec_pretty(&v).unwrap())
        } else if name.starts_with("Metadata/filament_settings_") && name.ends_with(".config") {
            let mut v: serde_json::Value = serde_json::from_slice(&data).unwrap();
            let k: f64 = v["pressure_advance"][0]
                .as_str()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0.027);
            v["filament_start_gcode"] =
                serde_json::json!([format!("; filament start gcode\nM900 K{k:.4} L1000 M10\n")]);
            if let Some(arr) = v
                .get("filament_retraction_speed")
                .and_then(|a| a.as_array())
            {
                v["filament_deretraction_speed"] =
                    serde_json::Value::Array(vec![serde_json::json!("35"); arr.len()]);
            }
            Some(serde_json::to_vec_pretty(&v).unwrap())
        } else {
            Some(data)
        }
    });

    let tmp = std::env::temp_dir().join(format!("m3f_univ_seal_test_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let src_upgraded = tmp.join("bins-m2-torx-upgraded.bambu.3mf");
    std::fs::write(&src_upgraded, &raw).unwrap();
    let ctx_path = tmp.join("ctx.json");
    let today = NaiveDate::from_ymd_opt(2026, 12, 27).unwrap();

    // Seed calibration + drying state for bambu_petg_cf in an isolated temp ledger.
    let today_s = today.format("%Y-%m-%d").to_string();
    update_print_context_ledger(
        &ctx_path,
        &LedgerUpdateRequest {
            dry_key: Some("bambu_petg_cf".into()),
            dry_date: Some(today_s.clone()),
            dry_temp_c: 65.0,
            dry_hours: 18.0,
            sealed_container: true,
            cal_key: Some("bambu_petg_cf".into()),
            cal_material_type: Some("PETG-CF".into()),
            cal_flow_ratio: Some(0.95),
            cal_pa_k: Some(0.027),
            cal_temp_c: Some(255.0),
            cal_mvs_mm3s: Some(11.5),
            cal_verified_physical: true,
            today: Some(today),
            ..LedgerUpdateRequest::default()
        },
    )
    .unwrap();

    let run_univ = |file: &Path| {
        let opts = PreflightOptions {
            track: "universal_preflight",
            context_path: Some(&ctx_path),
            print_intent: Some("prototype_fit_test"),
            offline_ambient: true,
            today: Some(today),
            ..PreflightOptions::default()
        };
        audit_3mf_preflight(file, &opts).unwrap()
    };

    // Migrated archive on disk passes cleanly with zero false HSI-02 provenance breakage.
    let rep_raw = run_univ(&src_path);
    assert_eq!(rep_raw.verdict, "PASS_VERIFIED", "{:?}", rep_raw.failures);
    assert!(
        !rep_raw.failures.iter().any(|f| f.contains("HSI-02")),
        "unmodified stock archive must not false-trigger HSI-02, got {:?}",
        rep_raw.failures
    );
    // Stripped copy simulating a pre-fix archive must still trigger PA-02/AST-09 (no false green).
    let src_stripped = tmp.join("bins-m2-torx-stripped.bambu.3mf");
    std::fs::write(
        &src_stripped,
        mutate_zip_bytes(&raw_disk, |name, data| {
            if name == "Metadata/project_settings.config" {
                let mut v: serde_json::Value = serde_json::from_slice(&data).unwrap();
                let pa_len = v["pressure_advance"].as_array().map_or(1, |a| a.len());
                v["filament_start_gcode"] =
                    serde_json::Value::Array(vec![
                        serde_json::json!("; filament start gcode\n");
                        pa_len
                    ]);
                let n_var = v["filament_retraction_speed"]
                    .as_array()
                    .map_or(3, |a| a.len());
                v["filament_deretraction_speed"] =
                    serde_json::Value::Array(vec![serde_json::json!("nil"); n_var]);
                Some(serde_json::to_vec_pretty(&v).unwrap())
            } else if name.starts_with("Metadata/filament_settings_") && name.ends_with(".config") {
                let mut v: serde_json::Value = serde_json::from_slice(&data).unwrap();
                v["filament_start_gcode"] = serde_json::json!(["; filament start gcode\n"]);
                if let Some(arr) = v
                    .get("filament_retraction_speed")
                    .and_then(|a| a.as_array())
                {
                    v["filament_deretraction_speed"] =
                        serde_json::Value::Array(vec![serde_json::json!("nil"); arr.len()]);
                }
                Some(serde_json::to_vec_pretty(&v).unwrap())
            } else {
                Some(data)
            }
        }),
    )
    .unwrap();
    let rep_stripped = run_univ(&src_stripped);
    assert_eq!(rep_stripped.verdict, "FAIL", "{:?}", rep_stripped.failures);
    assert!(
        rep_stripped.failures.iter().any(|f| f.contains("PA-02")),
        "expected PA-02 on stripped pre-fix archive, got {:?}",
        rep_stripped.failures
    );
    assert!(
        rep_stripped.failures.iter().any(|f| f.contains("AST-09")),
        "expected AST-09 on stripped pre-fix archive, got {:?}",
        rep_stripped.failures
    );
    // Keep provenance seal intact on unmodified archive for tamper assertions below.
    let _ = src_upgraded;
    let raw = raw_disk;

    // Stock tampered fasteners.config fails with HSI-02.
    let p_tamp = tmp.join("stock_tamper_fasteners.bambu.3mf");
    std::fs::write(
        &p_tamp,
        mutate_zip_bytes(&raw, |name, data| {
            if name == "Metadata/hardware_kit_fasteners.config" {
                Some(br#"{"objects": {}}"#.to_vec())
            } else {
                Some(data)
            }
        }),
    )
    .unwrap();
    let rep_tamp = run_univ(&p_tamp);
    assert_eq!(rep_tamp.verdict, "FAIL");
    assert!(rep_tamp.failures.iter().any(|f| f.contains("HSI-02")));

    // Stock tampered 3D model fails with HSI-02.
    let p_mod = tmp.join("stock_tamper_model.bambu.3mf");
    std::fs::write(
        &p_mod,
        mutate_zip_bytes(&raw, |name, mut data| {
            if name.starts_with("3D/Objects/") && name.ends_with(".model") {
                data.push(b' ');
            }
            Some(data)
        }),
    )
    .unwrap();
    let rep_mod = run_univ(&p_mod);
    assert_eq!(rep_mod.verdict, "FAIL");
    assert!(rep_mod.failures.iter().any(|f| f.contains("HSI-02")));

    // Custom-filament proxy path: register custom material matching the archive's custom preset name
    // by cloning into a temp custom-named archive with updated provenance sha256 (clean) vs tampered!
    let mut cm = serde_json::Map::new();
    cm.insert("key".into(), serde_json::json!("mycustom_petg_cf"));
    cm.insert("base_family".into(), serde_json::json!("PETG"));
    cm.insert("is_fiber_filled".into(), serde_json::json!(true));
    cm.insert("hdt_045mpa_c".into(), serde_json::json!(74.0));
    cm.insert("nozzle_temp_min_c".into(), serde_json::json!(245.0));
    cm.insert("nozzle_temp_max_c".into(), serde_json::json!(265.0));
    cm.insert("mvs_04mm".into(), serde_json::json!(11.5));
    update_print_context_ledger(
        &ctx_path,
        &LedgerUpdateRequest {
            custom_material: Some(cm),
            dry_key: Some("mycustom_petg_cf".into()),
            dry_date: Some(today_s),
            dry_temp_c: 65.0,
            dry_hours: 12.0,
            sealed_container: true,
            cal_key: Some("mycustom_petg_cf".into()),
            cal_material_type: Some("PETG-CF".into()),
            cal_flow_ratio: Some(0.95),
            cal_pa_k: Some(0.02),
            cal_temp_c: Some(255.0),
            cal_mvs_mm3s: Some(11.5),
            cal_verified_physical: true,
            today: Some(today),
            ..LedgerUpdateRequest::default()
        },
    )
    .unwrap();

    // Update filament preset label to mycustom_petg_cf (unrecognized by built-in catalog so custom_slot_map is non-empty)
    // and re-sign provenance config_sha256 for the clean proxy test.
    let limits = ZipReadLimits::default();
    let zin = ZipArchive::from_bytes(raw.clone(), &limits).unwrap();
    let fnames: Vec<String> = zin.entry_names().into_iter().map(str::to_string).collect();
    let mut proxy_entries: Vec<(String, Vec<u8>)> = Vec::with_capacity(fnames.len());
    for name in &fnames {
        let mut data = zin.read_entry(name, limits.max_uncompressed_bytes).unwrap();
        if name == "Metadata/project_settings.config"
            || name == "Metadata/filament_settings_1.config"
        {
            let mut v: serde_json::Value = serde_json::from_slice(&data).unwrap();
            v["filament_settings_id"] = serde_json::json!(["mycustom_petg_cf"]);
            v["filament_type"] = serde_json::json!(["CUSTOM_CF_TEST"]);
            data = serde_json::to_vec_pretty(&v).unwrap();
        }
        proxy_entries.push((name.clone(), data));
    }
    // Recompute config_sha256 in provenance for clean custom-filament archive.
    use sha2::{Digest, Sha256};
    let mut new_cfg_sha = serde_json::Map::new();
    for (name, data) in &proxy_entries {
        if name.starts_with("Metadata/")
            && (name.ends_with(".config") || name == "Metadata/layer_config_ranges.xml")
        {
            let h = format!("{:x}", Sha256::digest(data));
            new_cfg_sha.insert(name.clone(), serde_json::Value::String(h));
        }
    }
    for (name, data) in &mut proxy_entries {
        if name == "Metadata/hardware_kit_provenance.json" {
            let mut v: serde_json::Value = serde_json::from_slice(data).unwrap();
            v["config_sha256"] = serde_json::Value::Object(new_cfg_sha.clone());
            *data = serde_json::to_vec_pretty(&v).unwrap();
        }
    }
    let clean_proxy_bytes = build_zip_bytes(&proxy_entries);
    let p_proxy_clean = tmp.join("proxy_clean.bambu.3mf");
    std::fs::write(&p_proxy_clean, &clean_proxy_bytes).unwrap();
    let rep_proxy_clean = run_univ(&p_proxy_clean);
    assert!(
        !rep_proxy_clean
            .failures
            .iter()
            .any(|f| f.contains("HSI-02")),
        "clean custom-filament proxy must NOT emit false HSI-02, got verdict={} fails={:?}",
        rep_proxy_clean.verdict,
        rep_proxy_clean.failures
    );

    let p_proxy_tamp = tmp.join("proxy_tamper.bambu.3mf");
    std::fs::write(
        &p_proxy_tamp,
        mutate_zip_bytes(&clean_proxy_bytes, |name, data| {
            if name == "Metadata/hardware_kit_fasteners.config" {
                Some(br#"{"objects": {}}"#.to_vec())
            } else {
                Some(data)
            }
        }),
    )
    .unwrap();
    let rep_proxy_tamp = run_univ(&p_proxy_tamp);
    assert_eq!(rep_proxy_tamp.verdict, "FAIL");
    assert!(
        rep_proxy_tamp.failures.iter().any(|f| f.contains("HSI-02")),
        "tampered custom-filament proxy must emit HSI-02, got {:?}",
        rep_proxy_tamp.failures
    );

    let _ = std::fs::remove_dir_all(&tmp);
}
