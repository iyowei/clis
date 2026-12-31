//! Geometry + closed-form FDM physics analyzer for `m3f build`.
//!
//! Analyzes every input mesh in parallel across CPU cores, then synthesizes optimal
//! material/process parameters, per-object brim/acceleration overrides, surface pattern
//! selections, support recommendations, and multi-plate layout.

use std::collections::BTreeMap;

use rayon::prelude::*;
use serde::{Deserialize, Serialize};

use crate::archive::mesh_3mf::MeshData;
use crate::builder::layout::{
    AirflowLayoutHint, LayoutRequestItem, detect_right_airflow_occlusion,
    pack_items_with_airflow_awareness,
};
use crate::builder::stl::{OverhangSummary, analyze_mesh_overhang, check_part_manifold};
use crate::geometry::mesh_integrity::analyze_indexed_mesh_integrity_core;
use crate::geometry::mesh_topology::{
    analyze_bottom_surface_regions_core, analyze_top_surface_regions_core,
};
use crate::geometry::surface_patterns::{
    solve_annulus_wall_closure_loops, solve_bottom_surface_pattern_budget,
    solve_top_surface_pattern_for_mesh,
};
use crate::hardware::{
    ResolvedHardware, evaluate_hardware_material_compatibility, find_hotend, find_plate,
    find_printer,
};
use crate::physics::airflow::{
    AirflowControlPlan, AirflowSolveParams, LEFT_AUX_OUTLET_SAFE_CLEARANCE_MM,
    solve_airflow_control_plan,
};
use crate::physics::ambient::AmbientEnvironment;
use crate::physics::ilf_buildup::{
    BottomFusionParams, InitialLayerFlowParams, solve_anti_buildup_process_budget,
    solve_anti_stringing_budget, solve_bottom_fusion_budget, solve_initial_layer_flow,
    solve_seam_concealment_budget, solve_surface_finish_budget,
};
use crate::physics::interlayer_adhesion::{
    InterlayerAdhesionWindowParams, solve_interlayer_adhesion_window,
};
use crate::physics::materials::{get_build_plate_profile, get_material_profile};
use crate::physics::mechanics_speed::{
    SafeSpeedParams, get_overhang_cooling_spec, get_safe_speed_material_spec,
    solve_overhang_cooling_coupling, solve_safe_speed_budget, solve_tipping_stability_margin,
    solve_warping_risk_budget,
};
use crate::physics::thermal_bridge::{FlowRatioMode, solve_bridge_physics};
use crate::physics::vlh_adaptive::{VlhAdaptiveParams, VlhEmitMode, solve_vlh_adaptive_for_mesh};
use crate::physics::vlh_smoothing::{VlhSmoothingParams, VlhTargetBand, solve_vlh_smooth_curve};
use crate::rules::stock_catalog::{
    FILAMENT_STOCK_CATALOG, FORBIDDEN_BAMBU_NAME_CHARS, MAX_FILAMENT_PRESET_DISPLAY_COLS,
    MAX_FILAMENT_PRESET_NAME_CHARS, MAX_PROCESS_PRESET_DISPLAY_COLS, MAX_PROCESS_PRESET_NAME_CHARS,
    StockFilamentSpec, material_volumetric_cap, preset_display_width,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CustomLayerRangeSpec {
    pub min_z: f64,
    pub max_z: f64,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct BuildInputPart {
    pub name: String,
    pub source_file: String,
    pub mesh: MeshData,
    pub extruder: usize,
    pub plate_id: Option<i32>,
    pub dx_mm: Option<f64>,
    pub dy_mm: Option<f64>,
    pub rot_z_deg: f64,
    pub extra_meta: BTreeMap<String, String>,
    pub custom_layer_ranges: Vec<CustomLayerRangeSpec>,
}

#[derive(Debug, Clone)]
pub struct BuildOptions {
    pub hardware: ResolvedHardware,
    pub material: String,
    pub stock_key: Option<String>,
    pub bed_type: String,
    pub nozzle_diameter_mm: f64,
    pub layer_height_mm: f64,
    pub wall_loops: Option<usize>,
    pub infill_pct: Option<usize>,
    pub infill_pattern: String,
    pub project_tag: String,
    pub title: String,
    pub bed_width_mm: f64,
    pub bed_depth_mm: f64,
    pub plate_titles: BTreeMap<i32, String>,
    pub step_tolerance_mm: f64,
    pub auto_brim: bool,
    pub auto_support: bool,
    pub force_support: Option<bool>,
    pub verify_interop: bool,
    pub offline: bool,
}

impl BuildOptions {
    /// Construct explicit build options from a resolved concrete machine hardware profile.
    #[must_use]
    pub fn for_hardware(hardware: ResolvedHardware) -> Self {
        let bed_type = hardware.plate.bambu_bed_type.clone();
        let nozzle_diameter_mm = hardware.hotend.diameter_mm;
        let layer_height_mm = ((nozzle_diameter_mm * 0.50) * 100.0).round() / 100.0;
        let bed_width_mm = hardware.printer.build_volume_mm[0];
        let bed_depth_mm = hardware.printer.build_volume_mm[1];
        Self {
            hardware,
            material: "PETG-CF".into(),
            stock_key: None,
            bed_type,
            nozzle_diameter_mm,
            layer_height_mm,
            wall_loops: None,
            infill_pct: None,
            infill_pattern: "gyroid".into(),
            project_tag: "m3f".into(),
            title: "m3f-build".into(),
            bed_width_mm,
            bed_depth_mm,
            plate_titles: BTreeMap::new(),
            step_tolerance_mm: crate::builder::step::DEFAULT_STEP_DEFLECTION_MM,
            auto_brim: true,
            auto_support: true,
            force_support: None,
            verify_interop: true,
            offline: true,
        }
    }
}

impl Default for BuildOptions {
    fn default() -> Self {
        let printer = find_printer("bambu_p2s", &[]).expect("builtin bambu_p2s");
        let hotend =
            find_hotend("bambu_tungsten_carbide_04", &[]).expect("builtin tungsten carbide 0.4");
        let plate = find_plate("engineering_plate", &[]).expect("builtin engineering plate");
        let hw = ResolvedHardware {
            enclosure_state: printer.default_enclosure_state.clone(),
            left_aux_fan_installed: printer.default_left_aux_fan_installed,
            external_exhaust_kit: printer.default_external_exhaust_kit,
            ventobox_replaces_left_aux: false,
            printer,
            hotend,
            plate,
            source: "explicit_default".into(),
        };
        Self::for_hardware(hw)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartAnalysis {
    pub index: usize,
    pub name: String,
    pub source_file: String,
    pub extruder: usize,
    pub plate_id: i32,
    pub dx_mm: f64,
    pub dy_mm: f64,
    pub dims_mm: [f64; 3],
    pub vertex_count: usize,
    pub triangle_count: usize,
    pub is_valid_mesh: bool,
    pub is_manifold_oriented: bool,
    pub is_watertight: bool,
    pub volume_cm3: f64,
    pub bed_contact_area_mm2: f64,
    pub slenderness_h_over_d: f64,
    pub overhang: OverhangSummary,
    pub warping_sf: f64,
    pub tipping_sf: f64,
    pub recommended_brim: String,
    pub recommended_brim_width_mm: f64,
    pub recommended_support: bool,
    pub recommended_top_pattern: String,
    pub recommended_bottom_pattern: String,
    pub accel_clamp_mm_s2: Option<f64>,
    pub inner_accel_clamp_mm_s2: Option<f64>,
    pub advisories: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DerivedFilamentPlan {
    pub slot_index: usize,
    pub preset_name: String,
    pub inherits: String,
    pub material_type: String,
    pub material_key: String,
    pub vendor: String,
    pub filament_id: String,
    pub color_hex: String,
    pub nozzle_temp_c: f64,
    pub nozzle_temp_initial_c: f64,
    pub nozzle_temp_min_c: f64,
    pub nozzle_temp_max_c: f64,
    pub bed_temp_c: f64,
    pub flow_ratio: f64,
    pub max_volumetric_speed_mm3s: f64,
    pub fan_min_pct: f64,
    pub fan_max_pct: f64,
    pub overhang_fan_pct: f64,
    pub overhang_fan_threshold: String,
    pub aux_fan_pct: f64,
    pub first_x_layer_fan_speed_pct: f64,
    pub exhaust_fan_pct: f64,
    pub complete_print_exhaust_fan_pct: f64,
    pub activate_air_filtration: bool,
    pub temperature_vitrification_c: i32,
    pub chamber_temperature_target_c: i32,
    pub close_aux_fan_first_layers: usize,
    pub aux_fan_full_speed_layer: usize,
    pub requires_hardened_nozzle: bool,
    pub no_cooling_first_layers: usize,
    pub full_fan_speed_layer: usize,
    pub fan_cooling_layer_time_s: usize,
    pub slow_down_layer_time_s: usize,
    pub slow_down_min_speed_mm_s: f64,
    pub retraction_length_mm: f64,
    pub retraction_speed_mm_s: f64,
    pub deretraction_speed_mm_s: f64,
    pub z_hop_mm: f64,
    pub z_hop_type: String,
    pub pressure_advance_k: f64,
    pub scarf_seam_type: String,
    pub scarf_length_mm: f64,
    pub scarf_gap_pct: i32,
    pub scarf_height_pct: i32,
    pub shrink_xy_pct: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DerivedProcessPlan {
    pub preset_name: String,
    pub inherits: String,
    pub bed_type: String,
    pub nozzle_diameter_mm: f64,
    pub layer_height_mm: f64,
    pub initial_layer_height_mm: f64,
    pub wall_loops: usize,
    pub top_shell_layers: usize,
    pub bottom_shell_layers: usize,
    pub wall_generator: String,
    pub wall_sequence: String,
    pub outer_wall_line_width_mm: f64,
    pub inner_wall_line_width_mm: f64,
    pub internal_solid_line_width_mm: f64,
    pub sparse_infill_line_width_mm: f64,
    pub top_surface_line_width_mm: f64,
    pub initial_layer_line_width_mm: f64,
    pub bridge_line_width_mm: f64,
    pub support_line_width_mm: f64,
    pub initial_layer_flow_ratio: f64,
    pub top_solid_infill_flow_ratio: f64,
    pub infill_wall_overlap_pct: i32,
    pub sparse_infill_pattern: String,
    pub sparse_infill_density_pct: usize,
    pub top_surface_pattern: String,
    pub bottom_surface_pattern: String,
    pub enable_support: bool,
    pub support_type: String,
    pub enable_prime_tower: bool,
    pub brim_type: String,
    pub outer_wall_speed_mm_s: f64,
    pub inner_wall_speed_mm_s: f64,
    pub sparse_infill_speed_mm_s: f64,
    pub internal_solid_infill_speed_mm_s: f64,
    pub top_surface_speed_mm_s: f64,
    pub gap_infill_speed_mm_s: f64,
    pub initial_layer_speed_mm_s: f64,
    pub initial_layer_infill_speed_mm_s: f64,
    pub bridge_speed_mm_s: f64,
    pub bridge_flow: f64,
    pub overhang_1_4_speed_mm_s: f64,
    pub overhang_2_4_speed_mm_s: f64,
    pub overhang_3_4_speed_mm_s: f64,
    pub overhang_4_4_speed_mm_s: f64,
    pub travel_speed_mm_s: f64,
    pub default_accel_mm_s2: f64,
    pub outer_wall_accel_mm_s2: f64,
    pub inner_wall_accel_mm_s2: f64,
    pub initial_layer_accel_mm_s2: f64,
    pub top_surface_accel_mm_s2: f64,
    pub travel_accel_mm_s2: f64,
    pub elefant_foot_compensation_mm: f64,
    pub reduce_infill_retraction_mode: String,
    pub seam_slope_type: String,
    pub seam_slope_steps: i32,
    pub seam_slope_gap_pct: i32,
    pub seam_slope_start_height_pct: i32,
    pub seam_slope_min_length_mm: f64,
    pub scarf_angle_threshold_deg: i32,
    pub wipe_distance_mm: f64,
    pub retract_before_wipe_pct: i32,
    pub max_travel_detour_mm: f64,
    pub ironing_type: String,
    pub ironing_pattern: String,
    pub ironing_direction_deg: i32,
    pub ironing_flow_pct: i32,
    pub ironing_speed_mm_s: f64,
    pub ironing_spacing_mm: f64,
    pub ironing_inset_mm: f64,
    pub eta_ila_as_printed: f64,
}

#[derive(Debug, Clone)]
pub struct PreparedPart {
    pub analysis: PartAnalysis,
    /// Mesh centered at `(0, 0, 0)` with half_z offset applied via `<item transform>`.
    pub centered_mesh: MeshData,
    pub half_z_mm: f64,
    pub extra_meta: BTreeMap<String, String>,
    /// Auto-derived bridge + `+2` sealing height bands `(min_z_mm, max_z_mm)` for `layer_config_ranges.xml`.
    pub bridge_seal_bands: Vec<(f64, f64)>,
    /// Explicit per-part custom layer config ranges from build manifest.
    pub custom_layer_ranges: Vec<CustomLayerRangeSpec>,
    /// Optional spline knots for `Metadata/layer_heights_profile.txt` (empty in default `CoupledLcrOnly`).
    pub lhp_knots: Vec<(f64, f64)>,
}

#[derive(Debug, Clone)]
pub struct BuildPlan {
    pub title: String,
    pub hardware: ResolvedHardware,
    pub bed_width_mm: f64,
    pub bed_depth_mm: f64,
    pub plate_titles: BTreeMap<i32, String>,
    pub filament: DerivedFilamentPlan,
    pub process: DerivedProcessPlan,
    pub airflow: AirflowControlPlan,
    pub parts: Vec<PreparedPart>,
    pub warnings: Vec<String>,
}

fn sanitize_bambu_name(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| {
            if FORBIDDEN_BAMBU_NAME_CHARS.contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

fn truncate_preset_name(raw: &str, max_chars: usize, max_cols: usize) -> String {
    let mut out = String::new();
    for (chars, ch) in raw.chars().enumerate() {
        if chars + 1 > max_chars {
            break;
        }
        let next = format!("{out}{ch}");
        if preset_display_width(&next) > max_cols {
            break;
        }
        out.push(ch);
    }
    if out.is_empty() {
        "m3f-proj".to_string()
    } else {
        out
    }
}

fn find_stock_spec(stock_key: Option<&str>, material: &str) -> Option<&'static StockFilamentSpec> {
    if let Some(sk) = stock_key {
        let low = sk.trim().to_ascii_lowercase();
        if let Some(hit) = FILAMENT_STOCK_CATALOG
            .iter()
            .find(|s| s.key.eq_ignore_ascii_case(&low))
        {
            return Some(hit);
        }
    }
    let mlow = material.trim().to_ascii_lowercase();
    if mlow == "petg-cf" || mlow == "bambu_petg_cf" {
        return FILAMENT_STOCK_CATALOG
            .iter()
            .find(|s| s.key == "black_petg_cf");
    }
    if mlow == "polymaker_petg" {
        return FILAMENT_STOCK_CATALOG
            .iter()
            .find(|s| s.key == "black_petg");
    }
    None
}

fn resolve_filament_preset_metadata(
    material: &str,
    stock: Option<&StockFilamentSpec>,
    project_tag: &str,
    nozzle_mm: f64,
    printer_vendor: &str,
    printer_tag: &str,
) -> (String, String, String, String, String, String) {
    let tag = sanitize_bambu_name(project_tag, "m3f");
    let short_tag: String = tag.chars().take(8).collect();
    let is_bambu = printer_vendor.eq_ignore_ascii_case("Bambu Lab");
    let host_tag = if is_bambu {
        format!("@BBL {printer_tag}")
    } else {
        format!("@{printer_tag}")
    };
    let noz_s = if (nozzle_mm - 0.2).abs() < 0.05 {
        "0.2"
    } else if (nozzle_mm - 0.6).abs() < 0.05 {
        "0.6"
    } else if (nozzle_mm - 0.8).abs() < 0.05 {
        "0.8"
    } else {
        "0.4"
    };
    if let Some(st) = stock {
        let preset_name = truncate_preset_name(
            &format!("{}·{short_tag}", st.short_name),
            MAX_FILAMENT_PRESET_NAME_CHARS,
            MAX_FILAMENT_PRESET_DISPLAY_COLS,
        );
        let inherits = if st.material_type == "PETG-CF" {
            if is_bambu {
                format!("Bambu PETG-CF {host_tag} {noz_s} nozzle")
            } else {
                format!("Generic PETG-CF {host_tag}")
            }
        } else {
            format!("Generic PETG {host_tag}")
        };
        let fid = if st.material_type == "PETG-CF" {
            "GFG50".to_string()
        } else {
            "GFG99".to_string()
        };
        return (
            preset_name,
            inherits,
            st.material_type.to_string(),
            st.brand.to_string(),
            fid,
            st.color_hex.to_string(),
        );
    }

    let up = material.trim().to_ascii_uppercase();
    let (mtype, inherits, vendor, fid, color) = if up.contains("PETG-CF") || up.contains("PETG_CF")
    {
        (
            "PETG-CF",
            if is_bambu {
                format!("Bambu PETG-CF {host_tag} {noz_s} nozzle")
            } else {
                format!("Generic PETG-CF {host_tag}")
            },
            if is_bambu { "Bambu Lab" } else { "Generic" },
            "GFG50",
            "#232528",
        )
    } else if up.contains("PETG") {
        (
            "PETG",
            format!("Generic PETG {host_tag}"),
            "Generic",
            "GFG99",
            "#1C1E21",
        )
    } else if up.contains("PA6-CF") || up.contains("PA-CF") {
        (
            "PA-CF",
            if is_bambu {
                format!("Bambu PA6-CF {host_tag}")
            } else {
                format!("Generic PA-CF {host_tag}")
            },
            if is_bambu { "Bambu Lab" } else { "Generic" },
            "GFN05",
            "#1A1A1A",
        )
    } else if up.contains("TPU") {
        (
            "TPU",
            if is_bambu {
                format!("Bambu TPU 95A HF {host_tag}")
            } else {
                format!("Generic TPU {host_tag}")
            },
            if is_bambu { "Bambu Lab" } else { "Generic" },
            "GFU02",
            "#222222",
        )
    } else if up.contains("ASA") {
        (
            "ASA",
            format!("Generic ASA {host_tag}"),
            "Generic",
            "GFB98",
            "#30343A",
        )
    } else if up.contains("ABS") {
        (
            "ABS",
            format!("Generic ABS {host_tag}"),
            "Generic",
            "GFB99",
            "#30343A",
        )
    } else if up.contains("PLA-CF") {
        (
            "PLA-CF",
            if is_bambu {
                format!("Bambu PLA-CF {host_tag}")
            } else {
                format!("Generic PLA-CF {host_tag}")
            },
            if is_bambu { "Bambu Lab" } else { "Generic" },
            "GFA50",
            "#2B2D30",
        )
    } else {
        (
            "PLA",
            format!("Generic PLA {host_tag}"),
            "Generic",
            "GFA99",
            "#2B2D30",
        )
    };
    let preset_name = truncate_preset_name(
        &format!("{mtype}·{short_tag}"),
        MAX_FILAMENT_PRESET_NAME_CHARS,
        MAX_FILAMENT_PRESET_DISPLAY_COLS,
    );
    (
        preset_name,
        inherits,
        mtype.to_string(),
        vendor.to_string(),
        fid.to_string(),
        color.to_string(),
    )
}

fn bed_temp_for_material(mat_family: &str, plate_id: &str, bed_type: &str) -> f64 {
    let up = mat_family.to_ascii_uppercase();
    let base = if up.contains("PA") || up.contains("PPA") {
        100.0
    } else if up.contains("ABS") || up.contains("ASA") {
        95.0
    } else if up.contains("PETG") {
        70.0
    } else if up.contains("TPU") {
        35.0
    } else {
        55.0
    };
    let pid = plate_id.to_ascii_lowercase();
    let blow = bed_type.to_ascii_lowercase();
    // Official low-temp cold-plate operating windows:
    // - Bambu Cool Plate SuperTack: PLA 45°C, PETG/PETG-CF 60°C (max 65°C)
    // - BIQU CryoGrip Pro: PLA 40°C, PETG/PETG-CF 55°C (max 70°C)
    // - Legacy Cool Plate: PLA/TPU 35°C (max 55°C)
    if pid == "cryogrip_pro" || blow.contains("cryogrip") {
        if up.contains("PETG") {
            return 55.0;
        }
        if up.contains("PLA") {
            return 40.0;
        }
    } else if pid == "cool_plate_supertack" || blow.contains("supertack") {
        if up.contains("PETG") {
            return 60.0;
        }
        if up.contains("PLA") {
            return 45.0;
        }
    } else if (pid == "cool_plate" || blow.contains("cool")) && base <= 60.0 {
        return 35.0;
    }
    base
}

fn rotate_z_mesh(mesh: &MeshData, deg: f64) -> MeshData {
    if deg.abs() <= 1e-6 {
        return mesh.clone();
    }
    let rad = deg.to_radians();
    let (s, c) = rad.sin_cos();
    let verts = mesh
        .verts
        .iter()
        .map(|&[x, y, z]| [x * c - y * s, x * s + y * c, z])
        .collect();
    MeshData {
        verts,
        tris: mesh.tris.clone(),
    }
}

/// Analyze input models in parallel and derive an optimal physics-backed build plan.
pub fn analyze_and_plan_build(
    inputs: &[BuildInputPart],
    opts: &BuildOptions,
) -> Result<BuildPlan, String> {
    if inputs.is_empty() {
        return Err("at least one input model (.stl, .3mf, or .step) is required".to_string());
    }
    let hw = &opts.hardware;
    let plate_prof = if opts.bed_type.eq_ignore_ascii_case(&hw.plate.bambu_bed_type) {
        get_build_plate_profile(&hw.plate.physics_plate_id)
            .or_else(|_| get_build_plate_profile(&opts.bed_type))?
    } else {
        get_build_plate_profile(&opts.bed_type)
            .or_else(|_| get_build_plate_profile(&hw.plate.physics_plate_id))?
    };
    let bed_type = plate_prof.plate_id.to_string();

    let stock = find_stock_spec(opts.stock_key.as_deref(), &opts.material);
    let mat_lookup_key = stock.map(|s| s.benchmark_key).unwrap_or(&opts.material);
    let mat_prof =
        get_material_profile(mat_lookup_key).or_else(|_| get_material_profile(&opts.material))?;
    let mat_key = mat_prof
        .brand_key
        .as_deref()
        .unwrap_or(&mat_prof.material_id)
        .to_string();

    let ambient = AmbientEnvironment::nominal();
    let noz = opts.nozzle_diameter_mm.max(0.2);
    let lh = opts
        .layer_height_mm
        .clamp((noz * 0.25).max(0.06), noz * 0.75);
    let init_lh = lh
        .max(((noz * 0.50) * 100.0).round() / 100.0)
        .clamp((noz * 0.25).max(0.06), noz * 0.75);
    let outer_wall_w = ((noz * 1.125) * 1000.0).round() / 1000.0;
    let init_layer_w = ((noz * 1.25) * 1000.0).round() / 1000.0;
    let top_surface_w = ((noz * 1.05) * 1000.0).round() / 1000.0;
    let mut bridge_line_w = ((noz * 0.825) * 1000.0).round() / 1000.0;
    let support_line_w = ((noz * 0.90) * 1000.0).round() / 1000.0;
    // Scale default wall loops for structural STR-01 wall thickness (>= 1.20 mm) across 0.2..0.8 mm bores
    let base_loops = if mat_prof.fiber_volume_fraction > 0.0 {
        4
    } else {
        3
    };
    let min_structural_loops = ((1.28 / (outer_wall_w * 0.88).max(0.15)).ceil() as usize).max(2);
    let wall_loops = opts
        .wall_loops
        .unwrap_or(base_loops.max(min_structural_loops));
    let infill_pct = opts.infill_pct.unwrap_or(20).clamp(5, 100);
    let infill_frac = (infill_pct as f64) / 100.0;

    let (fil_preset_name, fil_inherits, fil_type, fil_vendor, fil_id, fil_color) =
        resolve_filament_preset_metadata(
            &mat_key,
            stock,
            &opts.project_tag,
            noz,
            &hw.printer.vendor,
            &hw.printer.bambu_preset_tag,
        );
    let bed_temp_c = bed_temp_for_material(&fil_type, &hw.plate.id, &hw.plate.bambu_bed_type);
    let nozzle_temp_c = mat_prof.recommended_temp_c;
    let mut base_mvs_04 = match material_volumetric_cap(&fil_type, &fil_preset_name) {
        Some(cap) => mat_prof.max_volumetric_speed_04mm.min(cap),
        None => mat_prof.max_volumetric_speed_04mm,
    };
    if let Ok(ss) = get_safe_speed_material_spec(&mat_key) {
        base_mvs_04 = base_mvs_04.min(ss.mvs_mm3s);
    }

    // Fail-closed hardware compatibility gate (nozzle temp, bed temp, abrasive HRC/bore, build plate)
    let hw_compat = evaluate_hardware_material_compatibility(
        hw,
        &fil_type,
        nozzle_temp_c,
        bed_temp_c,
        mat_prof.fiber_volume_fraction > 0.0,
        base_mvs_04,
    );
    if !hw_compat.failures.is_empty() {
        return Err(hw_compat.failures.join("; "));
    }
    // Cap volumetric speed by both scaled material limit and concrete hotend flow ceiling
    let mvs = (base_mvs_04 * (noz / 0.40).powi(2))
        .min(hw_compat.effective_max_flow_mm3s)
        .max(1.5);
    let flow_ratio = if mat_key == "bambu_petg_cf" {
        0.95
    } else if mat_key == "polymaker_petg" {
        0.9975
    } else {
        0.98
    };

    // Derive closed-form physics parameters in dependency order
    let buildup_rep = solve_anti_buildup_process_budget(
        &mat_key,
        noz,
        lh,
        None,
        wall_loops,
        Some(flow_ratio),
        0.65,
        None,
        &bed_type,
        Some(&ambient),
    )?;

    let mut ilf_p = InitialLayerFlowParams::defaults_for(&mat_key, &bed_type);
    ilf_p.nozzle_diameter_mm = noz;
    ilf_p.initial_layer_height_mm = init_lh;
    ilf_p.initial_layer_line_width_mm = init_layer_w;
    ilf_p.nozzle_temp_c = Some(nozzle_temp_c);
    ilf_p.filament_flow_ratio = Some(flow_ratio);
    ilf_p.ambient = Some(&ambient);

    let mut spd_p = SafeSpeedParams::defaults_for(&mat_key);
    spd_p.nozzle_diameter_mm = noz;
    spd_p.layer_height_mm = lh;
    spd_p.bed_type = &bed_type;
    spd_p.machine_kinematics = hw.printer.kinematics.as_physics_str();
    spd_p.max_volumetric_speed_mm3s = Some(mvs);
    spd_p.outer_wall_line_width_mm = outer_wall_w;
    spd_p.inner_wall_line_width_mm = Some(buildup_rep.recommended_inner_wall_line_width_mm);
    spd_p.sparse_infill_line_width_mm = buildup_rep.recommended_sparse_infill_line_width_mm;
    spd_p.internal_solid_infill_line_width_mm =
        buildup_rep.recommended_internal_solid_infill_line_width_mm;
    spd_p.top_surface_line_width_mm = top_surface_w;
    spd_p.initial_layer_line_width_mm = init_layer_w;
    spd_p.ambient = Some(&ambient);

    let ilf_rep = solve_initial_layer_flow(&ilf_p)?;
    let spd_rep = solve_safe_speed_budget(&spd_p)?;
    let mut btm_p = BottomFusionParams::defaults_for(&mat_key, &bed_type);
    btm_p.nozzle_diameter_mm = noz;
    btm_p.initial_layer_line_width_mm = init_layer_w;
    btm_p.initial_layer_height_mm = init_lh;
    btm_p.initial_layer_speed_mm_s = spd_rep.initial_layer_speed_mm_s.floor().max(20.0);
    btm_p.initial_layer_infill_speed_mm_s = spd_rep.initial_layer_infill_speed_mm_s.floor();
    btm_p.filament_flow_ratio = Some(flow_ratio);
    btm_p.ambient = Some(&ambient);
    let btm_rep = solve_bottom_fusion_budget(&btm_p).ok();
    let mut eff_ilf_k = btm_rep
        .as_ref()
        .map_or(ilf_rep.k_final, |b| b.k_seamless_recommended);
    // When a third-party plate (e.g. CryoGrip Pro) emits a distinct Bambu Studio `curr_bed_type`
    // (`Cool Plate SuperTack`), stay within the intersection of both plates' seamless & anti-plow windows.
    if let Ok(bambu_plate_prof) = get_build_plate_profile(&hw.plate.bambu_bed_type)
        && bambu_plate_prof.plate_id != bed_type
    {
        let mut btm_bambu = btm_p.clone();
        btm_bambu.bed_type = bambu_plate_prof.plate_id;
        if let Ok(bb) = solve_bottom_fusion_budget(&btm_bambu) {
            eff_ilf_k = eff_ilf_k.min(bb.k_seamless_recommended);
        }
    }
    if bridge_line_w <= lh + 0.02
        && let Ok(opt_brg) = crate::physics::thermal_bridge::solve_optimal_bridge_band_width(
            lh,
            &mat_key,
            noz,
            Some(nozzle_temp_c),
            flow_ratio,
            FlowRatioMode::Calibrated,
        )
    {
        bridge_line_w = opt_brg.solid_infill_width_mm;
    }
    let bridge_flow = if mat_prof.is_elastomer {
        0.95
    } else {
        solve_bridge_physics(
            &mat_key,
            noz,
            lh,
            bridge_line_w,
            None,
            flow_ratio,
            FlowRatioMode::Calibrated,
            Some(nozzle_temp_c),
            None,
            Some(&ambient),
        )?
        .bridge_flow
    };
    let ast_rep = solve_anti_stringing_budget(&mat_key)
        .or_else(|_| solve_anti_stringing_budget(&fil_type))
        .unwrap_or_else(|_| solve_anti_stringing_budget("bambu_petg_cf").unwrap());
    let srf_rep = solve_surface_finish_budget(&mat_key)
        .or_else(|_| solve_surface_finish_budget(&fil_type))
        .unwrap_or_else(|_| solve_surface_finish_budget("bambu_petg_cf").unwrap());
    let seam_rep = solve_seam_concealment_budget(
        &mat_key,
        lh,
        None,
        wall_loops,
        None,
        None,
        Some(flow_ratio),
        None,
        mat_prof.fiber_volume_fraction > 0.0,
    )
    .or_else(|_| {
        solve_seam_concealment_budget(
            &fil_type,
            lh,
            None,
            wall_loops,
            None,
            None,
            Some(flow_ratio),
            None,
            mat_prof.fiber_volume_fraction > 0.0,
        )
    })
    .unwrap_or_else(|_| {
        solve_seam_concealment_budget(
            "bambu_petg_cf",
            lh,
            None,
            wall_loops,
            None,
            None,
            Some(flow_ratio),
            None,
            true,
        )
        .unwrap()
    });
    let ohc_spec = get_overhang_cooling_spec(&mat_key)
        .or_else(|_| get_overhang_cooling_spec(&fil_type))
        .ok();

    // Pre-scan true input bounding envelopes so preliminary airflow & per-part warping stay coherent
    let (pre_max_diag, pre_max_h) = inputs.iter().filter_map(|inp| inp.mesh.bbox()).fold(
        (0.0_f64, 0.0_f64),
        |(md, mh), (mn, mx)| {
            let dx = (mx[0] - mn[0]).abs();
            let dy = (mx[1] - mn[1]).abs();
            let dz = (mx[2] - mn[2]).abs();
            (md.max(dx.hypot(dy)), mh.max(dz))
        },
    );

    let prelim_airflow_params = AirflowSolveParams {
        material_id: &mat_key,
        bed_temp_c: Some(bed_temp_c),
        nozzle_diameter_mm: noz,
        layer_height_mm: lh,
        footprint_diag_mm: pre_max_diag.max(10.0),
        part_height_mm: pre_max_h.max(1.0),
        min_layer_time_s: None,
        max_overhang_deg: 40.0,
        has_long_bridge: false,
        structural_load_bearing: true,
        part_min_x_mm: None,
        right_airflow_occluded: false,
        bed_width_mm: opts.bed_width_mm,
        max_chamber_temp_c: hw.printer.max_chamber_temp_c,
        airduct_architecture: hw.printer.airduct_architecture,
        has_right_filtration_mode: hw.printer.has_right_filtration_mode,
        has_aux_fan: hw.printer.has_aux_fan,
        supports_left_aux_fan: hw.printer.supports_left_aux_fan,
        left_aux_fan_installed: hw.left_aux_fan_installed,
        external_exhaust_installed: hw.external_exhaust_kit,
        ventobox_replaces_left_aux: hw.ventobox_replaces_left_aux,
        enclosure_state: &hw.enclosure_state,
        ambient: Some(&ambient),
    };
    let prelim_airflow = solve_airflow_control_plan(&prelim_airflow_params)?;

    let fan_min = prelim_airflow.part_fan_min_pct;
    let fan_max = prelim_airflow.part_fan_max_pct;
    let aux_fan = prelim_airflow.slicer_additional_cooling_fan_speed_pct;
    let exhaust_fan = prelim_airflow.exhaust_fan_pct;
    let mut overhang_fan = ohc_spec
        .map(|s| s.overhang_fan_speed_recommended_pct as f64)
        .unwrap_or(prelim_airflow.overhang_fan_pct);
    if let Some(os) = ohc_spec
        && let Ok(ohc_chk) = solve_overhang_cooling_coupling(
            &mat_key,
            45.0,
            lh,
            outer_wall_w,
            spd_rep.overhang_2_4_speed_mm_s.max(20.0),
            overhang_fan,
            noz,
            Some(nozzle_temp_c),
            Some(bed_temp_c),
            Some(fan_min),
            Some(&ambient),
        )
        && !ohc_chk.passed
    {
        overhang_fan = (os.overhang_fan_speed_window_pct.1 as f64).max(overhang_fan);
    }
    let overhang_fan_threshold = ohc_spec
        .map(|s| s.overhang_fan_threshold_recommended.to_string())
        .unwrap_or_else(|| "25%".into());

    let mut ila_p = InterlayerAdhesionWindowParams::default_for(&mat_key);
    ila_p.nozzle_temp_c = Some(nozzle_temp_c);
    ila_p.bed_temp_c = Some(bed_temp_c);
    ila_p.bed_type = &bed_type;
    ila_p.layer_height_mm = lh;
    ila_p.nozzle_diameter_mm = noz;
    ila_p.line_width_mm = spd_p.outer_wall_line_width_mm;
    ila_p.fan_min_pct = Some(fan_min);
    ila_p.fan_max_pct = Some(fan_max);
    ila_p.aux_fan_pct = aux_fan;
    ila_p.wall_loops = wall_loops;
    ila_p.infill_pattern = &opts.infill_pattern;
    ila_p.infill_density = infill_frac;
    ila_p.ambient = Some(&ambient);
    let ila_rep = solve_interlayer_adhesion_window(&ila_p)?;

    // Parallel per-part geometry analysis & physics risk checks
    struct RawAnalyzedPart {
        analysis: PartAnalysis,
        centered_mesh: MeshData,
        half_z_mm: f64,
        extra_meta: BTreeMap<String, String>,
        bridge_seal_bands: Vec<(f64, f64)>,
        has_external_bridge: bool,
        custom_layer_ranges: Vec<CustomLayerRangeSpec>,
        lhp_knots: Vec<(f64, f64)>,
    }

    let max_build_z = hw.printer.build_volume_mm[2];
    let kin_str = hw.printer.kinematics.as_physics_str();
    let max_printer_accel = hw.printer.max_accel_mm_s2;

    let raw_parts: Result<Vec<RawAnalyzedPart>, String> = inputs
        .par_iter()
        .enumerate()
        .map(|(idx, inp)| {
            let rotated = rotate_z_mesh(&inp.mesh, inp.rot_z_deg);
            let Some((mn, mx)) = rotated.bbox() else {
                return Err(format!("part '{}' has no vertices", inp.name));
            };
            let dims = [mx[0] - mn[0], mx[1] - mn[1], mx[2] - mn[2]];
            if dims[0] <= 1e-4 || dims[1] <= 1e-4 || dims[2] <= 1e-4 {
                return Err(format!("part '{}' has degenerate zero thickness", inp.name));
            }
            if dims[2] > max_build_z + 0.05 {
                return Err(format!(
                    "PART_EXCEEDS_BUILD_HEIGHT: part '{}' height {:.2} mm exceeds printer '{}' Z limit {:.0} mm",
                    inp.name, dims[2], hw.printer.model, max_build_z
                ));
            }
            let cx = 0.5 * (mn[0] + mx[0]);
            let cy = 0.5 * (mn[1] + mx[1]);
            let cz = 0.5 * (mn[2] + mx[2]);
            let half_z = 0.5 * dims[2];

            let centered_verts: Vec<[f64; 3]> = rotated
                .verts
                .iter()
                .map(|&[x, y, z]| [x - cx, y - cy, z - cz])
                .collect();
            let centered_mesh = MeshData {
                verts: centered_verts,
                tris: rotated.tris.clone(),
            };
            // Bed-coordinate mesh (z_min = 0) for integrity, overhang & surface topology analysis
            let bed_verts: Vec<[f64; 3]> = centered_mesh
                .verts
                .iter()
                .map(|&[x, y, z]| [x, y, z + half_z])
                .collect();
            let bed_mesh = MeshData {
                verts: bed_verts,
                tris: centered_mesh.tris.clone(),
            };

            let ((is_valid_mesh, is_manifold_oriented), (overhang, integ_res)) = rayon::join(
                || check_part_manifold(&bed_mesh),
                || {
                    rayon::join(
                        || analyze_mesh_overhang(&bed_mesh, 0.25),
                        || {
                            analyze_indexed_mesh_integrity_core(
                                &bed_mesh.verts,
                                &bed_mesh.tris,
                                0.10,
                                0.15,
                                1e-4,
                            )
                        },
                    )
                },
            );
            let integ = integ_res?;

            let footprint_diag = (dims[0] * dims[0] + dims[1] * dims[1]).sqrt().max(1.0);
            let bed_area = integ.bed_contact_area_mm2.max(1.0);
            let svol = integ.signed_volume_mm3.abs().max(1.0);

            let warp_rep = solve_warping_risk_budget(
                &mat_key,
                &bed_type,
                footprint_diag,
                dims[2],
                2.0,
                wall_loops,
                infill_frac,
                aux_fan,
                exhaust_fan,
                Some(bed_temp_c),
                Some(bed_temp_c),
                "no_brim",
                0.0,
                0.10,
                Some(&ambient),
            )
            .ok();
            let warp_sf = warp_rep.as_ref().map(|r| r.safety_factor).unwrap_or(9.99);

            let centroid_z = (integ.centroid_xyz[2] - integ.z_min_mm).clamp(0.1, dims[2]);
            let tip_rep = solve_tipping_stability_margin(
                dims[2],
                bed_area,
                &mat_key,
                &bed_type,
                Some(integ.bed_d_eq_mm * 0.5),
                Some(svol),
                Some(centroid_z),
                integ.centroid_overhang_margin_mm.max(0.0),
                infill_frac,
                spd_rep.travel_speed_mm_s.min(hw.printer.max_toolhead_speed_mm_s),
                spd_rep.default_accel_mm_s2.min(max_printer_accel),
                0.4,
                kin_str,
                "no_brim",
                0.0,
                0.10,
                1.5,
            )
            .ok();
            let tip_sf = tip_rep.as_ref().map(|r| r.safety_factor).unwrap_or(9.99);

            let mut advisories = Vec::new();
            let mut extra_meta = inp.extra_meta.clone();

            if !is_valid_mesh || !is_manifold_oriented {
                advisories.push(format!(
                    "mesh '{}' has non-manifold or inverted faces (open={}, non_manifold={})",
                    inp.name, integ.open_edges, integ.non_manifold_edges
                ));
            }

            // Auto per-object brim ONLY when physics safety factor demands it
            let need_brim = opts.auto_brim
                && (warp_sf < 1.50 || tip_sf < 1.50 || integ.slenderness_h_over_d_eq >= 3.5);
            let (rec_brim, rec_brim_w) = if need_brim {
                let bw = tip_rep
                    .as_ref()
                    .map(|t| t.recommended_brim_width_mm)
                    .unwrap_or(5.0)
                    .clamp(5.0, 10.0);
                extra_meta.insert("brim_type".into(), "outer_only".into());
                extra_meta.insert("brim_width".into(), format!("{bw:.0}"));
                extra_meta.insert("brim_object_gap".into(), "0.1".into());
                advisories.push(format!(
                    "auto-enabled outer brim ({bw:.0} mm) due to warp SF={warp_sf:.2} / tip SF={tip_sf:.2} / H/D={:.2}",
                    integ.slenderness_h_over_d_eq
                ));
                ("outer_only".to_string(), bw)
            } else {
                ("no_brim".to_string(), 0.0)
            };

            // Tall-slender per-object acceleration clamp (Pillar 16 SPD-05)
            let mut accel_clamp = None;
            let mut inner_accel_clamp = None;
            if dims[2] >= 35.0 && integ.slenderness_h_over_d_eq >= 3.5 {
                let mut part_spd_p = spd_p.clone();
                part_spd_p.part_height_mm = Some(dims[2]);
                part_spd_p.bed_contact_area_mm2 = Some(bed_area);
                part_spd_p.part_volume_mm3 = Some(svol);
                part_spd_p.centroid_z_mm = Some(centroid_z);
                part_spd_p.centroid_overhang_margin_mm =
                    integ.centroid_overhang_margin_mm.max(0.0);
                part_spd_p.brim_type = &rec_brim;
                part_spd_p.brim_width_mm = rec_brim_w;
                if let Ok(pspd) = solve_safe_speed_budget(&part_spd_p) {
                    if pspd.default_accel_mm_s2 < spd_rep.default_accel_mm_s2 - 1.0 {
                        let a = pspd.default_accel_mm_s2.round();
                        accel_clamp = Some(a);
                        extra_meta.insert("default_acceleration".into(), format!("{a:.0}"));
                    }
                    if pspd.inner_wall_accel_mm_s2 < spd_rep.inner_wall_accel_mm_s2 - 1.0 {
                        let ai = pspd.inner_wall_accel_mm_s2.round();
                        inner_accel_clamp = Some(ai);
                        extra_meta.insert("inner_wall_acceleration".into(), format!("{ai:.0}"));
                    }
                }
            }

            // Top / bottom surface pattern decision tree + auto bridge-sealing height bands
            let top_topo = analyze_top_surface_regions_core(
                &bed_mesh.verts,
                &bed_mesh.tris,
                0.05,
                spd_p.outer_wall_line_width_mm,
                1.0,
            )
            .ok();
            let top_pat = solve_top_surface_pattern_for_mesh(
                &bed_mesh.verts,
                &bed_mesh.tris,
                0.05,
                (noz * 1.05).clamp(0.38, 0.60),
                20.0,
                spd_p.outer_wall_line_width_mm,
                buildup_rep.recommended_inner_wall_line_width_mm,
                wall_loops,
                lh,
                5.0 * lh,
                infill_frac,
                buildup_rep.recommended_sparse_infill_line_width_mm,
                false,
            )
            .ok()
            .map(|b| b.recommended_pattern)
            .unwrap_or_else(|| "monotonic".to_string());

            // Derive bridge + `+2` sealing height bands (both internal roof bridges over sparse
            // infill and flat horizontal downward-facing overhang ceilings) so real Bambu G-code
            // slows sealing layers to bridge_speed and narrows internal_solid_infill_line_width.
            let mut raw_bands: Vec<(f64, f64)> = Vec::new();
            let top_shell_count = 5usize;
            let bot_shell_count = 5usize;
            if infill_pct < 100
                && let Some(ref topo) = top_topo
            {
                for r in &topo.regions {
                    if r.area_mm2 >= 25.0
                        && r.z_mm > ((bot_shell_count + top_shell_count) as f64) * lh - 0.05
                    {
                        let z_bridge = r.z_mm - ((top_shell_count - 1) as f64) * lh;
                        let lo = (z_bridge - 0.5 * lh).max(lh);
                        let hi = (z_bridge + 2.5 * lh).min(dims[2]);
                        if hi > lo + 0.05 {
                            raw_bands.push((lo, hi));
                        }
                    }
                }
            }
            // Scan flat horizontal downward-facing ceilings (nz < -0.95) above Z=2*lh
            let mut ceiling_area_by_z: BTreeMap<i64, f64> = BTreeMap::new();
            for &[i0, i1, i2] in &bed_mesh.tris {
                let p0 = bed_mesh.verts[i0 as usize];
                let p1 = bed_mesh.verts[i1 as usize];
                let p2 = bed_mesh.verts[i2 as usize];
                let ux = p1[0] - p0[0];
                let uy = p1[1] - p0[1];
                let uz = p1[2] - p0[2];
                let vx = p2[0] - p0[0];
                let vy = p2[1] - p0[1];
                let vz = p2[2] - p0[2];
                let nx = uy * vz - uz * vy;
                let ny = uz * vx - ux * vz;
                let nz = ux * vy - uy * vx;
                let area2 = (nx * nx + ny * ny + nz * nz).sqrt();
                if area2 > 1e-9 && (nz / area2) < -0.95 {
                    let z_mid = (p0[2] + p1[2] + p2[2]) / 3.0;
                    if z_mid > 2.0 * lh && z_mid < dims[2] - 0.5 * lh {
                        let z_key = (z_mid * 10.0).round() as i64; // 0.1 mm bucket
                        *ceiling_area_by_z.entry(z_key).or_insert(0.0) += 0.5 * area2;
                    }
                }
            }
            let has_external_bridge = ceiling_area_by_z.values().any(|&area| area >= 10.0);
            for (z_key, area) in ceiling_area_by_z {
                if area >= 10.0 {
                    let z_bridge = (z_key as f64) / 10.0;
                    let lo = (z_bridge - 0.5 * lh).max(lh);
                    let hi = (z_bridge + 2.5 * lh).min(dims[2]);
                    if hi > lo + 0.05 {
                        raw_bands.push((lo, hi));
                    }
                }
            }
            raw_bands.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut bridge_seal_bands: Vec<(f64, f64)> = Vec::new();
            for (lo, hi) in raw_bands {
                let r_lo = (lo * 100.0).round() / 100.0;
                let r_hi = (hi * 100.0).round() / 100.0;
                if let Some(last) = bridge_seal_bands.last_mut()
                    && r_lo <= last.1 + 0.05
                {
                    last.1 = last.1.max(r_hi);
                } else {
                    bridge_seal_bands.push((r_lo, r_hi));
                }
            }

            let bot_pat = analyze_bottom_surface_regions_core(
                &bed_mesh.verts,
                &bed_mesh.tris,
                0.05,
                ilf_p.initial_layer_line_width_mm,
                1.0,
            )
            .ok()
            .and_then(|topo| {
                let pr = topo.bed_regions.first()?;
                let split_ratio = (topo.bed_eligible_narrow_ring_area_ratio
                    + topo.bed_eligible_split_ring_area_ratio)
                    .min(1.0);
                if !pr.is_eligible_narrow_ring
                    && topo.bed_eligible_split_ring_area_ratio > 0.0
                    && split_ratio >= 0.70 - 1e-9
                    && topo.overhang_bottom_area_ratio <= 0.10 + 1e-9
                {
                    return Some("concentric".to_string());
                }
                solve_bottom_surface_pattern_budget(
                    pr.is_annulus,
                    pr.outer_circularity,
                    pr.radial_runout_delta_r,
                    pr.outer_radius_mm,
                    if pr.is_annulus {
                        pr.inner_radius_mm
                    } else {
                        0.0
                    },
                    topo.bed_eligible_narrow_ring_area_ratio,
                    topo.overhang_bottom_area_ratio,
                    topo.max_overhang_bottom_span_mm,
                    ilf_p.initial_layer_line_width_mm,
                    ilf_rep.k_final,
                    &bed_type,
                    false,
                    pr.is_annulus.then_some(pr.inner_circularity),
                    pr.is_annulus.then_some(pr.inner_radial_runout_delta_r),
                    if pr.is_annulus {
                        pr.concentricity_eccentricity
                    } else {
                        0.0
                    },
                )
                .ok()
                .map(|b| b.recommended_pattern)
            })
            .unwrap_or_else(|| "monotonic".to_string());

            if top_pat != "monotonic" {
                extra_meta.insert("top_surface_pattern".into(), top_pat.clone());
                if top_pat == "concentric"
                    && wall_loops >= 6
                    && !extra_meta.contains_key("top_one_wall_type")
                {
                    extra_meta.insert("top_one_wall_type".into(), "not apply".into());
                }
            }
            if bot_pat != "monotonic" {
                extra_meta.insert("bottom_surface_pattern".into(), bot_pat.clone());
            }
            // Curved/annular shells with chamfered ribs must disable conditional scarf
            // toggling to avoid 120-deg corner flickering (SC-07 / PF-20261222-7A417382)
            if (bot_pat == "concentric" || top_pat == "concentric")
                && !extra_meta.contains_key("seam_slope_conditional")
            {
                extra_meta.insert("seam_slope_conditional".into(), "0".into());
            }

            // Adaptive 3D-recognition & Gaussian-smoothed VLH (CoupledLcrOnly default)
            let mut merged_custom_ranges = inp.custom_layer_ranges.clone();
            let mut lhp_knots: Vec<(f64, f64)> = Vec::new();
            let has_explicit_lh_ranges = merged_custom_ranges
                .iter()
                .any(|r| r.options.contains_key("layer_height"));
            let push_band_opts = |b: &crate::physics::vlh_smoothing::VlhSmoothBand| -> CustomLayerRangeSpec {
                let mut opts_map = BTreeMap::new();
                opts_map.insert("extruder".into(), "0".into());
                opts_map.insert("layer_height".into(), format!("{:.2}", b.layer_height_mm));
                opts_map.insert(
                    "outer_wall_line_width".into(),
                    format!("{:.3}", b.outer_wall_line_width_mm),
                );
                opts_map.insert(
                    "inner_wall_line_width".into(),
                    format!("{:.3}", b.inner_wall_line_width_mm),
                );
                opts_map.insert(
                    "internal_solid_infill_line_width".into(),
                    format!("{:.3}", b.internal_solid_infill_line_width_mm),
                );
                opts_map.insert(
                    "sparse_infill_line_width".into(),
                    format!("{:.3}", b.sparse_infill_line_width_mm),
                );
                let ow_v = format!("{:.0}", b.outer_wall_speed_mm_s);
                let iw_v = format!("{:.0}", b.inner_wall_speed_mm_s);
                let sol_v = format!("{:.0}", b.internal_solid_infill_speed_mm_s);
                let sp_v = format!("{:.0}", b.sparse_infill_speed_mm_s);
                let gap_v = format!("{:.0}", b.gap_infill_speed_mm_s);
                opts_map.insert("outer_wall_speed".into(), format!("{ow_v},{ow_v},{ow_v}"));
                opts_map.insert("inner_wall_speed".into(), format!("{iw_v},{iw_v},{iw_v}"));
                opts_map.insert(
                    "internal_solid_infill_speed".into(),
                    format!("{sol_v},{sol_v},{sol_v}"),
                );
                opts_map.insert("sparse_infill_speed".into(), format!("{sp_v},{sp_v},{sp_v}"));
                opts_map.insert("gap_infill_speed".into(), format!("{gap_v},{gap_v},{gap_v}"));
                if let Some(sc_iw) = b.seam_slope_inner_walls {
                    opts_map.insert(
                        "seam_slope_inner_walls".into(),
                        if sc_iw { "1" } else { "0" }.into(),
                    );
                }
                if let Some(sc_sh) = b.seam_slope_start_height_pct {
                    opts_map.insert("seam_slope_start_height".into(), format!("{sc_sh}%"));
                }
                if let Some(sc_st) = b.seam_slope_steps {
                    opts_map.insert("seam_slope_steps".into(), sc_st.to_string());
                }
                CustomLayerRangeSpec {
                    min_z: b.min_z_mm,
                    max_z: b.max_z_mm,
                    options: opts_map,
                }
            };
            if has_explicit_lh_ranges {
                let vlh_targets: Vec<VlhTargetBand> = merged_custom_ranges
                    .iter()
                    .filter_map(|r| {
                        let th = r.options.get("layer_height")?.trim().parse::<f64>().ok()?;
                        let is_bridge_locked = r.options.contains_key("bridge_speed")
                            || r.options.contains_key("bridge_flow")
                            || th >= lh + 0.01;
                        Some(VlhTargetBand {
                            min_z_mm: r.min_z,
                            max_z_mm: r.max_z,
                            target_layer_height_mm: th,
                            locked: is_bridge_locked,
                            label: "manifest_vlh".into(),
                        })
                    })
                    .collect();
                if !vlh_targets.is_empty() {
                    let mut vp = VlhSmoothingParams::defaults_for(&mat_key, noz, dims[2]);
                    vp.bed_type = &bed_type;
                    vp.base_layer_height_mm = lh;
                    vp.initial_layer_height_mm = init_lh;
                    vp.base_outer_wall_speed_mm_s = spd_rep.outer_wall_speed_mm_s.floor().max(10.0);
                    vp.base_inner_wall_speed_mm_s = Some(spd_rep.inner_wall_speed_mm_s.floor());
                    vp.base_solid_infill_speed_mm_s =
                        Some(spd_rep.internal_solid_infill_speed_mm_s.floor());
                    vp.base_sparse_infill_speed_mm_s = Some(spd_rep.sparse_infill_speed_mm_s.floor());
                    vp.base_gap_infill_speed_mm_s = Some(spd_rep.gap_infill_speed_mm_s.floor());
                    vp.max_volumetric_speed_mm3s = Some(mvs);
                    vp.base_outer_wall_width_mm = outer_wall_w;
                    vp.base_inner_wall_width_mm = buildup_rep.recommended_inner_wall_line_width_mm;
                    vp.base_solid_infill_width_mm =
                        buildup_rep.recommended_internal_solid_infill_line_width_mm;
                    vp.base_sparse_infill_width_mm =
                        buildup_rep.recommended_sparse_infill_line_width_mm;
                    vp.base_scarf_steps = seam_rep.seam_slope_steps;
                    vp.scarf_min_length_mm = seam_rep.seam_slope_min_length_mm;
                    vp.bands = vlh_targets;
                    if let Ok(vrep) = solve_vlh_smooth_curve(&vp)
                        && !vrep.bands.is_empty()
                    {
                        let non_lh_ranges: Vec<CustomLayerRangeSpec> = merged_custom_ranges
                            .into_iter()
                            .filter(|r| !r.options.contains_key("layer_height"))
                            .collect();
                        let mut smoothed_specs: Vec<CustomLayerRangeSpec> =
                            vrep.bands.iter().map(push_band_opts).collect();
                        smoothed_specs.extend(non_lh_ranges);
                        merged_custom_ranges = smoothed_specs;
                        if vrep.transition_bands_inserted > 0 {
                            advisories.push(format!(
                                "VLH cosine smoothing applied: {} transition bands (step ratio {:.2}x -> {:.2}x)",
                                vrep.transition_bands_inserted,
                                vrep.raw_max_step_ratio,
                                vrep.smoothed_max_step_ratio
                            ));
                        }
                    }
                }
            } else {
                let mut ap = VlhAdaptiveParams::defaults_for(&mat_key, noz);
                ap.bed_type = &bed_type;
                ap.base_layer_height_mm = lh;
                ap.initial_layer_height_mm = init_lh;
                ap.emit_mode = VlhEmitMode::CoupledLcrOnly;
                ap.base_outer_wall_speed_mm_s = spd_rep.outer_wall_speed_mm_s.floor().max(10.0);
                ap.base_inner_wall_speed_mm_s = Some(spd_rep.inner_wall_speed_mm_s.floor());
                ap.base_solid_infill_speed_mm_s =
                    Some(spd_rep.internal_solid_infill_speed_mm_s.floor());
                ap.base_sparse_infill_speed_mm_s = Some(spd_rep.sparse_infill_speed_mm_s.floor());
                ap.base_gap_infill_speed_mm_s = Some(spd_rep.gap_infill_speed_mm_s.floor());
                ap.max_volumetric_speed_mm3s = Some(mvs);
                ap.base_outer_wall_width_mm = outer_wall_w;
                ap.base_inner_wall_width_mm = buildup_rep.recommended_inner_wall_line_width_mm;
                ap.base_solid_infill_width_mm =
                    buildup_rep.recommended_internal_solid_infill_line_width_mm;
                ap.base_sparse_infill_width_mm =
                    buildup_rep.recommended_sparse_infill_line_width_mm;
                ap.base_scarf_steps = seam_rep.seam_slope_steps;
                ap.scarf_min_length_mm = seam_rep.seam_slope_min_length_mm;
                ap.wall_loops = Some(wall_loops);
                for &(lo, hi) in &bridge_seal_bands {
                    if hi > lo + 0.05 {
                        ap.locked_bands.push(VlhTargetBand {
                            min_z_mm: lo,
                            max_z_mm: hi,
                            target_layer_height_mm: lh,
                            locked: true,
                            label: "bridge_seal_lock".into(),
                        });
                    }
                }
                if let Ok(arep) = solve_vlh_adaptive_for_mesh(&bed_mesh, &ap)
                    && !arep.bands.is_empty()
                {
                    let non_lh_ranges: Vec<CustomLayerRangeSpec> = merged_custom_ranges
                        .into_iter()
                        .filter(|r| !r.options.contains_key("layer_height"))
                        .collect();
                    let mut smoothed_specs: Vec<CustomLayerRangeSpec> =
                        arep.bands.iter().map(push_band_opts).collect();
                    smoothed_specs.extend(non_lh_ranges);
                    merged_custom_ranges = smoothed_specs;
                    if arep.emit_mode == VlhEmitMode::HybridProfilePlusEnvelopeLcr {
                        lhp_knots = arep.profile_knots;
                    }
                    advisories.extend(arep.process_advisories.notes);
                    if let Some(wl_w) = arep.process_advisories.high_wall_loop_warning {
                        advisories.push(wl_w);
                    }
                }
            }

            // Auto-bump wall_loops on multi-wall annular shoulders (e.g. threaded dial nuts/collars)
            // when current loops (at effective LCR/VLH widths) leave a narrow crescent sliver <= 3 * w_top.
            if wall_loops >= 6
                && let Some(ref topo) = top_topo
            {
                let base_w_top = (noz * 1.05).clamp(0.38, 0.60);
                let mut best_closure: Option<
                    crate::geometry::surface_patterns::AnnulusWallClosureAdvice,
                > = None;
                for reg in topo.regions.iter().filter(|r| r.is_annulus) {
                    let mut eff_ow = spd_p.outer_wall_line_width_mm;
                    let mut eff_iw = buildup_rep.recommended_inner_wall_line_width_mm;
                    let mut eff_lh = lh;
                    for rng in &merged_custom_ranges {
                        if reg.z_mm >= rng.min_z - 1e-4 && reg.z_mm <= rng.max_z + 1e-4 {
                            if let Some(v) = rng
                                .options
                                .get("outer_wall_line_width")
                                .and_then(|s| s.trim().parse::<f64>().ok())
                            {
                                eff_ow = v;
                            }
                            if let Some(v) = rng
                                .options
                                .get("inner_wall_line_width")
                                .and_then(|s| s.trim().parse::<f64>().ok())
                            {
                                eff_iw = v;
                            }
                            if let Some(v) = rng
                                .options
                                .get("layer_height")
                                .and_then(|s| s.trim().parse::<f64>().ok())
                            {
                                eff_lh = v;
                            }
                        }
                    }
                    if let Some(adv) = solve_annulus_wall_closure_loops(
                        &bed_mesh.verts,
                        &bed_mesh.tris,
                        reg.z_mm,
                        reg.outer_radius_mm,
                        wall_loops,
                        eff_ow,
                        eff_iw,
                        eff_lh,
                        base_w_top,
                    ) {
                        let replace = best_closure
                            .as_ref()
                            .is_none_or(|b| adv.recommended_wall_loops > b.recommended_wall_loops);
                        if replace {
                            best_closure = Some(adv);
                        }
                    }
                }
                if let Some(adv) = best_closure {
                    extra_meta.insert("wall_loops".into(), adv.recommended_wall_loops.to_string());
                    if !extra_meta.contains_key("top_surface_pattern") {
                        extra_meta.insert("top_surface_pattern".into(), "concentric".into());
                    }
                    if !extra_meta.contains_key("top_one_wall_type") {
                        extra_meta.insert("top_one_wall_type".into(), "not apply".into());
                    }
                    advisories.push(format!(
                        "auto-bumped wall_loops {} -> {} to close {:.2} mm annular shoulder sliver at Z={:.2} mm (bore spread {:.2} mm)",
                        adv.current_wall_loops,
                        adv.recommended_wall_loops,
                        adv.leftover_sliver_mm,
                        adv.shoulder_z_mm,
                        adv.bore_radial_spread_mm
                    ));
                }
            }

            let rec_support = overhang.overhang_60_area_mm2 >= 25.0 || overhang.overhang_60_pct >= 2.5;
            if rec_support {
                advisories.push(format!(
                    "steep overhang >60 deg detected ({:.1} mm^2, max {:.1} deg)",
                    overhang.overhang_60_area_mm2, overhang.max_overhang_angle_deg
                ));
            }

            let safe_name = sanitize_bambu_name(&inp.name, &format!("part_{}", idx + 1));
            Ok(RawAnalyzedPart {
                analysis: PartAnalysis {
                    index: idx,
                    name: safe_name,
                    source_file: inp.source_file.clone(),
                    extruder: inp.extruder.max(1),
                    plate_id: inp.plate_id.unwrap_or(1),
                    dx_mm: inp.dx_mm.unwrap_or(0.0),
                    dy_mm: inp.dy_mm.unwrap_or(0.0),
                    dims_mm: [
                        (dims[0] * 100.0).round() / 100.0,
                        (dims[1] * 100.0).round() / 100.0,
                        (dims[2] * 100.0).round() / 100.0,
                    ],
                    vertex_count: centered_mesh.verts.len(),
                    triangle_count: centered_mesh.tris.len(),
                    is_valid_mesh,
                    is_manifold_oriented,
                    is_watertight: integ.is_watertight,
                    volume_cm3: ((svol / 1000.0) * 100.0).round() / 100.0,
                    bed_contact_area_mm2: (bed_area * 10.0).round() / 10.0,
                    slenderness_h_over_d: (integ.slenderness_h_over_d_eq * 100.0).round() / 100.0,
                    overhang,
                    warping_sf: (warp_sf * 100.0).round() / 100.0,
                    tipping_sf: (tip_sf * 100.0).round() / 100.0,
                    recommended_brim: rec_brim,
                    recommended_brim_width_mm: rec_brim_w,
                    recommended_support: rec_support,
                    recommended_top_pattern: top_pat,
                    recommended_bottom_pattern: bot_pat,
                    accel_clamp_mm_s2: accel_clamp,
                    inner_accel_clamp_mm_s2: inner_accel_clamp,
                    advisories,
                },
                centered_mesh,
                half_z_mm: half_z,
                extra_meta,
                bridge_seal_bands,
                has_external_bridge,
                custom_layer_ranges: merged_custom_ranges,
                lhp_knots,
            })
        })
        .collect();

    let mut raw_parts = raw_parts?;

    // Compute true pre-layout geometry metrics so layout wind awareness reflects real overhangs/bridges
    let max_footprint_diag_mm = raw_parts
        .iter()
        .map(|rp| (rp.analysis.dims_mm[0].hypot(rp.analysis.dims_mm[1])).max(1.0))
        .fold(0.0_f64, f64::max);
    let max_part_height_mm = raw_parts
        .iter()
        .map(|rp| rp.analysis.dims_mm[2])
        .fold(0.0_f64, f64::max);
    let max_overhang_deg = raw_parts
        .iter()
        .map(|rp| rp.analysis.overhang.max_overhang_angle_deg)
        .fold(0.0_f64, f64::max);
    let has_long_bridge = raw_parts.iter().any(|rp| rp.has_external_bridge);
    let est_min_layer_time_s = raw_parts
        .iter()
        .filter_map(|rp| {
            let perim = 2.0 * (rp.analysis.dims_mm[0] + rp.analysis.dims_mm[1]);
            let eff_speed = spd_rep.outer_wall_speed_mm_s.max(20.0);
            let lt = (perim * (wall_loops.max(1) as f64)) / eff_speed;
            lt.is_finite().then_some(lt)
        })
        .fold(f64::INFINITY, f64::min);

    let pre_layout_airflow = solve_airflow_control_plan(&AirflowSolveParams {
        material_id: &mat_key,
        bed_temp_c: Some(bed_temp_c),
        nozzle_diameter_mm: noz,
        layer_height_mm: lh,
        footprint_diag_mm: max_footprint_diag_mm.max(10.0),
        part_height_mm: max_part_height_mm.max(1.0),
        min_layer_time_s: est_min_layer_time_s
            .is_finite()
            .then_some(est_min_layer_time_s),
        max_overhang_deg,
        has_long_bridge,
        structural_load_bearing: true,
        part_min_x_mm: None,
        right_airflow_occluded: false,
        bed_width_mm: opts.bed_width_mm,
        max_chamber_temp_c: hw.printer.max_chamber_temp_c,
        airduct_architecture: hw.printer.airduct_architecture,
        has_right_filtration_mode: hw.printer.has_right_filtration_mode,
        has_aux_fan: hw.printer.has_aux_fan,
        supports_left_aux_fan: hw.printer.supports_left_aux_fan,
        left_aux_fan_installed: hw.left_aux_fan_installed,
        external_exhaust_installed: hw.external_exhaust_kit,
        ventobox_replaces_left_aux: hw.ventobox_replaces_left_aux,
        enclosure_state: &hw.enclosure_state,
        ambient: Some(&ambient),
    })?;

    // Auto-pack parts with wind-aware ordering & left-outlet clearance unless explicit plate + offsets were supplied
    let all_explicit = inputs
        .iter()
        .all(|i| i.plate_id.is_some() && i.dx_mm.is_some() && i.dy_mm.is_some());
    if !all_explicit {
        let reqs: Vec<LayoutRequestItem> = raw_parts
            .iter()
            .map(|p| LayoutRequestItem {
                index: p.analysis.index,
                name: p.analysis.name.clone(),
                width_mm: p.analysis.dims_mm[0],
                depth_mm: p.analysis.dims_mm[1],
                brim_mm: p.analysis.recommended_brim_width_mm,
            })
            .collect();
        let part_metrics: BTreeMap<usize, (f64, f64)> = raw_parts
            .iter()
            .map(|p| {
                (
                    p.analysis.index,
                    (
                        p.analysis.dims_mm[2],
                        p.analysis.overhang.max_overhang_angle_deg,
                    ),
                )
            })
            .collect();
        let layout_hint = AirflowLayoutHint {
            aux_fan_side: hw.printer.aux_fan_side.clone(),
            left_aux_active: hw.effective_left_aux_available()
                && pre_layout_airflow.left_aux_fan_pct > 0.0,
            left_outlet_safe_clearance_mm: LEFT_AUX_OUTLET_SAFE_CLEARANCE_MM,
            part_metrics,
        };
        let placed = pack_items_with_airflow_awareness(
            &reqs,
            opts.bed_width_mm,
            opts.bed_depth_mm,
            10.0,
            &layout_hint,
        )?;
        for pl in placed {
            if let Some(rp) = raw_parts.get_mut(pl.index) {
                rp.analysis.plate_id = pl.plate_id;
                rp.analysis.dx_mm = pl.dx_mm;
                rp.analysis.dy_mm = pl.dy_mm;
            }
        }
    }

    // Solve final coupled 4-fan & airduct plan using actual placed geometry, occlusion & left-edge distance
    let placed_xyzh: Vec<(i32, f64, f64, f64, f64, f64)> = raw_parts
        .iter()
        .map(|rp| {
            let cx = 0.5 * opts.bed_width_mm + rp.analysis.dx_mm;
            let cy = 0.5 * opts.bed_depth_mm + rp.analysis.dy_mm;
            (
                rp.analysis.plate_id,
                cx,
                cy,
                rp.analysis.dims_mm[0],
                rp.analysis.dims_mm[1],
                rp.analysis.dims_mm[2],
            )
        })
        .collect();
    let right_airflow_occluded = detect_right_airflow_occlusion(&placed_xyzh);
    let min_part_x_mm = raw_parts
        .iter()
        .map(|rp| 0.5 * opts.bed_width_mm + rp.analysis.dx_mm - 0.5 * rp.analysis.dims_mm[0])
        .fold(f64::INFINITY, f64::min);

    let final_airflow = solve_airflow_control_plan(&AirflowSolveParams {
        material_id: &mat_key,
        bed_temp_c: Some(bed_temp_c),
        nozzle_diameter_mm: noz,
        layer_height_mm: lh,
        footprint_diag_mm: max_footprint_diag_mm.max(10.0),
        part_height_mm: max_part_height_mm.max(1.0),
        min_layer_time_s: est_min_layer_time_s
            .is_finite()
            .then_some(est_min_layer_time_s),
        max_overhang_deg,
        has_long_bridge,
        structural_load_bearing: true,
        part_min_x_mm: min_part_x_mm.is_finite().then_some(min_part_x_mm),
        right_airflow_occluded,
        bed_width_mm: opts.bed_width_mm,
        max_chamber_temp_c: hw.printer.max_chamber_temp_c,
        airduct_architecture: hw.printer.airduct_architecture,
        has_right_filtration_mode: hw.printer.has_right_filtration_mode,
        has_aux_fan: hw.printer.has_aux_fan,
        supports_left_aux_fan: hw.printer.supports_left_aux_fan,
        left_aux_fan_installed: hw.left_aux_fan_installed,
        external_exhaust_installed: hw.external_exhaust_kit,
        ventobox_replaces_left_aux: hw.ventobox_replaces_left_aux,
        enclosure_state: &hw.enclosure_state,
        ambient: Some(&ambient),
    })?;

    // Refresh per-part warping safety factor if final airflow adjusted aux/exhaust fan speeds
    if (final_airflow.slicer_additional_cooling_fan_speed_pct - aux_fan).abs() > 0.5
        || (final_airflow.exhaust_fan_pct - exhaust_fan).abs() > 0.5
    {
        for rp in &mut raw_parts {
            let fp_diag = rp.analysis.dims_mm[0]
                .hypot(rp.analysis.dims_mm[1])
                .max(1.0);
            if let Ok(wr) = solve_warping_risk_budget(
                &mat_key,
                &bed_type,
                fp_diag,
                rp.analysis.dims_mm[2],
                2.0,
                wall_loops,
                infill_frac,
                final_airflow.slicer_additional_cooling_fan_speed_pct,
                final_airflow.exhaust_fan_pct,
                Some(bed_temp_c),
                Some(bed_temp_c),
                &rp.analysis.recommended_brim,
                rp.analysis.recommended_brim_width_mm,
                0.10,
                Some(&ambient),
            ) {
                rp.analysis.warping_sf = (wr.safety_factor * 100.0).round() / 100.0;
            }
        }
    }

    // Re-evaluate interlayer adhesion with the final solved auxiliary fan speed
    let mut final_ila_p = InterlayerAdhesionWindowParams::default_for(&mat_key);
    final_ila_p.nozzle_temp_c = Some(nozzle_temp_c);
    final_ila_p.bed_temp_c = Some(bed_temp_c);
    final_ila_p.bed_type = &bed_type;
    final_ila_p.layer_height_mm = lh;
    final_ila_p.nozzle_diameter_mm = noz;
    final_ila_p.line_width_mm = spd_p.outer_wall_line_width_mm;
    final_ila_p.fan_min_pct = Some(final_airflow.part_fan_min_pct);
    final_ila_p.fan_max_pct = Some(final_airflow.part_fan_max_pct);
    final_ila_p.aux_fan_pct = final_airflow.slicer_additional_cooling_fan_speed_pct;
    final_ila_p.wall_loops = wall_loops;
    final_ila_p.infill_pattern = &opts.infill_pattern;
    final_ila_p.infill_density = infill_frac;
    final_ila_p.ambient = Some(&ambient);
    let ila_rep = solve_interlayer_adhesion_window(&final_ila_p).unwrap_or(ila_rep);

    let mut plate_titles = opts.plate_titles.clone();
    for rp in &raw_parts {
        plate_titles
            .entry(rp.analysis.plate_id)
            .or_insert_with(|| format!("Plate {}", rp.analysis.plate_id));
    }

    let any_need_support = raw_parts.iter().any(|p| p.analysis.recommended_support);
    let enable_support = opts
        .force_support
        .unwrap_or(opts.auto_support && any_need_support);
    let unique_extruders: std::collections::BTreeSet<usize> =
        raw_parts.iter().map(|p| p.analysis.extruder).collect();
    let enable_prime_tower = unique_extruders.len() > 1;

    let proc_tag = sanitize_bambu_name(&opts.project_tag, "m3f");
    let short_proc_tag: String = proc_tag.chars().take(10).collect();
    let proc_preset_name = truncate_preset_name(
        &format!("{short_proc_tag}-{}", fil_type.to_ascii_lowercase()),
        MAX_PROCESS_PRESET_NAME_CHARS,
        MAX_PROCESS_PRESET_DISPLAY_COLS,
    );

    let mut warnings = hw_compat.warnings;
    warnings.extend(final_airflow.warnings.iter().cloned());
    for rp in &raw_parts {
        if !rp.analysis.is_manifold_oriented {
            warnings.push(format!(
                "part '{}' is not a closed oriented manifold; Shapr3D/strict mode may warn or reject",
                rp.analysis.name
            ));
        }
    }

    let close_fan_layers = (srf_rep.close_fan_first_layers.max(1) as usize)
        .max(ila_rep.no_cooling_first_layers)
        .max(final_airflow.close_fan_first_layers);
    let full_fan_layer = (srf_rep.full_fan_speed_layer.max(1) as usize)
        .max(close_fan_layers + 1)
        .max(final_airflow.full_fan_speed_layer);
    let close_aux_fan_layers = close_fan_layers.max(final_airflow.close_aux_fan_first_layers);
    let aux_fan_full_layer = full_fan_layer.max(final_airflow.aux_fan_full_speed_layer);
    let fan_cooling_layer_time_s = if fil_type.contains("PETG") { 15 } else { 12 };
    let bm_opt = crate::physics::materials::lookup_benchmark_defaults(&fil_type);
    let pa_k = if let Some(bm) = bm_opt {
        bm.pressure_advance_k
    } else if mat_prof.is_elastomer {
        // Must stay inside PA_K_WINDOW_ELASTOMER [0.040, 0.160] so generated TPU 3MFs pass PA-01.
        0.060
    } else if mat_key == "bambu_petg_cf" {
        0.027
    } else if mat_key == "polymaker_petg" {
        0.032
    } else {
        0.020
    };
    let shrink_xy = if let Some(bm) = bm_opt {
        if (bm.shrink_xy_pct - 100.0).abs() < 1e-6 {
            "100%".to_string()
        } else {
            format!("{:.1}%", bm.shrink_xy_pct)
        }
    } else {
        match fil_type.as_str() {
            "PETG-CF" => "99.7%".to_string(),
            "PLA-CF" => "99.8%".to_string(),
            "ABS" | "ASA" => "99.5%".to_string(),
            "PC" => "99.4%".to_string(),
            "PA" | "PA-CF" | "PA6-CF" | "PPA-CF" => "99.6%".to_string(),
            _ => "100%".to_string(),
        }
    };

    let filament = DerivedFilamentPlan {
        slot_index: 1,
        preset_name: fil_preset_name,
        inherits: fil_inherits,
        material_type: fil_type,
        material_key: mat_key,
        vendor: fil_vendor,
        filament_id: fil_id,
        color_hex: fil_color,
        nozzle_temp_c,
        nozzle_temp_initial_c: nozzle_temp_c,
        nozzle_temp_min_c: mat_prof.temp_window_c.0,
        nozzle_temp_max_c: mat_prof
            .temp_window_c
            .1
            .min(hw_compat.effective_max_nozzle_temp_c),
        bed_temp_c,
        flow_ratio,
        max_volumetric_speed_mm3s: (mvs * 10.0).round() / 10.0,
        fan_min_pct: final_airflow.part_fan_min_pct.round(),
        fan_max_pct: final_airflow.part_fan_max_pct.round(),
        overhang_fan_pct: overhang_fan.max(final_airflow.overhang_fan_pct).round(),
        overhang_fan_threshold,
        aux_fan_pct: final_airflow.slicer_additional_cooling_fan_speed_pct,
        first_x_layer_fan_speed_pct: final_airflow.slicer_first_x_layer_fan_speed_pct,
        exhaust_fan_pct: final_airflow.exhaust_fan_pct,
        complete_print_exhaust_fan_pct: final_airflow.complete_print_exhaust_fan_pct,
        activate_air_filtration: final_airflow.activate_air_filtration,
        temperature_vitrification_c: final_airflow.temperature_vitrification_c,
        chamber_temperature_target_c: final_airflow.chamber_temperature_target_c,
        close_aux_fan_first_layers: close_aux_fan_layers,
        aux_fan_full_speed_layer: aux_fan_full_layer,
        requires_hardened_nozzle: mat_prof.fiber_volume_fraction > 0.0,
        no_cooling_first_layers: close_fan_layers,
        full_fan_speed_layer: full_fan_layer,
        fan_cooling_layer_time_s,
        slow_down_layer_time_s: 6,
        slow_down_min_speed_mm_s: 10.0,
        retraction_length_mm: (ast_rep.recommended_retraction_length_mm * 100.0).round() / 100.0,
        retraction_speed_mm_s: ast_rep.recommended_retraction_speed_mm_s.round(),
        deretraction_speed_mm_s: {
            let r_spd = ast_rep.recommended_retraction_speed_mm_s.round();
            let lo = 25.0_f64.min(r_spd);
            (r_spd - 5.0).clamp(lo, r_spd)
        },
        z_hop_mm: (ast_rep.recommended_z_hop_mm * 100.0).round() / 100.0,
        z_hop_type: ast_rep.recommended_z_hop_type.clone(),
        pressure_advance_k: pa_k,
        scarf_seam_type: seam_rep.seam_slope_type.clone(),
        scarf_length_mm: seam_rep.scarf_length_mm,
        scarf_gap_pct: if mat_prof.fiber_volume_fraction > 0.0 {
            seam_rep.scarf_gap_pct.min(10)
        } else {
            seam_rep.scarf_gap_pct
        },
        scarf_height_pct: seam_rep.scarf_start_height_pct,
        shrink_xy_pct: shrink_xy,
    };

    let proc_inherits = if hw.printer.vendor.eq_ignore_ascii_case("Bambu Lab") {
        format!("{lh:.2}mm Standard @BBL {}", hw.printer.bambu_preset_tag)
    } else {
        format!("{lh:.2}mm Standard @{}", hw.printer.bambu_preset_tag)
    };
    let min_vlh_lh_across_parts = raw_parts
        .iter()
        .flat_map(|rp| rp.custom_layer_ranges.iter())
        .filter_map(|r| {
            r.options
                .get("layer_height")
                .and_then(|s| s.parse::<f64>().ok())
        })
        .filter(|&h| h > 0.0)
        .fold(lh, f64::min);
    let eff_overlap_pct = if min_vlh_lh_across_parts < lh - 0.004
        && let Ok(vlh_buildup) = solve_anti_buildup_process_budget(
            &filament.material_key,
            noz,
            lh,
            Some(min_vlh_lh_across_parts),
            wall_loops,
            Some(flow_ratio),
            0.65,
            None,
            &bed_type,
            Some(&ambient),
        ) {
        buildup_rep
            .recommended_infill_wall_overlap_pct
            .min(vlh_buildup.recommended_infill_wall_overlap_pct)
    } else {
        buildup_rep.recommended_infill_wall_overlap_pct
    };

    let shell_layers = ((0.80 / lh).ceil() as usize).max(5);
    let process = DerivedProcessPlan {
        preset_name: proc_preset_name,
        inherits: proc_inherits,
        bed_type: hw.plate.bambu_bed_type.clone(),
        nozzle_diameter_mm: noz,
        layer_height_mm: lh,
        initial_layer_height_mm: init_lh,
        wall_loops,
        top_shell_layers: shell_layers,
        bottom_shell_layers: shell_layers,
        wall_generator: "arachne".into(),
        wall_sequence: "inner-outer-inner wall".into(),
        outer_wall_line_width_mm: outer_wall_w,
        inner_wall_line_width_mm: buildup_rep.recommended_inner_wall_line_width_mm,
        internal_solid_line_width_mm: buildup_rep.recommended_internal_solid_infill_line_width_mm,
        sparse_infill_line_width_mm: buildup_rep.recommended_sparse_infill_line_width_mm,
        top_surface_line_width_mm: top_surface_w,
        initial_layer_line_width_mm: init_layer_w,
        bridge_line_width_mm: bridge_line_w,
        support_line_width_mm: support_line_w,
        initial_layer_flow_ratio: (eff_ilf_k * 1000.0).round() / 1000.0,
        top_solid_infill_flow_ratio: (buildup_rep.recommended_top_solid_infill_flow_ratio * 1000.0)
            .round()
            / 1000.0,
        infill_wall_overlap_pct: eff_overlap_pct,
        sparse_infill_pattern: opts.infill_pattern.clone(),
        sparse_infill_density_pct: infill_pct,
        top_surface_pattern: "monotonic".into(),
        bottom_surface_pattern: "monotonic".into(),
        enable_support,
        support_type: "normal(auto)".into(),
        enable_prime_tower,
        brim_type: "no_brim".into(),
        outer_wall_speed_mm_s: spd_rep.outer_wall_speed_mm_s.floor(),
        inner_wall_speed_mm_s: spd_rep.inner_wall_speed_mm_s.floor(),
        sparse_infill_speed_mm_s: spd_rep.sparse_infill_speed_mm_s.floor(),
        internal_solid_infill_speed_mm_s: spd_rep.internal_solid_infill_speed_mm_s.floor(),
        top_surface_speed_mm_s: spd_rep.top_surface_speed_mm_s.floor(),
        gap_infill_speed_mm_s: spd_rep.gap_infill_speed_mm_s.floor(),
        initial_layer_speed_mm_s: spd_rep.initial_layer_speed_mm_s.floor(),
        initial_layer_infill_speed_mm_s: spd_rep
            .initial_layer_infill_speed_mm_s
            .min(srf_rep.initial_layer_infill_speed_max_mm_s)
            .min(
                btm_rep
                    .as_ref()
                    .map_or(35.0, |b| b.recommended_initial_layer_infill_speed_mm_s),
            )
            .floor(),
        bridge_speed_mm_s: spd_rep.bridge_speed_mm_s.floor(),
        bridge_flow: (bridge_flow * 1000.0).round() / 1000.0,
        overhang_1_4_speed_mm_s: spd_rep.overhang_1_4_speed_mm_s.floor(),
        overhang_2_4_speed_mm_s: spd_rep.overhang_2_4_speed_mm_s.floor(),
        overhang_3_4_speed_mm_s: spd_rep.overhang_3_4_speed_mm_s.floor(),
        overhang_4_4_speed_mm_s: spd_rep.overhang_4_4_speed_mm_s.floor(),
        travel_speed_mm_s: spd_rep
            .travel_speed_mm_s
            .min(hw.printer.max_toolhead_speed_mm_s)
            .round(),
        default_accel_mm_s2: spd_rep.default_accel_mm_s2.min(max_printer_accel).round(),
        outer_wall_accel_mm_s2: spd_rep
            .outer_wall_accel_mm_s2
            .min(max_printer_accel)
            .round(),
        inner_wall_accel_mm_s2: spd_rep
            .inner_wall_accel_mm_s2
            .min(max_printer_accel)
            .round(),
        initial_layer_accel_mm_s2: spd_rep
            .initial_layer_accel_mm_s2
            .min(srf_rep.initial_layer_accel_max_mm_s2)
            .min(max_printer_accel)
            .round(),
        top_surface_accel_mm_s2: spd_rep
            .top_surface_accel_mm_s2
            .min(srf_rep.top_surface_accel_max_mm_s2)
            .min(max_printer_accel)
            .round(),
        travel_accel_mm_s2: spd_rep.travel_accel_mm_s2.min(max_printer_accel).round(),
        elefant_foot_compensation_mm: 0.0,
        reduce_infill_retraction_mode: buildup_rep.reduce_infill_retraction_mode.clone(),
        seam_slope_type: seam_rep.seam_slope_type.clone(),
        seam_slope_steps: seam_rep.seam_slope_steps,
        seam_slope_gap_pct: filament.scarf_gap_pct,
        seam_slope_start_height_pct: seam_rep.scarf_start_height_pct,
        seam_slope_min_length_mm: seam_rep.seam_slope_min_length_mm,
        scarf_angle_threshold_deg: seam_rep.scarf_angle_threshold_deg,
        wipe_distance_mm: (seam_rep.wipe_distance_mm * 100.0).round() / 100.0,
        retract_before_wipe_pct: seam_rep.retract_before_wipe_pct,
        max_travel_detour_mm: ast_rep.recommended_detour_mm.round(),
        ironing_type: srf_rep.ironing_type.clone(),
        ironing_pattern: srf_rep.ironing_pattern.clone(),
        ironing_direction_deg: srf_rep.ironing_direction_deg,
        ironing_flow_pct: srf_rep.ironing_flow_pct,
        ironing_speed_mm_s: srf_rep.ironing_speed_mm_s.round(),
        ironing_spacing_mm: (srf_rep.ironing_spacing_mm * 1000.0).round() / 1000.0,
        ironing_inset_mm: (srf_rep.ironing_inset_mm * 1000.0).round() / 1000.0,
        eta_ila_as_printed: (ila_rep.eta_ila_as_printed * 1000.0).round() / 1000.0,
    };

    let parts = raw_parts
        .into_iter()
        .map(|rp| PreparedPart {
            analysis: rp.analysis,
            centered_mesh: rp.centered_mesh,
            half_z_mm: rp.half_z_mm,
            extra_meta: rp.extra_meta,
            bridge_seal_bands: rp.bridge_seal_bands,
            custom_layer_ranges: rp.custom_layer_ranges,
            lhp_knots: rp.lhp_knots,
        })
        .collect();

    Ok(BuildPlan {
        title: sanitize_bambu_name(&opts.title, "m3f-build"),
        hardware: opts.hardware.clone(),
        bed_width_mm: opts.bed_width_mm,
        bed_depth_mm: opts.bed_depth_mm,
        plate_titles,
        filament,
        process,
        airflow: final_airflow,
        parts,
        warnings,
    })
}
