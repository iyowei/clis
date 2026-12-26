//! End-to-end coherence & adversarial regression tests for:
//! 1. Hardware catalog airduct topology & fan accessories (`left_aux_fan_installed`, `external_exhaust_kit`, `ventobox_replaces_left_aux`)
//! 2. Closed-form 4-fan + dual-mode airduct solver (`m3f solve airflow`)
//! 3. `m3f build` P2S trigger key synthesis (`temperature_vitrification`, `chamber_temperatures`,
//!    `additional_cooling_fan_speed`, `first_x_layer_fan_speed`, `during_print_exhaust_fan_speed`) & wind-aware layout
//! 4. Static `AIRDUCT-01..04` mutant detection
//! 5. Stage-2 G-code `M145` / `M106 P2` / `M106 P3` / `M106 P10` / `M142` state machine (`ILA-02` + `AIRDUCT-GC-01..02`)
//! 6. MQTTS P2S `device.airduct` telemetry parsing & CLI `--lang en` zero-CJK contract.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::Path;
use std::process::Command;

use flate2::Compression;
use flate2::write::DeflateEncoder;
use serde_json::{Value, json};

use m3f::archive::zip::{ZipArchive, ZipReadLimits};
use m3f::builder::layout::{
    AirflowLayoutHint, LayoutRequestItem, detect_right_airflow_occlusion,
    pack_items_with_airflow_awareness,
};
use m3f::gcode::analyze::{AnalyzeGcodeInput, analyze_gcode_text};
use m3f::lan::mqtts::parse_bambu_telemetry;
use m3f::rules::bambu_audit::audit_bambu_3mf_static_bytes;
use m3f::rules::profiles::make_universal_preflight_policy;

fn m3f_bin() -> &'static str {
    env!("CARGO_BIN_EXE_m3f")
}

fn has_cjk(s: &str) -> bool {
    s.chars()
        .any(|c| ('\u{3400}'..='\u{9FFF}').contains(&c) || ('\u{F900}'..='\u{FAFF}').contains(&c))
}

fn run_m3f_isolated(args: &[&str], home: &Path) -> (i32, String, String) {
    let out = Command::new(m3f_bin())
        .args(args)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("M3F_CONFIG_DIR", home.join(".config").join("m3f"))
        .env("M3F_CACHE_DIR", home.join(".cache").join("m3f"))
        .env("M3F_OFFLINE", "1")
        .env("M3F_NO_GUI", "1")
        .env("NO_COLOR", "1")
        .output()
        .expect("spawn m3f");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

fn make_binary_stl_box_bytes(w: f32, d: f32, h: f32) -> Vec<u8> {
    let verts = [
        [0.0, 0.0, 0.0],
        [w, 0.0, 0.0],
        [w, d, 0.0],
        [0.0, d, 0.0],
        [0.0, 0.0, h],
        [w, 0.0, h],
        [w, d, h],
        [0.0, d, h],
    ];
    let tris: [[usize; 3]; 12] = [
        [0, 2, 1],
        [0, 3, 2],
        [4, 5, 6],
        [4, 6, 7],
        [0, 1, 5],
        [0, 5, 4],
        [2, 3, 7],
        [2, 7, 6],
        [0, 4, 7],
        [0, 7, 3],
        [1, 2, 6],
        [1, 6, 5],
    ];
    let mut out = Vec::with_capacity(84 + 12 * 50);
    out.extend_from_slice(&[0u8; 80]);
    out.extend_from_slice(&(tris.len() as u32).to_le_bytes());
    for [a, b, c] in tris {
        out.extend_from_slice(&[0u8; 12]);
        for idx in [a, b, c] {
            for coord in verts[idx] {
                out.extend_from_slice(&coord.to_le_bytes());
            }
        }
        out.extend_from_slice(&0u16.to_le_bytes());
    }
    out
}

/// Mutate specific JSON keys in `Metadata/project_settings.config` (and optionally
/// `Metadata/filament_settings_1.config`) inside a 3MF ZIP archive and return raw ZIP bytes.
fn mutate_3mf_settings(
    src_3mf: &Path,
    ps_patch: &[(&str, Value)],
    sync_filament_snapshot: bool,
) -> Vec<u8> {
    let raw = std::fs::read(src_3mf).expect("read src 3mf");
    let zf = ZipArchive::from_bytes(raw, &ZipReadLimits::default()).expect("parse zip");
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    for name in zf.entry_names() {
        let mut data = zf.read_entry(name, 64 * 1024 * 1024).expect("read entry");
        if name == "Metadata/project_settings.config"
            || (sync_filament_snapshot && name == "Metadata/filament_settings_1.config")
        {
            let mut val: Value = serde_json::from_slice(&data).expect("parse config json");
            if let Some(map) = val.as_object_mut() {
                for (k, v) in ps_patch {
                    map.insert((*k).to_string(), v.clone());
                }
            }
            data = serde_json::to_vec_pretty(&val).expect("serialize config json");
        }
        entries.push((name.to_string(), data));
    }

    // Minimal deterministic ZIP writer (DEFLATE)
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, data) in &entries {
        let crc = crc32fast::hash(data);
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(data).unwrap();
        let comp = enc.finish().unwrap();
        let lfh_off = out.len() as u32;
        let nb = name.as_bytes();
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0x5821u16.to_le_bytes());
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
        central.extend_from_slice(&0x5821u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&(comp.len() as u32).to_le_bytes());
        central.extend_from_slice(&(data.len() as u32).to_le_bytes());
        central.extend_from_slice(&(nb.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&lfh_off.to_le_bytes());
        central.extend_from_slice(nb);
    }
    let cd_off = out.len() as u32;
    let cd_sz = central.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    out.extend_from_slice(&cd_sz.to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

fn read_3mf_json_entry(path: &Path, entry: &str) -> Value {
    let raw = std::fs::read(path).expect("read 3mf");
    let zf = ZipArchive::from_bytes(raw, &ZipReadLimits::default()).expect("parse 3mf");
    let data = zf.read_entry(entry, 32 * 1024 * 1024).expect("read entry");
    serde_json::from_slice(&data).expect("parse json")
}

#[test]
fn build_emits_exact_p2s_airduct_trigger_keys_for_pla_petg_cf_and_abs() {
    let td = tempfile::tempdir().expect("tempdir");
    let home = td.path();

    let (rc_hw, out_hw, err_hw) = run_m3f_isolated(
        &[
            "hardware",
            "set",
            "--printer",
            "bambu_p2s",
            "--hotend",
            "bambu_tungsten_carbide_04",
            "--plate",
            "engineering_plate",
            "--left-aux-fan",
            "on",
            "--exhaust-kit",
            "on",
            "--lang",
            "en",
            "--json",
        ],
        home,
    );
    assert_eq!(rc_hw, 0, "hardware set failed: {err_hw}");
    let hw_json: Value = serde_json::from_str(&out_hw).unwrap();
    assert_eq!(hw_json["hardware"]["left_aux_fan_installed"], true);
    assert_eq!(hw_json["hardware"]["external_exhaust_kit"], true);
    assert_eq!(hw_json["hardware"]["ventobox_replaces_left_aux"], false);

    // Hardware show in --lang en must have zero CJK
    let (rc_show, show_en, _) = run_m3f_isolated(&["hardware", "show", "--lang", "en"], home);
    assert_eq!(rc_show, 0);
    assert!(
        !has_cjk(&show_en),
        "CJK leak in hardware show --lang en:\n{show_en}"
    );

    let box_stl = home.join("compact_box.stl");
    std::fs::write(&box_stl, make_binary_stl_box_bytes(35.0, 35.0, 20.0)).unwrap();

    // 1. PLA on P2S with left aux fan installed -> cooling mode (vitrif=45, chamber=0, aux>0)
    let pla_3mf = home.join("pla.bambu.3mf");
    let (rc_pla, out_pla, err_pla) = run_m3f_isolated(
        &[
            "build",
            &box_stl.to_string_lossy(),
            "-o",
            &pla_3mf.to_string_lossy(),
            "--material",
            "PLA",
            "--lang",
            "en",
            "--json",
        ],
        home,
    );
    assert_eq!(rc_pla, 0, "PLA build failed: {err_pla}");
    let j_pla: Value = serde_json::from_str(&out_pla).unwrap();
    assert_eq!(j_pla["airflow"]["airduct_mode"], "cooling_mode");
    assert_eq!(j_pla["airflow"]["m145_mode_code"], 0);
    assert_eq!(j_pla["airflow"]["left_aux_decision"], "enable");
    assert!(j_pla["filament"]["aux_fan_pct"].as_f64().unwrap() >= 50.0);

    let ps_pla = read_3mf_json_entry(&pla_3mf, "Metadata/project_settings.config");
    let fs_pla = read_3mf_json_entry(&pla_3mf, "Metadata/filament_settings_1.config");
    assert_eq!(ps_pla["temperature_vitrification"], json!(["45"]));
    assert_eq!(fs_pla["temperature_vitrification"], json!(["45"]));
    assert_eq!(ps_pla["chamber_temperatures"], json!(["0"]));
    assert_eq!(ps_pla["first_x_layer_fan_speed"], json!(["0"]));
    assert!(
        ps_pla["additional_cooling_fan_speed"][0]
            .as_str()
            .unwrap()
            .parse::<f64>()
            .unwrap()
            >= 50.0
    );

    // 2. ABS on P2S -> chamber_retention_mode + chamber_temperatures >= 40 (50C) + zero exhaust/aux
    let abs_3mf = home.join("abs.bambu.3mf");
    let (rc_abs, out_abs, err_abs) = run_m3f_isolated(
        &[
            "build",
            &box_stl.to_string_lossy(),
            "-o",
            &abs_3mf.to_string_lossy(),
            "--material",
            "ABS",
            "--lang",
            "en",
            "--json",
        ],
        home,
    );
    assert_eq!(rc_abs, 0, "ABS build failed: {err_abs}");
    let j_abs: Value = serde_json::from_str(&out_abs).unwrap();
    assert_eq!(j_abs["airflow"]["airduct_mode"], "chamber_retention_mode");
    assert_eq!(j_abs["airflow"]["right_fan_role"], "internal_filtration");
    assert_eq!(j_abs["airflow"]["right_fan_pct"], 100.0);
    assert_eq!(j_abs["airflow"]["left_aux_decision"], "disable");
    assert_eq!(j_abs["airflow"]["left_aux_fan_pct"], 0.0);
    assert_eq!(j_abs["airflow"]["exhaust_fan_pct"], 0.0);

    let ps_abs = read_3mf_json_entry(&abs_3mf, "Metadata/project_settings.config");
    let fs_abs = read_3mf_json_entry(&abs_3mf, "Metadata/filament_settings_1.config");
    assert_eq!(ps_abs["support_chamber_temp_control"], json!("0"));
    assert_eq!(ps_abs["chamber_temperatures"], json!(["50"]));
    assert_eq!(fs_abs["chamber_temperatures"], json!(["50"]));
    assert_eq!(ps_abs["temperature_vitrification"], json!(["75"]));
    assert_eq!(ps_abs["additional_cooling_fan_speed"], json!(["0"]));
    assert_eq!(ps_abs["during_print_exhaust_fan_speed"], json!(["0"]));

    // 3. PETG-CF on P2S -> chamber_retention_mode + 50% right filter + 0% left aux + 100% exhaust
    let petg_3mf = home.join("petg_cf.bambu.3mf");
    let (rc_petg, out_petg, err_petg) = run_m3f_isolated(
        &[
            "build",
            &box_stl.to_string_lossy(),
            "-o",
            &petg_3mf.to_string_lossy(),
            "--material",
            "PETG-CF",
            "--lang",
            "en",
            "--json",
        ],
        home,
    );
    assert_eq!(rc_petg, 0, "PETG-CF build failed: {err_petg}");
    let j_petg: Value = serde_json::from_str(&out_petg).unwrap();
    assert_eq!(j_petg["airflow"]["airduct_mode"], "chamber_retention_mode");
    assert_eq!(j_petg["airflow"]["right_fan_role"], "internal_filtration");
    assert_eq!(j_petg["airflow"]["right_fan_pct"], 50.0);
    assert_eq!(j_petg["airflow"]["left_aux_decision"], "disable");
    assert_eq!(j_petg["airflow"]["left_aux_fan_pct"], 0.0);
    assert_eq!(j_petg["airflow"]["exhaust_fan_pct"], 100.0);

    // 4. Static AIRDUCT-01..03 mutant rejections
    let mut pol = make_universal_preflight_policy(false, false, true, false);
    pol.enforce_3mf_interop = false;
    pol.enforce_gui_slot_resolution = false;
    pol.enforce_project_preset_naming = false;

    // 4a: PLA with leaked vitrification=55 -> AIRDUCT-01
    let mut_pla_vitrif = mutate_3mf_settings(
        &pla_3mf,
        &[("temperature_vitrification", json!(["55"]))],
        true,
    );
    let r1 = audit_bambu_3mf_static_bytes(&pla_3mf, &mut_pla_vitrif, &pol, None, "slide", None)
        .expect("audit pla vitrif mutant");
    assert!(
        r1.failures.iter().any(|f| f.contains("AIRDUCT-01")),
        "expected AIRDUCT-01 on PLA vitrif=55, got {:?}",
        r1.failures
    );

    // 4b: PETG-CF with vitrification=45 -> AIRDUCT-01
    let mut_petg_vitrif = mutate_3mf_settings(
        &petg_3mf,
        &[("temperature_vitrification", json!(["45"]))],
        true,
    );
    let r2 = audit_bambu_3mf_static_bytes(&petg_3mf, &mut_petg_vitrif, &pol, None, "slide", None)
        .expect("audit petg vitrif mutant");
    assert!(
        r2.failures.iter().any(|f| f.contains("AIRDUCT-01")),
        "expected AIRDUCT-01 on PETG-CF vitrif=45, got {:?}",
        r2.failures
    );

    // 4c: ABS with chamber_temperatures=0 -> AIRDUCT-02
    let mut_abs_ch = mutate_3mf_settings(&abs_3mf, &[("chamber_temperatures", json!(["0"]))], true);
    let r3 = audit_bambu_3mf_static_bytes(&abs_3mf, &mut_abs_ch, &pol, None, "slide", None)
        .expect("audit abs chamber mutant");
    assert!(
        r3.failures.iter().any(|f| f.contains("AIRDUCT-02")),
        "expected AIRDUCT-02 on ABS chamber=0, got {:?}",
        r3.failures
    );

    // 4d: PETG-CF with first_x_layer_fan_speed=40 -> AIRDUCT-03
    let mut_petg_fx = mutate_3mf_settings(
        &petg_3mf,
        &[("first_x_layer_fan_speed", json!(["40"]))],
        true,
    );
    let r4 = audit_bambu_3mf_static_bytes(&petg_3mf, &mut_petg_fx, &pol, None, "slide", None)
        .expect("audit petg first_x mutant");
    assert!(
        r4.failures.iter().any(|f| f.contains("AIRDUCT-03")),
        "expected AIRDUCT-03 on PETG-CF first_x=40, got {:?}",
        r4.failures
    );
}

#[test]
fn gcode_airduct_state_machine_distinguishes_right_filter_and_catches_left_aux_and_wrong_m145() {
    let mut pol = make_universal_preflight_policy(false, false, true, false);
    pol.enforce_interlayer_adhesion_window = true;
    pol.min_ila_as_printed_ratio = None;
    pol.max_gap_infill_pct = 100.0;
    pol.min_long_travel_retraction_coverage_pct = None;
    pol.min_gcode_travel_speed_p50_mm_s = None;
    pol.min_layer_time_s = None;

    let make_inp = |mat: &'static str| {
        let mut inp = AnalyzeGcodeInput::with_policy(1, &pol);
        inp.plate_material_id = Some(mat.to_string());
        inp.nozzle_temp_c = Some(255.0);
        inp.bed_temp_c = Some(70.0);
        inp
    };

    // 1. Official P2S PETG-CF: M145 P1 + M106 P2 S127 (50% right filter) + M142 P6 -> PASS (NOT ILA-02!)
    let gc_p2s_petg_ok = "\
M83
M145 P1 ; chamber retention mode
M106 P2 S127 ; 50% right internal filtration
M106 P10 S0 ; left aux off
M142 P6 R30 S40 U0.3 V0.8
; CHANGE_LAYER
; Z_HEIGHT: 0.2
; LAYER_HEIGHT: 0.2
; FEATURE: Outer wall
M106 P1 S38
G1 X10 Y10 F1800
G1 X60 Y10 E2.0 F1800
; MACHINE_END_GCODE
M106 P2 S0
";
    let rep_ok = analyze_gcode_text(gc_p2s_petg_ok, &make_inp("PETG-CF"));
    assert_eq!(
        rep_ok.airduct_mode_seen.as_deref(),
        Some("chamber_retention")
    );
    assert!(
        rep_ok.right_filter_fan_body_max_pct >= 49.0,
        "expected ~49.8% right filter telemetry, got {}",
        rep_ok.right_filter_fan_body_max_pct
    );
    assert_eq!(
        rep_ok.aux_fan_body_max_pct, 0.0,
        "M106 P2 under M145 P1 must NOT trigger side-cooling aux_fan_body_max_pct"
    );
    assert!(
        !rep_ok
            .failures
            .iter()
            .any(|f| f.contains("ILA-02") || f.contains("AIRDUCT-GC")),
        "unexpected failures on valid P2S PETG-CF G-code: {:?}",
        rep_ok.failures
    );

    // 2. P2S PETG-CF with M106 P10 S178 (70% left aux fan leak under M145 P1!) -> FAIL ILA-02
    let gc_left_aux_leak = "\
M83
M145 P1
M106 P2 S127
; CHANGE_LAYER
; Z_HEIGHT: 0.2
; LAYER_HEIGHT: 0.2
M106 P10 S178 ; leaked left aux fan
; FEATURE: Outer wall
G1 X10 Y10 F1800
G1 X60 Y10 E2.0 F1800
; MACHINE_END_GCODE
M106 P10 S0
";
    let rep_leak = analyze_gcode_text(gc_left_aux_leak, &make_inp("PETG-CF"));
    assert!(rep_leak.left_aux_fan_body_max_pct >= 69.0);
    assert!(rep_leak.aux_fan_body_max_pct >= 69.0);
    assert!(
        rep_leak
            .failures
            .iter()
            .any(|f| f.contains("ILA-02") && f.contains("P10")),
        "expected ILA-02 mentioning M106 P10, got {:?}",
        rep_leak.failures
    );

    // 3. PLA mistakenly running in M145 P1 (chamber retention) -> FAIL AIRDUCT-GC-01
    let gc_pla_wrong_mode = "\
M83
M145 P1
M106 P2 S127
; CHANGE_LAYER
; Z_HEIGHT: 0.2
; LAYER_HEIGHT: 0.2
; FEATURE: Outer wall
G1 X10 Y10 F1800
G1 X60 Y10 E2.0 F1800
; MACHINE_END_GCODE
";
    let mut pla_inp = make_inp("PLA");
    pla_inp.nozzle_temp_c = Some(210.0);
    pla_inp.bed_temp_c = Some(55.0);
    let rep_pla = analyze_gcode_text(gc_pla_wrong_mode, &pla_inp);
    assert!(
        rep_pla.failures.iter().any(|f| f.contains("AIRDUCT-GC-01")),
        "expected AIRDUCT-GC-01 on PLA with M145 P1, got {:?}",
        rep_pla.failures
    );

    // 4. ABS emitting M142 P6 low-temp exhaust cooling -> FAIL AIRDUCT-GC-02
    let gc_abs_m142 = "\
M83
M145 P1
M106 P2 S127
M142 P6 R30 S40 U0.3 V0.8
; CHANGE_LAYER
; Z_HEIGHT: 0.2
; LAYER_HEIGHT: 0.2
; FEATURE: Outer wall
G1 X10 Y10 F1800
G1 X60 Y10 E2.0 F1800
; MACHINE_END_GCODE
";
    let mut abs_inp = make_inp("ABS");
    abs_inp.nozzle_temp_c = Some(260.0);
    abs_inp.bed_temp_c = Some(95.0);
    let rep_abs = analyze_gcode_text(gc_abs_m142, &abs_inp);
    assert!(
        rep_abs.failures.iter().any(|f| f.contains("AIRDUCT-GC-02")),
        "expected AIRDUCT-GC-02 on ABS with M142 P6, got {:?}",
        rep_abs.failures
    );

    // 5. Real Bambu Studio 2.x layout: top-of-file CONFIG_BLOCK_START..END + post-print
    //    MACHINE_END_GCODE_START..END air-purification (`M145 P1`, `M106 P2 S255`, `M145 P0`, `M106 P3 S255`)
    //    must neither blind the body parser nor pollute body mode/fan telemetry.
    let gc_bambu_2x_petg = "\
; HEADER_BLOCK_START
; generated by BambuStudio 02.09.02.65
; HEADER_BLOCK_END
; CONFIG_BLOCK_START
; temperature_vitrification = 55
; additional_cooling_fan_speed = 0
; CONFIG_BLOCK_END
M83
M145 P1 ; chamber retention
M106 P2 S127 ; 50% right internal filtration
M106 P10 S0 ; left aux off
M142 P6 R30 S40 U0.3 V0.8
; CHANGE_LAYER
; Z_HEIGHT: 0.2
; LAYER_HEIGHT: 0.2
; FEATURE: Outer wall
M106 P1 S38
G1 X10 Y10 F1800
G1 X60 Y10 E2.0 F1800
; MACHINE_END_GCODE_START
M106 P2 S0
M106 P3 S0
M106 P10 S0
M145 P1
M106 P2 S255
M106 P2 S0
M145 P0
M106 P3 S255
M106 P3 S0
; MACHINE_END_GCODE_END
; EXECUTABLE_BLOCK_END
";
    let rep_2x = analyze_gcode_text(gc_bambu_2x_petg, &make_inp("PETG-CF"));
    assert_eq!(
        rep_2x.airduct_mode_seen.as_deref(),
        Some("chamber_retention")
    );
    assert!(
        rep_2x.right_filter_fan_body_max_pct >= 49.0
            && rep_2x.right_filter_fan_body_max_pct <= 51.0,
        "expected ~49.8% right filter telemetry (not post-print 100%), got {}",
        rep_2x.right_filter_fan_body_max_pct
    );
    assert_eq!(rep_2x.aux_fan_body_max_pct, 0.0);
    assert_eq!(rep_2x.left_aux_fan_body_max_pct, 0.0);
    assert_eq!(rep_2x.exhaust_fan_body_max_pct, 0.0);
    assert!(!rep_2x.fake_end_macro_detected);
    assert_eq!(rep_2x.m142_commands, vec!["M142 P6 R30 S40 U0.3 V0.8"]);
    assert!(
        !rep_2x
            .failures
            .iter()
            .any(|f| f.contains("ILA-02") || f.contains("AIRDUCT-GC")),
        "unexpected failures on real Bambu Studio 2.x PETG-CF layout: {:?}",
        rep_2x.failures
    );

    // 6. Top-of-file CONFIG_BLOCK_START..END MUST still catch M106 P10 leak in body!
    let gc_bambu_2x_leak =
        gc_bambu_2x_petg.replace("M106 P10 S0 ; left aux off", "M106 P10 S178 ; leak");
    let rep_2x_leak = analyze_gcode_text(&gc_bambu_2x_leak, &make_inp("PETG-CF"));
    assert!(rep_2x_leak.left_aux_fan_body_max_pct >= 69.0);
    assert!(
        rep_2x_leak
            .failures
            .iter()
            .any(|f| f.contains("ILA-02") && f.contains("P10")),
        "expected ILA-02 P10 leak detection after top-of-file CONFIG_BLOCK_END, got {:?}",
        rep_2x_leak.failures
    );
}

#[test]
fn wind_aware_layout_and_occlusion_detection_and_mqtt_airduct_telemetry() {
    // 1. Wide part shifts right when left aux cooling is active to stay >= 35 mm from left outlet
    let wide = vec![LayoutRequestItem {
        index: 0,
        name: "wide_bracket".into(),
        width_mm: 200.0,
        depth_mm: 60.0,
        brim_mm: 0.0,
    }];
    let hint = AirflowLayoutHint {
        aux_fan_side: "right".into(),
        left_aux_active: true,
        left_outlet_safe_clearance_mm: 35.0,
        part_metrics: BTreeMap::new(),
    };
    let placed = pack_items_with_airflow_awareness(&wide, 256.0, 256.0, 10.0, &hint).unwrap();
    let final_x0 = 128.0 + placed[0].dx_mm - 100.0;
    assert!(
        final_x0 >= 34.9,
        "expected rightward shift away from left aux outlet (>= 35 mm), got X0={final_x0}"
    );

    // 2. Occlusion detection catches tall right-hand blocker shielding left part from right fan
    let occluded = detect_right_airflow_occlusion(&[
        (1, 80.0, 128.0, 40.0, 40.0, 30.0),
        (1, 160.0, 128.0, 40.0, 50.0, 45.0),
    ]);
    assert!(occluded, "tall part to the right must trigger occlusion");
    let clear = detect_right_airflow_occlusion(&[
        (1, 128.0, 60.0, 40.0, 40.0, 30.0),
        (1, 128.0, 180.0, 40.0, 40.0, 45.0),
    ]);
    assert!(!clear, "parts separated in Y must not occlude X airflow");

    // 3. MQTTS P2S telemetry parser extracts device.airduct modeCur & left aux part id=10
    let p2s_report = json!({
        "gcode_state": "RUNNING",
        "chamber_temper": 36.5,
        "cooling_fan_speed": "0",
        "big_fan1_speed": "8",
        "big_fan2_speed": "15",
        "device": {
            "airduct": {
                "modeCur": 1,
                "parts": [
                    { "id": 10, "state": 0 }
                ]
            }
        }
    });
    let tel = parse_bambu_telemetry("01P00TEST", &p2s_report, None);
    assert_eq!(tel.airduct_mode.as_deref(), Some("chamber_retention"));
    assert_eq!(tel.cooling_fan_pct, Some(0));
    assert_eq!(tel.aux_fan_pct, Some(53));
    assert_eq!(tel.chamber_fan_pct, Some(100));
    assert_eq!(tel.left_aux_fan_pct, Some(0));
}

#[test]
fn solve_airflow_cli_bilingual_and_zero_cjk_in_en() {
    let td = tempfile::tempdir().expect("tempdir");
    let home = td.path();

    for mat in ["PLA", "PLA-CF", "PETG-CF", "ABS"] {
        let (rc_en, out_en, err_en) = run_m3f_isolated(
            &[
                "solve",
                "airflow",
                "--material",
                mat,
                "--left-aux-fan",
                "on",
                "--min-layer-time",
                "6",
                "--right-occluded",
                "--part-min-x",
                "20",
                "--lang",
                "en",
            ],
            home,
        );
        assert_eq!(rc_en, 0, "solve airflow en failed for {mat}: {err_en}");
        assert!(
            !has_cjk(&out_en),
            "CJK leak in `m3f solve airflow --material {mat} --lang en`:\n{out_en}"
        );

        let (rc_json_en, out_json_en, err_json_en) = run_m3f_isolated(
            &[
                "solve",
                "airflow",
                "--material",
                mat,
                "--left-aux-fan",
                "on",
                "--min-layer-time",
                "6",
                "--right-occluded",
                "--part-min-x",
                "20",
                "--lang",
                "en",
                "--json",
            ],
            home,
        );
        assert_eq!(
            rc_json_en, 0,
            "solve airflow en json failed for {mat}: {err_json_en}"
        );
        assert!(
            !has_cjk(&out_json_en),
            "CJK leak in `m3f solve airflow --material {mat} --lang en --json`:\n{out_json_en}"
        );
        let parsed: Value = serde_json::from_str(&out_json_en).expect("valid airflow json");
        let reasons = parsed["result"]["left_aux_trigger_reasons"]
            .as_array()
            .or_else(|| parsed["left_aux_trigger_reasons"].as_array())
            .expect("left_aux_trigger_reasons array");
        assert!(!reasons.is_empty());
        for r in reasons {
            let rs = r.as_str().unwrap_or("");
            assert!(
                rs.len() >= 25 && !rs.contains("): Z "),
                "expected crisp English prose (not stripped fragment) for {mat}, got: {rs}"
            );
        }

        let (rc_zh, out_zh, err_zh) = run_m3f_isolated(
            &[
                "solve",
                "airflow",
                "--material",
                mat,
                "--left-aux-fan",
                "on",
                "--lang",
                "zh",
            ],
            home,
        );
        assert_eq!(rc_zh, 0, "solve airflow zh failed for {mat}: {err_zh}");
        assert!(!out_zh.trim().is_empty());
    }

    // Hardware summary + help pages must remain zero-CJK in --lang en
    let (rc_hw_set, out_hw_set, err_hw_set) = run_m3f_isolated(
        &[
            "hardware",
            "set",
            "--printer",
            "bambu_p2s",
            "--hotend",
            "bambu_hardened_steel_04",
            "--plate",
            "textured_pei",
            "--left-aux-fan",
            "on",
            "--lang",
            "en",
        ],
        home,
    );
    assert_eq!(rc_hw_set, 0, "hardware set en failed: {err_hw_set}");
    assert!(
        !has_cjk(&out_hw_set),
        "CJK leak in hardware set en:\n{out_hw_set}"
    );
    let (rc_hw_show, out_hw_show, _) =
        run_m3f_isolated(&["hardware", "show", "--lang", "en"], home);
    assert_eq!(rc_hw_show, 0);
    assert!(
        !has_cjk(&out_hw_show),
        "CJK leak in hardware show en:\n{out_hw_show}"
    );

    for sub in ["solve", "hardware"] {
        let (rc, out, _) = run_m3f_isolated(&[sub, "--help", "--lang", "en"], home);
        assert_eq!(rc, 0);
        assert!(
            !has_cjk(&out),
            "CJK leak in `m3f {sub} --help --lang en`:\n{out}"
        );
    }
}
