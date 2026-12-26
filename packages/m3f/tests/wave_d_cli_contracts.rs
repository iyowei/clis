//! Cross-platform Wave D CLI contract & end-to-end black-box test suite.
//!
//! Runs 100% self-contained on macOS, Linux, and Windows (zero dependency on `solidware`,
//! zero network access, zero Bambu Studio requirement). Verifies EVERY `clis` cross-CLI
//! contract (`lint-cli-contracts.ts` + `lint-cli-json.ts` + `rust-workspace-governance.md`).

use std::io::Write;
use std::path::Path;
use std::process::Command;

use flate2::Compression;
use flate2::write::DeflateEncoder;
use m3f::i18n::{contains_cjk, display_width};
use serde_json::Value;

fn m3f_bin() -> &'static str {
    env!("CARGO_BIN_EXE_m3f")
}

fn run_m3f_isolated(
    args: &[&str],
    home: &Path,
    extra_env: &[(&str, &str)],
) -> (i32, String, String) {
    let mut cmd = Command::new(m3f_bin());
    cmd.args(args)
        .env_remove("M3F_LANG")
        .env_remove("CLIS_LANG")
        .env_remove("M3F_SLICER_BIN")
        .env_remove("M3F_CACHE_DIR")
        .env_remove("CLIS_TEST_OS_LOCALE")
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env("APPDATA", home.join("AppData").join("Roaming"))
        .env("LOCALAPPDATA", home.join("AppData").join("Local"))
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("NO_COLOR", "1")
        .env("TERM", "dumb")
        .env("LC_ALL", "C");
    for &(k, v) in extra_env {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("spawn m3f binary");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn has_ansi(s: &str) -> bool {
    s.contains('\x1b')
}

fn assert_help_contract(label: &str, text: &str, forbid_cjk: bool) {
    assert!(!text.trim().is_empty(), "{label}: empty help");
    assert!(!has_ansi(text), "{label}: ANSI leaked under NO_COLOR=1");
    if forbid_cjk {
        assert!(
            !contains_cjk(text),
            "{label}: CJK leaked in --lang en:\n{text}"
        );
    }
    assert!(
        text.contains("Exit Codes") || text.contains("退出码"),
        "{label}: missing Exit Codes / 退出码 section"
    );
    assert!(
        text.contains("--json"),
        "{label}: missing --json flag documentation"
    );
    let lines: Vec<&str> = text.lines().collect();
    if let Some(div_idx) = lines.iter().position(|l| l.contains("────")) {
        let header_non_empty = lines[..div_idx]
            .iter()
            .filter(|l| !l.trim().is_empty())
            .count();
        assert!(
            header_non_empty <= 2,
            "{label}: header wrapped into {header_non_empty} lines before divider"
        );
    }
    for ln in &lines {
        let w = display_width(ln);
        assert!(w <= 80, "{label}: line width {w} > 80: {ln:?}");
        // Mirror lint-cli-contracts.ts forbidWrappedLines: no `^ {8,}\S`
        let leading_spaces = ln.bytes().take_while(|&b| b == b' ').count();
        if leading_spaces >= 8 && !ln.trim().is_empty() {
            panic!("{label}: soft-wrapped continuation line ({leading_spaces} spaces): {ln:?}");
        }
    }
}

/// Build a minimal valid stored/deflate ZIP archive in pure Rust for cross-platform fixtures.
fn build_zip_bytes(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for &(name, data) in entries {
        let offset = out.len() as u32;
        let crc = crc32fast::hash(data);
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data).unwrap();
        let comp = enc.finish().unwrap();
        let nb = name.as_bytes();

        // Local file header
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes()); // deflate
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(nb);
        out.extend_from_slice(&comp);

        // Central directory header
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
    // EOCD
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

fn build_synthetic_valid_3mf() -> Vec<u8> {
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
    // Closed watertight 20x20x10 mm manifold box (8 vertices, 12 outward-oriented triangles)
    let model = br#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02" xmlns:p="http://schemas.microsoft.com/3dmanufacturing/production/2015/06">
  <resources>
    <object id="1" type="model" p:UUID="11111111-1111-4111-8111-111111111111">
      <mesh>
        <vertices>
          <vertex x="0" y="0" z="0"/>
          <vertex x="20" y="0" z="0"/>
          <vertex x="20" y="20" z="0"/>
          <vertex x="0" y="20" z="0"/>
          <vertex x="0" y="0" z="10"/>
          <vertex x="20" y="0" z="10"/>
          <vertex x="20" y="20" z="10"/>
          <vertex x="0" y="20" z="10"/>
        </vertices>
        <triangles>
          <triangle v1="0" v2="2" v3="1"/>
          <triangle v1="0" v2="3" v3="2"/>
          <triangle v1="4" v2="5" v3="6"/>
          <triangle v1="4" v2="6" v3="7"/>
          <triangle v1="0" v2="1" v3="5"/>
          <triangle v1="0" v2="5" v3="4"/>
          <triangle v1="1" v2="2" v3="6"/>
          <triangle v1="1" v2="6" v3="5"/>
          <triangle v1="2" v2="3" v3="7"/>
          <triangle v1="2" v2="7" v3="6"/>
          <triangle v1="3" v2="0" v3="4"/>
          <triangle v1="3" v2="4" v3="7"/>
        </triangles>
      </mesh>
    </object>
  </resources>
  <build p:UUID="22222222-2222-4222-8222-222222222222">
    <item objectid="1" p:UUID="33333333-3333-4333-8333-333333333333" transform="1 0 0 0 1 0 0 0 1 100 100 0"/>
  </build>
</model>"#;
    let model_settings = br#"<?xml version="1.0" encoding="UTF-8"?>
<config>
  <object id="1">
    <metadata key="name" value="test_box"/>
    <metadata key="extruder" value="1"/>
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
</config>"#;
    let project_settings = br#"{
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
}"#;
    build_zip_bytes(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", rels),
        ("3D/3dmodel.model", model),
        ("Metadata/model_settings.config", model_settings),
        ("Metadata/project_settings.config", project_settings),
    ])
}

#[test]
fn wave_d_version_help_and_80col_bilingual_contracts() {
    let td = tempfile::tempdir().expect("tempdir");
    let home = td.path();
    let expected_ver = env!("CARGO_PKG_VERSION");

    // 1. -V and --version
    for flag in ["-V", "--version"] {
        let (rc, out, err) = run_m3f_isolated(&[flag], home, &[]);
        assert_eq!(rc, 0, "{flag} rc");
        assert!(err.is_empty(), "{flag} stderr: {err}");
        assert_eq!(out.trim(), expected_ver);
    }

    // 2. --version --json
    let (rc, out, err) = run_m3f_isolated(&["--version", "--json"], home, &[]);
    assert_eq!(rc, 0);
    assert!(err.is_empty());
    let v: Value = serde_json::from_str(&out).expect("version json");
    assert_eq!(v["ok"], true);
    assert_eq!(v["version"], expected_ver);

    // 3. --help === -h and all subcommand help pages in zh & en
    let (rc_l, help_l, err_l) = run_m3f_isolated(&["--help"], home, &[]);
    let (rc_s, help_s, err_s) = run_m3f_isolated(&["-h"], home, &[]);
    assert_eq!(rc_l, 0);
    assert_eq!(rc_s, 0);
    assert!(err_l.is_empty() && err_s.is_empty());
    assert_eq!(help_l, help_s, "--help must equal -h byte-for-byte");

    let topics: &[&[&str]] = &[
        &[],
        &["audit"],
        &["build"],
        &["interop"],
        &["roundtrip"],
        &["receipt"],
        &["solve"],
        &["record"],
        &["materials"],
        &["cache"],
        &["doctor"],
        &["lang"],
    ];
    for topic in topics {
        for loc in ["en", "zh"] {
            let mut args: Vec<&str> = topic.to_vec();
            args.extend(["--help", "--lang", loc]);
            let (rc, out, err) = run_m3f_isolated(&args, home, &[]);
            assert_eq!(rc, 0, "{args:?} rc (stderr={err})");
            assert!(err.is_empty(), "{args:?} unexpected stderr: {err}");
            assert_help_contract(&format!("{args:?}"), &out, loc == "en");

            args.push("--json");
            let (rc_j, out_j, err_j) = run_m3f_isolated(&args, home, &[]);
            assert_eq!(rc_j, 0, "{args:?} json rc");
            assert!(err_j.is_empty());
            if loc == "en" {
                assert!(!contains_cjk(&out_j), "{args:?} leaked CJK in JSON");
            }
            let hj: Value = serde_json::from_str(&out_j).expect("help json");
            assert_eq!(hj["ok"], true);
            assert!(hj["help"].as_str().is_some_and(|s| !s.is_empty()));
        }
    }
}

#[test]
fn wave_d_agent_json_error_envelopes_and_lang_contract() {
    let td = tempfile::tempdir().expect("tempdir");
    let home = td.path();

    // Error probes matching lint-cli-json.ts
    let bad_cases: &[(&[&str], &str, bool)] = &[
        (
            &["--unknown-contract-probe", "--json"],
            "INVALID_ARGUMENT",
            false,
        ),
        (
            &["--version", "--unknown-contract-probe", "--json"],
            "INVALID_ARGUMENT",
            false,
        ),
        (
            &["--unknown-contract-probe", "--lang", "en", "--json"],
            "INVALID_ARGUMENT",
            true,
        ),
        (
            &["--json=false", "--version", "--lang", "en", "--json"],
            "INVALID_ARGUMENT",
            true,
        ),
        (
            &[
                "lang",
                "--unknown-contract-probe",
                "--help",
                "--lang",
                "en",
                "--json",
            ],
            "INVALID_ARGUMENT",
            true,
        ),
        (
            &[
                "lang",
                "bogus-pos-probe",
                "--help",
                "--lang",
                "en",
                "--json",
            ],
            "INVALID_ARGUMENT",
            true,
        ),
    ];
    for &(args, expected_code, forbid_cjk) in bad_cases {
        let (rc, out, err) = run_m3f_isolated(args, home, &[]);
        assert_ne!(rc, 0, "{args:?} should fail");
        assert!(
            out.trim().is_empty(),
            "{args:?} stdout must be empty, got: {out}"
        );
        assert!(!has_ansi(&err), "{args:?} stderr leaked ANSI");
        if forbid_cjk {
            assert!(!contains_cjk(&err), "{args:?} stderr leaked CJK: {err}");
        }
        let parsed: Value = serde_json::from_str(err.trim())
            .unwrap_or_else(|e| panic!("{args:?} invalid stderr JSON ({e}): {err}"));
        assert_eq!(parsed["ok"], false);
        assert_eq!(parsed["error"]["code"], expected_code);
        assert!(
            parsed["error"]["message"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        );
    }

    // lang subcommand contract matching lint-cli-json.ts
    let (rc, out, err) = run_m3f_isolated(&["lang", "--json"], home, &[]);
    assert_eq!(rc, 0);
    assert!(err.is_empty());
    let lj: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(lj["ok"], true);
    assert!(matches!(lj["locale"].as_str(), Some("zh" | "en")));

    let (rc, out, err) = run_m3f_isolated(&["--lang", "en", "--json", "lang"], home, &[]);
    assert_eq!(rc, 0);
    assert!(err.is_empty());
    assert!(!contains_cjk(&out));
    let lj2: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(lj2["ok"], true);
    assert_eq!(lj2["locale"], "en");

    // Save zh while CLIS_LANG=en overrides effective locale -> source="suite-env"
    let (rc, out, err) = run_m3f_isolated(
        &["lang", "zh", "--json"],
        home,
        &[("CLIS_LANG", "en"), ("CLIS_TEST_OS_LOCALE", "en")],
    );
    assert_eq!(rc, 0);
    assert!(err.is_empty());
    assert!(!contains_cjk(&out));
    let lj3: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(lj3["ok"], true);
    assert_eq!(lj3["updated"], true);
    assert_eq!(lj3["savedPreference"], "zh");
    assert_eq!(lj3["locale"], "en");
    assert_eq!(lj3["source"], "suite-env");

    // `lang zh --lang en` human output must have zero CJK
    let (rc, out, err) = run_m3f_isolated(
        &["lang", "zh", "--lang", "en"],
        home,
        &[("CLIS_TEST_OS_LOCALE", "en")],
    );
    assert_eq!(rc, 0);
    assert!(err.is_empty());
    assert!(!contains_cjk(&out), "leaked CJK: {out}");
}

#[test]
fn wave_d_doctor_materials_solvers_and_synthetic_e2e_cross_platform() {
    let td = tempfile::tempdir().expect("tempdir");
    let home = td.path();

    // 1. doctor --lang en --json
    let (rc, out, err) = run_m3f_isolated(&["doctor", "--lang", "en", "--json"], home, &[]);
    assert_eq!(rc, 0);
    assert!(err.is_empty());
    assert!(!contains_cjk(&out));
    let doc: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["ok"], true);
    assert_eq!(doc["pure_rust"], true);
    assert_eq!(doc["unsafe_code"], "forbidden");
    assert_eq!(doc["stage1_static_ready"], true);

    // 2. materials --lang en --json
    let (rc, out, err) = run_m3f_isolated(&["materials", "--lang", "en", "--json"], home, &[]);
    assert_eq!(rc, 0);
    assert!(err.is_empty());
    assert!(!contains_cjk(&out));
    let mats: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(mats["ok"], true);
    assert!(mats["materials"].as_array().unwrap().len() >= 10);

    // 3. All 13 physics solvers via CLI --offline --json
    for solver in [
        "ilf",
        "bridge",
        "speed",
        "scarf",
        "warping",
        "tipping",
        "overhang",
        "adhesion",
        "delamination",
        "buildup",
        "chamber",
        "hdt",
        "ambient",
    ] {
        let (rc, out, err) = run_m3f_isolated(&["solve", solver, "--offline", "--json"], home, &[]);
        assert_eq!(rc, 0, "solver {solver} failed: stderr={err} stdout={out}");
        assert!(err.is_empty());
        let sv: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(sv["ok"], true);
        assert_eq!(sv["solver"], solver);
    }

    // 4. Synthetic 3MF end-to-end: interop -> preflight(3) -> record -> preflight(0) -> fail-closed SLICER_NOT_FOUND(4)
    let sample_3mf = home.join("synthetic_box.bambu.3mf");
    std::fs::write(&sample_3mf, build_synthetic_valid_3mf()).unwrap();
    let sample_str = sample_3mf.to_string_lossy().into_owned();
    let ledger_path = home.join("print_readiness.json");
    let ledger_str = ledger_path.to_string_lossy().into_owned();

    // interop
    let (rc, out, err) = run_m3f_isolated(&["interop", &sample_str, "--json"], home, &[]);
    assert_eq!(rc, 0, "synthetic interop failed: {out} {err}");
    let iv: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(iv["passed"], true);
    assert_eq!(iv["total_triangles"], 12);

    // preflight without ledger -> exit 3 (NEEDS_PREREQUISITES)
    let (rc, out, _) = run_m3f_isolated(
        &[
            "audit",
            &sample_str,
            "--track",
            "universal",
            "--context",
            &ledger_str,
            "--offline",
            "--today",
            "2026-12-21",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc, 3, "expected NEEDS_PREREQUISITES (3), got {rc}: {out}");
    let pf0: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(pf0["verdict"], "NEEDS_PREREQUISITES");

    // record dry + enclosure + nozzle HRC + verified calibration
    let (rc, out, err) = run_m3f_isolated(
        &[
            "record",
            "--context",
            &ledger_str,
            "--dry",
            "bambu_petg_cf",
            "--dry-date",
            "2026-12-21",
            "--dry-temp",
            "65",
            "--dry-hours",
            "12",
            "--sealed",
            "--calibration",
            "bambu_petg_cf",
            "--material-type",
            "PETG-CF",
            "--flow",
            "0.95",
            "--pa-k",
            "0.027",
            "--nozzle-temp",
            "255",
            "--mvs",
            "11.5",
            "--verified-physical",
            "--enclosure",
            "enclosed_exhaust_100",
            "--nozzle-hrc",
            "60",
            "--today",
            "2026-12-21",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc, 0, "record failed: {out} {err}");

    // preflight after recording all prerequisites -> no longer NEEDS_PREREQUISITES (3);
    // enters full static physics gate stack (chamber & HDT pass, minimal synthetic config
    // fails closed on missing production keys with structured fix_actions).
    let (rc, out, _) = run_m3f_isolated(
        &[
            "audit",
            &sample_str,
            "--track",
            "universal",
            "--context",
            &ledger_str,
            "--intent",
            "functional_indoor",
            "--offline",
            "--today",
            "2026-12-21",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(
        rc, 1,
        "expected fail-closed FAIL (1) on stripped synthetic config, got {rc}: {out}"
    );
    let pf1: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(pf1["verdict"], "FAIL");
    assert!(pf1["missing_prerequisites"].as_array().unwrap().is_empty());
    assert_eq!(pf1["chamber_reports"][0]["passed"], true);
    assert_eq!(pf1["hdt_reports"][0]["passed"], true);
    assert!(
        !pf1["material_recommendations"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(!pf1["fix_actions"].as_array().unwrap().is_empty());

    // Stage-2 with missing Bambu Studio CLI -> strictly fail-closed exit 4 + SLICER_NOT_FOUND
    let (rc, out, err) = run_m3f_isolated(
        &[
            "audit",
            &sample_str,
            "--track",
            "production",
            "--with-cli",
            "--slicer-bin",
            "/nonexistent/bambu-studio-missing",
            "--offline",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc, 4, "expected SLICER_NOT_FOUND (4), got {rc}");
    assert!(out.trim().is_empty());
    let se: Value = serde_json::from_str(err.trim()).unwrap();
    assert_eq!(se["ok"], false);
    assert_eq!(se["error"]["code"], "SLICER_NOT_FOUND");
}

fn build_synthetic_custom_material_3mf(
    custom_name: &str,
    nozzle_temp_c: &str,
    mvs_mm3s: &str,
) -> Vec<u8> {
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
<model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
  <resources>
    <object id="1" type="model">
      <mesh>
        <vertices>
          <vertex x="0" y="0" z="0"/>
          <vertex x="20" y="0" z="0"/>
          <vertex x="20" y="20" z="0"/>
          <vertex x="0" y="20" z="0"/>
          <vertex x="0" y="0" z="10"/>
          <vertex x="20" y="0" z="10"/>
          <vertex x="20" y="20" z="10"/>
          <vertex x="0" y="20" z="10"/>
        </vertices>
        <triangles>
          <triangle v1="0" v2="2" v3="1"/>
          <triangle v1="0" v2="3" v3="2"/>
          <triangle v1="4" v2="5" v3="6"/>
          <triangle v1="4" v2="6" v3="7"/>
          <triangle v1="0" v2="1" v3="5"/>
          <triangle v1="0" v2="5" v3="4"/>
          <triangle v1="1" v2="2" v3="6"/>
          <triangle v1="1" v2="6" v3="5"/>
          <triangle v1="2" v2="3" v3="7"/>
          <triangle v1="2" v2="7" v3="6"/>
          <triangle v1="3" v2="0" v3="4"/>
          <triangle v1="3" v2="4" v3="7"/>
        </triangles>
      </mesh>
    </object>
  </resources>
  <build>
    <item objectid="1"/>
  </build>
</model>"#;
    let ps = format!(
        r#"{{
  "curr_bed_type": "Engineering Plate",
  "nozzle_diameter": ["0.4"],
  "layer_height": "0.2",
  "initial_layer_print_height": "0.2",
  "filament_type": ["{custom_name}"],
  "filament_settings_id": ["{custom_name}"],
  "filament_vendor": ["Acme"],
  "nozzle_temperature": ["{nozzle_temp_c}"],
  "eng_plate_temp": ["60"],
  "filament_flow_ratio": ["0.98"],
  "filament_max_volumetric_speed": ["{mvs_mm3s}"],
  "wall_loops": "4",
  "sparse_infill_pattern": "gyroid",
  "sparse_infill_density": "20%"
}}"#
    );
    let ms = br#"<?xml version="1.0" encoding="UTF-8"?>
<config>
  <object id="1"><metadata key="extruder" value="1"/></object>
  <plate><metadata key="plater_id" value="1"/><model_instance><metadata key="object_id" value="1"/></model_instance></plate>
</config>"#;
    build_zip_bytes(&[
        ("[Content_Types].xml", ct.as_slice()),
        ("_rels/.rels", rels.as_slice()),
        ("3D/3dmodel.model", model.as_slice()),
        ("Metadata/project_settings.config", ps.as_bytes()),
        ("Metadata/model_settings.config", ms.as_slice()),
    ])
}

#[test]
fn wave_d_regressions_record_custom_tds_intent_hints_en_zero_cjk_and_fail_closed() {
    let td = tempfile::tempdir().unwrap();
    let home = td.path();

    // 1. Custom material TDS + --intent persistence + CUSTOM-TDS-01 & CUSTOM-TDS-02 enforcement
    let custom_3mf = home.join("custom_tds_box.bambu.3mf");
    std::fs::write(
        &custom_3mf,
        build_synthetic_custom_material_3mf("AcmeSpecialBio", "250", "22"),
    )
    .unwrap();
    let custom_str = custom_3mf.to_string_lossy().into_owned();
    let ledger = home.join("custom_ledger.json");
    let ledger_str = ledger.to_string_lossy().into_owned();

    // Record custom TDS + intent + drying + verified calibration + enclosure (using BOTH canonical & alias flags)
    let (rc, out, err) = run_m3f_isolated(
        &[
            "record",
            "--context",
            &ledger_str,
            "--custom-material",
            "AcmeSpecialBio",
            "--base-family",
            "PLA",
            "--temp-min",
            "195",
            "--temp-max",
            "215",
            "--hdt",
            "55",
            "--mvs",
            "14",
            "--fiber",
            "--intent",
            "functional_outdoor_warm",
            "--dry",
            "AcmeSpecialBio",
            "--dry-date",
            "2026-12-21",
            "--dry-temp",
            "55",
            "--dry-hours",
            "8",
            "--sealed",
            "--calibration",
            "AcmeSpecialBio",
            "--material-type",
            "PLA",
            "--flow",
            "0.98",
            "--pa-k",
            "0.020",
            "--temp",
            "250",
            "--verified",
            "--enclosure",
            "door_open_or_lid_vented",
            "--nozzle-hrc",
            "60",
            "--today",
            "2026-12-21",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc, 0, "record custom TDS + intent failed: {out} {err}");
    assert!(!contains_cjk(&out), "CJK leaked in record --lang en: {out}");

    // Verify ledger actually persisted canonical temp_window_c, mvs_04mm, is_fiber_filled, and default_print_intent
    let ledger_val: Value =
        serde_json::from_str(&std::fs::read_to_string(&ledger).unwrap()).unwrap();
    assert_eq!(
        ledger_val["shop_floor_context"]["default_print_intent"],
        "functional_outdoor_warm"
    );
    let cm = &ledger_val["shop_floor_context"]["custom_materials"]["AcmeSpecialBio"];
    assert_eq!(cm["temp_window_c"], serde_json::json!([195.0, 215.0]));
    assert_eq!(cm["mvs_04mm"], 14.0);
    assert_eq!(cm["is_fiber_filled"], true);

    // Run audit WITHOUT passing --intent on CLI (must honor saved default_print_intent and trigger CUSTOM-TDS-01/02 + HDT-01!)
    let (rc, out, err) = run_m3f_isolated(
        &[
            "audit",
            &custom_str,
            "--track",
            "universal",
            "--context",
            &ledger_str,
            "--offline",
            "--today",
            "2026-12-21",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc, 1, "expected FAIL (1) on CUSTOM-TDS-01/02: {out} {err}");
    assert!(
        !contains_cjk(&out),
        "CJK leaked in audit --lang en --json: {out}"
    );
    let av: Value = serde_json::from_str(&out).unwrap();
    assert!(av["missing_prerequisites"].as_array().unwrap().is_empty());
    let fails_joined = av["failures"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|v| v.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        fails_joined.contains("CUSTOM-TDS-01"),
        "missing CUSTOM-TDS-01 in failures: {fails_joined}"
    );
    assert!(
        fails_joined.contains("CUSTOM-TDS-02"),
        "missing CUSTOM-TDS-02 in failures: {fails_joined}"
    );
    assert!(
        fails_joined.contains("HDT-01"),
        "missing HDT-01 (from saved default_print_intent=functional_outdoor_warm): {fails_joined}"
    );

    // 2. Verify emitted record_hint commands actually execute cleanly without INVALID_ARGUMENT!
    let sample_3mf = home.join("hint_box.bambu.3mf");
    std::fs::write(&sample_3mf, build_synthetic_valid_3mf()).unwrap();
    let sample_str = sample_3mf.to_string_lossy().into_owned();
    let hint_ledger = home.join("hint_ledger.json");
    let hint_ledger_str = hint_ledger.to_string_lossy().into_owned();
    let (rc, out, _) = run_m3f_isolated(
        &[
            "audit",
            &sample_str,
            "--context",
            &hint_ledger_str,
            "--offline",
            "--today",
            "2026-12-21",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc, 3, "expected NEEDS_PREREQUISITES (3), got {rc}: {out}");
    assert!(
        !contains_cjk(&out),
        "CJK leaked in NEEDS_PREREQUISITES --lang en --json: {out}"
    );
    let hv: Value = serde_json::from_str(&out).unwrap();
    let detail_s = hv["detail"].as_str().unwrap_or("");
    assert!(
        detail_s.starts_with("[NEEDS_PREREQUISITES]"),
        "English NEEDS_PREREQUISITES detail malformed: {detail_s}"
    );
    assert!(
        !out.contains("deterministic engineering audit violation")
            && !out.contains("file or resource missing/unreadable"),
        "English NEEDS_PREREQUISITES fell back to generic stub text: {out}"
    );
    for q in hv["missing_prerequisites"].as_array().unwrap() {
        for opt in q["options"].as_array().unwrap() {
            let lbl = opt["label"].as_str().unwrap_or("");
            assert!(
                lbl.len() >= 10 && !lbl.starts_with('('),
                "English prerequisite option label malformed: {opt}"
            );
        }
        let hint = q["record_hint"].as_str().unwrap();
        if let Some(rest) = hint.strip_prefix("m3f ") {
            let mut toks: Vec<&str> = rest.split_whitespace().collect();
            toks.push("--json");
            let (hrc, hout, herr) = run_m3f_isolated(&toks, home, &[]);
            assert_eq!(
                hrc, 0,
                "emitted record_hint failed to execute: `{hint}` -> rc={hrc} out={hout} err={herr}"
            );
        }
    }

    // 3. receipt verify --check-slicer-version with missing slicer -> MUST fail closed (exit 4, SLICER_NOT_FOUND)!
    let dummy_receipt = home.join("dummy_receipt.json");
    std::fs::write(&dummy_receipt, r#"{"schema_version":1,"slicer_version":"02.09.02.65","passed":true,"plates":[{"plate_id":1,"passed":true}]}"#).unwrap();
    let (rc, out, err) = run_m3f_isolated(
        &[
            "receipt",
            "verify",
            &sample_str,
            &dummy_receipt.to_string_lossy(),
            "--check-slicer-version",
            "--slicer-bin",
            "/nonexistent/bambu-slicer-bin",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(
        rc, 4,
        "receipt verify --check-slicer-version must fail closed exit 4, got {rc}: out={out} err={err}"
    );
    assert!(out.trim().is_empty());
    assert!(!contains_cjk(&err));
    let rerr: Value = serde_json::from_str(err.trim()).unwrap();
    assert_eq!(rerr["ok"], false);
    assert_eq!(rerr["error"]["code"], "SLICER_NOT_FOUND");

    // 4. POSIX `--` separator + spaces & Unicode in file path
    let sub_dir = home.join("dir with spaces 测试");
    std::fs::create_dir_all(&sub_dir).unwrap();
    let dash_file = sub_dir.join("-leading-dash 3mf.bambu.3mf");
    std::fs::write(&dash_file, build_synthetic_valid_3mf()).unwrap();
    let (rc, out, err) = run_m3f_isolated(
        &[
            "interop",
            "--lang",
            "en",
            "--json",
            "--",
            &dash_file.to_string_lossy(),
        ],
        home,
        &[],
    );
    assert_eq!(
        rc, 0,
        "interop with `--` + spaces/Unicode failed: {out} {err}"
    );
    assert!(
        !contains_cjk(&out),
        "CJK leaked in interop --lang en: {out}"
    );

    // 5. Missing file error under --lang en -> zero CJK + FILE_NOT_FOUND
    let (rc, out, err) = run_m3f_isolated(
        &[
            "interop",
            &home.join("no_such_archive.3mf").to_string_lossy(),
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc, 1);
    assert!(out.trim().is_empty());
    assert!(
        !contains_cjk(&err),
        "CJK leaked in FILE_NOT_FOUND error: {err}"
    );
    let nfe: Value = serde_json::from_str(err.trim()).unwrap();
    assert_eq!(nfe["error"]["code"], "FILE_NOT_FOUND");

    // 6. --profile mechanical_fit, --profile prototype, --track repo_production, --with-gcode, --roundtrip
    for extra in [
        vec!["--profile", "mechanical_fit"],
        vec!["--profile", "prototype"],
        vec!["--track", "repo_production"],
    ] {
        let mut a = vec!["audit", &sample_str, "--offline", "--lang", "en", "--json"];
        a.extend(extra);
        let (rc, out, err) = run_m3f_isolated(&a, home, &[]);
        assert!(
            rc == 0 || rc == 1,
            "unexpected rc={rc} for {a:?}: out={out} err={err}"
        );
        assert!(!contains_cjk(&out), "CJK leaked for {a:?}: {out}");
    }
    for stage2_flag in ["--with-gcode", "--roundtrip"] {
        let (rc, out, err) = run_m3f_isolated(
            &[
                "audit",
                &sample_str,
                "--track",
                "production",
                stage2_flag,
                "--slicer-bin",
                "/nonexistent/missing-slicer",
                "--offline",
                "--lang",
                "en",
                "--json",
            ],
            home,
            &[],
        );
        assert_eq!(
            rc, 4,
            "{stage2_flag} must fail closed exit 4, got {rc}: {out} {err}"
        );
        assert!(!contains_cjk(&err));
    }

    // 7. solve: all 13 solvers under --lang en --json have zero CJK, delamination has distinct inverse,
    //    --line-width 0.42 is NOT silently clamped to 0.45, and invalid args emit zero-CJK error
    for solver in [
        "ilf",
        "bridge",
        "speed",
        "scarf",
        "warping",
        "tipping",
        "overhang",
        "adhesion",
        "delamination",
        "buildup",
        "chamber",
        "hdt",
        "ambient",
    ] {
        let (rc, out, err) = run_m3f_isolated(
            &["solve", solver, "--offline", "--lang", "en", "--json"],
            home,
            &[],
        );
        assert_eq!(rc, 0, "solve {solver} failed: {out} {err}");
        assert!(
            !contains_cjk(&out),
            "CJK leaked in `solve {solver} --lang en --json`: {out}"
        );
    }
    let (_, out_delam, _) = run_m3f_isolated(
        &["solve", "delamination", "--lang", "en", "--json"],
        home,
        &[],
    );
    let vd: Value = serde_json::from_str(&out_delam).unwrap();
    assert!(
        vd["result"]["delamination_geometry_inverse"].is_object(),
        "solve delamination must include delamination_geometry_inverse"
    );
    let (_, out_ilf_42, _) = run_m3f_isolated(
        &[
            "solve",
            "ilf",
            "--line-width",
            "0.42",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    let (_, out_ilf_50, _) = run_m3f_isolated(
        &[
            "solve",
            "ilf",
            "--line-width",
            "0.50",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_ne!(
        out_ilf_42, out_ilf_50,
        "solve ilf must honor explicit --line-width 0.42 instead of clamping"
    );
    let (rc, _, err) = run_m3f_isolated(
        &["solve", "ilf", "--nozzle", "0", "--lang", "en", "--json"],
        home,
        &[],
    );
    assert_eq!(rc, 1);
    assert!(!contains_cjk(&err), "CJK leaked in solve error: {err}");

    // 8. io_util security: bounded read rejects oversized file & private write/dir refuses symlinks
    let big_file = home.join("oversized.bin");
    std::fs::write(&big_file, vec![0u8; 2048]).unwrap();
    assert!(m3f::io_util::read_bounded_bytes(&big_file, 1024).is_err());
    assert!(m3f::io_util::read_bounded_bytes(&big_file, 2048).is_ok());

    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let real_target = home.join("real_target.txt");
        std::fs::write(&real_target, "keep").unwrap();
        let sym_file = home.join("sym_target.txt");
        symlink(&real_target, &sym_file).unwrap();
        assert!(m3f::io_util::write_private_atomic(&sym_file, b"evil").is_err());
        assert!(m3f::io_util::read_bounded_utf8_nofollow(&sym_file, 1024).is_err());
        assert_eq!(std::fs::read_to_string(&real_target).unwrap(), "keep");

        let real_dir = home.join("real_dir");
        std::fs::create_dir(&real_dir).unwrap();
        let sym_dir = home.join("sym_dir");
        symlink(&real_dir, &sym_dir).unwrap();
        assert!(m3f::io_util::ensure_private_dir(&sym_dir).is_err());
    }

    // 9. Strict 3MF interop must fail closed on empty meshes (<mesh><vertices/><triangles/></mesh> and <mesh/>)
    for (label, mesh_xml) in [
        ("empty_tags", "<mesh><vertices/><triangles/></mesh>"),
        ("self_closing", "<mesh/>"),
    ] {
        let model_xml = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
  <resources>
    <object id="1" type="model">{mesh_xml}</object>
  </resources>
  <build><item objectid="1"/></build>
</model>"#
        );
        let empty_3mf = home.join(format!("empty_mesh_{label}.3mf"));
        std::fs::write(
            &empty_3mf,
            build_zip_bytes(&[
                (
                    "[Content_Types].xml",
                    br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/></Types>"#.as_slice(),
                ),
                (
                    "_rels/.rels",
                    br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel-1" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#.as_slice(),
                ),
                ("3D/3dmodel.model", model_xml.as_bytes()),
            ]),
        )
        .unwrap();
        let (rc, out, err) = run_m3f_isolated(
            &[
                "interop",
                &empty_3mf.to_string_lossy(),
                "--lang",
                "en",
                "--json",
            ],
            home,
            &[],
        );
        assert_eq!(rc, 1, "empty mesh ({label}) must fail interop: {out} {err}");
        assert!(
            !contains_cjk(&out),
            "CJK leaked in empty-mesh interop: {out}"
        );
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["passed"], false);
        assert_eq!(v["strict_3mf_passed"], false);
        assert!(
            v["failures"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f.as_str().unwrap_or("").contains("verts=0")),
            "empty mesh ({label}) must report verts=0, got: {out}"
        );
    }

    // 10. Spaces & Unicode paths + Windows verbatim prefix hygiene
    let unicode_dir = home.join("dir with spaces").join("测试目录");
    std::fs::create_dir_all(&unicode_dir).unwrap();
    let unicode_3mf = unicode_dir.join("测试 box 01.bambu.3mf");
    std::fs::write(&unicode_3mf, build_synthetic_valid_3mf()).unwrap();
    let (rc, out, err) = run_m3f_isolated(
        &["interop", &unicode_3mf.to_string_lossy(), "--json"],
        home,
        &[],
    );
    assert_eq!(rc, 0, "unicode/space path interop failed: {out} {err}");
    let uv: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(uv["passed"], true);
    let path_str = uv["archive_path"].as_str().unwrap_or("");
    assert!(!path_str.is_empty(), "missing archive_path in {out}");
    assert!(
        !path_str.starts_with(r"\\?\"),
        "interop JSON leaked Windows verbatim prefix: {path_str}"
    );
}

#[cfg(unix)]
#[test]
fn wave_d_live_sigint_exits_130_with_localized_json_cancelled() {
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    let td = tempfile::tempdir().unwrap();
    let home = td.path();

    // Build a large valid synthetic 3MF (~350k vertices) so m3f spends >200ms parsing/checking
    // even in --release mode, giving deterministic time to deliver a real OS SIGINT (`kill -INT`).
    let mut xml = String::with_capacity(18_000_000);
    xml.push_str(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<model unit="millimeter" xml:lang="en-US" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02">
  <resources><object id="1" type="model"><mesh><vertices>"#,
    );
    for i in 0..350_000 {
        xml.push_str(&format!(
            r#"<vertex x="{}.1" y="{}.2" z="{}.3"/>"#,
            i % 100,
            (i / 100) % 100,
            i / 10_000
        ));
    }
    xml.push_str("</vertices><triangles>");
    for i in 0..349_990 {
        xml.push_str(&format!(
            r#"<triangle v1="{}" v2="{}" v3="{}"/>"#,
            i,
            i + 1,
            i + 2
        ));
    }
    xml.push_str(
        "</triangles></mesh></object></resources><build><item objectid=\"1\"/></build></model>",
    );
    let big_3mf = home.join("sigint_target.3mf");
    std::fs::write(
        &big_3mf,
        build_zip_bytes(&[
            (
                "[Content_Types].xml",
                br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/></Types>"#.as_slice(),
            ),
            (
                "_rels/.rels",
                br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel-1" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#.as_slice(),
            ),
            ("3D/3dmodel.model", xml.as_bytes()),
        ]),
    )
    .unwrap();

    for (lang_flag, expect_cjk) in [("en", false), ("zh", true)] {
        let mut hit_130 = false;
        for delay_ms in [15u64, 30, 50, 80] {
            let mut child = Command::new(m3f_bin())
                .args([
                    "interop",
                    &big_3mf.to_string_lossy(),
                    "--lang",
                    lang_flag,
                    "--json",
                ])
                .env("HOME", home)
                .env("NO_COLOR", "1")
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn m3f for SIGINT test");

            std::thread::sleep(Duration::from_millis(delay_ms));
            let pid = child.id().to_string();
            let _ = Command::new("kill").args(["-INT", &pid]).status();

            let deadline = Instant::now() + Duration::from_secs(10);
            let status = loop {
                if let Some(st) = child.try_wait().unwrap() {
                    break st;
                }
                if Instant::now() > deadline {
                    let _ = child.kill();
                    panic!("m3f did not terminate after SIGINT");
                }
                std::thread::sleep(Duration::from_millis(10));
            };
            let out = child.wait_with_output().unwrap();
            let code = status.code().unwrap_or(-1);
            let stdout_s = String::from_utf8_lossy(&out.stdout);
            let stderr_s = String::from_utf8_lossy(&out.stderr);
            if code == 130 {
                assert!(
                    stdout_s.trim().is_empty(),
                    "SIGINT must leave stdout empty, got: {stdout_s}"
                );
                let parsed: Value = serde_json::from_str(stderr_s.trim())
                    .unwrap_or_else(|e| panic!("invalid SIGINT stderr JSON ({e}): {stderr_s}"));
                assert_eq!(parsed["ok"], false);
                assert_eq!(parsed["error"]["code"], "CANCELLED");
                let msg = parsed["error"]["message"].as_str().unwrap_or("");
                assert_eq!(
                    contains_cjk(msg),
                    expect_cjk,
                    "SIGINT message locale mismatch for --lang {lang_flag}: {msg}"
                );
                hit_130 = true;
                break;
            }
        }
        assert!(
            hit_130,
            "failed to trigger exit 130 SIGINT handler for --lang {lang_flag}"
        );
    }
}

#[test]
fn wave_d_blueprint_solve_topics_and_policy_ambient_json() {
    let td = tempfile::tempdir().expect("tempdir");
    let home = td.path();

    // All 7 Blueprint Section C canonical solver topic names + short aliases
    for topic in [
        "initial-layer-flow",
        "ilf",
        "bridge",
        "vlh-safe-speed",
        "vlh",
        "overhang-cooling",
        "overhang",
        "interlayer-adhesion",
        "adhesion",
        "safe-speed",
        "speed",
        "scarf-seam",
        "scarf",
        "warping",
        "tipping",
        "delamination",
        "buildup",
        "chamber",
        "hdt",
        "ambient",
    ] {
        let (rc, out, err) = run_m3f_isolated(
            &[
                "solve",
                topic,
                "--material",
                "PETG-CF",
                "--offline",
                "--lang",
                "en",
                "--json",
            ],
            home,
            &[],
        );
        assert_eq!(rc, 0, "solve {topic} failed: out={out} err={err}");
        assert!(err.is_empty(), "solve {topic} stderr: {err}");
        assert!(
            !contains_cjk(&out),
            "solve {topic} --lang en leaked CJK: {out}"
        );
        let parsed: Value = serde_json::from_str(&out).expect("valid solver JSON");
        assert_eq!(parsed["ok"], true);
        assert!(parsed["result"].is_object());
    }

    // Multi-height vlh-safe-speed with --heights 0.20,0.12,0.08
    let (rc, out, err) = run_m3f_isolated(
        &[
            "solve",
            "vlh-safe-speed",
            "--material",
            "bambu_pla_basic",
            "--heights",
            "0.20,0.12,0.08",
            "--offline",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc, 0, "vlh-safe-speed multi-height failed: {err}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["result"]["multi_vlh_stack_plan"]["feasible"], true);
    assert_eq!(
        v["result"]["multi_vlh_stack_plan"]["bands"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    // Custom --policy-json & --ambient-json override test
    let sample_3mf = home.join("policy_override.3mf");
    std::fs::write(&sample_3mf, build_synthetic_valid_3mf()).unwrap();
    let pol_path = home.join("custom_policy.json");
    std::fs::write(
        &pol_path,
        r#"{"forbid_brim": true, "forbid_support": true, "enforce_3mf_interop": true}"#,
    )
    .unwrap();
    let amb_path = home.join("custom_ambient.json");
    std::fs::write(
        &amb_path,
        r#"{"indoor_temp_c": 22.0, "indoor_rh_pct": 42.0, "source": "custom_test"}"#,
    )
    .unwrap();
    let (rc, out, err) = run_m3f_isolated(
        &[
            "audit",
            &sample_3mf.to_string_lossy(),
            "--policy-json",
            &pol_path.to_string_lossy(),
            "--ambient-json",
            &amb_path.to_string_lossy(),
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert!(rc == 0 || rc == 1, "unexpected exit code {rc}: {err}");
    assert!(err.is_empty(), "unexpected stderr: {err}");
    assert!(!contains_cjk(&out), "--lang en leaked CJK: {out}");
    let parsed: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["track"], "production");

    // Track 2 `--offline --context <ledger>` must honor `manifest.ambient_snapshot` (never clobber with nominal_default)
    let ledger_path = home.join("readiness_with_ambient.json");
    std::fs::write(
        &ledger_path,
        r#"{
  "schema_version": 1,
  "ambient_snapshot": {
    "outdoor_temp_c": 2.0,
    "outdoor_rh_pct": 85.0,
    "ambient_temp_c": 14.0,
    "ambient_rh_pct": 70.0,
    "source": "readiness_snapshot"
  },
  "shop_floor_context": {
    "enclosure_state": "enclosed_exhaust_100",
    "print_intent": "functional_indoor",
    "nozzle_hrc": 60
  },
  "filament_dry_records": {
    "bambu_petg_cf": {
      "filament_key": "bambu_petg_cf",
      "dried_at": "2026-12-21",
      "drying_temp_c": 65.0,
      "drying_hours": 12.0,
      "sealed_container": true
    }
  }
}"#,
    )
    .unwrap();
    let (rc_amb, out_amb, err_amb) = run_m3f_isolated(
        &[
            "audit",
            &sample_3mf.to_string_lossy(),
            "--track",
            "universal",
            "--context",
            &ledger_path.to_string_lossy(),
            "--enclosure",
            "enclosed_exhaust_100",
            "--intent",
            "functional_indoor",
            "--offline",
            "--allow-uncalibrated-trial",
            "--today",
            "2026-12-21",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert!(
        rc_amb == 0 || rc_amb == 1 || rc_amb == 2,
        "Track 2 with ledger ambient_snapshot rc={rc_amb}, err={err_amb}"
    );
    assert!(!contains_cjk(&out_amb), "Track 2 EN leaked CJK: {out_amb}");
    let v_amb: Value = serde_json::from_str(&out_amb).unwrap();
    assert_eq!(
        v_amb["auto_extracted"]["ambient_source"].as_str(),
        Some("readiness_snapshot"),
        "Track 2 --offline must honor ledger ambient_snapshot, got: {}",
        v_amb["auto_extracted"]
    );
    assert_eq!(
        v_amb["auto_extracted"]["ambient_outdoor_temp_c"].as_f64(),
        Some(2.0)
    );
    assert_eq!(
        v_amb["auto_extracted"]["ambient_outdoor_rh_pct"].as_f64(),
        Some(85.0)
    );

    // EN error localization regression: `solve bridge --layer-height 0 --lang en --json` must not truncate to `"> 0"`
    let (rc_brg, out_brg, err_brg) = run_m3f_isolated(
        &[
            "solve",
            "bridge",
            "--layer-height",
            "0",
            "--offline",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc_brg, 1);
    assert!(out_brg.trim().is_empty());
    assert!(!contains_cjk(&err_brg));
    let v_brg: Value = serde_json::from_str(err_brg.trim()).unwrap();
    let msg_brg = v_brg["error"]["message"].as_str().unwrap_or("");
    assert!(
        msg_brg.contains("strictly positive") && msg_brg != "> 0",
        "unexpected truncated EN error message: {msg_brg:?}"
    );

    // `roundtrip --no-default-ignore-prefixes` parses cleanly and fails closed on missing slicer
    let (rc_rt, _out_rt, err_rt) = run_m3f_isolated(
        &[
            "roundtrip",
            &sample_3mf.to_string_lossy(),
            "--no-default-ignore-prefixes",
            "--slicer-bin",
            &home.join("nonexistent-slicer").to_string_lossy(),
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc_rt, 4);
    let v_rt: Value = serde_json::from_str(err_rt.trim()).unwrap();
    assert_eq!(v_rt["error"]["code"], "SLICER_NOT_FOUND");
}

fn make_binary_stl_box_bytes(dx: f32, dy: f32, dz: f32) -> Vec<u8> {
    let v = [
        [0.0f32, 0.0, 0.0],
        [dx, 0.0, 0.0],
        [dx, dy, 0.0],
        [0.0, dy, 0.0],
        [0.0, 0.0, dz],
        [dx, 0.0, dz],
        [dx, dy, dz],
        [0.0, dy, dz],
    ];
    let tris = [
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [1, 2, 6],
        [1, 6, 5],
        [2, 3, 7],
        [2, 7, 6],
        [3, 0, 4],
        [3, 4, 7],
    ];
    let mut out = vec![0u8; 80];
    out.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for t in tris {
        out.extend_from_slice(&[0u8; 12]);
        for idx in t {
            for c in v[idx] {
                out.extend_from_slice(&c.to_le_bytes());
            }
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out
}

#[test]
fn wave_d_cache_ttl_build_batch_parallel_and_human_copy_contracts() {
    let td = tempfile::tempdir().unwrap();
    let home = td.path();
    let cache_dir = home.join("custom_cache");
    let cache_dir_str = cache_dir.to_string_lossy().into_owned();

    // 1. Human-readable `m3f doctor` must NEVER leak raw Rust attributes or internal phase jargon
    for loc in ["zh", "en"] {
        let (rc, out, err) = run_m3f_isolated(&["doctor", "--lang", loc], home, &[]);
        assert_eq!(rc, 0, "doctor {loc} failed: {err}");
        assert!(err.is_empty());
        assert!(!has_ansi(&out));
        for forbidden in [
            "#![forbid",
            "unsafe_code",
            "Stage-1",
            "Stage-2",
            "fail-closed",
        ] {
            assert!(
                !out.contains(forbidden),
                "doctor ({loc}) leaked developer jargon {forbidden:?}:\n{out}"
            );
        }
        if loc == "en" {
            assert!(!contains_cjk(&out), "doctor EN leaked CJK:\n{out}");
        }
    }

    // 2. Did-you-mean suggestion on typo subcommand
    let (rc, _out, err) = run_m3f_isolated(&["audti", "--lang", "en", "--json"], home, &[]);
    assert_eq!(rc, 1);
    let err_j: Value = serde_json::from_str(err.trim()).unwrap();
    assert!(
        err_j["error"]["message"]
            .as_str()
            .unwrap_or("")
            .contains("m3f audit")
    );

    // 3. Cache governance lifecycle: status -> ttl 14d -> ttl 12小时 -> ttl never -> ttl default -> max-size -> clean
    let env_cache = [("M3F_CACHE_DIR", cache_dir_str.as_str())];
    let (rc, out, err) = run_m3f_isolated(&["cache", "--json", "--lang", "en"], home, &env_cache);
    assert_eq!(rc, 0, "cache status err={err}");
    let cs: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(cs["ok"], true);
    assert_eq!(cs["cache"]["ttl_secs"], 7 * 86_400);
    assert_eq!(cs["cache"]["max_size_mb"], 512);

    let (rc, out, _) = run_m3f_isolated(
        &["cache", "ttl", "14d", "--json", "--lang", "en"],
        home,
        &env_cache,
    );
    assert_eq!(rc, 0);
    let t1: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(t1["ttl_secs"], 14 * 86_400);
    assert_eq!(t1["source"], "config");

    // Chinese duration input works effortlessly too!
    let (rc, out, _) = run_m3f_isolated(
        &["cache", "ttl", "12小时", "--json", "--lang", "zh"],
        home,
        &env_cache,
    );
    assert_eq!(rc, 0);
    let t2: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(t2["ttl_secs"], 12 * 3_600);

    // Env override beats saved config
    let (rc, out, _) = run_m3f_isolated(
        &["cache", "ttl", "--json", "--lang", "en"],
        home,
        &[
            ("M3F_CACHE_DIR", cache_dir_str.as_str()),
            ("M3F_CACHE_TTL", "3d"),
        ],
    );
    assert_eq!(rc, 0);
    let t_env: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(t_env["ttl_secs"], 3 * 86_400);
    assert_eq!(t_env["source"], "env");

    // Reset back to default & test clean
    let slice_dir = cache_dir.join("slice_cache");
    std::fs::create_dir_all(&slice_dir).unwrap();
    std::fs::write(
        slice_dir.join("dummy_entry.json"),
        b"{\"version\":\"m3f-slice-cache-v1\"}",
    )
    .unwrap();
    let (rc, out, _) = run_m3f_isolated(
        &["cache", "clean", "--json", "--lang", "en"],
        home,
        &env_cache,
    );
    assert_eq!(rc, 0);
    let cl: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(cl["report"]["removed_entries"], 1);

    // Invalid TTL rejected cleanly
    let (rc, _, err) = run_m3f_isolated(
        &["cache", "ttl", "bogus", "--json", "--lang", "en"],
        home,
        &env_cache,
    );
    assert_eq!(rc, 1);
    assert!(!contains_cjk(&err));

    // 4. `m3f build` fails closed (rc=3) when no hardware profile is configured, then succeeds after `m3f hardware set`
    let stl_a = home.join("box_a.stl");
    let stl_tall = home.join("tall_pin.stl");
    std::fs::write(&stl_a, make_binary_stl_box_bytes(40.0, 30.0, 12.0)).unwrap();
    // Tall slender pin (8x8x60 mm -> H/D_eq > 6) must auto-trigger per-object brim & accel clamp!
    std::fs::write(&stl_tall, make_binary_stl_box_bytes(8.0, 8.0, 60.0)).unwrap();

    let (rc_need, out_need, _) = run_m3f_isolated(
        &[
            "build",
            &stl_a.to_string_lossy(),
            "--dry-run",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(
        rc_need, 3,
        "unconfigured hardware must fail closed with rc=3"
    );
    let need_j: Value = serde_json::from_str(&out_need).unwrap();
    assert_eq!(need_j["verdict"], "NEEDS_PREREQUISITES");

    let (rc_hw, _, err_hw) = run_m3f_isolated(
        &[
            "hardware",
            "set",
            "--printer",
            "bambu_p2s",
            "--hotend",
            "bambu_tungsten_carbide_04",
            "--plate",
            "engineering_plate",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc_hw, 0, "hardware set failed: {err_hw}");

    // Dry-run plan (now reads persisted hardware profile automatically!)
    let (rc, out, err) = run_m3f_isolated(
        &[
            "build",
            &stl_a.to_string_lossy(),
            &stl_tall.to_string_lossy(),
            "--dry-run",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc, 0, "build dry-run failed: {err}");
    assert!(!contains_cjk(&out), "build dry-run EN leaked CJK:\n{out}");
    let plan_j: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(plan_j["dry_run"], true);
    assert_eq!(plan_j["part_count"], 2);
    assert_eq!(plan_j["parts"][1]["recommended_brim"], "outer_only");

    // Full build -> deterministic 3MF -> interop pass -> batch parallel audit -j 0 === -j 1
    let built_1 = home.join("built_1.bambu.3mf");
    let built_2 = home.join("built_2.bambu.3mf");
    for target in [&built_1, &built_2] {
        let (rc, out, err) = run_m3f_isolated(
            &[
                "build",
                &stl_a.to_string_lossy(),
                &stl_tall.to_string_lossy(),
                "-o",
                &target.to_string_lossy(),
                "--stock",
                "titan_gray_petg_cf",
                "--project-tag",
                "demo",
                "--lang",
                "en",
                "--json",
            ],
            home,
            &[],
        );
        assert_eq!(rc, 0, "build failed: {err} {out}");
        assert!(!contains_cjk(&out), "build EN leaked CJK:\n{out}");
        let bj: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(bj["interop_passed"], true);
        assert_eq!(bj["part_count"], 2);
    }
    assert_eq!(
        std::fs::read(&built_1).unwrap(),
        std::fs::read(&built_2).unwrap(),
        "m3f build must be byte-for-byte deterministic"
    );

    // Repack existing 3MF via `m3f build`
    let repacked = home.join("repacked.bambu.3mf");
    let (rc, out, err) = run_m3f_isolated(
        &[
            "build",
            &built_1.to_string_lossy(),
            "-o",
            &repacked.to_string_lossy(),
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc, 0, "repack 3mf failed: {err} {out}");

    // 5. Batch parallel multi-file `interop` & `audit`: `-j 0` === `-j 1` byte-for-byte
    let b1_s = built_1.to_string_lossy().into_owned();
    let b2_s = built_2.to_string_lossy().into_owned();
    let (rc0, out0, err0) = run_m3f_isolated(
        &["interop", &b1_s, &b2_s, "-j", "0", "--lang", "en", "--json"],
        home,
        &[],
    );
    let (rc1, out1, err1) = run_m3f_isolated(
        &["interop", &b1_s, &b2_s, "-j", "1", "--lang", "en", "--json"],
        home,
        &[],
    );
    assert_eq!(rc0, 0, "batch interop -j 0 failed: {err0}");
    assert_eq!(rc1, 0, "batch interop -j 1 failed: {err1}");
    assert_eq!(
        out0, out1,
        "batch interop -j 0 must equal -j 1 byte-for-byte"
    );
    let ij: Value = serde_json::from_str(&out0).unwrap();
    assert_eq!(ij["batch"], true);
    assert_eq!(ij["passed_count"], 2);

    let (ra0, oa0, _) = run_m3f_isolated(
        &[
            "audit",
            &b1_s,
            &b2_s,
            "--track",
            "production",
            "--offline",
            "-j",
            "0",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    let (ra1, oa1, _) = run_m3f_isolated(
        &[
            "audit",
            &b1_s,
            &b2_s,
            "--track",
            "production",
            "--offline",
            "-j",
            "1",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(ra0, ra1);
    assert_eq!(oa0, oa1, "batch audit -j 0 must equal -j 1 byte-for-byte");
    assert!(!contains_cjk(&oa0), "batch audit EN leaked CJK");

    // 6. Manifest build & non-manifold STL fail-closed check
    let manifest_path = home.join("assembly.json");
    let manifest_json = serde_json::json!({
        "title": "manifest-demo",
        "project_tag": "mfd",
        "material": "PETG-CF",
        "parts": [
            { "path": "box_a.stl", "name": "base_box", "plate_id": 1 },
            { "path": "tall_pin.stl", "name": "tall_pin", "plate_id": 1 }
        ]
    });
    std::fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&manifest_json).unwrap(),
    )
    .unwrap();
    let mf_out = home.join("from_manifest.bambu.3mf");
    let (rm, om, em) = run_m3f_isolated(
        &[
            "build",
            "--manifest",
            &manifest_path.to_string_lossy(),
            "-o",
            &mf_out.to_string_lossy(),
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rm, 0, "manifest build failed: {em} {om}");
    let mfj: Value = serde_json::from_str(&om).unwrap();
    assert_eq!(mfj["interop_passed"], true);
    assert_eq!(mfj["part_count"], 2);

    // Open single-triangle STL (non-manifold) must fail closed on `m3f build`
    let bad_stl = home.join("open_tri.stl");
    std::fs::write(
        &bad_stl,
        b"solid open\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 10 0 0\nvertex 0 10 0\nendloop\nendfacet\nendsolid open\n",
    )
    .unwrap();
    let bad_out = home.join("bad_out.bambu.3mf");
    let (rb, _, _) = run_m3f_isolated(
        &[
            "build",
            &bad_stl.to_string_lossy(),
            "-o",
            &bad_out.to_string_lossy(),
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_ne!(rb, 0, "non-manifold STL must fail closed on m3f build");
    assert!(
        !bad_out.exists(),
        "failed m3f build must not leave a broken 3MF on disk"
    );
}

#[test]
fn wave_d_review_regressions_builder_cache_ui_and_solvers() {
    let td = tempfile::tempdir().expect("tempdir");
    let home = td.path();

    // Configure persistent hardware profile for this isolated HOME
    let (rc_hw, _, err_hw) = run_m3f_isolated(
        &[
            "hardware",
            "set",
            "--printer",
            "bambu_p2s",
            "--hotend",
            "bambu_tungsten_carbide_04",
            "--plate",
            "engineering_plate",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc_hw, 0, "hardware set failed: {err_hw}");

    // 1. Multi-material `m3f build` passes BOTH strict 3MF 1.3 interop AND full FDM static self-check
    let box_stl = home.join("unit_box.stl");
    std::fs::write(&box_stl, make_binary_stl_box_bytes(40.0, 40.0, 15.0)).unwrap();
    for mat in ["PETG-CF", "PETG", "PLA", "ABS", "ASA", "PA-CF", "TPU"] {
        let out = home.join(format!("built_{mat}.bambu.3mf"));
        let (rc, stdout, stderr) = run_m3f_isolated(
            &[
                "build",
                &box_stl.to_string_lossy(),
                "-o",
                &out.to_string_lossy(),
                "--material",
                mat,
                "--lang",
                "en",
                "--json",
            ],
            home,
            &[],
        );
        assert_eq!(
            rc, 0,
            "build for {mat} failed: stderr={stderr} stdout={stdout}"
        );
        let j: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(j["interop_passed"], true, "{mat} interop");
        assert_eq!(j["static_audit_verified"], true, "{mat} static verified");
        assert_eq!(j["static_audit_passed"], true, "{mat} static passed");
    }

    // 2. Truncated binary STL reports truncation accurately (not "zero triangles")
    let trunc_stl = home.join("truncated.stl");
    let mut trunc_bytes = vec![b'X'; 80];
    trunc_bytes.extend_from_slice(&1_000_000_000u32.to_le_bytes());
    std::fs::write(&trunc_stl, &trunc_bytes).unwrap();
    let trunc_out = home.join("trunc_out.bambu.3mf");
    let (rc_t, _, err_t) = run_m3f_isolated(
        &[
            "build",
            &trunc_stl.to_string_lossy(),
            "-o",
            &trunc_out.to_string_lossy(),
            "--lang",
            "en",
        ],
        home,
        &[],
    );
    assert_ne!(rc_t, 0);
    assert!(
        err_t.to_lowercase().contains("truncated"),
        "expected truncated binary STL error, got: {err_t}"
    );

    // 3. Cache TTL rejects 0s (never silently becomes 'never'), accepts 1.5h, warns on invalid env
    let (rc_0s, _, err_0s) = run_m3f_isolated(&["cache", "ttl", "0s", "--lang", "zh"], home, &[]);
    assert_ne!(rc_0s, 0, "0s must not silently disable expiration");
    assert!(
        !err_0s.starts_with("error:"),
        "Chinese plain error must not mix English 'error:' prefix: {err_0s}"
    );

    let (rc_dec, out_dec, _) = run_m3f_isolated(
        &["cache", "ttl", "1.5h", "--json", "--lang", "en"],
        home,
        &[],
    );
    assert_eq!(rc_dec, 0);
    let dec_j: Value = serde_json::from_str(&out_dec).unwrap();
    assert_eq!(dec_j["ttl_secs"], 5400);

    let (rc_env, out_env, _) = run_m3f_isolated(
        &["cache", "--lang", "en"],
        home,
        &[("M3F_CACHE_TTL", "bogus_val")],
    );
    assert_eq!(rc_env, 0);
    assert!(
        out_env.contains("M3F_CACHE_TTL"),
        "invalid M3F_CACHE_TTL must surface a warning: {out_env}"
    );

    // 4. `m3f materials` renders all 3 build plates in both zh and en
    for lang in ["zh", "en"] {
        let (rc_m, out_m, _) = run_m3f_isolated(&["materials", "--lang", lang], home, &[]);
        assert_eq!(rc_m, 0);
        assert!(out_m.contains("Engineering Plate"), "{lang} missing plates");
        assert!(out_m.contains("Textured PEI"), "{lang} missing plates");
        assert!(out_m.contains("Smooth PEI"), "{lang} missing plates");
        if lang == "en" {
            assert!(!contains_cjk(&out_m), "EN materials leaked CJK: {out_m}");
        }
    }

    // 5. `m3f solve` renders human cards without raw `{N}`/`[N]` stubs and suggests close solvers
    let (rc_sb, out_sb, _) = run_m3f_isolated(
        &["solve", "bridge", "--material", "PETG-CF", "--lang", "zh"],
        home,
        &[],
    );
    assert_eq!(rc_sb, 0);
    assert!(!out_sb.contains("{11}"), "raw object stub leaked: {out_sb}");
    assert!(
        !out_sb.contains("wire_gap_mm"),
        "raw snake_case leaked: {out_sb}"
    );

    let (rc_su, _, err_su) = run_m3f_isolated(&["solve", "interlayer", "--lang", "en"], home, &[]);
    assert_ne!(rc_su, 0);
    assert!(
        err_su.contains("interlayer-adhesion") || err_su.contains("adhesion"),
        "expected did-you-mean suggestion for solver, got: {err_su}"
    );

    // 6. Workspace-root directory passed to resolve_slice_cache_dir resolves to <repo>/cache/.m3f_slice_cache
    let fake_repo = home.join("fake_repo");
    std::fs::create_dir_all(fake_repo.join(".git")).unwrap();
    std::fs::create_dir_all(fake_repo.join("packages")).unwrap();
    let expected_cache = m3f::io_util::canonicalize_clean(&fake_repo)
        .join("cache")
        .join(".m3f_slice_cache");
    assert_eq!(
        m3f::gcode::cache::resolve_slice_cache_dir(&fake_repo),
        expected_cache,
        "passing workspace root dir must resolve repo-local slice cache"
    );
}

#[test]
fn wave_d_solve_all_14_bilingual_cards_no_leaks_or_duplicates() {
    let td = tempfile::tempdir().expect("tempdir");
    let home = td.path();

    // Matches raw snake_case (`foo_bar`) or UPPER_SNAKE_CASE (`DOUBLE_ZERO`) internal identifiers
    let raw_snake_re = regex::Regex::new(r"\b[a-z][a-z0-9]*_[a-z0-9_]+\b").unwrap();
    let raw_upper_re = regex::Regex::new(r"\b[A-Z]{2,}_[A-Z0-9_]+\b").unwrap();

    let all_solvers = [
        "ilf",
        "initial-layer-flow",
        "bridge",
        "vlh",
        "vlh-safe-speed",
        "speed",
        "safe-speed",
        "scarf",
        "scarf-seam",
        "warping",
        "tipping",
        "overhang",
        "overhang-cooling",
        "adhesion",
        "interlayer-adhesion",
        "delamination",
        "buildup",
        "anti-buildup",
        "chamber",
        "hdt",
        "ambient",
    ];

    for solver in all_solvers {
        // 1. ZH human card: zero untranslated English labels, zero raw snake/UPPER_SNAKE codes, zero duplicate labels
        let (rc_zh, out_zh, err_zh) =
            run_m3f_isolated(&["solve", solver, "--offline", "--lang", "zh"], home, &[]);
        assert_eq!(rc_zh, 0, "solve {solver} zh failed: stderr={err_zh}");
        assert!(err_zh.is_empty(), "solve {solver} zh stderr: {err_zh}");
        assert!(!has_ansi(&out_zh), "solve {solver} zh leaked ANSI");
        assert!(
            out_zh.contains("▍ M3F"),
            "solve {solver} zh missing brand capsule:\n{out_zh}"
        );
        assert!(
            !raw_snake_re.is_match(&out_zh),
            "solve {solver} zh leaked raw snake_case token ({:?}):\n{out_zh}",
            raw_snake_re.find(&out_zh).map(|m| m.as_str())
        );
        assert!(
            !raw_upper_re.is_match(&out_zh),
            "solve {solver} zh leaked raw UPPER_SNAKE_CASE token ({:?}):\n{out_zh}",
            raw_upper_re.find(&out_zh).map(|m| m.as_str())
        );
        for forbidden in [
            "GOLDEN",
            "SAFE",
            "FEASIBLE",
            "CHAMBER-OK",
            "HDT-OK",
            "Disabled",
            "Branch taken=",
            "Engineering Plate",
            "Crosstalk checks",
            "Decision tree",
            "Thermal\n",
            "Healing\n",
        ] {
            assert!(
                !out_zh.contains(forbidden),
                "solve {solver} zh leaked raw English token {forbidden:?}:\n{out_zh}"
            );
        }

        let mut seen_zh_labels = std::collections::BTreeSet::new();
        for line in out_zh.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty()
                || trimmed.starts_with('▍')
                || trimmed.starts_with('✓')
                || trimmed.starts_with('✗')
                || trimmed.starts_with('!')
                || trimmed.starts_with('░')
                || trimmed.starts_with('→')
            {
                continue;
            }
            if let Some(rest) = line.strip_prefix("  ") {
                if let Some(sep_idx) = rest.find("  ") {
                    let label = rest[..sep_idx].trim();
                    assert!(
                        contains_cjk(label),
                        "solve {solver} zh has untranslated English KV label {label:?}:\n{out_zh}"
                    );
                    assert!(
                        seen_zh_labels.insert(label.to_string()),
                        "solve {solver} zh has duplicate KV label {label:?}:\n{out_zh}"
                    );
                } else {
                    // Section heading must also be localized in ZH
                    assert!(
                        contains_cjk(rest.trim()),
                        "solve {solver} zh has untranslated English section heading {:?}:\n{out_zh}",
                        rest.trim()
                    );
                }
            }
        }

        // 2. EN human card: strictly zero CJK, zero raw enum leaks, zero duplicate labels
        let (rc_en, out_en, err_en) =
            run_m3f_isolated(&["solve", solver, "--offline", "--lang", "en"], home, &[]);
        assert_eq!(rc_en, 0, "solve {solver} en failed: stderr={err_en}");
        assert!(err_en.is_empty(), "solve {solver} en stderr: {err_en}");
        assert!(!has_ansi(&out_en), "solve {solver} en leaked ANSI");
        assert!(
            !contains_cjk(&out_en),
            "solve {solver} en leaked CJK:\n{out_en}"
        );
        assert!(
            !out_en.contains("Tg 65–72°C Tg"),
            "solve {solver} en has mangled anneal note:\n{out_en}"
        );
        for forbidden in [
            "tait_pvt_literature_model",
            "DOUBLE_ZERO",
            "I_rigid_curl_sensitive",
            "nominal_default",
            "enclosed_exhaust_100",
            "functional_indoor",
            "none_already_safe",
            "Branch taken=",
        ] {
            assert!(
                !out_en.contains(forbidden),
                "solve {solver} en leaked raw internal code {forbidden:?}:\n{out_en}"
            );
        }

        let mut seen_en_labels = std::collections::BTreeSet::new();
        for line in out_en.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty()
                || trimmed.starts_with('▍')
                || trimmed.starts_with('✓')
                || trimmed.starts_with('✗')
                || trimmed.starts_with('!')
                || trimmed.starts_with('░')
                || trimmed.starts_with('→')
            {
                continue;
            }
            if let Some(rest) = line.strip_prefix("  ")
                && let Some(sep_idx) = rest.find("  ")
            {
                let label = rest[..sep_idx].trim();
                assert!(
                    seen_en_labels.insert(label.to_string()),
                    "solve {solver} en has duplicate KV label {label:?}:\n{out_en}"
                );
            }
        }
    }

    // 3. Failure & exemption states remain zero-CJK in EN and preserve CLI flags in ZH
    let alert_cases: &[&[&str]] = &[
        &[
            "solve",
            "chamber",
            "--material",
            "ABS",
            "--enclosure",
            "open_frame",
            "--offline",
        ],
        &[
            "solve",
            "hdt",
            "--material",
            "PLA",
            "--service-temp",
            "60",
            "--offline",
        ],
        &[
            "solve",
            "hdt",
            "--material",
            "PLA",
            "--service-temp",
            "60",
            "--intent",
            "prototype_fit_test",
            "--offline",
        ],
        &[
            "solve",
            "hdt",
            "--material",
            "TPU",
            "--service-temp",
            "50",
            "--offline",
        ],
        &[
            "solve",
            "warping",
            "--material",
            "ABS",
            "--span",
            "220",
            "--height",
            "80",
            "--offline",
        ],
        &[
            "solve",
            "tipping",
            "--material",
            "PETG-CF",
            "--span",
            "20",
            "--height",
            "180",
            "--offline",
        ],
        &[
            "solve",
            "overhang",
            "--material",
            "PETG-CF",
            "--angle",
            "65",
            "--offline",
        ],
        &[
            "solve",
            "ilf",
            "--material",
            "PLA",
            "--bed-type",
            "Textured PEI",
            "--offline",
        ],
        &[
            "solve",
            "ilf",
            "--material",
            "TPU",
            "--bed-type",
            "Smooth PEI",
            "--offline",
        ],
        &[
            "solve",
            "speed",
            "--material",
            "ABS",
            "--layer-height",
            "0.12",
            "--offline",
        ],
        &[
            "solve",
            "vlh",
            "--material",
            "PETG-CF",
            "--heights",
            "0.28,0.08",
            "--offline",
        ],
        &[
            "solve",
            "delamination",
            "--material",
            "PA-CF",
            "--nozzle-temp",
            "260",
            "--fan-max",
            "80",
            "--aux-fan",
            "80",
            "--span",
            "220",
            "--height",
            "150",
            "--wall-loops",
            "2",
            "--offline",
        ],
        &[
            "solve",
            "delamination",
            "--material",
            "ABS",
            "--nozzle-temp",
            "230",
            "--fan-max",
            "90",
            "--aux-fan",
            "90",
            "--span",
            "220",
            "--height",
            "150",
            "--wall-loops",
            "2",
            "--offline",
        ],
        &[
            "solve",
            "chamber",
            "--material",
            "PLA",
            "--enclosure",
            "enclosed_sealed_warm",
            "--bed-temp",
            "70",
            "--offline",
        ],
        &[
            "solve",
            "hdt",
            "--material",
            "PETG",
            "--service-temp",
            "65",
            "--intent",
            "functional_outdoor_warm",
            "--offline",
        ],
        &[
            "solve",
            "hdt",
            "--material",
            "PA-CF",
            "--service-temp",
            "70",
            "--intent",
            "functional_high_temp",
            "--offline",
        ],
    ];
    let cli_flag_val_re = regex::Regex::new(r"--[a-z-]+ [a-z0-9_]+").unwrap();
    for base in alert_cases {
        let mut en_args = base.to_vec();
        en_args.extend(["--lang", "en"]);
        let (rc, out, err) = run_m3f_isolated(&en_args, home, &[]);
        assert_eq!(rc, 0, "{en_args:?} failed: {err}");
        assert!(!contains_cjk(&out), "{en_args:?} leaked CJK:\n{out}");
        let en_stripped = cli_flag_val_re.replace_all(&out, "");
        assert!(
            !raw_snake_re.is_match(&en_stripped),
            "{en_args:?} EN leaked raw snake_case ({:?}):\n{out}",
            raw_snake_re.find(&en_stripped).map(|m| m.as_str())
        );

        let mut zh_args = base.to_vec();
        zh_args.extend(["--lang", "zh"]);
        let (rc_z, out_z, err_z) = run_m3f_isolated(&zh_args, home, &[]);
        assert_eq!(rc_z, 0, "{zh_args:?} failed: {err_z}");
        assert!(
            out_z.contains("▍ M3F"),
            "{zh_args:?} missing brand capsule:\n{out_z}"
        );
        let zh_stripped = cli_flag_val_re.replace_all(&out_z, "");
        assert!(
            !raw_snake_re.is_match(&zh_stripped),
            "{zh_args:?} ZH leaked raw snake_case ({:?}):\n{out_z}",
            raw_snake_re.find(&zh_stripped).map(|m| m.as_str())
        );
        assert!(
            !raw_upper_re.is_match(&zh_stripped),
            "{zh_args:?} ZH leaked raw UPPER_SNAKE_CASE ({:?}):\n{out_z}",
            raw_upper_re.find(&zh_stripped).map(|m| m.as_str())
        );
    }

    // VLH violating band (0.08 mm < 0.10 mm floor) must show ✗, never ✓
    let (rc_vlh, out_vlh, _) = run_m3f_isolated(
        &[
            "solve",
            "vlh",
            "--material",
            "PETG-CF",
            "--heights",
            "0.28,0.08",
            "--offline",
            "--lang",
            "zh",
        ],
        home,
        &[],
    );
    assert_eq!(rc_vlh, 0);
    assert!(
        out_vlh.contains("✗ 0.08 mm"),
        "violating VLH band 0.08 mm must be marked with ✗:\n{out_vlh}"
    );

    // Textured/Smooth PEI plate names must be localized in ZH
    let (rc_tp, out_tp, _) = run_m3f_isolated(
        &[
            "solve",
            "ilf",
            "--material",
            "PLA",
            "--bed-type",
            "Textured PEI",
            "--offline",
            "--lang",
            "zh",
        ],
        home,
        &[],
    );
    assert_eq!(rc_tp, 0);
    assert!(
        out_tp.contains("纹理 PEI 板"),
        "missing ZH Textured PEI:\n{out_tp}"
    );
    assert!(
        !out_tp.contains("Textured PEI"),
        "leaked EN Textured PEI:\n{out_tp}"
    );

    // Elastomer bridge error must render clean English prose (never mangled `"TPU" (is_elastomer=True)`)
    let (rc_tpu, _, err_tpu) = run_m3f_isolated(
        &[
            "solve",
            "bridge",
            "--material",
            "TPU",
            "--offline",
            "--lang",
            "en",
        ],
        home,
        &[],
    );
    assert_ne!(rc_tpu, 0);
    assert!(
        err_tpu.to_lowercase().contains("elastomer") && !err_tpu.contains("is_elastomer=True"),
        "elastomer bridge EN error mangled:\n{err_tpu}"
    );

    // HDT-01 ZH alert must preserve executable CLI hint `--intent prototype_fit_test`
    let (rc_hdt, out_hdt, _) = run_m3f_isolated(
        &[
            "solve",
            "hdt",
            "--material",
            "PLA",
            "--service-temp",
            "60",
            "--offline",
            "--lang",
            "zh",
        ],
        home,
        &[],
    );
    assert_eq!(rc_hdt, 0);
    assert!(
        out_hdt.contains("--intent prototype_fit_test"),
        "HDT-01 ZH hint broke CLI flag:\n{out_hdt}"
    );
}

#[test]
fn wave_d_doctor_zh_cores_and_symlink_parent_output_e2e() {
    let td = tempfile::tempdir().expect("tempdir");
    let home = td.path();

    // 1. `m3f doctor --lang zh` prints `核`, never `cores`
    let (rc_z, out_z, err_z) = run_m3f_isolated(&["doctor", "--lang", "zh"], home, &[]);
    assert_eq!(rc_z, 0, "doctor zh failed: {err_z}");
    assert!(out_z.contains("核"), "doctor zh missing 核:\n{out_z}");
    assert!(
        !out_z.contains("cores"),
        "doctor zh leaked English 'cores':\n{out_z}"
    );

    let (rc_e, out_e, err_e) = run_m3f_isolated(&["doctor", "--lang", "en"], home, &[]);
    assert_eq!(rc_e, 0, "doctor en failed: {err_e}");
    assert!(out_e.contains("cores"), "doctor en missing cores:\n{out_e}");
    assert!(!contains_cjk(&out_e), "doctor en leaked CJK:\n{out_e}");

    // 2. End-to-end `m3f build` -> `m3f audit` writing through a symlinked parent dir (mirrors macOS `/tmp`)
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;

        let real_out_dir = home.join("real_tmp_dir");
        std::fs::create_dir_all(&real_out_dir).unwrap();
        let sym_out_dir = home.join("sym_tmp_dir");
        symlink(&real_out_dir, &sym_out_dir).unwrap();

        let box_stl = home.join("sym_box.stl");
        std::fs::write(&box_stl, make_binary_stl_box_bytes(40.0, 30.0, 12.0)).unwrap();

        let (rc_hw, _, err_hw) = run_m3f_isolated(
            &[
                "hardware",
                "set",
                "--printer",
                "bambu_p2s",
                "--hotend",
                "bambu_tungsten_carbide_04",
                "--plate",
                "engineering_plate",
                "--lang",
                "en",
                "--json",
            ],
            home,
            &[],
        );
        assert_eq!(rc_hw, 0, "hardware set failed: {err_hw}");

        let out_3mf = sym_out_dir.join("rebuilt.bambu.3mf");
        let (rc_b, stdout_b, stderr_b) = run_m3f_isolated(
            &[
                "build",
                &box_stl.to_string_lossy(),
                "-o",
                &out_3mf.to_string_lossy(),
                "--lang",
                "en",
                "--json",
            ],
            home,
            &[],
        );
        assert_eq!(
            rc_b, 0,
            "m3f build to symlinked parent dir failed: stderr={stderr_b} stdout={stdout_b}"
        );
        let bj: Value = serde_json::from_str(&stdout_b).unwrap();
        assert_eq!(bj["interop_passed"], true);
        assert_eq!(bj["static_audit_passed"], true);
        assert!(real_out_dir.join("rebuilt.bambu.3mf").is_file());

        let (rc_i, stdout_i, stderr_i) = run_m3f_isolated(
            &[
                "interop",
                &out_3mf.to_string_lossy(),
                "--lang",
                "en",
                "--json",
            ],
            home,
            &[],
        );
        assert_eq!(
            rc_i, 0,
            "m3f interop on symlink-parent built 3MF failed: stderr={stderr_i} stdout={stdout_i}"
        );
        let ij: Value = serde_json::from_str(&stdout_i).unwrap();
        assert_eq!(ij["passed"], true);
        assert_eq!(ij["strict_3mf_passed"], true);

        let ledger = sym_out_dir.join("readiness.json");
        let (rc_rec, _, err_rec) = run_m3f_isolated(
            &[
                "record",
                "--context",
                &ledger.to_string_lossy(),
                "--dry",
                "bambu_petg_cf",
                "--dry-date",
                "2026-12-21",
                "--dry-temp",
                "65",
                "--dry-hours",
                "12",
                "--sealed",
                "--calibration",
                "bambu_petg_cf",
                "--material-type",
                "PETG-CF",
                "--flow",
                "0.95",
                "--pa-k",
                "0.027",
                "--nozzle-temp",
                "255",
                "--mvs",
                "11.5",
                "--verified-physical",
                "--enclosure",
                "enclosed_exhaust_100",
                "--nozzle-hrc",
                "60",
                "--today",
                "2026-12-21",
                "--json",
            ],
            home,
            &[],
        );
        assert_eq!(rc_rec, 0, "record failed: {err_rec}");

        let (rc_a, stdout_a, stderr_a) = run_m3f_isolated(
            &[
                "audit",
                &out_3mf.to_string_lossy(),
                "--context",
                &ledger.to_string_lossy(),
                "--intent",
                "functional_indoor",
                "--offline",
                "--today",
                "2026-12-21",
                "--lang",
                "en",
                "--json",
            ],
            home,
            &[],
        );
        assert_eq!(
            rc_a, 0,
            "m3f audit on symlink-parent built 3MF failed: stderr={stderr_a} stdout={stdout_a}"
        );
        let aj: Value = serde_json::from_str(&stdout_a).unwrap();
        assert_eq!(aj["ok"], true);
        assert_eq!(aj["verdict"], "PASS_VERIFIED");

        // Target file symlink inside symlinked parent must STILL be refused
        let victim = home.join("victim_keep.txt");
        std::fs::write(&victim, b"do-not-touch").unwrap();
        let sym_target = sym_out_dir.join("evil.bambu.3mf");
        symlink(&victim, &sym_target).unwrap();
        let (rc_evil, _, _) = run_m3f_isolated(
            &[
                "build",
                &box_stl.to_string_lossy(),
                "-o",
                &sym_target.to_string_lossy(),
                "--lang",
                "en",
                "--json",
            ],
            home,
            &[],
        );
        assert_ne!(rc_evil, 0, "writing to symlink target file must be refused");
        assert_eq!(std::fs::read(&victim).unwrap(), b"do-not-touch");
    }
}

#[test]
fn wave_d_hardware_catalog_persistence_and_step_build_e2e() {
    let td = tempfile::tempdir().expect("tempdir");
    let home = td.path();

    // 1. `m3f hardware list --json --lang en` returns verified printers, hotends & plates (zero CJK)
    let (rc_l, out_l, err_l) =
        run_m3f_isolated(&["hardware", "list", "--lang", "en", "--json"], home, &[]);
    assert_eq!(rc_l, 0, "hardware list failed: {err_l}");
    let lj: Value = serde_json::from_str(&out_l).unwrap();
    assert!(lj["printers"].as_array().unwrap().len() >= 10);
    assert!(lj["hotends"].as_array().unwrap().len() >= 12);
    assert!(lj["plates"].as_array().unwrap().len() >= 5);

    // Human `m3f hardware list` uses localized display names (never duplicating bambu_bed_type for cryogrip_pro)
    let (rc_l_zh, out_l_zh, err_l_zh) =
        run_m3f_isolated(&["hardware", "list", "--lang", "zh"], home, &[]);
    assert_eq!(rc_l_zh, 0, "hardware list zh failed: {err_l_zh}");
    assert!(
        out_l_zh.contains("工程打印板"),
        "zh plate missing 工程打印板:\n{out_l_zh}"
    );
    assert!(
        out_l_zh.contains("光滑 PEI / 高温板"),
        "zh plate missing 光滑 PEI / 高温板:\n{out_l_zh}"
    );
    assert!(
        out_l_zh.contains("低温冷板 CryoGrip Pro"),
        "zh plate missing CryoGrip Pro:\n{out_l_zh}"
    );
    assert!(
        !out_l_zh.contains("High Temp Plate"),
        "zh plate leaked raw High Temp Plate:\n{out_l_zh}"
    );
    assert!(
        !out_l_zh.contains("Engineering Plate"),
        "zh plate leaked raw Engineering Plate:\n{out_l_zh}"
    );
    assert_eq!(
        out_l_zh.matches("Cool Plate SuperTack").count(),
        0,
        "zh plate leaked raw Cool Plate SuperTack:\n{out_l_zh}"
    );

    let (rc_l_en, out_l_en, err_l_en) =
        run_m3f_isolated(&["hardware", "list", "--lang", "en"], home, &[]);
    assert_eq!(rc_l_en, 0, "hardware list en failed: {err_l_en}");
    assert!(
        !contains_cjk(&out_l_en),
        "en hardware list leaked CJK:\n{out_l_en}"
    );
    assert!(
        out_l_en.contains("CryoGrip Pro Cold Plate"),
        "en plate missing CryoGrip Pro Cold Plate:\n{out_l_en}"
    );
    assert!(
        out_l_en.contains("Smooth PEI / High Temp Plate"),
        "en plate missing Smooth PEI / High Temp Plate:\n{out_l_en}"
    );
    assert_eq!(
        out_l_en.matches("Cool Plate SuperTack").count(),
        1,
        "cryogrip_pro must not duplicate Cool Plate SuperTack:\n{out_l_en}"
    );

    // 2. `m3f hardware show` reports unconfigured before setup
    let (rc_s0, out_s0, _) =
        run_m3f_isolated(&["hardware", "show", "--lang", "en", "--json"], home, &[]);
    assert_eq!(rc_s0, 0);
    let s0j: Value = serde_json::from_str(&out_s0).unwrap();
    assert_eq!(s0j["configured"], false);

    // 3. `m3f build` on `.step` file fails closed with rc=3 before hardware is configured
    let step_fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("unit_box.step");
    let step_out = home.join("from_step.bambu.3mf");
    let (rc_pre, out_pre, _) = run_m3f_isolated(
        &[
            "build",
            &step_fixture.to_string_lossy(),
            "-o",
            &step_out.to_string_lossy(),
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc_pre, 3, "unconfigured STEP build must exit 3: {out_pre}");

    // 4. Configure A1 mini + stainless 0.4 + textured PEI -> PETG-CF MUST be blocked (abrasive nozzle check!)
    let (rc_a1, _, err_a1) = run_m3f_isolated(
        &[
            "hardware",
            "set",
            "--profile",
            "desk",
            "--printer",
            "bambu_a1_mini",
            "--hotend",
            "bambu_stainless_steel_04",
            "--plate",
            "textured_pei",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc_a1, 0, "hardware set desk failed: {err_a1}");

    let (rc_cf_bad, _, err_cf_bad) = run_m3f_isolated(
        &[
            "build",
            &step_fixture.to_string_lossy(),
            "-o",
            &step_out.to_string_lossy(),
            "--material",
            "PETG-CF",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_ne!(
        rc_cf_bad, 0,
        "CF filament on stainless steel nozzle must be blocked"
    );
    assert!(
        err_cf_bad.contains("NOZZLE_ABRASIVE_INCOMPATIBLE"),
        "expected NOZZLE_ABRASIVE_INCOMPATIBLE, got: {err_cf_bad}"
    );

    // 5. Same A1 mini + stainless 0.4 + textured PEI succeeds on PLA from `.step` with exact 30x20x10mm dims & A1 mini metadata!
    let (rc_step_ok, out_step_ok, err_step_ok) = run_m3f_isolated(
        &[
            "build",
            &step_fixture.to_string_lossy(),
            "-o",
            &step_out.to_string_lossy(),
            "--material",
            "PLA",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(
        rc_step_ok, 0,
        "STEP build on A1 mini PLA failed: stderr={err_step_ok} stdout={out_step_ok}"
    );
    let sj: Value = serde_json::from_str(&out_step_ok).unwrap();
    assert_eq!(sj["interop_passed"], true);
    assert_eq!(sj["static_audit_passed"], true);
    assert_eq!(sj["hardware"]["printer"]["id"], "bambu_a1_mini");
    assert_eq!(sj["parts"][0]["name"], "unit_box");
    assert_eq!(
        sj["parts"][0]["dims_mm"],
        serde_json::json!([30.0, 20.0, 10.0])
    );
    assert_eq!(sj["parts"][0]["is_watertight"], true);

    // Verify emitted project_settings.config has A1 mini (180x180, NOT hardcoded P2S!)
    let zf = m3f::archive::zip::ZipArchive::from_bytes(
        std::fs::read(&step_out).unwrap(),
        &m3f::archive::zip::ZipReadLimits::default(),
    )
    .unwrap();
    let ps_raw = zf
        .read_entry("Metadata/project_settings.config", 8 * 1024 * 1024)
        .unwrap();
    let ps: Value = serde_json::from_slice(&ps_raw).unwrap();
    assert_eq!(ps["printer_model"], "Bambu Lab A1 mini");
    assert_eq!(ps["printable_height"], "180");
    assert_eq!(ps["curr_bed_type"], "Textured PEI Plate");

    // 6. Save second profile (`workshop`), switch with `use`, delete `desk`
    let (rc_p2, _, _) = run_m3f_isolated(
        &[
            "hardware",
            "set",
            "--profile",
            "workshop",
            "--printer",
            "bambu_p2s",
            "--hotend",
            "bambu_tungsten_carbide_04",
            "--plate",
            "engineering_plate",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc_p2, 0);
    let (rc_use, _, _) = run_m3f_isolated(&["hardware", "use", "desk", "--json"], home, &[]);
    assert_eq!(rc_use, 0);
    let (rc_del, _, _) = run_m3f_isolated(&["hardware", "delete", "desk", "--json"], home, &[]);
    assert_eq!(rc_del, 0);
    let (rc_show, out_show, _) = run_m3f_isolated(&["hardware", "show", "--json"], home, &[]);
    assert_eq!(rc_show, 0);
    let shj: Value = serde_json::from_str(&out_show).unwrap();
    assert_eq!(shj["active_profile"], "workshop");
    assert_eq!(shj["resolved"]["printer"]["id"], "bambu_p2s");

    // 7. Regression matrix: 0.2/0.6/0.8 mm nozzles, Cool Plate SuperTack + PETG-CF,
    // Cool Plate + PLA, and bed-slinger Prusa MK4S build + solve tipping/safe-speed!
    let matrix = [
        (
            "a1m_02_pla.3mf",
            vec![
                "--printer",
                "bambu_a1_mini",
                "--hotend",
                "bambu_hardened_steel_02",
                "--plate",
                "textured_pei",
                "--material",
                "PLA",
            ],
            "0.2",
            "i3",
            None::<f64>,
        ),
        (
            "p2s_06_petgcf.3mf",
            vec![
                "--printer",
                "bambu_p2s",
                "--hotend",
                "bambu_tungsten_carbide_06",
                "--plate",
                "engineering_plate",
                "--material",
                "PETG-CF",
            ],
            "0.6",
            "corexy",
            None,
        ),
        (
            "p2s_08_petgcf.3mf",
            vec![
                "--printer",
                "bambu_p2s",
                "--hotend",
                "bambu_tungsten_carbide_08",
                "--plate",
                "engineering_plate",
                "--material",
                "PETG-CF",
            ],
            "0.8",
            "corexy",
            None,
        ),
        (
            "p2s_supertack_petgcf.3mf",
            vec![
                "--printer",
                "bambu_p2s",
                "--hotend",
                "bambu_tungsten_carbide_04",
                "--plate",
                "cool_plate_supertack",
                "--material",
                "PETG-CF",
            ],
            "0.4",
            "corexy",
            Some(60.0),
        ),
        (
            "mk4s_06_petg.3mf",
            vec![
                "--printer",
                "prusa_mk4s",
                "--hotend",
                "generic_hardened_06",
                "--plate",
                "textured_pei",
                "--material",
                "PETG",
            ],
            "0.6",
            "i3",
            None,
        ),
        (
            "p2s_cool_pla.3mf",
            vec![
                "--printer",
                "bambu_p2s",
                "--hotend",
                "bambu_tungsten_carbide_04",
                "--plate",
                "cool_plate",
                "--material",
                "PLA",
            ],
            "0.4",
            "corexy",
            Some(35.0),
        ),
    ];
    for (fname, extra_flags, exp_noz, exp_struct, exp_bed_t) in matrix {
        let out_p = home.join(fname);
        let step_s = step_fixture.to_string_lossy().into_owned();
        let out_s = out_p.to_string_lossy().into_owned();
        let mut argv: Vec<&str> = vec!["build", &step_s, "-o", &out_s, "--lang", "en", "--json"];
        argv.extend(extra_flags);
        let (rc, out, err) = run_m3f_isolated(&argv, home, &[]);
        assert_eq!(rc, 0, "matrix case {fname} failed: err={err} out={out}");
        let v: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(v["interop_passed"], true, "{fname}");
        assert_eq!(v["static_audit_passed"], true, "{fname}");
        if let Some(bt) = exp_bed_t {
            assert_eq!(v["filament"]["bed_temp_c"], bt, "{fname} bed_temp_c");
        }
        let zf_m = m3f::archive::zip::ZipArchive::from_bytes(
            std::fs::read(&out_p).unwrap(),
            &m3f::archive::zip::ZipReadLimits::default(),
        )
        .unwrap();
        let ps_m: Value = serde_json::from_slice(
            &zf_m
                .read_entry("Metadata/project_settings.config", 8 * 1024 * 1024)
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            ps_m["nozzle_diameter"],
            serde_json::json!([exp_noz]),
            "{fname}"
        );
        assert_eq!(
            ps_m["extruder_nozzle_diameter"],
            serde_json::json!([exp_noz]),
            "{fname}"
        );
        assert_eq!(ps_m["printer_variant"], exp_noz, "{fname}");
        assert_eq!(ps_m["printer_structure"], exp_struct, "{fname}");
        if fname == "mk4s_06_petg.3mf" {
            let inh = v["process"]["inherits"].as_str().unwrap_or("");
            assert!(
                !inh.contains("@BBL"),
                "Prusa MK4S must not emit @BBL vendor tag: {inh}"
            );
        }
        if fname == "p2s_cool_pla.3mf" {
            assert_eq!(ps_m["cool_plate_temp"], serde_json::json!(["35"]));
            assert_eq!(
                ps_m["nozzle_temperature_range_low"],
                serde_json::json!(["190"])
            );
        }
    }

    // 8. Bed-slinger solvers (`tipping` & `safe-speed`) must resolve bed_slinger kinematics cleanly
    let (rc_tip, out_tip, err_tip) = run_m3f_isolated(
        &[
            "solve",
            "tipping",
            "--printer",
            "prusa_mk4s",
            "--hotend",
            "generic_hardened_06",
            "--plate",
            "textured_pei",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(
        rc_tip, 0,
        "solve tipping on MK4S failed: {err_tip} {out_tip}"
    );

    let (rc_spd, out_spd, err_spd) = run_m3f_isolated(
        &[
            "solve",
            "safe-speed",
            "--printer",
            "prusa_mk4s",
            "--hotend",
            "generic_hardened_06",
            "--plate",
            "textured_pei",
            "--material",
            "PETG",
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(
        rc_spd, 0,
        "solve safe-speed on MK4S 0.6mm failed: {err_spd} {out_spd}"
    );
    let sv: Value = serde_json::from_str(&out_spd).unwrap();
    assert_eq!(sv["result"]["machine_kinematics"], "bed_slinger");
    assert!(
        sv["result"]["mvs_mm3s"].as_f64().unwrap_or(0.0) > 18.0,
        "0.6mm nozzle MVS should scale above 0.4mm cap, got: {sv}"
    );
}

#[test]
fn wave_d_pf_20261222_bottom_fusion_scarf_and_vlh_smoothing_contracts() {
    use m3f::archive::zip::{ZipArchive, ZipReadLimits};
    use m3f::gcode::analyze::{AnalyzeGcodeInput, analyze_gcode_text};
    use m3f::rules::bambu_audit::audit_bambu_3mf_static_bytes;
    use m3f::rules::profiles::make_universal_preflight_policy;

    let td = tempfile::tempdir().unwrap();
    let home = td.path();

    // 1. CLI `m3f solve bottom-fusion` & `m3f solve vlh-smooth` (JSON + bilingual cards)
    let (rc_bf, out_bf, err_bf) = run_m3f_isolated(
        &[
            "solve",
            "bottom-fusion",
            "--material",
            "PETG-CF",
            "--flow",
            "0.95",
            "--speed",
            "30",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc_bf, 0, "bottom-fusion failed: {err_bf}");
    let bfv: Value = serde_json::from_str(&out_bf).unwrap();
    let k_rec = bfv["result"]["k_seamless_recommended"].as_f64().unwrap();
    assert!(
        k_rec * 0.95 >= 1.015,
        "seamless recommended flow must close bottom cusps: k={k_rec}"
    );
    assert!(
        bfv["result"]["recommended_initial_layer_infill_speed_mm_s"]
            .as_f64()
            .unwrap()
            <= 35.0
    );

    let (rc_vs, out_vs, err_vs) = run_m3f_isolated(
        &[
            "solve",
            "vlh-smooth",
            "--material",
            "PETG-CF",
            "--height",
            "60",
            "--bands",
            "8:30:0.12",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc_vs, 0, "vlh-smooth failed: {err_vs}");
    let vsv: Value = serde_json::from_str(&out_vs).unwrap();
    assert!(vsv["result"]["raw_max_step_ratio"].as_f64().unwrap() > 1.60);
    assert!(vsv["result"]["smoothed_max_step_ratio"].as_f64().unwrap() <= 1.281);
    assert!(vsv["result"]["transition_bands_inserted"].as_u64().unwrap() >= 4);

    // Human bilingual cards (ZH + EN) must render clean localized copy without raw English/enum leaks
    let (rc_vs_zh, out_vs_zh, _) = run_m3f_isolated(
        &["solve", "vlh-smooth", "--offline", "--lang", "zh"],
        home,
        &[],
    );
    assert_eq!(rc_vs_zh, 0);
    assert!(out_vs_zh.contains("变层高余弦平滑规划"), "{out_vs_zh}");
    assert!(out_vs_zh.contains("外墙宽 "), "{out_vs_zh}");
    assert!(out_vs_zh.contains("外墙速 "), "{out_vs_zh}");
    assert!(
        !out_vs_zh.contains("W_ow="),
        "zh vlh-smooth leaked W_ow=:\n{out_vs_zh}"
    );
    assert!(
        !out_vs_zh.contains("V_ow="),
        "zh vlh-smooth leaked V_ow=:\n{out_vs_zh}"
    );

    let (rc_vs_en, out_vs_en, _) = run_m3f_isolated(
        &["solve", "vlh-smooth", "--offline", "--lang", "en"],
        home,
        &[],
    );
    assert_eq!(rc_vs_en, 0);
    assert!(
        out_vs_en.contains("Cosine VLH Curve Smoother"),
        "{out_vs_en}"
    );
    assert!(
        !contains_cjk(&out_vs_en),
        "en vlh-smooth leaked CJK:\n{out_vs_en}"
    );

    let (rc_bf_zh, out_bf_zh, _) = run_m3f_isolated(
        &["solve", "bottom-fusion", "--offline", "--lang", "zh"],
        home,
        &[],
    );
    assert_eq!(rc_bf_zh, 0);
    assert!(out_bf_zh.contains("底面无缝融合预算"), "{out_bf_zh}");
    assert!(out_bf_zh.contains("工程打印板"), "{out_bf_zh}");
    assert!(out_bf_zh.contains("下限 "), "{out_bf_zh}");
    assert!(out_bf_zh.contains("上限 "), "{out_bf_zh}");
    assert!(out_bf_zh.contains("单调填充"), "{out_bf_zh}");
    assert!(
        !out_bf_zh.contains("Engineering Plate"),
        "zh bottom-fusion leaked Engineering Plate:\n{out_bf_zh}"
    );
    assert!(
        !out_bf_zh.contains("(min "),
        "zh bottom-fusion leaked (min :\n{out_bf_zh}"
    );
    assert!(
        !out_bf_zh.contains("cap "),
        "zh bottom-fusion leaked cap :\n{out_bf_zh}"
    );
    assert!(
        !out_bf_zh.contains("monotonic"),
        "zh bottom-fusion leaked raw monotonic:\n{out_bf_zh}"
    );

    let (rc_bf_en, out_bf_en, _) = run_m3f_isolated(
        &["solve", "bottom-fusion", "--offline", "--lang", "en"],
        home,
        &[],
    );
    assert_eq!(rc_bf_en, 0);
    assert!(out_bf_en.contains("Seamless Bottom Fusion"), "{out_bf_en}");
    assert!(out_bf_en.contains("Monotonic"), "{out_bf_en}");
    assert!(
        !contains_cjk(&out_bf_en),
        "en bottom-fusion leaked CJK:\n{out_bf_en}"
    );

    // Concentric bottom pattern renders cleanly in both ZH (`同心填充`) and EN (`Concentric`)
    let conc_val = serde_json::json!({
        "material_id": "PETG-CF",
        "bed_type": "Engineering Plate",
        "recommended_bottom_surface_pattern": "concentric"
    });
    let conc_zh = m3f::cli::solve_ui::format_solve_card_colored(
        "bottom-fusion",
        "PETG-CF",
        &conc_val,
        m3f::i18n::Lang::Zh,
        false,
    );
    assert!(conc_zh.contains("同心填充"), "{conc_zh}");
    assert!(!conc_zh.contains("concentric"), "{conc_zh}");
    let conc_en = m3f::cli::solve_ui::format_solve_card_colored(
        "bottom-fusion",
        "PETG-CF",
        &conc_val,
        m3f::i18n::Lang::En,
        false,
    );
    assert!(conc_en.contains("Concentric"), "{conc_en}");
    assert!(!contains_cjk(&conc_en), "{conc_en}");

    // 2. Build a 3MF with a raw 0.20 -> 0.12 mm VLH manifest; `m3f build` MUST auto-smooth it
    //    and pass ALL new gates (BTM-GAP-01/02, SC-11/12, VLH-SMOOTH-01/02).
    let step_fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("unit_box.step");
    let manifest_path = home.join("vlh_manifest.json");
    let manifest = serde_json::json!({
        "title": "vlh-smooth-test",
        "material": "PETG-CF",
        "parts": [{
            "path": step_fixture.to_string_lossy(),
            "name": "tall_test_box",
            "layer_ranges": [
                { "min_z": 4.0, "max_z": 12.0, "options": { "layer_height": "0.12" } }
            ]
        }]
    });
    std::fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    let out_3mf = home.join("vlh_smoothed.3mf");
    let (rc_b, out_b, err_b) = run_m3f_isolated(
        &[
            "build",
            "--manifest",
            &manifest_path.to_string_lossy(),
            "--printer",
            "bambu_p2s",
            "--hotend",
            "bambu_tungsten_carbide_04",
            "--plate",
            "engineering_plate",
            "-o",
            &out_3mf.to_string_lossy(),
            "--lang",
            "en",
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(
        rc_b, 0,
        "m3f build with VLH manifest failed: {err_b} {out_b}"
    );
    let raw_good = std::fs::read(&out_3mf).unwrap();
    let pol = make_universal_preflight_policy(false, false, false, false);
    let rep_good =
        audit_bambu_3mf_static_bytes(&out_3mf, &raw_good, &pol, None, "slide", Some("enclosed"))
            .unwrap();
    assert!(
        rep_good.passed,
        "built VLH-smoothed 3MF must pass all universal gates: {:?}",
        rep_good.failures
    );
    // Verify transition bands were actually emitted into layer_config_ranges.xml
    let zf = ZipArchive::from_bytes(raw_good.clone(), &ZipReadLimits::default()).unwrap();
    let lcr_xml = String::from_utf8(
        zf.read_entry("Metadata/layer_config_ranges.xml", 4 * 1024 * 1024)
            .unwrap(),
    )
    .unwrap();
    assert!(
        lcr_xml.contains("<option opt_key=\"layer_height\">0.12</option>")
            && (lcr_xml.contains("0.14") || lcr_xml.contains("0.16") || lcr_xml.contains("0.17")),
        "expected smoothed intermediate VLH steps in LCR XML, got:\n{lcr_xml}"
    );

    // 3. Bad-sample mutant replicating exact butane-canister-mods PF-20261222-7A417382 defects:
    //    - initial_layer_flow_ratio=1.034 @ flow=0.95 (E1=0.9823 -> BTM-GAP-01)
    //    - initial_layer_infill_speed=60 @ v1=30 (2x -> BTM-GAP-02)
    //    - filament_scarf_gap=15% @ flow=0.95 (SC-11)
    //    - abrupt 0.20->0.12 mm LCR cliff + 45->65 mm/s speed cliff + 15-step CF scarf (VLH-SMOOTH-01/02 + SC-12)
    let mutate_zip = |raw: &[u8],
                      ps_mut: &dyn Fn(&mut serde_json::Map<String, Value>),
                      lcr_override: Option<&str>|
     -> Vec<u8> {
        use flate2::Compression;
        use flate2::write::DeflateEncoder;
        use std::io::Write;
        let zin = ZipArchive::from_bytes(raw.to_vec(), &ZipReadLimits::default()).unwrap();
        let mut out = Vec::new();
        let mut cd = Vec::new();
        let mut count = 0u16;
        for name in zin.entries().keys() {
            let mut data = zin.read_entry(name, 32 * 1024 * 1024).unwrap();
            if name == "Metadata/project_settings.config" {
                let mut v: Value = serde_json::from_slice(&data).unwrap();
                if let Some(m) = v.as_object_mut() {
                    ps_mut(m);
                }
                data = serde_json::to_vec_pretty(&v).unwrap();
            } else if name == "Metadata/layer_config_ranges.xml"
                && let Some(xml) = lcr_override
            {
                data = xml.as_bytes().to_vec();
            }
            let off = out.len() as u32;
            let crc = crc32fast::hash(&data);
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::fast());
            enc.write_all(&data).unwrap();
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

            cd.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&8u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&off.to_le_bytes());
            cd.extend_from_slice(nb);
            count += 1;
        }
        let cd_off = out.len() as u32;
        let cd_sz = cd.len() as u32;
        out.extend_from_slice(&cd);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&cd_sz.to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    };

    let bad_lcr = r#"<?xml version="1.0" encoding="utf-8"?>
<objects>
 <object id="1">
  <range min_z="4.00" max_z="12.00">
   <option opt_key="extruder">0</option>
   <option opt_key="layer_height">0.12</option>
   <option opt_key="outer_wall_line_width">0.38</option>
   <option opt_key="inner_wall_line_width">0.36</option>
   <option opt_key="outer_wall_speed">65,65,65</option>
   <option opt_key="seam_slope_inner_walls">0</option>
   <option opt_key="seam_slope_start_height">20%</option>
   <option opt_key="seam_slope_steps">15</option>
  </range>
 </object>
</objects>
"#;
    let raw_bad = mutate_zip(
        &raw_good,
        &|m| {
            m.insert(
                "initial_layer_flow_ratio".into(),
                serde_json::json!("1.034"),
            );
            m.insert(
                "initial_layer_infill_speed".into(),
                serde_json::json!(["60", "60", "60"]),
            );
            m.insert("filament_scarf_gap".into(), serde_json::json!(["15%"]));
            m.insert("seam_slope_gap".into(), serde_json::json!("15%"));
        },
        Some(bad_lcr),
    );
    let rep_bad =
        audit_bambu_3mf_static_bytes(&out_3mf, &raw_bad, &pol, None, "slide", Some("enclosed"))
            .unwrap();
    assert!(!rep_bad.passed, "PF-20261222 bad mutant MUST fail");
    let joined = rep_bad.failures.join("\n");
    for code in [
        "BTM-GAP-01",
        "BTM-GAP-02",
        "SC-11",
        "SC-12",
        "VLH-SMOOTH-01",
        "VLH-SMOOTH-02",
    ] {
        assert!(
            joined.contains(code),
            "expected bad mutant to trigger {code}, got:\n{joined}"
        );
    }

    // 4. Stage-2 G-code VLH-SMOOTH-03 mutant: direct 0.20 -> 0.12 mm jump in G-code
    let bad_gcode = "; generated by Bambu Studio\n\
; CHANGE_LAYER\n; Z_HEIGHT: 0.20\n; LAYER_HEIGHT: 0.20\nG1 X10 Y10 E0.5 F1800\n\
; CHANGE_LAYER\n; Z_HEIGHT: 0.80\n; LAYER_HEIGHT: 0.20\nG1 X20 Y10 E1.0 F1800\n\
; CHANGE_LAYER\n; Z_HEIGHT: 0.92\n; LAYER_HEIGHT: 0.12\nG1 X30 Y10 E1.3 F1800\n";
    let g_inp = AnalyzeGcodeInput::with_policy(1, &pol);
    let g_rep = analyze_gcode_text(bad_gcode, &g_inp);
    assert!(
        g_rep.vlh_cliff_count >= 1 && g_rep.failures.iter().any(|f| f.contains("VLH-SMOOTH-03")),
        "expected Stage-2 VLH-SMOOTH-03 failure on 0.20->0.12 G-code cliff, got: {:?}",
        g_rep.failures
    );
}

#[test]
fn wave_d_cryogrip_plate_parity_and_multinozzle_curved_vlh_builds() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path();

    // 1. Active CryoGrip Pro profile: hardware show, doctor, solve ilf/bottom-fusion, and build
    // must all agree on CryoGrip Pro identity & physics (no SuperTack/Textured PEI split-brain,
    // no raw English Tungsten Carbide or raw enum enclosed_exhaust_100 in ZH).
    let (rc_set, _, err_set) = run_m3f_isolated(
        &[
            "hardware",
            "set",
            "--printer",
            "bambu_p2s",
            "--hotend",
            "bambu_tungsten_carbide_04",
            "--plate",
            "cryogrip_pro",
            "--lang",
            "zh",
        ],
        home,
        &[],
    );
    assert_eq!(rc_set, 0, "hardware set cryogrip_pro failed: {err_set}");

    let (rc_sh_zh, sh_zh, _) = run_m3f_isolated(&["hardware", "show", "--lang", "zh"], home, &[]);
    assert_eq!(rc_sh_zh, 0);
    assert!(sh_zh.contains("低温冷板 CryoGrip Pro"), "show zh:\n{sh_zh}");
    assert!(sh_zh.contains("封闭机箱 + 100% 排风"), "show zh:\n{sh_zh}");
    assert!(
        !sh_zh.contains("enclosed_exhaust_100"),
        "show zh leaked raw enum:\n{sh_zh}"
    );

    let (rc_sh_en, sh_en, _) = run_m3f_isolated(&["hardware", "show", "--lang", "en"], home, &[]);
    assert_eq!(rc_sh_en, 0);
    assert!(!contains_cjk(&sh_en), "show en leaked CJK:\n{sh_en}");
    assert!(
        sh_en.contains("CryoGrip Pro Cold Plate"),
        "show en:\n{sh_en}"
    );
    assert!(
        !sh_en.contains("enclosed_exhaust_100"),
        "show en leaked raw enum:\n{sh_en}"
    );

    let (rc_doc_zh, doc_zh, _) = run_m3f_isolated(&["doctor", "--lang", "zh"], home, &[]);
    assert_eq!(rc_doc_zh, 0);
    assert!(doc_zh.contains("碳化钨"), "doctor zh:\n{doc_zh}");
    assert!(
        doc_zh.contains("低温冷板 CryoGrip Pro"),
        "doctor zh:\n{doc_zh}"
    );
    assert!(
        !doc_zh.contains("Tungsten Carbide"),
        "doctor zh leaked Tungsten Carbide:\n{doc_zh}"
    );

    // `--plate` vs `--bed-type` parity for both cryogrip_pro and cool_plate_supertack
    for (plate_arg, expected_zh, expected_en) in [
        (
            "cryogrip_pro",
            "低温冷板 CryoGrip Pro",
            "CryoGrip Pro Cold Plate",
        ),
        (
            "cool_plate_supertack",
            "低温增稳板 SuperTack",
            "Cool Plate SuperTack",
        ),
    ] {
        let (rc1, j1, e1) = run_m3f_isolated(
            &["solve", "ilf", "--offline", "--plate", plate_arg, "--json"],
            home,
            &[],
        );
        let (rc2, j2, e2) = run_m3f_isolated(
            &[
                "solve",
                "ilf",
                "--offline",
                "--bed-type",
                plate_arg,
                "--json",
            ],
            home,
            &[],
        );
        assert_eq!(rc1, 0, "ilf --plate {plate_arg}: {e1}");
        assert_eq!(rc2, 0, "ilf --bed-type {plate_arg}: {e2}");
        assert_eq!(
            j1, j2,
            "--plate and --bed-type diverged for {plate_arg}:\n{j1}\nvs\n{j2}"
        );

        let (rc_z, out_z, _) = run_m3f_isolated(
            &[
                "solve",
                "bottom-fusion",
                "--offline",
                "--plate",
                plate_arg,
                "--lang",
                "zh",
            ],
            home,
            &[],
        );
        assert_eq!(rc_z, 0);
        assert!(
            out_z.contains(expected_zh),
            "bottom-fusion zh missing {expected_zh}:\n{out_z}"
        );
        let (rc_e, out_e, _) = run_m3f_isolated(
            &[
                "solve",
                "bottom-fusion",
                "--offline",
                "--plate",
                plate_arg,
                "--lang",
                "en",
            ],
            home,
            &[],
        );
        assert_eq!(rc_e, 0);
        assert!(!contains_cjk(&out_e), "bottom-fusion en CJK:\n{out_e}");
        assert!(
            out_e.contains(expected_en),
            "bottom-fusion en missing {expected_en}:\n{out_e}"
        );
    }

    // 2. Curved watertight dome STL triggering automatic VLH cosine smoothing across
    // 0.2 / 0.4 / 0.6 / 0.8 mm nozzles, PLA & PETG-CF, and CryoGrip Pro.
    let dome_stl = home.join("curved_dome.stl");
    {
        let n_seg: usize = 36;
        let n_ring: usize = 18;
        let r_base: f64 = 24.0;
        let h_cyl: f64 = 12.0;
        let mut rings: Vec<(f64, f64)> = vec![(0.0, r_base), (h_cyl, r_base)];
        for i in 1..n_ring {
            let ang = (std::f64::consts::FRAC_PI_2) * (i as f64 / n_ring as f64);
            rings.push((h_cyl + r_base * ang.sin(), r_base * ang.cos()));
        }
        let pt = |z: f64, r: f64, k: usize| -> [f32; 3] {
            let a = std::f64::consts::TAU * (k as f64) / (n_seg as f64);
            [(r * a.cos()) as f32, (r * a.sin()) as f32, z as f32]
        };
        let top = [0.0f32, 0.0, (h_cyl + r_base) as f32];
        let bot = [0.0f32, 0.0, 0.0];
        let mut tris: Vec<([f32; 3], [f32; 3], [f32; 3])> = Vec::new();
        for k in 0..n_seg {
            let k2 = (k + 1) % n_seg;
            tris.push((bot, pt(0.0, r_base, k2), pt(0.0, r_base, k)));
        }
        for ri in 0..(rings.len() - 1) {
            let (z0, r0) = rings[ri];
            let (z1, r1) = rings[ri + 1];
            for k in 0..n_seg {
                let k2 = (k + 1) % n_seg;
                let (p00, p01) = (pt(z0, r0, k), pt(z0, r0, k2));
                let (p10, p11) = (pt(z1, r1, k), pt(z1, r1, k2));
                tris.push((p00, p01, p11));
                tris.push((p00, p11, p10));
            }
        }
        let (zl, rl) = *rings.last().unwrap();
        for k in 0..n_seg {
            let k2 = (k + 1) % n_seg;
            tris.push((pt(zl, rl, k), pt(zl, rl, k2), top));
        }
        let mut buf = vec![0u8; 80];
        buf.extend_from_slice(&(tris.len() as u32).to_le_bytes());
        for (a, b, c) in tris {
            for _ in 0..3 {
                buf.extend_from_slice(&0.0f32.to_le_bytes());
            }
            for v in [a, b, c] {
                for x in v {
                    buf.extend_from_slice(&x.to_le_bytes());
                }
            }
            buf.extend_from_slice(&0u16.to_le_bytes());
        }
        std::fs::write(&dome_stl, buf).unwrap();
    }

    for (tag, mat, hotend, plate, min_ow_speed) in [
        (
            "04_petgcf_cryo",
            "PETG-CF",
            "bambu_tungsten_carbide_04",
            "cryogrip_pro",
            45.0,
        ),
        (
            "06_petgcf_eng",
            "PETG-CF",
            "bambu_tungsten_carbide_06",
            "engineering_plate",
            45.0,
        ),
        (
            "08_petgcf_eng",
            "PETG-CF",
            "bambu_tungsten_carbide_08",
            "engineering_plate",
            45.0,
        ),
        (
            "02_pla_eng",
            "PLA",
            "bambu_hardened_steel_02",
            "engineering_plate",
            45.0,
        ),
        (
            "04_pla_eng",
            "PLA",
            "bambu_tungsten_carbide_04",
            "engineering_plate",
            45.0,
        ),
        (
            "06_pla_eng",
            "PLA",
            "bambu_tungsten_carbide_06",
            "engineering_plate",
            45.0,
        ),
        (
            "08_pla_eng",
            "PLA",
            "bambu_tungsten_carbide_08",
            "engineering_plate",
            45.0,
        ),
    ] {
        let out_3mf = home.join(format!("dome_{tag}.3mf"));
        let (rc_b, out_b, err_b) = run_m3f_isolated(
            &[
                "build",
                &dome_stl.to_string_lossy(),
                "-o",
                &out_3mf.to_string_lossy(),
                "--material",
                mat,
                "--printer",
                "bambu_p2s",
                "--hotend",
                hotend,
                "--plate",
                plate,
                "--lang",
                "zh",
                "--json",
            ],
            home,
            &[],
        );
        assert_eq!(
            rc_b, 0,
            "curved dome build failed for {tag}: stderr={err_b}\nstdout={out_b}"
        );
        let bj: Value = serde_json::from_str(&out_b).unwrap();
        assert_eq!(bj["interop_passed"], true, "{tag} interop");
        assert_eq!(bj["static_audit_passed"], true, "{tag} static");
        let ow_spd = bj["process"]["outer_wall_speed_mm_s"].as_f64().unwrap();
        assert!(
            ow_spd >= min_ow_speed,
            "{tag} outer_wall_speed {ow_spd} crushed below {min_ow_speed}"
        );
    }

    // Verify human `m3f build --lang zh` on CryoGrip Pro shows CryoGrip Pro, 碳化钨, 螺旋体 (never SuperTack / Tungsten Carbide / gyroid)
    let cryo_human = home.join("dome_cryo_human.3mf");
    let (rc_ch, out_ch, err_ch) = run_m3f_isolated(
        &[
            "build",
            &dome_stl.to_string_lossy(),
            "-o",
            &cryo_human.to_string_lossy(),
            "--material",
            "PETG-CF",
            "--printer",
            "bambu_p2s",
            "--hotend",
            "bambu_tungsten_carbide_04",
            "--plate",
            "cryogrip_pro",
            "--lang",
            "zh",
        ],
        home,
        &[],
    );
    assert_eq!(rc_ch, 0, "cryo human build failed: {err_ch}");
    assert!(
        out_ch.contains("低温冷板 CryoGrip Pro"),
        "build zh missing CryoGrip Pro:\n{out_ch}"
    );
    assert!(
        out_ch.contains("碳化钨"),
        "build zh missing 碳化钨:\n{out_ch}"
    );
    assert!(
        out_ch.contains("螺旋体"),
        "build zh missing 螺旋体:\n{out_ch}"
    );
    assert!(
        !out_ch.contains("SuperTack"),
        "build zh leaked SuperTack for cryogrip_pro:\n{out_ch}"
    );
    assert!(
        !out_ch.contains("Tungsten Carbide"),
        "build zh leaked Tungsten Carbide:\n{out_ch}"
    );
}

#[cfg(unix)]
#[test]
fn doctor_detects_headless_container_slicer_backend_and_fails_closed_when_missing() {
    use std::os::unix::fs::PermissionsExt;

    let td = tempfile::tempdir().unwrap();
    let home = td.path();

    // 1. Fake container runtime returning valid `image inspect --format {{json .}}`
    let fake_rt = home.join("fake_docker.sh");
    std::fs::write(
        &fake_rt,
        concat!(
            "#!/bin/sh\n",
            "if [ \"$1\" = \"image\" ] && [ \"$2\" = \"inspect\" ]; then\n",
            "  printf '{\"Id\":\"sha256:feedface\",\"Architecture\":\"amd64\",\"Config\":{\"Labels\":{\"org.opencontainers.image.version\":\"02.09.02.65\"}}}\\n'\n",
            "  exit 0\n",
            "fi\n",
            "exit 1\n",
        ),
    )
    .unwrap();
    std::fs::set_permissions(&fake_rt, std::fs::Permissions::from_mode(0o755)).unwrap();

    let fake_rt_str = fake_rt.to_string_lossy().into_owned();
    let (rc_ok, out_ok, err_ok) = run_m3f_isolated(
        &["doctor", "--lang", "en", "--json"],
        home,
        &[
            ("M3F_SLICER_BACKEND", "container"),
            ("M3F_CONTAINER_RUNTIME", &fake_rt_str),
            ("M3F_SLICER_IMAGE", "m3f-bambu-slicer:test"),
        ],
    );
    assert_eq!(rc_ok, 0, "doctor container probe failed: {err_ok}");
    let dj: Value = serde_json::from_str(&out_ok).unwrap();
    assert_eq!(dj["stage2_slicer_ready"], true);
    assert_eq!(dj["slicer"]["backend"], "container");
    assert_eq!(dj["slicer"]["container_image"], "m3f-bambu-slicer:test");
    assert_eq!(dj["slicer"]["version"], "02.09.02.65");

    // 2. When `M3F_SLICER_BACKEND=container` and runtime reports image missing, doctor MUST report not ready (never silently fall back to desktop app)
    let miss_rt = home.join("miss_docker.sh");
    std::fs::write(&miss_rt, "#!/bin/sh\nexit 1\n").unwrap();
    std::fs::set_permissions(&miss_rt, std::fs::Permissions::from_mode(0o755)).unwrap();
    let miss_rt_str = miss_rt.to_string_lossy().into_owned();
    let (rc_m, out_m, _) = run_m3f_isolated(
        &["doctor", "--lang", "en", "--json"],
        home,
        &[
            ("M3F_SLICER_BACKEND", "container"),
            ("M3F_CONTAINER_RUNTIME", &miss_rt_str),
            ("M3F_SLICER_IMAGE", "m3f-bambu-slicer:missing"),
        ],
    );
    assert_eq!(rc_m, 0);
    let mj: Value = serde_json::from_str(&out_m).unwrap();
    assert_eq!(mj["stage2_slicer_ready"], false);
    assert_eq!(mj["slicer"]["backend"], "none");
    assert_eq!(mj["slicer"]["source"], "container_not_found");
}

#[test]
fn exhaustive_100pct_per_object_coverage_multipart_shadowing_vlh_020_016_and_ast08() {
    use flate2::Compression;
    use flate2::write::DeflateEncoder;
    use m3f::archive::{ZipArchive, ZipReadLimits};
    use m3f::gcode::analyze::{AnalyzeGcodeInput, analyze_gcode_text};
    use m3f::physics::vlh_smoothing::{VlhSmoothingParams, VlhTargetBand, solve_vlh_smooth_curve};
    use m3f::rules::bambu_audit::audit_bambu_3mf_static_bytes;
    use m3f::rules::profiles::make_universal_preflight_policy;
    use std::io::Write;

    // 1. Solver: unlocked interior 0.20 <-> 0.16 mm MUST insert 0.18 mm smoothing band (>= 2 layers)
    let mut vp = VlhSmoothingParams::defaults_for("bambu_petg_cf", 0.40, 88.5);
    vp.bands.push(VlhTargetBand {
        min_z_mm: 59.60,
        max_z_mm: 70.40,
        target_layer_height_mm: 0.16,
        locked: false,
        label: "thread_band".into(),
    });
    let vrep = solve_vlh_smooth_curve(&vp).unwrap();
    let hs: Vec<f64> = vrep.bands.iter().map(|b| b.layer_height_mm).collect();
    assert!(
        hs.iter().any(|&h| (h - 0.18).abs() < 0.005),
        "unlocked 0.20<->0.16 MUST insert 0.18 mm transition band, got {hs:?}"
    );
    for b in &vrep.bands {
        if b.is_transition {
            assert!(
                (b.max_z_mm - b.min_z_mm) >= 2.0 * b.layer_height_mm - 0.01,
                "transition band [{}, {}] @ H={} too thin for >=2 layers",
                b.min_z_mm,
                b.max_z_mm,
                b.layer_height_mm
            );
        }
    }

    // Build a clean baseline 3MF via `m3f build` using existing unit_box.step fixture
    let td = tempfile::tempdir().unwrap();
    let home = td.path();
    let step_fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join("unit_box.step");
    let manifest_path = home.join("base_manifest.json");
    let manifest = serde_json::json!({
        "title": "enum-cov-test",
        "material": "PETG-CF",
        "parts": [{
            "path": step_fixture.to_string_lossy(),
            "name": "cov_box",
            "layer_ranges": [
                { "min_z": 4.0, "max_z": 12.0, "options": { "layer_height": "0.16" } }
            ]
        }]
    });
    std::fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )
    .unwrap();
    let out_3mf = home.join("base.3mf");
    let (rc_b, out_b, err_b) = run_m3f_isolated(
        &[
            "build",
            "--manifest",
            &manifest_path.to_string_lossy(),
            "--printer",
            "bambu_p2s",
            "--hotend",
            "bambu_tungsten_carbide_04",
            "--plate",
            "engineering_plate",
            "-o",
            &out_3mf.to_string_lossy(),
            "--json",
        ],
        home,
        &[],
    );
    assert_eq!(rc_b, 0, "baseline build failed: {err_b} {out_b}");
    let base_bytes = std::fs::read(&out_3mf).unwrap();
    let mut pol = make_universal_preflight_policy(false, false, true, false);
    pol.forbid_support = true;

    let rep_ok =
        audit_bambu_3mf_static_bytes(&out_3mf, &base_bytes, &pol, None, "slide", Some("enclosed"))
            .unwrap();
    assert!(rep_ok.passed, "baseline should pass: {:?}", rep_ok.failures);
    assert_eq!(rep_ok.plate_count, 1);
    assert_eq!(rep_ok.total_object_count, 1);
    assert_eq!(rep_ok.audited_object_count, 1);
    let obj0 = &rep_ok.plates_inventory[0].objects[0];
    assert!(obj0.missing_domains.is_empty());
    assert_eq!(obj0.rule_domains_checked, obj0.rule_domains_total);
    assert!(
        obj0.rule_domains_total >= 10,
        "expected >= 10 rule domains tracked per object, got {}",
        obj0.rule_domains_total
    );
    assert!(
        obj0.vlh_audited
            && obj0.strength_audited
            && obj0.six_pillars_audited
            && obj0.panoramic_audited
            && obj0.irn_audited
    );

    // Helper to patch zip entries in memory using m3f's ZipArchive + flate2
    let patch_zip = |raw: &[u8], edits: &[(&str, String)]| -> Vec<u8> {
        let zin = ZipArchive::from_bytes(raw.to_vec(), &ZipReadLimits::default()).unwrap();
        let mut out = Vec::new();
        let mut cd = Vec::new();
        let mut count = 0u16;
        let mut names: Vec<String> = zin.entries().keys().cloned().collect();
        for (k, _) in edits {
            if !names.iter().any(|n| n == k) {
                names.push((*k).to_string());
            }
        }
        for name in &names {
            let data = if let Some((_, repl)) = edits.iter().find(|(k, _)| *k == name.as_str()) {
                repl.as_bytes().to_vec()
            } else {
                zin.read_entry(name, 32 * 1024 * 1024).unwrap()
            };
            let off = out.len() as u32;
            let crc = crc32fast::hash(&data);
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::fast());
            enc.write_all(&data).unwrap();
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

            cd.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&8u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&(comp.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
            cd.extend_from_slice(&(nb.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&off.to_le_bytes());
            cd.extend_from_slice(nb);
            count += 1;
        }
        let cd_off = out.len() as u32;
        out.extend_from_slice(&cd);
        out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&(cd.len() as u32).to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    };

    // 2. Mutant A: Multi-part <part> shadowing (Part 1 illegal wall_loops=1 + enable_support=1 + wall_sequence='outer wall/inner wall',
    //    shadowed by Part 2 with legal values!). MUST fail STR-01, forbid_support, CHD-01!
    let zin0 = ZipArchive::from_bytes(base_bytes.clone(), &ZipReadLimits::default()).unwrap();
    let ms_str = String::from_utf8(
        zin0.read_entry("Metadata/model_settings.config", 4 * 1024 * 1024)
            .unwrap(),
    )
    .unwrap();
    let bad_parts_xml = ms_str.replace(
        "</part>",
        concat!(
            "  <metadata key=\"wall_loops\" value=\"1\"/>\n",
            "  <metadata key=\"enable_support\" value=\"1\"/>\n",
            "  <metadata key=\"wall_sequence\" value=\"outer wall/inner wall\"/>\n",
            "</part>\n",
            "<part id=\"99\" subtype=\"normal_part\">\n",
            "  <metadata key=\"name\" value=\"shadow_part\"/>\n",
            "  <metadata key=\"wall_loops\" value=\"6\"/>\n",
            "  <metadata key=\"enable_support\" value=\"0\"/>\n",
            "  <metadata key=\"wall_sequence\" value=\"inner-outer-inner wall\"/>\n",
            "</part>",
        ),
    );
    let raw_part_shadow = patch_zip(
        &base_bytes,
        &[("Metadata/model_settings.config", bad_parts_xml)],
    );
    let rep_shadow = audit_bambu_3mf_static_bytes(
        &out_3mf,
        &raw_part_shadow,
        &pol,
        None,
        "slide",
        Some("enclosed"),
    )
    .unwrap();
    let j_shadow = rep_shadow.failures.join("\n");
    assert!(!rep_shadow.passed, "multi-part shadowing mutant MUST fail");
    assert!(
        j_shadow.contains("STR-01"),
        "expected STR-01 on shadowed part, got:\n{j_shadow}"
    );
    assert!(
        j_shadow.contains("enable_support=1"),
        "expected forbid_support on shadowed part, got:\n{j_shadow}"
    );
    assert!(
        j_shadow.contains("CHD-01"),
        "expected CHD-01 on shadowed part, got:\n{j_shadow}"
    );

    // 3. Mutant B: Duplicate LCR <object id="1"> + unlocked interior 0.20 -> 0.16 jump + 1-layer [0.60..0.80]=0.16 orphan!
    let bad_lcr_020_016 = r#"<?xml version="1.0" encoding="UTF-8"?>
<objects>
  <object id="1">
    <range min_z="0.60" max_z="0.80">
      <option opt_key="extruder">0</option>
      <option opt_key="layer_height">0.16</option>
    </range>
    <range min_z="10.00" max_z="16.00">
      <option opt_key="extruder">0</option>
      <option opt_key="layer_height">0.16</option>
    </range>
  </object>
  <object id="1">
    <range min_z="17.00" max_z="18.00">
      <option opt_key="extruder">0</option>
      <option opt_key="layer_height">0.20</option>
    </range>
  </object>
</objects>"#
        .to_string();
    let raw_lcr_bad = patch_zip(
        &base_bytes,
        &[("Metadata/layer_config_ranges.xml", bad_lcr_020_016)],
    );
    let rep_lcr = audit_bambu_3mf_static_bytes(
        &out_3mf,
        &raw_lcr_bad,
        &pol,
        None,
        "slide",
        Some("enclosed"),
    )
    .unwrap();
    let j_lcr = rep_lcr.failures.join("\n");
    assert!(!rep_lcr.passed);
    assert!(
        j_lcr.contains("ENUM-02"),
        "expected ENUM-02 on duplicate LCR id, got:\n{j_lcr}"
    );
    assert!(
        j_lcr.contains("VLH-SMOOTH-01"),
        "expected VLH-SMOOTH-01 on 0.20->0.16 jump & 1-layer orphan, got:\n{j_lcr}"
    );
    assert!(
        j_lcr.contains("孤立单层"),
        "expected 1-layer orphan detection, got:\n{j_lcr}"
    );

    // 4. Mutant C (Stage-2 G-code):
    //    (a) 0.20 -> 0.16 unsmoothed jump -> VLH-SMOOTH-03
    //    (b) expected_plate_object_count=2 with only 1 OBJECT_ID in G-code -> ENUM-GC-01
    //    (c) 12 outer-wall Spiral Lift (G3 Z+0.4 I1.22 J0) moves swinging +1.22 mm outside convex hull -> AST-08
    let mut gc_bad = String::from("; generated by Bambu Studio\n");
    for layer in 1..=14 {
        let z = if layer <= 6 {
            0.20 * (layer as f64)
        } else {
            1.20 + 0.16 * ((layer - 6) as f64)
        };
        let lh = if layer <= 6 { 0.20 } else { 0.16 };
        gc_bad.push_str(&format!(
            "; CHANGE_LAYER\n; Z_HEIGHT: {z:.2}\n; LAYER_HEIGHT: {lh:.2}\n\
; start printing object, unique label id: 101\n\
; FEATURE: Outer wall\n\
G1 X100 Y100 Z{z:.2} F2400\n\
G1 X140 Y100 E1.0\n\
G1 X140 Y140 E1.0\n\
G1 X100 Y140 E1.0\n\
G1 X100 Y100 E1.0\n\
G1 X140 Y120 E0.5\n\
G1 E-1.0 F2400\n\
G3 Z{zh:.2} I1.22 J0.0 P1 F60000\n\
G1 X120 Y120 Z{zh:.2}\n\
G1 Z{z:.2}\n\
G1 E1.0 F1800\n\
; stop printing object, unique label id: 101\n",
            zh = z + 0.40
        ));
    }
    let mut g_inp = AnalyzeGcodeInput::with_policy(8, &pol);
    g_inp.plate_material_id = Some("bambu_petg_cf".to_string());
    g_inp.expected_plate_object_count = 2;
    let g_rep = analyze_gcode_text(&gc_bad, &g_inp);
    let gj = g_rep.failures.join("\n");
    assert!(
        g_rep.failures.iter().any(|f| f.contains("VLH-SMOOTH-03")),
        "expected VLH-SMOOTH-03 on 0.20->0.16 G-code jump, got:\n{gj}"
    );
    assert!(
        g_rep.failures.iter().any(|f| f.contains("ENUM-GC-01")),
        "expected ENUM-GC-01 on missing G-code object, got:\n{gj}"
    );
    assert!(
        g_rep.outer_wall_spiral_overshoot_count >= 12
            && g_rep.outer_wall_spiral_max_overshoot_mm > 1.0
            && g_rep.failures.iter().any(|f| f.contains("AST-08")),
        "expected AST-08 on outer-wall Spiral Lift overshoot (cnt={}, max={}), got:\n{gj}",
        g_rep.outer_wall_spiral_overshoot_count,
        g_rep.outer_wall_spiral_max_overshoot_mm
    );

    // 5. Mutant D (Full-carrier LCR <range> & <part> smuggling across ALL 6 core domains):
    //    Smuggle violations inside LCR <range> and <part> on Object 1 and assert EVERY ONE is caught!
    let bad_lcr_smuggle = r#"<?xml version="1.0" encoding="UTF-8"?>
<objects>
  <object id="1">
    <range min_z="2.00" max_z="6.00">
      <option opt_key="extruder">0</option>
      <option opt_key="layer_height">0.20</option>
      <option opt_key="wall_loops">1</option>
      <option opt_key="sparse_infill_pattern">grid</option>
      <option opt_key="seam_slope_type">none</option>
      <option opt_key="seam_slope_steps">4</option>
      <option opt_key="seam_slope_gap">30%</option>
      <option opt_key="reduce_infill_retraction">1</option>
      <option opt_key="z_direction_outwall_speed_continuous">0</option>
      <option opt_key="wall_sequence">outer wall/inner wall</option>
      <option opt_key="thick_bridges">1</option>
      <option opt_key="staggered_inner_seams">1</option>
    </range>
  </object>
</objects>"#
        .to_string();
    let raw_smuggle = patch_zip(
        &base_bytes,
        &[("Metadata/layer_config_ranges.xml", bad_lcr_smuggle)],
    );
    let rep_smuggle = audit_bambu_3mf_static_bytes(
        &out_3mf,
        &raw_smuggle,
        &pol,
        None,
        "slide",
        Some("enclosed"),
    )
    .unwrap();
    let j_sm = rep_smuggle.failures.join("\n");
    assert!(!rep_smuggle.passed, "LCR full-carrier smuggling MUST fail");
    for expected_code in [
        "STR-01",
        "STR-03",
        "SC-01",
        "SC-04",
        "SC-09b",
        "AST-04",
        "SRF-02",
        "CHD-01",
        "thick_bridges",
        "staggered_inner_seams",
    ] {
        assert!(
            j_sm.contains(expected_code),
            "expected {expected_code} caught inside LCR <range>, got:\n{j_sm}"
        );
    }

    // 6. Mutant E (Slope Lift ramp vs true unhopped outer-wall crossing):
    //    Valid 3° Slope Lift ramp (+0.40 mm over 7.63 mm) must NOT be misclassified as unhopped,
    //    while flat unhopped travel, under-hopped (+0.10 mm), and ultra-shallow (40 mm) drags MUST be caught.
    let mut pol_cross = pol.clone();
    pol_cross.max_unhopped_outer_wall_crossings = Some(0);
    let make_crossing_gcode = |travel_line: &str| -> String {
        format!(
            concat!(
                "; EXECUTABLE_BLOCK_START\n",
                "; CHANGE_LAYER\n",
                "; Z_HEIGHT: 0.40\n",
                "; LAYER_HEIGHT: 0.20\n",
                "M83\n",
                "; FEATURE: Outer wall\n",
                "; LINE_WIDTH: 0.45\n",
                "G1 X10.0 Y10.0 Z0.40 F60000\n",
                "G1 X10.0 Y30.0 Z0.40 E1.0 F2700\n",
                "G1 X30.0 Y30.0 Z0.40 E1.0 F2700\n",
                "G1 X30.0 Y10.0 Z0.40 E1.0 F2700\n",
                "G1 X10.0 Y10.0 Z0.40 E1.0 F2700\n",
                "; FEATURE: Inner wall\n",
                "G1 X15.0 Y20.0 Z0.40 F60000\n",
                "G1 X13.0 Y20.0 Z0.40 E0.1 F4500\n",
                "G1 E-0.7 F2400\n",
                "{}\n",
                "; EXECUTABLE_BLOCK_END\n"
            ),
            travel_line
        )
    };
    let g_in = AnalyzeGcodeInput::with_policy(3, &pol_cross);
    // 6a: Real 3° Slope Lift (+0.40 mm over 7.63 mm crossing X=10 wall) -> 0 unhopped crossings
    let rep_slope = analyze_gcode_text(&make_crossing_gcode("G1 X5.37 Y20.0 Z0.80 F60000"), &g_in);
    assert_eq!(
        rep_slope.unhopped_outer_wall_crossings, 0,
        "valid 3-deg Slope Lift Z-hop ramp must not be flagged as unhopped"
    );
    // 6b: Flat unhopped travel crossing X=10 wall -> 1 unhopped crossing
    let rep_flat = analyze_gcode_text(&make_crossing_gcode("G1 X5.0 Y20.0 Z0.40 F60000"), &g_in);
    assert_eq!(
        rep_flat.unhopped_outer_wall_crossings, 1,
        "flat unhopped outer-wall crossing must be flagged"
    );
    // 6c: Under-hopped ramp (+0.10 mm < 0.15 mm) -> 1 unhopped crossing
    let rep_low = analyze_gcode_text(&make_crossing_gcode("G1 X5.37 Y20.0 Z0.50 F60000"), &g_in);
    assert_eq!(
        rep_low.unhopped_outer_wall_crossings, 1,
        "under-hopped (<0.15 mm) ramp crossing must be flagged"
    );
    // 6d: Ultra-shallow drag (+0.40 mm over 40 mm, slope 0.57 deg < 2.0 deg) -> 1 unhopped crossing
    let rep_shallow =
        analyze_gcode_text(&make_crossing_gcode("G1 X-27.0 Y20.0 Z0.80 F60000"), &g_in);
    assert_eq!(
        rep_shallow.unhopped_outer_wall_crossings, 1,
        "ultra-shallow bed-drag crossing must be flagged"
    );

    // 7. Mutant F (Per-object heat-set insert audit HSI-01..06 + PRV-06 tamper defense + O(1) fast-path):
    //    Inject `Metadata/hardware_kit_fasteners.config` with `mode="self_tapping"` (HSI-06)
    //    and `mode="heatset"` with unknown catalog code / missing bores (HSI-01/02) + PRV-06 tamper check!
    let mut pol_hsi = pol.clone();
    pol_hsi.enforce_heatset_insert_audit = true;
    // 7a: Verify every object in the baseline archive reports `heatset_inserts_audited = true` (14/14 domains!)
    let rep_base_hsi = audit_bambu_3mf_static_bytes(
        &out_3mf,
        &base_bytes,
        &pol_hsi,
        None,
        "slide",
        Some("enclosed"),
    )
    .unwrap();
    for pl in &rep_base_hsi.plates_inventory {
        for o in &pl.objects {
            assert!(
                o.heatset_inserts_audited && o.missing_domains.is_empty(),
                "expected heatset_inserts_audited=true on every object, got: {o:?}"
            );
        }
    }
    // 7b: Declaring `mode="self_tapping"` MUST trigger HSI-06!
    let bad_fasteners_st = serde_json::json!({
        "schema_version": 1,
        "objects": [{
            "object_index": 1,
            "object_name": "item_1",
            "plate_id": 1,
            "mode": "self_tapping"
        }]
    })
    .to_string();
    let raw_st = patch_zip(
        &base_bytes,
        &[("Metadata/hardware_kit_fasteners.config", bad_fasteners_st)],
    );
    let rep_st =
        audit_bambu_3mf_static_bytes(&out_3mf, &raw_st, &pol_hsi, None, "slide", Some("enclosed"))
            .unwrap();
    let j_st = rep_st.failures.join("\n");
    assert!(
        j_st.contains("HSI-06"),
        "expected HSI-06 for self_tapping mode, got:\n{j_st}"
    );
    // 7c: Declaring `mode="heatset"` with non-catalog code MUST trigger HSI-01!
    let bad_fasteners_cat = serde_json::json!({
        "schema_version": 1,
        "objects": [{
            "object_index": 1,
            "object_name": "item_1",
            "plate_id": 1,
            "mode": "heatset",
            "holes": [{"insert_code": "M3*99*99", "count": 2, "mounting": "blind", "axis": "z"}]
        }]
    })
    .to_string();
    let raw_cat = patch_zip(
        &base_bytes,
        &[("Metadata/hardware_kit_fasteners.config", bad_fasteners_cat)],
    );
    let rep_cat = audit_bambu_3mf_static_bytes(
        &out_3mf,
        &raw_cat,
        &pol_hsi,
        None,
        "slide",
        Some("enclosed"),
    )
    .unwrap();
    let j_cat = rep_cat.failures.join("\n");
    assert!(
        j_cat.contains("HSI-01"),
        "expected HSI-01 for non-catalog insert code, got:\n{j_cat}"
    );
    // 7d: Declaring `mode="heatset"` with real catalog code `M3*4*4` on a solid box (0 bores) MUST trigger HSI-02!
    let bad_fasteners_missing = serde_json::json!({
        "schema_version": 1,
        "objects": [{
            "object_index": 1,
            "object_name": "item_1",
            "plate_id": 1,
            "mode": "heatset",
            "holes": [{"insert_code": "M3*4*4", "count": 2, "mounting": "blind", "axis": "z"}]
        }]
    })
    .to_string();
    let raw_miss = patch_zip(
        &base_bytes,
        &[(
            "Metadata/hardware_kit_fasteners.config",
            bad_fasteners_missing,
        )],
    );
    let rep_miss = audit_bambu_3mf_static_bytes(
        &out_3mf,
        &raw_miss,
        &pol_hsi,
        None,
        "slide",
        Some("enclosed"),
    )
    .unwrap();
    let j_miss = rep_miss.failures.join("\n");
    assert!(
        j_miss.contains("HSI-02"),
        "expected HSI-02 when declared M3*4*4 bores are absent in mesh, got:\n{j_miss}"
    );

    // 8. Mutant G (Stage-1 static AST-08 parity: Spiral Lift & Auto Lift on PETG-CF MUST be caught WITHOUT Docker!):
    let mut ps_spiral: serde_json::Value = {
        let zr = m3f::archive::zip::ZipArchive::from_bytes(
            base_bytes.clone(),
            &m3f::archive::zip::ZipReadLimits::default(),
        )
        .unwrap();
        let bytes = zr
            .read_entry("Metadata/project_settings.config", 8 * 1024 * 1024)
            .unwrap();
        serde_json::from_slice(&bytes).unwrap()
    };
    let n_z = ps_spiral["filament_z_hop_types"]
        .as_array()
        .map(|a| a.len())
        .unwrap_or(1);
    ps_spiral["filament_z_hop_types"] =
        serde_json::Value::Array(vec![serde_json::json!("Spiral Lift"); n_z]);
    let raw_spiral = patch_zip(
        &base_bytes,
        &[(
            "Metadata/project_settings.config",
            serde_json::to_string_pretty(&ps_spiral).unwrap(),
        )],
    );
    let rep_spiral = audit_bambu_3mf_static_bytes(
        &out_3mf,
        &raw_spiral,
        &pol_hsi,
        None,
        "slide",
        Some("enclosed"),
    )
    .unwrap();
    let j_sp = rep_spiral.failures.join("\n");
    assert!(
        j_sp.contains("AST-08"),
        "Stage-1 static audit MUST catch Spiral Lift on PETG-CF with AST-08, got:\n{j_sp}"
    );

    // Also verify Auto Lift on PETG-CF is caught in Stage-1 (Bambu Studio delegates Auto Lift to Spiral Lift on outer walls)
    let mut ps_auto = ps_spiral.clone();
    ps_auto["filament_z_hop_types"] =
        serde_json::Value::Array(vec![serde_json::json!("Auto Lift"); n_z]);
    let raw_auto = patch_zip(
        &base_bytes,
        &[(
            "Metadata/project_settings.config",
            serde_json::to_string_pretty(&ps_auto).unwrap(),
        )],
    );
    let rep_auto = audit_bambu_3mf_static_bytes(
        &out_3mf,
        &raw_auto,
        &pol_hsi,
        None,
        "slide",
        Some("enclosed"),
    )
    .unwrap();
    let j_au = rep_auto.failures.join("\n");
    assert!(
        j_au.contains("AST-08"),
        "Stage-1 static audit MUST catch Auto Lift on PETG-CF with AST-08, got:\n{j_au}"
    );
}
