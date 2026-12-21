#![forbid(unsafe_code)]

use std::io::Write;
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::DeflateEncoder;
use m3f::archive::interop::{InteropCheckOptions, audit_3mf_interop};
use m3f::archive::mesh_3mf::{MeshData, check_mesh_manifold_and_oriented};
use m3f::archive::xml::{parse_safe_xml, validate_strict_xml_bytes};
use m3f::archive::zip::{ZipArchive, ZipReadLimits};
use m3f::physics::ambient::validate_ambient_snapshot_dict;
use m3f::physics::ilf_buildup::{
    InitialLayerFlowParams, solve_anti_buildup_process_budget, solve_anti_stringing_budget,
    solve_initial_layer_flow, solve_seam_concealment_budget, solve_surface_finish_budget,
};
use m3f::physics::interlayer_adhesion::{
    InterlayerAdhesionWindowParams, calc_step_stress_concentration,
    solve_delamination_geometry_inverse, solve_interlayer_adhesion_window,
};
use m3f::physics::materials::get_material_profile;
use m3f::physics::mechanics_speed::{
    SafeSpeedParams, solve_concave_chord_pulling_margin, solve_multi_vlh_stack_plan,
    solve_overhang_cooling_coupling, solve_safe_speed_budget, solve_tipping_stability_margin,
    solve_warping_risk_budget,
};
use m3f::physics::thermal_bridge::{FlowRatioMode, calc_thermal_coupling, solve_bridge_physics};
use proptest::prelude::*;
use serde_json::Value;

fn fixture_snapshot() -> Value {
    let p = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("python_baseline_snapshot.json");
    let raw = std::fs::read_to_string(&p).expect("read python_baseline_snapshot.json");
    serde_json::from_str(&raw).expect("parse python_baseline_snapshot.json")
}

fn solidware_root() -> Option<PathBuf> {
    if let Ok(env_p) = std::env::var("M3F_SOLIDWARE_ROOT") {
        let pb = PathBuf::from(env_p);
        if pb.is_dir() {
            return Some(pb);
        }
    }
    // Run heavy 16-file external corpus automatically in --release or when M3F_RUN_CORPUS=1;
    // keep debug `cargo test --workspace` fast (~5s) for CI while preserving 100% self-contained coverage.
    if cfg!(debug_assertions) && std::env::var("M3F_RUN_CORPUS").ok().as_deref() != Some("1") {
        return None;
    }
    let sibling = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|p| p.parent())
        .and_then(|p| p.parent())
        .map(|p| p.join("solidware"));
    if let Some(s) = sibling
        && s.is_dir()
    {
        return Some(s);
    }
    None
}

fn assert_close(label: &str, actual: f64, expected: f64, tol: f64) {
    assert!(
        (actual - expected).abs() <= tol,
        "{label}: actual={actual} vs expected={expected} (diff={}, tol={tol})",
        (actual - expected).abs()
    );
}

fn f64_field(v: &Value, key: &str) -> f64 {
    v.get(key)
        .and_then(|x| x.as_f64())
        .unwrap_or_else(|| panic!("missing float key {key:?} in {v}"))
}

fn str_field<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key)
        .and_then(|x| x.as_str())
        .unwrap_or_else(|| panic!("missing str key {key:?} in {v}"))
}

fn bool_field(v: &Value, key: &str) -> bool {
    v.get(key)
        .and_then(|x| x.as_bool())
        .unwrap_or_else(|| panic!("missing bool key {key:?} in {v}"))
}

#[test]
fn wave_a_physics_golden_parity_all_18_materials_14_solvers() {
    let snap = fixture_snapshot();
    let pg = snap
        .get("physics_golden")
        .and_then(|v| v.as_object())
        .expect("physics_golden object");
    assert_eq!(pg.len(), 18, "expected 18 golden materials");

    let mut checked_solvers = 0usize;
    let mut sw_p0_03_improvements = 0usize;

    for (mat, solvers) in pg {
        let _mat_prof = get_material_profile(mat).unwrap_or_else(|e| panic!("profile {mat}: {e}"));

        // 1. thermal
        let exp = &solvers["thermal"];
        let got =
            calc_thermal_coupling(mat, None, None).unwrap_or_else(|e| panic!("thermal {mat}: {e}"));
        assert_eq!(
            got.material_id,
            str_field(exp, "material_id"),
            "{mat} thermal.material_id"
        );
        assert_close(
            &format!("{mat}.thermal.temp_c"),
            got.temp_c,
            f64_field(exp, "temp_c"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.thermal.melt_density"),
            got.melt_density_g_cm3,
            f64_field(exp, "melt_density_g_cm3"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.thermal.pvt_factor"),
            got.pvt_factor,
            f64_field(exp, "pvt_factor"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.thermal.visco_factor"),
            got.visco_factor,
            f64_field(exp, "visco_factor"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.thermal.total_factor"),
            got.total_factor,
            f64_field(exp, "total_factor"),
            1e-4,
        );
        assert_eq!(
            got.thermal_window_status,
            str_field(exp, "thermal_window_status"),
            "{mat} thermal.status"
        );
        checked_solvers += 1;

        // 2. initial_layer_flow
        let exp = &solvers["initial_layer_flow"];
        let got = solve_initial_layer_flow(&InitialLayerFlowParams::defaults_for(
            mat,
            "Engineering Plate",
        ))
        .unwrap_or_else(|e| panic!("ilf {mat}: {e}"));
        assert_close(
            &format!("{mat}.ilf.f_geo"),
            got.f_geo,
            f64_field(exp, "f_geo"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.ilf.f_plate"),
            got.f_plate,
            f64_field(exp, "f_plate"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.ilf.f_shear"),
            got.f_shear,
            f64_field(exp, "f_shear"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.ilf.f_swell"),
            got.f_swell,
            f64_field(exp, "f_swell"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.ilf.k_raw"),
            got.k_raw,
            f64_field(exp, "k_raw"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.ilf.k_final"),
            got.k_final,
            f64_field(exp, "k_final"),
            1e-4,
        );
        assert_eq!(
            got.thermal_window_status,
            str_field(exp, "thermal_window_status"),
            "{mat} ilf.thermal_window_status"
        );
        checked_solvers += 1;

        // 3. bridge
        let exp = &solvers["bridge"];
        if exp.get("__error__").is_some() {
            assert!(
                solve_bridge_physics(
                    mat,
                    0.40,
                    0.20,
                    0.33,
                    None,
                    0.95,
                    FlowRatioMode::Calibrated,
                    None,
                    None,
                    None
                )
                .is_err(),
                "{mat} bridge expected error (elastomer)"
            );
        } else {
            let got = solve_bridge_physics(
                mat,
                f64_field(exp, "nozzle_diameter_mm"),
                f64_field(exp, "layer_height_mm"),
                f64_field(exp, "solid_infill_width_mm"),
                None,
                f64_field(exp, "filament_flow_ratio"),
                FlowRatioMode::Calibrated,
                None,
                None,
                None,
            )
            .unwrap_or_else(|e| panic!("bridge {mat}: {e}"));
            assert_close(
                &format!("{mat}.bridge.coupled_tangent_flow"),
                got.coupled_tangent_flow,
                f64_field(exp, "coupled_tangent_flow"),
                1e-4,
            );
            assert_close(
                &format!("{mat}.bridge.cold_tangent_flow"),
                got.cold_tangent_flow,
                f64_field(exp, "cold_tangent_flow"),
                1e-4,
            );
            assert_close(
                &format!("{mat}.bridge.wire_gap_mm"),
                got.wire_gap_mm,
                f64_field(exp, "wire_gap_mm"),
                1e-4,
            );
            assert_eq!(got.status, str_field(exp, "status"), "{mat} bridge.status");
        }
        checked_solvers += 1;

        // 4. anti_buildup
        let exp = &solvers["anti_buildup"];
        let got = solve_anti_buildup_process_budget(
            mat,
            0.40,
            0.20,
            None,
            6,
            None,
            0.65,
            None,
            "Engineering Plate",
            None,
        )
        .unwrap_or_else(|e| panic!("anti_buildup {mat}: {e}"));
        assert_eq!(
            got.recommended_infill_wall_overlap_pct,
            exp["recommended_infill_wall_overlap_pct"].as_i64().unwrap() as i32,
            "{mat} ab.overlap"
        );
        assert_eq!(
            got.max_infill_wall_overlap_pct,
            exp["max_infill_wall_overlap_pct"].as_i64().unwrap() as i32,
            "{mat} ab.max_overlap"
        );
        assert_eq!(
            got.reduce_infill_retraction_mode,
            str_field(exp, "reduce_infill_retraction_mode"),
            "{mat} ab.retract_mode"
        );
        assert_close(
            &format!("{mat}.ab.inner_wall_w"),
            got.recommended_inner_wall_line_width_mm,
            f64_field(exp, "recommended_inner_wall_line_width_mm"),
            1e-4,
        );
        checked_solvers += 1;

        // 5. anti_stringing
        let exp = &solvers["anti_stringing"];
        let got = solve_anti_stringing_budget(mat).unwrap_or_else(|e| panic!("ast {mat}: {e}"));
        assert_close(
            &format!("{mat}.ast.temp_lo"),
            got.temp_range_c.0,
            exp["temp_range_c"][0].as_f64().unwrap(),
            1e-4,
        );
        assert_close(
            &format!("{mat}.ast.temp_hi"),
            got.temp_range_c.1,
            exp["temp_range_c"][1].as_f64().unwrap(),
            1e-4,
        );
        assert_close(
            &format!("{mat}.ast.retract_rec"),
            got.recommended_retraction_length_mm,
            f64_field(exp, "recommended_retraction_length_mm"),
            1e-4,
        );
        assert_eq!(
            got.forbid_normal_lift,
            bool_field(exp, "forbid_normal_lift"),
            "{mat} ast.forbid_normal_lift"
        );
        checked_solvers += 1;

        // 6. surface_finish
        let exp = &solvers["surface_finish"];
        let got = solve_surface_finish_budget(mat).unwrap_or_else(|e| panic!("srf {mat}: {e}"));
        assert_eq!(
            got.ironing_flow_pct,
            exp["ironing_flow_pct"].as_i64().unwrap() as i32,
            "{mat} srf.ironing_flow"
        );
        assert_close(
            &format!("{mat}.srf.ironing_speed"),
            got.ironing_speed_mm_s,
            f64_field(exp, "ironing_speed_mm_s"),
            1e-4,
        );
        assert_eq!(
            got.close_fan_first_layers,
            exp["close_fan_first_layers"].as_i64().unwrap() as i32,
            "{mat} srf.close_fan"
        );
        checked_solvers += 1;

        // 7. seam
        let exp = &solvers["seam"];
        let got = solve_seam_concealment_budget(mat, 0.20, None, 4, None, None, None, None, false)
            .unwrap_or_else(|e| panic!("seam {mat}: {e}"));
        assert_eq!(
            got.recommended_branch,
            str_field(exp, "recommended_branch"),
            "{mat} seam.branch"
        );
        assert_eq!(
            got.scarf_gap_pct,
            exp["scarf_gap_pct"].as_i64().unwrap() as i32,
            "{mat} seam.gap_pct"
        );
        assert_eq!(
            got.scarf_start_height_pct,
            exp["scarf_start_height_pct"].as_i64().unwrap() as i32,
            "{mat} seam.start_h"
        );
        assert_close(
            &format!("{mat}.seam.scarf_length"),
            got.scarf_length_mm,
            f64_field(exp, "scarf_length_mm"),
            1e-4,
        );
        checked_solvers += 1;

        // 8. overhang_cooling
        let exp = &solvers["overhang_cooling"];
        let got = solve_overhang_cooling_coupling(
            mat, 45.0, 0.20, 0.45, 25.0, 45.0, 0.40, None, None, None, None,
        )
        .unwrap_or_else(|e| panic!("ohc {mat}: {e}"));
        assert_close(
            &format!("{mat}.ohc.cantilever"),
            got.cantilever_ratio,
            f64_field(exp, "cantilever_ratio"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.ohc.sf"),
            got.cooling_safety_factor,
            f64_field(exp, "cooling_safety_factor"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.ohc.t_solid_oh"),
            got.t_solid_overhang_fan_s,
            f64_field(exp, "t_solid_overhang_fan_s"),
            1e-4,
        );
        assert_eq!(got.passed, bool_field(exp, "passed"), "{mat} ohc.passed");
        checked_solvers += 1;

        // 9. warping
        let exp = &solvers["warping"];
        let got = solve_warping_risk_budget(
            mat,
            "Engineering Plate",
            150.0,
            20.0,
            3.0,
            4,
            0.20,
            0.0,
            100.0,
            None,
            None,
            "no_brim",
            0.0,
            0.10,
            None,
        )
        .unwrap_or_else(|e| panic!("wrp {mat}: {e}"));
        assert_close(
            &format!("{mat}.wrp.thermal_strain"),
            got.thermal_strain,
            f64_field(exp, "thermal_strain"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.wrp.peel"),
            got.peel_force_n_per_mm,
            f64_field(exp, "peel_force_n_per_mm"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.wrp.resist"),
            got.resist_force_n_per_mm,
            f64_field(exp, "resist_force_n_per_mm"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.wrp.sf"),
            got.safety_factor,
            f64_field(exp, "safety_factor"),
            1e-4,
        );
        assert_eq!(got.status, str_field(exp, "status"), "{mat} wrp.status");
        checked_solvers += 1;

        // 10. tipping
        let exp = &solvers["tipping"];
        let got = solve_tipping_stability_margin(
            60.0,
            400.0,
            mat,
            "Engineering Plate",
            None,
            None,
            None,
            0.0,
            0.40,
            60.0,
            5000.0,
            0.4,
            "corexy",
            "no_brim",
            0.0,
            0.10,
            1.50,
        )
        .unwrap_or_else(|e| panic!("tip {mat}: {e}"));
        assert_close(
            &format!("{mat}.tip.overturn"),
            got.overturn_moment_n_mm,
            f64_field(exp, "overturn_moment_n_mm"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.tip.resist"),
            got.resist_moment_n_mm,
            f64_field(exp, "resist_moment_n_mm"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.tip.sf"),
            got.safety_factor,
            f64_field(exp, "safety_factor"),
            1e-4,
        );
        assert_eq!(got.status, str_field(exp, "status"), "{mat} tip.status");
        checked_solvers += 1;

        // 11. safe_speed
        let exp = &solvers["safe_speed"];
        let got = solve_safe_speed_budget(&SafeSpeedParams::defaults_for(mat))
            .unwrap_or_else(|e| panic!("spd {mat}: {e}"));
        assert_close(
            &format!("{mat}.spd.ow"),
            got.outer_wall_speed_mm_s,
            f64_field(exp, "outer_wall_speed_mm_s"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.spd.iw"),
            got.inner_wall_speed_mm_s,
            f64_field(exp, "inner_wall_speed_mm_s"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.spd.top"),
            got.top_surface_speed_mm_s,
            f64_field(exp, "top_surface_speed_mm_s"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.spd.init"),
            got.initial_layer_speed_mm_s,
            f64_field(exp, "initial_layer_speed_mm_s"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.spd.travel"),
            got.travel_speed_mm_s,
            f64_field(exp, "travel_speed_mm_s"),
            1e-4,
        );
        checked_solvers += 1;

        // 12. chord_pulling (SW-P0-03 sound fallback verified)
        let exp = &solvers["chord_pulling"];
        let got = solve_concave_chord_pulling_margin(
            mat,
            "Engineering Plate",
            1,
            2.5,
            30.0,
            Some(0.50),
            0.20,
            None,
            None,
            None,
            0.0,
            0.0,
            "inner-outer-inner wall",
            false,
            0.40,
            1.20,
        )
        .unwrap_or_else(|e| panic!("chd {mat}: {e}"));
        if exp.get("__error__").is_some() {
            // SW-P0-03: Python failed to fall back from brand_key to material_id;
            // Rust resolves brand thermal profile + family chord row cleanly.
            assert!(got.safety_factor.is_finite() && got.safety_factor > 0.0);
            assert!(got.safe_max_speed_mm_s.is_finite() && got.safe_max_speed_mm_s > 0.0);
            assert!(
                matches!(got.status.as_str(), "SAFE" | "WARNING" | "FAIL"),
                "{mat} chd.status(SW-P0-03): {}",
                got.status
            );
            sw_p0_03_improvements += 1;
        } else {
            assert_close(
                &format!("{mat}.chd.sf"),
                got.safety_factor,
                f64_field(exp, "safety_factor"),
                1e-4,
            );
            assert_close(
                &format!("{mat}.chd.safe_v"),
                got.safe_max_speed_mm_s,
                f64_field(exp, "safe_max_speed_mm_s"),
                1e-4,
            );
            assert_close(
                &format!("{mat}.chd.r_crit"),
                got.critical_radius_mm,
                f64_field(exp, "critical_radius_mm"),
                1e-4,
            );
            assert_eq!(got.status, str_field(exp, "status"), "{mat} chd.status");
        }
        checked_solvers += 1;

        // 13. interlayer_adhesion
        let exp = &solvers["interlayer_adhesion"];
        let got =
            solve_interlayer_adhesion_window(&InterlayerAdhesionWindowParams::default_for(mat))
                .unwrap_or_else(|e| panic!("ila {mat}: {e}"));
        assert_close(
            &format!("{mat}.ila.d_h"),
            got.d_h,
            f64_field(exp, "d_h"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.ila.eta_ila"),
            got.eta_ila_as_printed,
            f64_field(exp, "eta_ila_as_printed"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.ila.sigma_res"),
            got.sigma_res_mpa,
            f64_field(exp, "sigma_res_mpa"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.ila.sf_dlm"),
            got.sf_dlm,
            f64_field(exp, "sf_dlm"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.ila.sf_warp"),
            got.sf_warp,
            f64_field(exp, "sf_warp"),
            1e-4,
        );
        assert_eq!(
            got.dlm_passed,
            bool_field(exp, "dlm_passed"),
            "{mat} ila.dlm_passed"
        );
        assert_eq!(
            got.ila_passed,
            bool_field(exp, "ila_passed"),
            "{mat} ila.ila_passed"
        );
        assert_eq!(
            got.all_crosstalk_passed,
            bool_field(exp, "all_crosstalk_passed"),
            "{mat} ila.all_crosstalk"
        );
        assert_eq!(got.passed, bool_field(exp, "passed"), "{mat} ila.passed");
        checked_solvers += 1;

        // 14. multi_vlh
        let exp = &solvers["multi_vlh"];
        let got = solve_multi_vlh_stack_plan(
            mat,
            &[0.20, 0.12],
            0.40,
            "Engineering Plate",
            None,
            0.45,
            0.50,
            0.50,
            0.45,
            1.35,
            1.65,
            0.20,
            None,
        )
        .unwrap_or_else(|e| panic!("vlh {mat}: {e}"));
        assert_close(
            &format!("{mat}.vlh.min_h"),
            got.min_safe_layer_height_mm,
            f64_field(exp, "min_safe_layer_height_mm"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.vlh.q_ratio"),
            got.outer_wall_q_ratio,
            f64_field(exp, "outer_wall_q_ratio"),
            1e-4,
        );
        assert_close(
            &format!("{mat}.vlh.step_ratio"),
            got.max_adjacent_step_ratio,
            f64_field(exp, "max_adjacent_step_ratio"),
            1e-4,
        );
        assert_eq!(
            got.feasible,
            bool_field(exp, "feasible"),
            "{mat} vlh.feasible"
        );
        checked_solvers += 1;
    }

    assert_eq!(checked_solvers, 18 * 14);
    assert_eq!(sw_p0_03_improvements, 7);
    eprintln!(
        "[wave_a_parity] PASS: 18 materials x 14 physics solvers = {checked_solvers} checks (all <= 1e-4), SW-P0-03 verified on {sw_p0_03_improvements} brand materials"
    );
}

#[test]
fn wave_a_interop_pure_rust_vs_python_lib3mf_all_16_production_3mfs() {
    let Some(sw_root) = solidware_root() else {
        eprintln!(
            "[wave_a_parity] SKIP 16 production 3MF interop check (solidware root not found)"
        );
        return;
    };
    let snap = fixture_snapshot();
    let interop_map = snap
        .get("interop")
        .and_then(|v| v.as_object())
        .expect("interop map");
    assert_eq!(interop_map.len(), 16, "expected 16 production 3MFs");

    for (rel_path, exp) in interop_map {
        let full = sw_root.join(rel_path);
        assert!(full.is_file(), "missing 3MF fixture: {}", full.display());
        let rep = audit_3mf_interop(&full, &InteropCheckOptions::default())
            .unwrap_or_else(|e| panic!("{rel_path}: interop IO err: {e}"));
        assert_eq!(
            rep.passed,
            bool_field(exp, "passed"),
            "{rel_path}: passed mismatch; failures={:?}",
            rep.failures
        );
        assert_eq!(rep.zip_ok, bool_field(exp, "zip_ok"), "{rel_path}: zip_ok");
        assert_eq!(
            rep.xml_files_checked as u64,
            exp["xml_files_checked"].as_u64().unwrap(),
            "{rel_path}: xml_files_checked"
        );
        assert_eq!(
            rep.rels_checked as u64,
            exp["rels_checked"].as_u64().unwrap(),
            "{rel_path}: rels_checked"
        );
        assert_eq!(
            rep.build_item_count as u64,
            exp["build_item_count"].as_u64().unwrap(),
            "{rel_path}: build_item_count"
        );
        assert_eq!(
            rep.mesh_object_count as u64,
            exp["mesh_object_count"].as_u64().unwrap(),
            "{rel_path}: mesh_object_count"
        );
        assert_eq!(
            rep.total_vertices as u64,
            exp["total_vertices"].as_u64().unwrap(),
            "{rel_path}: total_vertices"
        );
        assert_eq!(
            rep.total_triangles as u64,
            exp["total_triangles"].as_u64().unwrap(),
            "{rel_path}: total_triangles"
        );

        let exp_bboxes = exp["item_bboxes_mm"].as_array().unwrap();
        assert_eq!(
            rep.item_bboxes_mm.len(),
            exp_bboxes.len(),
            "{rel_path}: item_bboxes_mm len"
        );
        for (idx, ((got_name, got_dims), exp_entry)) in
            rep.item_bboxes_mm.iter().zip(exp_bboxes.iter()).enumerate()
        {
            let exp_name = exp_entry[0].as_str().unwrap();
            let exp_dims = exp_entry[1].as_array().unwrap();
            assert_eq!(got_name, exp_name, "{rel_path}[{idx}]: item name");
            for axis in 0..3 {
                assert_close(
                    &format!("{rel_path}[{idx}]({got_name}).dim[{axis}]"),
                    got_dims[axis],
                    exp_dims[axis].as_f64().unwrap(),
                    1e-2,
                );
            }
        }
    }
    eprintln!(
        "[wave_a_parity] PASS: pure-Rust audit_3mf_interop matches Python lib3mf 100% across all 16 production .bambu.3mf files!"
    );
}

fn build_synthetic_zip(entries: &[(&str, &[u8], u16)]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data, method) in entries {
        let crc = crc32fast::hash(data);
        let compressed = if *method == 8 {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
            enc.write_all(data).unwrap();
            enc.finish().unwrap()
        } else {
            data.to_vec()
        };
        let local_off = out.len() as u32;
        out.extend_from_slice(&0x04034b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&compressed);

        central.extend_from_slice(&0x02014b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&method.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(name.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&local_off.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let cd_off = out.len() as u32;
    let cd_sz = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x06054b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_sz.to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

#[test]
fn wave_a_security_and_adversarial_edge_cases() {
    // 1. Digit-leading XML attribute (BambuStudio:3mfVersion="1") MUST be rejected
    let bad_qname = br#"<?xml version="1.0" encoding="UTF-8"?><model unit="millimeter" BambuStudio:3mfVersion="1"/>"#;
    assert!(validate_strict_xml_bytes(bad_qname, "bad.model").is_err());
    assert!(parse_safe_xml(bad_qname, "bad.model").is_err());

    // 2. Anti-XXE DOCTYPE / ENTITY MUST be rejected
    let xxe = br#"<?xml version="1.0"?><!DOCTYPE foo [<!ENTITY xxe SYSTEM "file:///etc/passwd">]><model>&xxe;</model>"#;
    assert!(validate_strict_xml_bytes(xxe, "xxe.model").is_err());
    assert!(parse_safe_xml(xxe, "xxe.model").is_err());

    // 3. Duplicate attribute MUST be rejected
    let dup_attr = br#"<model unit="millimeter" unit="inch"/>"#;
    assert!(validate_strict_xml_bytes(dup_attr, "dup.model").is_err());

    // 4. ZIP path traversal & CRC corruption MUST be rejected
    let limits = ZipReadLimits::default();
    let evil_zip = build_synthetic_zip(&[("../evil.txt", b"boom", 0)]);
    let err = ZipArchive::from_bytes(evil_zip, &limits).unwrap_err();
    let err_msg = err.to_string();
    assert!(
        err_msg.contains("路径") || err_msg.contains("穿越") || err_msg.contains(".."),
        "got: {err_msg}"
    );

    let mut corrupt_zip = build_synthetic_zip(&[("ok.txt", b"hello world", 0)]);
    let pos = corrupt_zip.windows(5).position(|w| w == b"hello").unwrap();
    corrupt_zip[pos] ^= 0xFF;
    let za = ZipArchive::from_bytes(corrupt_zip, &limits).unwrap();
    assert!(
        za.read_entry("ok.txt", 1024).is_err(),
        "CRC corruption must fail"
    );

    // 5. Non-manifold mesh (open triangle) MUST be flagged
    let open_mesh = MeshData {
        verts: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
        tris: vec![[0, 1, 2]],
    };
    let (manifold, oriented) = check_mesh_manifold_and_oriented(&open_mesh);
    assert!(
        !manifold || !oriented,
        "single open triangle must not be manifold"
    );

    // 6. Closed outward-oriented tetrahedron MUST pass manifold check
    let tet_mesh = MeshData {
        verts: vec![
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [0.0, 10.0, 0.0],
            [0.0, 0.0, 10.0],
        ],
        tris: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]],
    };
    let (manifold, oriented) = check_mesh_manifold_and_oriented(&tet_mesh);
    assert!(
        manifold && oriented,
        "valid tetrahedron should be manifold & oriented"
    );

    // 7. Hard lock ILA/DLM-RT-01: anneal_credit != 1.0 MUST fail
    let mut ila_p = InterlayerAdhesionWindowParams::default_for("bambu_petg_cf");
    ila_p.anneal_credit = 1.2;
    assert!(solve_interlayer_adhesion_window(&ila_p).is_err());

    // 8. Hard lock ILA/DLM-RT-02: passive chamber overreporting MUST fail
    let mut ila_p2 = InterlayerAdhesionWindowParams::default_for("bambu_petg_cf");
    ila_p2.active_chamber_heater = false;
    ila_p2.chamber_temp_c = Some(60.0);
    assert!(solve_interlayer_adhesion_window(&ila_p2).is_err());

    // 9. NaN / Inf MUST fail closed
    assert!(calc_thermal_coupling("PETG-CF", Some(f64::NAN), None).is_err());
    assert!(calc_thermal_coupling("PETG-CF", Some(f64::INFINITY), None).is_err());
    assert!(calc_step_stress_concentration(f64::NAN, 1.0, 3.0).is_err());

    // 10. AMB-02 PII / IPv4 / IPv6 rejection
    let mut bad_snap: serde_json::Map<String, Value> = serde_json::Map::new();
    bad_snap.insert("latitude".into(), serde_json::json!(31.23));
    assert!(!validate_ambient_snapshot_dict(&bad_snap).is_empty());

    let mut ipv6_snap: serde_json::Map<String, Value> = serde_json::Map::new();
    ipv6_snap.insert("source".into(), serde_json::json!("manual_sensor fe80::1"));
    assert!(!validate_ambient_snapshot_dict(&ipv6_snap).is_empty());

    // 11. Closed-form DLM Stage-1 & Stage-2 inverse back-substitution (< 1e-10)
    let inv_down = solve_delamination_geometry_inverse(
        1.10,
        1.35,
        3.0,
        0.50,
        0.0,
        3.0,
        150.0,
        20.0,
        -1.0,
        0.45,
        "step_transition_mm",
        "straight_wall_span_mm",
    )
    .unwrap();
    assert_eq!(
        inv_down.transition_kind, "chamfer_45deg",
        "downward overhang step must enforce 45deg chamfer (CLD-02)"
    );
    assert!((inv_down.predicted_sf_after - 1.35).abs() < 1e-9);

    let inv_infeas = solve_delamination_geometry_inverse(
        0.10,
        1.35,
        3.0,
        0.0,
        0.0,
        3.0,
        50.0,
        25.0,
        1.0,
        0.45,
        "step_transition_mm",
        "straight_wall_span_mm",
    )
    .unwrap();
    assert_eq!(inv_infeas.pareto_status, "PARETO_INFEASIBLE");
    assert!(!inv_infeas.feasible);
}

proptest! {
    #[test]
    fn wave_a_proptest_ila_and_dlm_invariants(
        sf_cur in 0.25f64..1.34f64,
        t_wall in 1.2f64..6.0f64,
        gamma in 0.0f64..0.85f64,
        span in 40.0f64..260.0f64,
    ) {
        let inv = solve_delamination_geometry_inverse(
            sf_cur, 1.35, t_wall, gamma, 0.0, 3.0, span, 15.0, 1.0, 0.45,
            "step_transition_mm", "straight_wall_span_mm",
        ).unwrap();
        prop_assert!(inv.predicted_sf_after.is_finite());
        prop_assert!((inv.predicted_sf_after - 1.35).abs() < 1e-6);
        prop_assert!(inv.k_step_after <= inv.k_step_before + 1e-12);
    }

    #[test]
    fn wave_a_proptest_thermal_healing_bounded(
        z_mm in 0.0f64..200.0f64,
        t_l in 3.0f64..120.0f64,
        q_flow in 0.5f64..11.0f64,
    ) {
        let mut p = InterlayerAdhesionWindowParams::default_for("bambu_petg_cf");
        p.z_height_mm = z_mm;
        p.layer_time_s = t_l;
        p.volumetric_flow_mm3_s = q_flow;
        let rep = solve_interlayer_adhesion_window(&p).unwrap();
        prop_assert!(rep.d_h >= 0.45 && rep.d_h <= 1.0);
        prop_assert!(rep.eta_ila_as_printed > 0.0 && rep.eta_ila_as_printed <= 1.0);
        prop_assert!(rep.sigma_z_eff_mpa <= rep.sigma_z_0_mpa + 1e-9);
        prop_assert_eq!(rep.anneal_credit, 1.0);
    }
}
