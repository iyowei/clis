//! Closed-form chamber airduct mode & 4-fan coupled cooling/filtration physics solver.
//!
//! Models modern multi-channel enclosed printers (notably Bambu Lab P2S / H2D adaptive dual-mode
//! airduct systems as well as fixed-exhaust/aux and open-frame printers):
//! - Airduct mode (`M145 P0` external-intake cooling vs `M145 P1` chamber-retention filtration);
//! - 4 fan channels:
//!   1. Toolhead part cooling fan (`M106 P1`);
//!   2. Right fan (`M106 P2`: external cold intake under `M145 P0`, internal carbon/HEPA
//!      filtration under `M145 P1`, or standard side aux on single-mode enclosed printers);
//!   3. Optional left auxiliary part-cooling fan (`M106 P10`, gated by
//!      `ventobox_replace_aux1_fan_flag` on P2S);
//!   4. Chamber external exhaust fan (`M106 P3` and `M142` closed-loop chamber autocooling);
//! - Canonical slicer trigger keys (`temperature_vitrification`, `chamber_temperatures`,
//!   `additional_cooling_fan_speed`, `first_x_layer_fan_speed`, `during_print_exhaust_fan_speed`)
//!   that stay 100% coherent with `ILA-01`, `WRP-01..03`, `CHAMBER-01..02`, and `AIRDUCT-01..04`.

use serde::{Deserialize, Serialize};

use crate::hardware::AirductArchitecture;
use crate::physics::ambient::{
    AmbientEnvironment, resolve_ambient_state, solve_ambient_process_adjustments,
};
use crate::physics::interlayer_adhesion::get_interlayer_adhesion_spec;
use crate::physics::materials::get_material_profile;
use crate::physics::mechanics_speed::{get_overhang_cooling_spec, get_warping_material_spec};
use crate::physics::{require_finite, round_n};

/// Safe distance (mm) from the left-side auxiliary fan outlet on enclosed 256 mm beds.
/// Placing a part closer than this threshold risks direct high-velocity cold impingement.
pub const LEFT_AUX_OUTLET_SAFE_CLEARANCE_MM: f64 = 35.0;

/// Maximum first-X-layer auxiliary fan speed allowed for cooling-tolerant materials (`PLA`/`TPU`).
pub const FIRST_X_LAYER_AUX_FAN_MAX_PCT: f64 = 40.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AirductMode {
    /// `M145 P0`: baffle opens external intake to draw cool ambient air across the chamber.
    #[serde(rename = "cooling_mode")]
    CoolingExternalIntake,
    /// `M145 P1`: baffle closes external intake and recirculates chamber air through right filter.
    #[serde(rename = "chamber_retention_mode")]
    ChamberRetentionFiltration,
    /// Open-frame printer without chamber baffle/duct.
    OpenAmbient,
}

impl AirductMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CoolingExternalIntake => "cooling_mode",
            Self::ChamberRetentionFiltration => "chamber_retention_mode",
            Self::OpenAmbient => "open_ambient",
        }
    }

    #[must_use]
    pub const fn m145_code(self) -> Option<u8> {
        match self {
            Self::CoolingExternalIntake => Some(0),
            Self::ChamberRetentionFiltration => Some(1),
            Self::OpenAmbient => None,
        }
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::CoolingExternalIntake => "冷却模式 (M145 P0 · 外吸冷风降温)",
            Self::ChamberRetentionFiltration => "腔温保持模式 (M145 P1 · 腔内循环过滤)",
            Self::OpenAmbient => "开放式自然对流 (无风道切换)",
        }
    }

    #[must_use]
    pub const fn label_en(self) -> &'static str {
        match self {
            Self::CoolingExternalIntake => "Cooling Mode (M145 P0 · external cold air intake)",
            Self::ChamberRetentionFiltration => {
                "Chamber Retention Mode (M145 P1 · internal filtration)"
            }
            Self::OpenAmbient => "Open Ambient (no chamber airduct)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeftAuxFanDecision {
    /// Recommended active dual-side cooling (cooling-tolerant material + thermal/geometry need).
    Enable,
    /// Derated / conditional low-speed assist (e.g. PLA-CF compact part, left-edge proximity, or large footprint).
    ConditionalLow,
    /// Hard-forbidden (`0%`) to prevent thermal-shock warping or interlayer delamination.
    Disable,
    /// Printer lacks left auxiliary fan hardware or slot is displaced by Ventobox/filtration kit.
    Unavailable,
}

impl LeftAuxFanDecision {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Enable => "enable",
            Self::ConditionalLow => "conditional_low",
            Self::Disable => "disable",
            Self::Unavailable => "unavailable",
        }
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::Enable => "建议开启 (双侧均衡散热)",
            Self::ConditionalLow => "条件低档开启 (限速防翘曲/近口直吹)",
            Self::Disable => "严禁开启 (强制 0% 防热冲击翘曲/分层)",
            Self::Unavailable => "硬件未装或接口被过滤模块占用 (关闭)",
        }
    }

    #[must_use]
    pub const fn label_en(self) -> &'static str {
        match self {
            Self::Enable => "Enable (balanced dual-side cooling)",
            Self::ConditionalLow => "Conditional low speed (derated for warp/edge safety)",
            Self::Disable => "Disable (forced 0% against thermal shock / delamination)",
            Self::Unavailable => "Unavailable (not installed or replaced by filter module)",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AirflowSolveParams<'a> {
    pub material_id: &'a str,
    pub bed_temp_c: Option<f64>,
    pub nozzle_diameter_mm: f64,
    pub layer_height_mm: f64,
    pub footprint_diag_mm: f64,
    pub part_height_mm: f64,
    pub min_layer_time_s: Option<f64>,
    pub max_overhang_deg: f64,
    pub has_long_bridge: bool,
    pub structural_load_bearing: bool,
    pub part_min_x_mm: Option<f64>,
    pub right_airflow_occluded: bool,
    pub bed_width_mm: f64,
    pub max_chamber_temp_c: f64,
    pub airduct_architecture: AirductArchitecture,
    pub has_right_filtration_mode: bool,
    pub has_aux_fan: bool,
    pub supports_left_aux_fan: bool,
    pub left_aux_fan_installed: bool,
    pub external_exhaust_installed: bool,
    pub ventobox_replaces_left_aux: bool,
    pub enclosure_state: &'a str,
    pub ambient: Option<&'a AmbientEnvironment>,
}

impl<'a> AirflowSolveParams<'a> {
    #[must_use]
    pub fn default_p2s_for(material_id: &'a str) -> Self {
        Self {
            material_id,
            bed_temp_c: None,
            nozzle_diameter_mm: 0.40,
            layer_height_mm: 0.20,
            footprint_diag_mm: 90.0,
            part_height_mm: 40.0,
            min_layer_time_s: None,
            max_overhang_deg: 35.0,
            has_long_bridge: false,
            structural_load_bearing: true,
            part_min_x_mm: None,
            right_airflow_occluded: false,
            bed_width_mm: 256.0,
            max_chamber_temp_c: 50.0,
            airduct_architecture: AirductArchitecture::AdaptiveDualMode,
            has_right_filtration_mode: true,
            has_aux_fan: true,
            supports_left_aux_fan: true,
            left_aux_fan_installed: false,
            external_exhaust_installed: true,
            ventobox_replaces_left_aux: false,
            enclosure_state: "enclosed_exhaust_100",
            ambient: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AirflowControlPlan {
    pub material_id: String,
    pub polymer_family: String,
    pub airduct_architecture: AirductArchitecture,
    pub airduct_mode: AirductMode,
    pub m145_mode_code: Option<u8>,
    pub part_fan_min_pct: f64,
    pub part_fan_max_pct: f64,
    pub overhang_fan_pct: f64,
    pub overhang_fan_threshold: String,
    /// `"cooling_intake"` | `"internal_filtration"` | `"side_aux"` | `"none"`
    pub right_fan_role: String,
    pub right_fan_pct: f64,
    pub left_aux_decision: LeftAuxFanDecision,
    pub left_aux_fan_pct: f64,
    /// Recommended left-aux percentage if the user installs the optional left-aux kit
    /// (equals `left_aux_fan_pct` when hardware is installed).
    pub left_aux_recommended_if_installed_pct: f64,
    pub left_aux_first_x_layer_pct: f64,
    pub exhaust_fan_pct: f64,
    pub exhaust_autocool_m142: Option<String>,
    pub post_print_air_filtration: bool,
    pub complete_print_exhaust_fan_pct: f64,
    pub close_fan_first_layers: usize,
    pub full_fan_speed_layer: usize,
    pub close_aux_fan_first_layers: usize,
    pub aux_fan_full_speed_layer: usize,
    /// Canonical `temperature_vitrification` value (`<= 50` triggers P2S `M145 P0`; `> 50` triggers `M145 P1`).
    pub temperature_vitrification_c: i32,
    /// Canonical `chamber_temperatures` value (`>= 40` triggers P2S sealed 100%-filter high-temp branch without `M142 P6`).
    pub chamber_temperature_target_c: i32,
    /// Value written to `additional_cooling_fan_speed` in `project_settings.config` & `filament_settings_1.config`.
    pub slicer_additional_cooling_fan_speed_pct: f64,
    /// Value written to `first_x_layer_fan_speed` in `project_settings.config` & `filament_settings_1.config`.
    pub slicer_first_x_layer_fan_speed_pct: f64,
    pub activate_air_filtration: bool,
    pub estimated_chamber_temp_c: f64,
    pub heat_creep_risk: String,
    pub cold_warp_risk: bool,
    pub enclosure_recommendation: String,
    pub left_aux_trigger_reasons: Vec<String>,
    pub warnings: Vec<String>,
}

/// Normalize a filament/material identifier into canonical polymer thermal family.
#[must_use]
pub fn classify_airflow_polymer_family(material_id: &str) -> &'static str {
    let u = material_id.trim().to_ascii_uppercase();
    if u.contains("PETG") || u.contains("PCTG") {
        if u.contains("CF") || u.contains("GF") {
            "PETG-CF"
        } else {
            "PETG"
        }
    } else if u.contains("PLA") {
        if u.contains("CF") || u.contains("GF") {
            "PLA-CF"
        } else {
            "PLA"
        }
    } else if u.contains("TPU") || u.contains("TPE") {
        "TPU"
    } else if u.contains("ASA") {
        "ASA"
    } else if u.contains("ABS") {
        "ABS"
    } else if u.contains("PPA")
        || u.contains("PA6")
        || u.contains("PA12")
        || u.contains("PA-")
        || u == "PA"
        || u.contains("NYLON")
    {
        if u.contains("CF") || u.contains("GF") {
            "PA-CF"
        } else {
            "PA"
        }
    } else if u == "PC" || u.starts_with("PC-") || u.contains("POLYCARBONATE") {
        "PC"
    } else if u.contains("PVA") || u.contains("BVOH") {
        "PVA"
    } else {
        "PETG"
    }
}

/// Canonical Bambu Lab P2S / Studio `temperature_vitrification` threshold (°C) by polymer family.
///
/// On Bambu Lab P2S, `machine_start_gcode` branches on `min_vitrification_temperature <= 50`
/// to choose between `M145 P0` (cooling external intake) and `M145 P1` (chamber retention).
#[must_use]
pub fn canonical_vitrification_temp_c(material_id: &str) -> i32 {
    match classify_airflow_polymer_family(material_id) {
        "PLA" | "PLA-CF" => 45,
        "TPU" | "PVA" => 40,
        "PETG" | "PETG-CF" => 55,
        "ABS" => 75,
        "ASA" => 85,
        "PC" => 90,
        "PA" => 110,
        "PA-CF" => 150,
        _ => 55,
    }
}

/// Returns `true` when `material_id` belongs to a high-shrinkage engineering polymer family
/// (`ABS`, `ASA`, `PA`, `PA-CF`, `PC`) requiring chamber heat retention (`>= 40°C` trigger on P2S).
#[must_use]
pub fn is_high_temp_chamber_material(material_id: &str) -> bool {
    matches!(
        classify_airflow_polymer_family(material_id),
        "ABS" | "ASA" | "PA" | "PA-CF" | "PC"
    )
}

/// Returns `true` when `material_id` is a low-Tg cooling-mode filament (`PLA`, `PLA-CF`, `TPU`, `PVA`)
/// requiring external cold intake (`M145 P0`) on adaptive-airduct printers.
#[must_use]
pub fn is_low_tg_cooling_material(material_id: &str) -> bool {
    matches!(
        classify_airflow_polymer_family(material_id),
        "PLA" | "PLA-CF" | "TPU" | "PVA"
    )
}

/// Closed-form solver for airduct mode (`M145`), 4-fan speeds (`P1`/`P2`/`P3`/`P10`),
/// closed-loop exhaust autocooling (`M142`), and Bambu Studio 3MF trigger keys.
pub fn solve_airflow_control_plan(
    p: &AirflowSolveParams<'_>,
) -> Result<AirflowControlPlan, String> {
    let noz = require_finite("nozzle_diameter_mm", p.nozzle_diameter_mm)?;
    let lh = require_finite("layer_height_mm", p.layer_height_mm)?;
    let span = require_finite("footprint_diag_mm", p.footprint_diag_mm)?;
    let height = require_finite("part_height_mm", p.part_height_mm)?;
    let ov_deg = require_finite("max_overhang_deg", p.max_overhang_deg)?;
    if noz <= 0.0 || lh <= 0.0 || span < 0.0 || height < 0.0 {
        return Err("airflow solver dimensions must be positive finite values".into());
    }

    let family = classify_airflow_polymer_family(p.material_id);
    let mat_prof = get_material_profile(p.material_id)
        .or_else(|_| get_material_profile(family))
        .map_err(|e| format!("unknown material {:?}: {e}", p.material_id))?;
    let ila_spec = get_interlayer_adhesion_spec(p.material_id)
        .or_else(|_| get_interlayer_adhesion_spec(family))
        .unwrap_or_else(|_| get_interlayer_adhesion_spec("PETG-CF").unwrap());
    let warp_spec = get_warping_material_spec(p.material_id)
        .or_else(|_| get_warping_material_spec(family))
        .unwrap_or_else(|_| get_warping_material_spec("PETG-CF").unwrap());
    let ohc_spec = get_overhang_cooling_spec(p.material_id)
        .or_else(|_| get_overhang_cooling_spec(family))
        .ok();

    let bed_temp_c = p.bed_temp_c.unwrap_or(warp_spec.t_bed_ref_c);
    let amb_default = AmbientEnvironment {
        enclosure_type: match p.enclosure_state {
            "open_frame" => "open_frame".into(),
            "enclosed_sealed_warm" => "enclosed_passive".into(),
            _ => "enclosed_exhaust_100".into(),
        },
        ..AmbientEnvironment::nominal()
    };
    let eff_amb = p.ambient.unwrap_or(&amb_default);
    let amb_state = resolve_ambient_state(Some(eff_amb), bed_temp_c)?;
    let amb_adj = solve_ambient_process_adjustments(
        &mat_prof.material_id,
        Some(eff_amb),
        Some(height),
        None,
        true,
        18.0,
        "unknown",
        bed_temp_c,
        6.0,
    )
    .ok();

    let t_chamber_c = amb_adj
        .as_ref()
        .map(|a| a.resolved.t_chamber_c)
        .unwrap_or(amb_state.t_chamber_c);
    let heat_creep_risk = amb_adj
        .as_ref()
        .map(|a| a.heat_creep_risk.clone())
        .unwrap_or_else(|| "OK".into());
    let cold_warp_risk = amb_adj.as_ref().is_some_and(|a| a.cold_warp_risk);

    let is_high_temp = is_high_temp_chamber_material(family);
    let is_low_tg = is_low_tg_cooling_material(family);
    let vitrif_c = canonical_vitrification_temp_c(family);

    // 1. Airduct Mode (`M145 P0` vs `M145 P1`) and `chamber_temperatures` trigger key
    let airduct_mode = match p.airduct_architecture {
        AirductArchitecture::OpenFrame => AirductMode::OpenAmbient,
        AirductArchitecture::AdaptiveDualMode | AirductArchitecture::FixedExhaustAndAux => {
            if is_low_tg {
                AirductMode::CoolingExternalIntake
            } else {
                AirductMode::ChamberRetentionFiltration
            }
        }
    };
    let m145_mode_code = if p.airduct_architecture == AirductArchitecture::AdaptiveDualMode {
        airduct_mode.m145_code()
    } else {
        None
    };

    // CRITICAL P2S trigger semantics:
    // - On P2S (AdaptiveDualMode), `overall_chamber_temperature >= 40` puts `machine_start_gcode`
    //   into the sealed 100%-filter high-temp branch WITHOUT firing `M142 P6 R30 S40` exhaust cooling.
    // - On ActiveHeated machines, `chamber_temperatures` also drives the active chamber heater.
    let chamber_temp_target_c =
        if is_high_temp && p.airduct_architecture != AirductArchitecture::OpenFrame {
            p.max_chamber_temp_c.clamp(45.0, 60.0).round() as i32
        } else {
            0
        };

    // 2. Part Cooling Fan (`M106 P1`)
    let mut part_fan_min = ila_spec.u_fan_recommended.min(ila_spec.u_fan_max_cap);
    let mut part_fan_max = ila_spec.u_fan_max_cap.max(part_fan_min);
    if let Some(rec_cap) = amb_adj
        .as_ref()
        .and_then(|a| a.recommended_normal_fan_max_pct)
    {
        part_fan_max = part_fan_max.min(f64::from(rec_cap));
        part_fan_min = part_fan_min.min(part_fan_max);
    }
    let mut overhang_fan = ohc_spec
        .map(|s| f64::from(s.overhang_fan_speed_recommended_pct))
        .unwrap_or(if is_low_tg {
            100.0
        } else if is_high_temp {
            50.0
        } else {
            90.0
        });
    if let Some(req_ov) = amb_adj
        .as_ref()
        .and_then(|a| a.required_overhang_fan_min_pct)
    {
        overhang_fan = overhang_fan.max(f64::from(req_ov));
    }
    let overhang_fan_threshold = ohc_spec
        .map(|s| s.overhang_fan_threshold_recommended.to_string())
        .unwrap_or_else(|| "25%".into());

    // 3. Left Auxiliary Fan (`M106 P10`) + Side Aux Demand Evaluation
    let mut reasons: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    let mat_aux_cap = ila_spec.aux_fan_max_pct.min(warp_spec.aux_fan_max_pct);
    let ideal_aux_pct: f64;
    let ideal_decision: LeftAuxFanDecision;

    if mat_aux_cap <= 1e-6 {
        ideal_aux_pct = 0.0;
        ideal_decision = LeftAuxFanDecision::Disable;
        reasons.push(format!(
            "{family} 严禁侧吹辅助风 (上限 0%): 侧吹冷风会破坏热边界层导致单侧翘曲与 Z 向层间强度骤降 (ILA-01/WRP-01)"
        ));
    } else {
        // Cooling-tolerant family: PLA (cap 70%), TPU (cap 70%), PLA-CF (cap 30%)
        let is_pla_cf = family == "PLA-CF";
        let mut demand: f64 = if is_pla_cf { 0.0 } else { 50.0 };

        if let Some(lt) = p.min_layer_time_s
            && lt.is_finite()
            && lt <= 8.0
        {
            demand += 20.0;
            reasons.push(format!(
                "短层时间热积聚 (t_layer={lt:.1}s <= 8s): 需增强侧向风场加速前层固化"
            ));
        }
        if ov_deg >= 45.0 || p.has_long_bridge {
            demand += 15.0;
            reasons.push(format!(
                "显著悬垂/桥接特征 (overhang={ov_deg:.0}°, long_bridge={}): 需辅助风抑卷边防下垂",
                p.has_long_bridge
            ));
        }
        if p.right_airflow_occluded {
            demand += 20.0;
            reasons.push(
                "右侧主辅助风存在多件遮挡/背风散热盲区: 开启左辅助风扇补齐双侧对称流场".into(),
            );
        }
        if t_chamber_c >= 33.0 || heat_creep_risk != "OK" {
            demand += 10.0;
            reasons.push(format!(
                "腔温偏高 (T_ch={t_chamber_c:.1}°C, heat_creep={heat_creep_risk}): 抬升辅助风抑制热蠕变"
            ));
        }
        if noz <= 0.25 && is_pla_cf {
            demand = demand.max(20.0);
        }
        if reasons.is_empty() && !is_pla_cf {
            reasons.push(format!(
                "{family} 属低温快冷材质 (Tg/软化点 {vitrif_c}°C): 中高转速侧风可提升表面一致性与高速成型上限"
            ));
        }

        let mut derated = false;
        if span > 120.0 || cold_warp_risk {
            if is_pla_cf {
                demand = 0.0;
                derated = true;
                reasons.push(format!(
                    "PLA-CF 大底盘/低温工况 (L_diag={span:.0} mm, cold_warp={cold_warp_risk}): 强制关闭辅助风防翘边"
                ));
            } else {
                demand = demand.min(30.0);
                derated = true;
                reasons.push(format!(
                    "大底盘/低温翘曲约束 (L_diag={span:.0} mm, cold_warp={cold_warp_risk}): 辅助风限速 <= 30%"
                ));
            }
        }
        if is_pla_cf && p.structural_load_bearing && demand > 20.0 {
            demand = 20.0;
            derated = true;
            reasons.push("PLA-CF 承力结构件优先保证层间焊合: 侧吹风封顶 <= 20%".into());
        }
        if let Some(min_x) = p.part_min_x_mm
            && min_x.is_finite()
            && min_x < LEFT_AUX_OUTLET_SAFE_CLEARANCE_MM
            && demand > 30.0
        {
            demand = 30.0;
            derated = true;
            let msg = format!(
                "零件最左边界 X={min_x:.1} mm < {LEFT_AUX_OUTLET_SAFE_CLEARANCE_MM:.0} mm (紧贴左辅助出风口): 限速 <= 30% 防近口直吹翘边, 建议排盘右移"
            );
            reasons.push(msg.clone());
            warnings.push(msg);
        }

        ideal_aux_pct = demand.clamp(0.0, mat_aux_cap).round();
        ideal_decision = if ideal_aux_pct <= 0.0 {
            LeftAuxFanDecision::Disable
        } else if derated || is_pla_cf {
            LeftAuxFanDecision::ConditionalLow
        } else {
            LeftAuxFanDecision::Enable
        };
    }

    // Apply physical left-aux hardware availability
    let (left_aux_decision, left_aux_fan_pct) = if p.airduct_architecture
        == AirductArchitecture::OpenFrame
        || !p.supports_left_aux_fan
    {
        if ideal_aux_pct > 0.0 {
            reasons.push("当前机型不支持左辅助风扇 (M106 P10), 已保持关闭".into());
        }
        (LeftAuxFanDecision::Unavailable, 0.0)
    } else if p.ventobox_replaces_left_aux {
        if ideal_aux_pct > 0.0 {
            let msg = "已配置过滤/外排模块占用左辅助风扇接口 (ventobox_replace_aux1_fan_flag=1), 固件将强制关闭 M106 P10".to_string();
            reasons.push(msg.clone());
            warnings.push(msg);
        }
        (LeftAuxFanDecision::Unavailable, 0.0)
    } else if !p.left_aux_fan_installed {
        if ideal_aux_pct > 0.0 {
            reasons.push(format!(
                "当前硬件档案未启用左辅助风扇 (如已加装可运行 `m3f hardware set --left-aux-fan on`; 物理建议值 {:.0}%)",
                ideal_aux_pct
            ));
        }
        (LeftAuxFanDecision::Unavailable, 0.0)
    } else {
        (ideal_decision, ideal_aux_pct)
    };

    // 4. Right Fan (`M106 P2`) Role & Speed + Slicer `additional_cooling_fan_speed`
    let (right_fan_role, right_fan_pct, slicer_additional_fan_pct) = match p.airduct_architecture {
        AirductArchitecture::OpenFrame => ("none".to_string(), 0.0, 0.0),
        AirductArchitecture::AdaptiveDualMode => match airduct_mode {
            AirductMode::ChamberRetentionFiltration => {
                // In M145 P1, P2S right fan runs internal carbon/HEPA filtration (50% PETG, 100% ABS/ASA/PA/PC)
                // while `additional_cooling_fan_speed` controls ONLY left aux (`M106 P10`).
                let filter_pct = if is_high_temp { 100.0 } else { 50.0 };
                ("internal_filtration".to_string(), filter_pct, 0.0)
            }
            AirductMode::CoolingExternalIntake => {
                // In M145 P0, `additional_cooling_fan_speed` drives both right external intake (`M106 P2` / `M142 P1`)
                // and left aux (`M106 P10` when installed).
                let right_cool = if p.has_aux_fan { ideal_aux_pct } else { 0.0 };
                ("cooling_intake".to_string(), right_cool, right_cool)
            }
            AirductMode::OpenAmbient => ("none".to_string(), 0.0, 0.0),
        },
        AirductArchitecture::FixedExhaustAndAux => {
            if p.has_aux_fan && mat_aux_cap > 0.0 {
                ("side_aux".to_string(), ideal_aux_pct, ideal_aux_pct)
            } else if p.has_right_filtration_mode && is_high_temp {
                ("internal_filtration".to_string(), 100.0, 0.0)
            } else {
                ("none".to_string(), 0.0, 0.0)
            }
        }
    };

    // 5. Exhaust Fan (`M106 P3` / `M142` closed-loop chamber autocooling) & Post-Print Filtration
    let (exhaust_fan_pct, exhaust_autocool_m142, post_print_filt, complete_exhaust_pct) = if p
        .airduct_architecture
        == AirductArchitecture::OpenFrame
        || !p.external_exhaust_installed
    {
        if is_high_temp && p.airduct_architecture != AirductArchitecture::OpenFrame {
            warnings.push(
                "高 VOC 工程料未启用外排套件: 建议确保机箱密封与内置滤芯有效, 打印后充分通风"
                    .into(),
            );
        }
        (0.0, None, is_high_temp && p.has_right_filtration_mode, 0.0)
    } else if is_high_temp {
        // High-temp engineering polymers: seal chamber during print (0% exhaust heat dump),
        // rely on 100% internal filtration (`M106 P2 S255`), purge exhaust ONLY after completion.
        (0.0, None, true, 70.0)
    } else if is_low_tg {
        let u_norm = round_n((slicer_additional_fan_pct / 100.0).clamp(0.0, 1.0), 2);
        let m142 = if p.airduct_architecture == AirductArchitecture::AdaptiveDualMode {
            Some(format!("M142 P1 R30 S40 U{u_norm:.2} V1.0 O45"))
        } else {
            None
        };
        (100.0, m142, false, 70.0)
    } else {
        // PETG / PETG-CF: exhaust prevents chamber heat-creep/stringing buildup,
        // but respects winter cold-warp large-footprint cap (`WRP-03`: <= 50%).
        let exh = if cold_warp_risk && span > 120.0 {
            warp_spec.winter_max_exhaust_fan_pct.min(100.0)
        } else {
            100.0
        };
        let m142 = if p.airduct_architecture == AirductArchitecture::AdaptiveDualMode {
            Some("M142 P6 R30 S40 U0.3 V0.8".to_string())
        } else {
            None
        };
        (exh, m142, true, 70.0)
    };

    // 6. First-layer protection & ramp layers
    let close_fan_first_layers = ila_spec.no_cooling_first_layers_min.max(1);
    let full_fan_speed_layer = close_fan_first_layers + 2;
    let close_aux_fan_first_layers = close_fan_first_layers;
    let aux_fan_full_speed_layer = if slicer_additional_fan_pct > 0.0 {
        close_aux_fan_first_layers + 2
    } else {
        full_fan_speed_layer
    };
    // Keep first-X-layer aux speed at 0% by default to guarantee zero corner lift;
    // only allow gentle 30% first-layer intake for hot-chamber compact PLA prints.
    let first_x_layer_aux_pct = if is_low_tg
        && slicer_additional_fan_pct >= 50.0
        && t_chamber_c >= 36.0
        && span <= 80.0
        && !cold_warp_risk
    {
        30.0_f64.min(FIRST_X_LAYER_AUX_FAN_MAX_PCT)
    } else {
        0.0
    };

    let enclosure_recommendation = if p.airduct_architecture == AirductArchitecture::OpenFrame {
        "open_frame".to_string()
    } else if is_high_temp {
        "enclosed_sealed_warm".to_string()
    } else if is_low_tg {
        if p.airduct_architecture == AirductArchitecture::AdaptiveDualMode {
            if t_chamber_c > 38.0 {
                "door_open_or_lid_vented".to_string()
            } else {
                "enclosed_exhaust_100".to_string()
            }
        } else {
            "door_open_or_lid_vented".to_string()
        }
    } else {
        "enclosed_exhaust_100".to_string()
    };

    // Advisory when P2S adaptive cooling mode still risks heat creep in hot summer room
    if is_low_tg && t_chamber_c > 38.0 && p.airduct_architecture != AirductArchitecture::OpenFrame {
        warnings.push(format!(
            "当前腔温估算 {t_chamber_c:.1}°C > 38°C: 即便开启冷却模式 (M145 P0), 仍建议微掀顶盖或敞门防止 {family} 喉管热蠕变"
        ));
    }

    Ok(AirflowControlPlan {
        material_id: mat_prof.material_id,
        polymer_family: family.to_string(),
        airduct_architecture: p.airduct_architecture,
        airduct_mode,
        m145_mode_code,
        part_fan_min_pct: round_n(part_fan_min, 1),
        part_fan_max_pct: round_n(part_fan_max, 1),
        overhang_fan_pct: round_n(overhang_fan, 1),
        overhang_fan_threshold,
        right_fan_role,
        right_fan_pct: round_n(right_fan_pct, 1),
        left_aux_decision,
        left_aux_fan_pct: round_n(left_aux_fan_pct, 1),
        left_aux_recommended_if_installed_pct: round_n(ideal_aux_pct, 1),
        left_aux_first_x_layer_pct: round_n(first_x_layer_aux_pct, 1),
        exhaust_fan_pct: round_n(exhaust_fan_pct, 1),
        exhaust_autocool_m142,
        post_print_air_filtration: post_print_filt,
        complete_print_exhaust_fan_pct: round_n(complete_exhaust_pct, 1),
        close_fan_first_layers,
        full_fan_speed_layer,
        close_aux_fan_first_layers,
        aux_fan_full_speed_layer,
        temperature_vitrification_c: vitrif_c,
        chamber_temperature_target_c: chamber_temp_target_c,
        slicer_additional_cooling_fan_speed_pct: round_n(slicer_additional_fan_pct, 1),
        slicer_first_x_layer_fan_speed_pct: round_n(first_x_layer_aux_pct, 1),
        activate_air_filtration: post_print_filt && p.has_right_filtration_mode,
        estimated_chamber_temp_c: round_n(t_chamber_c, 2),
        heat_creep_risk,
        cold_warp_risk,
        enclosure_recommendation,
        left_aux_trigger_reasons: reasons,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn p2s_petg_cf_enters_chamber_retention_50pct_filter_zero_left_aux() {
        let mut p = AirflowSolveParams::default_p2s_for("PETG-CF");
        p.left_aux_fan_installed = true;
        let plan = solve_airflow_control_plan(&p).expect("solve PETG-CF");
        assert_eq!(plan.airduct_mode, AirductMode::ChamberRetentionFiltration);
        assert_eq!(plan.m145_mode_code, Some(1));
        assert_eq!(plan.temperature_vitrification_c, 55);
        assert_eq!(plan.chamber_temperature_target_c, 0);
        assert_eq!(plan.right_fan_role, "internal_filtration");
        assert_eq!(plan.right_fan_pct, 50.0);
        assert_eq!(plan.left_aux_decision, LeftAuxFanDecision::Disable);
        assert_eq!(plan.left_aux_fan_pct, 0.0);
        assert_eq!(plan.slicer_additional_cooling_fan_speed_pct, 0.0);
        assert_eq!(plan.exhaust_fan_pct, 100.0);
        assert_eq!(
            plan.exhaust_autocool_m142.as_deref(),
            Some("M142 P6 R30 S40 U0.3 V0.8")
        );
    }

    #[test]
    fn p2s_abs_triggers_sealed_100pct_filter_without_m142_heat_dump() {
        let mut p = AirflowSolveParams::default_p2s_for("ABS");
        p.left_aux_fan_installed = true;
        let plan = solve_airflow_control_plan(&p).expect("solve ABS");
        assert_eq!(plan.airduct_mode, AirductMode::ChamberRetentionFiltration);
        assert_eq!(plan.m145_mode_code, Some(1));
        assert_eq!(plan.temperature_vitrification_c, 75);
        assert!(
            plan.chamber_temperature_target_c >= 45,
            "P2S ABS must emit chamber_temperatures >= 40 so machine_start_gcode skips M142 P6"
        );
        assert_eq!(plan.right_fan_role, "internal_filtration");
        assert_eq!(plan.right_fan_pct, 100.0);
        assert_eq!(plan.left_aux_decision, LeftAuxFanDecision::Disable);
        assert_eq!(plan.left_aux_fan_pct, 0.0);
        assert_eq!(plan.exhaust_fan_pct, 0.0);
        assert!(plan.exhaust_autocool_m142.is_none());
        assert!(plan.post_print_air_filtration);
    }

    #[test]
    fn p2s_pla_enters_cooling_mode_and_enables_left_aux_when_installed_and_needed() {
        let mut p = AirflowSolveParams::default_p2s_for("PLA");
        p.left_aux_fan_installed = true;
        p.min_layer_time_s = Some(6.0);
        p.max_overhang_deg = 55.0;
        p.right_airflow_occluded = true;
        let plan = solve_airflow_control_plan(&p).expect("solve PLA");
        assert_eq!(plan.airduct_mode, AirductMode::CoolingExternalIntake);
        assert_eq!(plan.m145_mode_code, Some(0));
        assert!(plan.temperature_vitrification_c <= 50);
        assert_eq!(plan.chamber_temperature_target_c, 0);
        assert_eq!(plan.right_fan_role, "cooling_intake");
        assert_eq!(plan.left_aux_decision, LeftAuxFanDecision::Enable);
        assert_eq!(plan.left_aux_fan_pct, 70.0);
        assert_eq!(plan.slicer_additional_cooling_fan_speed_pct, 70.0);
        assert!(
            plan.exhaust_autocool_m142
                .as_deref()
                .is_some_and(|s| s.starts_with("M142 P1"))
        );
    }

    #[test]
    fn left_aux_derates_near_left_outlet_and_disables_when_ventobox_replaces_slot() {
        let mut p = AirflowSolveParams::default_p2s_for("PLA");
        p.left_aux_fan_installed = true;
        p.part_min_x_mm = Some(20.0);
        let near = solve_airflow_control_plan(&p).expect("near outlet");
        assert_eq!(near.left_aux_decision, LeftAuxFanDecision::ConditionalLow);
        assert!(near.left_aux_fan_pct <= 30.0);
        assert!(!near.warnings.is_empty());

        p.ventobox_replaces_left_aux = true;
        let replaced = solve_airflow_control_plan(&p).expect("ventobox replaced");
        assert_eq!(replaced.left_aux_decision, LeftAuxFanDecision::Unavailable);
        assert_eq!(replaced.left_aux_fan_pct, 0.0);
    }

    #[test]
    fn petg_winter_large_footprint_respects_wrp03_exhaust_cap() {
        let mut p = AirflowSolveParams::default_p2s_for("PETG-CF");
        p.footprint_diag_mm = 160.0;
        let winter = AmbientEnvironment {
            indoor_temp_c: Some(12.0),
            indoor_rh_pct: Some(40.0),
            enclosure_type: "enclosed_exhaust_100".into(),
            source: "manual_sensor".into(),
            ..AmbientEnvironment::nominal()
        };
        p.ambient = Some(&winter);
        let plan = solve_airflow_control_plan(&p).expect("winter PETG-CF");
        assert!(plan.cold_warp_risk);
        assert!(
            plan.exhaust_fan_pct <= 50.0,
            "winter large-footprint PETG-CF exhaust must respect WRP-03 <= 50%, got {}",
            plan.exhaust_fan_pct
        );
    }
}
