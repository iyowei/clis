//! Regression guards for OHC-GC-01 motion-flushed fan counting.

use m3f::gcode::analyze::{AnalyzeGcodeInput, analyze_gcode_text};
use m3f::rules::profiles::BambuAuditPolicy;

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
