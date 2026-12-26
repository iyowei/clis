//! Verified 3D printer, hotend/nozzle, and build plate hardware catalog, persistent
//! user profile store, interactive setup wizard, and fail-closed physical compatibility gates.

pub mod catalog;
pub mod gui_form;
pub mod store;

pub use catalog::{
    AirductArchitecture, BuildPlateSpec, ChamberType, GluePolicy, HotendFlowClass, HotendSpec,
    KinematicsType, NozzleMaterial, PrinterSpec, builtin_hotends, builtin_plates, builtin_printers,
    find_hotend, find_plate, find_printer, infer_hotend_from_baseline,
};
pub use gui_form::{
    FormMode, FormOutcome, FormRequest, FormSubmission, RunningFormServer, can_launch_gui_window,
    run_gui_form,
};
pub use store::{
    HARDWARE_STORE_SCHEMA_VERSION, HardwareResolution, HardwareResolveRequest, HardwareStore,
    MissingHardwareReport, ProjectHardwareFile, ResolvedHardware, SavedHardwareProfile,
    format_hardware_summary, format_missing_hardware_text, hardware_config_path,
    load_hardware_store, missing_hardware_to_json, resolve_hardware_profile,
    run_interactive_hardware_wizard, save_hardware_store,
};

/// Physical compatibility check between a resolved machine hardware stack and a target material.
#[derive(Debug, Clone, Default)]
pub struct HardwareCompatibilityReport {
    pub failures: Vec<String>,
    pub warnings: Vec<String>,
    pub effective_max_nozzle_temp_c: f64,
    pub effective_max_bed_temp_c: f64,
    pub effective_max_flow_mm3s: f64,
}

/// Evaluate fail-closed physical compatibility between machine hardware and target material/process.
#[must_use]
pub fn evaluate_hardware_material_compatibility(
    hw: &ResolvedHardware,
    material_type: &str,
    target_nozzle_temp_c: f64,
    target_bed_temp_c: f64,
    is_fiber_filled: bool,
    base_material_mvs_04: f64,
) -> HardwareCompatibilityReport {
    let mut failures = Vec::new();
    let mut warnings = Vec::new();

    let max_noz_t = hw.printer.max_nozzle_temp_c.min(hw.hotend.max_temp_c);
    let max_bed_t = hw.printer.max_bed_temp_c.min(hw.plate.max_bed_temp_c);

    // 1. Nozzle temperature envelope
    if target_nozzle_temp_c > max_noz_t + 0.5 {
        failures.push(format!(
            "NOZZLE_TEMP_EXCEEDS_HARDWARE: material {material_type} requires {target_nozzle_temp_c:.0}°C > hardware limit {max_noz_t:.0}°C (printer={} {:.0}°C, hotend={} {:.0}°C)",
            hw.printer.id, hw.printer.max_nozzle_temp_c, hw.hotend.id, hw.hotend.max_temp_c
        ));
    }

    // 2. Bed / plate temperature envelope
    if target_bed_temp_c > max_bed_t + 0.5 {
        failures.push(format!(
            "BED_TEMP_EXCEEDS_HARDWARE: material {material_type} requires {target_bed_temp_c:.0}°C > hardware limit {max_bed_t:.0}°C (printer={} {:.0}°C, plate={} {:.0}°C)",
            hw.printer.id, hw.printer.max_bed_temp_c, hw.plate.id, hw.plate.max_bed_temp_c
        ));
    }

    // 3. Abrasive fiber-filled material vs nozzle metallurgy & bore diameter
    if is_fiber_filled && !hw.hotend.abrasive_safe {
        let reason = if hw.hotend.diameter_mm < 0.4 {
            format!(
                "nozzle bore {:.2} mm < 0.40 mm clogs with chopped fiber",
                hw.hotend.diameter_mm
            )
        } else {
            format!(
                "nozzle {} ({}) wears rapidly with abrasive fiber filaments; hardened steel / tungsten carbide (HRC >= 50) required",
                hw.hotend.material.as_str(),
                hw.hotend.hardness_label
            )
        };
        failures.push(format!(
            "NOZZLE_ABRASIVE_INCOMPATIBLE: material {material_type} cannot run on hotend '{}': {reason}",
            hw.hotend.id
        ));
    }

    // 4. Build plate material compatibility
    let up = material_type.trim().to_ascii_uppercase();
    let plate_forbids = hw.plate.forbidden_materials.iter().any(|f| {
        up == f.to_ascii_uppercase() || up.starts_with(&format!("{}-", f.to_ascii_uppercase()))
    });
    if plate_forbids {
        failures.push(format!(
            "BUILD_PLATE_INCOMPATIBLE: material {material_type} is forbidden on build plate '{}' ({}) — risks coating damage or severe detachment",
            hw.plate.id, hw.plate.bambu_bed_type
        ));
    }

    // 5. Chamber suitability warning for high-shrinkage engineering polymers on open-frame machines
    if (up.starts_with("ABS") || up.starts_with("ASA") || up.starts_with("PA") || up == "PC")
        && hw.printer.chamber_type == ChamberType::OpenFrame
    {
        warnings.push(format!(
            "OPEN_FRAME_WARP_RISK: {material_type} printed on open-frame printer '{}' (max chamber {:.0}°C) faces high warping & delamination risk",
            hw.printer.model, hw.printer.max_chamber_temp_c
        ));
    }

    // 6. Glue policy advisory
    match hw.plate.glue_policy {
        GluePolicy::Mandatory => {
            warnings.push(format!(
                "PLATE_GLUE_MANDATORY: {} requires glue stick before printing",
                hw.plate.bambu_bed_type
            ));
        }
        GluePolicy::ReleaseForPetgAbsPa
            if up.contains("PETG")
                || up.contains("TPU")
                || up.contains("ABS")
                || up.contains("ASA")
                || up.contains("PA") =>
        {
            warnings.push(format!(
                "PLATE_RELEASE_GLUE_RECOMMENDED: apply release glue on {} before printing {material_type} to avoid coating tear",
                hw.plate.bambu_bed_type
            ));
        }
        _ => {}
    }

    // 7. Effective volumetric flow cap: scaled material MVS * nozzle thermal transfer, capped by hotend flow ceiling
    let bore_scale = (hw.hotend.diameter_mm / 0.40).powi(2);
    let thermal_scaled_mat_mvs =
        base_material_mvs_04 * bore_scale * hw.hotend.thermal_flow_factor.min(1.25);
    let effective_max_flow_mm3s = thermal_scaled_mat_mvs.min(hw.hotend.max_volumetric_flow_mm3s);

    HardwareCompatibilityReport {
        failures,
        warnings,
        effective_max_nozzle_temp_c: max_noz_t,
        effective_max_bed_temp_c: max_bed_t,
        effective_max_flow_mm3s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_hw(printer: &str, hotend: &str, plate: &str) -> ResolvedHardware {
        let p = find_printer(printer, &[]).unwrap();
        let h = find_hotend(hotend, &[]).unwrap();
        let pl = find_plate(plate, &[]).unwrap();
        ResolvedHardware {
            enclosure_state: p.default_enclosure_state.clone(),
            left_aux_fan_installed: p.default_left_aux_fan_installed,
            external_exhaust_kit: p.default_external_exhaust_kit,
            ventobox_replaces_left_aux: false,
            printer: p,
            hotend: h,
            plate: pl,
            source: "test".into(),
        }
    }

    #[test]
    fn blocks_cf_on_stainless_and_02_nozzle() {
        let hw_ss = mk_hw("bambu_p1s", "bambu_stainless_steel_04", "textured_pei");
        let rep =
            evaluate_hardware_material_compatibility(&hw_ss, "PETG-CF", 255.0, 70.0, true, 11.5);
        assert!(
            rep.failures
                .iter()
                .any(|f| f.contains("NOZZLE_ABRASIVE_INCOMPATIBLE"))
        );

        let hw_02 = mk_hw("bambu_p2s", "bambu_hardened_steel_02", "engineering_plate");
        let rep2 =
            evaluate_hardware_material_compatibility(&hw_02, "PETG-CF", 255.0, 70.0, true, 11.5);
        assert!(
            rep2.failures
                .iter()
                .any(|f| f.contains("NOZZLE_ABRASIVE_INCOMPATIBLE"))
        );
    }

    #[test]
    fn blocks_abs_on_supertack_and_high_bed_temp_on_a1_mini() {
        let hw = mk_hw(
            "bambu_a1_mini",
            "bambu_hardened_steel_04",
            "cool_plate_supertack",
        );
        let rep = evaluate_hardware_material_compatibility(&hw, "ABS", 260.0, 95.0, false, 20.0);
        assert!(
            rep.failures
                .iter()
                .any(|f| f.contains("BED_TEMP_EXCEEDS_HARDWARE"))
        );
        assert!(
            rep.failures
                .iter()
                .any(|f| f.contains("BUILD_PLATE_INCOMPATIBLE"))
        );
        assert!(
            rep.warnings
                .iter()
                .any(|w| w.contains("OPEN_FRAME_WARP_RISK"))
        );
    }

    #[test]
    fn p2s_carbide_engineering_passes_petg_cf() {
        let hw = mk_hw(
            "bambu_p2s",
            "bambu_tungsten_carbide_04",
            "engineering_plate",
        );
        let rep = evaluate_hardware_material_compatibility(&hw, "PETG-CF", 255.0, 70.0, true, 11.5);
        assert!(
            rep.failures.is_empty(),
            "unexpected failures: {:?}",
            rep.failures
        );
        assert!(rep.effective_max_flow_mm3s > 11.5);
    }
}
