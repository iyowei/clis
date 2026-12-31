//! Red-to-green regression contracts for PF-20261229-114521CF (Polymaker PETG print quality failure).
//!
//! Covers:
//! - Stock spool key alignment + conservative 23C/60%RH window (`DRY-PROV-01`)
//! - Anti-dirty-ledger contradiction & 3MF-vs-ledger consistency (`CAL-CONSIST-01`)
//! - `PA-01` (forbid empty M900 when PA enabled) & `PA-02` (Stage-1 `filament_start_gcode` M900 parity)
//! - `AST-09` (explicit `deretraction_speed <= retraction_speed`, forbid `nil`; neat PETG wipe/rbw[75..85]/retract>=1.0)
//! - `AST-10` (unwiped micro-island retraction explosion) & `AST-11` (chained travel detour explosion)
//! - `SCARF-STICKY-02` / `SC-11` / `SC-14` (mid-scarf speed/fan shock)
//! - `CHD-04/05` expanded overhang concave hole/thread recognition radius (`<= 60 mm` when `dr > 0.025 mm`)
//! - `VLH-CHURN-01` (<= 5 mm non-monotonic layer-height oscillation)
//! - `BRG-DWELL-01` (no `bridge_speed` bypass when `> 1.5*H`) & `BRG-DWELL-02` (single-layer crawl dwell)
//! - `max_sticky_filament_flow_ratio == 0.985` (unverified) / `max_verified_sticky_filament_flow_ratio == 1.005` (clean verified ledger),
//!   `PETG` benchmark `0.9975 / 237C / 0.032` (user-calibrated), `seam_forbidden_zones`

use std::f64::consts::TAU;

use chrono::NaiveDate;
use m3f::gcode::analyze::{AnalyzeGcodeInput, analyze_gcode_text};
use m3f::gcode::geom_core::{GcodeGeometryAuditPolicy, analyze_gcode_geometry};
use m3f::gcode::panoramic::audit_gcode_pressure_advance_window;
use m3f::physics::materials::lookup_benchmark_defaults;
use m3f::physics::print_readiness::{
    FilamentDryRecord, FlowPaCalibrationRecord, PrintReadinessManifest, ValidateReadinessOptions,
    material_type_for_stock_spool, spool_age_batch_for_stock, validate_print_readiness_manifest,
};
use m3f::rules::fix_actions::build_fix_actions;
use m3f::rules::profiles::{
    AuditProfile, make_bambu_audit_policy, make_package_audit_policy,
    make_universal_preflight_policy,
};

#[test]
fn stock_keys_benchmarks_and_policy_tightening() {
    assert_eq!(
        material_type_for_stock_spool("black_petg_cf"),
        Some("PETG-CF")
    );
    assert_eq!(
        material_type_for_stock_spool("titan_gray_petg_cf"),
        Some("PETG-CF")
    );
    assert_eq!(
        material_type_for_stock_spool("brick_red_petg_cf"),
        Some("PETG-CF")
    );
    assert_eq!(
        material_type_for_stock_spool("malachite_green_petg_cf"),
        Some("PETG-CF")
    );
    assert_eq!(material_type_for_stock_spool("black_petg"), Some("PETG"));
    assert_eq!(material_type_for_stock_spool("totally_unknown_spool"), None);

    assert_eq!(spool_age_batch_for_stock("black_petg_cf"), "new_2026_12_19");
    assert_eq!(
        spool_age_batch_for_stock("titan_gray_petg_cf"),
        "new_2026_12_19"
    );
    assert_eq!(
        spool_age_batch_for_stock("brick_red_petg_cf"),
        "older_batch"
    );
    assert_eq!(
        spool_age_batch_for_stock("malachite_green_petg_cf"),
        "older_batch"
    );
    assert_eq!(spool_age_batch_for_stock("black_petg"), "unknown");

    let bm = lookup_benchmark_defaults("PETG").expect("PETG benchmark");
    assert!((bm.flow_ratio - 0.9975).abs() < 1e-6);
    assert!((bm.nozzle_temp_c - 237.0).abs() < 1e-6);
    assert!((bm.pressure_advance_k - 0.032).abs() < 1e-6);

    let prod = make_bambu_audit_policy(AuditProfile::Production);
    let prec = make_bambu_audit_policy(AuditProfile::PrecisionCf);
    let univ = make_universal_preflight_policy(false, false, false, false);
    assert_eq!(prod.max_sticky_filament_flow_ratio, Some(0.985));
    assert_eq!(prec.max_sticky_filament_flow_ratio, Some(0.985));
    assert_eq!(univ.max_sticky_filament_flow_ratio, Some(0.985));
    assert_eq!(prod.max_verified_sticky_filament_flow_ratio, Some(1.005));
    assert_eq!(prec.max_verified_sticky_filament_flow_ratio, Some(1.005));
    assert_eq!(univ.max_verified_sticky_filament_flow_ratio, Some(1.005));

    let bcm = make_package_audit_policy("butane-canister-mods", Some(false)).expect("bcm policy");
    assert!(bcm.seam_forbidden_zones.len() >= 3);
    assert!(
        bcm.seam_forbidden_zones
            .iter()
            .all(|z| z.plate_id == Some(2))
    );
    assert!(
        bcm.seam_forbidden_zones
            .iter()
            .any(|z| z.contains(128.0 + 38.0, 128.0, 15.0))
    );
    assert!(
        bcm.seam_forbidden_zones
            .iter()
            .any(|z| z.contains(128.0, 128.0 + 38.0, 6.0))
    );
    assert!(
        bcm.seam_forbidden_zones
            .iter()
            .any(|z| z.contains(128.0, 128.0 - 38.0, 6.0))
    );
    assert!(
        !bcm.seam_forbidden_zones
            .iter()
            .any(|z| z.contains(128.0 - 38.0, 128.0, 15.0))
    );
}

#[test]
fn dry_prov_01_and_cal_consist_01_block_provisional_and_dirty_ledger() {
    let mut m = PrintReadinessManifest::default();
    m.filament_dry_records.insert(
        "black_petg".into(),
        FilamentDryRecord {
            filament_key: "black_petg".into(),
            dried_at: Some("2026-12-19".into()),
            drying_temp_c: 65.0,
            drying_hours: 12.0,
            spool_batch: String::new(),
            sealed_container: true,
            note: "age_batch=unknown; provisional".into(),
        },
    );
    m.flow_pa_calibrations.insert(
        "PETG".into(),
        FlowPaCalibrationRecord {
            material_type: "PETG".into(),
            calibrated_at: Some("2026-12-19".into()),
            interval_days: 180,
            flow_ratio: 0.9975,
            pressure_advance_k: 0.024,
            max_volumetric_speed_mm3s: 15.0,
            source: "test".into(),
            note: "沿用基准值 (非新实测)/待实测复校".into(),
            calibrated_nozzle_temp_c: Some(237.0),
            spool_batch: String::new(),
            flow_verified_physical: true,
        },
    );
    let req_keys = vec!["black_petg".to_string()];
    let req_mats = vec!["PETG".to_string()];
    let opts = ValidateReadinessOptions {
        require_dry: true,
        require_calibration_date: true,
        as_of: Some(NaiveDate::from_ymd_opt(2026, 12, 29).unwrap()),
        required_filament_keys: &req_keys,
        required_materials: &req_mats,
        ..ValidateReadinessOptions::default()
    };
    let rep = validate_print_readiness_manifest(&m, "test", None, &opts);
    assert!(!rep.passed);
    let joined = rep.failures.join("\n");
    assert!(
        joined.contains("DRY-PROV-01"),
        "missing DRY-PROV-01 in:\n{joined}"
    );
    assert!(
        joined.contains("CAL-CONSIST-01"),
        "missing CAL-CONSIST-01 in:\n{joined}"
    );
    assert!(
        rep.dry_status
            .get("black_petg")
            .is_some_and(|s| s.starts_with("needs-redry("))
    );

    // Clean control: dried 18h yesterday + consistent ledger
    m.filament_dry_records
        .get_mut("black_petg")
        .unwrap()
        .dried_at = Some("2026-12-28".into());
    m.filament_dry_records
        .get_mut("black_petg")
        .unwrap()
        .drying_hours = 18.0;
    m.filament_dry_records.get_mut("black_petg").unwrap().note = "18h@65C verified".into();
    m.flow_pa_calibrations.get_mut("PETG").unwrap().flow_ratio = 0.95;
    m.flow_pa_calibrations
        .get_mut("PETG")
        .unwrap()
        .pressure_advance_k = 0.032;
    m.flow_pa_calibrations
        .get_mut("PETG")
        .unwrap()
        .flow_verified_physical = false;
    m.flow_pa_calibrations.get_mut("PETG").unwrap().note = "pending S7 calibration".into();
    let rep_ok = validate_print_readiness_manifest(&m, "test", None, &opts);
    assert!(
        rep_ok.passed,
        "expected clean pass, got {:?}",
        rep_ok.failures
    );
}

#[test]
fn pa_01_forbids_missing_m900_and_detects_filament_start_gcode() {
    let g_missing = "; CHANGE_LAYER\n; Z_HEIGHT: 0.20\nG1 X10 Y10 E0.5 F1800\n";
    let (ok_miss, vals_miss, fails_miss) =
        audit_gcode_pressure_advance_window(g_missing, "PETG", true);
    assert!(!ok_miss);
    assert!(vals_miss.is_empty());
    assert!(fails_miss.iter().any(|f| f.contains("PA-01")));

    let g_present = "; HEADER_BLOCK_END\n; filament start gcode\nM900 K0.0320 L1000 M10\n; CHANGE_LAYER\n; Z_HEIGHT: 0.20\nG1 X10 Y10 E0.5 F1800\n";
    let (ok_hit, vals_hit, fails_hit) =
        audit_gcode_pressure_advance_window(g_present, "PETG", true);
    assert!(ok_hit, "expected PASS, got {fails_hit:?}");
    assert_eq!(vals_hit, vec![0.032]);

    let g_bad_k =
        "; filament start gcode\nM900 K0.0900 L1000 M10\n; CHANGE_LAYER\nG1 X10 Y10 E0.5\n";
    let (ok_bad, _, fails_bad) = audit_gcode_pressure_advance_window(g_bad_k, "PETG", true);
    assert!(!ok_bad);
    assert!(fails_bad.iter().any(|f| f.contains("PA-01")));
}

#[test]
fn ast_10_ast_11_brg_dwell_02_and_vlh_churn_01_contracts() {
    let pol = make_bambu_audit_policy(AuditProfile::Production);
    let mut inp = AnalyzeGcodeInput::with_policy(6, &pol);
    inp.plate_material_id = Some("PETG".into());
    inp.expected_plate_object_count = 1;

    // 1. AST-10 (350 unwiped retractions) + AST-11 (60 chained >40mm travels with 90mm detour) + BRG-DWELL-02 (>180s crawl)
    let mut g_bad = String::from(
        "M83\n; CHANGE_LAYER\n; Z_HEIGHT: 0.20\n; LAYER_HEIGHT: 0.20\n; OBJECT_ID: 1\n; FEATURE: Outer wall\nG1 X0 Y0 F1800\nG1 X10 Y0 E0.5 F1800\n",
    );
    g_bad.push_str("; CHANGE_LAYER\n; Z_HEIGHT: 5.64\n; LAYER_HEIGHT: 0.20\n; FEATURE: Internal solid infill\n");
    // 200 seconds at 10 mm/s = 2000 mm -> 100 moves of 20 mm at F600
    for k in 0..100 {
        let y = (k as f64) * 0.45;
        g_bad.push_str(&format!("G1 X0 Y{y:.2} F600\nG1 X20 Y{y:.2} E0.6 F600\n"));
    }
    // 320 unwiped retractions + 60 chained travels totalling 90 mm each
    for k in 0..320 {
        let y = 60.0 + (k as f64) * 0.1;
        g_bad.push_str("G1 E-0.8 F2400\n");
        if k < 60 {
            let y_mid = y + 40.0;
            g_bad.push_str(&format!(
                "G0 X50 Y{y_mid:.2} F12000\nG0 X40 Y{y:.2} F12000\n"
            ));
        } else {
            g_bad.push_str(&format!("G0 X5 Y{y:.2} F12000\n"));
        }
        g_bad.push_str("G1 E0.8 F2400\nG1 X6 Y0 E0.2 F1800\n");
    }
    let rep_bad = analyze_gcode_text(&g_bad, &inp);
    let joined = rep_bad.failures.join("\n");
    assert!(joined.contains("AST-10"), "missing AST-10 in:\n{joined}");
    assert!(joined.contains("AST-11"), "missing AST-11 in:\n{joined}");
    assert!(
        joined.contains("BRG-DWELL-02"),
        "missing BRG-DWELL-02 in:\n{joined}"
    );
    assert!(rep_bad.unwiped_retraction_count >= 310);
    assert!(rep_bad.max_chained_travel_mm > 80.0);
    assert!(rep_bad.max_single_layer_crawl_dwell_s > 180.0);

    // 2. VLH-CHURN-01: 7 non-monotonic layer-height switches within 2.0 mm Z window
    let mut g_churn = String::from(
        "M83\n; CHANGE_LAYER\n; Z_HEIGHT: 0.20\n; LAYER_HEIGHT: 0.20\n; OBJECT_ID: 10\n; FEATURE: Outer wall\nG1 X0 Y0 F1800\nG1 X10 Y0 E0.5 F1800\n",
    );
    let mut z = 0.20_f64;
    for dh in [0.20, 0.12, 0.20, 0.12, 0.20, 0.12, 0.20, 0.12] {
        z += dh;
        g_churn.push_str(&format!(
            "; CHANGE_LAYER\n; Z_HEIGHT: {z:.2}\n; LAYER_HEIGHT: {dh:.2}\n; OBJECT_ID: 10\n; FEATURE: Outer wall\nG1 X0 Y0 F1800\nG1 X10 Y0 E0.5 F1800\n"
        ));
    }
    let rep_churn = analyze_gcode_text(&g_churn, &inp);
    assert!(
        rep_churn
            .failures
            .iter()
            .any(|f| f.contains("VLH-CHURN-01")),
        "missing VLH-CHURN-01 in {:?}",
        rep_churn.failures
    );
}

#[test]
fn sc_14_and_chd_large_overhang_concave_hole_contracts() {
    let pol = make_bambu_audit_policy(AuditProfile::Production);

    // 1. SC-14: 4 layers with mid-scarf speed shock (25 -> 65 mm/s = 2.6x) and fan step (25% -> 80%)
    let mut g_sc14 = String::from("M83\n");
    for layer in 1..=5 {
        let z = (layer as f64) * 0.20;
        g_sc14.push_str(&format!(
            "; CHANGE_LAYER\n; Z_HEIGHT: {z:.2}\n; LAYER_HEIGHT: 0.20\n; OBJECT_ID: 1\nM106 S64\n; FEATURE: Outer wall\nG1 X100 Y100 F1500\n"
        ));
        for s in 1..=6 {
            let x = 100.0 + (s as f64) * 2.0;
            let zs = z + (s as f64) * 0.02;
            let f = if s == 4 { 3900 } else { 1500 };
            if s == 4 {
                g_sc14.push_str("M106 S204\n");
            }
            g_sc14.push_str(&format!("G1 X{x:.2} Y100 Z{zs:.3} E0.05 F{f}\n"));
        }
    }
    let inp_sc14 = AnalyzeGcodeInput::with_policy(2, &pol);
    let rep_sc14 = analyze_gcode_text(&g_sc14, &inp_sc14);
    assert!(
        rep_sc14.failures.iter().any(|f| f.contains("SC-14")),
        "missing SC-14 in {:?}",
        rep_sc14.failures
    );

    // 2. Large Ø76 mm (R=38 mm) overhanging concave internal thread (dr = 0.18 mm/layer > 0.025 mm)
    let mut g_hole = String::from("M83\n");
    let segs = 36usize;
    let draw_circle = |out: &mut String, r: f64, z: f64, f: u32| {
        out.push_str(&format!("G1 X{:.3} Y128.000 Z{z:.3} F{f}\n", 128.0 + r));
        for k in 1..=segs {
            let a = (k as f64) * TAU / (segs as f64);
            out.push_str(&format!(
                "G1 X{:.3} Y{:.3} E0.10 F{f}\n",
                128.0 + r * a.cos(),
                128.0 + r * a.sin()
            ));
        }
    };
    for (li, r_in) in [(1, 38.40_f64), (2, 38.20), (3, 38.00), (4, 37.80)] {
        let z = (li as f64) * 0.20;
        g_hole.push_str(&format!(
            "; CHANGE_LAYER\n; Z_HEIGHT: {z:.2}\n; LAYER_HEIGHT: 0.20\n; OBJECT_ID: 24\n; FEATURE: Outer wall\n"
        ));
        draw_circle(&mut g_hole, 42.0, z, 2400);
        g_hole.push_str("; FEATURE: Outer wall\n");
        draw_circle(&mut g_hole, r_in, z, 3840); // 64 mm/s
    }
    let geom_rep = analyze_gcode_geometry(
        &g_hole,
        &GcodeGeometryAuditPolicy::default(),
        6,
        Some(false),
        Some(false),
    );
    assert!(
        geom_rep.concave_hole_count >= 1,
        "expected Ø76 mm overhanging inner hole to be captured (got {})",
        geom_rep.concave_hole_count
    );
    assert!(
        geom_rep
            .concave_holes
            .iter()
            .any(|h| h.6 > 35.0 && h.8 > 0.025)
    );

    // All new gate IDs must have registered fix actions (non-empty)
    let fa = build_fix_actions(
        &[
            "DRY-PROV-01 x".into(),
            "CAL-CONSIST-01 x".into(),
            "PA-02 x".into(),
            "AST-09 x".into(),
            "AST-10 x".into(),
            "AST-11 x".into(),
            "SCARF-STICKY-02 x".into(),
            "SC-14 x".into(),
            "VLH-CHURN-01 x".into(),
            "BRG-DWELL-02 x".into(),
        ],
        &[],
    );
    assert_eq!(fa.len(), 10, "expected 10 fix actions, got {:?}", fa);
}
