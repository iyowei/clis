use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::physics::ambient::{AmbientEnvironment, resolve_ambient_state};
use crate::physics::ilf_buildup::{derive_scarf_physics_closed_form, solve_anti_stringing_budget};
use crate::physics::materials::{
    calc_bead_weld_metrics, find_brand_profile, get_build_plate_profile, get_material_profile,
};
use crate::physics::mechanics_speed::{
    get_overhang_cooling_spec, get_warping_material_spec, plate_adhesion_factor,
    solve_overhang_cooling_coupling, solve_warping_risk_budget,
};
use crate::physics::thermal_bridge::{FlowRatioMode, solve_bridge_physics};
use crate::physics::{
    BRIDGE_SANDWICH_SPEED_MM_S, BRIDGE_SANDWICH_WIDTH_MM, GAS_CONSTANT_R,
    OVERHANG_CONVECTION_CF_GAIN, OVERHANG_CONVECTION_H0_W_M2K, OVERHANG_FAN_TAU_S,
    THIN_LAYER_ASPECT_TRIGGER_W_H, require_finite, round_n,
};

pub const INTERLAYER_ENV_BOUNDARY_LAYER_MM: f64 = 12.0;
pub const GRAETZ_INLET_TEMP_C: f64 = 50.0;
pub const GRAETZ_DEFAULT_MELT_ZONE_HF_MM: f64 = 22.0;
pub const GRAETZ_DEFAULT_MELT_ZONE_STD_MM: f64 = 16.0;
pub const GRAETZ_MAX_CORE_TEMP_DROP_NEAT_C: f64 = 8.0;
pub const GRAETZ_MAX_CORE_TEMP_DROP_CF_C: f64 = 5.0;

pub const WOOL_REFERENCE_WELD_NECK_RATIO: f64 = 0.656;
pub const WOOL_REFERENCE_LINE_WIDTH_MM: f64 = 0.45;
pub const WOOL_REFERENCE_LAYER_HEIGHT_MM: f64 = 0.20;
pub const WOOL_REFERENCE_Z_HEIGHT_MM: f64 = 20.0;
pub const WOOL_LAYER_TIME_REF_S: f64 = 10.0;
pub const WOOL_WELD_EXIT_WEIGHT: f64 = 0.65;
pub const WOOL_WELD_SUBSTRATE_WEIGHT: f64 = 0.35;
pub const AUX_FAN_CONVECTION_WEIGHT: f64 = 0.65;

pub const DLM_LENGTH_SCALE_REF_MM: f64 = 100.0;
pub const DLM_LENGTH_SCALE_EXPONENT: f64 = 0.65;
pub const DLM_PEEL_COUPLING_KAPPA: f64 = 0.20;
pub const DLM_STEP_PILKEY_C: f64 = 0.186;
pub const DLM_STEP_PILKEY_P: f64 = 0.71;
pub const DLM_STEP_ROOT_FLOOR_MM: f64 = 0.20;
pub const DLM_DEFAULT_MIN_SF: f64 = 1.35;
pub const DLM_DRAFT_FAN_COEFF: f64 = 0.35;
pub const DLM_RELAX_CF_OR_SEMICRYST: f64 = 0.70;
pub const DLM_RELAX_AMORPHOUS: f64 = 0.55;

pub const FAN_COOLING_LAYER_TIME_MIN_OPT_S: f64 = 12.0;
pub const ANNEAL_CREDIT_HARD_LOCK: f64 = 1.0;
pub const PASSIVE_CHAMBER_TOLERANCE_C: f64 = 6.0;

pub const CANONICAL_ILA_MATERIALS: &[&str] = &[
    "bambu_petg_cf",
    "PETG-CF",
    "polymaker_petg",
    "PETG",
    "PLA",
    "PLA-CF",
    "ABS",
    "ASA",
    "PA",
    "PA-CF",
    "TPU",
];

fn require_positive(name: &str, v: f64) -> Result<f64, String> {
    let fv = require_finite(name, v)?;
    if fv <= 0.0 {
        return Err(format!("参数 {name}={fv} 必须严格 > 0"));
    }
    Ok(fv)
}

fn require_nonneg(name: &str, v: f64) -> Result<f64, String> {
    let fv = require_finite(name, v)?;
    if fv < 0.0 {
        return Err(format!("参数 {name}={fv} 不能为负"));
    }
    Ok(fv)
}

fn require_percent(name: &str, v: f64) -> Result<f64, String> {
    let fv = require_finite(name, v)?;
    if !(0.0..=100.0).contains(&fv) {
        return Err(format!("参数 {name}={fv} 必须落入 [0, 100]%"));
    }
    Ok(fv)
}

pub fn require_anneal_credit_locked(anneal_credit: f64) -> Result<f64, String> {
    let val = require_finite("anneal_credit", anneal_credit)?;
    if (val - ANNEAL_CREDIT_HARD_LOCK).abs() > 1e-12 {
        return Err(format!(
            "ILA/DLM-RT-01 硬锁违例: anneal_credit={val:?} != 1.0；全链路仅认自然冷却出仓态 (as_printed)，严禁退火赊账虚抬层间强度"
        ));
    }
    Ok(ANNEAL_CREDIT_HARD_LOCK)
}

fn require_identifier(name: &str, val: &str) -> Result<String, String> {
    let mut chars = val.chars();
    let Some(first) = chars.next() else {
        return Err(format!("参数 {name}={val:?} 必须为合法标识符"));
    };
    let valid_first = first.is_ascii_alphabetic() || first == '_';
    let valid_rest = chars.all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !valid_first || !valid_rest {
        return Err(format!("参数 {name}={val:?} 必须为合法标识符"));
    }
    Ok(val.to_string())
}

pub fn is_high_residual_infill(infill_pattern: &str) -> bool {
    let norm = infill_pattern.trim().to_ascii_lowercase().replace('_', "");
    matches!(
        norm.as_str(),
        "grid" | "rectilinear" | "alignedrectilinear" | "triangles" | "solid"
    )
}

pub fn resolve_infill_residual_stress_factor(infill_pattern: &str) -> Result<f64, String> {
    let trimmed = infill_pattern.trim();
    if trimmed.is_empty() {
        return Err("infill_pattern 必须为非空字符串".into());
    }
    let norm = trimmed.to_ascii_lowercase().replace('_', "");
    let raw = trimmed.to_ascii_lowercase();
    let lookup = |k: &str| -> Option<f64> {
        match k {
            "gyroid" | "crosshatch" | "cross-hatch" | "3dhoneycomb" | "3d honeycomb" => Some(0.72),
            "cubic" | "adaptivecubic" | "supportcubic" | "honeycomb" => Some(0.85),
            "grid" | "rectilinear" | "alignedrectilinear" | "triangles" | "tri-hexagon"
            | "solid" | "monotonic" | "monotonicline" | "concentric" => Some(1.00),
            _ => None,
        }
    };
    lookup(&norm)
        .or_else(|| lookup(&raw))
        .ok_or_else(|| format!("未标定的填充拓扑 {infill_pattern:?}"))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InterlayerAdhesionMaterialSpec {
    pub material_key: String,
    pub alpha_th_mm2_s: f64,
    pub t_rec_c: f64,
    pub t_stick_deg_c: f64,
    pub u_fan_min_safe: f64,
    pub u_fan_bond_cap: f64,
    pub u_fan_recommended: f64,
    pub u_fan_short_floor: f64,
    pub u_fan_max_cap: f64,
    pub u_fan_max_recommended: f64,
    pub aux_fan_max_pct: f64,
    pub alpha_cte_ppm_k: f64,
    pub t_lock_c: f64,
    pub t_solid_c: f64,
    pub eps_cryst: f64,
    pub no_cooling_first_layers_min: usize,
    pub chamber_temp_window_c: (f64, f64),
    pub anneal_guidance: String,
    pub alpha_rep: f64,
    pub eta_floor: f64,
    pub f_relax: f64,
    pub max_core_temp_drop_c: f64,
    pub e_xy_mpa: f64,
    pub nu_xy: f64,
    pub sigma_z_0_mpa: f64,
    pub tau_peel0_mpa: f64,
    pub is_cf: bool,
    pub is_semicrystalline: bool,
    pub provisional_pending_s7_physical: bool,
}

struct IlaSeed {
    key: &'static str,
    u_fan_min_safe: f64,
    u_fan_bond_cap: f64,
    u_fan_short_floor: f64,
    u_fan_max_recommended: f64,
    eps_cryst: f64,
    no_cooling_first_layers_min: usize,
    chamber_temp_window_c: (f64, f64),
    anneal_guidance: &'static str,
    nu_xy: f64,
    sigma_xy_allow_mpa: f64,
    base_z_strength_ratio: f64,
    is_semicrystalline: bool,
}

const ILA_SEEDS: &[IlaSeed] = &[
    IlaSeed {
        key: "bambu_petg_cf",
        u_fan_min_safe: 10.0,
        u_fan_bond_cap: 30.0,
        u_fan_short_floor: 50.0,
        u_fan_max_recommended: 54.0,
        eps_cryst: 0.0,
        no_cooling_first_layers_min: 3,
        chamber_temp_window_c: (28.0, 42.0),
        anneal_guidance: "非门禁参考(零赊账): 仅亚 Tg 应力松弛 65–72°C (超 Tg 必塌变)",
        nu_xy: 0.35,
        sigma_xy_allow_mpa: 37.0,
        base_z_strength_ratio: 0.38,
        is_semicrystalline: false,
    },
    IlaSeed {
        key: "PETG-CF",
        u_fan_min_safe: 10.0,
        u_fan_bond_cap: 30.0,
        u_fan_short_floor: 50.0,
        u_fan_max_recommended: 60.0,
        eps_cryst: 0.0,
        no_cooling_first_layers_min: 3,
        chamber_temp_window_c: (28.0, 42.0),
        anneal_guidance: "非门禁参考(零赊账): 仅亚 Tg 应力松弛 65–72°C (超 Tg 必塌变)",
        nu_xy: 0.35,
        sigma_xy_allow_mpa: 48.0,
        base_z_strength_ratio: 0.38,
        is_semicrystalline: false,
    },
    IlaSeed {
        key: "polymaker_petg",
        u_fan_min_safe: 15.0,
        u_fan_bond_cap: 45.0,
        u_fan_short_floor: 40.0,
        u_fan_max_recommended: 60.0,
        eps_cryst: 0.0,
        no_cooling_first_layers_min: 3,
        chamber_temp_window_c: (28.0, 42.0),
        anneal_guidance: "非门禁参考(零赊账): 仅亚 Tg 应力松弛 65–72°C",
        nu_xy: 0.36,
        sigma_xy_allow_mpa: 42.0,
        base_z_strength_ratio: 0.58,
        is_semicrystalline: false,
    },
    IlaSeed {
        key: "PETG",
        u_fan_min_safe: 15.0,
        u_fan_bond_cap: 45.0,
        u_fan_short_floor: 40.0,
        u_fan_max_recommended: 65.0,
        eps_cryst: 0.0,
        no_cooling_first_layers_min: 3,
        chamber_temp_window_c: (28.0, 42.0),
        anneal_guidance: "非门禁参考(零赊账): 仅亚 Tg 应力松弛 65–72°C",
        nu_xy: 0.36,
        sigma_xy_allow_mpa: 42.0,
        base_z_strength_ratio: 0.58,
        is_semicrystalline: false,
    },
    IlaSeed {
        key: "PLA",
        u_fan_min_safe: 50.0,
        u_fan_bond_cap: 100.0,
        u_fan_short_floor: 80.0,
        u_fan_max_recommended: 100.0,
        eps_cryst: 0.0005,
        no_cooling_first_layers_min: 1,
        chamber_temp_window_c: (20.0, 36.0),
        anneal_guidance: "非门禁参考(零赊账): 70–85°C 结晶退火存在高缩畸变风险，须保形夹具",
        nu_xy: 0.35,
        sigma_xy_allow_mpa: 52.0,
        base_z_strength_ratio: 0.55,
        is_semicrystalline: false,
    },
    IlaSeed {
        key: "PLA-CF",
        u_fan_min_safe: 50.0,
        u_fan_bond_cap: 100.0,
        u_fan_short_floor: 80.0,
        u_fan_max_recommended: 100.0,
        eps_cryst: 0.0004,
        no_cooling_first_layers_min: 2,
        chamber_temp_window_c: (20.0, 38.0),
        anneal_guidance: "非门禁参考(零赊账): 70–85°C 结晶退火 (CF 降缩但脆性略升)",
        nu_xy: 0.34,
        sigma_xy_allow_mpa: 50.0,
        base_z_strength_ratio: 0.40,
        is_semicrystalline: false,
    },
    IlaSeed {
        key: "ABS",
        u_fan_min_safe: 0.0,
        u_fan_bond_cap: 15.0,
        u_fan_short_floor: 30.0,
        u_fan_max_recommended: 40.0,
        eps_cryst: 0.0,
        no_cooling_first_layers_min: 4,
        chamber_temp_window_c: (40.0, 60.0),
        anneal_guidance: "非门禁参考(零赊账): 仅亚 Tg 应力松弛 85–95°C",
        nu_xy: 0.35,
        sigma_xy_allow_mpa: 38.0,
        base_z_strength_ratio: 0.56,
        is_semicrystalline: false,
    },
    IlaSeed {
        key: "ASA",
        u_fan_min_safe: 0.0,
        u_fan_bond_cap: 15.0,
        u_fan_short_floor: 25.0,
        u_fan_max_recommended: 35.0,
        eps_cryst: 0.0,
        no_cooling_first_layers_min: 4,
        chamber_temp_window_c: (45.0, 65.0),
        anneal_guidance: "非门禁参考(零赊账): 仅亚 Tg 应力松弛 90–98°C",
        nu_xy: 0.35,
        sigma_xy_allow_mpa: 37.0,
        base_z_strength_ratio: 0.54,
        is_semicrystalline: false,
    },
    IlaSeed {
        key: "PA",
        u_fan_min_safe: 0.0,
        u_fan_bond_cap: 10.0,
        u_fan_short_floor: 20.0,
        u_fan_max_recommended: 40.0,
        eps_cryst: 0.0060,
        no_cooling_first_layers_min: 4,
        chamber_temp_window_c: (45.0, 65.0),
        anneal_guidance: "非门禁参考(零赊账): 干箱 80–100°C 结晶退火后需调湿恢复韧性",
        nu_xy: 0.38,
        sigma_xy_allow_mpa: 55.0,
        base_z_strength_ratio: 0.52,
        is_semicrystalline: true,
    },
    IlaSeed {
        key: "PA-CF",
        u_fan_min_safe: 0.0,
        u_fan_bond_cap: 15.0,
        u_fan_short_floor: 20.0,
        u_fan_max_recommended: 30.0,
        eps_cryst: 0.0030,
        no_cooling_first_layers_min: 4,
        chamber_temp_window_c: (45.0, 65.0),
        anneal_guidance: "非门禁参考(零赊账): 干箱 80–100°C 结晶退火 (按官方 TDS)",
        nu_xy: 0.35,
        sigma_xy_allow_mpa: 70.0,
        base_z_strength_ratio: 0.42,
        is_semicrystalline: true,
    },
    IlaSeed {
        key: "TPU",
        u_fan_min_safe: 15.0,
        u_fan_bond_cap: 55.0,
        u_fan_short_floor: 30.0,
        u_fan_max_recommended: 60.0,
        eps_cryst: 0.0010,
        no_cooling_first_layers_min: 2,
        chamber_temp_window_c: (20.0, 38.0),
        anneal_guidance: "非门禁参考(零赊账): 通常免退火 (60–70°C 轻度去应力)",
        nu_xy: 0.45,
        sigma_xy_allow_mpa: 18.0,
        base_z_strength_ratio: 0.75,
        is_semicrystalline: false,
    },
];

fn build_ila_spec(seed: &IlaSeed) -> Result<InterlayerAdhesionMaterialSpec, String> {
    let mat = get_material_profile(seed.key)?;
    let ohc = get_overhang_cooling_spec(seed.key)?;
    let warp = get_warping_material_spec(seed.key)?;
    let ast_key = match seed.key {
        "PETG-CF" => "bambu_petg_cf",
        "PETG" => "polymaker_petg",
        other => other,
    };
    let ast = solve_anti_stringing_budget(ast_key)?;

    let rho_kg_m3 = mat.solid_density_g_cm3 * 1000.0;
    let alpha_th_mm2_s =
        (ohc.thermal_conductivity_w_mk / (rho_kg_m3 * ohc.specific_heat_j_kgk)) * 1.0e6;
    let t_stick_deg_c = ast.temp_range_c.1.min(mat.temp_window_c.1);

    let is_cf = mat.fiber_volume_fraction > 0.0;
    let alpha_rep = if is_cf || seed.is_semicrystalline {
        0.28
    } else {
        0.25
    };
    let eta_floor = if is_cf || seed.is_semicrystalline || seed.key == "ABS" {
        0.45
    } else {
        0.50
    };
    let f_relax = if is_cf || seed.is_semicrystalline {
        DLM_RELAX_CF_OR_SEMICRYST
    } else {
        DLM_RELAX_AMORPHOUS
    };
    let max_core_drop = if is_cf {
        GRAETZ_MAX_CORE_TEMP_DROP_CF_C
    } else {
        GRAETZ_MAX_CORE_TEMP_DROP_NEAT_C
    };

    let e_xy_mpa = if seed.key == "bambu_petg_cf" {
        find_brand_profile("bambu_petg_cf")
            .and_then(|p| p.flexural_modulus_mpa)
            .unwrap_or(warp.modulus_mpa)
    } else {
        warp.modulus_mpa
    };

    let sigma_z_0_mpa = seed.sigma_xy_allow_mpa * seed.base_z_strength_ratio;

    Ok(InterlayerAdhesionMaterialSpec {
        material_key: seed.key.to_string(),
        alpha_th_mm2_s: round_n(alpha_th_mm2_s, 6),
        t_rec_c: mat.recommended_temp_c,
        t_stick_deg_c,
        u_fan_min_safe: seed.u_fan_min_safe,
        u_fan_bond_cap: seed.u_fan_bond_cap,
        u_fan_recommended: ohc.normal_fan_min_ref_pct as f64,
        u_fan_short_floor: seed.u_fan_short_floor,
        u_fan_max_cap: mat.max_normal_fan_speed_pct as f64,
        u_fan_max_recommended: seed.u_fan_max_recommended,
        aux_fan_max_pct: warp.aux_fan_max_pct,
        alpha_cte_ppm_k: round_n(warp.alpha_lin_per_k * 1.0e6, 3),
        t_lock_c: warp.t_lock_c,
        t_solid_c: ohc.t_solid_c,
        eps_cryst: seed.eps_cryst,
        no_cooling_first_layers_min: seed.no_cooling_first_layers_min,
        chamber_temp_window_c: seed.chamber_temp_window_c,
        anneal_guidance: seed.anneal_guidance.to_string(),
        alpha_rep,
        eta_floor,
        f_relax,
        max_core_temp_drop_c: max_core_drop,
        e_xy_mpa,
        nu_xy: seed.nu_xy,
        sigma_z_0_mpa: round_n(sigma_z_0_mpa, 4),
        tau_peel0_mpa: warp.tau_peel0_mpa,
        is_cf,
        is_semicrystalline: seed.is_semicrystalline,
        provisional_pending_s7_physical: true,
    })
}

pub fn get_interlayer_adhesion_spec(
    material: &str,
) -> Result<InterlayerAdhesionMaterialSpec, String> {
    let raw = material.trim();
    if raw.is_empty() {
        return Err("material 不能为空".into());
    }
    if let Some(seed) = ILA_SEEDS.iter().find(|s| s.key == raw) {
        return build_ila_spec(seed);
    }
    let mat = get_material_profile(raw)?;
    if let Some(bk) = mat.brand_key.as_deref()
        && let Some(seed) = ILA_SEEDS.iter().find(|s| s.key == bk)
    {
        return build_ila_spec(seed);
    }
    if let Some(seed) = ILA_SEEDS.iter().find(|s| s.key == mat.material_id) {
        return build_ila_spec(seed);
    }
    Err(format!("未标定的层间焊合材质: {material:?}"))
}

pub fn calc_graetz_core_temp_drop_c(
    volumetric_flow_mm3_s: f64,
    alpha_th_mm2_s: f64,
    hotend_melt_zone_mm: f64,
    nozzle_temp_c: f64,
    inlet_temp_c: f64,
) -> Result<f64, String> {
    let q = require_nonneg("volumetric_flow_mm3_s", volumetric_flow_mm3_s)?;
    let alpha = require_positive("alpha_th_mm2_s", alpha_th_mm2_s)?;
    let l_melt = require_positive("hotend_melt_zone_mm", hotend_melt_zone_mm)?;
    let t_noz = require_finite("nozzle_temp_c", nozzle_temp_c)?;
    let t_in = require_finite("inlet_temp_c", inlet_temp_c)?;
    if !(100.0..=450.0).contains(&t_noz) {
        return Err(format!(
            "nozzle_temp_c={t_noz} 越出合法区间 [100.0, 450.0] °C"
        ));
    }
    if q <= 1e-12 {
        return Ok(0.0);
    }
    let gz = (4.0 * q) / (std::f64::consts::PI * alpha * l_melt);
    let nu_m = 3.66 + (0.0668 * gz) / (1.0 + 0.04 * gz.powf(2.0 / 3.0));
    Ok((t_noz - t_in).max(0.0) * (-(4.0 * nu_m) / gz).exp())
}

pub fn calc_max_volumetric_flow_for_core_drop(
    alpha_th_mm2_s: f64,
    max_core_temp_drop_c: f64,
    nozzle_temp_c: f64,
    hotend_melt_zone_mm: f64,
    mvs_cap_mm3_s: f64,
) -> Result<f64, String> {
    let alpha = require_positive("alpha_th_mm2_s", alpha_th_mm2_s)?;
    let dt_max = require_positive("max_core_temp_drop_c", max_core_temp_drop_c)?;
    let t_noz = require_finite("nozzle_temp_c", nozzle_temp_c)?;
    let l_melt = require_positive("hotend_melt_zone_mm", hotend_melt_zone_mm)?;
    let mvs = require_positive("mvs_cap_mm3_s", mvs_cap_mm3_s)?;

    if calc_graetz_core_temp_drop_c(mvs, alpha, l_melt, t_noz, GRAETZ_INLET_TEMP_C)? <= dt_max {
        return Ok(mvs);
    }
    let mut lo = 0.0;
    let mut hi = mvs;
    for _ in 0..64 {
        let mid = 0.5 * (lo + hi);
        if calc_graetz_core_temp_drop_c(mid, alpha, l_melt, t_noz, GRAETZ_INLET_TEMP_C)? <= dt_max {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Ok(lo)
}

pub fn calc_bambu_effective_fan_pct(
    layer_time_s: f64,
    fan_min_pct: f64,
    fan_max_pct: f64,
    fan_cooling_layer_time_s: f64,
    slow_down_layer_time_s: f64,
) -> Result<f64, String> {
    let t_l = require_positive("layer_time_s", layer_time_s)?;
    let u_min = require_percent("fan_min_pct", fan_min_pct)?;
    let u_max = require_percent("fan_max_pct", fan_max_pct)?;
    let t_cool = require_positive("fan_cooling_layer_time_s", fan_cooling_layer_time_s)?;
    let t_sd = require_positive("slow_down_layer_time_s", slow_down_layer_time_s)?;
    if u_max < u_min - 1e-9 {
        return Err(format!(
            "fan_max_pct ({u_max}) 不能小于 fan_min_pct ({u_min})"
        ));
    }
    if t_cool < t_sd - 1e-9 {
        return Err(format!(
            "fan_cooling_layer_time_s ({t_cool}) 不能小于 slow_down_layer_time_s ({t_sd})"
        ));
    }
    let frac = if (t_cool - t_sd).abs() <= 1e-9 {
        if t_l < t_cool { 1.0 } else { 0.0 }
    } else {
        ((t_cool - t_l) / (t_cool - t_sd)).clamp(0.0, 1.0)
    };
    Ok(u_min + (u_max - u_min) * frac)
}

pub fn calc_normal_convection_h_w_m2k(u_fan_pct: f64, aux_fan_pct: f64) -> Result<f64, String> {
    let u_f = require_percent("u_fan_pct", u_fan_pct)?;
    let u_a = require_percent("aux_fan_pct", aux_fan_pct)?;
    Ok(OVERHANG_CONVECTION_H0_W_M2K
        * (1.0
            + OVERHANG_CONVECTION_CF_GAIN * (u_f / 100.0).powf(0.8)
            + AUX_FAN_CONVECTION_WEIGHT * OVERHANG_CONVECTION_CF_GAIN * (u_a / 100.0).powf(0.8)))
}

/// Height-decayed passive chamber temperature field T_env(z).
/// Fixes SW-P0-02 cleanly by taking concrete f64 bed_temp_c and chamber_temp_c.
pub fn calc_height_decayed_env_temp_c(
    z_height_mm: f64,
    bed_temp_c: f64,
    chamber_temp_c: f64,
    t_solid_c: f64,
    boundary_layer_mm: f64,
) -> Result<f64, String> {
    let z = require_nonneg("z_height_mm", z_height_mm)?;
    let t_bed = require_finite("bed_temp_c", bed_temp_c)?;
    let t_ch = require_finite("chamber_temp_c", chamber_temp_c)?;
    let t_sol = require_finite("t_solid_c", t_solid_c)?;
    let l_th = require_positive("boundary_layer_mm", boundary_layer_mm)?;
    if !(0.0..=150.0).contains(&t_bed) {
        return Err(format!("bed_temp_c={t_bed} 越出合法区间 [0, 150] °C"));
    }
    if !(-30.0..=110.0).contains(&t_ch) {
        return Err(format!("chamber_temp_c={t_ch} 越出合法区间 [-30, 110] °C"));
    }
    let t_raw = t_ch + (t_bed - t_ch) * (-z / l_th).exp();
    Ok(t_raw.min(t_sol - 5.0))
}

pub fn calc_step_stress_concentration(
    gamma_area_jump: f64,
    step_radius_mm: f64,
    wall_thickness_mm: f64,
) -> Result<f64, String> {
    let gamma_a = require_finite("gamma_area_jump", gamma_area_jump)?;
    let r_step = require_nonneg("step_radius_mm", step_radius_mm)?;
    let t_wall = require_positive("wall_thickness_mm", wall_thickness_mm)?;
    if !(0.0..1.0).contains(&gamma_a) {
        return Err(format!("gamma_area_jump={gamma_a} 必须落入 [0, 1)"));
    }
    if gamma_a == 0.0 {
        return Ok(1.0);
    }
    let r_eff = r_step.max(DLM_STEP_ROOT_FLOOR_MM);
    Ok(1.0 + gamma_a * DLM_STEP_PILKEY_C * (t_wall / r_eff).powf(DLM_STEP_PILKEY_P))
}

#[allow(clippy::too_many_arguments)]
fn calc_normal_solidification_time_s(
    rho_kg_m3: f64,
    specific_heat_j_kgk: f64,
    line_width_mm: f64,
    layer_height_mm: f64,
    t_exit_c: f64,
    t_solid_c: f64,
    t_env_c: f64,
    u_fan_pct: f64,
    aux_fan_pct: f64,
) -> Result<f64, String> {
    if t_exit_c <= t_solid_c + 1e-9 {
        return Ok(0.0);
    }
    let a_bead_mm2 = (line_width_mm - layer_height_mm) * layer_height_mm
        + std::f64::consts::FRAC_PI_4 * layer_height_mm * layer_height_mm;
    let p_norm_mm = (line_width_mm - layer_height_mm) + std::f64::consts::PI * layer_height_mm;
    let h_val = calc_normal_convection_h_w_m2k(u_fan_pct, aux_fan_pct)?;
    let cap_per_p = (rho_kg_m3 * specific_heat_j_kgk * a_bead_mm2 * 1.0e-3) / p_norm_mm;
    Ok((cap_per_p / h_val) * ((t_exit_c - t_env_c) / (t_solid_c - t_env_c)).ln())
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThermalHealingReport {
    pub material: String,
    pub d_h: f64,
    pub dt_core_c: f64,
    pub t_exit_c: f64,
    pub t_env_z_c: f64,
    pub t_sub_c: f64,
    pub t_weld_c: f64,
    pub t_solid_s: f64,
    pub u_fan_effective_pct: f64,
    pub anneal_credit: f64,
    pub provisional_pending_s7_physical: bool,
}

#[derive(Debug, Clone)]
pub struct ThermalHealingParams<'a> {
    pub material: &'a str,
    pub nozzle_temp_c: Option<f64>,
    pub bed_temp_c: Option<f64>,
    pub chamber_temp_c: Option<f64>,
    pub z_height_mm: f64,
    pub layer_time_s: f64,
    pub fan_min_pct: Option<f64>,
    pub fan_max_pct: Option<f64>,
    pub fan_cooling_layer_time_s: f64,
    pub slow_down_layer_time_s: f64,
    pub aux_fan_pct: f64,
    pub volumetric_flow_mm3_s: f64,
    pub line_width_mm: f64,
    pub layer_height_mm: f64,
    pub hotend_melt_zone_mm: f64,
    pub anneal_credit: f64,
}

impl<'a> ThermalHealingParams<'a> {
    pub fn default_for(material: &'a str) -> Self {
        Self {
            material,
            nozzle_temp_c: None,
            bed_temp_c: None,
            chamber_temp_c: None,
            z_height_mm: 20.0,
            layer_time_s: 25.0,
            fan_min_pct: None,
            fan_max_pct: None,
            fan_cooling_layer_time_s: 18.0,
            slow_down_layer_time_s: 6.0,
            aux_fan_pct: 0.0,
            volumetric_flow_mm3_s: 6.0,
            line_width_mm: 0.45,
            layer_height_mm: 0.20,
            hotend_melt_zone_mm: GRAETZ_DEFAULT_MELT_ZONE_HF_MM,
            anneal_credit: ANNEAL_CREDIT_HARD_LOCK,
        }
    }
}

pub fn calc_interlayer_thermal_healing(
    p: &ThermalHealingParams<'_>,
) -> Result<ThermalHealingReport, String> {
    require_anneal_credit_locked(p.anneal_credit)?;

    let spec = get_interlayer_adhesion_spec(p.material)?;
    let mat = get_material_profile(&spec.material_key)?;
    let ohc = get_overhang_cooling_spec(&spec.material_key)?;
    let warp = get_warping_material_spec(&spec.material_key)?;

    let t_noz = match p.nozzle_temp_c {
        Some(v) => require_finite("nozzle_temp_c", v)?,
        None => spec.t_rec_c,
    };
    if !(100.0..=450.0).contains(&t_noz) {
        return Err(format!(
            "nozzle_temp_c={t_noz} 越出合法打印温度区间 [100.0, 450.0] °C"
        ));
    }
    if t_noz <= ohc.t_solid_c + 1.0 {
        return Err(format!(
            "nozzle_temp_c={t_noz} 必须高于材料凝固温 t_solid_c={} °C",
            ohc.t_solid_c
        ));
    }

    let t_bed = match p.bed_temp_c {
        Some(v) => require_finite("bed_temp_c", v)?,
        None => warp.t_bed_ref_c,
    };
    let t_ch = match p.chamber_temp_c {
        Some(v) => require_finite("chamber_temp_c", v)?,
        None => ohc.t_chamber_ref_c,
    };
    let z_mm = require_nonneg("z_height_mm", p.z_height_mm)?;
    let t_l = require_positive("layer_time_s", p.layer_time_s)?;
    let t_cool = require_positive("fan_cooling_layer_time_s", p.fan_cooling_layer_time_s)?;
    let t_sd = require_positive("slow_down_layer_time_s", p.slow_down_layer_time_s)?;
    let u_aux = require_percent("aux_fan_pct", p.aux_fan_pct)?;
    let q_flow = require_nonneg("volumetric_flow_mm3_s", p.volumetric_flow_mm3_s)?;
    let w_mm = require_positive("line_width_mm", p.line_width_mm)?;
    let h_mm = require_positive("layer_height_mm", p.layer_height_mm)?;
    let l_melt = require_positive("hotend_melt_zone_mm", p.hotend_melt_zone_mm)?;

    if w_mm <= h_mm + 1e-9 {
        return Err(format!(
            "line_width_mm={w_mm} 必须严格 > layer_height_mm={h_mm}"
        ));
    }

    let u_min = match p.fan_min_pct {
        Some(v) => require_percent("fan_min_pct", v)?,
        None => spec.u_fan_recommended,
    };
    let u_max = match p.fan_max_pct {
        Some(v) => require_percent("fan_max_pct", v)?,
        None => u_min.max(spec.u_fan_max_recommended),
    };

    let u_eff = calc_bambu_effective_fan_pct(t_l, u_min, u_max, t_cool, t_sd)?;
    let dt_core = calc_graetz_core_temp_drop_c(
        q_flow,
        spec.alpha_th_mm2_s,
        l_melt,
        t_noz,
        GRAETZ_INLET_TEMP_C,
    )?;
    let t_exit = t_noz - dt_core;
    let t_env_z = calc_height_decayed_env_temp_c(
        z_mm,
        t_bed,
        t_ch,
        ohc.t_solid_c,
        INTERLAYER_ENV_BOUNDARY_LAYER_MM,
    )?;

    let rho_kg_m3 = mat.solid_density_g_cm3 * 1000.0;
    let t_env_ref = calc_height_decayed_env_temp_c(
        WOOL_REFERENCE_Z_HEIGHT_MM,
        warp.t_bed_ref_c,
        ohc.t_chamber_ref_c,
        ohc.t_solid_c,
        INTERLAYER_ENV_BOUNDARY_LAYER_MM,
    )?;
    let t_solid_ref = calc_normal_solidification_time_s(
        rho_kg_m3,
        ohc.specific_heat_j_kgk,
        WOOL_REFERENCE_LINE_WIDTH_MM,
        WOOL_REFERENCE_LAYER_HEIGHT_MM,
        spec.t_rec_c,
        ohc.t_solid_c,
        t_env_ref,
        spec.u_fan_recommended,
        0.0,
    )?;
    let tau_sub = 5.0_f64.max(2.5 * t_solid_ref);
    let t_sub_ref =
        t_env_ref + (ohc.t_solid_c - t_env_ref) * (-WOOL_LAYER_TIME_REF_S / tau_sub).exp();
    let t_weld_ref = WOOL_WELD_EXIT_WEIGHT * spec.t_rec_c + WOOL_WELD_SUBSTRATE_WEIGHT * t_sub_ref;

    let t_solid_cur = calc_normal_solidification_time_s(
        rho_kg_m3,
        ohc.specific_heat_j_kgk,
        w_mm,
        h_mm,
        t_exit,
        ohc.t_solid_c,
        t_env_z,
        u_eff,
        u_aux,
    )?;
    let t_sub = t_env_z + (ohc.t_solid_c - t_env_z) * (-t_l / tau_sub).exp();
    let t_weld = WOOL_WELD_EXIT_WEIGHT * t_exit + WOOL_WELD_SUBSTRATE_WEIGHT * t_sub;

    let d_h = if t_solid_cur <= 0.0 {
        spec.eta_floor
    } else {
        let arrh_exp = -(mat.activation_energy_j_mol / GAS_CONSTANT_R)
            * (1.0 / (t_weld + 273.15) - 1.0 / (t_weld_ref + 273.15));
        let i_rep = (t_solid_cur / t_solid_ref.max(1e-9)) * arrh_exp.clamp(-40.0, 40.0).exp();
        i_rep.powf(spec.alpha_rep).clamp(spec.eta_floor, 1.0)
    };

    Ok(ThermalHealingReport {
        material: spec.material_key,
        d_h: round_n(d_h, 6),
        dt_core_c: round_n(dt_core, 4),
        t_exit_c: round_n(t_exit, 4),
        t_env_z_c: round_n(t_env_z, 4),
        t_sub_c: round_n(t_sub, 4),
        t_weld_c: round_n(t_weld, 4),
        t_solid_s: round_n(t_solid_cur, 4),
        u_fan_effective_pct: round_n(u_eff, 4),
        anneal_credit: ANNEAL_CREDIT_HARD_LOCK,
        provisional_pending_s7_physical: true,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DelaminationGeometryInverseReport {
    pub source_pillar: String,
    pub evidence_gate: String,
    pub triggered: bool,
    pub stage: String,
    pub transition_kind: String,
    pub action_kind: String,
    pub param_key: String,
    pub current_value: f64,
    pub proposed_value: f64,
    pub delta_value: f64,
    pub unit: String,
    pub current_step_radius_mm: f64,
    pub proposed_step_transition_mm: f64,
    pub k_step_before: f64,
    pub k_step_after: f64,
    pub current_span_mm: f64,
    pub proposed_span_max_mm: f64,
    pub min_segments: usize,
    pub min_relief_slots: usize,
    pub sf_dlm_before: f64,
    pub sf_dlm_target: f64,
    pub predicted_sf_after: f64,
    pub feasible: bool,
    pub pareto_status: String,
    pub conflict_equation: Option<String>,
    pub closed_form_equation: String,
    pub alternative_actions: Vec<String>,
    pub provisional_pending_s7_physical: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn solve_delamination_geometry_inverse(
    sf_dlm_current: f64,
    sf_dlm_min: f64,
    wall_thickness_mm: f64,
    gamma_area_jump: f64,
    current_step_radius_mm: f64,
    max_step_radius_mm: f64,
    span_length_mm: f64,
    min_functional_span_mm: f64,
    step_normal_z: f64,
    outer_wall_width_mm: f64,
    param_key_step: &str,
    param_key_span: &str,
) -> Result<DelaminationGeometryInverseReport, String> {
    let sf_cur = require_positive("sf_dlm_current", sf_dlm_current)?;
    let sf_min = require_positive("sf_dlm_min", sf_dlm_min)?;
    let t_wall = require_positive("wall_thickness_mm", wall_thickness_mm)?;
    let gamma_a = require_finite("gamma_area_jump", gamma_area_jump)?;
    let r0 = require_nonneg("current_step_radius_mm", current_step_radius_mm)?;
    let r_max = require_nonneg("max_step_radius_mm", max_step_radius_mm)?;
    let l0 = require_positive("span_length_mm", span_length_mm)?;
    let l_func_min = require_positive("min_functional_span_mm", min_functional_span_mm)?;
    let n_z = require_finite("step_normal_z", step_normal_z)?;
    let w_ow = require_positive("outer_wall_width_mm", outer_wall_width_mm)?;
    let pk_step = require_identifier("param_key_step", param_key_step)?;
    let pk_span = require_identifier("param_key_span", param_key_span)?;

    if !(0.0..1.0).contains(&gamma_a) {
        return Err(format!("gamma_area_jump={gamma_a} 必须落入 [0, 1)"));
    }
    if gamma_a > 0.0 && r_max < r0 - 1e-12 {
        return Err(format!(
            "max_step_radius_mm ({r_max}) 不能小于 current_step_radius_mm ({r0})"
        ));
    }
    if gamma_a > 0.0 && n_z.abs() <= 1e-12 {
        return Err("存在截面台阶 (gamma_area_jump > 0) 时 step_normal_z 不能为 0".into());
    }

    let k0 = calc_step_stress_concentration(gamma_a, r0, t_wall)?;

    if sf_cur >= sf_min - 1e-12 {
        return Ok(DelaminationGeometryInverseReport {
            source_pillar: "dlm".into(),
            evidence_gate: "DLM-01".into(),
            triggered: false,
            stage: "none_already_safe".into(),
            transition_kind: "none".into(),
            action_kind: "none".into(),
            param_key: pk_span,
            current_value: l0,
            proposed_value: l0,
            delta_value: 0.0,
            unit: "mm".into(),
            current_step_radius_mm: r0,
            proposed_step_transition_mm: r0,
            k_step_before: k0,
            k_step_after: k0,
            current_span_mm: l0,
            proposed_span_max_mm: l0,
            min_segments: 1,
            min_relief_slots: 0,
            sf_dlm_before: sf_cur,
            sf_dlm_target: sf_min,
            predicted_sf_after: sf_cur,
            feasible: true,
            pareto_status: "FEASIBLE".into(),
            conflict_equation: None,
            closed_form_equation: "SF_DLM_current >= SF_DLM_min (no geometry change required)"
                .into(),
            alternative_actions: Vec::new(),
            provisional_pending_s7_physical: true,
        });
    }

    let rho_req = sf_cur / sf_min;
    let transition_kind = if gamma_a == 0.0 {
        "none"
    } else if n_z > 0.0 {
        "fillet"
    } else {
        "chamfer_45deg"
    };

    let slot_width_mm = round_n(2.0 * w_ow, 2);
    let slot_depth_mm = round_n(0.5 * t_wall, 2);
    let span_alternatives = vec![
        format!(
            "在非承力侧增设宽 {slot_width_mm:.2} mm (2*W_ow)、深 {slot_depth_mm:.2} mm (0.5*t_wall) 热应力释放槽"
        ),
        "采用 align_key + M3 热熔螺母模块化分体以截断连续热收缩直壁".to_string(),
    ];

    let (r_prop, k_prop, rho_res, stage) = if gamma_a > 0.0 {
        let k_req = k0 * rho_req;
        if k_req > 1.0 {
            let r_exact = t_wall
                * ((gamma_a * DLM_STEP_PILKEY_C) / (k_req - 1.0)).powf(1.0 / DLM_STEP_PILKEY_P);
            if r_exact <= r_max + 1e-12 {
                let r_prop = r_exact.min(r_max);
                let k_after = calc_step_stress_concentration(gamma_a, r_prop, t_wall)?;
                let sf_pred = sf_cur * (k0 / k_after);
                let alt_stage1 = if transition_kind == "chamfer_45deg" {
                    vec![format!(
                        "向下悬垂外台阶 (n_z={n_z} < 0) 强制采用 45° 过渡倒角 chamfer={r_prop:.3} mm (防 CLD-02 悬垂回归, 严禁输出 fillet)"
                    )]
                } else {
                    vec![format!(
                        "向上凹台阶 (n_z={n_z} > 0) 增设过渡圆角 fillet r_step_min={r_prop:.3} mm"
                    )]
                };
                return Ok(DelaminationGeometryInverseReport {
                    source_pillar: "dlm".into(),
                    evidence_gate: "DLM-01".into(),
                    triggered: true,
                    stage: "stage1_step_transition".into(),
                    transition_kind: transition_kind.into(),
                    action_kind: "set_min".into(),
                    param_key: pk_step,
                    current_value: r0,
                    proposed_value: r_prop,
                    delta_value: r_prop - r0,
                    unit: "mm".into(),
                    current_step_radius_mm: r0,
                    proposed_step_transition_mm: r_prop,
                    k_step_before: k0,
                    k_step_after: k_after,
                    current_span_mm: l0,
                    proposed_span_max_mm: l0,
                    min_segments: 1,
                    min_relief_slots: 0,
                    sf_dlm_before: sf_cur,
                    sf_dlm_target: sf_min,
                    predicted_sf_after: sf_pred,
                    feasible: true,
                    pareto_status: "FEASIBLE".into(),
                    conflict_equation: None,
                    closed_form_equation:
                        "r_step_min = t_wall * ((gamma_A * C_step) / (K_step_req - 1))^(1/p_step)"
                            .into(),
                    alternative_actions: alt_stage1,
                    provisional_pending_s7_physical: true,
                });
            }
        }
        let r_p = r0.max(r_max);
        let k_p = calc_step_stress_concentration(gamma_a, r_p, t_wall)?;
        (
            r_p,
            k_p,
            rho_req * (k0 / k_p),
            "stage2_cascade_step_and_span",
        )
    } else {
        (r0, 1.0, rho_req, "stage2_span_relief")
    };

    let l_span_max = l0 * rho_res.powf(1.0 / DLM_LENGTH_SCALE_EXPONENT);
    let n_seg_min = ((l0 / l_span_max.max(1e-12) - 1e-12).ceil() as usize).max(1);
    let n_slots_min = n_seg_min.saturating_sub(1);
    let sf_pred = sf_cur * (k0 / k_prop) * (l0 / l_span_max).powf(DLM_LENGTH_SCALE_EXPONENT);

    let feasible = l_span_max >= l_func_min - 1e-12;
    let pareto_status = if feasible {
        "FEASIBLE"
    } else {
        "PARETO_INFEASIBLE"
    };
    let conflict_eq = if feasible {
        None
    } else {
        Some(format!(
            "L_span_max ({l_span_max:.3} mm) < L_span_min_func ({l_func_min:.3} mm); SF_DLM_min={sf_min:.3} 不可放宽，请换低缩/高 Z 焊合材质或升温保温仓"
        ))
    };

    let mut extra_alts = Vec::new();
    if gamma_a > 0.0 {
        if transition_kind == "chamfer_45deg" {
            extra_alts.push(format!(
                "第 1 级已将向下悬垂外台阶 45° 倒角钳位至上限 chamfer={r_prop:.3} mm (K_step {k0:.3}->{k_prop:.3})"
            ));
        } else {
            extra_alts.push(format!(
                "第 1 级已将向上凹台阶圆角钳位至上限 fillet={r_prop:.3} mm (K_step {k0:.3}->{k_prop:.3})"
            ));
        }
    }
    extra_alts.extend(span_alternatives);
    if !feasible {
        extra_alts.push(
            "不可行早停 (PARETO_INFEASIBLE): 推荐更换低缩/高 Z 焊合材质或使用主动保温仓".into(),
        );
    }

    Ok(DelaminationGeometryInverseReport {
        source_pillar: "dlm".into(),
        evidence_gate: "DLM-01".into(),
        triggered: true,
        stage: stage.into(),
        transition_kind: transition_kind.into(),
        action_kind: "set_max".into(),
        param_key: pk_span,
        current_value: l0,
        proposed_value: l_span_max,
        delta_value: l_span_max - l0,
        unit: "mm".into(),
        current_step_radius_mm: r0,
        proposed_step_transition_mm: r_prop,
        k_step_before: k0,
        k_step_after: k_prop,
        current_span_mm: l0,
        proposed_span_max_mm: l_span_max,
        min_segments: n_seg_min,
        min_relief_slots: n_slots_min,
        sf_dlm_before: sf_cur,
        sf_dlm_target: sf_min,
        predicted_sf_after: sf_pred,
        feasible,
        pareto_status: pareto_status.into(),
        conflict_equation: conflict_eq,
        closed_form_equation:
            "L_span_max = L_0 * rho_res^(1 / m_L); N_seg_min = ceil(L_0 / L_span_max)".into(),
        alternative_actions: extra_alts,
        provisional_pending_s7_physical: true,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrosstalkCheckResult {
    pub code: String,
    pub passed: bool,
    pub margin: f64,
    pub unit: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecommendedAdhesionWindow {
    pub t_noz_c: f64,
    pub fan_min_pct: f64,
    pub fan_max_pct: f64,
    pub fan_cooling_layer_time_opt_s: f64,
    pub slow_down_layer_time_s: f64,
    pub aux_fan_pct: f64,
    pub no_cooling_first_layers_min: usize,
    pub max_inner_wall_q_mm3_s: f64,
    pub recommended_infill_patterns: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InterlayerAdhesionWindowReport {
    pub material: String,
    pub healing: ThermalHealingReport,
    pub eta_ila_as_printed: f64,
    pub d_h: f64,
    pub phi_neck: f64,
    pub dt_core_c: f64,
    pub t_exit_c: f64,
    pub t_env_z_c: f64,
    pub sigma_z_0_mpa: f64,
    pub sigma_z_eff_mpa: f64,
    pub thermal_strain_z: f64,
    pub chi_infill: f64,
    pub k_draft: f64,
    pub k_step: f64,
    pub sigma_res_mpa: f64,
    pub sigma_z_peel_mpa: f64,
    pub dlm_vulnerability_ratio: f64,
    pub sf_dlm: f64,
    pub min_dlm_sf: f64,
    pub sf_warp: f64,
    pub warp_status: String,
    pub warp_passed: bool,
    pub plate_adhesion_factor: f64,
    pub tau_bed_mpa: f64,
    pub no_cooling_first_layers: usize,
    pub no_cooling_first_layers_passed: bool,
    pub infill_pattern: String,
    pub infill_is_high_residual: bool,
    pub recommended_window: RecommendedAdhesionWindow,
    pub crosstalk_checks: BTreeMap<String, CrosstalkCheckResult>,
    pub all_crosstalk_passed: bool,
    pub dlm_passed: bool,
    pub ila_passed: bool,
    pub passed: bool,
    pub process_window_can_resolve_dlm: bool,
    pub geometry_inverse: Option<DelaminationGeometryInverseReport>,
    pub anneal_credit: f64,
    pub anneal_distortion_risk: String,
    pub provisional_pending_s7_physical: bool,
}

#[derive(Debug, Clone)]
pub struct InterlayerAdhesionWindowParams<'a> {
    pub material: &'a str,
    pub nozzle_temp_c: Option<f64>,
    pub bed_temp_c: Option<f64>,
    pub chamber_temp_c: Option<f64>,
    pub ambient: Option<&'a AmbientEnvironment>,
    pub exhaust_fan_pct: f64,
    pub active_chamber_heater: bool,
    pub z_height_mm: f64,
    pub layer_time_s: f64,
    pub short_layer_time_s: Option<f64>,
    pub fan_min_pct: Option<f64>,
    pub fan_max_pct: Option<f64>,
    pub fan_cooling_layer_time_s: f64,
    pub slow_down_layer_time_s: f64,
    pub aux_fan_pct: f64,
    pub no_cooling_first_layers: Option<usize>,
    pub volumetric_flow_mm3_s: f64,
    pub inner_wall_volumetric_flow_mm3_s: Option<f64>,
    pub line_width_mm: f64,
    pub layer_height_mm: f64,
    pub nozzle_diameter_mm: f64,
    pub hotend_melt_zone_mm: f64,
    pub infill_pattern: &'a str,
    pub infill_density: f64,
    pub wall_loops: usize,
    pub span_length_mm: f64,
    pub footprint_diag_mm: Option<f64>,
    pub corner_radius_mm: f64,
    pub wall_thickness_mm: f64,
    pub gamma_area_jump: f64,
    pub step_radius_mm: f64,
    pub max_step_radius_mm: f64,
    pub min_functional_span_mm: f64,
    pub step_normal_z: f64,
    pub bed_type: &'a str,
    pub brim_type: &'a str,
    pub brim_width_mm: f64,
    pub brim_object_gap_mm: f64,
    pub overhang_angle_deg: f64,
    pub overhang_speed_mm_s: f64,
    pub outer_wall_speed_mm_s: f64,
    pub overhang_fan_speed_pct: Option<f64>,
    pub enable_overhang_bridge_fan: bool,
    pub overhang_fan_threshold_pct: Option<f64>,
    pub overhang_duration_s: f64,
    pub bridge_speed_mm_s: f64,
    pub scarf_length_mm: f64,
    pub min_dlm_sf: f64,
    pub min_ila_ratio: f64,
    pub anneal_credit: f64,
}

impl<'a> InterlayerAdhesionWindowParams<'a> {
    pub fn default_for(material: &'a str) -> Self {
        Self {
            material,
            nozzle_temp_c: None,
            bed_temp_c: None,
            chamber_temp_c: None,
            ambient: None,
            exhaust_fan_pct: 100.0,
            active_chamber_heater: false,
            z_height_mm: 60.0,
            layer_time_s: 25.0,
            short_layer_time_s: None,
            fan_min_pct: None,
            fan_max_pct: None,
            fan_cooling_layer_time_s: 18.0,
            slow_down_layer_time_s: 6.0,
            aux_fan_pct: 0.0,
            no_cooling_first_layers: None,
            volumetric_flow_mm3_s: 4.05,
            inner_wall_volumetric_flow_mm3_s: None,
            line_width_mm: 0.45,
            layer_height_mm: 0.20,
            nozzle_diameter_mm: 0.40,
            hotend_melt_zone_mm: GRAETZ_DEFAULT_MELT_ZONE_HF_MM,
            infill_pattern: "gyroid",
            infill_density: 0.20,
            wall_loops: 4,
            span_length_mm: 150.0,
            footprint_diag_mm: None,
            corner_radius_mm: 3.0,
            wall_thickness_mm: 3.0,
            gamma_area_jump: 0.0,
            step_radius_mm: 0.0,
            max_step_radius_mm: 3.0,
            min_functional_span_mm: 20.0,
            step_normal_z: 1.0,
            bed_type: "Engineering Plate",
            brim_type: "no_brim",
            brim_width_mm: 0.0,
            brim_object_gap_mm: 0.10,
            overhang_angle_deg: 45.0,
            overhang_speed_mm_s: 25.0,
            outer_wall_speed_mm_s: 45.0,
            overhang_fan_speed_pct: None,
            enable_overhang_bridge_fan: true,
            overhang_fan_threshold_pct: None,
            overhang_duration_s: 5.0,
            bridge_speed_mm_s: BRIDGE_SANDWICH_SPEED_MM_S,
            scarf_length_mm: 20.0,
            min_dlm_sf: DLM_DEFAULT_MIN_SF,
            min_ila_ratio: 0.45,
            anneal_credit: ANNEAL_CREDIT_HARD_LOCK,
        }
    }
}

pub fn solve_interlayer_adhesion_window(
    p: &InterlayerAdhesionWindowParams<'_>,
) -> Result<InterlayerAdhesionWindowReport, String> {
    require_anneal_credit_locked(p.anneal_credit)?;

    let spec = get_interlayer_adhesion_spec(p.material)?;
    let mat = get_material_profile(&spec.material_key)?;
    let ohc_spec = get_overhang_cooling_spec(&spec.material_key)?;
    let warp_spec = get_warping_material_spec(&spec.material_key)?;
    let plate = get_build_plate_profile(p.bed_type)?;

    let t_noz = match p.nozzle_temp_c {
        Some(v) => require_finite("nozzle_temp_c", v)?,
        None => spec.t_rec_c,
    };
    let t_bed = match p.bed_temp_c {
        Some(v) => require_finite("bed_temp_c", v)?,
        None => warp_spec.t_bed_ref_c,
    };
    let exh_pct = require_percent("exhaust_fan_pct", p.exhaust_fan_pct)?;
    let z_mm = require_nonneg("z_height_mm", p.z_height_mm)?;
    let t_l = require_positive("layer_time_s", p.layer_time_s)?;
    let t_cool = require_positive("fan_cooling_layer_time_s", p.fan_cooling_layer_time_s)?;
    let t_sd = require_positive("slow_down_layer_time_s", p.slow_down_layer_time_s)?;
    let t_l_short = match p.short_layer_time_s {
        Some(v) => require_positive("short_layer_time_s", v)?,
        None => t_sd,
    };
    let u_aux = require_percent("aux_fan_pct", p.aux_fan_pct)?;
    let q_flow = require_nonneg("volumetric_flow_mm3_s", p.volumetric_flow_mm3_s)?;
    let q_iw = match p.inner_wall_volumetric_flow_mm3_s {
        Some(v) => require_nonneg("inner_wall_volumetric_flow_mm3_s", v)?,
        None => q_flow,
    };
    let w_mm = require_positive("line_width_mm", p.line_width_mm)?;
    let h_mm = require_positive("layer_height_mm", p.layer_height_mm)?;
    let d_n = require_positive("nozzle_diameter_mm", p.nozzle_diameter_mm)?;
    let l_melt = require_positive("hotend_melt_zone_mm", p.hotend_melt_zone_mm)?;
    let l_span = require_positive("span_length_mm", p.span_length_mm)?;
    let l_diag = match p.footprint_diag_mm {
        Some(v) => require_positive("footprint_diag_mm", v)?,
        None => l_span,
    };
    let t_wall = require_positive("wall_thickness_mm", p.wall_thickness_mm)?;
    let gamma_a = require_finite("gamma_area_jump", p.gamma_area_jump)?;
    let r_step = require_nonneg("step_radius_mm", p.step_radius_mm)?;
    let r_step_max = require_nonneg("max_step_radius_mm", p.max_step_radius_mm)?;
    let l_func_min = require_positive("min_functional_span_mm", p.min_functional_span_mm)?;
    let n_z = require_finite("step_normal_z", p.step_normal_z)?;
    let oh_dur = require_positive("overhang_duration_s", p.overhang_duration_s)?;
    let brg_v = require_positive("bridge_speed_mm_s", p.bridge_speed_mm_s)?;
    let sf_dlm_min_req = require_positive("min_dlm_sf", p.min_dlm_sf)?;
    let min_ila_req = require_finite("min_ila_ratio", p.min_ila_ratio)?;
    if !(min_ila_req > 0.0 && min_ila_req <= 1.0) {
        return Err(format!("min_ila_ratio={min_ila_req} 必须落入 (0, 1]"));
    }

    let nc_first = p
        .no_cooling_first_layers
        .unwrap_or(spec.no_cooling_first_layers_min);

    let u_min = match p.fan_min_pct {
        Some(v) => require_percent("fan_min_pct", v)?,
        None => spec.u_fan_recommended,
    };
    let u_max = match p.fan_max_pct {
        Some(v) => require_percent("fan_max_pct", v)?,
        None => u_min.max(spec.u_fan_max_recommended),
    };
    if u_max < u_min - 1e-9 {
        return Err(format!(
            "fan_max_pct ({u_max}) 不能小于 fan_min_pct ({u_min})"
        ));
    }

    // 1) Passive chamber temperature resolution & ILA/DLM-RT-02 guard
    let amb_state = resolve_ambient_state(p.ambient, t_bed)?;
    let eta_eff = 0.42 - 0.17 * (exh_pct / 100.0);
    let t_ch_passive = amb_state.t_ambient_c + eta_eff * (t_bed - amb_state.t_ambient_c).max(0.0);
    let t_ch = match p.chamber_temp_c {
        Some(v) => require_finite("chamber_temp_c", v)?,
        None => {
            if p.ambient.and_then(|a| a.chamber_temp_c).is_some() {
                amb_state.t_chamber_c
            } else {
                t_ch_passive
            }
        }
    };
    if !p.active_chamber_heater && t_ch > t_ch_passive + PASSIVE_CHAMBER_TOLERANCE_C {
        return Err(format!(
            "ILA/DLM-RT-02 被动仓温违例: active_chamber_heater=False (exhaust_fan_pct={exh_pct:.1}%) 时严禁虚报高仓温 chamber_temp_c={t_ch:.2}°C (被动平衡仓温仅 {t_ch_passive:.2}°C)"
        ));
    }

    // 2) Shared Wool-O'Connor healing kernel
    let q_eval = q_flow.max(q_iw);
    let healing = calc_interlayer_thermal_healing(&ThermalHealingParams {
        material: &spec.material_key,
        nozzle_temp_c: Some(t_noz),
        bed_temp_c: Some(t_bed),
        chamber_temp_c: Some(t_ch),
        z_height_mm: z_mm,
        layer_time_s: t_l,
        fan_min_pct: Some(u_min),
        fan_max_pct: Some(u_max),
        fan_cooling_layer_time_s: t_cool,
        slow_down_layer_time_s: t_sd,
        aux_fan_pct: u_aux,
        volumetric_flow_mm3_s: q_eval,
        line_width_mm: w_mm,
        layer_height_mm: h_mm,
        hotend_melt_zone_mm: l_melt,
        anneal_credit: ANNEAL_CREDIT_HARD_LOCK,
    })?;

    // 3) Bead neck & as-printed interlayer strength
    let weld = calc_bead_weld_metrics(w_mm, h_mm, d_n, 3.85, 1.50)?;
    let phi_neck = weld.weld_neck_ratio;
    let eta_ila = phi_neck * healing.d_h;
    let neck_scale = (phi_neck / WOOL_REFERENCE_WELD_NECK_RATIO).min(1.0);
    let sigma_z_eff = spec
        .sigma_z_0_mpa
        .min(spec.sigma_z_0_mpa * neck_scale * healing.d_h * ANNEAL_CREDIT_HARD_LOCK);

    // 4) Residual thermal stress, chi_infill, K_step & SF_DLM
    let chi_infill = resolve_infill_residual_stress_factor(p.infill_pattern)?;
    let infill_high_res = is_high_residual_infill(p.infill_pattern);

    let eps_th_z = (spec.alpha_cte_ppm_k * 1.0e-6) * (spec.t_lock_c - healing.t_env_z_c).max(0.0)
        + spec.eps_cryst;
    let k_draft = 1.0
        + DLM_DRAFT_FAN_COEFF * (healing.u_fan_effective_pct / 100.0)
        + warp_spec.c_aux * (u_aux / 100.0);
    let sigma_res =
        (spec.e_xy_mpa / (1.0 - spec.nu_xy)) * eps_th_z * spec.f_relax * chi_infill * k_draft;
    let k_step = calc_step_stress_concentration(gamma_a, r_step, t_wall)?;
    let sigma_z_peel = DLM_PEEL_COUPLING_KAPPA
        * sigma_res
        * (l_span / DLM_LENGTH_SCALE_REF_MM).powf(DLM_LENGTH_SCALE_EXPONENT)
        * k_step;
    let sf_dlm = if sigma_z_peel > 1e-12 {
        sigma_z_eff / sigma_z_peel
    } else {
        99.0
    };

    let eps_th_char = (spec.alpha_cte_ppm_k * 1.0e-6)
        * (spec.t_lock_c - ohc_spec.t_chamber_ref_c).max(0.0)
        + spec.eps_cryst;
    let dlm_vuln_ratio = (spec.e_xy_mpa * eps_th_char) / spec.sigma_z_0_mpa.max(1e-9);

    // 5) Shared warping risk budget (z=0)
    let synthetic_amb: Option<AmbientEnvironment> =
        if p.chamber_temp_c.is_some() && p.ambient.and_then(|a| a.chamber_temp_c).is_none() {
            Some(AmbientEnvironment {
                outdoor_temp_c: None,
                outdoor_rh_pct: None,
                indoor_temp_c: Some(amb_state.t_ambient_c),
                indoor_rh_pct: Some(amb_state.rh_ambient_pct),
                chamber_temp_c: Some(t_ch),
                chamber_rh_pct: None,
                ams_rh_pct: None,
                hvac_mode: amb_state.hvac_mode.clone(),
                enclosure_type: amb_state.enclosure_type.clone(),
                source: amb_state.source.clone(),
                observed_at_utc: amb_state.observed_at_utc.clone(),
            })
        } else {
            None
        };
    let amb_for_warp = synthetic_amb.as_ref().or(p.ambient);

    let warp_report = solve_warping_risk_budget(
        &spec.material_key,
        plate.plate_id,
        l_diag,
        z_mm.max(h_mm),
        p.corner_radius_mm,
        p.wall_loops,
        p.infill_density,
        u_aux,
        exh_pct,
        Some(t_bed),
        Some(t_bed),
        p.brim_type,
        p.brim_width_mm,
        p.brim_object_gap_mm,
        amb_for_warp,
    )?;
    let eta_plate = plate_adhesion_factor(plate.plate_id);
    let tau_bed_mpa = spec.tau_peel0_mpa * eta_plate;

    // 6) Six crosstalk checks (C1..C6)
    let (c1_pass, c1_margin, c1_detail) = if mat.is_elastomer {
        let pass = p.enable_overhang_bridge_fan && (brg_v <= 15.0 + 1e-6);
        let detail = format!(
            "弹性体桥接: enable_overhang_bridge_fan={}, bridge_speed={brg_v:.1} mm/s (<=15.0 mm/s, BRG-13 跳过硬丝零隙解)",
            p.enable_overhang_bridge_fan
        );
        (pass, 15.0 - brg_v, detail)
    } else {
        let brg_report = solve_bridge_physics(
            &spec.material_key,
            d_n,
            h_mm,
            BRIDGE_SANDWICH_WIDTH_MM.max(h_mm + 0.05),
            None,
            1.0,
            FlowRatioMode::Calibrated,
            Some(t_noz),
            None,
            p.ambient,
        )?;
        let pass = p.enable_overhang_bridge_fan
            && (brg_v <= BRIDGE_SANDWICH_SPEED_MM_S + 1e-6)
            && matches!(brg_report.status.as_str(), "DOUBLE_ZERO" | "TANGENT_OK");
        let detail = format!(
            "enable_overhang_bridge_fan={}, bridge_speed={brg_v:.1} mm/s, k_coupled={:.2}, status={}",
            p.enable_overhang_bridge_fan, brg_report.coupled_tangent_flow, brg_report.status
        );
        (pass, BRIDGE_SANDWICH_SPEED_MM_S - brg_v, detail)
    };

    let oh_fan = match p.overhang_fan_speed_pct {
        Some(v) => require_percent("overhang_fan_speed_pct", v)?,
        None => ohc_spec.overhang_fan_speed_recommended_pct as f64,
    };
    let oh_thr = match p.overhang_fan_threshold_pct {
        Some(v) => require_percent("overhang_fan_threshold_pct", v)?,
        None => ohc_spec.overhang_fan_threshold_max_pct,
    };
    let ohc_report = solve_overhang_cooling_coupling(
        &spec.material_key,
        p.overhang_angle_deg,
        h_mm,
        w_mm,
        p.overhang_speed_mm_s,
        p.outer_wall_speed_mm_s,
        d_n,
        Some(t_noz),
        Some(oh_fan),
        Some(u_min),
        p.ambient,
    )?;
    let min_dt_ov = 2.0 * OVERHANG_FAN_TAU_S;
    let jitter_ok = (oh_fan - u_min).abs() <= 1e-6 || oh_dur >= min_dt_ov - 1e-6;
    let thr_ok = oh_thr <= ohc_spec.overhang_fan_threshold_max_pct + 1e-6;
    let c2_pass = p.enable_overhang_bridge_fan && ohc_report.passed && thr_ok && jitter_ok;
    let c2_margin = (ohc_report.cooling_safety_factor - ohc_report.min_cooling_sf).min(
        if (oh_fan - u_min).abs() > 1e-6 {
            oh_dur - min_dt_ov
        } else {
            1.0
        },
    );
    let c2_detail = format!(
        "sf_cool={:.3}/{:.2}, oh_fan={oh_fan:.0}% (norm={u_min:.0}%), thr={oh_thr:.0}%<={:.0}%, dt_ov={oh_dur:.2}s>={min_dt_ov:.1}s",
        ohc_report.cooling_safety_factor,
        ohc_report.min_cooling_sf,
        ohc_spec.overhang_fan_threshold_max_pct
    );

    let ast_budget = solve_anti_stringing_budget(&spec.material_key)?;
    let (t_ast_lo, t_ast_hi) = ast_budget.temp_range_c;
    let t_upper = spec.t_stick_deg_c.min(t_ast_hi);
    let c3_pass = t_noz >= t_ast_lo - 1e-6 && t_noz <= t_upper + 1e-6;
    let c3_margin = t_upper - t_noz;
    let c3_detail = format!(
        "T_noz={t_noz:.1}°C vs [{t_ast_lo:.1}, {t_upper:.1}]°C (T_stick={:.1}°C)",
        spec.t_stick_deg_c
    );

    let rho_kg_m3 = mat.solid_density_g_cm3 * 1000.0;
    let t_solid_at_umin = calc_normal_solidification_time_s(
        rho_kg_m3,
        ohc_spec.specific_heat_j_kgk,
        w_mm,
        h_mm,
        healing.t_exit_c,
        ohc_spec.t_solid_c,
        healing.t_env_z_c,
        u_min,
        0.0,
    )?;
    let t_cool_opt = FAN_COOLING_LAYER_TIME_MIN_OPT_S.max(2.0 * t_solid_at_umin);
    let u_fan_short = calc_bambu_effective_fan_pct(t_l_short, u_min, u_max, t_cool, t_sd)?;
    let t_solid_short = calc_normal_solidification_time_s(
        rho_kg_m3,
        ohc_spec.specific_heat_j_kgk,
        w_mm,
        h_mm,
        healing.t_exit_c,
        ohc_spec.t_solid_c,
        healing.t_env_z_c,
        u_fan_short,
        u_aux,
    )?;
    let c4_pass = (t_solid_short <= t_l_short + 1e-6) && (healing.t_solid_s <= t_l + 1e-6);
    let c4_margin = (t_l_short - t_solid_short).min(t_l - healing.t_solid_s);
    let c4_detail = if c4_pass {
        format!(
            "t_solid_short={t_solid_short:.2}s<={t_l_short:.2}s, t_solid={:.2}s<={t_l:.2}s, u_max={u_max:.1}%, t_cool_opt={t_cool_opt:.2}s",
            healing.t_solid_s
        )
    } else {
        format!(
            "短层防塌固化超限: t_solid_short={t_solid_short:.2}s vs {t_l_short:.2}s, t_solid={:.2}s vs {t_l:.2}s (u_max={u_max:.1}%, 需提升风速至 >= u_fan_short_floor={:.1}% 或拉长层时), t_cool_opt={t_cool_opt:.2}s",
            healing.t_solid_s, spec.u_fan_short_floor
        )
    };

    let dt_core_iw = calc_graetz_core_temp_drop_c(
        q_iw,
        spec.alpha_th_mm2_s,
        l_melt,
        t_noz,
        GRAETZ_INLET_TEMP_C,
    )?;
    let max_iw_q = calc_max_volumetric_flow_for_core_drop(
        spec.alpha_th_mm2_s,
        spec.max_core_temp_drop_c,
        t_noz,
        l_melt,
        mat.max_volumetric_speed_04mm,
    )?;
    let c5_pass = (q_iw <= mat.max_volumetric_speed_04mm + 1e-6)
        && (dt_core_iw <= spec.max_core_temp_drop_c + 1e-6);
    let c5_margin = spec.max_core_temp_drop_c - dt_core_iw;
    let c5_detail = format!(
        "Q_iw={q_iw:.2}/{:.1} mm³/s, dT_core={dt_core_iw:.2}/{:.1} K, Q_iw_max={max_iw_q:.2} mm³/s",
        mat.max_volumetric_speed_04mm, spec.max_core_temp_drop_c
    );

    let aspect_w_h = w_mm / h_mm;
    let scarf_report = derive_scarf_physics_closed_form(
        &spec.material_key,
        h_mm,
        None,
        w_mm,
        p.scarf_length_mm,
        d_n,
        Some(t_noz),
        p.outer_wall_speed_mm_s,
        None,
        false,
    )?;
    let aspect_lim = 4.0_f64.min(THIN_LAYER_ASPECT_TRIGGER_W_H);
    let c6_pass = (aspect_w_h <= aspect_lim + 1e-6)
        && (scarf_report.nominal_slope_angle_deg <= scarf_report.max_scarf_slope_angle_deg + 1e-6);
    let c6_margin = (aspect_lim - aspect_w_h)
        .min(scarf_report.max_scarf_slope_angle_deg - scarf_report.nominal_slope_angle_deg);
    let c6_detail = format!(
        "W/H={aspect_w_h:.2}<={THIN_LAYER_ASPECT_TRIGGER_W_H:.2}, theta_scarf={:.3}°<={:.3}°",
        scarf_report.nominal_slope_angle_deg, scarf_report.max_scarf_slope_angle_deg
    );

    let mut crosstalk_checks = BTreeMap::new();
    crosstalk_checks.insert(
        "C1_brg".into(),
        CrosstalkCheckResult {
            code: "C1_brg".into(),
            passed: c1_pass,
            margin: round_n(c1_margin, 4),
            unit: "mm/s".into(),
            detail: c1_detail,
        },
    );
    crosstalk_checks.insert(
        "C2_ohc".into(),
        CrosstalkCheckResult {
            code: "C2_ohc".into(),
            passed: c2_pass,
            margin: round_n(c2_margin, 4),
            unit: "sf_or_s".into(),
            detail: c2_detail,
        },
    );
    crosstalk_checks.insert(
        "C3_str_abl".into(),
        CrosstalkCheckResult {
            code: "C3_str_abl".into(),
            passed: c3_pass,
            margin: round_n(c3_margin, 4),
            unit: "C".into(),
            detail: c3_detail,
        },
    );
    crosstalk_checks.insert(
        "C4_mlt".into(),
        CrosstalkCheckResult {
            code: "C4_mlt".into(),
            passed: c4_pass,
            margin: round_n(c4_margin, 4),
            unit: "s".into(),
            detail: c4_detail,
        },
    );
    crosstalk_checks.insert(
        "C5_spd_mvs".into(),
        CrosstalkCheckResult {
            code: "C5_spd_mvs".into(),
            passed: c5_pass,
            margin: round_n(c5_margin, 4),
            unit: "K".into(),
            detail: c5_detail,
        },
    );
    crosstalk_checks.insert(
        "C6_sc_thin".into(),
        CrosstalkCheckResult {
            code: "C6_sc_thin".into(),
            passed: c6_pass,
            margin: round_n(c6_margin, 4),
            unit: "ratio_or_deg".into(),
            detail: c6_detail,
        },
    );

    // 7) Recommended window & optimal SF_DLM pre-check
    let (sd_lo, sd_hi) = warp_spec.slow_down_layer_time_window_s;
    let sd_rec = 6.0_f64.clamp(sd_lo, sd_hi);
    let t_noz_rec = spec.t_rec_c.min(t_upper);
    let recommended_window = RecommendedAdhesionWindow {
        t_noz_c: round_n(t_noz_rec, 2),
        fan_min_pct: round_n(spec.u_fan_recommended, 2),
        fan_max_pct: round_n(spec.u_fan_max_recommended, 2),
        fan_cooling_layer_time_opt_s: round_n(t_cool_opt, 3),
        slow_down_layer_time_s: round_n(sd_rec, 2),
        aux_fan_pct: 0.0,
        no_cooling_first_layers_min: spec.no_cooling_first_layers_min,
        max_inner_wall_q_mm3_s: round_n(max_iw_q, 3),
        recommended_infill_patterns: vec![
            "gyroid".into(),
            "crosshatch".into(),
            "3dhoneycomb".into(),
        ],
    };

    let healing_opt = calc_interlayer_thermal_healing(&ThermalHealingParams {
        material: &spec.material_key,
        nozzle_temp_c: Some(t_noz_rec),
        bed_temp_c: Some(t_bed),
        chamber_temp_c: Some(t_ch),
        z_height_mm: z_mm,
        layer_time_s: t_l.max(t_cool_opt),
        fan_min_pct: Some(spec.u_fan_min_safe),
        fan_max_pct: Some(spec.u_fan_short_floor),
        fan_cooling_layer_time_s: t_cool_opt,
        slow_down_layer_time_s: sd_rec,
        aux_fan_pct: 0.0,
        volumetric_flow_mm3_s: q_eval.min(max_iw_q),
        line_width_mm: w_mm,
        layer_height_mm: h_mm,
        hotend_melt_zone_mm: l_melt,
        anneal_credit: ANNEAL_CREDIT_HARD_LOCK,
    })?;
    let sigma_z_eff_opt = spec
        .sigma_z_0_mpa
        .min(spec.sigma_z_0_mpa * neck_scale * healing_opt.d_h);
    let k_draft_opt = 1.0 + DLM_DRAFT_FAN_COEFF * (spec.u_fan_min_safe / 100.0);
    let sigma_res_opt =
        (spec.e_xy_mpa / (1.0 - spec.nu_xy)) * eps_th_z * spec.f_relax * 0.72 * k_draft_opt;
    let sigma_peel_opt = DLM_PEEL_COUPLING_KAPPA
        * sigma_res_opt
        * (l_span / DLM_LENGTH_SCALE_REF_MM).powf(DLM_LENGTH_SCALE_EXPONENT)
        * k_step;
    let sf_dlm_opt = if sigma_peel_opt > 1e-12 {
        sigma_z_eff_opt / sigma_peel_opt
    } else {
        99.0
    };
    let process_can_resolve = sf_dlm_opt >= sf_dlm_min_req - 1e-9;

    let dlm_passed = sf_dlm >= sf_dlm_min_req - 1e-9;
    let geometry_inverse = if !dlm_passed {
        let sf_for_inverse = if !process_can_resolve {
            sf_dlm_opt
        } else {
            sf_dlm
        };
        Some(solve_delamination_geometry_inverse(
            sf_for_inverse,
            sf_dlm_min_req,
            t_wall,
            gamma_a,
            r_step,
            r_step_max,
            l_span,
            l_func_min,
            n_z,
            w_mm,
            "step_transition_mm",
            "straight_wall_span_mm",
        )?)
    } else {
        None
    };

    let no_cooling_ok = nc_first >= spec.no_cooling_first_layers_min;
    let all_crosstalk_ok = crosstalk_checks.values().all(|c| c.passed);
    let warp_passed = warp_report.status != "WARP_RISK_FAIL";
    let ila_passed = (eta_ila >= min_ila_req - 1e-9)
        && (u_min <= spec.u_fan_bond_cap + 1e-6)
        && (u_aux <= spec.aux_fan_max_pct + 1e-6)
        && no_cooling_ok;
    let overall_passed = ila_passed && dlm_passed && warp_passed && all_crosstalk_ok;

    let dist_level = if chi_infill <= 0.75 {
        "LOW_ISOTROPIC"
    } else if chi_infill <= 0.90 {
        "MODERATE"
    } else {
        "HIGH_ANISOTROPIC_LINEAR_INFILL"
    };
    let anneal_distortion_risk = format!(
        "{dist_level} (chi_infill={chi_infill:.2}) | {}",
        spec.anneal_guidance
    );

    Ok(InterlayerAdhesionWindowReport {
        material: spec.material_key,
        d_h: healing.d_h,
        dt_core_c: healing.dt_core_c,
        t_exit_c: healing.t_exit_c,
        t_env_z_c: healing.t_env_z_c,
        healing,
        eta_ila_as_printed: round_n(eta_ila, 6),
        phi_neck: round_n(phi_neck, 6),
        sigma_z_0_mpa: round_n(spec.sigma_z_0_mpa, 4),
        sigma_z_eff_mpa: round_n(sigma_z_eff, 4),
        thermal_strain_z: round_n(eps_th_z, 7),
        chi_infill: round_n(chi_infill, 4),
        k_draft: round_n(k_draft, 4),
        k_step: round_n(k_step, 6),
        sigma_res_mpa: round_n(sigma_res, 4),
        sigma_z_peel_mpa: round_n(sigma_z_peel, 4),
        dlm_vulnerability_ratio: round_n(dlm_vuln_ratio, 4),
        sf_dlm: round_n(sf_dlm, 4),
        min_dlm_sf: round_n(sf_dlm_min_req, 4),
        sf_warp: warp_report.safety_factor,
        warp_status: warp_report.status,
        warp_passed,
        plate_adhesion_factor: round_n(eta_plate, 4),
        tau_bed_mpa: round_n(tau_bed_mpa, 4),
        no_cooling_first_layers: nc_first,
        no_cooling_first_layers_passed: no_cooling_ok,
        infill_pattern: p.infill_pattern.to_string(),
        infill_is_high_residual: infill_high_res,
        recommended_window,
        crosstalk_checks,
        all_crosstalk_passed: all_crosstalk_ok,
        dlm_passed,
        ila_passed,
        passed: overall_passed,
        process_window_can_resolve_dlm: process_can_resolve,
        geometry_inverse,
        anneal_credit: ANNEAL_CREDIT_HARD_LOCK,
        anneal_distortion_risk,
        provisional_pending_s7_physical: true,
    })
}
