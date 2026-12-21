//! Wave B Golden Parity + Static Bad-Sample Mutant Suite.
//!
//! Compares pure Rust `m3f::rules::bambu_audit::audit_bambu_3mf_static` directly
//! against `solidware` Python golden snapshots across ALL 16 production `.bambu.3mf`
//! files under both:
//!   1. `BambuAuditPolicy::default()` (`python_baseline_snapshot.json["static"]`)
//!   2. `make_package_audit_policy(pkg)` (`python_baseline_package_static.json`, ALL 34 gate families)
//!
//! Plus in-memory ZIP mutation tests verifying fail-closed detection and `FixAction` mapping.

use std::collections::BTreeSet;
use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use flate2::Compression;
use flate2::write::DeflateEncoder;
use m3f::archive::zip::{ZipArchive, ZipReadLimits};
use m3f::rules::bambu_audit::{audit_bambu_3mf_static, audit_bambu_3mf_static_bytes};
use m3f::rules::fix_actions::build_fix_actions;
use m3f::rules::profiles::{
    AuditProfile, BambuAuditPolicy, make_bambu_audit_policy, make_package_audit_policy,
};
use regex::Regex;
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
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .map(|p| p.join("solidware"))
        .filter(|p| p.is_dir())
        .unwrap_or_default()
}

fn fixture_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

fn extract_gate_codes(failures: &[String]) -> BTreeSet<String> {
    let re = Regex::new(
        r"\b(?:VLH-[A-Z0-9-]+|TSP-RT-\d+|BSP-\d+|IRN-\d+|SCARF-CF-\d+|BYOBJ-\d+|PLW-\d+|MMU-\d+|SUP-\d+|ARC-\d+|TML-\d+|SMF-\d+|VFA-\d+|EFC-\d+|HULL-\d+|PA-\d+|SC-\d+[a-z]?|STR-\d+[a-z]?|AST-\d+|RPL-\d+|SRF-\d+|CHD-\d+|WRP-\d+|TIP-\d+|MLT-\d+|LAY-\d+|DIM-\d+|PRV-\d+|SPD-\d+|OHC-\d+|ILA-\d+|DLM-\d+|BRG-\d+|R-P15-\d+)\b",
    )
    .unwrap();
    let mut out = BTreeSet::new();
    for msg in failures {
        for m in re.find_iter(msg) {
            out.insert(m.as_str().to_string());
        }
    }
    out
}

fn assert_opt_f64_close(label: &str, rust_val: Option<f64>, py_val: Option<f64>, tol: f64) {
    match (rust_val, py_val) {
        (None, None) => {}
        (Some(r), Some(p)) => {
            let diff = (r - p).abs();
            assert!(
                diff <= tol,
                "{label}: numeric mismatch rust={r:.6} vs py={p:.6} (diff={diff:.6} > {tol})"
            );
        }
        (r, p) => panic!("{label}: Option mismatch rust={r:?} vs py={p:?}"),
    }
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
        let name_bytes = name.as_bytes();

        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name_bytes);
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
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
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

fn mutate_zip_member_bytes<F>(raw: &[u8], member: &str, f: F) -> Vec<u8>
where
    F: FnOnce(Vec<u8>) -> Vec<u8>,
{
    let zin = ZipArchive::from_bytes(raw.to_vec(), &ZipReadLimits::default()).expect("open zip");
    let mut f_opt = Some(f);
    let mut entries = Vec::with_capacity(zin.entries().len());
    for entry_name in zin.entries().keys() {
        let name = entry_name.clone();
        let mut data = zin.read_entry(&name, 256 * 1024 * 1024).expect("read");
        if name == member
            && let Some(func) = f_opt.take()
        {
            data = func(data);
        }
        entries.push((name, data));
    }
    build_zip_bytes(&entries)
}

fn mutate_zip_json<F>(raw: &[u8], member: &str, f: F) -> Vec<u8>
where
    F: FnOnce(&mut serde_json::Map<String, Value>),
{
    mutate_zip_member_bytes(raw, member, |data| {
        let mut v: Value = serde_json::from_slice(&data).expect("parse json");
        if let Some(obj) = v.as_object_mut() {
            f(obj);
        }
        serde_json::to_vec_pretty(&v).expect("ser json")
    })
}

#[test]
fn wave_b_default_policy_16_files_parity() {
    let sw = solidware_root();
    if !sw.is_dir() {
        eprintln!("skipping: solidware repo not present at {}", sw.display());
        return;
    }
    let snap: Value = serde_json::from_str(
        &std::fs::read_to_string(fixture_path("python_baseline_snapshot.json"))
            .expect("read python_baseline_snapshot.json"),
    )
    .expect("parse snapshot");
    let static_map = snap["static"].as_object().expect("static object");
    assert_eq!(static_map.len(), 16, "expected 16 production 3MFs");

    let mut total_rust_ms = 0.0_f64;
    let mut total_py_ms = 0.0_f64;
    let mut mismatches = Vec::new();

    for (rel, py) in static_map {
        let full_path = sw.join(rel);
        let t0 = Instant::now();
        let rep = audit_bambu_3mf_static(&full_path, None, None, "flat_non_mating", None)
            .unwrap_or_else(|e| panic!("{rel}: static audit errored: {e}"));
        let rust_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let py_ms = py["elapsed_ms"].as_f64().unwrap_or(0.0);
        total_rust_ms += rust_ms;
        total_py_ms += py_ms;

        let py_passed = py["passed"].as_bool().unwrap();
        let py_plate_ids: Vec<i32> = py["plate_ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap() as i32)
            .collect();
        let py_object_names: Vec<String> = py["object_names"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let py_lcr_count = py["layer_range_count"].as_u64().unwrap() as usize;
        let py_lcr_heights: Vec<f64> = py["layer_range_heights"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect();
        let py_tsp = py["top_surface_pattern_passed"].as_bool().unwrap();

        if rep.passed != py_passed {
            mismatches.push(format!(
                "{rel}: passed mismatch rust={} vs py={} | rust_fails={:?}",
                rep.passed, py_passed, rep.failures
            ));
        }
        if rep.plate_ids != py_plate_ids {
            mismatches.push(format!(
                "{rel}: plate_ids mismatch rust={:?} vs py={:?}",
                rep.plate_ids, py_plate_ids
            ));
        }
        if rep.object_names != py_object_names {
            mismatches.push(format!(
                "{rel}: object_names mismatch rust={:?} vs py={:?}",
                rep.object_names, py_object_names
            ));
        }
        if rep.layer_range_count != py_lcr_count {
            mismatches.push(format!(
                "{rel}: lcr_count mismatch rust={} vs py={}",
                rep.layer_range_count, py_lcr_count
            ));
        }
        if rep.layer_range_heights != py_lcr_heights {
            mismatches.push(format!(
                "{rel}: lcr_heights mismatch rust={:?} vs py={:?}",
                rep.layer_range_heights, py_lcr_heights
            ));
        }
        if rep.top_surface_pattern_passed != py_tsp {
            mismatches.push(format!(
                "{rel}: top_surface_pattern_passed mismatch rust={} vs py={}",
                rep.top_surface_pattern_passed, py_tsp
            ));
        }
    }

    eprintln!(
        "[Wave B Default Policy 16-file] rust={total_rust_ms:.1}ms vs py={total_py_ms:.1}ms (speedup={:.2}x)",
        if total_rust_ms > 0.0 {
            total_py_ms / total_rust_ms
        } else {
            0.0
        }
    );
    assert!(
        mismatches.is_empty(),
        "Wave B default-policy mismatches ({}):\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

#[test]
fn wave_b_package_policy_16_files_full_34_family_parity() {
    let sw = solidware_root();
    if !sw.is_dir() {
        eprintln!("skipping: solidware repo not present at {}", sw.display());
        return;
    }
    let snap_path = fixture_path("python_baseline_package_static.json");
    assert!(
        snap_path.is_file(),
        "missing package static golden fixture at {}",
        snap_path.display()
    );
    let snap: Value = serde_json::from_str(&std::fs::read_to_string(&snap_path).unwrap()).unwrap();
    let pkg_map = snap.as_object().expect("map");
    assert_eq!(pkg_map.len(), 16, "expected 16 production 3MFs");

    let mut total_rust_ms = 0.0_f64;
    let mut total_py_ms = 0.0_f64;
    let mut mismatches = Vec::new();

    for (rel, py) in pkg_map {
        let pkg = py["package"].as_str().unwrap();
        let pol = make_package_audit_policy(pkg, None)
            .unwrap_or_else(|e| panic!("make_package_audit_policy({pkg}) failed: {e}"));
        let full_path = sw.join(rel);
        let t0 = Instant::now();
        let rep = audit_bambu_3mf_static(&full_path, Some(&pol), None, "flat_non_mating", None)
            .unwrap_or_else(|e| panic!("{rel}: static audit errored: {e}"));
        let rust_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let py_ms = py["elapsed_ms"].as_f64().unwrap_or(0.0);
        total_rust_ms += rust_ms;
        total_py_ms += py_ms;

        let py_passed = py["passed"].as_bool().unwrap();
        let py_fails: Vec<String> = py["failures"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        let py_codes = extract_gate_codes(&py_fails);
        let rust_codes = extract_gate_codes(&rep.failures);

        eprintln!(
            "  {rel}: rust_pass={} py_pass={} ({rust_ms:.1}ms vs {py_ms:.1}ms) rust_fails={} py_fails={} wrp={:?}/{:?} tip={:?}/{:?} dlm={:?}/{:?} ila={:?}/{:?}",
            rep.passed,
            py_passed,
            rep.failures.len(),
            py_fails.len(),
            rep.min_warping_sf,
            py["min_warping_sf"].as_f64(),
            rep.min_tipping_sf,
            py["min_tipping_sf"].as_f64(),
            rep.min_dlm_sf,
            py["min_dlm_sf"].as_f64(),
            rep.min_ila_ratio,
            py["min_ila_ratio"].as_f64(),
        );

        if rep.passed != py_passed {
            mismatches.push(format!(
                "{rel}: passed mismatch rust={} vs py={}\n  rust_fails={:#?}\n  py_fails={:#?}",
                rep.passed, py_passed, rep.failures, py_fails
            ));
        }
        if rust_codes != py_codes {
            mismatches.push(format!(
                "{rel}: gate codes mismatch rust={rust_codes:?} vs py={py_codes:?}\n  rust_fails={:#?}\n  py_fails={:#?}",
                rep.failures, py_fails
            ));
        }
        if rep.provenance_present != py["provenance_present"].as_bool().unwrap() {
            mismatches.push(format!(
                "{rel}: provenance_present rust={} vs py={}",
                rep.provenance_present,
                py["provenance_present"].as_bool().unwrap()
            ));
        }
        if rep.provenance_sha_valid != py["provenance_sha_valid"].as_bool().unwrap() {
            mismatches.push(format!(
                "{rel}: provenance_sha_valid rust={} vs py={}",
                rep.provenance_sha_valid,
                py["provenance_sha_valid"].as_bool().unwrap()
            ));
        }
        if rep.top_surface_pattern_passed != py["top_surface_pattern_passed"].as_bool().unwrap() {
            mismatches.push(format!(
                "{rel}: top_surface_pattern_passed rust={} vs py={}",
                rep.top_surface_pattern_passed,
                py["top_surface_pattern_passed"].as_bool().unwrap()
            ));
        }
        let mut rust_brim_objs = rep.brim_required_object_names.clone();
        rust_brim_objs.sort();
        let py_brim_objs: Vec<String> = py["brim_required_object_names"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_string())
            .collect();
        if rust_brim_objs != py_brim_objs {
            mismatches.push(format!(
                "{rel}: brim_required_object_names rust={rust_brim_objs:?} vs py={py_brim_objs:?}"
            ));
        }
        let mut rust_brim_exempt = rep.brim_exempt_plate_ids.clone();
        rust_brim_exempt.sort();
        let py_brim_exempt: Vec<i32> = py["brim_exempt_plate_ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap() as i32)
            .collect();
        if rust_brim_exempt != py_brim_exempt {
            mismatches.push(format!(
                "{rel}: brim_exempt_plate_ids rust={rust_brim_exempt:?} vs py={py_brim_exempt:?}"
            ));
        }
        assert_opt_f64_close(
            &format!("{rel} min_warping_sf"),
            rep.min_warping_sf,
            py["min_warping_sf"].as_f64(),
            1e-3,
        );
        assert_opt_f64_close(
            &format!("{rel} min_tipping_sf"),
            rep.min_tipping_sf,
            py["min_tipping_sf"].as_f64(),
            1e-3,
        );
        assert_opt_f64_close(
            &format!("{rel} min_dlm_sf"),
            rep.min_dlm_sf,
            py["min_dlm_sf"].as_f64(),
            1e-3,
        );
        assert_opt_f64_close(
            &format!("{rel} min_ila_ratio"),
            rep.min_ila_ratio,
            py["min_ila_ratio"].as_f64(),
            1e-3,
        );
    }

    eprintln!(
        "[Wave B Package Policy 16-file ALL-34-FAMILIES] rust={total_rust_ms:.1}ms vs py={total_py_ms:.1}ms (speedup={:.2}x)",
        if total_rust_ms > 0.0 {
            total_py_ms / total_rust_ms
        } else {
            0.0
        }
    );
    assert!(
        mismatches.is_empty(),
        "Wave B package-policy mismatches ({}):\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
}

#[test]
fn wave_b_static_bad_sample_mutants_and_fix_actions() {
    let sw = solidware_root();
    let sample = sw.join("packages/bicycle-fork-bracket/models/bicycle-fork-bracket.bambu.3mf");
    if !sample.is_file() {
        eprintln!("skipping: fixture not present");
        return;
    }
    let raw = std::fs::read(&sample).expect("read sample");
    let pol = make_package_audit_policy("bicycle-fork-bracket", None).expect("policy");

    // Baseline must pass cleanly
    let base_rep = audit_bambu_3mf_static_bytes(&sample, &raw, &pol, None, "flat_non_mating", None)
        .expect("baseline audit");
    assert!(
        base_rep.passed,
        "baseline should pass, got {:?}",
        base_rep.failures
    );

    // Mutant 1: STR-02 crossing infill pattern ("grid") -> must FAIL + emit FixAction
    let m_grid = mutate_zip_json(&raw, "Metadata/project_settings.config", |m| {
        m.insert("sparse_infill_pattern".into(), Value::String("grid".into()));
    });
    let rep_grid =
        audit_bambu_3mf_static_bytes(&sample, &m_grid, &pol, None, "flat_non_mating", None)
            .expect("audit");
    assert!(!rep_grid.passed, "grid infill mutant must fail");
    assert!(
        rep_grid
            .failures
            .iter()
            .any(|f| f.contains("STR-02") || f.contains("grid")),
        "expected STR-02, got {:?}",
        rep_grid.failures
    );

    // Mutant 2: DIM-01 non-zero xy_hole_compensation -> must FAIL with DIM-01
    let m_dim = mutate_zip_json(&raw, "Metadata/project_settings.config", |m| {
        m.insert("xy_hole_compensation".into(), Value::String("0.15".into()));
    });
    let rep_dim =
        audit_bambu_3mf_static_bytes(&sample, &m_dim, &pol, None, "flat_non_mating", None)
            .expect("audit");
    assert!(!rep_dim.passed);
    assert!(
        rep_dim.failures.iter().any(|f| f.contains("DIM-01")),
        "expected DIM-01, got {:?}",
        rep_dim.failures
    );

    // Mutant 3: SPD-01 bridge_speed > 10 mm/s -> must FAIL with SPD-01
    let m_spd = mutate_zip_json(&raw, "Metadata/project_settings.config", |m| {
        m.insert("bridge_speed".into(), Value::String("35".into()));
    });
    let rep_spd =
        audit_bambu_3mf_static_bytes(&sample, &m_spd, &pol, None, "flat_non_mating", None)
            .expect("audit");
    assert!(!rep_spd.passed);
    assert!(
        rep_spd.failures.iter().any(|f| f.contains("SPD-01")),
        "expected SPD-01, got {:?}",
        rep_spd.failures
    );

    // Mutant 4: BYOBJ-02 by object + prime tower -> must FAIL with BYOBJ-02
    let m_byobj = mutate_zip_json(&raw, "Metadata/project_settings.config", |m| {
        m.insert("print_sequence".into(), Value::String("by object".into()));
        m.insert("enable_prime_tower".into(), Value::String("1".into()));
    });
    let rep_byobj =
        audit_bambu_3mf_static_bytes(&sample, &m_byobj, &pol, None, "flat_non_mating", None)
            .expect("audit");
    assert!(!rep_byobj.passed);
    assert!(
        rep_byobj.failures.iter().any(|f| f.contains("BYOBJ-02")),
        "expected BYOBJ-02, got {:?}",
        rep_byobj.failures
    );
    let fixes_byobj = build_fix_actions(&rep_byobj.failures, &[]);
    assert!(
        fixes_byobj.iter().any(|a| a.gate_id == "BYOBJ-02"),
        "FixAction must be emitted for BYOBJ-02 failure, got {fixes_byobj:?}"
    );

    // Mutant 5: EFC-01 elephant_foot_compensation > 0.25 -> must FAIL
    let m_efc = mutate_zip_json(&raw, "Metadata/project_settings.config", |m| {
        m.insert(
            "elefant_foot_compensation".into(),
            Value::String("0.50".into()),
        );
    });
    let rep_efc =
        audit_bambu_3mf_static_bytes(&sample, &m_efc, &pol, None, "flat_non_mating", None)
            .expect("audit");
    assert!(!rep_efc.passed);
    assert!(
        rep_efc
            .failures
            .iter()
            .any(|f| f.contains("EFC-01") || f.contains("象脚")),
        "expected EFC-01, got {:?}",
        rep_efc.failures
    );

    // Mutant 6: SCARF-CF-01 seam_slope_steps < 10 -> must FAIL
    let m_sc = mutate_zip_json(&raw, "Metadata/project_settings.config", |m| {
        m.insert("seam_slope_steps".into(), Value::String("4".into()));
    });
    let rep_sc = audit_bambu_3mf_static_bytes(&sample, &m_sc, &pol, None, "flat_non_mating", None)
        .expect("audit");
    assert!(!rep_sc.passed);
    assert!(
        rep_sc
            .failures
            .iter()
            .any(|f| f.contains("seam_slope_steps") || f.contains("SC-09") || f.contains("SC-03")),
        "expected seam_slope_steps / SC-09, got {:?}",
        rep_sc.failures
    );

    // Mutant 7: TSP-RT-01 invalid top_surface_pattern -> must FAIL
    let m_tsp = mutate_zip_json(&raw, "Metadata/project_settings.config", |m| {
        m.insert(
            "top_surface_pattern".into(),
            Value::String("hilbertcurve".into()),
        );
    });
    let rep_tsp =
        audit_bambu_3mf_static_bytes(&sample, &m_tsp, &pol, None, "flat_non_mating", None)
            .expect("audit");
    assert!(!rep_tsp.passed);
    assert!(
        rep_tsp.failures.iter().any(|f| f.contains("TSP-RT")),
        "expected TSP-RT, got {:?}",
        rep_tsp.failures
    );

    // Mutant 8: BSP-01 invalid bottom_surface_pattern -> must FAIL
    let m_bsp = mutate_zip_json(&raw, "Metadata/project_settings.config", |m| {
        m.insert(
            "bottom_surface_pattern".into(),
            Value::String("archimedeanchords".into()),
        );
    });
    let rep_bsp =
        audit_bambu_3mf_static_bytes(&sample, &m_bsp, &pol, None, "flat_non_mating", None)
            .expect("audit");
    assert!(!rep_bsp.passed);
    assert!(
        rep_bsp.failures.iter().any(|f| f.contains("BSP-")),
        "expected BSP, got {:?}",
        rep_bsp.failures
    );

    // Mutant 9: IRN-01 unauthorized ironing on PETG-CF -> must FAIL
    let m_irn = mutate_zip_json(&raw, "Metadata/project_settings.config", |m| {
        m.insert("ironing_type".into(), Value::String("top".into()));
    });
    let rep_irn =
        audit_bambu_3mf_static_bytes(&sample, &m_irn, &pol, None, "flat_non_mating", None)
            .expect("audit");
    assert!(!rep_irn.passed);
    assert!(
        rep_irn
            .failures
            .iter()
            .any(|f| f.contains("IRN-") || f.contains("SRF-03")),
        "expected IRN/SRF-03, got {:?}",
        rep_irn.failures
    );

    // Mutant 10: PRV-04 tampered provenance SHA-256 -> must FAIL with PRV-04
    let m_prv = mutate_zip_member_bytes(&raw, "Metadata/hardware_kit_provenance.json", |bytes| {
        if let Ok(mut v) = serde_json::from_slice::<Value>(&bytes) {
            if let Some(obj) = v.as_object_mut()
                && let Some(shas) = obj.get_mut("model_sha256").and_then(|x| x.as_object_mut())
            {
                for (_, val) in shas.iter_mut() {
                    *val = Value::String("0".repeat(64));
                }
            }
            serde_json::to_vec_pretty(&v).unwrap()
        } else {
            bytes
        }
    });
    let rep_prv =
        audit_bambu_3mf_static_bytes(&sample, &m_prv, &pol, None, "flat_non_mating", None)
            .expect("audit");
    assert!(!rep_prv.passed);
    assert!(
        rep_prv.failures.iter().any(|f| f.contains("PRV-04")),
        "expected PRV-04, got {:?}",
        rep_prv.failures
    );

    // Mutant 11: Production profile default sanity
    let prod = make_bambu_audit_policy(AuditProfile::Production);
    let draft = make_bambu_audit_policy(AuditProfile::Draft);
    assert!(prod.enforce_panoramic_gates);
    assert!(!draft.enforce_panoramic_gates);
    assert!(BambuAuditPolicy::default().enforce_3mf_interop);
}
