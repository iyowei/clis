use serde::{Deserialize, Serialize};

use crate::physics::ambient::{
    AmbientEnvironment, NOMINAL_CHAMBER_TEMP_C, resolve_ambient_state,
    solve_ambient_process_adjustments,
};
use crate::physics::materials::{
    MetalStickiness, calc_iso_volumetric_speed, calc_rounded_rect_spacing,
    calc_safe_thin_layer_wall_width, get_material_profile, lookup_benchmark_defaults,
};
use crate::physics::mechanics_speed::calc_post_bridge_dwell_recovery_speed;
use crate::physics::{
    BAMBU_THICK_BRIDGE_EXTRA_SPACING_MM, FOUR_OVER_PI, GAS_CONSTANT_R,
    INTERNAL_BRIDGE_MIN_SAFE_LAYER_H_MM, TEMP_NOZZLE_STICK_WARN_C,
    TEMP_SHRINK_DELTA_REL_THRESHOLD_PCT, require_finite, round_n,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowRatioMode {
    Calibrated,
    Gcode,
}

impl FlowRatioMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Calibrated => "calibrated",
            Self::Gcode => "gcode",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThermalCouplingResult {
    pub material_id: String,
    pub temp_c: f64,
    pub melt_density_g_cm3: f64,
    pub pvt_factor: f64,
    pub visco_factor: f64,
    pub quench_retention: f64,
    pub total_factor: f64,
    pub total_expansion_pct: f64,
    pub thermal_window_status: String,
    pub brand_key: Option<String>,
    pub expansion_provenance: String,
}

pub fn calc_thermal_coupling(
    material_id: &str,
    temp_c: Option<f64>,
    measured_hot_expansion_factor: Option<f64>,
) -> Result<ThermalCouplingResult, String> {
    let mat = get_material_profile(material_id)?;
    let t_c = match temp_c {
        Some(v) => require_finite("temp_c", v)?,
        None => mat.recommended_temp_c,
    };

    let delta_t = (t_c - mat.ref_temp_c).clamp(-90.0, 120.0);
    let denom = (1.0 + mat.melt_alpha_v_per_k * delta_t).max(0.75);
    let melt_density = (mat.solid_density_g_cm3 * 0.995).min(mat.melt_density_ref_g_cm3 / denom);
    let pvt_factor = (mat.solid_density_g_cm3 / melt_density).sqrt();

    let temp_k = (t_c + 273.15).max(350.0);
    let ref_k = mat.ref_temp_c + 273.15;
    let shift_exp = (mat.activation_energy_j_mol / GAS_CONSTANT_R) * (1.0 / temp_k - 1.0 / ref_k);
    let shift_factor = shift_exp.exp().clamp(0.25, 3.0);
    let sr_t = mat.ref_recoverable_strain * shift_factor;
    let visco_factor = (1.0 + 0.25 * sr_t * sr_t).powf(1.0 / 6.0);

    let (total_factor, provenance) = if let Some(m_fac_raw) = measured_hot_expansion_factor {
        let m_fac = require_finite("measured_hot_expansion_factor", m_fac_raw)?;
        if !(0.98..=1.20).contains(&m_fac) {
            return Err(format!(
                "measured_hot_expansion_factor={m_fac} 越出合法物理范围 [0.98, 1.20]"
            ));
        }
        (m_fac, "spool_measured_override".to_string())
    } else {
        (
            pvt_factor * visco_factor * mat.quench_retention,
            mat.thermal_expansion_provenance.clone(),
        )
    };

    let (t_min, t_max) = mat.temp_window_c;
    let window = if t_c < t_min {
        "COLD"
    } else if t_c <= t_max {
        "GOLDEN"
    } else {
        "WARM_RISK"
    };

    Ok(ThermalCouplingResult {
        material_id: mat.material_id,
        temp_c: t_c,
        melt_density_g_cm3: melt_density,
        pvt_factor,
        visco_factor,
        quench_retention: mat.quench_retention,
        total_factor,
        total_expansion_pct: (total_factor - 1.0) * 100.0,
        thermal_window_status: window.to_string(),
        brand_key: mat.brand_key,
        expansion_provenance: provenance,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StrandThermalCalibrationReport {
    pub material_id: String,
    pub brand_key: Option<String>,
    pub method: String,
    pub temp_c: f64,
    pub estimated_total_factor: f64,
    pub estimated_expansion_pct: f64,
    pub pvt_factor: Option<f64>,
    pub visco_factor_bridge: Option<f64>,
    pub input_value: f64,
    pub provisional: bool,
    pub provenance: String,
    pub note: String,
}

pub fn calibrate_thermal_factor_from_free_air_strand(
    measured_diameter_mm: f64,
    material_id: &str,
    temp_c: Option<f64>,
    nozzle_diameter_mm: f64,
) -> Result<StrandThermalCalibrationReport, String> {
    let d_meas = require_finite("measured_diameter_mm", measured_diameter_mm)?;
    let dn = require_finite("nozzle_diameter_mm", nozzle_diameter_mm)?;
    if dn <= 0.0 {
        return Err(format!("nozzle_diameter_mm 必须 > 0, 收到 {dn}"));
    }
    if !(0.80 * dn..=1.60 * dn).contains(&d_meas) {
        return Err(format!(
            "measured_diameter_mm={d_meas} 越出合理测量范围 [{:.3}, {:.3}] mm",
            0.80 * dn,
            1.60 * dn
        ));
    }
    let mat = get_material_profile(material_id)?;
    let tc = calc_thermal_coupling(material_id, temp_c, None)?;
    let b_exit_hot =
        (d_meas / dn) * (mat.solid_density_g_cm3 / tc.melt_density_g_cm3).powf(1.0 / 3.0);
    let b_visco_br = 1.0 + 0.03 * (b_exit_hot - 1.0).max(0.0);
    let est_total = tc.pvt_factor * b_visco_br * mat.quench_retention;
    if !(0.98..=1.20).contains(&est_total) {
        return Err(format!(
            "自由垂丝推算热态倍率 B_total={est_total:.4} 越出合法物理范围 [0.98, 1.20]"
        ));
    }
    Ok(StrandThermalCalibrationReport {
        material_id: mat.material_id,
        brand_key: mat.brand_key,
        method: "free_air_strand_estimate".into(),
        temp_c: tc.temp_c,
        estimated_total_factor: round_n(est_total, 6),
        estimated_expansion_pct: round_n((est_total - 1.0) * 100.0, 4),
        pvt_factor: Some(round_n(tc.pvt_factor, 6)),
        visco_factor_bridge: Some(round_n(b_visco_br, 6)),
        input_value: d_meas,
        provisional: true,
        provenance: "free_air_strand_micrometer + tait_pvt_density_ratio".into(),
        note: format!(
            "由自由垂丝实测径 {d_meas:.3} mm (D_n={dn} mm, B_exit_hot={b_exit_hot:.4}) 结合 PVT 密度比推算"
        ),
    })
}

pub fn calibrate_thermal_factor_from_tangent_coupon(
    k_tangent_measured: f64,
    material_id: &str,
    temp_c: Option<f64>,
    layer_height_mm: f64,
    solid_infill_width_mm: f64,
    filament_flow_ratio: f64,
    flow_ratio_mode: FlowRatioMode,
) -> Result<StrandThermalCalibrationReport, String> {
    let k_m = require_finite("k_tangent_measured", k_tangent_measured)?;
    let h = require_finite("layer_height_mm", layer_height_mm)?;
    let w = require_finite("solid_infill_width_mm", solid_infill_width_mm)?;
    let fr = require_finite("filament_flow_ratio", filament_flow_ratio)?;
    if !(0.50..=1.80).contains(&k_m) {
        return Err(format!(
            "k_tangent_measured={k_m} 越出合理范围 [0.50, 1.80]"
        ));
    }
    if h <= 0.0 || w <= h || fr <= 0.0 {
        return Err("层高、线宽(>层高)与 flow_ratio 均须 > 0".into());
    }
    let mat = get_material_profile(material_id)?;
    if mat.is_elastomer {
        return Err(format!(
            "{} 为弹性体 (is_elastomer=True), 桥接相切硬丝反解公式不适用 (BRG-13 fail-closed)",
            mat.material_id
        ));
    }
    let t_c = match temp_c {
        Some(v) => require_finite("temp_c", v)?,
        None => mat.recommended_temp_c,
    };
    let s = calc_rounded_rect_spacing(w, h)?;
    let f_eff = match flow_ratio_mode {
        FlowRatioMode::Calibrated => 1.0,
        FlowRatioMode::Gcode => fr,
    };
    let b_total = ((std::f64::consts::PI * s) / (4.0 * h * k_m * f_eff)).sqrt();
    if !(0.98..=1.20).contains(&b_total) {
        return Err(format!(
            "反解热态倍率 B_total={b_total:.4} 越出合法物理范围 [0.98, 1.20]"
        ));
    }
    Ok(StrandThermalCalibrationReport {
        material_id: mat.material_id,
        brand_key: mat.brand_key,
        method: "tangent_coupon_measured".into(),
        temp_c: t_c,
        estimated_total_factor: round_n(b_total, 6),
        estimated_expansion_pct: round_n((b_total - 1.0) * 100.0, 4),
        pvt_factor: None,
        visco_factor_bridge: None,
        input_value: k_m,
        provisional: false,
        provenance: "spool_measured_override".into(),
        note: format!(
            "由背光零缝桥接相切试片 k={k_m:.4} (W={w}, H={h}, mode={}) 无假设闭式反解",
            flow_ratio_mode.as_str()
        ),
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgePhysicsReport {
    pub material_id: String,
    pub nozzle_diameter_mm: f64,
    pub layer_height_mm: f64,
    pub solid_infill_width_mm: f64,
    pub nozzle_temp_c: f64,
    pub filament_flow_ratio: f64,
    pub flow_ratio_mode: String,
    pub spacing_mm: f64,
    pub base_area_mm2: f64,
    pub bridge_flow: f64,
    pub cold_tangent_flow: f64,
    pub coupled_tangent_flow: f64,
    pub cold_wire_diameter_mm: f64,
    pub thermal_wire_diameter_mm: f64,
    pub wire_gap_mm: f64,
    pub anchor_volume_ratio: f64,
    pub anchor_overflow_pct: f64,
    pub internal_bridge_bead_mm: f64,
    pub internal_bridge_spacing_mm: f64,
    pub internal_bridge_anchor_overflow_pct: f64,
    pub thin_layer_bridge_hazard: bool,
    pub thermal: ThermalCouplingResult,
    pub status: String,
    pub gcode_coupled_tangent_flow: f64,
    pub gcode_e_multiplier: f64,
    pub ambient_chamber_temp_c: f64,
    pub ambient_cooling_margin_k: f64,
}

#[allow(clippy::too_many_arguments)]
pub fn solve_bridge_physics(
    material_id: &str,
    nozzle_diameter_mm: f64,
    layer_height_mm: f64,
    solid_infill_width_mm: f64,
    bridge_flow: Option<f64>,
    filament_flow_ratio: f64,
    flow_ratio_mode: FlowRatioMode,
    nozzle_temp_c: Option<f64>,
    measured_hot_expansion_factor: Option<f64>,
    ambient: Option<&AmbientEnvironment>,
) -> Result<BridgePhysicsReport, String> {
    let dn = require_finite("nozzle_diameter_mm", nozzle_diameter_mm)?;
    let lh = require_finite("layer_height_mm", layer_height_mm)?;
    let sw = require_finite("solid_infill_width_mm", solid_infill_width_mm)?;
    let fr = require_finite("filament_flow_ratio", filament_flow_ratio)?;
    if let Some(bf) = bridge_flow {
        let _ = require_finite("bridge_flow", bf)?;
    }
    if let Some(nt) = nozzle_temp_c {
        let _ = require_finite("nozzle_temp_c", nt)?;
    }
    if dn <= 0.0 || lh <= 0.0 || sw <= 0.0 {
        return Err("喷嘴直径、层高、实心线宽均须 > 0".into());
    }
    if fr <= 0.0 {
        return Err("filament_flow_ratio 必须 > 0".into());
    }

    let mat = get_material_profile(material_id)?;
    if mat.is_elastomer {
        return Err(format!(
            "软质弹性体 {:?} (is_elastomer=True) 无自支撑刚性且具粘弹滞后, 严禁套用硬性热塑性零间隙桥接流量解 (请缩短跨度或改用支撑)",
            mat.material_id
        ));
    }

    let f_eff = match flow_ratio_mode {
        FlowRatioMode::Calibrated => 1.0,
        FlowRatioMode::Gcode => fr,
    };
    let thermal = calc_thermal_coupling(material_id, nozzle_temp_c, measured_hot_expansion_factor)?;
    let amb_state = resolve_ambient_state(ambient, 70.0)?;

    let spacing = calc_rounded_rect_spacing(sw, lh)?;
    let base_area = spacing * lh;

    let round_tangent_flow = |eff_fr: f64| -> f64 {
        let raw_k = (spacing / (FOUR_OVER_PI * lh * eff_fr))
            / (thermal.total_factor * thermal.total_factor);
        let ki = (raw_k * 100.0).round_ties_even() as i64;
        let mut kf = ki as f64 / 100.0;
        let chk_d = (FOUR_OVER_PI * (base_area * kf * eff_fr).max(1e-9)).sqrt();
        if spacing - chk_d * thermal.total_factor > 0.0005 {
            kf = (ki + 1) as f64 / 100.0;
        }
        kf
    };

    let k_coupled = round_tangent_flow(f_eff);
    let k_gcode = round_tangent_flow(fr);

    let denom = FOUR_OVER_PI * lh * f_eff;
    let cold_tangent_raw = spacing / denom;
    let k_cold_int = (cold_tangent_raw * 100.0).round_ties_even() as i64;
    let mut k_cold = k_cold_int as f64 / 100.0;
    if spacing - (FOUR_OVER_PI * (base_area * k_cold * f_eff).max(1e-9)).sqrt() > 0.0005 {
        k_cold = (k_cold_int + 1) as f64 / 100.0;
    }

    let k = bridge_flow.unwrap_or(k_coupled);
    if k <= 0.0 {
        return Err(format!("bridge_flow 必须 > 0, 收到 {k}"));
    }

    let actual_area = base_area * k * f_eff;
    let d_cold = (FOUR_OVER_PI * actual_area.max(1e-9)).sqrt();
    let d_thermal = d_cold * thermal.total_factor;
    let wire_gap = spacing - d_thermal;

    let anchor_ratio = k * f_eff;
    let anchor_overflow_pct = (anchor_ratio - 1.0) * 100.0;

    let d_ib = k.sqrt() * dn;
    let s_ib = d_ib + BAMBU_THICK_BRIDGE_EXTRA_SPACING_MM;
    let a_ib = std::f64::consts::FRAC_PI_4 * (dn * dn) * k * f_eff;
    let ib_anchor_overflow_pct = (a_ib / (s_ib * lh) - 1.0) * 100.0;
    let thin_hazard = lh < (0.45 * dn - 1e-6);

    let status = if wire_gap <= 0.0005 {
        if anchor_overflow_pct <= 5.0 && thermal.thermal_window_status == "GOLDEN" && !thin_hazard {
            "DOUBLE_ZERO"
        } else if anchor_overflow_pct <= 25.0 && !thin_hazard {
            "TANGENT_OK"
        } else {
            "PLOW_DANGER"
        }
    } else if wire_gap > 0.03 || (wire_gap / spacing) > 0.09 {
        "GAP_SPLIT"
    } else {
        "MICRO_GAP"
    };

    Ok(BridgePhysicsReport {
        material_id: thermal.material_id.clone(),
        nozzle_diameter_mm: dn,
        layer_height_mm: lh,
        solid_infill_width_mm: sw,
        nozzle_temp_c: thermal.temp_c,
        filament_flow_ratio: fr,
        flow_ratio_mode: flow_ratio_mode.as_str().to_string(),
        spacing_mm: spacing,
        base_area_mm2: base_area,
        bridge_flow: k,
        cold_tangent_flow: k_cold,
        coupled_tangent_flow: k_coupled,
        cold_wire_diameter_mm: d_cold,
        thermal_wire_diameter_mm: d_thermal,
        wire_gap_mm: wire_gap,
        anchor_volume_ratio: anchor_ratio,
        anchor_overflow_pct,
        internal_bridge_bead_mm: d_ib,
        internal_bridge_spacing_mm: s_ib,
        internal_bridge_anchor_overflow_pct: ib_anchor_overflow_pct,
        thin_layer_bridge_hazard: thin_hazard,
        thermal,
        status: status.to_string(),
        gcode_coupled_tangent_flow: k_gcode,
        gcode_e_multiplier: round_n(k * fr, 4),
        ambient_chamber_temp_c: amb_state.t_chamber_c,
        ambient_cooling_margin_k: round_n(mat.glass_transition_c - amb_state.t_chamber_c, 3),
    })
}

pub fn solve_optimal_bridge_band_width(
    layer_height_mm: f64,
    material_id: &str,
    nozzle_diameter_mm: f64,
    nozzle_temp_c: Option<f64>,
    filament_flow_ratio: f64,
    flow_ratio_mode: FlowRatioMode,
) -> Result<BridgePhysicsReport, String> {
    if layer_height_mm <= 0.0 || nozzle_diameter_mm <= 0.0 {
        return Err("layer_height_mm 与 nozzle_diameter_mm 必须 > 0".into());
    }
    let w_lo = round_n(0.825 * nozzle_diameter_mm, 3).max(round_n(1.55 * layer_height_mm, 3));
    let mut w_hi = round_n(1.125 * nozzle_diameter_mm, 2).min(round_n(1.80 * layer_height_mm, 2));
    if w_hi < w_lo {
        w_hi = w_lo;
    }
    let lo_c = (w_lo * 100.0).round_ties_even() as i64;
    let hi_c = (w_hi * 100.0).round_ties_even() as i64;
    let mut best: Option<BridgePhysicsReport> = None;

    for wc in lo_c..=hi_c {
        let rep = solve_bridge_physics(
            material_id,
            nozzle_diameter_mm,
            layer_height_mm,
            wc as f64 / 100.0,
            None,
            filament_flow_ratio,
            flow_ratio_mode,
            nozzle_temp_c,
            None,
            None,
        )?;
        let replace_best = match &best {
            None => true,
            Some(cur) => {
                let rank = |r: &BridgePhysicsReport| -> (u8, f64, u8, f64) {
                    let s = match r.status.as_str() {
                        "DOUBLE_ZERO" => 0,
                        "TANGENT_OK" => 1,
                        _ => 2,
                    };
                    let sign = if r.anchor_overflow_pct <= 0.0 { 0 } else { 1 };
                    (
                        s,
                        r.anchor_overflow_pct.abs(),
                        sign,
                        r.internal_bridge_anchor_overflow_pct,
                    )
                };
                rank(&rep) < rank(cur)
            }
        };
        if replace_best {
            best = Some(rep);
        }
    }
    best.ok_or_else(|| "无合法桥接带宽候选".into())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeSealingLayerEntry {
    pub layer_offset: i32,
    pub role: String,
    pub layer_height_mm: f64,
    pub solid_line_width_mm: f64,
    pub speed_mm_s: f64,
    pub outer_wall_speed_mm_s: f64,
    pub thick_bridges: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BridgeSealingPlanReport {
    pub material_id: String,
    pub brand_key: Option<String>,
    pub bridge_kind: String,
    pub span_mm: f64,
    pub consolidated_infill: bool,
    pub bridge_layer_h_mm: f64,
    pub bridge_line_width_mm: f64,
    pub sealing_layer_h_mm: f64,
    pub recovery_solid_width_mm: f64,
    pub bridge_flow_calibrated: f64,
    pub bridge_flow_gcode: f64,
    pub bridge_speed_mm_s: f64,
    pub outer_wall_speed_mm_s: f64,
    pub ramp_speed_mm_s: f64,
    pub narrow_lock_total_layers: i32,
    pub post_bridge_narrow_layers: i32,
    pub total_slow_sealing_layers: i32,
    pub post_narrow_slow_recovery_layers: i32,
    pub ramp_layers: i32,
    pub t_therm_mm: f64,
    pub t_flex_mm: f64,
    pub t_req_mm: f64,
    pub chamber_temp_c: f64,
    pub stiffness_ratio_after_narrow: f64,
    pub stiffness_ratio_after_slow: f64,
    pub layer_schedule: Vec<BridgeSealingLayerEntry>,
}

#[allow(clippy::too_many_arguments)]
pub fn solve_bridge_sealing_plan(
    material_id: &str,
    bridge_kind: &str,
    span_mm: Option<f64>,
    consolidated_infill: bool,
    nozzle_diameter_mm: f64,
    bridge_layer_h_mm: f64,
    bridge_line_width_mm: Option<f64>,
    sealing_layer_h_mm: Option<f64>,
    nozzle_temp_c: Option<f64>,
    filament_flow_ratio: Option<f64>,
    outer_wall_speed_mm_s: f64,
    cruise_solid_speed_mm_s: f64,
    bridge_speed_mm_s: f64,
    measured_hot_expansion_factor: Option<f64>,
    ambient: Option<&AmbientEnvironment>,
) -> Result<BridgeSealingPlanReport, String> {
    let mat = get_material_profile(material_id)?;
    if mat.is_elastomer {
        return Err(format!(
            "软质弹性体 {:?} (is_elastomer=True) 不适用硬性热塑性桥接封顶模型",
            mat.material_id
        ));
    }
    if bridge_kind != "internal" && bridge_kind != "external" {
        return Err(format!(
            "bridge_kind 必须为 'internal' 或 'external', 收到 {bridge_kind:?}"
        ));
    }
    let hb = require_finite("bridge_layer_h_mm", bridge_layer_h_mm)?;
    let dn = require_finite("nozzle_diameter_mm", nozzle_diameter_mm)?;
    if hb < INTERNAL_BRIDGE_MIN_SAFE_LAYER_H_MM - 1e-9 {
        return Err(format!(
            "bridge_layer_h_mm={hb} < 安全桥接层高下限 {INTERNAL_BRIDGE_MIN_SAFE_LAYER_H_MM} mm"
        ));
    }
    let hs = match sealing_layer_h_mm {
        Some(v) => require_finite("sealing_layer_h_mm", v)?,
        None => hb,
    };
    if hs <= 0.0 {
        return Err(format!("sealing_layer_h_mm 必须 > 0, 收到 {hs}"));
    }

    let bench = lookup_benchmark_defaults(&mat.material_id);
    let fr = filament_flow_ratio.unwrap_or_else(|| bench.map_or(0.95, |b| b.flow_ratio));
    let t_noz =
        nozzle_temp_c.unwrap_or_else(|| bench.map_or(mat.recommended_temp_c, |b| b.nozzle_temp_c));

    let wb = match bridge_line_width_mm {
        Some(w) => require_finite("bridge_line_width_mm", w)?,
        None => {
            solve_optimal_bridge_band_width(
                hb,
                material_id,
                dn,
                Some(t_noz),
                fr,
                FlowRatioMode::Calibrated,
            )?
            .solid_infill_width_mm
        }
    };
    let brg_phys = solve_bridge_physics(
        material_id,
        dn,
        hb,
        wb,
        None,
        fr,
        FlowRatioMode::Calibrated,
        Some(t_noz),
        measured_hot_expansion_factor,
        ambient,
    )?;

    let amb_state = resolve_ambient_state(ambient, 70.0)?;
    let t0_air = amb_state.t_chamber_c;
    let sub_heat_offset = if mat.material_id.to_ascii_uppercase().contains("PLA") {
        12.0
    } else {
        20.0
    };
    let t0_sub = t0_air + sub_heat_offset;
    let stickiness = mat.metal_stickiness;
    let l_eff = match span_mm {
        Some(v) => {
            let lv = require_finite("span_mm", v)?;
            if lv <= 0.0 {
                return Err(format!("span_mm 必须 > 0, 收到 {lv}"));
            }
            lv
        }
        None => {
            if bridge_kind == "internal" && consolidated_infill {
                2.25
            } else if bridge_kind == "internal" {
                4.95
            } else {
                15.0
            }
        }
    };

    let soft_offset = match stickiness {
        MetalStickiness::High => 30.0,
        MetalStickiness::Medium => 35.0,
        MetalStickiness::Low => 45.0,
    };
    let t_soft = mat.glass_transition_c + soft_offset;
    let alpha_cond = if bridge_kind == "internal" && consolidated_infill {
        0.85
    } else {
        1.0
    };
    let h_th = hs.max(0.75 * hb);
    let t_therm = alpha_cond * h_th * ((t_noz - t_soft) / (t_soft - t0_sub).max(15.0)).max(0.2);

    let c_stick = match stickiness {
        MetalStickiness::High => 1.12,
        MetalStickiness::Medium => 1.05,
        MetalStickiness::Low => 0.92,
    };
    let c_mod = (1.0 + 2.5 * mat.fiber_volume_fraction).powf(-1.0 / 3.0);
    let t_flex = (0.45 * c_stick * c_mod * (l_eff.max(1.5) / 5.0).powf(0.35)).min(0.85);

    let t_req = (hb + hs).max(t_therm).max(t_flex).min(0.85);
    let n_slow_raw = (((t_req - hb) / hs - 1e-9).ceil() as i32).max(1);

    let narrow_total = if stickiness == MetalStickiness::High
        || stickiness == MetalStickiness::Medium
        || (bridge_kind == "external" && l_eff >= 12.0)
    {
        3
    } else {
        2
    };
    let post_narrow = narrow_total - 1;
    let mut n_slow = post_narrow.max(n_slow_raw);
    if ambient.is_some() && !amb_state.is_nominal {
        let lookup_k = mat.brand_key.as_deref().unwrap_or(&mat.material_id);
        let adj_amb = solve_ambient_process_adjustments(
            lookup_k, ambient, None, None, true, 18.0, "unknown", 70.0, 8.0,
        )?;
        if adj_amb.extra_bridge_sealing_layers > 0 {
            let t0_nom_sub = NOMINAL_CHAMBER_TEMP_C + sub_heat_offset;
            let t_therm_nom =
                alpha_cond * h_th * ((t_noz - t_soft) / (t_soft - t0_nom_sub).max(15.0)).max(0.2);
            let t_req_nom = (hb + hs).max(t_therm_nom).max(t_flex).min(0.85);
            let n_slow_nom = post_narrow.max((((t_req_nom - hb) / hs - 1e-9).ceil() as i32).max(1));
            n_slow = n_slow.max(n_slow_nom + adj_amb.extra_bridge_sealing_layers);
        }
    }
    let post_narrow_slow = (n_slow - post_narrow).max(0);
    let ramp_layers = if (bridge_kind == "external" && l_eff >= 12.0)
        || (bridge_kind == "internal"
            && !consolidated_infill
            && stickiness == MetalStickiness::High)
    {
        1
    } else {
        0
    };

    let recovery_w = calc_safe_thin_layer_wall_width(hs, dn, 0.45, 3.70, None)?;
    let ow_speed = calc_iso_volumetric_speed(hb, 0.20, outer_wall_speed_mm_s, 0.45, 25.0, 75.0)?;
    let ramp_speed = round_n((0.45 * cruise_solid_speed_mm_s).min(40.0), 1);

    let mut schedule = vec![BridgeSealingLayerEntry {
        layer_offset: 0,
        role: "bridge_layer".into(),
        layer_height_mm: hb,
        solid_line_width_mm: wb,
        speed_mm_s: bridge_speed_mm_s,
        outer_wall_speed_mm_s: ow_speed,
        thick_bridges: false,
    }];
    for off in 1..=post_narrow {
        schedule.push(BridgeSealingLayerEntry {
            layer_offset: off,
            role: "narrow_orthogonal_lock".into(),
            layer_height_mm: hb,
            solid_line_width_mm: wb,
            speed_mm_s: bridge_speed_mm_s,
            outer_wall_speed_mm_s: ow_speed,
            thick_bridges: false,
        });
    }
    let dwell_rec_v = calc_post_bridge_dwell_recovery_speed(material_id, hs, dn, 0.36)?;
    for off in (post_narrow + 1)..=n_slow {
        schedule.push(BridgeSealingLayerEntry {
            layer_offset: off,
            role: "slow_recovery_compaction".into(),
            layer_height_mm: hs,
            solid_line_width_mm: recovery_w,
            speed_mm_s: bridge_speed_mm_s.max(dwell_rec_v),
            outer_wall_speed_mm_s,
            thick_bridges: false,
        });
    }
    if ramp_layers > 0 {
        schedule.push(BridgeSealingLayerEntry {
            layer_offset: n_slow + 1,
            role: "speed_ramp".into(),
            layer_height_mm: hs,
            solid_line_width_mm: recovery_w,
            speed_mm_s: ramp_speed,
            outer_wall_speed_mm_s,
            thick_bridges: false,
        });
    }

    let t_after_narrow = hb * (narrow_total as f64);
    let t_after_slow = t_after_narrow + hs * (post_narrow_slow as f64);
    let stiff_narrow = round_n((t_after_narrow / hb).powi(3), 1);
    let stiff_slow = round_n((t_after_slow / hb).powi(3), 1);

    Ok(BridgeSealingPlanReport {
        material_id: mat.material_id,
        brand_key: mat.brand_key,
        bridge_kind: bridge_kind.to_string(),
        span_mm: round_n(l_eff, 3),
        consolidated_infill,
        bridge_layer_h_mm: hb,
        bridge_line_width_mm: wb,
        sealing_layer_h_mm: hs,
        recovery_solid_width_mm: recovery_w,
        bridge_flow_calibrated: brg_phys.coupled_tangent_flow,
        bridge_flow_gcode: brg_phys.gcode_coupled_tangent_flow,
        bridge_speed_mm_s,
        outer_wall_speed_mm_s: ow_speed,
        ramp_speed_mm_s: ramp_speed,
        narrow_lock_total_layers: narrow_total,
        post_bridge_narrow_layers: post_narrow,
        total_slow_sealing_layers: n_slow,
        post_narrow_slow_recovery_layers: post_narrow_slow,
        ramp_layers,
        t_therm_mm: round_n(t_therm, 4),
        t_flex_mm: round_n(t_flex, 4),
        t_req_mm: round_n(t_req, 4),
        chamber_temp_c: t0_air,
        stiffness_ratio_after_narrow: stiff_narrow,
        stiffness_ratio_after_slow: stiff_slow,
        layer_schedule: schedule,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChamberThermalGateReport {
    pub material_id: String,
    pub brand_key: Option<String>,
    pub enclosure_state: String,
    pub indoor_temp_c: f64,
    pub bed_temp_c: f64,
    pub estimated_chamber_temp_c: f64,
    pub chamber_safe_window_c: (f64, f64),
    pub aux_fan_pct: Option<f64>,
    pub passed: bool,
    pub gate_code: String,
    pub failures: Vec<String>,
    pub warnings: Vec<String>,
    pub detail: String,
}

pub fn evaluate_chamber_thermal_gate(
    material_id: &str,
    bed_temp_c: f64,
    enclosure_state: &str,
    ambient: Option<&AmbientEnvironment>,
    aux_fan_pct: Option<f64>,
) -> Result<ChamberThermalGateReport, String> {
    let eta = match enclosure_state {
        "open_frame" => 0.08,
        "door_open_or_lid_vented" => 0.12,
        "enclosed_exhaust_100" => 0.25,
        "enclosed_sealed_warm" => 0.52,
        other => {
            return Err(format!(
                "enclosure_state 必须属于 [door_open_or_lid_vented, enclosed_exhaust_100, enclosed_sealed_warm, open_frame], 收到 {other:?}"
            ));
        }
    };
    let bed_t = require_finite("bed_temp_c", bed_temp_c)?;
    let mat = get_material_profile(material_id)?;
    let amb_state = resolve_ambient_state(ambient, bed_t)?;
    let t_indoor = amb_state.t_ambient_c;
    let t_ch = match ambient.and_then(|a| a.chamber_temp_c) {
        Some(tc) => tc,
        None => t_indoor + eta * (bed_t - t_indoor).max(0.0),
    };

    let mut failures = Vec::new();
    let mut warnings = Vec::new();
    let mut gate_code = "CHAMBER-OK".to_string();
    let label = mat.brand_key.as_deref().unwrap_or(&mat.material_id);

    let safe_win = if mat.is_elastomer || mat.glass_transition_c <= 62.0 {
        let t_max = if mat.is_elastomer {
            38.0
        } else {
            (mat.glass_transition_c - 15.0).max(38.0)
        };
        if t_ch > t_max + 1e-6 {
            gate_code = "CHAMBER-01".to_string();
            failures.push(format!(
                "CHAMBER-01: {label} (Tg={}°C) 在 {enclosure_state} 下估算仓温 T_ch={t_ch:.1}°C > 安全上限 {t_max:.1}°C (热蠕变软化堵头风险! 必须开门/掀顶盖或开启 100% 排风降温)",
                mat.glass_transition_c
            ));
        } else if enclosure_state == "enclosed_sealed_warm" {
            gate_code = "CHAMBER-01".to_string();
            failures.push(format!(
                "CHAMBER-01: {label} (Tg={}°C) 处于封闭闷仓状态 (enclosed_sealed_warm, 当前估算 T_ch={t_ch:.1}°C, 长时打印必蓄热逼近/越过 安全上限 {t_max:.1}°C 引发热蠕变软化堵头! 必须开门/掀顶盖或开启 100% 排风)",
                mat.glass_transition_c
            ));
        } else if t_ch > t_max - 3.0 {
            warnings.push(format!(
                "CHAMBER-01-WARN: {label} 估算仓温 T_ch={t_ch:.1}°C 逼近上限 {t_max:.1}°C, 建议敞门或掀开顶盖防热蠕变"
            ));
        }
        (15.0, t_max)
    } else if matches!(mat.material_id.as_str(), "ABS" | "ASA" | "PA" | "PA-CF") {
        if matches!(enclosure_state, "open_frame" | "door_open_or_lid_vented") {
            gate_code = "CHAMBER-02".to_string();
            failures.push(format!(
                "CHAMBER-02: {label} 为高收缩闷仓工程料, 当前 {enclosure_state} (T_ch≈{t_ch:.1}°C < 40°C) 必致翘曲层裂, 必须关门闷仓预热"
            ));
        } else if t_ch < 40.0 - 1e-6 {
            warnings.push(format!(
                "CHAMBER-02-WARN: {label} 估算仓温 T_ch={t_ch:.1}°C < 40°C, 建议热床预热保温 10~15 min 抬升仓温后再开打"
            ));
        }
        if let Some(af) = aux_fan_pct
            && af > 1e-6
        {
            gate_code = "CHAMBER-02".to_string();
            failures.push(format!(
                "CHAMBER-02: {label} 严禁开启辅助侧吹风扇 (当前 {af}% > 0%)"
            ));
        }
        (40.0, 65.0)
    } else {
        if t_ch > 48.0 + 1e-6 {
            gate_code = "CHAMBER-01".to_string();
            failures.push(format!(
                "CHAMBER-01: {label} 估算仓温 T_ch={t_ch:.1}°C > 48°C, 建议开满 100% 排风防悬垂过热与软化粘嘴"
            ));
        }
        (20.0, 48.0)
    };

    let passed = failures.is_empty();
    let detail = if passed {
        format!(
            "[PASS] {label} ({enclosure_state}): T_ch={t_ch:.1}°C ∈ [{:.0}, {:.0}]°C",
            safe_win.0, safe_win.1
        )
    } else {
        format!("[FAIL:{gate_code}] {}", failures.join("; "))
    };

    Ok(ChamberThermalGateReport {
        material_id: mat.material_id,
        brand_key: mat.brand_key,
        enclosure_state: enclosure_state.to_string(),
        indoor_temp_c: round_n(t_indoor, 2),
        bed_temp_c: round_n(bed_t, 2),
        estimated_chamber_temp_c: round_n(t_ch, 2),
        chamber_safe_window_c: safe_win,
        aux_fan_pct,
        passed,
        gate_code,
        failures,
        warnings,
        detail,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HdtServiceGateReport {
    pub material_id: String,
    pub brand_key: Option<String>,
    pub hdt_045mpa_c: Option<f64>,
    pub service_temp_max_c: f64,
    pub print_intent: String,
    pub thermal_margin_c: Option<f64>,
    pub min_required_margin_c: f64,
    pub passed: bool,
    pub gate_code: String,
    pub failures: Vec<String>,
    pub warnings: Vec<String>,
    pub detail: String,
}

pub fn evaluate_hdt_service_gate(
    material_id: &str,
    service_temp_max_c: f64,
    print_intent: &str,
    min_margin_c: f64,
) -> Result<HdtServiceGateReport, String> {
    let t_srv = require_finite("service_temp_max_c", service_temp_max_c)?;
    let margin_req = require_finite("min_margin_c", min_margin_c)?;
    let mat = get_material_profile(material_id)?;
    let label = mat
        .brand_key
        .as_deref()
        .unwrap_or(&mat.material_id)
        .to_string();

    if mat.is_elastomer {
        let msg = format!(
            "HDT-01-ELASTOMER: {label} 为热塑性弹性体 (无刚性 HDT), 服役温度 {t_srv}°C 需重点核验压缩永久变形与软化蠕变"
        );
        return Ok(HdtServiceGateReport {
            material_id: mat.material_id,
            brand_key: mat.brand_key,
            hdt_045mpa_c: None,
            service_temp_max_c: t_srv,
            print_intent: print_intent.to_string(),
            thermal_margin_c: None,
            min_required_margin_c: margin_req,
            passed: true,
            gate_code: "HDT-01-ELASTOMER".into(),
            failures: Vec::new(),
            warnings: vec![msg.clone()],
            detail: msg,
        });
    }

    let hdt_c = mat
        .hdt_045mpa_c
        .unwrap_or_else(|| (mat.glass_transition_c - 3.0).max(40.0));
    let margin = round_n(hdt_c - t_srv, 2);
    let mut failures = Vec::new();
    let mut warnings = Vec::new();
    let mut gate_code = "HDT-OK".to_string();

    if margin < margin_req - 1e-6 {
        if print_intent == "prototype_fit_test" {
            gate_code = "HDT-01-PROTOTYPE-EXEMPT".to_string();
            warnings.push(format!(
                "HDT-01-PROTOTYPE-EXEMPT: {label} HDT={hdt_c}°C 不足以胜任 {t_srv}°C 正式服役 (裕度 {margin:+.1}K < {margin_req}K); 已按 prototype_fit_test 试装打样放行, 严禁投入高温实服!"
            ));
        } else {
            gate_code = "HDT-01".to_string();
            failures.push(format!(
                "HDT-01: {label} 官方 HDT(0.45MPa)={hdt_c}°C 相对服役最高温 {t_srv}°C 裕度仅 {margin:+.1}K < 安全下限 {margin_req}K (必然软化蠕变变形! 如仅做尺寸试装请显式声明 --intent prototype_fit_test, 否则请换 PETG/PETG-CF/ABS/ASA/PA6-CF)"
            ));
        }
    }

    let passed = failures.is_empty();
    let detail = if passed {
        format!("[PASS:{gate_code}] {label} HDT={hdt_c}°C vs T_srv={t_srv}°C (Δ={margin:+.1}K)")
    } else {
        format!("[FAIL:{gate_code}] {}", failures[0])
    };

    Ok(HdtServiceGateReport {
        material_id: mat.material_id,
        brand_key: mat.brand_key,
        hdt_045mpa_c: Some(hdt_c),
        service_temp_max_c: t_srv,
        print_intent: print_intent.to_string(),
        thermal_margin_c: Some(margin),
        min_required_margin_c: margin_req,
        passed,
        gate_code,
        failures,
        warnings,
        detail,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TemperatureCouplingReport {
    pub material_id: String,
    pub from_temp_c: f64,
    pub to_temp_c: f64,
    pub delta_temp_c: f64,
    pub from_window_status: String,
    pub to_window_status: String,
    pub stick_warn_threshold_c: f64,
    pub below_stick_warn_threshold: bool,
    pub arrhenius_relax_shift: f64,
    pub viscosity_increase_pct: f64,
    pub from_melt_density_g_cm3: f64,
    pub to_melt_density_g_cm3: f64,
    pub from_pvt_factor: f64,
    pub to_pvt_factor: f64,
    pub from_visco_factor: f64,
    pub to_visco_factor: f64,
    pub from_total_factor: f64,
    pub to_total_factor: f64,
    pub from_expansion_pct: f64,
    pub to_expansion_pct: f64,
    pub expansion_delta_rel_pct: f64,
    pub shrink_delta_rel_threshold_pct: f64,
    pub shrink_within_threshold: bool,
    pub derived_mvs_mm3s: f64,
    pub provisional: bool,
}

pub fn evaluate_temperature_coupling(
    material_id: &str,
    from_temp_c: f64,
    to_temp_c: f64,
    max_volumetric_speed_mm3s: Option<f64>,
) -> Result<TemperatureCouplingReport, String> {
    let mat = get_material_profile(material_id)?;
    let from_t = require_finite("from_temp_c", from_temp_c)?;
    let to_t = require_finite("to_temp_c", to_temp_c)?;
    let bench = lookup_benchmark_defaults(&mat.material_id);
    let mvs = max_volumetric_speed_mm3s.unwrap_or_else(|| {
        bench.map_or(mat.max_volumetric_speed_04mm, |b| {
            b.max_volumetric_speed_mm3s
        })
    });
    let mat_lookup = mat.brand_key.as_deref().unwrap_or(&mat.material_id);
    let from_tc = calc_thermal_coupling(mat_lookup, Some(from_t), None)?;
    let to_tc = calc_thermal_coupling(mat_lookup, Some(to_t), None)?;

    let from_k = (from_t + 273.15).max(350.0);
    let to_k = (to_t + 273.15).max(350.0);
    let shift_raw = (mat.activation_energy_j_mol / GAS_CONSTANT_R) * (1.0 / to_k - 1.0 / from_k);
    let arrhenius_relax_shift = shift_raw.exp().clamp(0.25, 3.0);
    let viscosity_increase_pct = (arrhenius_relax_shift - 1.0) * 100.0;

    let expansion_delta_rel_pct = if from_tc.total_factor != 0.0 {
        (to_tc.total_factor - from_tc.total_factor) / from_tc.total_factor * 100.0
    } else {
        0.0
    };
    let shrink_within_threshold =
        expansion_delta_rel_pct.abs() <= TEMP_SHRINK_DELTA_REL_THRESHOLD_PCT;
    let derived_mvs = round_n(mvs / arrhenius_relax_shift, 2);

    Ok(TemperatureCouplingReport {
        material_id: mat.material_id,
        from_temp_c: from_t,
        to_temp_c: to_t,
        delta_temp_c: to_t - from_t,
        from_window_status: from_tc.thermal_window_status,
        to_window_status: to_tc.thermal_window_status,
        stick_warn_threshold_c: TEMP_NOZZLE_STICK_WARN_C,
        below_stick_warn_threshold: to_t < TEMP_NOZZLE_STICK_WARN_C,
        arrhenius_relax_shift,
        viscosity_increase_pct,
        from_melt_density_g_cm3: from_tc.melt_density_g_cm3,
        to_melt_density_g_cm3: to_tc.melt_density_g_cm3,
        from_pvt_factor: from_tc.pvt_factor,
        to_pvt_factor: to_tc.pvt_factor,
        from_visco_factor: from_tc.visco_factor,
        to_visco_factor: to_tc.visco_factor,
        from_total_factor: from_tc.total_factor,
        to_total_factor: to_tc.total_factor,
        from_expansion_pct: from_tc.total_expansion_pct,
        to_expansion_pct: to_tc.total_expansion_pct,
        expansion_delta_rel_pct,
        shrink_delta_rel_threshold_pct: TEMP_SHRINK_DELTA_REL_THRESHOLD_PCT,
        shrink_within_threshold,
        derived_mvs_mm3s: derived_mvs,
        provisional: true,
    })
}
