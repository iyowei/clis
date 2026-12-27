//! Regression guards for SRF-01 circular-rim gating, OHC-GC-01 motion-flushed
//! fan counting, VLH-SMOOTH-01/03 diagnostic messages, and mbp16-proled-case registry.

use std::io::Write;
use std::path::{Path, PathBuf};

use flate2::Compression;
use flate2::write::DeflateEncoder;
use m3f::archive::zip::{ZipArchive, ZipReadLimits};
use m3f::gcode::analyze::{AnalyzeGcodeInput, analyze_gcode_text};
use m3f::rules::bambu_audit::audit_bambu_3mf_static_bytes;
use m3f::rules::profiles::{
    AuditProfile, BambuAuditPolicy, make_package_audit_policy, package_audit_policy_names,
    package_audit_profile,
};

fn solidware_root() -> PathBuf {
    if let Ok(env_p) = std::env::var("M3F_SOLIDWARE_ROOT") {
        let pb = PathBuf::from(env_p);
        if pb.is_dir() {
            return pb;
        }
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

    // 1. Clean cr2032-battery-case.bambu.3mf (capsule_cap/capsule_cap_p1 are true circular annular rims) passes.
    let cr_path = sw.join("packages/cr2032-battery-case/models/cr2032-battery-case.bambu.3mf");
    let cr_raw = std::fs::read(&cr_path).expect("read cr2032 3mf");
    let cr_pol = make_package_audit_policy("cr2032-battery-case", Some(false)).unwrap();
    let cr_clean =
        audit_bambu_3mf_static_bytes(&cr_path, &cr_raw, &cr_pol, None, "slide", None).unwrap();
    assert!(
        cr_clean.passed,
        "cr2032 clean should pass, got {:?}",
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
