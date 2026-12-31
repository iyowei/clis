use serde::{Deserialize, Serialize};

use crate::physics::ambient::{
    AmbientEnvironment, NOMINAL_AMBIENT_RH_PCT, NOMINAL_AMBIENT_TEMP_C, resolve_ambient_state,
    solve_ambient_process_adjustments,
};
use crate::physics::materials::{
    MetalStickiness, calc_rounded_rect_spacing, calc_safe_thin_layer_wall_width,
    classify_material_metal_stickiness, get_build_plate_profile, get_material_profile,
    lookup_benchmark_defaults,
};
use crate::physics::thermal_bridge::calc_thermal_coupling;
use crate::physics::{
    GAS_CONSTANT_R, INITIAL_LAYER_FLOW_MIN, INITIAL_LAYER_WETTING_FRACTION,
    MIN_FULL_WIDTH_INNER_WALL_LAYER_H_MM, ONE_MINUS_PI_OVER_4, SCARF_CF_FIBER_DIAMETER_MM,
    SCARF_CF_SCRAPE_FACTOR_K, SCARF_ELASTOMER_SCRAPE_STEP_MAX_MM, SCARF_ELASTOMER_WELD_RETENTION,
    SCARF_NEAT_SCRAPE_STEP_MAX_MM, SCARF_NOZZLE_FLAT_WIDTH_04MM_MM,
    SCARF_START_HEIGHT_BASE_ELASTOMER, SCARF_START_HEIGHT_BASE_RIGID,
    SEAM_RETRACT_BEFORE_WIPE_RANGE_PCT, SEAM_SCARF_ANGLE_THRESHOLD_DEFAULT_DEG,
    SEAM_SCARF_LENGTH_RANGE_MM, SEAM_SCARF_MIN_STEP_LENGTH_MM, SEAM_SCARF_MIN_STEPS,
    TEMP_NOZZLE_STICK_WARN_C, THIN_LAYER_ASPECT_TRIGGER_W_H, THIN_LAYER_SAFE_ASPECT_W_H,
    VLH_SCARF_MIN_CLEARANCE_CF_UM, require_finite, round_n,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InitialLayerFlowReport {
    pub material_id: String,
    pub bed_type: String,
    pub nozzle_diameter_mm: f64,
    pub initial_layer_line_width_mm: f64,
    pub initial_layer_height_mm: f64,
    pub initial_layer_spacing_mm: f64,
    pub initial_layer_speed_mm_s: f64,
    pub steady_line_width_mm: f64,
    pub steady_layer_height_mm: f64,
    pub steady_speed_mm_s: f64,
    pub nozzle_temp_c: f64,
    pub initial_layer_temp_c: f64,
    pub filament_flow_ratio: f64,
    pub max_volumetric_speed_mm3s: f64,
    pub h_bed_eff_mm: f64,
    pub f_geo: f64,
    pub f_plate: f64,
    pub f_therm: f64,
    pub f_shear: f64,
    pub f_swell: f64,
    pub k_raw: f64,
    pub k_min: f64,
    pub k_plow_cap: f64,
    pub k_final: f64,
    pub clamped_by_plow_cap: bool,
    pub effective_first_layer_flow: f64,
    pub aspect_ratio_w_h: f64,
    pub plow_risk: bool,
    pub thermal_window_status: String,
    pub ambient_notes: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct InitialLayerFlowParams<'a> {
    pub material_id: &'a str,
    pub bed_type: &'a str,
    pub nozzle_diameter_mm: f64,
    pub initial_layer_line_width_mm: f64,
    pub initial_layer_height_mm: f64,
    pub initial_layer_speed_mm_s: f64,
    pub steady_line_width_mm: f64,
    pub steady_layer_height_mm: f64,
    pub steady_speed_mm_s: f64,
    pub nozzle_temp_c: Option<f64>,
    pub initial_layer_temp_c: Option<f64>,
    pub filament_flow_ratio: Option<f64>,
    pub max_volumetric_speed_mm3s: Option<f64>,
    pub bed_rz_mm: Option<f64>,
    pub abl_flatness_mm: Option<f64>,
    pub machine_z_trim_mm: Option<f64>,
    pub user_z_offset_mm: f64,
    pub ambient: Option<&'a AmbientEnvironment>,
}

impl<'a> InitialLayerFlowParams<'a> {
    pub fn defaults_for(material_id: &'a str, bed_type: &'a str) -> Self {
        Self {
            material_id,
            bed_type,
            nozzle_diameter_mm: 0.40,
            initial_layer_line_width_mm: 0.50,
            initial_layer_height_mm: 0.20,
            initial_layer_speed_mm_s: 30.0,
            steady_line_width_mm: 0.45,
            steady_layer_height_mm: 0.20,
            steady_speed_mm_s: 100.0,
            nozzle_temp_c: None,
            initial_layer_temp_c: None,
            filament_flow_ratio: None,
            max_volumetric_speed_mm3s: None,
            bed_rz_mm: None,
            abl_flatness_mm: None,
            machine_z_trim_mm: None,
            user_z_offset_mm: 0.0,
            ambient: None,
        }
    }
}

pub fn solve_initial_layer_flow(
    p: &InitialLayerFlowParams<'_>,
) -> Result<InitialLayerFlowReport, String> {
    let mat = get_material_profile(p.material_id)?;
    let plate = get_build_plate_profile(p.bed_type)?;
    let bench = lookup_benchmark_defaults(&mat.material_id);

    let dn = require_finite("nozzle_diameter_mm", p.nozzle_diameter_mm)?;
    let w1 = require_finite("initial_layer_line_width_mm", p.initial_layer_line_width_mm)?;
    let h1 = require_finite("initial_layer_height_mm", p.initial_layer_height_mm)?;
    let v1 = require_finite("initial_layer_speed_mm_s", p.initial_layer_speed_mm_s)?;
    let wss = require_finite("steady_line_width_mm", p.steady_line_width_mm)?;
    let hss = require_finite("steady_layer_height_mm", p.steady_layer_height_mm)?;
    let vss = require_finite("steady_speed_mm_s", p.steady_speed_mm_s)?;
    let dz_user = require_finite("user_z_offset_mm", p.user_z_offset_mm)?;

    let t_ss_default = bench.map_or(mat.recommended_temp_c, |b| b.nozzle_temp_c);
    let t_ss = match p.nozzle_temp_c {
        Some(v) => require_finite("nozzle_temp_c", v)?,
        None => t_ss_default,
    };
    let t_1 = match p.initial_layer_temp_c {
        Some(v) => require_finite("initial_layer_temp_c", v)?,
        None => t_ss,
    };

    let f_cal = match p.filament_flow_ratio {
        Some(v) => require_finite("filament_flow_ratio", v)?,
        None => {
            if let Some(b) = bench {
                b.flow_ratio
            } else if mat.material_id == "PLA" {
                0.98
            } else {
                1.00
            }
        }
    };
    let mvs = match p.max_volumetric_speed_mm3s {
        Some(v) => require_finite("max_volumetric_speed_mm3s", v)?,
        None => bench.map_or(mat.max_volumetric_speed_04mm, |b| {
            b.max_volumetric_speed_mm3s
        }),
    };
    let rz = match p.bed_rz_mm {
        Some(v) => require_finite("bed_rz_mm", v)?,
        None => plate.rz_mm,
    };
    let z_flat = match p.abl_flatness_mm {
        Some(v) => require_finite("abl_flatness_mm", v)?,
        None => plate.abl_flatness_mm,
    };
    let z_trim = match p.machine_z_trim_mm {
        Some(v) => require_finite("machine_z_trim_mm", v)?,
        None => plate.p2s_z_trim_mm,
    };

    if dn <= 0.0 {
        return Err(format!("nozzle_diameter_mm 必须 > 0, 收到 {dn}"));
    }
    if h1 < 0.05 - 1e-9 || h1 > 0.85 * dn + 1e-9 {
        return Err(format!(
            "initial_layer_height_mm={h1} 越出合法物理域 [0.05, {:.3}] mm",
            0.85 * dn
        ));
    }
    if w1 <= h1 {
        return Err(format!(
            "initial_layer_line_width_mm={w1} 必须严格大于 initial_layer_height_mm={h1}"
        ));
    }
    if w1 < 0.75 * dn - 1e-9 || w1 > 2.5 * dn + 1e-9 {
        return Err(format!(
            "initial_layer_line_width_mm={w1} 越出合法物理域 [{:.3}, {:.3}] mm",
            0.75 * dn,
            2.5 * dn
        ));
    }
    if hss <= 0.0 || wss <= hss {
        return Err(format!("稳态线宽 ({wss}) 必须 > 稳态层高 ({hss}) > 0"));
    }
    if v1 <= 0.0 || vss <= 0.0 {
        return Err(format!("首层速度 ({v1}) 与稳态速度 ({vss}) 均必须 > 0"));
    }
    if !(150.0..=350.0).contains(&t_1) || !(150.0..=350.0).contains(&t_ss) {
        return Err(format!(
            "温度越出合法物理域 [150, 350]°C: T_1={t_1}, T_ss={t_ss}"
        ));
    }
    if f_cal <= 0.0 || mvs <= 0.0 {
        return Err(format!(
            "filament_flow_ratio ({f_cal}) 与 max_volumetric_speed_mm3s ({mvs}) 必须 > 0"
        ));
    }
    if rz < 0.0 || rz >= h1 {
        return Err(format!("bed_rz_mm={rz} 必须满足 0 <= Rz < H_1 ({h1})"));
    }
    if z_flat < 0.0 || z_flat >= h1 {
        return Err(format!(
            "abl_flatness_mm={z_flat} 必须满足 0 <= abl_flatness_mm < H_1 ({h1})"
        ));
    }

    let s1 = calc_rounded_rect_spacing(w1, h1)?;
    let s_ss = calc_rounded_rect_spacing(wss, hss)?;
    let phi_cusp_bot = (h1 * ONE_MINUS_PI_OVER_4) / (2.0 * s1);
    let f_geo = 1.0 + INITIAL_LAYER_WETTING_FRACTION * phi_cusp_bot;

    let h_bed_eff = 0.5 * rz + z_flat + z_trim + dz_user;
    let f_plate = (1.0 + h_bed_eff / h1).max(0.90);

    let f_therm = if (t_1 - t_ss).abs() <= 1e-12 {
        1.0
    } else {
        let num_t = (1.0 + mat.melt_alpha_v_per_k * (t_ss - mat.ref_temp_c)).max(0.75);
        let den_t = (1.0 + mat.melt_alpha_v_per_k * (t_1 - mat.ref_temp_c)).max(0.75);
        num_t / den_t
    };

    let q1 = v1 * s1 * h1;
    let q_ss = vss * s_ss * hss;
    let u1 = (q1 / mvs).clamp(0.02, 1.2);
    let u_ss = (q_ss / mvs).clamp(0.02, 1.2);
    let n_pow = mat.power_law_n;
    let beta = mat.extruder_slip_at_mvs;
    let eta_1 = 1.0 - beta * u1.powf(n_pow);
    let eta_ss = 1.0 - beta * u_ss.powf(n_pow);
    let f_shear = eta_ss / eta_1;

    let ref_k = mat.ref_temp_c + 273.15;
    let b_visco = |temp_c: f64, u_load: f64| -> f64 {
        let tk = (temp_c + 273.15).max(350.0);
        let a_t = ((mat.activation_energy_j_mol / GAS_CONSTANT_R) * (1.0 / tk - 1.0 / ref_k))
            .exp()
            .clamp(0.25, 3.0);
        let sr = mat.ref_recoverable_strain * a_t * u_load.powf(n_pow);
        (1.0 + 0.25 * sr * sr).powf(1.0 / 6.0)
    };
    let b_ss = b_visco(t_ss, u_ss);
    let b_1 = b_visco(t_1, u1);
    let fiber_factor =
        1.0 + 2.5 * mat.fiber_volume_fraction * INITIAL_LAYER_WETTING_FRACTION * phi_cusp_bot;
    let f_swell = (b_ss / b_1) * fiber_factor;

    let base_cap = if mat.metal_stickiness == MetalStickiness::High {
        if mat.is_elastomer { 1.030 } else { 1.040 }
    } else {
        1.065
    };
    let mut k_plow_cap = base_cap + plate.textured_cap_bonus;

    let aspect = w1 / h1;
    let mut plow_risk = false;
    if aspect > 3.0 + 1e-9 {
        k_plow_cap = (k_plow_cap - 0.015 * (aspect - 3.0)).max(1.005);
        plow_risk = true;
    }

    let (t_min, t_max) = mat.temp_window_c;
    let mut t_window = if t_1 < t_min {
        "COLD"
    } else if t_1 <= t_max {
        "GOLDEN"
    } else {
        "WARM_RISK"
    };
    if mat.material_id.contains("PETG") && t_1 >= TEMP_NOZZLE_STICK_WARN_C - 1e-9 {
        k_plow_cap = (k_plow_cap - 0.010).max(1.005);
        t_window = "WARM_RISK";
    }

    let mut amb_notes = Vec::new();
    if let Some(amb) = p.ambient {
        let amb_adj = solve_ambient_process_adjustments(
            &mat.material_id,
            Some(amb),
            None,
            None,
            true,
            18.0,
            "unknown",
            70.0,
            8.0,
        )?;
        if amb_adj.ilf_cap_tighten > 0.0 {
            k_plow_cap = (k_plow_cap - amb_adj.ilf_cap_tighten).max(1.005);
            amb_notes.push(format!(
                "ambient_tighten: T_ch={:.1}°C, ξ_moist={:.2} -> k_plow_cap 收紧 -{:.3}",
                amb_adj.resolved.t_chamber_c, amb_adj.xi_moist, amb_adj.ilf_cap_tighten
            ));
        }
        amb_notes.extend(amb_adj.warnings);
    }

    let k_raw = f_geo * f_plate * f_therm * f_shear * f_swell;
    let k_clamped = k_raw.clamp(INITIAL_LAYER_FLOW_MIN, k_plow_cap);
    let k_final = round_n(k_clamped, 3);
    let clamped_by_cap = k_raw > k_plow_cap + 1e-9;
    let eff_first_layer = round_n(f_cal * k_final, 4);

    Ok(InitialLayerFlowReport {
        material_id: mat.material_id,
        bed_type: plate.plate_id.to_string(),
        nozzle_diameter_mm: dn,
        initial_layer_line_width_mm: w1,
        initial_layer_height_mm: h1,
        initial_layer_spacing_mm: round_n(s1, 6),
        initial_layer_speed_mm_s: v1,
        steady_line_width_mm: wss,
        steady_layer_height_mm: hss,
        steady_speed_mm_s: vss,
        nozzle_temp_c: t_ss,
        initial_layer_temp_c: t_1,
        filament_flow_ratio: f_cal,
        max_volumetric_speed_mm3s: mvs,
        h_bed_eff_mm: round_n(h_bed_eff, 6),
        f_geo: round_n(f_geo, 6),
        f_plate: round_n(f_plate, 6),
        f_therm: round_n(f_therm, 6),
        f_shear: round_n(f_shear, 6),
        f_swell: round_n(f_swell, 6),
        k_raw: round_n(k_raw, 6),
        k_min: INITIAL_LAYER_FLOW_MIN,
        k_plow_cap: round_n(k_plow_cap, 4),
        k_final,
        clamped_by_plow_cap: clamped_by_cap,
        effective_first_layer_flow: eff_first_layer,
        aspect_ratio_w_h: round_n(aspect, 4),
        plow_risk,
        thermal_window_status: t_window.to_string(),
        ambient_notes: amb_notes,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DecisionNode {
    pub node_id: String,
    pub condition: String,
    pub branch_taken: String,
    pub parameter: String,
    pub value: serde_json::Value,
    pub rationale: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AntiBuildupProcessBudget {
    pub material_id: String,
    pub metal_stickiness: String,
    pub is_fiber_reinforced: bool,
    pub nozzle_diameter_mm: f64,
    pub nominal_layer_height_mm: f64,
    pub min_layer_height_mm: f64,
    pub has_thin_vlh: bool,
    pub wall_loops: usize,
    pub reduce_infill_retraction_mode: String,
    pub allowed_retraction_modes: Vec<String>,
    pub recommended_infill_wall_overlap_pct: i32,
    pub max_infill_wall_overlap_pct: i32,
    pub overlap_penetration_mm: f64,
    pub max_overlap_penetration_mm: f64,
    pub recommended_inner_wall_line_width_mm: f64,
    pub max_inner_wall_line_width_mm: f64,
    pub thin_layer_inner_wall_line_width_mm: f64,
    pub recommended_sparse_infill_line_width_mm: f64,
    pub max_sparse_infill_line_width_mm: f64,
    pub thin_layer_sparse_infill_line_width_mm: f64,
    pub recommended_internal_solid_infill_line_width_mm: f64,
    pub max_internal_solid_infill_line_width_mm: f64,
    pub thin_layer_internal_solid_infill_line_width_mm: f64,
    pub min_filament_flow_ratio: f64,
    pub max_filament_flow_ratio: f64,
    pub min_top_surface_effective_flow: f64,
    pub max_top_surface_effective_flow: f64,
    pub recommended_top_solid_infill_flow_ratio: f64,
    pub max_initial_layer_flow_ratio: f64,
    pub decision_tree: Vec<DecisionNode>,
}

#[allow(clippy::too_many_arguments)]
pub fn solve_anti_buildup_process_budget(
    material_id: &str,
    nozzle_diameter_mm: f64,
    nominal_layer_height_mm: f64,
    min_layer_height_mm: Option<f64>,
    wall_loops: usize,
    filament_flow_ratio: Option<f64>,
    min_inner_wall_weld_ratio: f64,
    metal_stickiness_override: Option<MetalStickiness>,
    bed_type: &str,
    ambient: Option<&AmbientEnvironment>,
) -> Result<AntiBuildupProcessBudget, String> {
    let dn = require_finite("nozzle_diameter_mm", nozzle_diameter_mm)?;
    let h_nom = require_finite("nominal_layer_height_mm", nominal_layer_height_mm)?;
    if dn <= 0.0 || h_nom <= 0.0 {
        return Err("nozzle_diameter_mm 与 nominal_layer_height_mm 必须 > 0".into());
    }
    let h_min = match min_layer_height_mm {
        Some(v) => {
            let fv = require_finite("min_layer_height_mm", v)?;
            if fv <= 0.0 || fv > h_nom + 1e-9 {
                return Err(format!(
                    "min_layer_height_mm={fv} 必须满足 0 < min_layer_height_mm <= nominal_layer_height_mm ({h_nom})"
                ));
            }
            fv
        }
        None => h_nom,
    };
    if wall_loops < 1 {
        return Err(format!("wall_loops 必须 >= 1, 收到 {wall_loops}"));
    }
    let fr_val = match filament_flow_ratio {
        Some(v) => {
            let fv = require_finite("filament_flow_ratio", v)?;
            if fv <= 0.0 {
                return Err(format!("filament_flow_ratio 必须 > 0, 收到 {fv}"));
            }
            Some(fv)
        }
        None => None,
    };
    let min_weld = require_finite("min_inner_wall_weld_ratio", min_inner_wall_weld_ratio)?;
    if !(0.0..0.95).contains(&min_weld) {
        return Err(format!(
            "min_inner_wall_weld_ratio 必须在 [0, 0.95) 内, 收到 {min_weld}"
        ));
    }

    let plate = get_build_plate_profile(bed_type)?;
    let mat_raw = material_id.trim().to_ascii_uppercase();
    let mat_prof = get_material_profile(material_id).ok();
    let is_cf = if let Some(ref mp) = mat_prof {
        let cu = mp.material_id.to_ascii_uppercase();
        mp.fiber_volume_fraction > 0.0 || cu.contains("-CF") || cu.contains("-GF")
    } else {
        mat_raw
            .split(|c: char| !c.is_ascii_alphanumeric())
            .any(|t| t == "CF" || t == "GF")
    };

    let mut nodes = Vec::new();
    let stickiness = if let Some(ov) = metal_stickiness_override {
        nodes.push(DecisionNode {
            node_id: "D1_METAL_STICKINESS".into(),
            condition: "explicit metal_stickiness override provided".into(),
            branch_taken: format!("override:{}", ov.as_str()),
            parameter: "metal_stickiness".into(),
            value: serde_json::json!(ov.as_str()),
            rationale: format!("显式指定材质金属粘性等级为 {}", ov.as_str()),
        });
        ov
    } else {
        let s = mat_prof.as_ref().map_or_else(
            || classify_material_metal_stickiness(&mat_raw),
            |p| p.metal_stickiness,
        );
        let known = mat_prof.is_some();
        nodes.push(DecisionNode {
            node_id: "D1_METAL_STICKINESS".into(),
            condition: format!(
                "material={} (known={known})",
                if mat_raw.is_empty() {
                    "UNKNOWN"
                } else {
                    &mat_raw
                }
            ),
            branch_taken: if known {
                format!("classified:{}", s.as_str())
            } else {
                "unknown_fail_closed:High".into()
            },
            parameter: "metal_stickiness".into(),
            value: serde_json::json!(s.as_str()),
            rationale: format!("映射 {mat_raw} -> {} (is_cf={is_cf})", s.as_str()),
        });
        s
    };

    let (ret_mode, allowed_ret_modes) = match stickiness {
        MetalStickiness::High | MetalStickiness::Medium => {
            ("Disabled".to_string(), vec!["Disabled".to_string()])
        }
        MetalStickiness::Low => (
            "Auto".to_string(),
            vec!["Disabled".to_string(), "Auto".to_string()],
        ),
    };
    nodes.push(DecisionNode {
        node_id: "D2_INFILL_RETRACTION_MODE".into(),
        condition: format!("metal_stickiness={}", stickiness.as_str()),
        branch_taken: if stickiness == MetalStickiness::Low {
            "low_stickiness_allow_auto".into()
        } else {
            "sticky_force_disabled".into()
        },
        parameter: "reduce_infill_retraction_mode".into(),
        value: serde_json::json!(&ret_mode),
        rationale: "高/中金属粘性料强制 Disabled".into(),
    });

    let has_thin_vlh = h_min <= 0.14 + 1e-9;
    let dense_walls = wall_loops >= 6;
    let (ov_base, ov_floor, mut ov_max, max_pen, cat_label) = match (stickiness, is_cf) {
        (MetalStickiness::High, true) => (
            15,
            10,
            if !dense_walls && !has_thin_vlh {
                15
            } else {
                12
            },
            (if dense_walls || has_thin_vlh {
                0.145
            } else {
                0.18
            }) * dn,
            "high_sticky_cf",
        ),
        (MetalStickiness::High, false) => (
            10,
            5,
            if dense_walls && has_thin_vlh { 8 } else { 10 },
            (if dense_walls || has_thin_vlh {
                0.145
            } else {
                0.18
            }) * dn,
            "high_sticky_neat",
        ),
        (MetalStickiness::Medium, _) => (
            15,
            8,
            if !dense_walls && !has_thin_vlh {
                18
            } else {
                15
            },
            (if dense_walls || has_thin_vlh {
                0.18
            } else {
                0.22
            }) * dn,
            "medium_sticky",
        ),
        (MetalStickiness::Low, _) => (
            20,
            10,
            if !dense_walls && !has_thin_vlh {
                25
            } else {
                20
            },
            (if dense_walls || has_thin_vlh {
                0.24
            } else {
                0.30
            }) * dn,
            "low_sticky",
        ),
    };
    let delta_wall = if dense_walls { 3 } else { 0 };
    let delta_vlh = if has_thin_vlh { 3 } else { 0 };
    let mut ov_rec = (ov_base - delta_wall - delta_vlh).max(ov_floor).min(ov_max);
    nodes.push(DecisionNode {
        node_id: "D3_INFILL_WALL_OVERLAP".into(),
        condition: format!("category={cat_label}, wall_loops={wall_loops}, min_H={h_min}"),
        branch_taken: format!(
            "{cat_label}:wl_{}:vlh_{}",
            if dense_walls { "ge6" } else { "le5" },
            if has_thin_vlh { "thin" } else { "std" }
        ),
        parameter: "infill_wall_overlap".into(),
        value: serde_json::json!(format!("{ov_rec}%")),
        rationale: format!("ov_rec={ov_rec}%, max={ov_max}%"),
    });

    let max_iw_nom = round_n(
        (if stickiness == MetalStickiness::High {
            1.25
        } else {
            1.35
        }) * dn,
        2,
    );
    let max_sp_nom = round_n(
        (if stickiness == MetalStickiness::High {
            1.20
        } else {
            1.30
        }) * dn,
        2,
    );
    let max_sol_nom = round_n(
        (if stickiness == MetalStickiness::High {
            1.15
        } else {
            1.25
        }) * dn,
        2,
    );
    let rec_sp_base = round_n(
        (if stickiness == MetalStickiness::High {
            1.125
        } else {
            1.20
        }) * dn,
        3,
    );
    let rec_sol_base = round_n(1.125 * dn, 3);

    let iw_thin_aspect = if stickiness == MetalStickiness::High {
        3.50
    } else {
        THIN_LAYER_SAFE_ASPECT_W_H
    };
    let rec_iw_nom = if h_nom >= MIN_FULL_WIDTH_INNER_WALL_LAYER_H_MM - 1e-9 {
        let w_weld_min = h_nom * (1.0 - min_weld * ONE_MINUS_PI_OVER_4) / (1.0 - min_weld);
        let w_weld_step = (w_weld_min * 100.0 - 1e-9).ceil() / 100.0;
        round_n(1.05 * dn, 2)
            .max(round_n(w_weld_step, 2))
            .min(max_iw_nom)
    } else {
        calc_safe_thin_layer_wall_width(h_nom, dn, max_iw_nom, iw_thin_aspect, None)?
    };
    let rec_sp_nom = if h_nom <= 0.14 + 1e-9 {
        calc_safe_thin_layer_wall_width(h_nom, dn, rec_sp_base, THIN_LAYER_SAFE_ASPECT_W_H, None)?
    } else {
        rec_sp_base
    };
    let rec_sol_nom = if h_nom <= 0.14 + 1e-9 {
        calc_safe_thin_layer_wall_width(h_nom, dn, rec_sol_base, THIN_LAYER_SAFE_ASPECT_W_H, None)?
    } else {
        rec_sol_base
    };
    let thin_iw = if has_thin_vlh {
        calc_safe_thin_layer_wall_width(h_min, dn, max_iw_nom, iw_thin_aspect, None)?
    } else {
        rec_iw_nom
    };
    let thin_sp = if has_thin_vlh {
        calc_safe_thin_layer_wall_width(
            h_min,
            dn,
            rec_sp_base,
            THIN_LAYER_ASPECT_TRIGGER_W_H,
            None,
        )?
    } else {
        rec_sp_nom
    };
    let thin_sol = if has_thin_vlh {
        calc_safe_thin_layer_wall_width(h_min, dn, rec_sol_base, THIN_LAYER_SAFE_ASPECT_W_H, None)?
    } else {
        rec_sol_nom
    };

    let mut penetration = round_n((ov_rec as f64 / 100.0) * rec_sp_nom, 4);
    if penetration > max_pen + 1e-9 {
        ov_rec = (((max_pen / rec_sp_nom) * 100.0 + 1e-9).floor() as i32).max(ov_floor);
        penetration = round_n((ov_rec as f64 / 100.0) * rec_sp_nom, 4);
    }

    nodes.push(DecisionNode {
        node_id: "D4_LINE_WIDTH_CROWDING".into(),
        condition: format!("H_nom={h_nom}mm, H_min={h_min}mm, D_n={dn}mm"),
        branch_taken: if has_thin_vlh {
            "thin_layer_clamped".into()
        } else {
            "nominal_layer_locked".into()
        },
        parameter: "line_widths_mm".into(),
        value: serde_json::json!({
            "inner_wall": rec_iw_nom,
            "sparse_infill": rec_sp_nom,
            "internal_solid_infill": rec_sol_nom,
            "thin_inner_wall": thin_iw,
            "thin_sparse_infill": thin_sp,
            "thin_internal_solid_infill": thin_sol,
            "overlap_penetration_mm": penetration,
        }),
        rationale: "线宽拥挤度与焊颈平衡".into(),
    });

    let (min_flow, mut max_flow, min_eff_top, max_eff_top, flow_branch) =
        if is_cf && stickiness == MetalStickiness::High {
            (0.93, 1.00, 0.94, 1.01, "high_sticky_cf_bilateral_window")
        } else if stickiness == MetalStickiness::High {
            (0.93, 1.02, 0.94, 1.02, "high_sticky_neat_bilateral_window")
        } else {
            (0.90, 1.05, 0.92, 1.05, "std_bilateral_window")
        };

    let rec_top = if let Some(fr) = fr_val
        && fr < min_eff_top
    {
        let mut rt = ((min_eff_top / fr) * 1e4).ceil() / 1e4;
        while fr * rt < min_eff_top {
            rt = round_n(rt + 0.0001, 4);
        }
        rt.clamp(1.0, 1.05)
    } else {
        1.0
    };

    let is_tpu = mat_raw.contains("TPU");
    let base_ilf_cap = if stickiness == MetalStickiness::High {
        if is_tpu { 1.030 } else { 1.040 }
    } else {
        1.065
    };
    let mut max_ilf = round_n(base_ilf_cap + plate.textured_cap_bonus, 4);

    nodes.push(DecisionNode {
        node_id: "D5_BILATERAL_FLOW_WINDOW".into(),
        condition: format!(
            "stickiness={}, is_cf={is_cf}, bed={}",
            stickiness.as_str(),
            plate.plate_id
        ),
        branch_taken: flow_branch.to_string(),
        parameter: "flow_window".into(),
        value: serde_json::json!({
            "filament_flow_ratio": [min_flow, max_flow],
            "top_surface_effective_flow": [min_eff_top, max_eff_top],
            "recommended_top_solid_infill_flow_ratio": rec_top,
            "max_initial_layer_flow_ratio": max_ilf,
        }),
        rationale: "巡航/顶面/首层三层防铲料流量窗".into(),
    });

    let amb_state_d6 = resolve_ambient_state(ambient, 70.0)?;
    if ambient.is_none() || amb_state_d6.is_nominal {
        nodes.push(DecisionNode {
            node_id: "D6_AMBIENT_HYGRO_THERMAL".into(),
            condition: format!("nominal {NOMINAL_AMBIENT_TEMP_C}°C / {NOMINAL_AMBIENT_RH_PCT}% RH"),
            branch_taken: "nominal_no_op".into(),
            parameter: "ambient_tightening".into(),
            value: serde_json::json!({"flow_tighten": 0.0, "ilf_tighten": 0.0, "overlap_tighten_pct": 0}),
            rationale: "标态参考环境严格为单位元".into(),
        });
    } else {
        let amb_mat_key = mat_prof
            .as_ref()
            .and_then(|p| p.brand_key.as_deref().or(Some(p.material_id.as_str())))
            .unwrap_or(if mat_raw.is_empty() {
                "PETG-CF"
            } else {
                &mat_raw
            });
        let amb_adj = solve_ambient_process_adjustments(
            amb_mat_key,
            ambient,
            None,
            None,
            true,
            18.0,
            "unknown",
            70.0,
            8.0,
        )
        .or_else(|_| {
            solve_ambient_process_adjustments(
                "PETG-CF", ambient, None, None, true, 18.0, "unknown", 70.0, 8.0,
            )
        })?;
        if amb_adj.flow_cap_tighten == 0.0
            && amb_adj.ilf_cap_tighten == 0.0
            && amb_adj.overlap_cap_tighten_pct == 0
        {
            nodes.push(DecisionNode {
                node_id: "D6_AMBIENT_HYGRO_THERMAL".into(),
                condition: format!("T_ch={}°C, ξ_moist={:.2}", amb_adj.resolved.t_chamber_c, amb_adj.xi_moist),
                branch_taken: "nominal_no_op".into(),
                parameter: "ambient_tightening".into(),
                value: serde_json::json!({"flow_tighten": 0.0, "ilf_tighten": 0.0, "overlap_tighten_pct": 0}),
                rationale: "未触收紧门槛, 绝不放宽".into(),
            });
        } else {
            if amb_adj.flow_cap_tighten > 0.0 {
                max_flow = round_n(
                    (max_flow - amb_adj.flow_cap_tighten).max(min_flow + 0.01),
                    4,
                );
            }
            if amb_adj.ilf_cap_tighten > 0.0 {
                max_ilf = round_n((max_ilf - amb_adj.ilf_cap_tighten).max(1.005), 4);
            }
            if amb_adj.overlap_cap_tighten_pct > 0 {
                ov_max = (ov_max - amb_adj.overlap_cap_tighten_pct).max(ov_floor);
                ov_rec = ov_rec.min(ov_max);
                penetration = round_n((ov_rec as f64 / 100.0) * rec_sp_nom, 4);
            }
            nodes.push(DecisionNode {
                node_id: "D6_AMBIENT_HYGRO_THERMAL".into(),
                condition: format!(
                    "T_ch={}°C, ξ_moist={:.2}",
                    amb_adj.resolved.t_chamber_c, amb_adj.xi_moist
                ),
                branch_taken: "hot_humid_unidirectional_tighten".into(),
                parameter: "ambient_tightening".into(),
                value: serde_json::json!({
                    "flow_tighten": amb_adj.flow_cap_tighten,
                    "ilf_tighten": amb_adj.ilf_cap_tighten,
                    "overlap_tighten_pct": amb_adj.overlap_cap_tighten_pct,
                    "new_max_flow": max_flow,
                    "new_max_ilf": max_ilf,
                    "new_max_overlap_pct": ov_max,
                }),
                rationale: "高温/高湿临界单向收紧上限".into(),
            });
        }
    }

    Ok(AntiBuildupProcessBudget {
        material_id: if mat_raw.is_empty() {
            "UNKNOWN".into()
        } else {
            mat_raw
        },
        metal_stickiness: stickiness.as_str().to_string(),
        is_fiber_reinforced: is_cf,
        nozzle_diameter_mm: dn,
        nominal_layer_height_mm: h_nom,
        min_layer_height_mm: h_min,
        has_thin_vlh,
        wall_loops,
        reduce_infill_retraction_mode: ret_mode,
        allowed_retraction_modes: allowed_ret_modes,
        recommended_infill_wall_overlap_pct: ov_rec,
        max_infill_wall_overlap_pct: ov_max,
        overlap_penetration_mm: penetration,
        max_overlap_penetration_mm: round_n(max_pen, 4),
        recommended_inner_wall_line_width_mm: rec_iw_nom,
        max_inner_wall_line_width_mm: max_iw_nom,
        thin_layer_inner_wall_line_width_mm: thin_iw,
        recommended_sparse_infill_line_width_mm: rec_sp_nom,
        max_sparse_infill_line_width_mm: max_sp_nom,
        thin_layer_sparse_infill_line_width_mm: thin_sp,
        recommended_internal_solid_infill_line_width_mm: rec_sol_nom,
        max_internal_solid_infill_line_width_mm: max_sol_nom,
        thin_layer_internal_solid_infill_line_width_mm: thin_sol,
        min_filament_flow_ratio: min_flow,
        max_filament_flow_ratio: max_flow,
        min_top_surface_effective_flow: min_eff_top,
        max_top_surface_effective_flow: max_eff_top,
        recommended_top_solid_infill_flow_ratio: rec_top,
        max_initial_layer_flow_ratio: max_ilf,
        decision_tree: nodes,
    })
}

// ---------------------------------------------------------------------------
// Anti-stringing (AST) & Surface finish (SRF)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AntiStringingBudget {
    pub material_id: String,
    pub material_table_key: String,
    pub temp_range_c: (f64, f64),
    pub recommended_temp_c: f64,
    pub retraction_length_range_mm: (f64, f64),
    pub recommended_retraction_length_mm: f64,
    pub retraction_speed_range_mm_s: (f64, f64),
    pub recommended_retraction_speed_mm_s: f64,
    pub min_deretraction_speed_mm_s: f64,
    pub max_retraction_min_travel_mm: f64,
    pub require_retract_when_changing_layer: bool,
    pub z_hop_range_mm: (f64, f64),
    pub recommended_z_hop_mm: f64,
    pub forbid_normal_lift: bool,
    pub recommended_z_hop_type: String,
    pub min_travel_speed_mm_s: f64,
    pub min_travel_accel_mm_s2: f64,
    pub reduce_crossing_wall: bool,
    pub max_travel_detour_range_mm: (f64, f64),
    pub recommended_detour_mm: f64,
    pub min_long_travel_retraction_coverage_pct: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SurfaceFinishBudget {
    pub material_id: String,
    pub material_table_key: String,
    pub ironing_type: String,
    pub ironing_pattern: String,
    pub ironing_direction_deg: i32,
    pub ironing_flow_pct: i32,
    pub ironing_flow_range_pct: (i32, i32),
    pub ironing_speed_mm_s: f64,
    pub ironing_speed_range_mm_s: (f64, f64),
    pub ironing_spacing_mm: f64,
    pub ironing_spacing_range_mm: (f64, f64),
    pub ironing_inset_mm: f64,
    pub ironing_inset_range_mm: (f64, f64),
    pub close_fan_first_layers: i32,
    pub full_fan_speed_layer: i32,
    pub initial_layer_infill_speed_max_mm_s: f64,
    pub bottom_surface_pattern: String,
    pub top_surface_pattern: String,
    pub top_one_wall_type: String,
    pub top_surface_line_width_range_mm: (f64, f64),
    pub top_surface_speed_range_mm_s: (f64, f64),
    pub top_surface_accel_max_mm_s2: f64,
    pub initial_layer_accel_max_mm_s2: f64,
}

pub fn resolve_five_mat_key(material_id: &str) -> Result<&'static str, String> {
    let raw = material_id.trim();
    match raw {
        "bambu_petg_cf" => return Ok("bambu_petg_cf"),
        "polymaker_petg" => return Ok("polymaker_petg"),
        "PLA" => return Ok("PLA"),
        "PLA-CF" => return Ok("PLA-CF"),
        "ABS" => return Ok("ABS"),
        "ASA" => return Ok("ASA"),
        "PA" => return Ok("PA"),
        "PA-CF" => return Ok("PA-CF"),
        "TPU" => return Ok("TPU"),
        _ => {}
    }
    let mat = get_material_profile(raw)?;
    if let Some(ref bk) = mat.brand_key {
        match bk.as_str() {
            "bambu_petg_cf" => return Ok("bambu_petg_cf"),
            "polymaker_petg" => return Ok("polymaker_petg"),
            _ => {}
        }
    }
    match mat.material_id.as_str() {
        "PETG-CF" => Ok("bambu_petg_cf"),
        "PETG" => Ok("polymaker_petg"),
        "PLA" => Ok("PLA"),
        "PLA-CF" => Ok("PLA-CF"),
        "ABS" => Ok("ABS"),
        "ASA" => Ok("ASA"),
        "PA" => Ok("PA"),
        "PA-CF" => Ok("PA-CF"),
        "TPU" => Ok("TPU"),
        _ => Err(format!("未标定的防拉丝/表面材质: {material_id:?}")),
    }
}

pub fn solve_anti_stringing_budget(material_id: &str) -> Result<AntiStringingBudget, String> {
    let mkey = resolve_five_mat_key(material_id)?;
    let (
        temp_range_c,
        recommended_temp_c,
        retraction_length_range_mm,
        recommended_retraction_length_mm,
        retraction_speed_range_mm_s,
        recommended_retraction_speed_mm_s,
        min_deretraction_speed_mm_s,
        forbid_normal_lift,
        recommended_z_hop_type,
        min_travel_speed_mm_s,
        min_travel_accel_mm_s2,
    ) = match mkey {
        "bambu_petg_cf" => (
            (245.0, 258.0),
            255.0,
            (0.9, 1.5),
            1.0,
            (30.0, 60.0),
            40.0,
            25.0,
            true,
            "Slope Lift",
            300.0,
            5000.0,
        ),
        "polymaker_petg" => (
            (225.0, 245.0),
            233.0,
            (0.6, 1.5),
            1.2,
            (30.0, 60.0),
            40.0,
            25.0,
            true,
            "Slope Lift",
            300.0,
            5000.0,
        ),
        "PLA" => (
            (190.0, 225.0),
            220.0,
            (0.5, 1.4),
            0.8,
            (30.0, 60.0),
            40.0,
            25.0,
            false,
            "Auto Lift",
            300.0,
            5000.0,
        ),
        "PLA-CF" => (
            (200.0, 235.0),
            220.0,
            (0.6, 1.5),
            0.8,
            (30.0, 60.0),
            40.0,
            25.0,
            false,
            "Auto Lift",
            300.0,
            5000.0,
        ),
        "ABS" => (
            (235.0, 270.0),
            260.0,
            (0.5, 1.5),
            0.8,
            (30.0, 60.0),
            40.0,
            25.0,
            false,
            "Slope Lift",
            300.0,
            5000.0,
        ),
        "ASA" => (
            (240.0, 270.0),
            260.0,
            (0.5, 1.5),
            0.8,
            (30.0, 60.0),
            40.0,
            25.0,
            false,
            "Slope Lift",
            300.0,
            5000.0,
        ),
        "PA" => (
            (255.0, 300.0),
            280.0,
            (0.8, 1.6),
            1.0,
            (30.0, 60.0),
            40.0,
            25.0,
            true,
            "Slope Lift",
            300.0,
            5000.0,
        ),
        "PA-CF" => (
            (265.0, 302.0),
            285.0,
            (0.8, 1.5),
            1.0,
            (30.0, 60.0),
            40.0,
            25.0,
            true,
            "Slope Lift",
            300.0,
            5000.0,
        ),
        "TPU" => (
            (215.0, 238.0),
            230.0,
            (0.4, 2.2),
            1.5,
            (8.0, 25.0),
            10.0,
            8.0,
            true,
            "Spiral Lift",
            250.0,
            4000.0,
        ),
        _ => return Err(format!("未标定的防拉丝材质: {material_id:?}")),
    };
    Ok(AntiStringingBudget {
        material_id: material_id.to_string(),
        material_table_key: mkey.to_string(),
        temp_range_c,
        recommended_temp_c,
        retraction_length_range_mm,
        recommended_retraction_length_mm,
        retraction_speed_range_mm_s,
        recommended_retraction_speed_mm_s,
        min_deretraction_speed_mm_s,
        max_retraction_min_travel_mm: 2.0,
        require_retract_when_changing_layer: true,
        z_hop_range_mm: (0.2, 0.6),
        recommended_z_hop_mm: 0.4,
        forbid_normal_lift,
        recommended_z_hop_type: recommended_z_hop_type.to_string(),
        min_travel_speed_mm_s,
        min_travel_accel_mm_s2,
        reduce_crossing_wall: true,
        max_travel_detour_range_mm: (15.0, 80.0),
        recommended_detour_mm: 50.0,
        min_long_travel_retraction_coverage_pct: 95.0,
    })
}

pub fn solve_surface_finish_budget(material_id: &str) -> Result<SurfaceFinishBudget, String> {
    let mkey = resolve_five_mat_key(material_id)?;
    let (
        ironing_flow_pct,
        ironing_flow_range_pct,
        ironing_speed_mm_s,
        ironing_speed_range_mm_s,
        close_fan_first_layers,
        full_fan_speed_layer,
        initial_layer_infill_speed_max_mm_s,
    ) = match mkey {
        "bambu_petg_cf" => (15, (10, 20), 35.0, (25.0, 45.0), 3, 5, 60.0),
        "polymaker_petg" => (12, (10, 18), 35.0, (25.0, 45.0), 3, 4, 60.0),
        "PLA" => (12, (8, 18), 35.0, (25.0, 50.0), 1, 4, 80.0),
        "PLA-CF" => (15, (10, 20), 35.0, (25.0, 50.0), 1, 4, 80.0),
        "ABS" | "ASA" | "PA-CF" => (15, (10, 20), 35.0, (25.0, 45.0), 3, 5, 60.0),
        "PA" => (12, (10, 18), 35.0, (25.0, 45.0), 3, 5, 60.0),
        "TPU" => (12, (8, 18), 30.0, (20.0, 40.0), 1, 4, 50.0),
        _ => return Err(format!("未标定的表面质量材质: {material_id:?}")),
    };
    Ok(SurfaceFinishBudget {
        material_id: material_id.to_string(),
        material_table_key: mkey.to_string(),
        ironing_type: "no ironing".into(),
        ironing_pattern: "zig-zag".into(),
        ironing_direction_deg: 45,
        ironing_flow_pct,
        ironing_flow_range_pct,
        ironing_speed_mm_s,
        ironing_speed_range_mm_s,
        ironing_spacing_mm: 0.15,
        ironing_spacing_range_mm: (0.10, 0.18),
        ironing_inset_mm: 0.21,
        ironing_inset_range_mm: (0.10, 0.35),
        close_fan_first_layers,
        full_fan_speed_layer,
        initial_layer_infill_speed_max_mm_s,
        bottom_surface_pattern: "monotonic".into(),
        top_surface_pattern: "monotonic".into(),
        top_one_wall_type: "topmost".into(),
        top_surface_line_width_range_mm: (0.38, 0.44),
        top_surface_speed_range_mm_s: (30.0, 55.0),
        top_surface_accel_max_mm_s2: 2000.0,
        initial_layer_accel_max_mm_s2: 1000.0,
    })
}

// ---------------------------------------------------------------------------
// Scarf seam closed-form derivation & 6-node budget
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
struct SeamMatRow {
    gap_range_pct: (i32, i32),
    start_height_range_pct: (i32, i32),
    length_mm: f64,
    default_flow_ratio: f64,
    wipe_distance_mm: f64,
    wipe_range_mm: (f64, f64),
    retract_before_wipe_pct: i32,
    is_cf: bool,
    default_flow_verified: bool,
    gap_calibration_status: &'static str,
}

fn seam_material_row(mkey: &str) -> Result<SeamMatRow, String> {
    Ok(match mkey {
        "bambu_petg_cf" => SeamMatRow {
            gap_range_pct: (8, 18),
            start_height_range_pct: (12, 20),
            length_mm: 20.0,
            default_flow_ratio: 0.95,
            wipe_distance_mm: 1.2,
            wipe_range_mm: (1.0, 1.8),
            retract_before_wipe_pct: 70,
            is_cf: true,
            default_flow_verified: false,
            gap_calibration_status: "closed_form_physics_pending_20mm_reprint",
        },
        "polymaker_petg" => SeamMatRow {
            gap_range_pct: (8, 18),
            start_height_range_pct: (12, 20),
            length_mm: 20.0,
            default_flow_ratio: 0.9975,
            wipe_distance_mm: 1.5,
            wipe_range_mm: (1.0, 2.0),
            retract_before_wipe_pct: 80,
            is_cf: false,
            default_flow_verified: true,
            gap_calibration_status: "user_calibrated_2026_12_19_237c",
        },
        "PLA" => SeamMatRow {
            gap_range_pct: (8, 18),
            start_height_range_pct: (5, 12),
            length_mm: 20.0,
            default_flow_ratio: 0.98,
            wipe_distance_mm: 1.0,
            wipe_range_mm: (0.8, 1.8),
            retract_before_wipe_pct: 70,
            is_cf: false,
            default_flow_verified: true,
            gap_calibration_status: "closed_form_physics_benchmark",
        },
        "PLA-CF" => SeamMatRow {
            gap_range_pct: (8, 18),
            start_height_range_pct: (12, 20),
            length_mm: 20.0,
            default_flow_ratio: 0.96,
            wipe_distance_mm: 1.0,
            wipe_range_mm: (0.8, 1.8),
            retract_before_wipe_pct: 70,
            is_cf: true,
            default_flow_verified: true,
            gap_calibration_status: "closed_form_physics_benchmark",
        },
        "ABS" | "ASA" => SeamMatRow {
            gap_range_pct: (10, 20),
            start_height_range_pct: (5, 15),
            length_mm: 20.0,
            default_flow_ratio: 0.96,
            wipe_distance_mm: 1.2,
            wipe_range_mm: (1.0, 1.8),
            retract_before_wipe_pct: 70,
            is_cf: false,
            default_flow_verified: true,
            gap_calibration_status: "closed_form_physics_benchmark",
        },
        "PA-CF" => SeamMatRow {
            gap_range_pct: (8, 18),
            start_height_range_pct: (12, 20),
            length_mm: 20.0,
            default_flow_ratio: 0.96,
            wipe_distance_mm: 1.2,
            wipe_range_mm: (1.0, 1.8),
            retract_before_wipe_pct: 70,
            is_cf: true,
            default_flow_verified: true,
            gap_calibration_status: "closed_form_physics_benchmark",
        },
        "PA" => SeamMatRow {
            gap_range_pct: (10, 20),
            start_height_range_pct: (5, 15),
            length_mm: 20.0,
            default_flow_ratio: 0.98,
            wipe_distance_mm: 1.5,
            wipe_range_mm: (1.0, 2.0),
            retract_before_wipe_pct: 70,
            is_cf: false,
            default_flow_verified: true,
            gap_calibration_status: "closed_form_physics_benchmark",
        },
        "TPU" => SeamMatRow {
            gap_range_pct: (8, 15),
            start_height_range_pct: (8, 15),
            length_mm: 20.0,
            default_flow_ratio: 0.98,
            wipe_distance_mm: 1.5,
            wipe_range_mm: (1.0, 2.0),
            retract_before_wipe_pct: 70,
            is_cf: false,
            default_flow_verified: true,
            gap_calibration_status: "closed_form_physics_benchmark",
        },
        _ => return Err(format!("未标定的隐形接缝材质: {mkey:?}")),
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScarfPhysicsDerivation {
    pub material_table_key: String,
    pub nozzle_diameter_mm: f64,
    pub nozzle_flat_width_mm: f64,
    pub layer_height_mm: f64,
    pub min_layer_height_mm: f64,
    pub outer_wall_line_width_mm: f64,
    pub scarf_length_mm: f64,
    pub nozzle_temp_c: f64,
    pub outer_wall_speed_mm_s: f64,
    pub flow_ratio_used: f64,
    pub delta_z_flat_max_mm: f64,
    pub max_scarf_slope_angle_deg: f64,
    pub min_scarf_length_at_nom_h_mm: f64,
    pub nominal_slope_angle_deg: f64,
    pub start_height_raw_pct: f64,
    pub start_height_recommended_pct: i32,
    pub start_height_clearance_um: f64,
    pub step_length_target_mm: f64,
    pub recommended_steps: i32,
    pub step_length_actual_mm: f64,
    pub eps_endcap_pct: f64,
    pub eta_flank_ratio: f64,
    pub b_total_thermal_visco: f64,
    pub eps_swell_lateral_pct: f64,
    pub einstein_fiber_factor: f64,
    pub eps_slope_plow_pct: f64,
    pub elastomer_weld_factor: f64,
    pub gap_raw_pct: f64,
    pub gap_recommended_pct: i32,
    pub gap_at_truncated_9p9mm_pct: f64,
}

#[allow(clippy::too_many_arguments)]
pub fn derive_scarf_physics_closed_form(
    material_id: &str,
    nominal_layer_height_mm: f64,
    min_layer_height_mm: Option<f64>,
    outer_wall_line_width_mm: f64,
    scarf_length_mm: f64,
    nozzle_diameter_mm: f64,
    nozzle_temp_c: Option<f64>,
    outer_wall_speed_mm_s: f64,
    filament_flow_ratio: Option<f64>,
    prefer_matte_steps: bool,
) -> Result<ScarfPhysicsDerivation, String> {
    let h_nom = require_finite("nominal_layer_height_mm", nominal_layer_height_mm)?;
    let w_ow = require_finite("outer_wall_line_width_mm", outer_wall_line_width_mm)?;
    let l_sc = require_finite("scarf_length_mm", scarf_length_mm)?;
    let d_n = require_finite("nozzle_diameter_mm", nozzle_diameter_mm)?;
    let v_ow = require_finite("outer_wall_speed_mm_s", outer_wall_speed_mm_s)?;
    if h_nom <= 0.0 || w_ow <= 0.0 || l_sc <= 0.0 || d_n <= 0.0 || v_ow <= 0.0 {
        return Err("斜接缝物理求解器要求 H / W / L / D_n / v_ow 均严格 > 0".into());
    }
    if w_ow < h_nom {
        return Err(format!("外墙线宽 W={w_ow} mm 必须 >= 层高 H={h_nom} mm"));
    }

    let mkey = resolve_five_mat_key(material_id)?;
    let row = seam_material_row(mkey)?;
    let mat = get_material_profile(material_id)?;
    let is_cf = row.is_cf || mat.fiber_volume_fraction > 0.0;
    let h_min = match min_layer_height_mm {
        Some(v) => require_finite("min_layer_height_mm", v)?,
        None => {
            if is_cf {
                h_nom.min(0.12)
            } else {
                h_nom
            }
        }
    };
    if h_min <= 0.0 || h_min > h_nom + 1e-9 {
        return Err(format!("min_layer_height_mm={h_min} 非法"));
    }

    let t_c = match nozzle_temp_c {
        Some(v) => require_finite("nozzle_temp_c", v)?,
        None => mat.recommended_temp_c,
    };
    if !(100.0..=450.0).contains(&t_c) {
        return Err(format!("nozzle_temp_c={t_c} 越出 [100.0, 450.0] °C"));
    }
    let f_flow = match filament_flow_ratio {
        Some(v) => require_finite("filament_flow_ratio", v)?,
        None => row.default_flow_ratio,
    };
    if !(0.5..=1.5).contains(&f_flow) {
        return Err(format!("filament_flow_ratio={f_flow} 越出 [0.5, 1.5]"));
    }

    let d_flat = SCARF_NOZZLE_FLAT_WIDTH_04MM_MM * (d_n / 0.40);
    let dz_flat_max = if is_cf {
        SCARF_CF_SCRAPE_FACTOR_K * SCARF_CF_FIBER_DIAMETER_MM
    } else if mat.is_elastomer {
        SCARF_ELASTOMER_SCRAPE_STEP_MAX_MM
    } else {
        SCARF_NEAT_SCRAPE_STEP_MAX_MM
    };
    let theta_max_rad = (dz_flat_max / d_flat).atan();
    let theta_max_deg = round_n(theta_max_rad.to_degrees(), 3);
    let l_min_nom = h_nom / theta_max_rad.tan();
    let theta_nom_deg = (h_nom / l_sc).atan().to_degrees();

    let h_base = if mat.is_elastomer {
        SCARF_START_HEIGHT_BASE_ELASTOMER
    } else {
        SCARF_START_HEIGHT_BASE_RIGID
    };
    let h_start_raw = if is_cf || mkey == "polymaker_petg" {
        h_base.max((VLH_SCARF_MIN_CLEARANCE_CF_UM * 1.25 / 1000.0) / h_nom)
    } else {
        h_base
    };
    let (sh_lo, sh_hi) = row.start_height_range_pct;
    let h_start_pct = ((h_start_raw * 100.0 - 1e-9).ceil() as i32).clamp(sh_lo, sh_hi);
    let h0_um = h_nom * (h_start_pct as f64 / 100.0) * 1000.0;

    let dl_floor = SEAM_SCARF_MIN_STEP_LENGTH_MM.max(d_flat);
    let dl_target = if prefer_matte_steps && is_cf {
        1.33
    } else {
        dl_floor
    };
    let mut n_steps = SEAM_SCARF_MIN_STEPS.max(((l_sc / dl_target + 1e-9).floor()) as i32);
    let max_steps_by_floor = ((l_sc / dl_floor + 1e-9).floor()) as i32;
    if max_steps_by_floor >= SEAM_SCARF_MIN_STEPS {
        n_steps = n_steps.min(max_steps_by_floor);
    }
    if mkey == "bambu_petg_cf" {
        n_steps = n_steps.clamp(SEAM_SCARF_MIN_STEPS, 15);
    }
    let dl_actual = l_sc / (n_steps as f64);

    let eps_cap = ONE_MINUS_PI_OVER_4 * (h_nom / w_ow);
    let tc = calc_thermal_coupling(material_id, Some(t_c), None)?;
    let gamma_ratio = (v_ow / h_nom) / (45.0 / 0.20);
    let temp_k = (t_c + 273.15).max(350.0);
    let ref_k = mat.ref_temp_c + 273.15;
    let a_t = ((mat.activation_energy_j_mol / GAS_CONSTANT_R) * (1.0 / temp_k - 1.0 / ref_k))
        .exp()
        .clamp(0.25, 3.0);
    let sr_t_shear = mat.ref_recoverable_strain * a_t * gamma_ratio.powf(mat.power_law_n);
    let b_visco_shear = (1.0 + 0.25 * sr_t_shear * sr_t_shear).powf(1.0 / 6.0);
    let b_total = tc.pvt_factor * b_visco_shear * mat.quench_retention;
    let eta_flank =
        (std::f64::consts::PI * h_nom) / (2.0 * (w_ow - h_nom) + std::f64::consts::PI * h_nom);
    let eps_sw_lat = eta_flank * (b_total - 1.0).max(0.0);

    let einstein_f = 1.0 + 2.5 * mat.fiber_volume_fraction;
    let c_theta = (d_flat / w_ow) * einstein_f;
    let eps_plow = c_theta * (h_nom / l_sc);
    let eps_plow_9p9 = c_theta * (h_nom / 9.90);
    let k_weld = if mat.is_elastomer {
        SCARF_ELASTOMER_WELD_RETENTION
    } else {
        1.0
    };
    let gap_raw = k_weld * f_flow * (eps_cap + eps_sw_lat + eps_plow);
    let gap_9p9 = k_weld * f_flow * (eps_cap + eps_sw_lat + eps_plow_9p9);
    let (g_lo, g_hi) = row.gap_range_pct;
    let gap_cap_cf = if mkey == "bambu_petg_cf" || mkey == "polymaker_petg" {
        g_hi.min(10)
    } else {
        g_hi
    };
    let gap_rec = ((gap_raw * 100.0).round_ties_even() as i32).clamp(g_lo, gap_cap_cf);

    Ok(ScarfPhysicsDerivation {
        material_table_key: mkey.to_string(),
        nozzle_diameter_mm: round_n(d_n, 4),
        nozzle_flat_width_mm: round_n(d_flat, 4),
        layer_height_mm: round_n(h_nom, 4),
        min_layer_height_mm: round_n(h_min, 4),
        outer_wall_line_width_mm: round_n(w_ow, 4),
        scarf_length_mm: round_n(l_sc, 4),
        nozzle_temp_c: round_n(t_c, 2),
        outer_wall_speed_mm_s: round_n(v_ow, 2),
        flow_ratio_used: round_n(f_flow, 4),
        delta_z_flat_max_mm: round_n(dz_flat_max, 6),
        max_scarf_slope_angle_deg: theta_max_deg,
        min_scarf_length_at_nom_h_mm: round_n(l_min_nom, 3),
        nominal_slope_angle_deg: round_n(theta_nom_deg, 3),
        start_height_raw_pct: round_n(h_start_raw * 100.0, 3),
        start_height_recommended_pct: h_start_pct,
        start_height_clearance_um: round_n(h0_um, 2),
        step_length_target_mm: round_n(dl_target, 4),
        recommended_steps: n_steps,
        step_length_actual_mm: round_n(dl_actual, 4),
        eps_endcap_pct: round_n(eps_cap * 100.0, 3),
        eta_flank_ratio: round_n(eta_flank, 4),
        b_total_thermal_visco: round_n(b_total, 5),
        eps_swell_lateral_pct: round_n(eps_sw_lat * 100.0, 3),
        einstein_fiber_factor: round_n(einstein_f, 4),
        eps_slope_plow_pct: round_n(eps_plow * 100.0, 3),
        elastomer_weld_factor: round_n(k_weld, 3),
        gap_raw_pct: round_n(gap_raw * 100.0, 3),
        gap_recommended_pct: gap_rec,
        gap_at_truncated_9p9mm_pct: round_n(gap_9p9 * 100.0, 3),
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeamConcealmentBudget {
    pub material_id: String,
    pub material_table_key: String,
    pub is_fiber_reinforced: bool,
    pub provisional_pending_s7: bool,
    pub recommended_branch: String,
    pub seam_slope_type: String,
    pub seam_slope_conditional: bool,
    pub scarf_angle_threshold_deg: i32,
    pub seam_slope_entire_loop: bool,
    pub entire_loop_scope: String,
    pub seam_slope_inner_walls: bool,
    pub wall_sequence: String,
    pub scarf_length_mm: f64,
    pub seam_slope_steps: i32,
    pub step_length_mm: f64,
    pub scarf_gap_pct: i32,
    pub scarf_gap_range_pct: (i32, i32),
    pub scarf_start_height_pct: i32,
    pub scarf_start_height_range_pct: (i32, i32),
    pub seam_slope_min_length_mm: f64,
    pub max_scarf_slope_angle_deg: f64,
    pub gap_calibration_status: String,
    pub wipe_distance_mm: f64,
    pub wipe_distance_range_mm: (f64, f64),
    pub retract_before_wipe_pct: i32,
    pub retract_before_wipe_range_pct: (i32, i32),
    pub role_base_wipe_speed: bool,
    pub decision_tree: Vec<DecisionNode>,
    pub physics_derivation: ScarfPhysicsDerivation,
}

#[derive(Debug, Clone, Default)]
pub struct SeamContourHint {
    pub entire_loop_eligible: bool,
    pub overall_recommended_branch: Option<String>,
    pub p_outer_median_mm: Option<f64>,
    pub theta_min_body_deg: f64,
    pub rejection_reasons: Vec<String>,
}

#[allow(clippy::too_many_arguments)]
pub fn solve_seam_concealment_budget(
    material_id: &str,
    nominal_layer_height_mm: f64,
    min_layer_height_mm: Option<f64>,
    wall_loops: usize,
    contour_hint: Option<&SeamContourHint>,
    outer_perimeter_mm: Option<f64>,
    filament_flow_ratio: Option<f64>,
    flow_verified_physical: Option<bool>,
    prefer_matte_steps: bool,
) -> Result<SeamConcealmentBudget, String> {
    if wall_loops < 1 {
        return Err(format!("wall_loops 必须 >= 1, 收到 {wall_loops}"));
    }
    let nom_h = require_finite("nominal_layer_height_mm", nominal_layer_height_mm)?;
    if nom_h <= 0.0 {
        return Err(format!("nominal_layer_height_mm 必须 > 0, 收到 {nom_h}"));
    }
    if let Some(mh) = min_layer_height_mm {
        let mhv = require_finite("min_layer_height_mm", mh)?;
        if mhv <= 0.0 || mhv > nom_h + 1e-9 {
            return Err(format!("min_layer_height_mm={mhv} 非法"));
        }
    }
    if let Some(op) = outer_perimeter_mm {
        let opv = require_finite("outer_perimeter_mm", op)?;
        if opv <= 0.0 {
            return Err(format!("outer_perimeter_mm 必须 > 0, 收到 {opv}"));
        }
    }
    if let Some(ff) = filament_flow_ratio {
        let ffv = require_finite("filament_flow_ratio", ff)?;
        if !(0.5..=1.5).contains(&ffv) {
            return Err(format!("filament_flow_ratio={ffv} 越出 [0.5, 1.5]"));
        }
    }

    let mkey = resolve_five_mat_key(material_id)?;
    let row = seam_material_row(mkey)?;
    let is_cf = row.is_cf;
    let eff_min_h =
        min_layer_height_mm.unwrap_or_else(|| if is_cf { nom_h.min(0.12) } else { nom_h });
    let has_thin_vlh = eff_min_h < 0.15 - 1e-6;

    let verified = flow_verified_physical.unwrap_or(row.default_flow_verified);
    let provisional = !verified;

    let mut entire_eligible = false;
    let mut branch = "C:conditional_120_long_scarf".to_string();
    let mut geom_perim = outer_perimeter_mm;
    if let Some(ch) = contour_hint {
        entire_eligible = ch.entire_loop_eligible;
        if let Some(ref b) = ch.overall_recommended_branch {
            branch = b.clone();
        }
        if geom_perim.is_none()
            && let Some(p) = ch.p_outer_median_mm
            && p > 0.0
        {
            geom_perim = Some(p);
        }
        if entire_eligible {
            branch = "B:entire_loop_scarf".to_string();
        }
    }
    let entire_scope = if entire_eligible {
        "object_level_only"
    } else {
        "disabled"
    };

    let mut scarf_len = if let Some(p) = geom_perim
        && p > 0.0
    {
        round_n(
            (0.20 * p).clamp(SEAM_SCARF_LENGTH_RANGE_MM.0, SEAM_SCARF_LENGTH_RANGE_MM.1),
            1,
        )
    } else {
        row.length_mm
    };

    let mut phys = derive_scarf_physics_closed_form(
        material_id,
        nom_h,
        Some(eff_min_h),
        0.45,
        scarf_len,
        0.40,
        None,
        45.0,
        filament_flow_ratio,
        prefer_matte_steps,
    )?;

    let l_slope_floor = SEAM_SCARF_LENGTH_RANGE_MM
        .1
        .min(((phys.min_scarf_length_at_nom_h_mm * 10.0 - 1e-9).ceil()) / 10.0);
    let mut steps = phys.recommended_steps;
    let mut need_recompute = false;
    if scarf_len < l_slope_floor - 1e-9 {
        scarf_len = l_slope_floor;
        need_recompute = true;
    }
    if scarf_len / (steps as f64) < SEAM_SCARF_MIN_STEP_LENGTH_MM - 1e-9 {
        scarf_len = scarf_len.max((steps as f64) * SEAM_SCARF_MIN_STEP_LENGTH_MM);
        need_recompute = true;
    }
    if need_recompute {
        phys = derive_scarf_physics_closed_form(
            material_id,
            nom_h,
            Some(eff_min_h),
            0.45,
            scarf_len,
            0.40,
            None,
            45.0,
            filament_flow_ratio,
            prefer_matte_steps,
        )?;
        steps = phys.recommended_steps;
    }

    let mut start_h_range = row.start_height_range_pct;
    if is_cf && has_thin_vlh {
        start_h_range = (start_h_range.0.max(8), start_h_range.1);
    }

    let is_high_sticky = classify_material_metal_stickiness(material_id) == MetalStickiness::High;
    let thick_wall = wall_loops >= 3;
    let inner_scarf_on = thick_wall && !is_high_sticky;
    let wall_seq = if thick_wall {
        "inner-outer-inner wall"
    } else {
        "inner wall/outer wall"
    };

    let nodes = vec![
        DecisionNode {
            node_id: "S0_UPSTREAM_FLOW_PREREQ".into(),
            condition: format!("material={mkey}, verified_physical={verified}"),
            branch_taken: if provisional {
                "PROVISIONAL_PENDING_S7".into()
            } else {
                "VERIFIED_FLOW_BASELINE".into()
            },
            parameter: "provisional_pending_s7".into(),
            value: serde_json::json!(provisional),
            rationale: "上游巡航流量基准核验".into(),
        },
        DecisionNode {
            node_id: "S1_GEOMETRY_ROUTING".into(),
            condition: format!("entire_loop_eligible={entire_eligible}"),
            branch_taken: branch.clone(),
            parameter: "seam_slope_conditional/scarf_angle_threshold/seam_slope_entire_loop".into(),
            value: serde_json::json!({
                "seam_slope_conditional": true,
                "scarf_angle_threshold_deg": SEAM_SCARF_ANGLE_THRESHOLD_DEFAULT_DEG,
                "seam_slope_entire_loop": entire_eligible,
                "entire_loop_scope": entire_scope,
            }),
            rationale: "几何轮廓路由".into(),
        },
        DecisionNode {
            node_id: "S2_SLOPE_GEOMETRY_MATTE".into(),
            condition: format!("is_cf={is_cf}, min_H={eff_min_h}mm"),
            branch_taken: if is_cf { "CF_MATTE_VLH_GUARDED".into() } else { "NEAT_SMOOTH_STEP".into() },
            parameter: "scarf_length_mm/seam_slope_min_length_mm/seam_slope_steps/scarf_start_height_pct/max_scarf_slope_angle_deg".into(),
            value: serde_json::json!({
                "scarf_length_mm": scarf_len,
                "seam_slope_min_length_mm": scarf_len,
                "seam_slope_steps": steps,
                "step_length_mm": phys.step_length_actual_mm,
                "scarf_start_height_pct": phys.start_height_recommended_pct,
                "max_scarf_slope_angle_deg": phys.max_scarf_slope_angle_deg,
            }),
            rationale: "闭式物理求解斜坡长度/步数/起坡清隙".into(),
        },
        DecisionNode {
            node_id: "S3_SCARF_GAP_WINDOW".into(),
            condition: format!("material_table_key={mkey}, gap_pct={}", phys.gap_recommended_pct),
            branch_taken: format!(
                "{}_CLOSED_FORM_GAP_{}",
                if is_cf { "CF" } else { "NEAT" },
                phys.gap_recommended_pct
            ),
            parameter: "scarf_gap_pct".into(),
            value: serde_json::json!({
                "recommended_pct": phys.gap_recommended_pct,
                "raw_pct": phys.gap_raw_pct,
                "range_pct": [row.gap_range_pct.0, row.gap_range_pct.1],
            }),
            rationale: "闭式热流变间隙".into(),
        },
        DecisionNode {
            node_id: "S4_INNER_WALL_BACKING".into(),
            condition: format!("wall_loops={wall_loops} >= 3 -> {thick_wall}, high_stickiness={is_high_sticky}"),
            branch_taken: if is_high_sticky {
                "HIGH_STICKINESS_INNER_SCARF_OFF".into()
            } else if thick_wall {
                "THICK_WALL_INNER_SCARF_ON".into()
            } else {
                "THIN_WALL_STANDARD".into()
            },
            parameter: "seam_slope_inner_walls/wall_sequence".into(),
            value: serde_json::json!({
                "seam_slope_inner_walls": inner_scarf_on,
                "wall_sequence": wall_seq,
            }),
            rationale: if is_high_sticky {
                "高粘附材料全层高禁用内墙斜接缝，杜绝微米级碳纤刨削堆料 (SCARF-STICKY-IW-01)".into()
            } else {
                "厚壁内墙斜接与内外内墙序".into()
            },
        },
        DecisionNode {
            node_id: "S5_WIPE_GLOSS_BALANCE".into(),
            condition: format!("material_table_key={mkey}"),
            branch_taken: "SHORT_ANTI_SHEEN_WIPE".into(),
            parameter: "wipe_distance_mm/retract_before_wipe_pct/role_base_wipe_speed".into(),
            value: serde_json::json!({
                "wipe_distance_mm": row.wipe_distance_mm,
                "wipe_range_mm": [row.wipe_range_mm.0, row.wipe_range_mm.1],
                "retract_before_wipe_pct": row.retract_before_wipe_pct,
                "role_base_wipe_speed": true,
            }),
            rationale: "短距擦料防烤亮平衡".into(),
        },
    ];

    Ok(SeamConcealmentBudget {
        material_id: material_id.to_string(),
        material_table_key: mkey.to_string(),
        is_fiber_reinforced: is_cf,
        provisional_pending_s7: provisional,
        recommended_branch: branch,
        seam_slope_type: "all".into(),
        seam_slope_conditional: true,
        scarf_angle_threshold_deg: SEAM_SCARF_ANGLE_THRESHOLD_DEFAULT_DEG,
        seam_slope_entire_loop: entire_eligible,
        entire_loop_scope: entire_scope.to_string(),
        seam_slope_inner_walls: inner_scarf_on,
        wall_sequence: wall_seq.to_string(),
        scarf_length_mm: scarf_len,
        seam_slope_steps: steps,
        step_length_mm: phys.step_length_actual_mm,
        scarf_gap_pct: phys.gap_recommended_pct,
        scarf_gap_range_pct: row.gap_range_pct,
        scarf_start_height_pct: phys.start_height_recommended_pct,
        scarf_start_height_range_pct: start_h_range,
        seam_slope_min_length_mm: scarf_len,
        max_scarf_slope_angle_deg: phys.max_scarf_slope_angle_deg,
        gap_calibration_status: row.gap_calibration_status.to_string(),
        wipe_distance_mm: row.wipe_distance_mm,
        wipe_distance_range_mm: row.wipe_range_mm,
        retract_before_wipe_pct: row.retract_before_wipe_pct,
        retract_before_wipe_range_pct: SEAM_RETRACT_BEFORE_WIPE_RANGE_PCT,
        role_base_wipe_speed: true,
        decision_tree: nodes,
        physics_derivation: phys,
    })
}

/// Seamless first-layer bottom-surface zero-gap fusion parameters (`BTM-GAP-01/02`).
#[derive(Debug, Clone)]
pub struct BottomFusionParams<'a> {
    pub material_id: &'a str,
    pub bed_type: &'a str,
    pub nozzle_diameter_mm: f64,
    pub initial_layer_line_width_mm: f64,
    pub initial_layer_height_mm: f64,
    pub initial_layer_speed_mm_s: f64,
    pub initial_layer_infill_speed_mm_s: f64,
    pub filament_flow_ratio: Option<f64>,
    pub initial_layer_flow_ratio: Option<f64>,
    pub is_narrow_annulus: bool,
    pub ambient: Option<&'a AmbientEnvironment>,
}

impl<'a> BottomFusionParams<'a> {
    #[must_use]
    pub fn defaults_for(material_id: &'a str, bed_type: &'a str) -> Self {
        Self {
            material_id,
            bed_type,
            nozzle_diameter_mm: 0.40,
            initial_layer_line_width_mm: 0.50,
            initial_layer_height_mm: 0.20,
            initial_layer_speed_mm_s: 30.0,
            initial_layer_infill_speed_mm_s: 35.0,
            filament_flow_ratio: None,
            initial_layer_flow_ratio: None,
            is_narrow_annulus: false,
            ambient: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BottomFusionReport {
    pub material_id: String,
    pub bed_type: String,
    pub nozzle_diameter_mm: f64,
    pub initial_layer_line_width_mm: f64,
    pub initial_layer_height_mm: f64,
    pub road_spacing_mm: f64,
    pub bottom_cusp_void_fraction: f64,
    pub filament_flow_ratio: f64,
    pub initial_layer_flow_ratio_eval: f64,
    pub effective_bottom_flow: f64,
    pub effective_bottom_flow_seamless_min: f64,
    pub effective_bottom_flow_plow_cap: f64,
    pub k_seamless_min: f64,
    pub k_seamless_recommended: f64,
    pub k_plow_max_allowed: f64,
    pub initial_layer_speed_mm_s: f64,
    pub initial_layer_infill_speed_mm_s: f64,
    pub recommended_initial_layer_infill_speed_mm_s: f64,
    pub max_initial_layer_infill_speed_mm_s: f64,
    pub recommended_bottom_surface_pattern: String,
    pub gap_risk_detected: bool,
    pub diagnostics: Vec<String>,
}

/// First-principles seamless bottom-surface road-fusion solver (`BTM-GAP-01/02`).
///
/// Models 100% bottom-cusp closure (`H1*(1 - pi/4)/(2*S1)`), bed micro-roughness valley fill
/// (`0.5*Rz + ABL + Z_trim`), carbon-fiber die-swell suppression, and PA turnaround starvation
/// on short first-layer infill strokes so printed bottom faces fuse with zero longitudinal gaps
/// while staying strictly below the physical anti-plow ceiling (`E_1 = f_cal * k_1 <= E_plow_cap`).
pub fn solve_bottom_fusion_budget(
    p: &BottomFusionParams<'_>,
) -> Result<BottomFusionReport, String> {
    let mat = get_material_profile(p.material_id)?;
    let plate = get_build_plate_profile(p.bed_type)?;
    let bench = lookup_benchmark_defaults(&mat.material_id);

    let dn = require_finite("nozzle_diameter_mm", p.nozzle_diameter_mm)?;
    let w1 = require_finite("initial_layer_line_width_mm", p.initial_layer_line_width_mm)?;
    let h1 = require_finite("initial_layer_height_mm", p.initial_layer_height_mm)?;
    let v1 = require_finite("initial_layer_speed_mm_s", p.initial_layer_speed_mm_s)?;
    let v1_inf = require_finite(
        "initial_layer_infill_speed_mm_s",
        p.initial_layer_infill_speed_mm_s,
    )?;
    if dn <= 0.0 || h1 <= 0.0 || w1 <= h1 || v1 <= 0.0 || v1_inf <= 0.0 {
        return Err("底面融合求解参数必须满足 W1 > H1 > 0, D_n > 0, V1 > 0".into());
    }

    let f_cal = match p.filament_flow_ratio {
        Some(v) => require_finite("filament_flow_ratio", v)?,
        None => bench.map_or(if mat.material_id == "PLA" { 0.98 } else { 1.00 }, |b| {
            b.flow_ratio
        }),
    };
    if !(0.50..=1.30).contains(&f_cal) {
        return Err(format!("filament_flow_ratio={f_cal} 越出 [0.50, 1.30]"));
    }

    let s1 = calc_rounded_rect_spacing(w1, h1)?;
    let phi_cusp_bot = (h1 * ONE_MINUS_PI_OVER_4) / (2.0 * s1);
    let is_cf =
        mat.fiber_volume_fraction > 0.0 || mat.material_id.to_ascii_uppercase().contains("-CF");

    // Full bottom cusp closure (0.90 flat / 1.00 textured) + bed micro-valley fill
    let wetting = if plate.textured_cap_bonus > 0.0 {
        1.00
    } else {
        0.90
    };
    let h_bed_eff = (0.5 * plate.rz_mm + plate.abl_flatness_mm + plate.p2s_z_trim_mm).max(0.0);
    let fiber_swell_comp = 1.0 + 1.5 * mat.fiber_volume_fraction * phi_cusp_bot;
    let e1_ideal = (1.0 + wetting * phi_cusp_bot) * (1.0 + 0.5 * h_bed_eff / h1) * fiber_swell_comp;

    // Physical anti-plow ceiling on EFFECTIVE bottom flow E_1 = f_cal * k_1
    let mut e1_plow_cap = if mat.metal_stickiness == MetalStickiness::High {
        if mat.is_elastomer { 1.035 } else { 1.050 }
    } else {
        1.070
    } + plate.textured_cap_bonus;

    let aspect = w1 / h1;
    if aspect > 3.0 + 1e-9 {
        e1_plow_cap = (e1_plow_cap - 0.015 * (aspect - 3.0)).max(1.015);
    }
    if let Some(amb) = p.ambient
        && let Ok(amb_adj) = solve_ambient_process_adjustments(
            &mat.material_id,
            Some(amb),
            None,
            None,
            true,
            18.0,
            "unknown",
            70.0,
            8.0,
        )
        && amb_adj.ilf_cap_tighten > 0.0
    {
        e1_plow_cap = (e1_plow_cap - amb_adj.ilf_cap_tighten).max(1.015);
    }

    // Minimum effective bottom flow to avoid visible inter-road V-grooves
    let e1_seamless_min = if is_cf {
        1.015
    } else if mat.is_elastomer {
        1.000
    } else {
        1.005
    };
    let e1_upper = (e1_plow_cap - 0.012)
        .min(1.040 + plate.textured_cap_bonus)
        .max(e1_seamless_min);
    let e1_lower = (e1_seamless_min + 0.015).min(e1_upper);
    let e1_target = e1_ideal.clamp(e1_lower, e1_upper);

    let k_plow_max = round_n((e1_plow_cap / f_cal).clamp(0.90, 1.12), 3);
    let k_floor = 1.000_f64.min(k_plow_max);
    let k_seamless_min = round_n((e1_seamless_min / f_cal).clamp(k_floor, k_plow_max), 3);
    let k_seamless_rec = round_n((e1_target / f_cal).clamp(k_seamless_min, k_plow_max), 3);

    let k_eval = match p.initial_layer_flow_ratio {
        Some(v) => require_finite("initial_layer_flow_ratio", v)?,
        None => k_seamless_rec,
    };
    let eff_bottom = round_n(f_cal * k_eval, 4);

    let max_inf_speed = round_n((1.40 * v1).clamp(35.0, 48.0), 1);
    let rec_inf_speed = round_n((1.15 * v1).clamp(25.0, 35.0), 1);

    let mut diagnostics = Vec::new();
    let mut gap_risk = false;
    if eff_bottom < e1_seamless_min - 1e-4 {
        gap_risk = true;
        diagnostics.push(format!(
            "BTM-GAP-01: 等效底面挤出 f_cal*k_1={f_cal:.4}*{k_eval:.3}={eff_bottom:.4} < 无缝闭合下限 {e1_seamless_min:.3} (建议首层流量比 >= {k_seamless_rec:.3} 并完成 S7 巡航流量校准)"
        ));
    }
    if v1_inf > max_inf_speed + 1e-6 {
        gap_risk = true;
        diagnostics.push(format!(
            "BTM-GAP-02: initial_layer_infill_speed={v1_inf:.1} mm/s > 1.40*initial_layer_speed ({max_inf_speed:.1} mm/s), 短距底面折返填充在 PA 作用下易欠挤出留缝 (建议 <= {rec_inf_speed:.1} mm/s)"
        ));
    }
    if p.is_narrow_annulus {
        diagnostics.push(
            "BSP-03: 窄环/圆环贴床底面建议对象级 bottom_surface_pattern='concentric' 消除折返 U 弯缝隙"
                .into(),
        );
    }

    Ok(BottomFusionReport {
        material_id: mat.material_id,
        bed_type: plate.plate_id.to_string(),
        nozzle_diameter_mm: dn,
        initial_layer_line_width_mm: w1,
        initial_layer_height_mm: h1,
        road_spacing_mm: round_n(s1, 4),
        bottom_cusp_void_fraction: round_n(phi_cusp_bot, 4),
        filament_flow_ratio: round_n(f_cal, 4),
        initial_layer_flow_ratio_eval: round_n(k_eval, 3),
        effective_bottom_flow: eff_bottom,
        effective_bottom_flow_seamless_min: round_n(e1_seamless_min, 4),
        effective_bottom_flow_plow_cap: round_n(e1_plow_cap, 4),
        k_seamless_min,
        k_seamless_recommended: k_seamless_rec,
        k_plow_max_allowed: k_plow_max,
        initial_layer_speed_mm_s: round_n(v1, 1),
        initial_layer_infill_speed_mm_s: round_n(v1_inf, 1),
        recommended_initial_layer_infill_speed_mm_s: rec_inf_speed,
        max_initial_layer_infill_speed_mm_s: max_inf_speed,
        recommended_bottom_surface_pattern: if p.is_narrow_annulus {
            "concentric".into()
        } else {
            "monotonic".into()
        },
        gap_risk_detected: gap_risk,
        diagnostics,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solve_bottom_fusion_never_panics_when_filament_flow_exceeds_unity() {
        // Regression for bad-sample mutant flow=1.045 where e1_plow_cap / f_cal < 1.015.
        let mut p = BottomFusionParams::defaults_for("PETG-CF", "Engineering Plate");
        p.filament_flow_ratio = Some(1.045);
        p.initial_layer_flow_ratio = Some(1.034);
        let rep = solve_bottom_fusion_budget(&p).expect("must not panic on high flow");
        assert!(rep.k_seamless_min <= rep.k_seamless_recommended);
        assert!(rep.k_seamless_recommended <= rep.k_plow_max_allowed);
    }
}
