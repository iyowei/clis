use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, Utc};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use serde::{Deserialize, Serialize};

use crate::physics::materials::{MaterialThermalProfile, get_material_profile};
use crate::physics::{GAS_CONSTANT_R, require_finite, round_n};

pub const NOMINAL_AMBIENT_TEMP_C: f64 = 23.0;
pub const NOMINAL_AMBIENT_RH_PCT: f64 = 45.0;
pub const NOMINAL_CHAMBER_TEMP_C: f64 = 34.75;

pub const AMBIENT_CACHE_TTL_HOURS: f64 = 6.0;
pub const AMBIENT_CACHE_MAX_STALE_HOURS: f64 = 72.0;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AmbientEnvironment {
    pub outdoor_temp_c: Option<f64>,
    pub outdoor_rh_pct: Option<f64>,
    pub indoor_temp_c: Option<f64>,
    pub indoor_rh_pct: Option<f64>,
    pub chamber_temp_c: Option<f64>,
    pub chamber_rh_pct: Option<f64>,
    pub ams_rh_pct: Option<f64>,
    pub hvac_mode: String,
    pub enclosure_type: String,
    pub source: String,
    pub observed_at_utc: Option<String>,
}

impl Default for AmbientEnvironment {
    fn default() -> Self {
        Self::nominal()
    }
}

impl AmbientEnvironment {
    pub fn nominal() -> Self {
        Self {
            outdoor_temp_c: None,
            outdoor_rh_pct: None,
            indoor_temp_c: Some(NOMINAL_AMBIENT_TEMP_C),
            indoor_rh_pct: Some(NOMINAL_AMBIENT_RH_PCT),
            chamber_temp_c: None,
            chamber_rh_pct: None,
            ams_rh_pct: None,
            hvac_mode: "unconditioned".to_string(),
            enclosure_type: "enclosed_exhaust_100".to_string(),
            source: "nominal_default".to_string(),
            observed_at_utc: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedAmbientState {
    pub t_ambient_c: f64,
    pub rh_ambient_pct: f64,
    pub t_chamber_c: f64,
    pub rh_chamber_pct: f64,
    pub dew_point_c: f64,
    pub ams_rh_pct: Option<f64>,
    pub hvac_mode: String,
    pub enclosure_type: String,
    pub source: String,
    pub observed_at_utc: Option<String>,
    pub confidence: String,
    pub is_live_verified: bool,
    pub is_nominal: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbientDryWindowReport {
    pub material_id: String,
    pub sealed_container: bool,
    pub drying_hours: f64,
    pub age_batch: String,
    pub rh_effective_pct: f64,
    pub t_ambient_c: f64,
    pub material_base_days: f64,
    pub dry_factor_raw: f64,
    pub dry_factor: f64,
    pub drying_adequacy_eta: f64,
    pub effective_dry_max_age_days: f64,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AmbientProcessAdjustmentReport {
    pub material_id: String,
    pub resolved: ResolvedAmbientState,
    pub dry_window: AmbientDryWindowReport,
    pub psi_freeze: f64,
    pub psi_cool: f64,
    pub psi_warp: f64,
    pub xi_moist: f64,
    pub delta_t_heat_creep_k: f64,
    pub heat_creep_risk: String,
    pub effective_min_layer_time_s: f64,
    pub flow_cap_tighten: f64,
    pub ilf_cap_tighten: f64,
    pub overlap_cap_tighten_pct: i32,
    pub extra_bridge_sealing_layers: i32,
    pub cold_warp_risk: bool,
    pub recommended_normal_fan_max_pct: Option<i32>,
    pub required_overhang_fan_min_pct: Option<i32>,
    pub require_full_exhaust_fan: bool,
    pub warnings: Vec<String>,
    pub failures: Vec<String>,
}

fn enclosure_coupling_eta(enclosure_type: &str) -> Result<f64, String> {
    match enclosure_type {
        "enclosed_exhaust_100" => Ok(0.25),
        "enclosed_passive" => Ok(0.42),
        "open_frame" => Ok(0.08),
        other => Err(format!("未知 enclosure_type={other:?}")),
    }
}

fn hygro_kinetics(material_id: &str) -> (f64, f64, f64, f64, f64, f64) {
    match material_id {
        "PETG-CF" => (1.30, 36000.0, 30.0, 3.0, 18.0, 0.25),
        "PETG" => (1.25, 35000.0, 30.0, 4.0, 18.0, 0.25),
        "PA-CF" | "PA" => (1.45, 42000.0, 14.0, 0.5, 18.0, 0.04),
        "TPU" => (1.35, 38000.0, 14.0, 1.0, 12.0, 0.08),
        "PLA" => (1.10, 30000.0, 60.0, 14.0, 8.0, 1.0),
        "PLA-CF" => (1.15, 31000.0, 45.0, 10.0, 10.0, 0.75),
        "ABS" | "ASA" => (1.20, 34000.0, 30.0, 5.0, 12.0, 0.5),
        _ => (1.30, 36000.0, 30.0, 3.0, 18.0, 0.25),
    }
}

pub fn calc_saturation_vapor_pressure_hpa(temp_c: f64) -> Result<f64, String> {
    let t = require_finite("temp_c", temp_c)?;
    Ok(6.1121 * ((17.502 * t) / (240.97 + t)).exp())
}

pub fn calc_dew_point_c(temp_c: f64, rh_pct: f64) -> Result<f64, String> {
    let t = require_finite("temp_c", temp_c)?;
    let rh = require_finite("rh_pct", rh_pct)?.clamp(0.5, 100.0);
    let gamma = (rh / 100.0).ln() + (17.502 * t) / (240.97 + t);
    Ok((240.97 * gamma) / (17.502 - gamma))
}

pub fn resolve_ambient_state(
    ambient: Option<&AmbientEnvironment>,
    bed_temp_c: f64,
) -> Result<ResolvedAmbientState, String> {
    let bed_t = require_finite("bed_temp_c", bed_temp_c)?;
    let default_env = AmbientEnvironment::nominal();
    let env = ambient.unwrap_or(&default_env);

    let eta_enc = enclosure_coupling_eta(&env.enclosure_type)?;
    if !matches!(
        env.hvac_mode.as_str(),
        "unconditioned" | "ac_cool" | "heating" | "dehumidified"
    ) {
        return Err(format!("未知 hvac_mode={:?}", env.hvac_mode));
    }

    for (fname, val, lo, hi) in [
        ("outdoor_temp_c", env.outdoor_temp_c, -50.0, 65.0),
        ("indoor_temp_c", env.indoor_temp_c, -50.0, 65.0),
        ("chamber_temp_c", env.chamber_temp_c, -50.0, 90.0),
        ("outdoor_rh_pct", env.outdoor_rh_pct, 0.0, 100.0),
        ("indoor_rh_pct", env.indoor_rh_pct, 0.0, 100.0),
        ("chamber_rh_pct", env.chamber_rh_pct, 0.0, 100.0),
        ("ams_rh_pct", env.ams_rh_pct, 0.0, 100.0),
    ] {
        if let Some(v) = val {
            let fv = require_finite(fname, v)?;
            if !(lo..=hi).contains(&fv) {
                return Err(format!("{fname}={fv} 越出物理范围 [{lo}, {hi}]"));
            }
        }
    }

    let t_amb = if let Some(t) = env.indoor_temp_c {
        t
    } else if let Some(t_out) = env.outdoor_temp_c {
        match env.hvac_mode.as_str() {
            "ac_cool" => t_out.min(25.0),
            "heating" => t_out.max(20.0),
            _ => (22.0 + 0.70 * (t_out - 22.0)).clamp(5.0, 42.0),
        }
    } else {
        NOMINAL_AMBIENT_TEMP_C
    };

    let rh_amb = if let Some(rh) = env.indoor_rh_pct {
        rh
    } else if let (Some(t_out), Some(rh_out)) = (env.outdoor_temp_c, env.outdoor_rh_pct) {
        let e_out = (rh_out / 100.0) * calc_saturation_vapor_pressure_hpa(t_out)?;
        let rh_phys = 100.0 * e_out / calc_saturation_vapor_pressure_hpa(t_amb)?;
        let adjusted = match env.hvac_mode.as_str() {
            "ac_cool" => rh_phys.min(60.0),
            "dehumidified" => rh_phys.min(45.0),
            "unconditioned" if t_amb < t_out => rh_phys.min((rh_out + 5.0).min(90.0)),
            _ => rh_phys,
        };
        adjusted.clamp(5.0, 95.0)
    } else {
        NOMINAL_AMBIENT_RH_PCT
    };

    let t_ch = if let Some(tc) = env.chamber_temp_c {
        tc
    } else {
        t_amb + eta_enc * (bed_t - t_amb)
    };

    let rh_ch = if let Some(rc) = env.chamber_rh_pct {
        rc
    } else {
        let e_amb = (rh_amb / 100.0) * calc_saturation_vapor_pressure_hpa(t_amb)?;
        (100.0 * e_amb / calc_saturation_vapor_pressure_hpa(t_ch)?).clamp(5.0, 92.0)
    };

    let dew = calc_dew_point_c(t_amb, rh_amb)?;
    let is_nominal = (t_amb - NOMINAL_AMBIENT_TEMP_C).abs() <= 1e-6
        && (rh_amb - NOMINAL_AMBIENT_RH_PCT).abs() <= 1e-6
        && env.enclosure_type == "enclosed_exhaust_100"
        && env.chamber_temp_c.is_none()
        && env.ams_rh_pct.is_none()
        && env.source == "nominal_default";

    let (confidence, is_live_verified) = match env.source.as_str() {
        "manual_sensor" => {
            let has_room = env.indoor_temp_c.is_some()
                || env.indoor_rh_pct.is_some()
                || env.outdoor_temp_c.is_some()
                || env.outdoor_rh_pct.is_some();
            (if has_room { "high" } else { "medium" }, true)
        }
        "live_open_meteo" => ("medium", true),
        "cached_weather" | "readiness_snapshot" => ("low", false),
        _ => ("low", false),
    };

    Ok(ResolvedAmbientState {
        t_ambient_c: round_n(t_amb, 3),
        rh_ambient_pct: round_n(rh_amb, 3),
        t_chamber_c: round_n(t_ch, 3),
        rh_chamber_pct: round_n(rh_ch, 3),
        dew_point_c: round_n(dew, 3),
        ams_rh_pct: env.ams_rh_pct.map(|v| round_n(v, 2)),
        hvac_mode: env.hvac_mode.clone(),
        enclosure_type: env.enclosure_type.clone(),
        source: env.source.clone(),
        observed_at_utc: env.observed_at_utc.clone(),
        confidence: confidence.to_string(),
        is_live_verified,
        is_nominal,
    })
}

pub fn solve_ambient_hygro_dry_window(
    material_id: &str,
    ambient: Option<&AmbientEnvironment>,
    sealed_container: bool,
    drying_hours: f64,
    age_batch: &str,
    manifest_cap_days: Option<i32>,
    bed_temp_c: f64,
) -> Result<AmbientDryWindowReport, String> {
    let mat = get_material_profile(material_id)?;
    let state = resolve_ambient_state(ambient, bed_temp_c)?;
    let dh = require_finite("drying_hours", drying_hours)?;
    if dh <= 0.0 {
        return Err(format!("drying_hours 必须 > 0, 收到 {dh}"));
    }

    let (p_m, e_d, base_sealed, base_open, bench_h, t_min) = hygro_kinetics(&mat.material_id);
    let (rh_eff, rh_ref) = if let Some(ams) = state.ams_rh_pct {
        (ams.max(5.0), 20.0)
    } else if sealed_container {
        (
            (0.45 * NOMINAL_AMBIENT_RH_PCT + 0.55 * state.rh_ambient_pct).clamp(15.0, 85.0),
            NOMINAL_AMBIENT_RH_PCT,
        )
    } else {
        (state.rh_ambient_pct.max(5.0), NOMINAL_AMBIENT_RH_PCT)
    };

    let t_ref_k = NOMINAL_AMBIENT_TEMP_C + 273.15;
    let t_amb_k = (state.t_ambient_c + 273.15).max(220.0);
    let dry_fac_raw = (rh_ref / rh_eff).powf(2.0 * p_m)
        * (-(e_d / GAS_CONSTANT_R) * (1.0 / t_ref_k - 1.0 / t_amb_k)).exp();
    let dry_fac = dry_fac_raw.min(1.0);
    let batch_mult = if age_batch.trim().eq_ignore_ascii_case("older_batch") {
        0.75
    } else {
        1.0
    };
    let eta_dry = (dh / bench_h).min(1.0) * batch_mult;
    let raw_base = if sealed_container {
        base_sealed
    } else {
        base_open
    };
    let t_base = match (manifest_cap_days, sealed_container) {
        (Some(cap), true) => raw_base.min(cap as f64),
        _ => raw_base,
    };
    let t_eff = t_min.max(t_base * dry_fac * eta_dry);

    Ok(AmbientDryWindowReport {
        material_id: mat.material_id,
        sealed_container,
        drying_hours: dh,
        age_batch: age_batch.to_string(),
        rh_effective_pct: round_n(rh_eff, 3),
        t_ambient_c: state.t_ambient_c,
        material_base_days: round_n(t_base, 3),
        dry_factor_raw: round_n(dry_fac_raw, 6),
        dry_factor: round_n(dry_fac, 6),
        drying_adequacy_eta: round_n(eta_dry, 6),
        effective_dry_max_age_days: round_n(t_eff, 3),
        source: state.source,
    })
}

fn nylon_t_lock(mat: &MaterialThermalProfile) -> Option<f64> {
    match mat.material_id.as_str() {
        "PA" => Some(115.0),
        "PA-CF" => Some(110.0),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn solve_ambient_process_adjustments(
    material_id: &str,
    ambient: Option<&AmbientEnvironment>,
    part_height_mm: Option<f64>,
    dry_age_days: Option<f64>,
    sealed_container: bool,
    drying_hours: f64,
    age_batch: &str,
    bed_temp_c: f64,
    ref_min_layer_time_s: f64,
) -> Result<AmbientProcessAdjustmentReport, String> {
    let mat = get_material_profile(material_id)?;
    let state = resolve_ambient_state(ambient, bed_temp_c)?;
    let dry_win = solve_ambient_hygro_dry_window(
        material_id,
        ambient,
        sealed_container,
        drying_hours,
        age_batch,
        None,
        bed_temp_c,
    )?;

    let t_ch_ref = NOMINAL_AMBIENT_TEMP_C + 0.25 * (bed_temp_c - NOMINAL_AMBIENT_TEMP_C);
    let (psi_freeze, delta_t_hc) = if mat.is_elastomer || mat.glass_transition_c <= 0.0 {
        (1.0, 99.0)
    } else {
        let mut t_creep_ref = mat.glass_transition_c;
        if let Some(t_lock) = nylon_t_lock(&mat) {
            t_creep_ref = t_creep_ref.max(t_lock);
        }
        let denom_f = (t_creep_ref - t_ch_ref).max(5.0);
        (
            ((t_creep_ref - state.t_chamber_c) / denom_f).max(0.10),
            t_creep_ref - state.t_chamber_c,
        )
    };

    let t_solid = 0.5 * (mat.recommended_temp_c + mat.glass_transition_c.max(40.0));
    let psi_cool = ((t_solid - state.t_chamber_c) / (t_solid - t_ch_ref).max(10.0)).max(0.20);

    let h_part = part_height_mm.unwrap_or(0.0);
    let psi_warp = psi_freeze * (1.0 + 0.15 * (h_part / 100.0 - 1.0).max(0.0));

    let xi_moist = if let Some(age_raw) = dry_age_days {
        let age_d = require_finite("dry_age_days", age_raw)?.max(0.0);
        ((age_d / dry_win.effective_dry_max_age_days.max(0.01))
            * (state.rh_ambient_pct - 50.0).max(0.0)
            / 35.0)
            .clamp(0.0, 1.0)
    } else if state.rh_ambient_pct > 55.0 {
        ((state.rh_ambient_pct - 55.0) / 35.0).clamp(0.0, 1.0)
    } else {
        0.0
    };

    let mut warnings = Vec::new();
    let mut failures = Vec::new();

    let is_pla = mat.material_id.to_ascii_uppercase().contains("PLA");
    let (warn_hc, crit_hc) = if is_pla { (22.0, 15.0) } else { (38.0, 28.0) };
    let hc_risk = if mat.is_elastomer {
        "OK"
    } else if delta_t_hc < crit_hc {
        failures.push(format!(
            "热蠕变高危 (heat_creep_risk=CRITICAL): {} 机箱温度 {:.1}°C (ΔT_hc={:.1} K < {} K), 易致喉管堵头, 须开排风/降箱温",
            mat.material_id, state.t_chamber_c, delta_t_hc, crit_hc
        ));
        "CRITICAL"
    } else if delta_t_hc < warn_hc {
        warnings.push(format!(
            "热蠕变预警 (heat_creep_risk=WARN): {} 机箱温度 {:.1}°C (ΔT_hc={:.1} K < {} K), 须保持排风 100%",
            mat.material_id, state.t_chamber_c, delta_t_hc, warn_hc
        ));
        "WARN"
    } else {
        "OK"
    };

    let eff_min_lt = round_n(ref_min_layer_time_s / psi_freeze.min(1.0), 2);
    let flow_tighten = if xi_moist >= 0.40 - 1e-9 { 0.01 } else { 0.0 };
    let ilf_tighten = if xi_moist >= 0.40 - 1e-9 || state.t_chamber_c > 40.0 + 1e-6 {
        0.005
    } else {
        0.0
    };
    let ov_tighten = if xi_moist >= 0.40 - 1e-9 { 2 } else { 0 };
    let extra_seal = if !mat.is_elastomer && psi_freeze < 0.82 {
        1
    } else {
        0
    };

    let mut req_ov_fan = None;
    let mut req_exhaust = false;
    let mat_u = mat.material_id.to_ascii_uppercase();
    let is_cf_mat =
        mat_u.contains("-CF") || mat_u.contains("-GF") || mat.fiber_volume_fraction > 0.0;
    let is_high_temp_chamber =
        crate::physics::airflow::is_high_temp_chamber_material(&mat.material_id);
    if hc_risk != "OK" || (!is_high_temp_chamber && state.t_chamber_c >= 39.0) {
        req_exhaust = true;
        if mat_u.contains("PETG") {
            if is_cf_mat || hc_risk == "CRITICAL" || state.t_chamber_c >= 42.0 {
                req_ov_fan = Some(90);
            } else {
                req_ov_fan = Some(80);
            }
        }
    }

    let cold_warp = state.t_ambient_c < 16.0 - 1e-6 || state.t_chamber_c < 28.0 - 1e-6;
    let mut rec_fan_max = None;
    if cold_warp {
        if mat_u.contains("PETG") {
            rec_fan_max = Some(48);
        }
        if h_part >= 100.0 {
            warnings.push(format!(
                "冬季低温高件翘曲预警 (T_amb={:.1}°C, T_ch={:.1}°C, H={:.1} mm, ψ_warp={:.2}): 保持热床恒温 >=70°C 与预热保温 >=5-10 min, 常规 fan_max 建议 <= {}% (悬垂/桥接风 90% 严禁下调)",
                state.t_ambient_c,
                state.t_chamber_c,
                h_part,
                psi_warp,
                rec_fan_max.unwrap_or(50)
            ));
        } else {
            warnings.push(format!(
                "低温环境提示 (T_amb={:.1}°C, T_ch={:.1}°C): 保持热床恒温, 常规风冷勿过高防层间冷焊 (悬垂/桥接风严禁下调)",
                state.t_ambient_c, state.t_chamber_c
            ));
        }
    }
    if let Some(age_d) = dry_age_days
        && age_d > dry_win.effective_dry_max_age_days + 1e-6
    {
        failures.push(format!(
            "耗材受潮超窗: 烘干已过 {age_d} 天 > 当前环境有效窗口 {:.2} 天 (请先重烘, 严禁下调 flow_ratio 掩盖湿料)",
            dry_win.effective_dry_max_age_days
        ));
    }

    Ok(AmbientProcessAdjustmentReport {
        material_id: mat.material_id,
        resolved: state,
        dry_window: dry_win,
        psi_freeze: round_n(psi_freeze, 6),
        psi_cool: round_n(psi_cool, 6),
        psi_warp: round_n(psi_warp, 6),
        xi_moist: round_n(xi_moist, 6),
        delta_t_heat_creep_k: round_n(delta_t_hc, 3),
        heat_creep_risk: hc_risk.to_string(),
        effective_min_layer_time_s: eff_min_lt,
        flow_cap_tighten: flow_tighten,
        ilf_cap_tighten: ilf_tighten,
        overlap_cap_tighten_pct: ov_tighten,
        extra_bridge_sealing_layers: extra_seal,
        cold_warp_risk: cold_warp,
        recommended_normal_fan_max_pct: rec_fan_max,
        required_overhang_fan_min_pct: req_ov_fan,
        require_full_exhaust_fan: req_exhaust,
        warnings,
        failures,
    })
}

/// Offline fuse: returns true in test harnesses or when offline env flags are set.
pub fn is_offline_fuse_active(explicit_offline: bool) -> bool {
    if explicit_offline {
        return true;
    }
    for var in [
        "M3F_OFFLINE",
        "SOLIDWARE_OFFLINE",
        "HARDWARE_KIT_OFFLINE",
        "PYTEST_CURRENT_TEST",
    ] {
        if let Ok(v) = std::env::var(var) {
            let trimmed = v.trim();
            if !trimmed.is_empty() && trimmed != "0" && !trimmed.eq_ignore_ascii_case("false") {
                return true;
            }
        }
    }
    false
}

/// PII-free local ambient cache payload (never stores IP, exact lat/lon, or city name).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedAmbientPayload {
    pub schema_version: u32,
    pub outdoor_temp_c: f64,
    pub outdoor_rh_pct: f64,
    pub observed_at_utc: String,
    pub source: String,
}

pub fn default_ambient_cache_path() -> Option<PathBuf> {
    if let Ok(dir) = std::env::var("M3F_CACHE_DIR")
        && !dir.trim().is_empty()
    {
        return Some(PathBuf::from(dir).join("ambient_weather_cache.json"));
    }
    #[cfg(target_os = "windows")]
    if let Ok(appdata) = std::env::var("LOCALAPPDATA").or_else(|_| std::env::var("APPDATA"))
        && !appdata.trim().is_empty()
    {
        return Some(
            PathBuf::from(appdata)
                .join("m3f")
                .join("ambient_weather_cache.json"),
        );
    }
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        return Some(
            PathBuf::from(home)
                .join(".cache")
                .join("m3f")
                .join("ambient_weather_cache.json"),
        );
    }
    None
}

pub fn load_ambient_cache(path: &Path, max_age_hours: f64) -> Option<AmbientEnvironment> {
    let raw = crate::io_util::read_bounded_utf8_nofollow(path, 64 * 1024).ok()?;
    let payload: CachedAmbientPayload = serde_json::from_str(&raw).ok()?;
    let obs = DateTime::parse_from_rfc3339(&payload.observed_at_utc).ok()?;
    let age_s = (Utc::now() - obs.with_timezone(&Utc)).num_seconds() as f64;
    if age_s < -600.0 || age_s > max_age_hours * 3600.0 {
        return None;
    }
    Some(AmbientEnvironment {
        outdoor_temp_c: Some(payload.outdoor_temp_c),
        outdoor_rh_pct: Some(payload.outdoor_rh_pct),
        indoor_temp_c: None,
        indoor_rh_pct: None,
        chamber_temp_c: None,
        chamber_rh_pct: None,
        ams_rh_pct: None,
        hvac_mode: "unconditioned".to_string(),
        enclosure_type: "enclosed_exhaust_100".to_string(),
        source: "cached_weather".to_string(),
        observed_at_utc: Some(payload.observed_at_utc),
    })
}

pub fn save_ambient_cache(
    path: &Path,
    outdoor_temp_c: f64,
    outdoor_rh_pct: f64,
    observed_at_utc: &str,
) -> Result<(), String> {
    let payload = CachedAmbientPayload {
        schema_version: 1,
        outdoor_temp_c: round_n(outdoor_temp_c, 2),
        outdoor_rh_pct: round_n(outdoor_rh_pct, 2),
        observed_at_utc: observed_at_utc.to_string(),
        source: "cached_weather".to_string(),
    };
    let text = serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?;
    crate::io_util::write_private_atomic(path, format!("{text}\n").as_bytes())
        .map_err(|e| format!("原子落盘缓存失败: {e}"))
}

/// Pure-Rust HTTPS GET (rustls + ring + webpki-roots, zero OpenSSL/dylib deps).
pub fn https_get_json_body(
    host: &str,
    path_and_query: &str,
    timeout_secs: u64,
) -> Result<serde_json::Value, String> {
    use std::net::ToSocketAddrs;

    let mut roots = RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let config = ClientConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .map_err(|e| format!("TLS 协议版本初始化失败: {e}"))?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let server_name = ServerName::try_from(host.to_string())
        .map_err(|e| format!("无效 HTTPS 主机名 {host:?}: {e}"))?;
    let conn = ClientConnection::new(Arc::new(config), server_name)
        .map_err(|e| format!("TLS 握手初始化失败: {e}"))?;

    let addr = format!("{host}:443");
    let timeout = Duration::from_secs(timeout_secs.max(1));
    let mut sock_addrs = addr
        .to_socket_addrs()
        .map_err(|e| format!("DNS 解析 {addr} 失败: {e}"))?;
    let mut last_err = None;
    let mut tcp_opt = None;
    for sa in &mut sock_addrs {
        match TcpStream::connect_timeout(&sa, timeout) {
            Ok(s) => {
                tcp_opt = Some(s);
                break;
            }
            Err(e) => last_err = Some(e),
        }
    }
    let tcp = tcp_opt.ok_or_else(|| {
        format!(
            "连接 {addr} 失败: {}",
            last_err
                .map(|e| e.to_string())
                .unwrap_or_else(|| "no resolved addresses".into())
        )
    })?;
    let _ = tcp.set_read_timeout(Some(timeout));
    let _ = tcp.set_write_timeout(Some(timeout));

    let mut tls = StreamOwned::new(conn, tcp);
    let req = format!(
        "GET {path_and_query} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: m3f/0.1\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
    );
    tls.write_all(req.as_bytes())
        .map_err(|e| format!("HTTPS 发送请求失败: {e}"))?;
    tls.flush().ok();

    let mut raw = Vec::new();
    let _ = tls.take(256 * 1024).read_to_end(&mut raw);
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "HTTPS 响应缺少头部分隔符".to_string())?;
    let header_str = std::str::from_utf8(&raw[..sep]).unwrap_or("");
    let status_line = header_str.lines().next().unwrap_or("");
    if !status_line.contains(" 200 ") {
        return Err(format!("HTTPS 状态非 200: {status_line}"));
    }
    let body_raw = &raw[sep + 4..];
    let is_chunked = header_str.lines().any(|l| {
        l.to_ascii_lowercase().starts_with("transfer-encoding:")
            && l.to_ascii_lowercase().contains("chunked")
    });
    let body_bytes: std::borrow::Cow<'_, [u8]> = if is_chunked {
        std::borrow::Cow::Owned(decode_chunked_body(body_raw)?)
    } else {
        std::borrow::Cow::Borrowed(body_raw)
    };
    serde_json::from_slice(&body_bytes).map_err(|e| format!("JSON 响应解析失败: {e}"))
}

fn decode_chunked_body(mut data: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    while let Some(pos) = data.windows(2).position(|w| w == b"\r\n") {
        let sz_str = std::str::from_utf8(&data[..pos])
            .map_err(|_| "chunk 长度非 UTF-8".to_string())?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let sz =
            usize::from_str_radix(sz_str, 16).map_err(|_| format!("非法 chunk 长度 {sz_str:?}"))?;
        data = &data[pos + 2..];
        if sz == 0 {
            break;
        }
        if data.len() < sz {
            return Err("chunk 数据截断".into());
        }
        out.extend_from_slice(&data[..sz]);
        data = &data[sz..];
        if data.starts_with(b"\r\n") {
            data = &data[2..];
        }
    }
    Ok(out)
}

/// Acquire ambient environment with strict fallback chain:
/// 1) manual/explicit -> 2) fresh cache -> 3) live Open-Meteo (if not offline) -> 4) stale cache -> 5) nominal default.
pub fn fetch_or_resolve_ambient_environment(
    manual_override: Option<AmbientEnvironment>,
    offline: bool,
    cache_path: Option<&Path>,
    lat_lon: Option<(f64, f64)>,
) -> AmbientEnvironment {
    if let Some(env) = manual_override {
        return env;
    }
    let default_path = default_ambient_cache_path();
    let eff_cache = cache_path.or(default_path.as_deref());
    if let Some(cp) = eff_cache
        && let Some(fresh) = load_ambient_cache(cp, AMBIENT_CACHE_TTL_HOURS)
    {
        return fresh;
    }
    if !is_offline_fuse_active(offline)
        && let Some((lat, lon)) = lat_lon
    {
        let query = format!(
            "/v1/forecast?latitude={lat:.3}&longitude={lon:.3}&current=temperature_2m,relative_humidity_2m&timezone=UTC"
        );
        if let Ok(json) = https_get_json_body("api.open-meteo.com", &query, 4)
            && let Some(cur) = json.get("current")
            && let (Some(t), Some(rh)) = (
                cur.get("temperature_2m").and_then(|v| v.as_f64()),
                cur.get("relative_humidity_2m").and_then(|v| v.as_f64()),
            )
            && t.is_finite()
            && rh.is_finite()
        {
            let now_iso = Utc::now().to_rfc3339();
            if let Some(cp) = eff_cache {
                let _ = save_ambient_cache(cp, t, rh, &now_iso);
            }
            return AmbientEnvironment {
                outdoor_temp_c: Some(t),
                outdoor_rh_pct: Some(rh),
                indoor_temp_c: None,
                indoor_rh_pct: None,
                chamber_temp_c: None,
                chamber_rh_pct: None,
                ams_rh_pct: None,
                hvac_mode: "unconditioned".to_string(),
                enclosure_type: "enclosed_exhaust_100".to_string(),
                source: "live_open_meteo".to_string(),
                observed_at_utc: Some(now_iso),
            };
        }
    }
    if let Some(cp) = eff_cache
        && let Some(stale) = load_ambient_cache(cp, AMBIENT_CACHE_MAX_STALE_HOURS)
    {
        return stale;
    }
    AmbientEnvironment::nominal()
}

pub const TEMP_MIN_C: f64 = -50.0;
pub const TEMP_MAX_C: f64 = 65.0;
pub const RH_MIN_PCT: f64 = 0.0;
pub const RH_MAX_PCT: f64 = 100.0;

pub const ALLOWED_AMBIENT_SOURCES: &[&str] = &[
    "manual_sensor",
    "live_open_meteo",
    "cached_weather",
    "readiness_snapshot",
    "nominal_default",
];

pub const ALLOWED_HVAC_MODES: &[&str] = &["unconditioned", "ac_cool", "heating", "dehumidified"];
pub const ALLOWED_ENCLOSURE_TYPES: &[&str] =
    &["enclosed_exhaust_100", "enclosed_passive", "open_frame"];

pub const ALLOWED_AMBIENT_SNAPSHOT_KEYS: &[&str] = &[
    "ambient_temp_c",
    "ambient_rh_pct",
    "chamber_temp_c",
    "chamber_rh_pct",
    "outdoor_temp_c",
    "outdoor_rh_pct",
    "ams_rh_pct",
    "hvac_mode",
    "enclosure_type",
    "observed_at_utc",
    "source",
    "sensor_calibrated",
    "climate_band",
];

pub const FORBIDDEN_PII_KEYS: &[&str] = &[
    "latitude",
    "longitude",
    "lat",
    "lon",
    "ip",
    "ip_address",
    "client_ip",
    "city",
    "address",
    "location",
    "region",
    "country",
    "postal_code",
    "raw_api_response",
];

pub fn classify_climate_band(temp_c: f64, rh_pct: f64) -> Result<&'static str, String> {
    let t = require_finite("temp_c", temp_c)?;
    let rh = require_finite("rh_pct", rh_pct)?;
    if !(TEMP_MIN_C..=TEMP_MAX_C).contains(&t) {
        return Err(format!(
            "temp_c={t} 越出物理合法范围 [{TEMP_MIN_C}, {TEMP_MAX_C}]"
        ));
    }
    if !(RH_MIN_PCT..=RH_MAX_PCT).contains(&rh) {
        return Err(format!(
            "rh_pct={rh} 越出物理合法范围 [{RH_MIN_PCT}, {RH_MAX_PCT}]"
        ));
    }
    if t >= 28.0 {
        return Ok(if rh >= 65.0 { "hot_humid" } else { "hot_dry" });
    }
    if t <= 15.0 {
        return Ok(if rh >= 65.0 { "cold_humid" } else { "cold_dry" });
    }
    if rh >= 65.0 {
        return Ok("temperate_humid");
    }
    if rh <= 35.0 {
        return Ok("temperate_dry");
    }
    Ok("temperate_nominal")
}

pub fn contains_ip_string(text: &str) -> bool {
    for raw_tok in text.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                ',' | ';' | '=' | '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']' | '{' | '}'
            )
    }) {
        let tok = raw_tok.trim();
        if tok.is_empty() || (!tok.contains(':') && !tok.contains('.')) {
            continue;
        }
        let no_zone = tok.split('%').next().unwrap_or(tok);
        let cand = no_zone.trim_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | '/'));
        if cand.is_empty() || (!cand.contains('.') && !cand.contains(':')) {
            continue;
        }
        if cand.parse::<std::net::IpAddr>().is_ok() {
            return true;
        }
        if let Some((ip_part, port_part)) = cand.rsplit_once(':')
            && port_part.chars().all(|c| c.is_ascii_digit())
            && !port_part.is_empty()
            && ip_part.parse::<std::net::IpAddr>().is_ok()
        {
            return true;
        }
    }
    false
}

pub fn validate_ambient_snapshot_dict(
    raw: &serde_json::Map<String, serde_json::Value>,
) -> Vec<String> {
    let mut errors = Vec::new();
    for (ks, v) in raw {
        let klow = ks.trim().to_ascii_lowercase();
        if FORBIDDEN_PII_KEYS.contains(&klow.as_str())
            || !ALLOWED_AMBIENT_SNAPSHOT_KEYS.contains(&ks.as_str())
        {
            errors.push(format!(
                "ambient_snapshot 包含禁止/非白名单键 {ks:?} (严禁入库 PII/经纬度/IP/城市名)"
            ));
            continue;
        }
        if let Some(s) = v.as_str()
            && contains_ip_string(s)
        {
            errors.push(format!(
                "ambient_snapshot[{ks:?}] 含疑似 IP 地址字符串, 严禁入库"
            ));
            continue;
        }
        if v.is_null() {
            continue;
        }
        match ks.as_str() {
            "ambient_temp_c" | "chamber_temp_c" | "outdoor_temp_c" => match v.as_f64() {
                Some(fv) if fv.is_finite() && (TEMP_MIN_C..=TEMP_MAX_C).contains(&fv) => {}
                _ => errors.push(format!(
                    "ambient_snapshot: {ks}={v} 越出物理合法范围 [{TEMP_MIN_C}, {TEMP_MAX_C}]"
                )),
            },
            "ambient_rh_pct" | "chamber_rh_pct" | "outdoor_rh_pct" | "ams_rh_pct" => {
                match v.as_f64() {
                    Some(fv) if fv.is_finite() && (RH_MIN_PCT..=RH_MAX_PCT).contains(&fv) => {}
                    _ => errors.push(format!(
                        "ambient_snapshot: {ks}={v} 越出物理合法范围 [{RH_MIN_PCT}, {RH_MAX_PCT}]"
                    )),
                }
            }
            "source" => {
                let s = v.as_str().unwrap_or("");
                if !ALLOWED_AMBIENT_SOURCES.contains(&s) {
                    errors.push(format!(
                        "ambient_snapshot.source={v} 非合法来源 {ALLOWED_AMBIENT_SOURCES:?}"
                    ));
                }
            }
            "hvac_mode" => {
                let s = v.as_str().unwrap_or("");
                if !ALLOWED_HVAC_MODES.contains(&s) {
                    errors.push(format!(
                        "ambient_snapshot.hvac_mode={v} 非合法枚举 {ALLOWED_HVAC_MODES:?}"
                    ));
                }
            }
            "enclosure_type" => {
                let s = v.as_str().unwrap_or("");
                if !ALLOWED_ENCLOSURE_TYPES.contains(&s) {
                    errors.push(format!(
                        "ambient_snapshot.enclosure_type={v} 非合法枚举 {ALLOWED_ENCLOSURE_TYPES:?}"
                    ));
                }
            }
            "sensor_calibrated" if !v.is_boolean() => {
                errors.push(format!(
                    "ambient_snapshot.sensor_calibrated={v} 必须为布尔值"
                ));
            }
            _ => {}
        }
    }
    errors
}

pub fn ambient_from_snapshot(
    raw: &serde_json::Map<String, serde_json::Value>,
) -> Result<AmbientEnvironment, String> {
    let errs = validate_ambient_snapshot_dict(raw);
    if !errs.is_empty() {
        return Err(errs.join("; "));
    }
    let get_f = |k: &str| raw.get(k).and_then(|v| v.as_f64());
    let get_s = |k: &str, d: &str| raw.get(k).and_then(|v| v.as_str()).unwrap_or(d).to_string();
    Ok(AmbientEnvironment {
        outdoor_temp_c: get_f("outdoor_temp_c"),
        outdoor_rh_pct: get_f("outdoor_rh_pct"),
        indoor_temp_c: get_f("ambient_temp_c"),
        indoor_rh_pct: get_f("ambient_rh_pct"),
        chamber_temp_c: get_f("chamber_temp_c"),
        chamber_rh_pct: get_f("chamber_rh_pct"),
        ams_rh_pct: get_f("ams_rh_pct"),
        hvac_mode: get_s("hvac_mode", "unconditioned"),
        enclosure_type: get_s("enclosure_type", "enclosed_exhaust_100"),
        source: get_s("source", "readiness_snapshot"),
        observed_at_utc: raw
            .get("observed_at_utc")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string()),
    })
}
