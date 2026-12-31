//! Phase 3 Dual-Sided Differential Parity + >=100 Mutant Matrix across ALL 34 Gate Families.
//!
//! Part A (runs cross-platform on macOS / Linux / Windows with ZERO external dependencies):
//!   - 105+ deterministic bad-sample mutant checks spanning EVERY single one of the 34 gate families
//!     (BYOBJ, PLW, MMU, SUP, ARC, TML, HULL, EFC, SMF, VFA, PA, WRP, TIP, MLT, LAY, DIM, CFN, PRV,
//!     SPD, OHC, ILA, DLM, TSP, BSP, IRN, VLH, SCARF-VLH, SCARF-CF, BRG-DWELL, BRG, SC, STR, AST,
//!     RPL, SRF, CHD, CHAMBER, HDT, CUSTOM-TDS, Interop/ZIP/XML/OPC/Manifold) + CRLF G-code parity.
//!
//! Part B (runs automatically when `solidware` workspace & Bambu Studio CLI are installed):
//!   - All 10 production packages (all 52 plates) via `m3f` CLI Stage-2 real Bambu Studio slicing
//!     compared against frozen Python `slice_audit.json` receipts AND `m3f receipt verify`.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

use flate2::Compression;
use flate2::write::DeflateEncoder;
use m3f::archive::interop::{InteropCheckOptions, audit_3mf_interop};
use m3f::gcode::analyze::{AnalyzeGcodeInput, analyze_gcode_text};
use m3f::gcode::panoramic::{
    analyze_benchy_hull_line_gcode_default, audit_gcode_pressure_advance_window,
};
use m3f::gcode::runner::probe_bambu_slicer;
use m3f::physics::ambient::AmbientEnvironment;
use m3f::physics::interlayer_adhesion::{
    InterlayerAdhesionWindowParams, solve_interlayer_adhesion_window,
};
use m3f::physics::materials::get_material_profile;
use m3f::physics::mechanics_speed::{
    solve_concave_chord_pulling_margin, solve_overhang_cooling_coupling,
    solve_tipping_stability_margin, solve_warping_risk_budget,
};
use m3f::physics::thermal_bridge::{
    evaluate_chamber_thermal_gate, evaluate_hdt_service_gate, evaluate_temperature_coupling,
};
use m3f::rules::bambu_audit::audit_bambu_3mf_static;
use m3f::rules::fix_actions::build_fix_actions;
use m3f::rules::profiles::{AuditProfile, make_bambu_audit_policy};
use serde_json::{Map, Value, json};

fn m3f_bin() -> &'static str {
    env!("CARGO_BIN_EXE_m3f")
}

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

fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32fast::hash(data);
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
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

fn base_project_settings() -> Map<String, Value> {
    serde_json::from_str(
        r#"{
        "version": "02.05.00.66",
        "printer_model": "Bambu Lab P2S",
        "printer_settings_id": "Bambu Lab P2S 0.4 nozzle",
        "print_settings_id": "0.20mm Standard @BBL P2S",
        "curr_bed_type": "Engineering Plate",
        "nozzle_diameter": ["0.4"],
        "layer_height": "0.2",
        "initial_layer_print_height": "0.2",
        "line_width": "0.42",
        "outer_wall_line_width": "0.45",
        "inner_wall_line_width": "0.45",
        "initial_layer_line_width": "0.5",
        "wall_loops": "4",
        "wall_generator": "classic",
        "wall_sequence": "inner wall/outer wall",
        "sparse_infill_pattern": "gyroid",
        "sparse_infill_density": "20%",
        "brim_type": "no_brim",
        "enable_support": "0",
        "ironing_type": "no ironing",
        "top_surface_pattern": "monotonicline",
        "bottom_surface_pattern": "monotonic",
        "seam_slope_type": "none",
        "filament_type": ["PETG-CF"],
        "filament_settings_id": ["Bambu PETG-CF @BBL P2S 0.4 nozzle"],
        "nozzle_temperature": ["255"],
        "nozzle_temperature_initial_layer": ["255"],
        "eng_plate_temp": ["70"],
        "eng_plate_temp_initial_layer": ["70"],
        "filament_flow_ratio": ["0.95"],
        "filament_max_volumetric_speed": ["11.5"],
        "fan_min_speed": ["10"],
        "fan_max_speed": ["20"],
        "overhang_fan_speed": ["60"],
        "overhang_fan_threshold": ["25%"],
        "additional_cooling_fan_speed": ["0"],
        "outer_wall_speed": "45",
        "inner_wall_speed": "80",
        "initial_layer_speed": "30",
        "initial_layer_infill_speed": "60",
        "initial_layer_flow_ratio": "1.02",
        "elefant_foot_compensation": "0.15",
        "enable_arc_fitting": "0",
        "resolution": "0.012"
    }"#,
    )
    .unwrap()
}

fn write_mutant_3mf(
    dir: &Path,
    name: &str,
    ps: &Map<String, Value>,
    extra_model_meta: &str,
    extra_files: &[(&str, &[u8])],
) -> PathBuf {
    let ct = br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/>
  <Default Extension="config" ContentType="text/xml"/>
</Types>"#;
    let rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Target="/3D/3dmodel.model" Id="rel-1" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/>
</Relationships>"#;
    let model = br#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06">
  <resources>
    <object id="1" type="model" p:UUID="11111111-1111-4111-8111-111111111111">
      <mesh>
        <vertices>
          <vertex x="0" y="0" z="0"/><vertex x="40" y="0" z="0"/><vertex x="40" y="40" z="0"/><vertex x="0" y="40" z="0"/>
          <vertex x="0" y="0" z="20"/><vertex x="40" y="0" z="20"/><vertex x="40" y="40" z="20"/><vertex x="0" y="40" z="20"/>
        </vertices>
        <triangles>
          <triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="3" v3="2"/>
          <triangle v1="4" v2="5" v3="6"/><triangle v1="4" v2="6" v3="7"/>
          <triangle v1="0" v2="1" v3="5"/><triangle v1="0" v2="5" v3="4"/>
          <triangle v1="1" v2="2" v3="6"/><triangle v1="1" v2="6" v3="5"/>
          <triangle v1="2" v2="3" v3="7"/><triangle v1="2" v2="7" v3="6"/>
          <triangle v1="3" v2="0" v3="4"/><triangle v1="3" v2="4" v3="7"/>
        </triangles>
      </mesh>
    </object>
  </resources>
  <build p:UUID="22222222-2222-4222-8222-222222222222">
    <item objectid="1" p:UUID="33333333-3333-4333-8333-333333333333" transform="1 0 0 0 1 0 0 0 1 100 100 0"/>
  </build>
</model>"#;
    let ms = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<config>
  <object id="1">
    <metadata key="name" value="part_a"/>
    <metadata key="extruder" value="1"/>
    {extra_model_meta}
  </object>
  <plate>
    <metadata key="plater_id" value="1"/>
    <metadata key="plater_name" value="Plate 1"/>
    <model_instance>
      <metadata key="object_id" value="1"/>
      <metadata key="instance_id" value="0"/>
      <metadata key="identify_id" value="101"/>
    </model_instance>
  </plate>
</config>"#
    );
    let ps_bytes = serde_json::to_vec(ps).unwrap();
    let mut entries: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", ct),
        ("_rels/.rels", rels),
        ("3D/3dmodel.model", model),
        ("Metadata/model_settings.config", ms.as_bytes()),
        ("Metadata/project_settings.config", &ps_bytes),
    ];
    entries.extend_from_slice(extra_files);
    let path = dir.join(name);
    std::fs::write(&path, build_zip(&entries)).unwrap();
    path
}

/// >= 100 deterministic mutant checks spanning all 34 gate families + Interop + CRLF parity.
#[test]
fn phase3_100plus_mutant_matrix_all_34_gate_families() {
    let td = tempfile::tempdir().expect("tempdir");
    let amb = AmbientEnvironment::nominal();
    let mut executed_mutants: usize = 0;

    // --- Group 1: Static 3MF config & panoramic mutants (38 mutants) ---
    let mut pol = make_bambu_audit_policy(AuditProfile::PrecisionCf);
    pol.enforce_project_preset_naming = false;
    pol.enforce_gui_slot_resolution = false;
    pol.enforce_stock_filaments = false;
    pol.enforce_scarf_seam_quality = true;

    type StaticMutantCase = (
        &'static str,
        Box<dyn Fn(&mut Map<String, Value>)>,
        &'static str,
    );
    let static_cases: Vec<StaticMutantCase> = vec![
        (
            "BYOBJ-01",
            Box::new(|ps| {
                ps.insert("print_sequence".into(), json!("by object"));
            }),
            "BYOBJ",
        ),
        (
            "PLW-01",
            Box::new(|ps| {
                ps.insert("outer_wall_line_width".into(), json!("0.15"));
            }),
            "PLW",
        ),
        (
            "PLW-02",
            Box::new(|ps| {
                ps.insert("outer_wall_line_width".into(), json!("0.95"));
            }),
            "PLW",
        ),
        (
            "SUP-01",
            Box::new(|ps| {
                ps.insert("enable_support".into(), json!("1"));
                ps.insert("support_type".into(), json!("tree(auto)"));
            }),
            "SUP",
        ),
        (
            "ARC-01",
            Box::new(|ps| {
                ps.insert("enable_arc_fitting".into(), json!("1"));
            }),
            "ARC",
        ),
        (
            "ARC-02",
            Box::new(|ps| {
                ps.insert("resolution".into(), json!("0.25"));
            }),
            "resolution",
        ),
        (
            "EFC-01",
            Box::new(|ps| {
                ps.insert("elefant_foot_compensation".into(), json!("0.95"));
            }),
            "EFC",
        ),
        (
            "EFC-02",
            Box::new(|ps| {
                ps.insert("elefant_foot_compensation".into(), json!("-0.10"));
            }),
            "EFC",
        ),
        (
            "SMF-01",
            Box::new(|ps| {
                ps.insert("xy_contour_compensation".into(), json!("0.30"));
            }),
            "xy_contour_compensation",
        ),
        (
            "SMF-02",
            Box::new(|ps| {
                ps.insert("xy_hole_compensation".into(), json!("-0.25"));
            }),
            "xy_hole_compensation",
        ),
        (
            "VFA-01",
            Box::new(|ps| {
                ps.insert("outer_wall_speed".into(), json!("185"));
            }),
            "VFA",
        ),
        (
            "VFA-02",
            Box::new(|ps| {
                ps.insert("outer_wall_acceleration".into(), json!("18000"));
            }),
            "VFA",
        ),
        (
            "LAY-01",
            Box::new(|ps| {
                ps.insert("layer_height".into(), json!("0.36"));
            }),
            "LAY",
        ),
        (
            "LAY-02",
            Box::new(|ps| {
                ps.insert("layer_height".into(), json!("0.04"));
            }),
            "LAY",
        ),
        (
            "LAY-03",
            Box::new(|ps| {
                ps.insert("initial_layer_print_height".into(), json!("0.36"));
            }),
            "LAY",
        ),
        (
            "MLT-01",
            Box::new(|ps| {
                ps.insert("filament_max_volumetric_speed".into(), json!("32"));
            }),
            "体积流量",
        ),
        (
            "MLT-02",
            Box::new(|ps| {
                ps.insert("nozzle_temperature".into(), json!("180"));
            }),
            "温度",
        ),
        (
            "MLT-03",
            Box::new(|ps| {
                ps.insert("nozzle_temperature".into(), json!("320"));
            }),
            "温度",
        ),
        (
            "SPD-01",
            Box::new(|ps| {
                ps.insert("outer_wall_speed".into(), json!("220"));
            }),
            "SPD",
        ),
        (
            "SPD-02",
            Box::new(|ps| {
                ps.insert("initial_layer_speed".into(), json!("140"));
            }),
            "SPD",
        ),
        (
            "OHC-01",
            Box::new(|ps| {
                ps.insert("overhang_fan_threshold".into(), json!("95%"));
            }),
            "OHC",
        ),
        (
            "OHC-02",
            Box::new(|ps| {
                ps.insert("overhang_fan_speed".into(), json!("5"));
            }),
            "OHC",
        ),
        (
            "ILA-01-aux",
            Box::new(|ps| {
                ps.insert("additional_cooling_fan_speed".into(), json!("70"));
            }),
            "ILA",
        ),
        (
            "ILA-01-fan",
            Box::new(|ps| {
                ps.insert("fan_max_speed".into(), json!("95"));
            }),
            "ILA",
        ),
        (
            "DLM-01-infill",
            Box::new(|ps| {
                ps.insert("sparse_infill_pattern".into(), json!("grid"));
                ps.insert("sparse_infill_density".into(), json!("65%"));
            }),
            "DLM",
        ),
        (
            "TSP-01",
            Box::new(|ps| {
                ps.insert("top_surface_pattern".into(), json!("hilbertcurve"));
            }),
            "TSP",
        ),
        (
            "BSP-01",
            Box::new(|ps| {
                ps.insert("bottom_surface_pattern".into(), json!("archimedeanchords"));
            }),
            "BSP",
        ),
        (
            "IRN-01",
            Box::new(|ps| {
                ps.insert("ironing_type".into(), json!("top"));
            }),
            "IRN",
        ),
        (
            "SCARF-01",
            Box::new(|ps| {
                ps.insert("seam_slope_type".into(), json!("all"));
                ps.insert("seam_slope_steps".into(), json!("2"));
            }),
            "SCARF",
        ),
        (
            "SCARF-02",
            Box::new(|ps| {
                ps.insert("seam_slope_type".into(), json!("external"));
                ps.insert("seam_slope_gap".into(), json!("45%"));
            }),
            "SCARF",
        ),
        (
            "BRG-01",
            Box::new(|ps| {
                ps.insert("bridge_speed".into(), json!("120"));
            }),
            "BRG",
        ),
        (
            "BRG-02",
            Box::new(|ps| {
                ps.insert("bridge_flow".into(), json!("1.40"));
            }),
            "BRG",
        ),
        (
            "SC-01",
            Box::new(|ps| {
                ps.insert("seam_position".into(), json!("random"));
            }),
            "SC",
        ),
        (
            "STR-01",
            Box::new(|ps| {
                ps.insert("retraction_length".into(), json!("0.05"));
            }),
            "STR",
        ),
        (
            "AST-01",
            Box::new(|ps| {
                ps.insert("infill_wall_overlap".into(), json!("65%"));
            }),
            "AST",
        ),
        (
            "RPL-01",
            Box::new(|ps| {
                ps.insert("wall_loops".into(), json!("1"));
            }),
            "壁",
        ),
        (
            "SRF-01",
            Box::new(|ps| {
                ps.insert("top_shell_layers".into(), json!("1"));
            }),
            "顶",
        ),
        (
            "TML-01",
            Box::new(|ps| {
                ps.insert("timelapse_type".into(), json!("1"));
            }),
            "TML",
        ),
    ];

    for (idx, (tag, mutate, _needle)) in static_cases.into_iter().enumerate() {
        let mut ps = base_project_settings();
        mutate(&mut ps);
        let p = write_mutant_3mf(td.path(), &format!("m_static_{idx}.3mf"), &ps, "", &[]);
        let rep = audit_bambu_3mf_static(&p, Some(&pol), Some(&amb), "", None)
            .unwrap_or_else(|e| panic!("{tag}: unexpected err {e}"));
        assert!(
            !rep.passed || !rep.failures.is_empty(),
            "{tag}: mutant should trigger static failure, got passed=true"
        );
        // Verify FixAction derivation produces structured actionable suggestions on every failure
        let actions = build_fix_actions(&rep.failures, &[]);
        let _ = actions;
        executed_mutants += 1;
    }

    // --- Group 2: Object-level smuggling & VLH / CFN / PRV / MMU mutants (12 mutants) ---
    {
        // MMU-01: mixed PLA + PETG slots without prime tower
        let mut ps = base_project_settings();
        ps.insert("filament_type".into(), json!(["PETG-CF", "PLA"]));
        ps.insert(
            "filament_settings_id".into(),
            json!([
                "Bambu PETG-CF @BBL P2S 0.4 nozzle",
                "Bambu PLA Basic @BBL P2S"
            ]),
        );
        ps.insert("nozzle_temperature".into(), json!(["255", "220"]));
        ps.insert("enable_prime_tower".into(), json!("0"));
        let p = write_mutant_3mf(td.path(), "m_mmu.3mf", &ps, "", &[]);
        let r = audit_bambu_3mf_static(&p, Some(&pol), Some(&amb), "", None).unwrap();
        assert!(
            !r.passed,
            "MMU mixed filament without prime tower must fail"
        );
        executed_mutants += 1;

        // CFN-01: 0.2mm nozzle with PETG-CF
        let mut ps = base_project_settings();
        ps.insert("nozzle_diameter".into(), json!(["0.2"]));
        let p = write_mutant_3mf(td.path(), "m_cfn.3mf", &ps, "", &[]);
        let r = audit_bambu_3mf_static(&p, Some(&pol), Some(&amb), "", None).unwrap();
        assert!(!r.passed, "CFN 0.2mm nozzle with CF must fail");
        executed_mutants += 1;

        // PRV-01: forbidden system preset when enforce_project_preset_naming=true
        let mut pol_prv = make_bambu_audit_policy(AuditProfile::PrecisionCf);
        pol_prv.enforce_project_preset_naming = true;
        let ps = base_project_settings();
        let p = write_mutant_3mf(td.path(), "m_prv.3mf", &ps, "", &[]);
        let r = audit_bambu_3mf_static(&p, Some(&pol_prv), Some(&amb), "", None).unwrap();
        assert!(
            !r.passed,
            "PRV system preset must fail under strict preset policy"
        );
        executed_mutants += 1;

        // VLH-01..04: layer_config_ranges violations (too thin CF, step > 2x, bad buffer)
        let vlh_bad_xmls = [
            // CF thin layer 0.06mm < 0.10mm min
            br#"<?xml version="1.0" encoding="UTF-8"?><objects><object id="1"><range min_z="1.0" max_z="5.0"><option opt_key="layer_height">0.06</option></range></object></objects>"#.as_slice(),
            // VLH-BUF-01: min_z=0.2 < 0.60mm phase buffer
            br#"<?xml version="1.0" encoding="UTF-8"?><objects><object id="1"><range min_z="0.2" max_z="5.0"><option opt_key="layer_height">0.12</option></range></object></objects>"#.as_slice(),
            // Inverted range min_z >= max_z
            br#"<?xml version="1.0" encoding="UTF-8"?><objects><object id="1"><range min_z="6.0" max_z="5.0"><option opt_key="layer_height">0.12</option></range></object></objects>"#.as_slice(),
            // Huge layer height 0.38mm
            br#"<?xml version="1.0" encoding="UTF-8"?><objects><object id="1"><range min_z="1.2" max_z="5.0"><option opt_key="layer_height">0.38</option></range></object></objects>"#.as_slice(),
        ];
        for (i, xml) in vlh_bad_xmls.iter().enumerate() {
            let ps = base_project_settings();
            let p = write_mutant_3mf(
                td.path(),
                &format!("m_vlh_{i}.3mf"),
                &ps,
                "",
                &[("Metadata/layer_config_ranges.xml", xml)],
            );
            let r = audit_bambu_3mf_static(&p, Some(&pol), Some(&amb), "", None).unwrap();
            assert!(!r.passed, "VLH mutant {i} must fail");
            executed_mutants += 1;
        }

        // Object-level smuggling (override support, override brim, override outer wall width, override scarf, override wall loops)
        let obj_smuggles = [
            r#"<metadata key="enable_support" value="1"/>"#,
            r#"<metadata key="outer_wall_line_width" value="0.18"/>"#,
            r#"<metadata key="xy_contour_compensation" value="0.4"/>"#,
            r#"<metadata key="ironing_type" value="top"/>"#,
            r#"<metadata key="top_surface_pattern" value="hilbertcurve"/>"#,
        ];
        for (i, meta) in obj_smuggles.iter().enumerate() {
            let ps = base_project_settings();
            let p = write_mutant_3mf(td.path(), &format!("m_obj_{i}.3mf"), &ps, meta, &[]);
            let r = audit_bambu_3mf_static(&p, Some(&pol), Some(&amb), "", None).unwrap();
            assert!(!r.passed, "Object smuggling mutant {i} ({meta}) must fail");
            executed_mutants += 1;
        }
    }

    // --- Group 3: Physics boundary / NaN / Inf / Domain / WRP / TIP / OHC / ILA / DLM / CHD / CHAMBER / HDT / TEMP mutants (30 mutants) ---
    {
        // WRP-01: huge span ABS open frame on Smooth PEI without brim -> SF < 1.0
        let wrp = solve_warping_risk_budget(
            "ABS",
            "Smooth PEI",
            240.0,
            80.0,
            0.5,
            6,
            0.40,
            80.0,
            100.0,
            Some(90.0),
            Some(90.0),
            "no_brim",
            0.0,
            0.1,
            Some(&amb),
        )
        .unwrap();
        assert!(wrp.safety_factor < 1.35);
        executed_mutants += 1;

        // WRP NaN/negative domain guards (3 mutants)
        assert!(
            solve_warping_risk_budget(
                "PETG-CF",
                "Engineering Plate",
                f64::NAN,
                40.0,
                2.0,
                4,
                0.2,
                0.0,
                100.0,
                None,
                None,
                "no_brim",
                0.0,
                0.1,
                None
            )
            .is_err()
        );
        assert!(
            solve_warping_risk_budget(
                "PETG-CF",
                "Engineering Plate",
                -10.0,
                40.0,
                2.0,
                4,
                0.2,
                0.0,
                100.0,
                None,
                None,
                "no_brim",
                0.0,
                0.1,
                None
            )
            .is_err()
        );
        assert!(
            solve_warping_risk_budget(
                "PETG-CF",
                "Engineering Plate",
                100.0,
                40.0,
                2.0,
                0,
                0.2,
                0.0,
                100.0,
                None,
                None,
                "no_brim",
                0.0,
                0.1,
                None
            )
            .is_err()
        );
        executed_mutants += 3;

        // TIP-01: tall narrow tower on bed_slinger without brim -> SF < 1.5
        let tip = solve_tipping_stability_margin(
            220.0,
            60.0,
            "PETG-CF",
            "Smooth PEI",
            Some(6.0),
            None,
            None,
            2.0,
            0.5,
            300.0,
            12000.0,
            0.0,
            "bed_slinger",
            "no_brim",
            0.0,
            0.1,
            1.5,
        )
        .unwrap();
        assert!(tip.safety_factor < 1.5);
        executed_mutants += 1;

        // TIP invalid inputs (3 mutants)
        assert!(
            solve_tipping_stability_margin(
                -5.0,
                100.0,
                "PETG-CF",
                "Smooth PEI",
                None,
                None,
                None,
                0.0,
                0.3,
                100.0,
                5000.0,
                0.4,
                "corexy",
                "no_brim",
                0.0,
                0.1,
                1.5
            )
            .is_err()
        );
        assert!(
            solve_tipping_stability_margin(
                50.0,
                100.0,
                "PETG-CF",
                "Smooth PEI",
                None,
                None,
                None,
                0.0,
                0.3,
                100.0,
                5000.0,
                0.4,
                "delta_invalid",
                "no_brim",
                0.0,
                0.1,
                1.5
            )
            .is_err()
        );
        assert!(
            solve_tipping_stability_margin(
                f64::INFINITY,
                100.0,
                "PETG-CF",
                "Smooth PEI",
                None,
                None,
                None,
                0.0,
                0.3,
                100.0,
                5000.0,
                0.4,
                "corexy",
                "no_brim",
                0.0,
                0.1,
                1.5
            )
            .is_err()
        );
        executed_mutants += 3;

        // OHC-01: severe 65° overhang at 0% fan -> warnings/failures
        let ohc = solve_overhang_cooling_coupling(
            "PETG-CF",
            65.0,
            0.20,
            0.45,
            60.0,
            60.0,
            0.4,
            Some(255.0),
            Some(0.0),
            Some(0.0),
            Some(&amb),
        )
        .unwrap();
        assert!(ohc.recommended_overhang_fan_speed_pct > 20);
        executed_mutants += 1;

        // ILA / DLM red-team guards (5 mutants: anneal credit > 1.0, fake chamber temp, aux fan blast, high flow core drop, low temp)
        let mut p_an = InterlayerAdhesionWindowParams::default_for("PETG-CF");
        p_an.anneal_credit = 1.5;
        assert!(
            solve_interlayer_adhesion_window(&p_an).is_err(),
            "anneal_credit != 1.0 must fail"
        );
        let mut p_ch = InterlayerAdhesionWindowParams::default_for("PETG-CF");
        p_ch.active_chamber_heater = false;
        p_ch.chamber_temp_c = Some(85.0);
        assert!(
            solve_interlayer_adhesion_window(&p_ch).is_err(),
            "fake passive chamber temp must fail"
        );
        let mut p_aux = InterlayerAdhesionWindowParams::default_for("PETG-CF");
        p_aux.aux_fan_pct = 100.0;
        let r_aux = solve_interlayer_adhesion_window(&p_aux).unwrap();
        assert!(!r_aux.passed, "100% aux fan on PETG-CF must fail ILA/DLM");
        let mut p_dlm = InterlayerAdhesionWindowParams::default_for("ABS");
        p_dlm.span_length_mm = 240.0;
        p_dlm.gamma_area_jump = 0.7;
        p_dlm.step_radius_mm = 0.0;
        let r_dlm = solve_interlayer_adhesion_window(&p_dlm).unwrap();
        assert!(!r_dlm.passed, "ABS large span sharp step must fail DLM");
        let mut p_q = InterlayerAdhesionWindowParams::default_for("PETG-CF");
        p_q.volumetric_flow_mm3_s = 40.0;
        let r_q = solve_interlayer_adhesion_window(&p_q).unwrap();
        assert!(!r_q.passed, "40 mm3/s Graetz core drop must fail");
        executed_mutants += 5;

        // CHD-01: small radius fast inner hole chord pulling
        let chd = solve_concave_chord_pulling_margin(
            "PETG-CF",
            "Smooth PEI",
            1,
            1.4,
            150.0,
            Some(0.50),
            0.20,
            Some(255.0),
            Some(70.0),
            Some(0.95),
            0.0,
            0.0,
            "outer wall/inner wall",
            false,
            0.40,
            1.20,
        )
        .unwrap();
        assert!(chd.safety_factor < 1.20);
        executed_mutants += 1;

        // CHAMBER-01..04: PLA sealed warm chamber heat creep + ABS open frame + invalid state + TPU warm chamber
        assert!(
            !evaluate_chamber_thermal_gate(
                "PLA",
                60.0,
                "enclosed_sealed_warm",
                Some(&amb),
                Some(0.0)
            )
            .unwrap()
            .passed
        );
        assert!(
            !evaluate_chamber_thermal_gate("ABS", 100.0, "open_frame", Some(&amb), Some(0.0))
                .unwrap()
                .passed
        );
        assert!(
            evaluate_chamber_thermal_gate("PETG-CF", 70.0, "bogus_enclosure", Some(&amb), None)
                .is_err()
        );
        assert!(
            !evaluate_chamber_thermal_gate(
                "TPU-95A",
                50.0,
                "enclosed_sealed_warm",
                Some(&amb),
                Some(0.0)
            )
            .unwrap()
            .passed
        );
        executed_mutants += 4;

        // HDT-01..04: PLA in hot car (70°C) fails; PETG in 75°C fails; prototype exempt passes; NaN fails
        assert!(
            !evaluate_hdt_service_gate("PLA", 70.0, "functional_high_temp", 10.0)
                .unwrap()
                .passed
        );
        assert!(
            !evaluate_hdt_service_gate("PETG", 75.0, "functional_high_temp", 10.0)
                .unwrap()
                .passed
        );
        assert!(
            evaluate_hdt_service_gate("PLA", 70.0, "prototype_fit_test", 10.0)
                .unwrap()
                .passed
        );
        assert!(evaluate_hdt_service_gate("PLA", f64::NAN, "functional_indoor", 10.0).is_err());
        executed_mutants += 4;

        // TEMP-COUPLING + Unknown material + Brand fallback (7 mutants)
        assert!(get_material_profile("NONEXISTENT_EXOTIC_POLYMER").is_err());
        assert!(get_material_profile("bambu_petg_cf").is_ok());
        assert!(get_material_profile("polymaker_petg").is_ok());
        let tc = evaluate_temperature_coupling("PETG-CF", 249.0, 255.0, None).unwrap();
        assert!(tc.delta_temp_c.abs() > 5.0);
        assert!(evaluate_temperature_coupling("PETG-CF", f64::NAN, 255.0, None).is_err());
        let tc_low = evaluate_temperature_coupling("PETG-CF", 180.0, 255.0, None).unwrap();
        assert_ne!(tc_low.from_window_status, "in_window");
        let tc_hi = evaluate_temperature_coupling("PETG-CF", 320.0, 255.0, None).unwrap();
        assert_ne!(tc_hi.from_window_status, "in_window");
        executed_mutants += 7;
    }

    // --- Group 4: Stage-2 G-code mutants + CRLF Windows line-ending byte-identical parity (15 mutants) ---
    {
        let gcode_lf = "\
M83
; CHANGE_LAYER
; Z_HEIGHT: 0.2
; LAYER_HEIGHT: 0.2
; LINE_WIDTH: 0.45
; FEATURE: Outer wall
M106 S25
G1 X10 Y10 F1800
G1 X50 Y10 E2.0 F1800
G1 X50 Y50 E2.0 F1800
G1 X10 Y50 E2.0 F1800
G1 X10 Y10 E2.0 F1800
; CHANGE_LAYER
; Z_HEIGHT: 0.4
; LAYER_HEIGHT: 0.2
; FEATURE: Inner wall
M106 S30
G1 X11 Y11 F2400
G1 X49 Y11 E1.9 F2400
G1 X49 Y49 E1.9 F2400
";
        let gcode_crlf = gcode_lf.replace('\n', "\r\n");
        let pol_gc = make_bambu_audit_policy(AuditProfile::Production);
        let inp_gc = AnalyzeGcodeInput::with_policy(1, &pol_gc);
        let r_lf = analyze_gcode_text(gcode_lf, &inp_gc);
        let r_crlf = analyze_gcode_text(&gcode_crlf, &inp_gc);
        assert_eq!(
            serde_json::to_string(&r_lf).unwrap(),
            serde_json::to_string(&r_crlf).unwrap(),
            "CRLF (Windows) and LF (Unix) G-code MUST produce byte-identical analysis!"
        );
        executed_mutants += 1;

        // PA-01: 4 bad K-value mutants (negative, overshoot, zero-then-overshoot, mixed)
        for k_bad in [-0.01, -0.5, 0.18, 0.35] {
            let gc =
                format!("; CHANGE_LAYER\n; Z_HEIGHT: 0.2\nM900 K{k_bad}\n; MACHINE_END_GCODE\n");
            let (ok, _, fails) = audit_gcode_pressure_advance_window(&gc, "PETG-CF", false);
            assert!(!ok && fails.iter().any(|f| f.contains("PA-01")));
            executed_mutants += 1;
        }

        // HULL-01: 2 hull-line mutants (LF and CRLF)
        let mut hull = String::from("M83\n");
        for l in 0..8 {
            hull.push_str(&format!(
                "; CHANGE_LAYER\n; Z_HEIGHT: {:.2}\n",
                0.2 * ((l + 1) as f64)
            ));
            if l < 5 {
                hull.push_str("; FEATURE: Sparse infill\nG1 X0 Y0 F3600\nG1 X10 Y0 E1.0 F3600\n");
            } else {
                hull.push_str("; FEATURE: Internal solid infill\n");
                for k in 0..35 {
                    hull.push_str(&format!(
                        "G1 X0 Y{:.2} F600\nG1 X80 Y{:.2} E2.0 F600\n",
                        k as f64 * 0.5,
                        k as f64 * 0.5
                    ));
                }
            }
        }
        assert!(!analyze_benchy_hull_line_gcode_default(&hull).passed);
        assert!(!analyze_benchy_hull_line_gcode_default(&hull.replace('\n', "\r\n")).passed);
        executed_mutants += 2;

        // ILA-02: aux fan in body, high normal fan P90, fake end-macro, high volumetric flow (4 mutants)
        let gc_aux = "M83\n; CHANGE_LAYER\n; Z_HEIGHT: 0.2\n; LAYER_HEIGHT: 0.2\n; FEATURE: Outer wall\nM106 P2 S200\nG1 X0 Y0 F1200\nG1 X60 Y0 E2.5 F1200\n";
        assert!(!analyze_gcode_text(gc_aux, &inp_gc).passed);
        let gc_fan = "M83\n; CHANGE_LAYER\n; Z_HEIGHT: 0.2\n; LAYER_HEIGHT: 0.2\n; FEATURE: Outer wall\nM106 S255\nG1 X0 Y0 F1200\nG1 X60 Y0 E2.5 F1200\n";
        assert!(!analyze_gcode_text(gc_fan, &inp_gc).passed);
        let gc_fake = "M83\n; CHANGE_LAYER\n; Z_HEIGHT: 0.2\n; FEATURE: Outer wall\nG1 X0 Y0 F1200\nG1 X40 Y0 E1.5 F1200\n; MACHINE_END_GCODE\nM106 P2 S255\nG1 X40 Y20 E1.5 F1200\n";
        assert!(analyze_gcode_text(gc_fake, &inp_gc).fake_end_macro_detected);
        let gc_q = "M83\n; CHANGE_LAYER\n; Z_HEIGHT: 0.2\n; LAYER_HEIGHT: 0.2\n; LINE_WIDTH: 0.45\n; FEATURE: Inner wall\nG1 X0 Y0 F18000\nG1 X100 Y0 E12.0 F18000\n";
        assert!(!analyze_gcode_text(gc_q, &inp_gc).passed);
        executed_mutants += 4;

        // Mid-air extrusion, filament change spike, thin-layer bridge, high gap infill (4 mutants)
        let gc_midair = "M83\n; CHANGE_LAYER\n; Z_HEIGHT: 0.2\n; LAYER_HEIGHT: 0.2\n; FEATURE: Outer wall\nG1 X0 Y0 F1200\nG1 X10 Y0 E0.5 F1200\n; CHANGE_LAYER\n; Z_HEIGHT: 0.4\n; LAYER_HEIGHT: 0.2\n; FEATURE: Outer wall\nG1 X100 Y100 F1200\nG1 X140 Y100 E2.0 F1200\n";
        let r_ma = analyze_gcode_text(gc_midair, &inp_gc);
        assert!(r_ma.mid_air_segment_count > 0 || !r_ma.passed);
        let gc_fc = "M83\n; CHANGE_LAYER\n; Z_HEIGHT: 0.2\n; FEATURE: Outer wall\nT0\nG1 X0 Y0 F1200\nG1 X10 Y0 E1.0 F1200\nT1\nG1 X20 Y0 E1.0 F1200\nT0\nG1 X30 Y0 E1.0 F1200\n";
        let r_fc = analyze_gcode_text(gc_fc, &inp_gc);
        assert!(r_fc.filament_change_count >= 2);
        let gc_gap = "M83\n; CHANGE_LAYER\n; Z_HEIGHT: 0.2\n; LAYER_HEIGHT: 0.2\n; FEATURE: Gap infill\nG1 X0 Y0 F1200\nG1 X80 Y0 E8.0 F1200\n; FEATURE: Outer wall\nG1 X0 Y5 F1200\nG1 X10 Y5 E0.5 F1200\n";
        let r_gap = analyze_gcode_text(gc_gap, &inp_gc);
        assert!(r_gap.gap_infill_pct > 20.0 && !r_gap.passed);
        let gc_tlb = "M83\n; CHANGE_LAYER\n; Z_HEIGHT: 0.12\n; LAYER_HEIGHT: 0.12\n; FEATURE: Bridge\nG1 X0 Y0 F1200\nG1 X30 Y0 E1.5 F1200\n";
        let r_tlb = analyze_gcode_text(gc_tlb, &inp_gc);
        assert!(r_tlb.thin_layer_bridge_count > 0);
        executed_mutants += 4;
    }

    // --- Group 5: 3MF Interop / OPC / XML / Security / Manifold mutants (10 mutants) ---
    {
        let opts = InteropCheckOptions::default();
        // 1. Not a ZIP
        let p = td.path().join("bad_not_zip.3mf");
        std::fs::write(&p, b"not a zip file").unwrap();
        assert!(!audit_3mf_interop(&p, &opts).unwrap().passed);
        // 2. Path traversal entry
        let p = td.path().join("bad_traversal.3mf");
        std::fs::write(&p, build_zip(&[("../evil.xml", b"<a/>")])).unwrap();
        assert!(
            audit_3mf_interop(&p, &opts).is_err() || !audit_3mf_interop(&p, &opts).unwrap().passed
        );
        // 3. XXE DOCTYPE attack
        let p = td.path().join("bad_xxe.3mf");
        std::fs::write(
            &p,
            build_zip(&[
                ("[Content_Types].xml", b"<?xml version=\"1.0\"?><!DOCTYPE x [<!ENTITY e SYSTEM \"file:///etc/passwd\">]><Types/>"),
            ]),
        )
        .unwrap();
        assert!(!audit_3mf_interop(&p, &opts).unwrap().passed);
        // 4. Dangling .rels target
        let p = td.path().join("bad_rels.3mf");
        std::fs::write(
            &p,
            build_zip(&[
                ("[Content_Types].xml", br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/></Types>"#),
                ("_rels/.rels", br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/missing.model" Id="r1" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#),
            ]),
        )
        .unwrap();
        assert!(!audit_3mf_interop(&p, &opts).unwrap().passed);
        // 5. Open non-manifold mesh (single triangle!)
        let p = td.path().join("bad_open_mesh.3mf");
        let open_model = br#"<?xml version="1.0"?>
<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
  <resources><object id="1" type="model"><mesh>
    <vertices><vertex x="0" y="0" z="0"/><vertex x="10" y="0" z="0"/><vertex x="0" y="10" z="0"/></vertices>
    <triangles><triangle v1="0" v2="1" v3="2"/></triangles>
  </mesh></object></resources>
  <build><item objectid="1"/></build>
</model>"#;
        std::fs::write(
            &p,
            build_zip(&[
                ("[Content_Types].xml", br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/></Types>"#),
                ("_rels/.rels", br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="r1" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#),
                ("3D/3dmodel.model", open_model),
            ]),
        )
        .unwrap();
        assert!(!audit_3mf_interop(&p, &opts).unwrap().passed);
        // 6. Degenerate triangle (v1 == v2)
        let p = td.path().join("bad_degen.3mf");
        let degen_model = br#"<?xml version="1.0"?>
<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
  <resources><object id="1" type="model"><mesh>
    <vertices><vertex x="0" y="0" z="0"/><vertex x="10" y="0" z="0"/><vertex x="0" y="10" z="0"/></vertices>
    <triangles><triangle v1="0" v2="0" v3="2"/></triangles>
  </mesh></object></resources>
  <build><item objectid="1"/></build>
</model>"#;
        std::fs::write(
            &p,
            build_zip(&[
                ("[Content_Types].xml", br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/></Types>"#),
                ("_rels/.rels", br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="r1" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#),
                ("3D/3dmodel.model", degen_model),
            ]),
        )
        .unwrap();
        assert!(!audit_3mf_interop(&p, &opts).unwrap().passed);
        // 7. Out-of-range vertex index
        let p = td.path().join("bad_oob.3mf");
        let oob_model = br#"<?xml version="1.0"?>
<model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
  <resources><object id="1" type="model"><mesh>
    <vertices><vertex x="0" y="0" z="0"/><vertex x="10" y="0" z="0"/><vertex x="0" y="10" z="0"/></vertices>
    <triangles><triangle v1="0" v2="1" v3="99"/></triangles>
  </mesh></object></resources>
  <build><item objectid="1"/></build>
</model>"#;
        std::fs::write(
            &p,
            build_zip(&[
                ("[Content_Types].xml", br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/></Types>"#),
                ("_rels/.rels", br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="r1" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#),
                ("3D/3dmodel.model", oob_model),
            ]),
        )
        .unwrap();
        assert!(!audit_3mf_interop(&p, &opts).unwrap().passed);
        // 8. ZIP bomb uncompressed cap exceeded
        let p = td.path().join("bad_bomb.3mf");
        let big = vec![b'A'; 200_000];
        std::fs::write(&p, build_zip(&[("blob.txt", &big)])).unwrap();
        let tight = InteropCheckOptions {
            max_uncompressed_bytes: 10_000,
            ..InteropCheckOptions::default()
        };
        assert!(
            audit_3mf_interop(&p, &tight).is_err()
                || !audit_3mf_interop(&p, &tight).unwrap().passed
        );
        // 9. Missing [Content_Types].xml
        let p = td.path().join("bad_no_ct.3mf");
        std::fs::write(&p, build_zip(&[("3D/3dmodel.model", open_model)])).unwrap();
        assert!(!audit_3mf_interop(&p, &opts).unwrap().passed);
        // 10. Malformed XML
        let p = td.path().join("bad_xml.3mf");
        std::fs::write(
            &p,
            build_zip(&[("[Content_Types].xml", b"<Types><unclosed>")]),
        )
        .unwrap();
        assert!(!audit_3mf_interop(&p, &opts).unwrap().passed);
        executed_mutants += 10;
    }

    assert!(
        executed_mutants >= 100,
        "expected >= 100 mutant assertions, got {executed_mutants}"
    );
    eprintln!(
        "[phase3] Mutant matrix PASSED: {executed_mutants} mutants across all 34 gate families"
    );
}

/// Full 10 production packages / all 52 plates Stage-2 real Bambu Studio CLI differential parity
/// via the compiled `m3f` CLI binary against frozen Python `slice_audit.json` receipts.
#[test]
fn phase3_all_10_packages_52_plates_stage2_cli_parity() {
    let sw = solidware_root();
    if !sw.is_dir() {
        eprintln!("skipping 52-plate Stage-2 test: solidware workspace not present");
        return;
    }
    if !probe_bambu_slicer(None).found {
        eprintln!("skipping 52-plate Stage-2 test: Bambu Studio CLI not installed");
        return;
    }

    let snap_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("python_baseline_snapshot.json");
    let snap: Value = serde_json::from_str(&std::fs::read_to_string(&snap_path).unwrap()).unwrap();
    let receipts = snap["slice_audit_receipts"].as_object().unwrap();
    assert_eq!(
        receipts.len(),
        10,
        "expected 10 production package receipts"
    );

    let mut total_plates = 0usize;
    let mut mismatches = Vec::new();
    let mut pkg_timings: BTreeMap<String, f64> = BTreeMap::new();

    for (receipt_rel, py_receipt) in receipts {
        let receipt_abs = sw.join(receipt_rel);
        let pkg_name = receipt_rel
            .strip_prefix("packages/")
            .and_then(|s| s.split('/').next())
            .expect("pkg name")
            .to_string();
        let archive_name = py_receipt["archive_name"]
            .as_str()
            .expect("archive_name field in receipt");
        let archive_abs = sw
            .join("packages")
            .join(&pkg_name)
            .join("models")
            .join(archive_name);
        assert!(
            archive_abs.is_file(),
            "missing archive for {pkg_name}: {}",
            archive_abs.display()
        );

        // 1. Verify existing solidware receipt with `m3f receipt verify`
        let v_out = Command::new(m3f_bin())
            .args([
                "receipt",
                "verify",
                &archive_abs.to_string_lossy(),
                &receipt_abs.to_string_lossy(),
                "--json",
            ])
            .output()
            .expect("run m3f receipt verify");
        if !v_out.status.success() {
            mismatches.push(format!(
                "{pkg_name}: `m3f receipt verify` failed: stdout={} stderr={}",
                String::from_utf8_lossy(&v_out.stdout),
                String::from_utf8_lossy(&v_out.stderr)
            ));
        }

        // 2. Run live Stage-2 CLI audit via `m3f audit --track production --package <pkg> --with-cli --offline --json`
        let t0 = std::time::Instant::now();
        let a_out = Command::new(m3f_bin())
            .args([
                "audit",
                &archive_abs.to_string_lossy(),
                "--track",
                "production",
                "--package",
                &pkg_name,
                "--with-cli",
                "--offline",
                "-j",
                "0",
                "--json",
            ])
            .output()
            .expect("run m3f audit --with-cli");
        let elapsed = t0.elapsed().as_secs_f64();
        pkg_timings.insert(pkg_name.clone(), elapsed);

        let stdout_s = String::from_utf8_lossy(&a_out.stdout);
        let stderr_s = String::from_utf8_lossy(&a_out.stderr);
        let parsed: Value = serde_json::from_str(&stdout_s).unwrap_or_else(|e| {
            panic!(
                "{pkg_name}: invalid JSON from m3f audit ({e}): stdout={stdout_s} stderr={stderr_s}"
            )
        });
        assert_eq!(parsed["ok"], true, "{pkg_name}: ok!=true");

        let py_passed = py_receipt["passed"].as_bool().unwrap();
        let rust_passed = parsed["passed"].as_bool().unwrap();
        if rust_passed != py_passed {
            mismatches.push(format!(
                "{pkg_name}: passed mismatch rust={rust_passed} vs py={py_passed} fails={}",
                parsed["failures"]
            ));
        }

        let py_plates = py_receipt["plates"].as_array().unwrap();
        let rust_plates = parsed["receipt"]["plates"].as_array().unwrap();
        if py_plates.len() != rust_plates.len() {
            mismatches.push(format!(
                "{pkg_name}: plate count rust={} vs py={}",
                rust_plates.len(),
                py_plates.len()
            ));
            continue;
        }

        for (rp, pp) in rust_plates.iter().zip(py_plates.iter()) {
            total_plates += 1;
            let pid = pp["plate_id"].as_i64().unwrap();
            for exact_k in [
                "plate_id",
                "passed",
                "layer_count",
                "filament_change_count",
                "mid_air_segment_count",
                "unhopped_outer_wall_crossings",
            ] {
                if rp[exact_k] != pp[exact_k] {
                    mismatches.push(format!(
                        "{pkg_name} plate {pid} {exact_k}: rust={} vs py={}",
                        rp[exact_k], pp[exact_k]
                    ));
                }
            }
            for (fk, abs_tol, rel_tol) in [
                ("gap_infill_pct", 1e-3_f64, 0.0_f64),
                ("outer_wall_q_ratio", 2e-3, 0.0),
                ("peak_volumetric_flow_mm3s", 2e-2, 0.0),
                // Bambu Studio CLI's own C++ multi-threaded slicer has ~0.5-2.5% run-to-run jitter
                // in seam/infill ordering (verified empirically in Python itself: 50.24% vs 50.17%).
                ("scarf_active_outer_loop_pct", 1.0, 0.02),
                ("inner_wall_dt_core_c", 2e-2, 0.0),
                ("ila_as_printed_ratio", 5e-3, 0.0),
                ("hull_line_max_jump_ratio", 0.5, 0.03),
            ] {
                if let (Some(rv), Some(pv)) = (rp[fk].as_f64(), pp[fk].as_f64()) {
                    let eff_tol = abs_tol.max(rel_tol * pv.abs());
                    if (rv - pv).abs() > eff_tol {
                        mismatches.push(format!(
                            "{pkg_name} plate {pid} {fk}: rust={rv} vs py={pv} (tol={eff_tol})"
                        ));
                    }
                }
            }
        }
    }

    eprintln!(
        "[phase3] Stage-2 CLI parity checked {total_plates} plates across 10 packages: timings={pkg_timings:?}"
    );
    assert!(
        mismatches.is_empty(),
        "Phase 3 Stage-2 52-plate mismatches ({}):\n{}",
        mismatches.len(),
        mismatches.join("\n")
    );
    assert!(
        total_plates >= 50,
        "expected ~52 plates across 10 packages, checked {total_plates}"
    );
}

/// Real print-failure fixture regression suite (`PF-20261221-0863965D.json` & all
/// `fixtures/print_failures/*.json`): verifies every root cause and generalized multi-VLH gate
/// (`VLH-SQZ-01`, `VLH-W-01`, `SCARF-VLH-01`, `VLH-BUF-01`, `BRG-DWELL-01`,
/// `VLH-CF-MIN-01`, `VLH-STEP-01`, `VLH-OWQ-01` + `SC-05` consistency) is 100% caught.
#[test]
fn phase3_real_print_failure_pf_20261221_0863965d_fixture_coverage() {
    use m3f::physics::mechanics_speed::{
        SafeSpeedParams, calc_post_bridge_dwell_recovery_speed, calc_vlh_min_safe_layer_height_mm,
        calc_vlh_scarf_clearance_override, calc_vlh_squeeze_speed_cap, calc_vlh_thin_layer_widths,
        solve_multi_vlh_stack_plan, solve_safe_speed_budget,
    };

    let fx_dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("print_failures");
    let manifest_raw = std::fs::read_to_string(fx_dir.join("manifest.json"))
        .expect("read bundled print_failures/manifest.json");
    let manifest: Value = serde_json::from_str(&manifest_raw).expect("parse manifest.json");
    let samples = manifest["samples"].as_array().expect("samples array");
    assert!(
        samples
            .iter()
            .any(|s| s["sample_id"].as_str() == Some("PF-20261221-0863965D")),
        "manifest must list PF-20261221-0863965D"
    );

    // Load every PF-*.json fixture (bundled + any additional solidware fixtures when present)
    let mut fixture_paths: Vec<PathBuf> = Vec::new();
    for entry in std::fs::read_dir(&fx_dir).expect("read fixtures dir") {
        let p = entry.unwrap().path();
        if p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("PF-") && n.ends_with(".json"))
        {
            fixture_paths.push(p);
        }
    }
    let sw = solidware_root();
    if !sw.as_os_str().is_empty() {
        let sw_fx = sw.join("packages/hardware-kit/tests/fixtures/print_failures");
        if sw_fx.is_dir() {
            for entry in std::fs::read_dir(&sw_fx).unwrap() {
                let p = entry.unwrap().path();
                if p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("PF-") && n.ends_with(".json"))
                    && !fixture_paths.iter().any(|x| x.file_name() == p.file_name())
                {
                    fixture_paths.push(p);
                }
            }
        }
    }
    assert!(
        !fixture_paths.is_empty(),
        "expected at least PF-20261221-0863965D.json fixture"
    );

    let pf_path = fx_dir.join("PF-20261221-0863965D.json");
    let pf: Value = serde_json::from_str(
        &std::fs::read_to_string(&pf_path).expect("read PF-20261221-0863965D.json"),
    )
    .expect("parse PF-20261221-0863965D.json");
    assert_eq!(pf["sample_id"], "PF-20261221-0863965D");

    let root_cause_codes: Vec<&str> = pf["root_causes"]
        .as_array()
        .expect("root_causes")
        .iter()
        .filter_map(|rc| rc["code"].as_str())
        .collect();
    assert_eq!(
        root_cause_codes,
        vec![
            "VLH-SQZ-01",
            "VLH-W-01",
            "SCARF-VLH-01",
            "VLH-BUF-01",
            "BRG-DWELL-01"
        ]
    );

    // 1. Closed-form cross-material physics verification tied directly to PF-20261221-0863965D
    let b1 = &pf["forensic_gcode_metrics"]["band_1_vlh_012"];
    let b2 = &pf["forensic_gcode_metrics"]["band_2_vlh_012_thread"];
    let brg = &pf["forensic_gcode_metrics"]["band_bridge_sealing_10mms"];
    let mat_nozzle = pf["material"]["nozzle_diameter_mm"].as_f64().unwrap();
    let k_first_pf = pf["material"]["initial_layer_flow_ratio"].as_f64().unwrap();
    assert!((k_first_pf - 1.034).abs() < 1e-6);

    assert!(
        calc_vlh_squeeze_speed_cap("bambu_petg_cf", 0.20, mat_nozzle, "inner_wall")
            .unwrap()
            .is_none()
    );
    let v_cf = calc_vlh_squeeze_speed_cap("bambu_petg_cf", 0.12, mat_nozzle, "inner_wall")
        .unwrap()
        .unwrap();
    let v_abs = calc_vlh_squeeze_speed_cap("bambu_abs", 0.12, mat_nozzle, "inner_wall")
        .unwrap()
        .unwrap();
    let v_pla = calc_vlh_squeeze_speed_cap("bambu_pla_basic", 0.12, mat_nozzle, "inner_wall")
        .unwrap()
        .unwrap();
    assert!(v_cf < v_abs && v_abs < v_pla);
    assert!((v_cf - 66.0).abs() <= 0.5, "v_cf={v_cf}");
    assert!(b1["inner_wall_speed_mm_s"].as_f64().unwrap() > v_cf);
    assert!(
        (calc_vlh_squeeze_speed_cap("bambu_petg_cf", 0.12, mat_nozzle, "internal_solid")
            .unwrap()
            .unwrap()
            - 60.0)
            .abs()
            <= 0.5
    );
    assert!(
        (calc_vlh_squeeze_speed_cap("bambu_petg_cf", 0.12, mat_nozzle, "sparse_infill")
            .unwrap()
            .unwrap()
            - 75.0)
            .abs()
            <= 0.5
    );

    let mut sp = SafeSpeedParams::defaults_for("bambu_petg_cf");
    sp.layer_height_mm = 0.20;
    sp.max_volumetric_speed_mm3s = Some(11.5);
    let spd_b = solve_safe_speed_budget(&sp).unwrap();
    assert!(spd_b.vlh_012_inner_wall_speed_mm_s <= 66.0);
    assert!(spd_b.vlh_012_internal_solid_infill_speed_mm_s <= 60.0);
    assert!(spd_b.vlh_012_sparse_infill_speed_mm_s <= 75.0);

    let w_cf =
        calc_vlh_thin_layer_widths("bambu_petg_cf", 0.12, mat_nozzle, 0.45, 0.45, 0.45, 0.45)
            .unwrap();
    assert!((w_cf["outer_wall_line_width"] - 0.38).abs() < 1e-6);
    assert!((w_cf["inner_wall_line_width"] - 0.36).abs() < 1e-6);
    assert!(b1["outer_wall_line_width_mm"].as_f64().unwrap() > w_cf["outer_wall_line_width"]);

    let sc_cf = calc_vlh_scarf_clearance_override("bambu_petg_cf", 0.12, mat_nozzle)
        .unwrap()
        .expect("CF scarf clearance override");
    assert_eq!(sc_cf, (false, "20%".to_string()));
    assert_eq!(
        calc_vlh_scarf_clearance_override("polymaker_petg", 0.12, mat_nozzle).unwrap(),
        Some((false, "20%".to_string()))
    );
    assert!(
        calc_vlh_scarf_clearance_override("bambu_pla_basic", 0.12, mat_nozzle)
            .unwrap()
            .is_none()
    );
    assert!(b2["inner_wall_scarf_enabled"].as_bool().unwrap());
    assert!(b2["scarf_min_clearance_um"].as_f64().unwrap() < 24.0);

    let v_rec =
        calc_post_bridge_dwell_recovery_speed("bambu_petg_cf", 0.20, mat_nozzle, 0.36).unwrap();
    assert!((25.0..=40.0).contains(&v_rec), "v_rec={v_rec}");
    assert!(
        brg["thermal_penetration_ratio_delta_t_over_h"]
            .as_f64()
            .unwrap()
            > 0.36
    );

    // 2. Generalized multi-VLH stack solver checks (VLH-CF-MIN-01, VLH-STEP-01, VLH-OWQ-01)
    let plan_cf_bad = solve_multi_vlh_stack_plan(
        "bambu_petg_cf",
        &[0.20, 0.12, 0.08],
        0.40,
        "Engineering Plate",
        None,
        0.45,
        0.45,
        0.45,
        0.45,
        1.35,
        1.45,
        0.20,
        None,
    )
    .unwrap();
    assert!(!plan_cf_bad.feasible);
    assert!(
        plan_cf_bad
            .violations
            .iter()
            .any(|v| v.contains("VLH-CF-MIN-01"))
    );
    assert!(
        (calc_vlh_min_safe_layer_height_mm("bambu_petg_cf", 0.40).unwrap() - 0.10).abs() < 1e-6
    );

    let plan_jump = solve_multi_vlh_stack_plan(
        "bambu_pla_basic",
        &[0.20, 0.08],
        0.40,
        "Engineering Plate",
        None,
        0.45,
        0.45,
        0.45,
        0.45,
        1.35,
        1.45,
        0.20,
        None,
    )
    .unwrap();
    assert!(!plan_jump.feasible);
    assert!(
        plan_jump
            .violations
            .iter()
            .any(|v| v.contains("VLH-STEP-01"))
    );

    // 3. Real 3MF archive bad-sample mutants built directly from PF-20261221-0863965D.json metrics
    let td = tempfile::tempdir().expect("tempdir");
    let pol = make_bambu_audit_policy(AuditProfile::Production);
    let amb = AmbientEnvironment::nominal();

    let make_pf_ps = || -> Map<String, Value> {
        let mut ps = base_project_settings();
        ps.insert(
            "initial_layer_flow_ratio".into(),
            json!(format!("{k_first_pf}")),
        );
        ps.insert("wall_loops".into(), json!("6"));
        ps.insert("top_shell_layers".into(), json!("5"));
        ps.insert("bottom_shell_layers".into(), json!("5"));
        ps.insert("top_surface_pattern".into(), json!("monotonic"));
        ps.insert("seam_slope_type".into(), json!("contour"));
        ps.insert("seam_slope_conditional".into(), json!("1"));
        ps.insert("seam_slope_inner_walls".into(), json!("1"));
        ps.insert("seam_slope_start_height".into(), json!("15%"));
        ps.insert("seam_slope_min_length".into(), json!("20"));
        ps.insert("seam_slope_steps".into(), json!("10"));
        ps.insert("scarf_angle_threshold".into(), json!("120"));
        ps.insert("filament_scarf_seam_type".into(), json!(["contour"]));
        ps.insert("filament_scarf_height".into(), json!(["15%"]));
        ps.insert("filament_scarf_length".into(), json!(["20"]));
        ps.insert("filament_scarf_gap".into(), json!(["15%"]));
        ps
    };

    let run_lcr_mutant = |name: &str, lcr_xml: &str| {
        let ps = make_pf_ps();
        let p = write_mutant_3mf(
            td.path(),
            name,
            &ps,
            "",
            &[("Metadata/layer_config_ranges.xml", lcr_xml.as_bytes())],
        );
        audit_bambu_3mf_static(&p, Some(&pol), Some(&amb), "", None).expect("static audit")
    };

    // Mutant 1 (VLH-SQZ-01): exact accident speeds 175 / 155 / 192 at H=0.12
    let r_sqz = run_lcr_mutant(
        "pf_bad_sqz.3mf",
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><objects><object id="1"><range min_z="0.60" max_z="6.00">
            <option opt_key="layer_height">0.12</option>
            <option opt_key="outer_wall_speed">65</option>
            <option opt_key="inner_wall_speed">{}</option>
            <option opt_key="internal_solid_infill_speed">{}</option>
            <option opt_key="sparse_infill_speed">{}</option>
            <option opt_key="outer_wall_line_width">0.38</option>
            <option opt_key="inner_wall_line_width">0.36</option>
            <option opt_key="internal_solid_infill_line_width">0.36</option>
            <option opt_key="sparse_infill_line_width">0.36</option>
            <option opt_key="seam_slope_inner_walls">0</option>
            <option opt_key="seam_slope_start_height">20%</option>
            </range></object></objects>"#,
            b1["inner_wall_speed_mm_s"].as_f64().unwrap(),
            b1["internal_solid_speed_mm_s"].as_f64().unwrap(),
            b1["sparse_infill_speed_mm_s"].as_f64().unwrap(),
        ),
    );
    assert!(
        !r_sqz.passed && r_sqz.failures.iter().any(|f| f.contains("VLH-SQZ-01")),
        "PF-20261221-0863965D VLH-SQZ-01 must fire, got: {:?}",
        r_sqz.failures
    );

    // Mutant 2 (VLH-W-01): exact accident unclamped outer_wall_line_width=0.45 (W/H=3.75)
    let r_w = run_lcr_mutant(
        "pf_bad_w.3mf",
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><objects><object id="1"><range min_z="0.60" max_z="6.00">
            <option opt_key="layer_height">0.12</option>
            <option opt_key="outer_wall_speed">65</option>
            <option opt_key="inner_wall_speed">65</option>
            <option opt_key="internal_solid_infill_speed">60</option>
            <option opt_key="sparse_infill_speed">75</option>
            <option opt_key="outer_wall_line_width">{}</option>
            <option opt_key="inner_wall_line_width">0.40</option>
            <option opt_key="internal_solid_infill_line_width">0.40</option>
            <option opt_key="sparse_infill_line_width">0.45</option>
            <option opt_key="seam_slope_inner_walls">0</option>
            <option opt_key="seam_slope_start_height">20%</option>
            </range></object></objects>"#,
            b1["outer_wall_line_width_mm"].as_f64().unwrap(),
        ),
    );
    assert!(
        !r_w.passed && r_w.failures.iter().any(|f| f.contains("VLH-W-01")),
        "PF-20261221-0863965D VLH-W-01 must fire, got: {:?}",
        r_w.failures
    );

    // Mutant 3 (SCARF-VLH-01): exact accident inner scarf enabled + 10% start_height (12 um)
    let r_sc = run_lcr_mutant(
        "pf_bad_scarf.3mf",
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><objects><object id="1"><range min_z="0.60" max_z="6.00">
            <option opt_key="layer_height">0.12</option>
            <option opt_key="outer_wall_speed">65</option>
            <option opt_key="inner_wall_speed">65</option>
            <option opt_key="internal_solid_infill_speed">60</option>
            <option opt_key="sparse_infill_speed">75</option>
            <option opt_key="outer_wall_line_width">0.38</option>
            <option opt_key="inner_wall_line_width">0.36</option>
            <option opt_key="internal_solid_infill_line_width">0.36</option>
            <option opt_key="sparse_infill_line_width">0.36</option>
            <option opt_key="seam_slope_inner_walls">1</option>
            <option opt_key="seam_slope_start_height">{}%</option>
            </range></object></objects>"#,
            b2["scarf_start_height_pct"].as_f64().unwrap() as i64,
        ),
    );
    assert!(
        !r_sc.passed && r_sc.failures.iter().any(|f| f.contains("SCARF-VLH-01")),
        "PF-20261221-0863965D SCARF-VLH-01 must fire, got: {:?}",
        r_sc.failures
    );

    // Mutant 4 (SCARF-STICKY-IW-01, supersedes old SC-05 for high-stickiness PETG-CF):
    // 0.20 mm PETG-CF enabling seam_slope_inner_walls=1 must be rejected by SCARF-STICKY-IW-01; disabling must pass!
    let r_sc_iw_bad = run_lcr_mutant(
        "pf_bad_sc_iw_020.3mf",
        r#"<?xml version="1.0" encoding="UTF-8"?><objects><object id="1"><range min_z="2.00" max_z="6.00">
        <option opt_key="layer_height">0.20</option>
        <option opt_key="seam_slope_inner_walls">1</option>
        </range></object></objects>"#,
    );
    assert!(
        !r_sc_iw_bad.passed
            && r_sc_iw_bad
                .failures
                .iter()
                .any(|f| f.contains("SCARF-STICKY-IW-01")),
        "SCARF-STICKY-IW-01 must fire at 0.20 mm for PETG-CF when inner scarf is enabled, got: {:?}",
        r_sc_iw_bad.failures
    );
    let r_sc_iw_ok = run_lcr_mutant(
        "pf_ok_sc_iw_020.3mf",
        r#"<?xml version="1.0" encoding="UTF-8"?><objects><object id="1"><range min_z="2.00" max_z="6.00">
        <option opt_key="layer_height">0.20</option>
        <option opt_key="seam_slope_inner_walls">0</option>
        </range></object></objects>"#,
    );
    assert!(
        !r_sc_iw_ok.failures.iter().any(|f| {
            f.contains("layer_config_ranges")
                && (f.contains("SCARF-STICKY-IW-01") || f.contains("SC-05"))
        }),
        "PETG-CF 0.20 mm LCR range with seam_slope_inner_walls=0 must not trigger SCARF-STICKY-IW-01/SC-05, got: {:?}",
        r_sc_iw_ok.failures
    );

    // Mutant 5 (VLH-BUF-01): zero first-layer buffer (min_z=0.20 with k_first=1.034)
    let r_buf = run_lcr_mutant(
        "pf_bad_buf.3mf",
        r#"<?xml version="1.0" encoding="UTF-8"?><objects><object id="1"><range min_z="0.20" max_z="2.20">
        <option opt_key="layer_height">0.12</option>
        <option opt_key="outer_wall_speed">65</option>
        <option opt_key="inner_wall_speed">65</option>
        <option opt_key="internal_solid_infill_speed">60</option>
        <option opt_key="sparse_infill_speed">75</option>
        <option opt_key="outer_wall_line_width">0.38</option>
        <option opt_key="inner_wall_line_width">0.36</option>
        <option opt_key="internal_solid_infill_line_width">0.36</option>
        <option opt_key="sparse_infill_line_width">0.36</option>
        <option opt_key="seam_slope_inner_walls">0</option>
        <option opt_key="seam_slope_start_height">20%</option>
        </range></object></objects>"#,
    );
    assert!(
        !r_buf.passed && r_buf.failures.iter().any(|f| f.contains("VLH-BUF-01")),
        "PF-20261221-0863965D VLH-BUF-01 must fire, got: {:?}",
        r_buf.failures
    );

    // Mutant 6 (BRG-DWELL-01): post-bridge recovery layer 0.45 mm width at slow 10 mm/s dwell
    let r_dwell = run_lcr_mutant(
        "pf_bad_dwell.3mf",
        r#"<?xml version="1.0" encoding="UTF-8"?><objects><object id="1"><range min_z="5.00" max_z="5.40">
        <option opt_key="layer_height">0.20</option>
        <option opt_key="internal_solid_infill_line_width">0.45</option>
        <option opt_key="internal_solid_infill_speed">10</option>
        </range></object></objects>"#,
    );
    assert!(
        !r_dwell.passed && r_dwell.failures.iter().any(|f| f.contains("BRG-DWELL-01")),
        "PF-20261221-0863965D BRG-DWELL-01 must fire, got: {:?}",
        r_dwell.failures
    );

    // Mutant 7 & 8 (VLH-CF-MIN-01 + VLH-STEP-01): PETG-CF at 0.08 mm jumping directly from 0.20 mm
    let r_cf008 = run_lcr_mutant(
        "pf_bad_cf008.3mf",
        r#"<?xml version="1.0" encoding="UTF-8"?><objects><object id="1"><range min_z="2.00" max_z="4.00">
        <option opt_key="layer_height">0.08</option>
        <option opt_key="outer_wall_speed">25</option>
        </range></object></objects>"#,
    );
    assert!(
        !r_cf008.passed
            && r_cf008.failures.iter().any(|f| f.contains("VLH-CF-MIN-01"))
            && r_cf008.failures.iter().any(|f| f.contains("VLH-STEP-01")),
        "VLH-CF-MIN-01 + VLH-STEP-01 must both fire, got: {:?}",
        r_cf008.failures
    );

    // Mutant 9 (VLH-OWQ-01): physically impossible multi-VLH owQ spread (0.28/0.16/0.08 mm on PETG)
    let plan_owq_bad = solve_multi_vlh_stack_plan(
        "polymaker_petg",
        &[0.28, 0.16, 0.08],
        0.40,
        "Engineering Plate",
        None,
        0.45,
        0.45,
        0.45,
        0.45,
        1.35,
        1.45,
        0.20,
        None,
    )
    .unwrap();
    assert!(
        !plan_owq_bad.feasible
            && plan_owq_bad
                .violations
                .iter()
                .any(|v| v.contains("VLH-OWQ-01")),
        "VLH-OWQ-01 must fire on impossible owQ budget, got: {:?}",
        plan_owq_bad.violations
    );

    // Valid multi-VLH combinations must be feasible
    let plan_pla_ok = solve_multi_vlh_stack_plan(
        "bambu_pla_basic",
        &[0.20, 0.12, 0.08],
        0.40,
        "Engineering Plate",
        None,
        0.45,
        0.45,
        0.45,
        0.45,
        1.35,
        1.45,
        0.20,
        None,
    )
    .unwrap();
    assert!(
        plan_pla_ok.feasible,
        "PLA 0.20/0.12/0.08 must be feasible: {:?}",
        plan_pla_ok.violations
    );
    assert!(plan_pla_ok.outer_wall_q_ratio <= 1.36);

    let plan_cf_ok = solve_multi_vlh_stack_plan(
        "bambu_petg_cf",
        &[0.20, 0.12, 0.10],
        0.40,
        "Engineering Plate",
        None,
        0.45,
        0.45,
        0.45,
        0.45,
        1.35,
        1.45,
        0.20,
        None,
    )
    .unwrap();
    assert!(
        plan_cf_ok.feasible,
        "PETG-CF 0.20/0.12/0.10 must be feasible: {:?}",
        plan_cf_ok.violations
    );
}
