//! Wave C Golden Parity + Stage-2 Real Bambu Studio CLI & G-code Mutant Suite.
//!
//! Verifies:
//! 1. Track 2 `audit_3mf_preflight(..., offline=true)` across ALL 16 production `.bambu.3mf`
//!    files against `python_baseline_snapshot.json["preflight_offline"]`.
//! 2. Real Stage-2 Bambu Studio CLI slicing + `audit_bambu_config_roundtrip` + receipt
//!    verification + `-j 1` vs `-j 0` byte-identical determinism against `solidware` golden
//!    `slice_audit.json` receipts.
//! 3. Stage-2 G-code bad-sample mutants (`HULL-01`, `PA-01`, `ILA-02` fake end-macro + aux fan,
//!    `AST-05`, `STR-01`, `SLICER_NOT_FOUND` fail-closed).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;
use m3f::gcode::analyze::{AnalyzeGcodeInput, analyze_gcode_text};
use m3f::gcode::panoramic::{
    analyze_benchy_hull_line_gcode_default, audit_gcode_pressure_advance_window,
};
use m3f::gcode::receipt::{build_slice_audit_receipt, verify_slice_audit_receipt};
use m3f::gcode::runner::{
    DEFAULT_ROUNDTRIP_IGNORE_PREFIXES, audit_bambu_3mf_with_cli, audit_bambu_config_roundtrip,
    probe_bambu_slicer, require_bambu_slicer,
};
use m3f::rules::profiles::{AuditProfile, make_bambu_audit_policy, make_package_audit_policy};
use m3f::rules::universal_preflight::{
    LedgerUpdateRequest, PreflightOptions, audit_3mf_preflight, update_print_context_ledger,
};
use serde_json::Value;

fn solidware_root() -> PathBuf {
    if let Ok(env_p) = std::env::var("M3F_SOLIDWARE_ROOT") {
        let pb = PathBuf::from(env_p);
        if pb.is_dir() {
            return pb;
        }
    }
    if cfg!(debug_assertions) && std::env::var("M3F_RUN_CORPUS").ok().as_deref() != Some("1") {
        return PathBuf::new();
    }
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .map(|p| p.join("solidware"))
        .filter(|p| p.is_dir())
        .unwrap_or_default()
}

fn fixture_snapshot() -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("python_baseline_snapshot.json");
    serde_json::from_str(&std::fs::read_to_string(&p).expect("read snapshot")).expect("parse")
}

#[test]
fn wave_c_track2_preflight_offline_16_files_parity() {
    let sw = solidware_root();
    if !sw.is_dir() {
        eprintln!("skipping: solidware repo not present");
        return;
    }
    let snap = fixture_snapshot();
    let pf_map = snap["preflight_offline"]
        .as_object()
        .expect("preflight_offline");
    assert_eq!(pf_map.len(), 16);

    // Phase 0 snapshot was captured on 2026-12-21
    let snap_day = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();
    let mut mismatches = Vec::new();

    for (rel, py) in pf_map {
        let full_path = sw.join(rel);
        let opts = PreflightOptions {
            track: "universal_preflight",
            offline_ambient: true,
            today: Some(snap_day),
            ..PreflightOptions::default()
        };
        let rep = audit_3mf_preflight(&full_path, &opts)
            .unwrap_or_else(|e| panic!("{rel}: preflight error: {e}"));

        let py_verdict = py["verdict"].as_str().unwrap();
        let py_exit = py["exit_code"].as_i64().unwrap() as i32;
        let py_q_ids: BTreeSet<String> = py["missing_prerequisites"]
            .as_array()
            .unwrap()
            .iter()
            .map(|q| q["question_id"].as_str().unwrap().to_string())
            .collect();
        let rust_q_ids: BTreeSet<String> = rep
            .missing_prerequisites
            .iter()
            .map(|q| q.question_id.clone())
            .collect();

        if rep.verdict != py_verdict || rep.exit_code != py_exit || rust_q_ids != py_q_ids {
            mismatches.push(format!(
                "{rel}: rust=({}, exit={}, qs={rust_q_ids:?}) vs py=({py_verdict}, exit={py_exit}, qs={py_q_ids:?})",
                rep.verdict, rep.exit_code
            ));
        }

        // Verify auto-extracted detected_filaments count & material_key match 1-to-1
        let py_fils = py["auto_extracted"]["detected_filaments"]
            .as_array()
            .unwrap();
        let rust_fils = rep.auto_extracted["detected_filaments"].as_array().unwrap();
        if py_fils.len() != rust_fils.len() {
            mismatches.push(format!(
                "{rel}: detected_filaments len rust={} vs py={}",
                rust_fils.len(),
                py_fils.len()
            ));
        } else {
            for (rf, pf) in rust_fils.iter().zip(py_fils.iter()) {
                if rf["material_key"] != pf["material_key"]
                    || rf["resolution_tier"] != pf["resolution_tier"]
                {
                    mismatches.push(format!(
                        "{rel}: slot mismatch rust=({},{}) vs py=({},{})",
                        rf["material_key"],
                        rf["resolution_tier"],
                        pf["material_key"],
                        pf["resolution_tier"]
                    ));
                }
            }
        }
    }

    assert!(
        mismatches.is_empty(),
        "Track 2 preflight mismatches ({}):\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

#[test]
fn wave_c_track2_ledger_record_and_pass_verified() {
    let sw = solidware_root();
    let sample = sw.join("packages/bicycle-fork-bracket/models/bicycle-fork-bracket.bambu.3mf");
    if !sample.is_file() {
        return;
    }
    let td = tempfile::tempdir().expect("tempdir");
    let ledger = td.path().join("print_readiness.json");
    let today = NaiveDate::from_ymd_opt(2026, 12, 21).unwrap();

    // Without ledger -> NEEDS_PREREQUISITES (exit 3)
    let opts0 = PreflightOptions {
        track: "universal_preflight",
        context_path: Some(&ledger),
        offline_ambient: true,
        today: Some(today),
        ..PreflightOptions::default()
    };
    let r0 = audit_3mf_preflight(&sample, &opts0).expect("preflight0");
    assert_eq!(r0.verdict, "NEEDS_PREREQUISITES");
    assert_eq!(r0.exit_code, 3);
    assert!(!r0.missing_prerequisites.is_empty());

    // Record dry + enclosure, leave uncalibrated + allow trial -> PASS_PROVISIONAL_UNCALIBRATED (exit 2)
    update_print_context_ledger(
        &ledger,
        &LedgerUpdateRequest {
            dry_key: Some("bambu_petg_cf".into()),
            dry_date: Some("2026-12-21".into()),
            dry_temp_c: 65.0,
            dry_hours: 12.0,
            sealed_container: true,
            enclosure_state: Some("enclosed_exhaust_100".into()),
            nozzle_hrc: Some(60),
            today: Some(today),
            ..LedgerUpdateRequest::default()
        },
    )
    .expect("record dry");

    let opts1 = PreflightOptions {
        track: "universal_preflight",
        context_path: Some(&ledger),
        allow_uncalibrated_trial: true,
        offline_ambient: true,
        today: Some(today),
        ..PreflightOptions::default()
    };
    let r1 = audit_3mf_preflight(&sample, &opts1).expect("preflight1");
    assert_eq!(
        r1.verdict, "PASS_PROVISIONAL_UNCALIBRATED",
        "expected PASS_PROVISIONAL_UNCALIBRATED, got {} fails={:?} qs={:?}",
        r1.verdict, r1.failures, r1.missing_prerequisites
    );
    assert_eq!(r1.exit_code, 2);

    // Record verified calibration -> PASS_VERIFIED (exit 0)
    update_print_context_ledger(
        &ledger,
        &LedgerUpdateRequest {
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
    .expect("record cal");

    let opts2 = PreflightOptions {
        track: "universal_preflight",
        context_path: Some(&ledger),
        offline_ambient: true,
        today: Some(today),
        ..PreflightOptions::default()
    };
    let r2 = audit_3mf_preflight(&sample, &opts2).expect("preflight2");
    assert_eq!(
        r2.verdict, "PASS_VERIFIED",
        "expected PASS_VERIFIED, got {} fails={:?} qs={:?}",
        r2.verdict, r2.failures, r2.missing_prerequisites
    );
    assert_eq!(r2.exit_code, 0);
    assert!(!r2.material_recommendations.is_empty());
}

#[test]
fn wave_c_stage2_gcode_mutants_and_slicer_fail_closed() {
    // 1. SLICER_NOT_FOUND fail-closed when binary missing
    let err = require_bambu_slicer(Some(Path::new("/nonexistent/path/to/BambuStudio")))
        .expect_err("missing slicer must fail-closed");
    assert!(
        err.contains("SLICER_NOT_FOUND"),
        "expected SLICER_NOT_FOUND, got {err}"
    );

    // 2. PA-01 negative & overshoot M900 K inside executable body
    let bad_pa_gcode = "; CHANGE_LAYER\n; Z_HEIGHT: 0.2\nM900 K-0.02\nM900 K0.25\n; MACHINE_END_GCODE\nM900 K0.00\n";
    let (pa_ok, pa_vals, pa_fails) =
        audit_gcode_pressure_advance_window(bad_pa_gcode, "PETG-CF", false);
    assert!(!pa_ok);
    assert_eq!(pa_vals, vec![-0.02, 0.25]);
    assert_eq!(pa_fails.len(), 2);
    assert!(pa_fails.iter().all(|f| f.contains("PA-01")));

    // 3. HULL-01 Benchy hull line time & solid ratio jump
    let mut hull_gcode = String::from("M83\n");
    for layer in 0..8 {
        let z = 0.2 * ((layer + 1) as f64);
        hull_gcode.push_str(&format!("; CHANGE_LAYER\n; Z_HEIGHT: {z:.2}\n"));
        if layer < 5 {
            hull_gcode.push_str("; FEATURE: Sparse infill\n");
            hull_gcode.push_str("G1 X0 Y0 F3600\nG1 X10 Y0 E1.0 F3600\n");
        } else {
            hull_gcode.push_str("; FEATURE: Internal solid infill\n");
            for k in 0..40 {
                let y = (k as f64) * 0.5;
                hull_gcode.push_str(&format!("G1 X0 Y{y:.2} F600\nG1 X80 Y{y:.2} E2.0 F600\n"));
            }
        }
    }
    let hull_rep = analyze_benchy_hull_line_gcode_default(&hull_gcode);
    assert!(!hull_rep.passed, "expected HULL-01 trigger");
    assert!(hull_rep.max_adjacent_time_jump_ratio >= 2.2);
    assert!(hull_rep.warnings.iter().any(|w| w.contains("HULL-01")));

    // 4. ILA-02 fake MACHINE_END_GCODE truncation + M106 P2 aux fan attack
    let fake_end_gcode = "\
M83
; CHANGE_LAYER
; Z_HEIGHT: 0.2
; LAYER_HEIGHT: 0.2
; FEATURE: Outer wall
G1 X0 Y0 F1200
G1 X50 Y0 E2.0 F1200
; MACHINE_END_GCODE
M106 P2 S255
G1 X50 Y10 E2.0 F1200
";
    let pol = make_bambu_audit_policy(AuditProfile::Production);
    let inp = AnalyzeGcodeInput::with_policy(1, &pol);
    let rep = analyze_gcode_text(fake_end_gcode, &inp);
    assert!(!rep.passed);
    assert!(rep.fake_end_macro_detected);
    assert!(rep.aux_fan_body_max_pct >= 99.0);
    assert!(rep.failures.iter().any(|f| f.contains("ILA-02")));
}

#[test]
fn wave_c_real_bambu_cli_stage2_and_determinism_parity() {
    let sw = solidware_root();
    if !sw.is_dir() {
        return;
    }
    let probe = probe_bambu_slicer(None);
    if !probe.found {
        eprintln!(
            "skipping real CLI test: Bambu Studio not installed ({})",
            probe.install_hint
        );
        return;
    }

    // 1. Verify existing solidware slice_audit.json receipt passes verify_slice_audit_receipt
    let bfb_3mf = sw.join("packages/bicycle-fork-bracket/models/bicycle-fork-bracket.bambu.3mf");
    let bfb_receipt = sw.join("packages/bicycle-fork-bracket/docs/slice_audit.json");
    if bfb_3mf.is_file() && bfb_receipt.is_file() {
        let vr = verify_slice_audit_receipt(&bfb_3mf, &bfb_receipt, None, None, false);
        assert!(
            vr.passed,
            "existing solidware receipt should verify cleanly: {:?}",
            vr.failures
        );
    }

    // 2. Real Stage-2 CLI slice + roundtrip on bicycle-fork-bracket (1 plate) and compare to golden receipt
    let snap = fixture_snapshot();
    let golden_bfb =
        &snap["slice_audit_receipts"]["packages/bicycle-fork-bracket/docs/slice_audit.json"];
    let pol = make_package_audit_policy("bicycle-fork-bracket", None).expect("policy");
    let full = audit_bambu_3mf_with_cli(&bfb_3mf, None, Some(&pol), None, 1, false, None)
        .expect("real CLI audit");
    assert!(
        full.passed,
        "bicycle-fork-bracket Stage-2 should pass: {:?}",
        full.failures
    );
    assert!(
        full.config_roundtrip.as_ref().is_some_and(|rt| rt.passed),
        "config roundtrip should pass"
    );

    let receipt_val = build_slice_audit_receipt(&full, &bfb_3mf, &pol, "PRECISION_CF");
    let rust_p1 = &receipt_val["plates"][0];
    let py_p1 = &golden_bfb["plates"][0];
    assert_eq!(rust_p1["layer_count"], py_p1["layer_count"]);
    assert_eq!(rust_p1["passed"], py_p1["passed"]);
    assert_eq!(
        rust_p1["filament_change_count"],
        py_p1["filament_change_count"]
    );
    assert_eq!(
        rust_p1["mid_air_segment_count"],
        py_p1["mid_air_segment_count"]
    );
    assert_eq!(
        rust_p1["unhopped_outer_wall_crossings"],
        py_p1["unhopped_outer_wall_crossings"]
    );
    let check_close = |field: &str, tol: f64| {
        let r = rust_p1[field].as_f64().unwrap();
        let p = py_p1[field].as_f64().unwrap();
        assert!(
            (r - p).abs() <= tol,
            "bicycle-fork-bracket plate 1 {field}: rust={r} vs py={p} (tol={tol})"
        );
    };
    check_close("gap_infill_pct", 1e-4);
    check_close("outer_wall_q_ratio", 1e-3);
    check_close("peak_volumetric_flow_mm3s", 1e-3);
    check_close("scarf_active_outer_loop_pct", 1e-2);
    // Bambu Studio CLI itself has ±1% M106 fan jitter across fresh slices (f90=14% vs 15% => Δila=0.0013);
    // exact 1e-4 same-G-code parity is tested in phase3_full_differential_and_mutants.
    check_close("ila_as_printed_ratio", 5e-3);
    check_close("inner_wall_dt_core_c", 1e-2);
    check_close("hull_line_max_jump_ratio", 1e-2);

    // 3. Standalone config roundtrip check
    let rt =
        audit_bambu_config_roundtrip(&bfb_3mf, 1, None, DEFAULT_ROUNDTRIP_IGNORE_PREFIXES, true)
            .expect("roundtrip");
    assert!(rt.passed, "roundtrip failed: {:?}", rt.failures);

    // 4. Multi-plate determinism: -j 1 vs -j 0 on build-plate-holder (2 plates) with shared cache
    // MUST be strictly byte-identical (isolating m3f's Rayon scheduling from Bambu CLI non-determinism).
    let bph_3mf = sw.join("packages/build-plate-holder/models/build-plate-holder.bambu.3mf");
    if bph_3mf.is_file() {
        let bph_pol = make_package_audit_policy("build-plate-holder", None).expect("bph pol");
        let rep_j1 = audit_bambu_3mf_with_cli(&bph_3mf, None, Some(&bph_pol), None, 1, true, None)
            .expect("bph -j 1");
        let rep_j0 = audit_bambu_3mf_with_cli(&bph_3mf, None, Some(&bph_pol), None, 0, true, None)
            .expect("bph -j 0");
        assert!(rep_j1.passed, "bph -j 1 fails: {:?}", rep_j1.failures);
        assert!(rep_j0.passed, "bph -j 0 fails: {:?}", rep_j0.failures);
        let j1_json = serde_json::to_string(&build_slice_audit_receipt(
            &rep_j1,
            &bph_3mf,
            &bph_pol,
            "PRECISION_CF",
        ))
        .unwrap();
        let j0_json = serde_json::to_string(&build_slice_audit_receipt(
            &rep_j0,
            &bph_3mf,
            &bph_pol,
            "PRECISION_CF",
        ))
        .unwrap();
        assert_eq!(
            j1_json, j0_json,
            "-j 1 and -j 0 receipts MUST be byte-identical!"
        );
    }
}
