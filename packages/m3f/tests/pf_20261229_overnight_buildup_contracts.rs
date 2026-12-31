//! Red-to-green regression contracts for PF-20261229-A04B4ED7 (overnight malachite-green PETG-CF buildup on plate 2).
//!
//! Covers all 13 m3f linter blindspots & continuous VLH contracts:
//! - `VLH-SQZ-01` + `VLH-SMOOTH-02`: 0.16 mm speed inversion (iw=136 mm/s) rejected
//! - `SCARF-STICKY-IW-01` vs `SC-05`: High-stickiness (PETG-CF) inner scarf forbidden at 0.20 mm; PLA allowed
//! - `SC-11` / `SC-12`: object-level `seam_slope_gap=15%` and `seam_slope_steps=20` rejected
//! - Spare Slot 5 + High Flow `"nil"` resolution & `SC-08` stride-3 indexing
//! - `VLH-ZMAX-01`: LCR `max_z=165.33 > 164.65` and sub-layer sliver `0.13 mm` rejected
//! - `VLH-LHP-01`: uncoupled `Metadata/layer_heights_profile.txt` rejected
//! - Stage-2 `VLH-W-GC-01` / `SC-13` / `NOZ-05` on synthetic Arachne/inner-scarf/overnight G-code
//! - `NOZ-03`: 3° Slope Lift low-altitude prefix (`< 2.86 mm`) and `N-1` cross-layer scrape caught

use std::io::Write;
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::DeflateEncoder;
use m3f::archive::zip::{ZipArchive, ZipReadLimits};
use m3f::builder::stl::load_meshes_from_file;
use m3f::gcode::analyze::{AnalyzeGcodeInput, analyze_gcode_text};
use m3f::physics::vlh_adaptive::{VlhAdaptiveParams, VlhEmitMode, solve_vlh_adaptive_for_mesh};
use m3f::rules::bambu_audit::audit_bambu_3mf_static_bytes;
use m3f::rules::profiles::{AuditProfile, make_bambu_audit_policy, make_package_audit_policy};
use serde_json::{Value, json};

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

fn load_bcm_3mf() -> Option<Vec<u8>> {
    let p = solidware_root()
        .join("packages/butane-canister-mods/models/butane-canister-mods.bambu.3mf");
    std::fs::read(p).ok()
}

fn mutate_zip_bytes(
    raw: &[u8],
    add_entries: &[(&str, Vec<u8>)],
    mut mutate: impl FnMut(&str, Vec<u8>) -> Option<Vec<u8>>,
) -> Vec<u8> {
    let limits = ZipReadLimits::default();
    let zin = ZipArchive::from_bytes(raw.to_vec(), &limits).expect("open zip");
    let names: Vec<String> = zin.entry_names().into_iter().map(str::to_string).collect();
    let mut entries = Vec::with_capacity(names.len() + add_entries.len());
    for name in names {
        let data = zin
            .read_entry(&name, limits.max_uncompressed_bytes)
            .expect("read entry");
        if let Some(new_data) = mutate(&name, data) {
            entries.push((name, new_data));
        }
    }
    for (k, v) in add_entries {
        entries.push(((*k).to_string(), v.clone()));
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
fn mutant_vlh_016_speed_inversion_rejected() {
    let Some(base) = load_bcm_3mf() else {
        return;
    };
    let mut_bytes = mutate_zip_bytes(&base, &[], |name, data| {
        if name == "Metadata/layer_config_ranges.xml" {
            let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<objects>
 <object id="5">
  <range min_z="117.50" max_z="123.33">
   <option opt_key="extruder">0</option>
   <option opt_key="layer_height">0.16</option>
   <option opt_key="outer_wall_line_width">0.450</option>
   <option opt_key="inner_wall_line_width">0.450</option>
   <option opt_key="internal_solid_infill_line_width">0.450</option>
   <option opt_key="sparse_infill_line_width">0.450</option>
   <option opt_key="outer_wall_speed">40,40,40</option>
   <option opt_key="inner_wall_speed">136,136,136</option>
   <option opt_key="internal_solid_infill_speed">133,133,133</option>
   <option opt_key="sparse_infill_speed">145,145,145</option>
   <option opt_key="gap_infill_speed">121,121,121</option>
  </range>
 </object>
</objects>"#;
            Some(xml.as_bytes().to_vec())
        } else {
            Some(data)
        }
    });
    let pol = make_package_audit_policy("butane-canister-mods", Some(false)).unwrap();
    let rep = audit_bambu_3mf_static_bytes(
        Path::new("mutant_016.3mf"),
        &mut_bytes,
        &pol,
        None,
        "auto",
        None,
    )
    .unwrap();
    assert!(
        rep.failures.iter().any(|f| f.contains("VLH-SQZ-01"))
            && rep.failures.iter().any(|f| f.contains("VLH-SMOOTH-02")),
        "H=0.16 iw=136 must trigger VLH-SQZ-01 + VLH-SMOOTH-02, got: {:?}",
        rep.failures
    );
}

#[test]
fn mutant_high_stickiness_inner_scarf_at_020_rejected() {
    let Some(base) = load_bcm_3mf() else {
        return;
    };
    let mut_bytes = mutate_zip_bytes(&base, &[], |name, data| {
        if name == "Metadata/project_settings.config"
            || name == "Metadata/process_settings_1.config"
        {
            let mut ps: Value = serde_json::from_slice(&data).unwrap();
            ps["seam_slope_inner_walls"] = json!("1");
            Some(serde_json::to_vec(&ps).unwrap())
        } else {
            Some(data)
        }
    });
    let pol = make_bambu_audit_policy(AuditProfile::PrecisionCf);
    let rep = audit_bambu_3mf_static_bytes(
        Path::new("mutant_sc_iw.3mf"),
        &mut_bytes,
        &pol,
        None,
        "auto",
        None,
    )
    .unwrap();
    assert!(
        rep.failures
            .iter()
            .any(|f| f.contains("SCARF-STICKY-IW-01")),
        "PETG-CF seam_slope_inner_walls=1 at 0.20mm must trigger SCARF-STICKY-IW-01, got: {:?}",
        rep.failures
    );

    // Low-stickiness PLA across BOTH project_settings & filament_settings_*.config carriers
    let pla_bytes = mutate_zip_bytes(&base, &[], |name, data| {
        if name == "Metadata/project_settings.config" {
            let mut ps: Value = serde_json::from_slice(&data).unwrap();
            ps["filament_type"] = json!(["PLA", "PLA", "PLA", "PLA", "PLA"]);
            ps["filament_settings_id"] = json!(["PLA-1", "PLA-2", "PLA-3", "PLA-4", "PLA-5"]);
            ps["seam_slope_inner_walls"] = json!("1");
            ps["wall_loops"] = json!("4");
            Some(serde_json::to_vec(&ps).unwrap())
        } else if name == "Metadata/process_settings_1.config" {
            let mut ps: Value = serde_json::from_slice(&data).unwrap();
            ps["seam_slope_inner_walls"] = json!("1");
            ps["wall_loops"] = json!("4");
            Some(serde_json::to_vec(&ps).unwrap())
        } else if name.starts_with("Metadata/filament_settings_") && name.ends_with(".config") {
            let mut fs: Value = serde_json::from_slice(&data).unwrap();
            fs["filament_type"] = json!(["PLA"]);
            fs["filament_settings_id"] = json!(["PLA"]);
            fs["name"] = json!("PLA");
            Some(serde_json::to_vec(&fs).unwrap())
        } else {
            Some(data)
        }
    });
    let rep_pla = audit_bambu_3mf_static_bytes(
        Path::new("mutant_pla_iw.3mf"),
        &pla_bytes,
        &pol,
        None,
        "auto",
        None,
    )
    .unwrap();
    assert!(
        !rep_pla
            .failures
            .iter()
            .any(|f| f.contains("SCARF-STICKY-IW-01")),
        "PLA seam_slope_inner_walls=1 must be allowed, got: {:?}",
        rep_pla.failures
    );
}

#[test]
fn mutant_object_level_scarf_gap_15_and_steps_20_rejected() {
    let Some(base) = load_bcm_3mf() else {
        return;
    };
    let mut_bytes = mutate_zip_bytes(&base, &[], |name, data| {
        if name == "Metadata/model_settings.config" {
            let s = String::from_utf8(data).unwrap();
            let injected = s
                .replace(
                    "<metadata key=\"seam_slope_gap\" value=\"10%\" />",
                    "<metadata key=\"seam_slope_gap\" value=\"15%\" />",
                )
                .replace(
                    "<metadata key=\"seam_slope_gap\" value=\"10%\"/>",
                    "<metadata key=\"seam_slope_gap\" value=\"15%\"/>",
                )
                .replace(
                    "<metadata key=\"seam_slope_steps\" value=\"15\" />",
                    "<metadata key=\"seam_slope_steps\" value=\"20\" />",
                )
                .replace(
                    "<metadata key=\"seam_slope_steps\" value=\"15\"/>",
                    "<metadata key=\"seam_slope_steps\" value=\"20\"/>",
                );
            assert_ne!(
                injected, s,
                "mutant injection must modify model_settings.config"
            );
            Some(injected.into_bytes())
        } else {
            Some(data)
        }
    });
    let pol = make_bambu_audit_policy(AuditProfile::PrecisionCf);
    let rep = audit_bambu_3mf_static_bytes(
        Path::new("mutant_obj_gap15.3mf"),
        &mut_bytes,
        &pol,
        None,
        "auto",
        None,
    )
    .unwrap();
    assert!(
        rep.failures.iter().any(|f| f.contains("SC-11"))
            && rep.failures.iter().any(|f| f.contains("SC-12")),
        "Object-level gap=15% & steps=20 must trigger SC-11 and SC-12, got: {:?}",
        rep.failures
    );
}

#[test]
fn mutant_spare_slot5_high_flow_nil_audited() {
    let Some(base) = load_bcm_3mf() else {
        return;
    };
    // Corrupt Slot 5 (unused AMS spare) High Flow variant (index 13 = 4*3+1) while leaving Standard (index 12) valid
    let mut_bytes = mutate_zip_bytes(&base, &[], |name, data| {
        if name == "Metadata/project_settings.config" {
            let mut ps: Value = serde_json::from_slice(&data).unwrap();
            let mut fw = vec!["1"; 15];
            fw[13] = "0"; // Slot 5 High Flow explicitly disabled!
            ps["filament_wipe"] = json!(fw);
            let mut fzh = vec!["0.4"; 15];
            fzh[13] = "nil"; // Slot 5 High Flow nil -> falls back to machine High Flow array!
            ps["filament_z_hop"] = json!(fzh);
            ps["z_hop"] = json!(["0.4", "2.0", "0.4"]); // High Flow index 1 = 2.0 mm BAD!
            ps["retract_lift_above"] = json!(["0", "1.2", "0"]); // NOZ-02e BAD on High Flow!
            ps["retraction_minimum_travel"] = json!(["0.8", "1.5", "0.8"]); // NOZ-02e BAD on High Flow!
            Some(serde_json::to_vec(&ps).unwrap())
        } else {
            Some(data)
        }
    });
    let pol = make_bambu_audit_policy(AuditProfile::PrecisionCf);
    let rep = audit_bambu_3mf_static_bytes(
        Path::new("mutant_slot5.3mf"),
        &mut_bytes,
        &pol,
        None,
        "auto",
        None,
    )
    .unwrap();
    assert!(
        rep.failures
            .iter()
            .any(|f| f.contains("槽5") || f.contains("槽 5") || f.contains("spare_slot"))
            && rep.failures.iter().any(|f| f.contains("NOZ-02e"))
            && rep.failures.iter().any(|f| f.contains("SC-08")),
        "Spare Slot 5 High Flow nil/disabled/NOZ-02e must be caught, got: {:?}",
        rep.failures
    );
}

#[test]
fn mutant_lcr_zmax_overshoot_and_sublayer_sliver_rejected() {
    let Some(base) = load_bcm_3mf() else {
        return;
    };
    let mut_bytes = mutate_zip_bytes(&base, &[], |name, data| {
        if name == "Metadata/layer_config_ranges.xml" {
            let xml = r#"<?xml version="1.0" encoding="utf-8"?>
<objects>
 <object id="5">
  <range min_z="100.00" max_z="100.13">
   <option opt_key="extruder">0</option>
   <option opt_key="layer_height">0.16</option>
  </range>
  <range min_z="164.00" max_z="165.33">
   <option opt_key="extruder">0</option>
   <option opt_key="layer_height">0.14</option>
  </range>
 </object>
</objects>"#;
            Some(xml.as_bytes().to_vec())
        } else {
            Some(data)
        }
    });
    let pol = make_bambu_audit_policy(AuditProfile::PrecisionCf);
    let rep = audit_bambu_3mf_static_bytes(
        Path::new("mutant_zmax.3mf"),
        &mut_bytes,
        &pol,
        None,
        "auto",
        None,
    )
    .unwrap();
    assert!(
        rep.failures
            .iter()
            .filter(|f| f.contains("VLH-ZMAX-01"))
            .count()
            >= 2,
        "Both 165.33>164.65 overshoot and 0.13mm sublayer sliver must trigger VLH-ZMAX-01, got: {:?}",
        rep.failures
    );
}

#[test]
fn mutant_uncoupled_lhp_txt_rejected() {
    let Some(base) = load_bcm_3mf() else {
        return;
    };
    let lhp = b"object_id=5|0.00;0.20;10.00;0.20;12.00;0.10;20.00;0.10;22.00;0.20\n".to_vec();
    let mut_bytes = mutate_zip_bytes(
        &base,
        &[("Metadata/layer_heights_profile.txt", lhp)],
        |name, d| {
            if name == "Metadata/layer_config_ranges.xml" {
                Some(
                    b"<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<objects>\n</objects>\n".to_vec(),
                )
            } else {
                Some(d)
            }
        },
    );
    let pol = make_bambu_audit_policy(AuditProfile::PrecisionCf);
    let rep = audit_bambu_3mf_static_bytes(
        Path::new("mutant_lhp.3mf"),
        &mut_bytes,
        &pol,
        None,
        "auto",
        None,
    )
    .unwrap();
    assert!(
        rep.failures.iter().any(|f| f.contains("VLH-LHP-01")),
        "Uncoupled layer_heights_profile.txt must trigger VLH-LHP-01, got: {:?}",
        rep.failures
    );
}

#[test]
fn mutant_gcode_arachne_wh_gt40_and_sc13_and_noz05_rejected() {
    let mut pol = make_bambu_audit_policy(AuditProfile::PrecisionCf);
    pol.max_unhopped_outer_wall_crossings = Some(0);
    // Synthetic overnight high-stickiness PETG-CF G-code:
    // - H=0.12, LW=0.58 -> W/H=4.83 (>4.0) for > 0.05 m (VLH-W-GC-01)
    // - Inner wall scarf ramp > 0.50 m (SC-13)
    // - 520 layers + > 0.80*MVS inner wall flow + > 20 wipes/layer (NOZ-05)
    let mut g = String::from("; filament_diameter: 1.75\n; filament_type = PETG-CF\nM83\n");
    for layer in 1..=510usize {
        let z = layer as f64 * 0.12;
        g.push_str(&format!(
            "; CHANGE_LAYER\n; Z_HEIGHT: {z:.2}\n; LAYER_HEIGHT: 0.12\n; OBJECT_ID: 1\n"
        ));
        if layer == 2 {
            g.push_str(
                "; FEATURE: Outer wall\n; LINE_WIDTH: 0.58\nG1 X0 Y0 F2400\nG1 X80 Y0 E2.5 F2400\n",
            );
        } else {
            g.push_str(
                "; FEATURE: Outer wall\n; LINE_WIDTH: 0.38\nG1 X0 Y0 F2400\nG1 X20 Y0 E0.4 F2400\n",
            );
        }
        g.push_str("; FEATURE: Inner wall\n; LINE_WIDTH: 0.50\n");
        // High flow E/ds => Q > 10.5 mm^3/s (for 0.12*0.50*200 = 12 mm^3/s)
        g.push_str(&format!(
            "G1 X0 Y2 Z{z:.2} F6000\nG1 X20 Y2 Z{:.2} E1.6 F10500\n",
            z + 0.03
        ));
        g.push_str(&format!("G1 X20 Y12 Z{:.2} E0.8 F10500\n", z + 0.06));
        if layer == 2 {
            for w in 0..25 {
                let wx = w as f64;
                g.push_str(&format!(
                    "; WIPE_START\nG1 X{wx:.1} Y5 E-0.1 F3000\n; WIPE_END\n"
                ));
            }
        }
    }
    let mut inp = AnalyzeGcodeInput::with_policy(2, &pol);
    inp.plate_material_id = Some("PETG-CF".into());
    inp.declared_volumetric_limit_mm3s = Some(11.5);
    let rep = analyze_gcode_text(&g, &inp);
    assert!(
        rep.failures.iter().any(|f| f.contains("VLH-W-GC-01")),
        "W/H=4.83 over 0.08m must trigger VLH-W-GC-01, got: {:?}",
        rep.failures
    );
    assert!(
        rep.failures.iter().any(|f| f.contains("SC-13")),
        "Inner-wall scarf ramp > 0.50m must trigger SC-13, got: {:?}",
        rep.failures
    );
    assert!(
        rep.failures.iter().any(|f| f.contains("NOZ-05")),
        "Overnight 510-layer high IW flow must trigger NOZ-05, got: {:?}",
        rep.failures
    );
}

#[test]
fn mutant_noz03_slope_lift_prefix_and_prev_layer_scrape_caught() {
    let mut pol = make_bambu_audit_policy(AuditProfile::PrecisionCf);
    pol.max_unhopped_outer_wall_crossings = Some(0);
    // 3° Slope Lift: tan(3°)=0.0524 -> low-altitude prefix (< d_safe) crossing prev-layer (N-1, Z=0.20)
    // sparse infill lines at X=0.8 and X=1.6 mm across 3 separate ascending Slope Lift travels!
    let g = "\
M83\n\
; CHANGE_LAYER\n; Z_HEIGHT: 0.20\n; LAYER_HEIGHT: 0.20\n; OBJECT_ID: 1\n\
; FEATURE: Sparse infill\n\
G1 X0.8 Y0 Z0.20 F3000\nG1 X0.8 Y10 Z0.20 E0.5 F3000\n\
G1 X1.6 Y10 Z0.20 F3000\nG1 X1.6 Y0 Z0.20 E0.5 F3000\n\
; CHANGE_LAYER\n; Z_HEIGHT: 0.40\n; LAYER_HEIGHT: 0.20\n; OBJECT_ID: 1\n\
; FEATURE: Outer wall\nG1 X0 Y2 Z0.40 F2400\nG1 X0 Y3 Z0.40 E0.05 F2400\n\
G1 X10 Y3 Z0.924 F60000\n\
; FEATURE: Outer wall\nG1 X0 Y5 Z0.40 F2400\nG1 X0 Y6 Z0.40 E0.05 F2400\n\
G1 X10 Y6 Z0.924 F60000\n\
; FEATURE: Outer wall\nG1 X0 Y8 Z0.40 F2400\nG1 X0 Y9 Z0.40 E0.05 F2400\n\
G1 X10 Y9 Z0.924 F60000\n";
    let mut inp = AnalyzeGcodeInput::with_policy(2, &pol);
    inp.plate_material_id = Some("PETG-CF".into());
    let rep = analyze_gcode_text(g, &inp);
    assert!(
        rep.slope_prefix_solid_scrapes >= 3
            && rep
                .panoramic_advisories
                .iter()
                .any(|w| w.contains("NOZ-03-SLOPE")),
        "3deg Slope Lift low-altitude prefix crossing N-1 sparse infill must be caught by NOZ-03-SLOPE, got advisories={:?} slope_scrapes={}",
        rep.panoramic_advisories,
        rep.slope_prefix_solid_scrapes
    );
    // Flat unhopped travel crossing N-1 sparse infill MUST still trigger HARD NOZ-03 failure!
    let g_flat = "\
M83\n\
; CHANGE_LAYER\n; Z_HEIGHT: 0.20\n; LAYER_HEIGHT: 0.20\n; OBJECT_ID: 1\n\
; FEATURE: Sparse infill\n\
G1 X0.8 Y0 Z0.20 F3000\nG1 X0.8 Y10 Z0.20 E0.5 F3000\n\
G1 X1.6 Y10 Z0.20 F3000\nG1 X1.6 Y0 Z0.20 E0.5 F3000\n\
; CHANGE_LAYER\n; Z_HEIGHT: 0.40\n; LAYER_HEIGHT: 0.20\n; OBJECT_ID: 1\n\
; FEATURE: Outer wall\nG1 X0 Y2 Z0.40 F2400\nG1 X0 Y3 Z0.40 E0.05 F2400\n\
G1 X10 Y3 Z0.40 F60000\n\
; FEATURE: Outer wall\nG1 X0 Y5 Z0.40 F2400\nG1 X0 Y6 Z0.40 E0.05 F2400\n\
G1 X10 Y6 Z0.40 F60000\n\
; FEATURE: Outer wall\nG1 X0 Y8 Z0.40 F2400\nG1 X0 Y9 Z0.40 E0.05 F2400\n\
G1 X10 Y9 Z0.40 F60000\n";
    let rep_flat = analyze_gcode_text(g_flat, &inp);
    assert!(
        rep_flat.failures.iter().any(|f| f.contains("NOZ-03")),
        "Flat unhopped travel crossing N-1 sparse infill must trigger HARD NOZ-03, got: {:?} (scrapes={})",
        rep_flat.failures,
        rep_flat.unhopped_solid_surface_scrapes
    );
}

#[test]
fn adaptive_vlh_tactical_shell_smooth_and_monotonic() {
    let step_path =
        solidware_root().join("packages/butane-canister-mods/models/tactical_shell.step");
    if !step_path.is_file() {
        return;
    }
    let meshes = load_meshes_from_file(&step_path).expect("load tactical_shell.step");
    assert!(
        !meshes.is_empty(),
        "tactical_shell.step must contain a mesh"
    );
    let (_, mesh) = &meshes[0];

    let mut ap = VlhAdaptiveParams::defaults_for("bambu_petg_cf", 0.40);
    ap.bed_type = "Engineering Plate";
    ap.base_layer_height_mm = 0.20;
    ap.initial_layer_height_mm = 0.20;
    ap.detail_speed_quality = 0.50;
    ap.smooth_radius_mm = 5.0;
    ap.keep_min = true;
    ap.emit_mode = VlhEmitMode::CoupledLcrOnly;
    ap.base_outer_wall_speed_mm_s = 45.0;
    ap.base_inner_wall_speed_mm_s = Some(85.0);
    ap.base_solid_infill_speed_mm_s = Some(80.0);
    ap.base_sparse_infill_speed_mm_s = Some(100.0);
    ap.base_gap_infill_speed_mm_s = Some(80.0);
    ap.max_volumetric_speed_mm3s = Some(11.5);
    ap.base_outer_wall_width_mm = 0.45;
    ap.base_inner_wall_width_mm = 0.45;
    ap.base_solid_infill_width_mm = 0.45;
    ap.base_sparse_infill_width_mm = 0.45;
    ap.base_scarf_steps = 15;
    ap.scarf_min_length_mm = 20.0;
    ap.wall_loops = Some(3);

    let rep = solve_vlh_adaptive_for_mesh(mesh, &ap).expect("solve adaptive VLH");
    assert!(
        (rep.z_max_mm - 164.65).abs() <= 0.15,
        "expected tactical_shell bed height ~164.65 mm, got {}",
        rep.z_max_mm
    );
    assert!(!rep.bands.is_empty(), "adaptive VLH must emit bands");
    for b in &rep.bands {
        assert!(
            b.max_z_mm <= rep.z_max_mm + 0.05,
            "band overshoot: {} > {}",
            b.max_z_mm,
            rep.z_max_mm
        );
        if !b.locked {
            assert!(
                b.max_z_mm - b.min_z_mm >= 1.8 * b.layer_height_mm - 1e-4,
                "sub-layer sliver in adaptive VLH: [{:.2}..{:.2}] H={:.2}",
                b.min_z_mm,
                b.max_z_mm,
                b.layer_height_mm
            );
        }
        assert!(
            b.inner_wall_speed_mm_s <= 85.0 + 1e-6,
            "iw speed exceeded base envelope: {} at H={}",
            b.inner_wall_speed_mm_s,
            b.layer_height_mm
        );
        let shear = b.inner_wall_speed_mm_s / b.layer_height_mm.max(1e-6);
        assert!(
            shear <= 560.0,
            "iw shear {} > 560 s^-1 at H={} (iw={})",
            shear,
            b.layer_height_mm,
            b.inner_wall_speed_mm_s
        );
        assert_eq!(
            b.seam_slope_inner_walls,
            Some(false),
            "PETG-CF must disable inner-wall scarf at all heights"
        );
    }
    // Check determinism across repeated invocation
    let rep2 = solve_vlh_adaptive_for_mesh(mesh, &ap).expect("solve adaptive VLH repeat");
    assert_eq!(
        serde_json::to_string(&rep).unwrap(),
        serde_json::to_string(&rep2).unwrap(),
        "adaptive VLH output must be bit-for-bit deterministic"
    );
}

#[test]
fn sc13_distinguishes_straight_wall_short_steps_from_curved_stl_chords() {
    let mut pol = make_bambu_audit_policy(AuditProfile::PrecisionCf);
    pol.max_unhopped_outer_wall_crossings = Some(0);

    // Case A: straight-wall 0.60 mm x 20 scarf steps x 7 layers (>= 100 samples, turning angle 0 deg) MUST fail SC-13
    let mut g_straight =
        String::from("; filament_diameter: 1.75\n; filament_type = PETG-CF\nM83\n");
    for layer in 1..=7usize {
        let z0 = layer as f64 * 0.20;
        g_straight.push_str(&format!(
            "; CHANGE_LAYER\n; Z_HEIGHT: {z0:.2}\n; LAYER_HEIGHT: 0.20\n; OBJECT_ID: 1\n; FEATURE: Outer wall\n; LINE_WIDTH: 0.45\n"
        ));
        g_straight.push_str(&format!("G1 X0 Y0 Z{z0:.4} F2400\n"));
        let mut x = 0.0_f64;
        let mut z = z0;
        for _ in 0..20 {
            x += 0.60;
            z += 0.008;
            g_straight.push_str(&format!("G1 X{x:.3} Y0 Z{z:.4} E0.02 F2400\n"));
        }
        g_straight.push_str(&format!("G1 X{x:.3} Y20 Z{z:.4} E0.5 F2400\nG1 X0 Y20 Z{z:.4} E0.5 F2400\nG1 X0 Y0 Z{z:.4} E0.5 F2400\n"));
    }
    let mut inp = AnalyzeGcodeInput::with_policy(1, &pol);
    inp.plate_material_id = Some("PETG-CF".into());
    let rep_straight = analyze_gcode_text(&g_straight, &inp);
    assert!(
        rep_straight.failures.iter().any(|f| f.contains("SC-13")),
        "Straight-wall 0.60mm scarf steps MUST trigger SC-13, got: {:?}",
        rep_straight.failures
    );

    // Case B: curved polyline STL chords (0.60 mm chords turning 4 deg/vertex, inner_wall_scarf=0)
    // reflects tessellation density rather than seam_slope_steps -> must NOT falsely trigger SC-13.
    let mut g_curved = String::from("; filament_diameter: 1.75\n; filament_type = PETG-CF\nM83\n");
    for layer in 1..=3usize {
        let z0 = layer as f64 * 0.20;
        g_curved.push_str(&format!(
            "; CHANGE_LAYER\n; Z_HEIGHT: {z0:.2}\n; LAYER_HEIGHT: 0.20\n; OBJECT_ID: 1\n; FEATURE: Outer wall\n; LINE_WIDTH: 0.45\n"
        ));
        let r = 8.6_f64; // chord ~= 0.60 mm at 4 deg/step
        g_curved.push_str(&format!("G1 X{r:.3} Y0 Z{z0:.4} F2400\n"));
        let mut z = z0;
        for step in 1..=90usize {
            let ang = (step as f64) * 4.0_f64.to_radians();
            let px = r * ang.cos();
            let py = r * ang.sin();
            if step <= 32 {
                z += 0.0055;
            }
            g_curved.push_str(&format!("G1 X{px:.3} Y{py:.3} Z{z:.4} E0.02 F2400\n"));
        }
    }
    let rep_curved = analyze_gcode_text(&g_curved, &inp);
    assert!(
        !rep_curved.failures.iter().any(|f| f.contains("SC-13")),
        "Curved STL chord tessellation (4 deg/vertex) must NOT falsely trigger SC-13, got: {:?}",
        rep_curved.failures
    );

    // Case C: small closed honeycomb cell loops (P=15.85 mm < 45 mm, where Bambu Studio 02.09
    // emits fixed ~0.66 mm steps regardless of seam_slope_steps=8..15) paired with a compliant
    // large contour (P>=45 mm, 1.47 mm steps) must NOT falsely trigger SC-13.
    let mut g_hex = String::from("; filament_diameter: 1.75\n; filament_type = PETG-CF\nM83\n");
    for layer in 1..=8usize {
        let z0 = layer as f64 * 0.20;
        g_hex.push_str(&format!(
            "; CHANGE_LAYER\n; Z_HEIGHT: {z0:.2}\n; LAYER_HEIGHT: 0.20\n; OBJECT_ID: 1\n; FEATURE: Outer wall\n; LINE_WIDTH: 0.45\n"
        ));
        // Small 15.85 mm closed cell loop with 0.66 mm steps
        g_hex.push_str(&format!("G1 X10 Y10 Z{z0:.4} F2400\n"));
        let mut hx = 10.0_f64;
        let mut hz = z0;
        for _ in 0..20 {
            hx += 0.66;
            hz += 0.006;
            g_hex.push_str(&format!("G1 X{hx:.3} Y10 Z{hz:.4} E0.015 F2400\n"));
        }
        g_hex.push_str(&format!("G1 X{hx:.3} Y11 Z{hz:.4} E0.02 F2400\nG1 X10 Y11 Z{hz:.4} E0.10 F2400\nG1 X10 Y10 Z{hz:.4} E0.02 F2400\n"));
        // Separate compliant large outer contour (P=140 mm, 1.47 mm steps)
        g_hex.push_str(&format!("G1 X0 Y0 Z{z0:.4} F2400\n"));
        let mut lx = 0.0_f64;
        let mut lz = z0;
        for _ in 0..15 {
            lx += 1.47;
            lz += 0.009;
            g_hex.push_str(&format!("G1 X{lx:.3} Y0 Z{lz:.4} E0.04 F2400\n"));
        }
        g_hex.push_str(&format!("G1 X40 Y0 Z{lz:.4} E0.5 F2400\nG1 X40 Y30 Z{lz:.4} E0.7 F2400\nG1 X0 Y30 Z{lz:.4} E0.9 F2400\nG1 X0 Y0 Z{lz:.4} E0.7 F2400\n"));
    }
    let rep_hex = analyze_gcode_text(&g_hex, &inp);
    assert!(
        !rep_hex.failures.iter().any(|f| f.contains("SC-13")),
        "Small closed honeycomb cells (<45mm) with compliant large contour must NOT falsely trigger SC-13, got: {:?}",
        rep_hex.failures
    );
}

#[test]
fn noz05_normalizes_multi_object_wipes_and_vlh_smooth03_exempts_bridge_seal() {
    let mut pol = make_bambu_audit_policy(AuditProfile::PrecisionCf);
    pol.max_unhopped_outer_wall_crossings = Some(0);

    // 10 objects on a 510-layer plate, 10 wipes/object/layer = 100 total wipes/layer -> PASS NOZ-05!
    // Also includes an intentional Bridge + 2 sealing layers (95 -> 15 -> 95 mm/s) -> PASS VLH-SMOOTH-03!
    let mut g = String::from("; filament_diameter: 1.75\n; filament_type = PETG-CF\nM83\n");
    for layer in 1..=510usize {
        let z = layer as f64 * 0.20;
        g.push_str(&format!(
            "; CHANGE_LAYER\n; Z_HEIGHT: {z:.2}\n; LAYER_HEIGHT: 0.20\n"
        ));
        for oid in 1..=10usize {
            g.push_str(&format!("; OBJECT_ID: {oid}\n"));
            if layer == 50 && oid == 1 {
                g.push_str(&format!("; FEATURE: Bridge\n; LINE_WIDTH: 0.42\nG1 X0 Y0 Z{z:.2} F900\nG1 X12 Y0 E0.5 F900\n"));
            }
            let iw_f = if oid == 1 && (50..=52).contains(&layer) {
                900.0
            } else {
                5100.0
            };
            g.push_str(&format!(
                "; FEATURE: Inner wall\n; LINE_WIDTH: 0.45\nG1 X0 Y2 Z{z:.2} F{iw_f:.0}\nG1 X20 Y2 E0.6 F{iw_f:.0}\n"
            ));
            if layer == 5 {
                for w in 0..8usize {
                    g.push_str(&format!(
                        "; WIPE_START\nG1 X{w}.0 Y3 E-0.1 F3000\n; WIPE_END\n"
                    ));
                }
            }
        }
    }
    let mut inp = AnalyzeGcodeInput::with_policy(1, &pol);
    inp.plate_material_id = Some("PETG-CF".into());
    inp.declared_volumetric_limit_mm3s = Some(11.5);
    inp.expected_plate_object_count = 10;
    let rep = analyze_gcode_text(&g, &inp);
    assert!(
        !rep.failures.iter().any(|f| f.contains("NOZ-05")),
        "10-object plate with 8 wipes/obj/layer must NOT falsely trigger NOZ-05, got: {:?}",
        rep.failures
    );
    assert!(
        !rep.failures.iter().any(|f| f.contains("VLH-SMOOTH-03")),
        "Intentional BRG-SEAL-01 bridge/sealing slowdown (85->15->85) must NOT falsely trigger VLH-SMOOTH-03, got: {:?}",
        rep.failures
    );

    // Non-bridge layer jump (85 -> 30 mm/s = 55 > 25 mm/s at layer 200) MUST still fail VLH-SMOOTH-03!
    let mut g_bad = String::from("; filament_diameter: 1.75\n; filament_type = PETG-CF\nM83\n");
    for layer in 1..=5usize {
        let z = layer as f64 * 0.20;
        let iw_f = if layer >= 4 { 1800.0 } else { 5100.0 };
        g_bad.push_str(&format!(
            "; CHANGE_LAYER\n; Z_HEIGHT: {z:.2}\n; LAYER_HEIGHT: 0.20\n; OBJECT_ID: 1\n; FEATURE: Inner wall\n; LINE_WIDTH: 0.45\nG1 X0 Y2 Z{z:.2} F{iw_f:.0}\nG1 X150 Y2 E4.5 F{iw_f:.0}\n"
        ));
    }
    let mut inp1 = AnalyzeGcodeInput::with_policy(1, &pol);
    inp1.plate_material_id = Some("PETG-CF".into());
    let rep_bad = analyze_gcode_text(&g_bad, &inp1);
    assert!(
        rep_bad.failures.iter().any(|f| f.contains("VLH-SMOOTH-03")),
        "Non-bridge 85->30 mm/s inner-wall jump MUST trigger VLH-SMOOTH-03, got: {:?}",
        rep_bad.failures
    );
}
