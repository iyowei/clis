pub mod airflow;
pub mod ambient;
pub mod ilf_buildup;
pub mod interlayer_adhesion;
pub mod materials;
pub mod mechanics_speed;
pub mod print_readiness;
pub mod thermal_bridge;
pub mod vlh_adaptive;
pub mod vlh_smoothing;

pub const GAS_CONSTANT_R: f64 = 8.314_462_6;
pub const ONE_MINUS_PI_OVER_4: f64 = 1.0 - std::f64::consts::FRAC_PI_4;
pub const FOUR_OVER_PI: f64 = 4.0 / std::f64::consts::PI;
pub const BAMBU_THICK_BRIDGE_EXTRA_SPACING_MM: f64 = 0.05;

pub const INTERNAL_BRIDGE_MIN_SAFE_LAYER_H_MM: f64 = 0.175;
pub const BRIDGE_SANDWICH_LAYER_H_MM: f64 = 0.20;
pub const BRIDGE_SANDWICH_WIDTH_MM: f64 = 0.33;
pub const BRIDGE_SANDWICH_SEAL_WIDTH_MM: f64 = 0.45;
pub const BRIDGE_SANDWICH_SPEED_MM_S: f64 = 10.0;
pub const VLH_FINE_LAYER_H_MM: f64 = 0.12;
pub const VLH_COARSE_LAYER_H_MM: f64 = 0.20;
pub const VLH_PHASE_LCM_MM: f64 = 0.60;
pub const THIN_LAYER_ASPECT_TRIGGER_W_H: f64 = 3.85;
pub const THIN_LAYER_SAFE_ASPECT_W_H: f64 = 3.70;
pub const THIN_LAYER_SAFE_CLAMP_MM: f64 = 0.44;
pub const MIN_FULL_WIDTH_INNER_WALL_LAYER_H_MM: f64 = 0.16;

pub const TEMP_SHRINK_DELTA_REL_THRESHOLD_PCT: f64 = 0.5;
pub const TEMP_NOZZLE_STICK_WARN_C: f64 = 260.0;
pub const INITIAL_LAYER_FLOW_MIN: f64 = 0.960;
pub const INITIAL_LAYER_WETTING_FRACTION: f64 = 0.25;

pub const SCARF_NOZZLE_FLAT_WIDTH_04MM_MM: f64 = 0.85;
pub const SCARF_CF_FIBER_DIAMETER_MM: f64 = 0.010;
pub const SCARF_CF_SCRAPE_FACTOR_K: f64 = 1.1127;
pub const SCARF_NEAT_SCRAPE_STEP_MAX_MM: f64 = 0.01261;
pub const SCARF_ELASTOMER_SCRAPE_STEP_MAX_MM: f64 = 0.01335;
pub const SCARF_FIBER_CLEARANCE_FACTOR: f64 = 1.2;
pub const SCARF_START_HEIGHT_BASE_RIGID: f64 = 0.08;
pub const SCARF_START_HEIGHT_BASE_ELASTOMER: f64 = 0.10;
pub const SCARF_ELASTOMER_WELD_RETENTION: f64 = 0.65;

pub const SEAM_SCARF_ANGLE_THRESHOLD_DEFAULT_DEG: i32 = 120;
pub const SEAM_SCARF_ANGLE_THRESHOLD_RANGE_DEG: (i32, i32) = (90, 125);
pub const SEAM_SCARF_MIN_STEP_LENGTH_MM: f64 = 1.0;
pub const SEAM_SCARF_MIN_STEPS: i32 = 15;
pub const SEAM_SCARF_LENGTH_RANGE_MM: (f64, f64) = (15.0, 25.0);
pub const SEAM_ENTIRE_LOOP_PERIMETER_RANGE_MM: (f64, f64) = (60.0, 320.0);
pub const SEAM_ENTIRE_LOOP_MIN_HEIGHT_MM: f64 = 4.0;
pub const SEAM_ENTIRE_LOOP_SMOOTH_MIN_DEG: f64 = 150.0;
pub const SEAM_RETRACT_BEFORE_WIPE_RANGE_PCT: (i32, i32) = (60, 85);

pub const VLH_THIN_LAYER_MAX_H_NOZZLE_RATIO: f64 = 0.36;
pub const VLH_SCARF_MIN_CLEARANCE_CF_UM: f64 = 24.0;
pub const VLH_SCARF_MIN_CLEARANCE_NEAT_UM: f64 = 20.0;
pub const VLH_SCARF_THIN_MAX_PCT: f64 = 25.0;
pub const VLH_CF_MIN_LAYER_H_NOZZLE_RATIO: f64 = 0.25;
pub const VLH_NEAT_MIN_LAYER_H_NOZZLE_RATIO: f64 = 0.15;
pub const VLH_MAX_ADJACENT_STEP_RATIO: f64 = 2.00;

pub const OVERHANG_CONVECTION_H0_W_M2K: f64 = 18.0;
pub const OVERHANG_CONVECTION_CF_GAIN: f64 = 5.5;
pub const OVERHANG_BAKE_GAIN_K: f64 = 0.35;
pub const OVERHANG_FAN_TAU_S: f64 = 2.0;
pub const OVERHANG_CANTILEVER_50PCT_LIMIT: f64 = 0.35;
pub const OVERHANG_COOLING_MIN_AREA_MM2: f64 = 50.0;

#[inline]
pub fn require_finite(name: &str, v: f64) -> Result<f64, String> {
    if !v.is_finite() {
        return Err(format!("参数 {name}={v:?} 必须为有限实数 (不能为 NaN/Inf)"));
    }
    Ok(v)
}

/// Round matching Python `round(x, ndigits)` (round-half-to-even).
#[inline]
pub fn round_n(val: f64, digits: i32) -> f64 {
    if !val.is_finite() {
        return val;
    }
    let scale = 10_f64.powi(digits);
    let r = (val * scale).round_ties_even() / scale;
    if r == 0.0 { 0.0 } else { r }
}
