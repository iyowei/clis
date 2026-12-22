//! In-service retention (Lamé interference + viscoelastic creep + vibration), heatset fastener
//! pullout/torque, thermal/resonance environment profile, and MIL-STD-810H 26-orientation drop shock.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy)]
struct MechMaterialProps {
    e_xy_mpa: f64,
    nu_xy: f64,
    sigma_allow_mpa: f64,
    tau_allow_mpa: f64,
    tg_c: f64,
    hdt_c: f64,
    cte_per_k: f64,
    density_g_cm3: f64,
    creep_c0: f64,
    creep_n: f64,
}

fn lookup_material(material_id: &str, strict_stock: bool) -> Result<MechMaterialProps, String> {
    let key = material_id.trim().to_ascii_uppercase();
    match key.as_str() {
        "PETG-CF" => Ok(MechMaterialProps {
            e_xy_mpa: 3800.0,
            nu_xy: 0.35,
            sigma_allow_mpa: 48.0,
            tau_allow_mpa: 24.0,
            tg_c: 80.0,
            hdt_c: 74.0,
            cte_per_k: 3.2e-5,
            density_g_cm3: 1.32,
            creep_c0: 0.055,
            creep_n: 0.14,
        }),
        "PETG" => Ok(MechMaterialProps {
            e_xy_mpa: 2100.0,
            nu_xy: 0.36,
            sigma_allow_mpa: 42.0,
            tau_allow_mpa: 21.0,
            tg_c: 78.0,
            hdt_c: 69.0,
            cte_per_k: 6.0e-5,
            density_g_cm3: 1.27,
            creep_c0: 0.105,
            creep_n: 0.16,
        }),
        "PLA" if !strict_stock => Ok(MechMaterialProps {
            e_xy_mpa: 3100.0,
            nu_xy: 0.35,
            sigma_allow_mpa: 52.0,
            tau_allow_mpa: 26.0,
            tg_c: 58.0,
            hdt_c: 55.0,
            cte_per_k: 6.8e-5,
            density_g_cm3: 1.24,
            creep_c0: 0.140,
            creep_n: 0.18,
        }),
        "ABS" | "ASA" if !strict_stock => Ok(MechMaterialProps {
            e_xy_mpa: 2200.0,
            nu_xy: 0.35,
            sigma_allow_mpa: 40.0,
            tau_allow_mpa: 20.0,
            tg_c: 100.0,
            hdt_c: 92.0,
            cte_per_k: 8.5e-5,
            density_g_cm3: 1.07,
            creep_c0: 0.060,
            creep_n: 0.13,
        }),
        "PA6-CF" | "PA-CF" if !strict_stock => Ok(MechMaterialProps {
            e_xy_mpa: 5500.0,
            nu_xy: 0.34,
            sigma_allow_mpa: 75.0,
            tau_allow_mpa: 35.0,
            tg_c: 70.0,
            hdt_c: 180.0,
            cte_per_k: 2.5e-5,
            density_g_cm3: 1.19,
            creep_c0: 0.045,
            creep_n: 0.12,
        }),
        other => {
            if strict_stock {
                Err(format!(
                    "strict-stock mode only allows PETG-CF / PETG, rejected {other:?}"
                ))
            } else {
                Err(format!(
                    "unknown mechanical material {other:?} (supported: PETG-CF, PETG, PLA, ABS, ASA, PA6-CF)"
                ))
            }
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct ServiceRetentionRequest {
    #[serde(default = "default_petg_cf")]
    pub material_id: String,
    #[serde(default)]
    pub strict_stock: bool,
    #[serde(default = "default_mu")]
    pub friction_coeff: f64,
    #[serde(default = "default_preload")]
    pub clamp_preload_n: f64,
    #[serde(default = "default_radius")]
    pub effective_radius_mm: f64,
    #[serde(default = "default_torque")]
    pub applied_torque_nm: f64,
    #[serde(default = "default_axial")]
    pub applied_axial_n: f64,
    #[serde(default = "default_mass")]
    pub mass_kg: f64,
    #[serde(default)]
    pub vibration_g_rms: f64,
    #[serde(default = "default_temp")]
    pub operating_temp_c: f64,
    #[serde(default = "default_hours")]
    pub service_hours: f64,
    #[serde(default)]
    pub interference_radial_mm: f64,
    #[serde(default = "default_ri")]
    pub inner_radius_mm: f64,
    #[serde(default = "default_ro")]
    pub outer_radius_mm: f64,
    #[serde(default = "default_clen")]
    pub contact_length_mm: f64,
    #[serde(default = "default_sf_15")]
    pub min_safety_factor: f64,
}

fn default_petg_cf() -> String {
    "PETG-CF".into()
}
fn default_mu() -> f64 {
    0.22
}
fn default_preload() -> f64 {
    120.0
}
fn default_radius() -> f64 {
    15.0
}
fn default_torque() -> f64 {
    0.15
}
fn default_axial() -> f64 {
    10.0
}
fn default_mass() -> f64 {
    0.1
}
fn default_temp() -> f64 {
    25.0
}
fn default_hours() -> f64 {
    1000.0
}
fn default_ri() -> f64 {
    10.0
}
fn default_ro() -> f64 {
    14.0
}
fn default_clen() -> f64 {
    10.0
}
fn default_sf_15() -> f64 {
    1.5
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ServiceRetentionResponse {
    pub passed: bool,
    pub initial_sf: f64,
    pub aged_creep_sf: f64,
    pub vibration_sf: f64,
    pub creep_retention: f64,
    pub lame_hoop_mpa: f64,
    pub failures: Vec<String>,
}

pub fn audit_in_service_retention(
    req: &ServiceRetentionRequest,
) -> Result<ServiceRetentionResponse, String> {
    let mat = lookup_material(&req.material_id, req.strict_stock)?;
    if req.friction_coeff <= 0.0 || req.effective_radius_mm <= 0.0 || req.min_safety_factor <= 0.0 {
        return Err(
            "friction_coeff, effective_radius_mm, and min_safety_factor must be > 0".into(),
        );
    }
    if req.clamp_preload_n < 0.0
        || req.applied_torque_nm < 0.0
        || req.applied_axial_n < 0.0
        || req.mass_kg < 0.0
    {
        return Err("loads and mass cannot be negative".into());
    }

    let mut failures = Vec::new();
    let mut lame_normal_n = 0.0f64;
    let mut lame_hoop_mpa = 0.0f64;
    if req.interference_radial_mm > 0.0 {
        if req.inner_radius_mm <= 0.0
            || req.outer_radius_mm <= req.inner_radius_mm
            || req.contact_length_mm <= 0.0
        {
            return Err("interference requires 0 < inner_radius_mm < outer_radius_mm and contact_length_mm > 0".into());
        }
        let r_i = req.inner_radius_mm;
        let r_o = req.outer_radius_mm;
        let ratio = (r_o * r_o + r_i * r_i) / (r_o * r_o - r_i * r_i);
        let p_c = (req.interference_radial_mm / r_i) * mat.e_xy_mpa / (ratio + mat.nu_xy);
        lame_hoop_mpa = p_c * ratio;
        lame_normal_n = 2.0 * std::f64::consts::PI * r_i * req.contact_length_mm * p_c;
        if lame_hoop_mpa > mat.sigma_allow_mpa {
            failures.push(format!(
                "Lame hoop stress {lame_hoop_mpa:.2} MPa exceeds allowable {:.2} MPa",
                mat.sigma_allow_mpa
            ));
        }
    }

    let dt = (req.operating_temp_c - 23.0).clamp(-30.0, 80.0);
    let hours = req.service_hours.max(1.0);
    let relax_term = mat.creep_c0 * (0.045 * dt).exp() * hours.powf(mat.creep_n);
    let creep_retention = (1.0 / (1.0 + relax_term)).clamp(0.05, 1.0);

    let init_normal_n = req.clamp_preload_n + lame_normal_n;
    let aged_normal_n = init_normal_n * creep_retention;
    let dyn_vib_n = req.mass_kg * 3.0 * req.vibration_g_rms.max(0.0) * 9.80665;
    let demand_axial_n = req.applied_axial_n + dyn_vib_n;

    let res_axial_init = req.friction_coeff * init_normal_n;
    let res_torque_init = req.friction_coeff * init_normal_n * (req.effective_radius_mm * 1e-3);
    let res_axial_aged = req.friction_coeff * aged_normal_n;
    let res_torque_aged = req.friction_coeff * aged_normal_n * (req.effective_radius_mm * 1e-3);

    let ratio_or_inf = |dem: f64, cap: f64| -> f64 {
        if cap > 0.0 {
            dem / cap
        } else if dem > 0.0 {
            f64::INFINITY
        } else {
            0.0
        }
    };
    let util_init = (ratio_or_inf(req.applied_axial_n, res_axial_init).powi(2)
        + ratio_or_inf(req.applied_torque_nm, res_torque_init).powi(2))
    .sqrt();
    let initial_sf = if util_init > 1e-12 {
        1.0 / util_init
    } else {
        99.0
    };

    let util_aged = (ratio_or_inf(demand_axial_n, res_axial_aged).powi(2)
        + ratio_or_inf(req.applied_torque_nm, res_torque_aged).powi(2))
    .sqrt();
    let aged_creep_sf = if util_aged > 1e-12 {
        1.0 / util_aged
    } else {
        99.0
    };

    let vibration_sf = if dyn_vib_n > 1e-12 {
        res_axial_aged / dyn_vib_n
    } else {
        99.0
    };

    if aged_creep_sf < req.min_safety_factor {
        failures.push(format!(
            "Aged creep retention SF {aged_creep_sf:.2} < min {:.2} (retention {:.1}%)",
            req.min_safety_factor,
            creep_retention * 100.0
        ));
    }

    Ok(ServiceRetentionResponse {
        passed: failures.is_empty(),
        initial_sf,
        aged_creep_sf,
        vibration_sf,
        creep_retention,
        lame_hoop_mpa,
        failures,
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct FastenerRetentionRequest {
    #[serde(default = "default_d3")]
    pub nominal_d_mm: f64,
    #[serde(default = "default_od4")]
    pub insert_od_mm: f64,
    #[serde(default = "default_od4")]
    pub insert_length_mm: f64,
    #[serde(default = "default_petg_cf")]
    pub material_id: String,
    #[serde(default)]
    pub strict_stock: bool,
    #[serde(default = "default_f50")]
    pub axial_load_n: f64,
    #[serde(default = "default_f20")]
    pub shear_load_n: f64,
    #[serde(default)]
    pub vibration_g_rms: f64,
    #[serde(default = "default_true")]
    pub has_anti_loosening: bool,
    #[serde(default = "default_temp")]
    pub operating_temp_c: f64,
    #[serde(default = "default_sf_18")]
    pub min_safety_factor: f64,
}

fn default_d3() -> f64 {
    3.0
}
fn default_od4() -> f64 {
    4.0
}
fn default_f50() -> f64 {
    50.0
}
fn default_f20() -> f64 {
    20.0
}
fn default_true() -> bool {
    true
}
fn default_sf_18() -> f64 {
    1.8
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FastenerRetentionResponse {
    pub passed: bool,
    pub pullout_capacity_n: f64,
    pub strip_torque_nm: f64,
    pub recommended_torque_nm: f64,
    pub preload_n: f64,
    pub failures: Vec<String>,
}

pub fn audit_fastener_retention(
    req: &FastenerRetentionRequest,
) -> Result<FastenerRetentionResponse, String> {
    let mat = lookup_material(&req.material_id, req.strict_stock)?;
    if req.nominal_d_mm <= 0.0
        || req.insert_od_mm <= req.nominal_d_mm
        || req.insert_length_mm <= 0.0
    {
        return Err("invalid fastener nominal_d_mm / insert_od_mm / insert_length_mm".into());
    }
    let thermal_factor = (1.0 - 0.008 * (req.operating_temp_c - 23.0).max(0.0)).clamp(0.25, 1.0);
    let eff_len = (req.insert_length_mm * 0.85).max(0.5);
    let pullout_n = std::f64::consts::PI
        * req.insert_od_mm
        * eff_len
        * mat.tau_allow_mpa
        * thermal_factor
        * 0.55;
    let strip_torque_nm = pullout_n * 0.16 * (req.insert_od_mm * 1e-3);
    let rec_torque_nm = 0.50 * strip_torque_nm;
    let preload_n = rec_torque_nm / (0.20 * req.nominal_d_mm * 1e-3);

    let eq_demand = (req.axial_load_n.powi(2) + (req.shear_load_n * 1.4).powi(2)).sqrt();
    let pullout_sf = if eq_demand > 1e-9 {
        pullout_n / eq_demand
    } else {
        99.0
    };

    let mut failures = Vec::new();
    if pullout_sf < req.min_safety_factor {
        failures.push(format!(
            "Heatset pullout/shear SF {pullout_sf:.2} < {:.2} (capacity {pullout_n:.1} N)",
            req.min_safety_factor
        ));
    }
    if req.vibration_g_rms >= 0.8 && !req.has_anti_loosening {
        failures.push(format!(
            "Vibration {:.1} g RMS requires anti-loosening (lock washer / nylon nut / threadlocker)",
            req.vibration_g_rms
        ));
    }
    Ok(FastenerRetentionResponse {
        passed: failures.is_empty(),
        pullout_capacity_n: pullout_n,
        strip_torque_nm,
        recommended_torque_nm: rec_torque_nm,
        preload_n: preload_n.min(pullout_n * 0.85),
        failures,
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct EnvironmentProfileRequest {
    #[serde(default = "default_petg_cf")]
    pub material_id: String,
    #[serde(default)]
    pub strict_stock: bool,
    #[serde(default = "default_peak_t")]
    pub peak_ambient_c: f64,
    #[serde(default)]
    pub min_ambient_c: f64,
    #[serde(default = "default_clr")]
    pub nominal_clearance_mm: f64,
    #[serde(default = "default_span")]
    pub feature_span_mm: f64,
    #[serde(default = "default_mate_cte")]
    pub mate_cte_per_k: f64,
    #[serde(default = "default_cant_l")]
    pub cantilever_length_mm: f64,
    #[serde(default = "default_od4")]
    pub section_thickness_mm: f64,
    #[serde(default)]
    pub excitation_hz: f64,
    #[serde(default = "default_hdt_m")]
    pub min_hdt_margin_c: f64,
    #[serde(default = "default_freq_sep")]
    pub min_freq_separation_ratio: f64,
}

fn default_peak_t() -> f64 {
    45.0
}
fn default_clr() -> f64 {
    0.25
}
fn default_span() -> f64 {
    40.0
}
fn default_mate_cte() -> f64 {
    1.2e-5
}
fn default_cant_l() -> f64 {
    45.0
}
fn default_hdt_m() -> f64 {
    10.0
}
fn default_freq_sep() -> f64 {
    0.25
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnvironmentProfileResponse {
    pub passed: bool,
    pub hdt_margin_c: f64,
    pub tg_margin_c: f64,
    pub min_clearance_after_thermal_mm: f64,
    pub natural_freq_hz: f64,
    pub freq_separation_ratio: f64,
    pub failures: Vec<String>,
}

pub fn audit_environment_profile(
    req: &EnvironmentProfileRequest,
) -> Result<EnvironmentProfileResponse, String> {
    let mat = lookup_material(&req.material_id, req.strict_stock)?;
    let mut failures = Vec::new();
    let hdt_margin_c = mat.hdt_c - req.peak_ambient_c;
    let tg_margin_c = mat.tg_c - req.peak_ambient_c;
    if hdt_margin_c < req.min_hdt_margin_c {
        failures.push(format!(
            "{} HDT margin {hdt_margin_c:.1}C (HDT {:.1}C vs peak {:.1}C) < {:.1}C",
            req.material_id, mat.hdt_c, req.peak_ambient_c, req.min_hdt_margin_c
        ));
    }
    let d_alpha = mat.cte_per_k - req.mate_cte_per_k;
    let delta_hot = req.feature_span_mm * d_alpha * (req.peak_ambient_c - 23.0);
    let delta_cold = req.feature_span_mm * d_alpha * (req.min_ambient_c - 23.0);
    let min_clearance_after_thermal = req.nominal_clearance_mm + delta_hot.min(delta_cold);
    if req.nominal_clearance_mm > 0.0 && min_clearance_after_thermal < 0.02 {
        failures.push(format!(
            "Worst thermal clearance {min_clearance_after_thermal:.3} mm < 0.020 mm binding limit"
        ));
    }
    let l_m = req.cantilever_length_mm.max(2.0) * 1e-3;
    let t_m = req.section_thickness_mm.max(0.4) * 1e-3;
    let e_pa = mat.e_xy_mpa * 1e6;
    let rho = mat.density_g_cm3 * 1000.0;
    let nat_freq_hz = (1.87510407_f64.powi(2) / (2.0 * std::f64::consts::PI * l_m * l_m))
        * (e_pa * t_m * t_m / (12.0 * rho)).sqrt();
    let sep = if req.excitation_hz > 1e-3 {
        ((nat_freq_hz / req.excitation_hz) - 1.0).abs()
    } else {
        9.9
    };
    if req.excitation_hz > 1e-3 && sep < req.min_freq_separation_ratio {
        failures.push(format!(
            "Natural freq {nat_freq_hz:.1} Hz vs excitation {:.1} Hz separation {:.1}% < {:.1}%",
            req.excitation_hz,
            sep * 100.0,
            req.min_freq_separation_ratio * 100.0
        ));
    }
    Ok(EnvironmentProfileResponse {
        passed: failures.is_empty(),
        hdt_margin_c,
        tg_margin_c,
        min_clearance_after_thermal_mm: min_clearance_after_thermal,
        natural_freq_hz: nat_freq_hz,
        freq_separation_ratio: sep,
        failures,
    })
}

#[derive(Debug, Clone, Deserialize)]
pub struct VirtualDrop26Request {
    pub verts: Vec<[f64; 3]>,
    #[serde(default = "default_drop_mass")]
    pub mass_kg: f64,
    #[serde(default = "default_drop_h")]
    pub drop_height_m: f64,
    #[serde(default = "default_petg_cf")]
    pub material_id: String,
    #[serde(default)]
    pub strict_stock: bool,
    #[serde(default = "default_wall")]
    pub min_wall_mm: f64,
    #[serde(default = "default_cr")]
    pub corner_radius_mm: f64,
    #[serde(default = "default_drop_sf")]
    pub min_safety_factor: f64,
}

fn default_drop_mass() -> f64 {
    0.15
}
fn default_drop_h() -> f64 {
    1.22
}
fn default_wall() -> f64 {
    2.5
}
fn default_cr() -> f64 {
    1.5
}
fn default_drop_sf() -> f64 {
    1.1
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DropOrientationResult {
    pub orientation: String,
    pub peak_stress_mpa: f64,
    pub safety_factor: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VirtualDrop26Response {
    pub passed: bool,
    pub min_safety_factor: f64,
    pub worst_orientation: String,
    pub orientations: Vec<DropOrientationResult>,
}

fn orientations_26() -> Vec<(String, [f64; 3], f64)> {
    let mut out = Vec::with_capacity(26);
    const AX_NAMES: [&str; 3] = ["X", "Y", "Z"];
    for (ax, name) in AX_NAMES.iter().enumerate() {
        for &s in &[-1.0f64, 1.0f64] {
            let mut v = [0.0f64; 3];
            v[ax] = s;
            let sign_str = if s > 0.0 { "+" } else { "-" };
            out.push((format!("face_{sign_str}{name}"), v, 1.0));
        }
    }
    let inv_s2 = std::f64::consts::FRAC_1_SQRT_2;
    for &(a, b) in &[(0usize, 1usize), (0, 2), (1, 2)] {
        for &sa in &[-1.0f64, 1.0f64] {
            for &sb in &[-1.0f64, 1.0f64] {
                let mut v = [0.0f64; 3];
                v[a] = sa * inv_s2;
                v[b] = sb * inv_s2;
                out.push((
                    format!(
                        "edge_{}{}{}{}",
                        if sa > 0.0 { "+" } else { "-" },
                        AX_NAMES[a],
                        if sb > 0.0 { "+" } else { "-" },
                        AX_NAMES[b]
                    ),
                    v,
                    1.45,
                ));
            }
        }
    }
    let inv_s3 = 1.0 / 3.0_f64.sqrt();
    for &sx in &[-1.0f64, 1.0f64] {
        for &sy in &[-1.0f64, 1.0f64] {
            for &sz in &[-1.0f64, 1.0f64] {
                out.push((
                    format!(
                        "corner_{}X{}Y{}Z",
                        if sx > 0.0 { "+" } else { "-" },
                        if sy > 0.0 { "+" } else { "-" },
                        if sz > 0.0 { "+" } else { "-" },
                    ),
                    [sx * inv_s3, sy * inv_s3, sz * inv_s3],
                    1.95,
                ));
            }
        }
    }
    out
}

pub fn audit_virtual_drop_26(req: &VirtualDrop26Request) -> Result<VirtualDrop26Response, String> {
    if req.verts.is_empty() {
        return Err("verts cannot be empty".into());
    }
    if req.mass_kg <= 0.0 || req.drop_height_m <= 0.0 || req.min_wall_mm <= 0.0 {
        return Err("mass_kg, drop_height_m, and min_wall_mm must be > 0".into());
    }
    for v in &req.verts {
        if !v[0].is_finite() || !v[1].is_finite() || !v[2].is_finite() {
            return Err("verts contain non-finite coordinates".into());
        }
    }
    let mat = lookup_material(&req.material_id, req.strict_stock)?;
    let sig_allow = mat.sigma_allow_mpa * 0.45;
    let impact_energy_j = req.mass_kg * 9.80665 * req.drop_height_m;
    let kt_corner = 1.0 + 0.90 / (req.corner_radius_mm.max(0.25) / req.min_wall_mm.max(0.4) + 0.35);

    let mut orientations = Vec::with_capacity(26);
    let mut min_sf = f64::INFINITY;
    let mut worst_orient = String::new();

    for (label, dir, k_orient) in orientations_26() {
        let mut p_min = f64::INFINITY;
        let mut p_max = f64::NEG_INFINITY;
        let mut span_o1 = [f64::INFINITY, f64::NEG_INFINITY];
        let mut span_o2 = [f64::INFINITY, f64::NEG_INFINITY];

        let ax_ref = if dir[0].abs() < 0.8 {
            [1.0, 0.0, 0.0]
        } else {
            [0.0, 1.0, 0.0]
        };
        let o1 = [
            dir[1] * ax_ref[2] - dir[2] * ax_ref[1],
            dir[2] * ax_ref[0] - dir[0] * ax_ref[2],
            dir[0] * ax_ref[1] - dir[1] * ax_ref[0],
        ];
        let o1_n = (o1[0] * o1[0] + o1[1] * o1[1] + o1[2] * o1[2])
            .sqrt()
            .max(1e-12);
        let u = [o1[0] / o1_n, o1[1] / o1_n, o1[2] / o1_n];
        let v = [
            dir[1] * u[2] - dir[2] * u[1],
            dir[2] * u[0] - dir[0] * u[2],
            dir[0] * u[1] - dir[1] * u[0],
        ];
        for pt in &req.verts {
            let dp = pt[0] * dir[0] + pt[1] * dir[1] + pt[2] * dir[2];
            p_min = p_min.min(dp);
            p_max = p_max.max(dp);
            let du = pt[0] * u[0] + pt[1] * u[1] + pt[2] * u[2];
            let dv = pt[0] * v[0] + pt[1] * v[1] + pt[2] * v[2];
            span_o1[0] = span_o1[0].min(du);
            span_o1[1] = span_o1[1].max(du);
            span_o2[0] = span_o2[0].min(dv);
            span_o2[1] = span_o2[1].max(dv);
        }
        let span_along = (p_max - p_min).max(1.0);
        let span_perp =
            ((span_o1[1] - span_o1[0]).max(1.0) * (span_o2[1] - span_o2[0]).max(1.0)).sqrt();
        let eff_area_mm2 = (req.min_wall_mm * span_perp.min(span_along * 1.5))
            .max(req.min_wall_mm * req.min_wall_mm);
        let strain_energy_density =
            (impact_energy_j * 1e3 * 0.004) / (eff_area_mm2 * span_along).max(1.0);
        let peak_stress_mpa =
            (2.0 * mat.e_xy_mpa * strain_energy_density).sqrt() * k_orient * kt_corner;
        let sf = if peak_stress_mpa > 1e-6 {
            sig_allow / peak_stress_mpa
        } else {
            99.0
        };
        if sf < min_sf {
            min_sf = sf;
            worst_orient = label.clone();
        }
        orientations.push(DropOrientationResult {
            orientation: label,
            peak_stress_mpa,
            safety_factor: sf,
        });
    }
    Ok(VirtualDrop26Response {
        passed: min_sf >= req.min_safety_factor,
        min_safety_factor: min_sf,
        worst_orientation: worst_orient,
        orientations,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_stock_and_high_temp_checks_work() {
        let mut env_req = EnvironmentProfileRequest {
            material_id: "PA6-CF".into(),
            strict_stock: true,
            peak_ambient_c: 50.0,
            min_ambient_c: 0.0,
            nominal_clearance_mm: 0.2,
            feature_span_mm: 30.0,
            mate_cte_per_k: 1.2e-5,
            cantilever_length_mm: 30.0,
            section_thickness_mm: 3.0,
            excitation_hz: 0.0,
            min_hdt_margin_c: 10.0,
            min_freq_separation_ratio: 0.25,
        };
        assert!(audit_environment_profile(&env_req).is_err());
        env_req.strict_stock = false;
        assert!(audit_environment_profile(&env_req).unwrap().passed);
    }
}
