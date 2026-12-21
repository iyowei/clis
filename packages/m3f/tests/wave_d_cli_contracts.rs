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
        &["interop"],
        &["roundtrip"],
        &["receipt"],
        &["solve"],
        &["record"],
        &["materials"],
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
