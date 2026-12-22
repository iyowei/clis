use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::physics::{ONE_MINUS_PI_OVER_4, require_finite, round_n};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MetalStickiness {
    High,
    Medium,
    Low,
}

impl MetalStickiness {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::High => "High",
            Self::Medium => "Medium",
            Self::Low => "Low",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MaterialResolutionTier {
    BrandTds,
    PolymerFamilyTds,
    CustomLedger,
    Unknown,
}

impl MaterialResolutionTier {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BrandTds => "brand_tds",
            Self::PolymerFamilyTds => "polymer_family_tds",
            Self::CustomLedger => "custom_ledger",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct BuildPlateSurfaceProfile {
    pub plate_id: &'static str,
    pub label: &'static str,
    pub rz_mm: f64,
    pub abl_flatness_mm: f64,
    pub p2s_z_trim_mm: f64,
    pub textured_cap_bonus: f64,
}

pub const BUILD_PLATE_PROFILES: &[BuildPlateSurfaceProfile] = &[
    BuildPlateSurfaceProfile {
        plate_id: "Smooth PEI",
        label: "Smooth PEI / High Temp Plate (镜面光滑板)",
        rz_mm: 0.002,
        abl_flatness_mm: 0.002,
        p2s_z_trim_mm: 0.0,
        textured_cap_bonus: 0.0,
    },
    BuildPlateSurfaceProfile {
        plate_id: "Engineering Plate",
        label: "Engineering Plate (工程打印板, P2S G29.1 Z+0.03 基准)",
        rz_mm: 0.006,
        abl_flatness_mm: 0.002,
        p2s_z_trim_mm: 0.0,
        textured_cap_bonus: 0.0,
    },
    BuildPlateSurfaceProfile {
        plate_id: "Textured PEI",
        label: "Textured PEI Plate (细纹理 PEI 板, P2S G29.1 Z+0.01 相对下压 -0.020 mm)",
        rz_mm: 0.048,
        abl_flatness_mm: 0.004,
        p2s_z_trim_mm: -0.020,
        textured_cap_bonus: 0.015,
    },
    BuildPlateSurfaceProfile {
        plate_id: "Cool Plate SuperTack",
        label: "Cool Plate SuperTack (低温高附着增稳板, PLA/PETG 专用)",
        rz_mm: 0.004,
        abl_flatness_mm: 0.002,
        p2s_z_trim_mm: 0.0,
        textured_cap_bonus: 0.0,
    },
    BuildPlateSurfaceProfile {
        plate_id: "Cool Plate",
        label: "Cool Plate (低温打印板, PLA/TPU 专用)",
        rz_mm: 0.003,
        abl_flatness_mm: 0.002,
        p2s_z_trim_mm: 0.0,
        textured_cap_bonus: 0.0,
    },
    BuildPlateSurfaceProfile {
        plate_id: "CryoGrip Pro",
        label: "CryoGrip Pro Cold Plate (低温冷板 CryoGrip Pro, 微纹高抓力免胶 PLA/PETG)",
        rz_mm: 0.020,
        abl_flatness_mm: 0.003,
        p2s_z_trim_mm: -0.010,
        textured_cap_bonus: 0.008,
    },
];

pub fn get_build_plate_profile(bed_type: &str) -> Result<BuildPlateSurfaceProfile, String> {
    let raw = bed_type.trim();
    for p in BUILD_PLATE_PROFILES {
        if p.plate_id == raw {
            return Ok(*p);
        }
    }
    let canon = match raw.to_ascii_lowercase().as_str() {
        "smooth pei"
        | "smooth pei plate"
        | "smooth_pei"
        | "high temp plate"
        | "smooth pei plate / high temp plate"
        | "hot plate" => Some("Smooth PEI"),
        "engineering plate" | "engineering_plate" | "engineering" | "eng plate" => {
            Some("Engineering Plate")
        }
        "textured pei" | "textured_pei" | "textured pei plate" | "textured plate" => {
            Some("Textured PEI")
        }
        "cool plate supertack" | "cool_plate_supertack" | "supertack" => {
            Some("Cool Plate SuperTack")
        }
        "cryogrip pro" | "cryogrip_pro" | "cryogrip pro cold plate" => Some("CryoGrip Pro"),
        "cool plate" | "cool_plate" => Some("Cool Plate"),
        _ => None,
    };
    if let Some(id) = canon {
        for p in BUILD_PLATE_PROFILES {
            if p.plate_id == id {
                return Ok(*p);
            }
        }
    }
    Err(format!(
        "不支持的热床类型 {bed_type:?}, 可选: [\"Engineering Plate\", \"Smooth PEI\", \"Textured PEI\", \"Cool Plate SuperTack\", \"Cool Plate\", \"CryoGrip Pro\"]"
    ))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MaterialThermalProfile {
    pub material_id: String,
    pub label: String,
    pub solid_density_g_cm3: f64,
    pub ref_temp_c: f64,
    pub melt_density_ref_g_cm3: f64,
    pub melt_alpha_v_per_k: f64,
    pub activation_energy_j_mol: f64,
    pub ref_recoverable_strain: f64,
    pub quench_retention: f64,
    pub glass_transition_c: f64,
    pub temp_window_c: (f64, f64),
    pub recommended_temp_c: f64,
    pub fiber_volume_fraction: f64,
    pub max_volumetric_speed_04mm: f64,
    pub metal_stickiness: MetalStickiness,
    pub power_law_n: f64,
    pub extruder_slip_at_mvs: f64,
    pub is_elastomer: bool,
    pub brand_key: Option<String>,
    pub brand: String,
    pub mfr_g_10min: Option<f64>,
    pub mfr_test_temp_c: Option<f64>,
    pub mfr_load_kg: Option<f64>,
    pub hdt_045mpa_c: Option<f64>,
    pub vicat_c: Option<f64>,
    pub flexural_modulus_mpa: Option<f64>,
    pub thermal_expansion_provenance: String,
    pub max_normal_fan_speed_pct: i32,
}

#[derive(Debug, Clone, Copy)]
pub struct BenchmarkDefault {
    pub material_type: &'static str,
    pub flow_ratio: f64,
    pub max_volumetric_speed_mm3s: f64,
    pub nozzle_temp_c: f64,
    pub pressure_advance_k: f64,
    pub shrink_xy_pct: f64,
    pub bridge_line_width_mm: f64,
    pub bridge_speed_mm_s: f64,
    pub bed_temp_c: i32,
    pub fan_min_speed: i32,
    pub fan_max_speed: i32,
    pub overhang_fan_speed: i32,
}

pub const P2S_HF04_BENCHMARKS: &[BenchmarkDefault] = &[
    BenchmarkDefault {
        material_type: "PETG-CF",
        flow_ratio: 0.95,
        max_volumetric_speed_mm3s: 11.5,
        nozzle_temp_c: 255.0,
        pressure_advance_k: 0.027,
        shrink_xy_pct: 99.7,
        bridge_line_width_mm: 0.33,
        bridge_speed_mm_s: 10.0,
        bed_temp_c: 70,
        fan_min_speed: 15,
        fan_max_speed: 54,
        overhang_fan_speed: 90,
    },
    BenchmarkDefault {
        material_type: "PETG",
        flow_ratio: 0.9975,
        max_volumetric_speed_mm3s: 15.0,
        nozzle_temp_c: 237.0,
        pressure_advance_k: 0.044,
        shrink_xy_pct: 100.0,
        bridge_line_width_mm: 0.33,
        bridge_speed_mm_s: 10.0,
        bed_temp_c: 70,
        fan_min_speed: 25,
        fan_max_speed: 60,
        overhang_fan_speed: 80,
    },
];

pub fn lookup_benchmark_defaults(material_id: &str) -> Option<BenchmarkDefault> {
    let key = material_id.trim().to_ascii_uppercase();
    P2S_HF04_BENCHMARKS
        .iter()
        .copied()
        .find(|b| b.material_type == key)
}

pub fn fdm_material_profiles() -> Vec<MaterialThermalProfile> {
    vec![
        MaterialThermalProfile {
            material_id: "PETG".into(),
            label: "PETG 共聚聚酯 (fdm.qipao.world 实测基准)".into(),
            solid_density_g_cm3: 1.27,
            ref_temp_c: 240.0,
            melt_density_ref_g_cm3: 1.11,
            melt_alpha_v_per_k: 5.5e-4,
            activation_energy_j_mol: 28000.0,
            ref_recoverable_strain: 0.30,
            quench_retention: 1.000,
            glass_transition_c: 78.0,
            temp_window_c: (225.0, 255.0),
            recommended_temp_c: 240.0,
            fiber_volume_fraction: 0.0,
            max_volumetric_speed_04mm: 18.0,
            metal_stickiness: MetalStickiness::High,
            power_law_n: 0.45,
            extruder_slip_at_mvs: 0.018,
            is_elastomer: false,
            brand_key: None,
            brand: "Generic".into(),
            mfr_g_10min: None,
            mfr_test_temp_c: None,
            mfr_load_kg: None,
            hdt_045mpa_c: None,
            vicat_c: None,
            flexural_modulus_mpa: None,
            thermal_expansion_provenance: "tait_pvt_literature_model".into(),
            max_normal_fan_speed_pct: 65,
        },
        MaterialThermalProfile {
            material_id: "PETG-CF".into(),
            label: "PETG-CF 碳纤增强 (10~15wt% 短切碳纤, 低模口膨胀高刚性)".into(),
            solid_density_g_cm3: 1.32,
            ref_temp_c: 255.0,
            melt_density_ref_g_cm3: 1.158,
            melt_alpha_v_per_k: 4.95e-4,
            activation_energy_j_mol: 29000.0,
            ref_recoverable_strain: 0.165,
            quench_retention: 1.000,
            glass_transition_c: 80.0,
            temp_window_c: (245.0, 268.0),
            recommended_temp_c: 255.0,
            fiber_volume_fraction: 0.10,
            max_volumetric_speed_04mm: 11.5,
            metal_stickiness: MetalStickiness::High,
            power_law_n: 0.45,
            extruder_slip_at_mvs: 0.018,
            is_elastomer: false,
            brand_key: None,
            brand: "Generic".into(),
            mfr_g_10min: None,
            mfr_test_temp_c: None,
            mfr_load_kg: None,
            hdt_045mpa_c: None,
            vicat_c: None,
            flexural_modulus_mpa: None,
            thermal_expansion_provenance: "tait_pvt_literature_model".into(),
            max_normal_fan_speed_pct: 60,
        },
        MaterialThermalProfile {
            material_id: "PLA".into(),
            label: "PLA 聚乳酸 (低温快冷)".into(),
            solid_density_g_cm3: 1.24,
            ref_temp_c: 210.0,
            melt_density_ref_g_cm3: 1.07,
            melt_alpha_v_per_k: 6.0e-4,
            activation_energy_j_mol: 65000.0,
            ref_recoverable_strain: 0.22,
            quench_retention: 0.988,
            glass_transition_c: 60.0,
            temp_window_c: (190.0, 230.0),
            recommended_temp_c: 210.0,
            fiber_volume_fraction: 0.0,
            max_volumetric_speed_04mm: 22.0,
            metal_stickiness: MetalStickiness::Low,
            power_law_n: 0.40,
            extruder_slip_at_mvs: 0.015,
            is_elastomer: false,
            brand_key: None,
            brand: "Generic".into(),
            mfr_g_10min: None,
            mfr_test_temp_c: None,
            mfr_load_kg: None,
            hdt_045mpa_c: None,
            vicat_c: None,
            flexural_modulus_mpa: None,
            thermal_expansion_provenance: "tait_pvt_literature_model".into(),
            max_normal_fan_speed_pct: 100,
        },
        MaterialThermalProfile {
            material_id: "PLA-CF".into(),
            label: "PLA-CF 碳纤增强".into(),
            solid_density_g_cm3: 1.29,
            ref_temp_c: 220.0,
            melt_density_ref_g_cm3: 1.125,
            melt_alpha_v_per_k: 5.4e-4,
            activation_energy_j_mol: 65000.0,
            ref_recoverable_strain: 0.12,
            quench_retention: 0.990,
            glass_transition_c: 62.0,
            temp_window_c: (205.0, 235.0),
            recommended_temp_c: 220.0,
            fiber_volume_fraction: 0.10,
            max_volumetric_speed_04mm: 16.0,
            metal_stickiness: MetalStickiness::Low,
            power_law_n: 0.40,
            extruder_slip_at_mvs: 0.015,
            is_elastomer: false,
            brand_key: None,
            brand: "Generic".into(),
            mfr_g_10min: None,
            mfr_test_temp_c: None,
            mfr_load_kg: None,
            hdt_045mpa_c: None,
            vicat_c: None,
            flexural_modulus_mpa: None,
            thermal_expansion_provenance: "tait_pvt_literature_model".into(),
            max_normal_fan_speed_pct: 100,
        },
        MaterialThermalProfile {
            material_id: "ABS".into(),
            label: "ABS (高温无定形)".into(),
            solid_density_g_cm3: 1.05,
            ref_temp_c: 260.0,
            melt_density_ref_g_cm3: 0.94,
            melt_alpha_v_per_k: 5.8e-4,
            activation_energy_j_mol: 45000.0,
            ref_recoverable_strain: 0.45,
            quench_retention: 0.992,
            glass_transition_c: 105.0,
            temp_window_c: (235.0, 275.0),
            recommended_temp_c: 260.0,
            fiber_volume_fraction: 0.0,
            max_volumetric_speed_04mm: 20.0,
            metal_stickiness: MetalStickiness::Medium,
            power_law_n: 0.42,
            extruder_slip_at_mvs: 0.016,
            is_elastomer: false,
            brand_key: None,
            brand: "Generic".into(),
            mfr_g_10min: None,
            mfr_test_temp_c: None,
            mfr_load_kg: None,
            hdt_045mpa_c: Some(87.0),
            vicat_c: Some(94.0),
            flexural_modulus_mpa: Some(1880.0),
            thermal_expansion_provenance: "tait_pvt_literature_model".into(),
            max_normal_fan_speed_pct: 40,
        },
        MaterialThermalProfile {
            material_id: "ASA".into(),
            label: "ASA (高耐候/高 HDT 无定形工程料)".into(),
            solid_density_g_cm3: 1.05,
            ref_temp_c: 260.0,
            melt_density_ref_g_cm3: 0.94,
            melt_alpha_v_per_k: 5.8e-4,
            activation_energy_j_mol: 47000.0,
            ref_recoverable_strain: 0.42,
            quench_retention: 0.992,
            glass_transition_c: 100.0,
            temp_window_c: (240.0, 275.0),
            recommended_temp_c: 260.0,
            fiber_volume_fraction: 0.0,
            max_volumetric_speed_04mm: 14.0,
            metal_stickiness: MetalStickiness::Medium,
            power_law_n: 0.42,
            extruder_slip_at_mvs: 0.016,
            is_elastomer: false,
            brand_key: None,
            brand: "Generic".into(),
            mfr_g_10min: None,
            mfr_test_temp_c: None,
            mfr_load_kg: None,
            hdt_045mpa_c: Some(100.0),
            vicat_c: Some(106.0),
            flexural_modulus_mpa: Some(1920.0),
            thermal_expansion_provenance: "tait_pvt_literature_model".into(),
            max_normal_fan_speed_pct: 35,
        },
        MaterialThermalProfile {
            material_id: "PA".into(),
            label: "PA / PC (半结晶高收缩)".into(),
            solid_density_g_cm3: 1.14,
            ref_temp_c: 280.0,
            melt_density_ref_g_cm3: 0.85,
            melt_alpha_v_per_k: 6.5e-4,
            activation_energy_j_mol: 52000.0,
            ref_recoverable_strain: 0.36,
            quench_retention: 0.935,
            glass_transition_c: 70.0,
            temp_window_c: (255.0, 305.0),
            recommended_temp_c: 280.0,
            fiber_volume_fraction: 0.0,
            max_volumetric_speed_04mm: 14.0,
            metal_stickiness: MetalStickiness::High,
            power_law_n: 0.45,
            extruder_slip_at_mvs: 0.018,
            is_elastomer: false,
            brand_key: None,
            brand: "Generic".into(),
            mfr_g_10min: None,
            mfr_test_temp_c: None,
            mfr_load_kg: None,
            hdt_045mpa_c: None,
            vicat_c: None,
            flexural_modulus_mpa: None,
            thermal_expansion_provenance: "tait_pvt_literature_model".into(),
            max_normal_fan_speed_pct: 40,
        },
        MaterialThermalProfile {
            material_id: "PA-CF".into(),
            label: "PA-CF / PAHT-CF 碳纤尼龙".into(),
            solid_density_g_cm3: 1.22,
            ref_temp_c: 285.0,
            melt_density_ref_g_cm3: 0.94,
            melt_alpha_v_per_k: 5.6e-4,
            activation_energy_j_mol: 54000.0,
            ref_recoverable_strain: 0.20,
            quench_retention: 0.955,
            glass_transition_c: 75.0,
            temp_window_c: (265.0, 305.0),
            recommended_temp_c: 285.0,
            fiber_volume_fraction: 0.15,
            max_volumetric_speed_04mm: 12.0,
            metal_stickiness: MetalStickiness::High,
            power_law_n: 0.45,
            extruder_slip_at_mvs: 0.018,
            is_elastomer: false,
            brand_key: None,
            brand: "Generic".into(),
            mfr_g_10min: None,
            mfr_test_temp_c: None,
            mfr_load_kg: None,
            hdt_045mpa_c: None,
            vicat_c: None,
            flexural_modulus_mpa: None,
            thermal_expansion_provenance: "tait_pvt_literature_model".into(),
            max_normal_fan_speed_pct: 30,
        },
        MaterialThermalProfile {
            material_id: "TPU".into(),
            label: "TPU 95A 热塑性聚氨酯 (高弹高粘)".into(),
            solid_density_g_cm3: 1.22,
            ref_temp_c: 230.0,
            melt_density_ref_g_cm3: 1.07,
            melt_alpha_v_per_k: 6.2e-4,
            activation_energy_j_mol: 36000.0,
            ref_recoverable_strain: 0.48,
            quench_retention: 0.995,
            glass_transition_c: -30.0,
            temp_window_c: (215.0, 245.0),
            recommended_temp_c: 230.0,
            fiber_volume_fraction: 0.0,
            max_volumetric_speed_04mm: 10.0,
            metal_stickiness: MetalStickiness::High,
            power_law_n: 0.50,
            extruder_slip_at_mvs: 0.045,
            is_elastomer: true,
            brand_key: None,
            brand: "Generic".into(),
            mfr_g_10min: None,
            mfr_test_temp_c: None,
            mfr_load_kg: None,
            hdt_045mpa_c: None,
            vicat_c: None,
            flexural_modulus_mpa: None,
            thermal_expansion_provenance: "tait_pvt_literature_model".into(),
            max_normal_fan_speed_pct: 70,
        },
    ]
}

pub fn brand_material_profiles() -> Vec<MaterialThermalProfile> {
    vec![
        MaterialThermalProfile {
            material_id: "PETG".into(),
            label: "Polymaker PolyLite PETG (官方 TDS 实测 ρs/MFR/Tg/HDT/Vicat + Tait PVT 推算)".into(),
            solid_density_g_cm3: 1.25,
            ref_temp_c: 240.0,
            melt_density_ref_g_cm3: 1.0925,
            melt_alpha_v_per_k: 5.50e-4,
            activation_energy_j_mol: 28000.0,
            ref_recoverable_strain: 0.30,
            quench_retention: 1.000,
            glass_transition_c: 81.0,
            temp_window_c: (225.0, 250.0),
            recommended_temp_c: 237.0,
            fiber_volume_fraction: 0.0,
            max_volumetric_speed_04mm: 15.0,
            metal_stickiness: MetalStickiness::High,
            power_law_n: 0.45,
            extruder_slip_at_mvs: 0.018,
            is_elastomer: false,
            brand_key: Some("polymaker_petg".into()),
            brand: "Polymaker".into(),
            mfr_g_10min: Some(10.8),
            mfr_test_temp_c: Some(240.0),
            mfr_load_kg: Some(2.16),
            hdt_045mpa_c: Some(78.4),
            vicat_c: Some(84.0),
            flexural_modulus_mpa: None,
            thermal_expansion_provenance: "tds_density_mfr_tg_vicat_hdt + tait_pvt_eastar_alpha_v_estimated".into(),
            max_normal_fan_speed_pct: 65,
        },
        MaterialThermalProfile {
            material_id: "PETG-CF".into(),
            label: "Bambu Lab PETG-CF (官方 TDS 实测 ρs/MFR/HDT/Vicat/弯模量 + 碳纤混合律 PVT 推算)".into(),
            solid_density_g_cm3: 1.25,
            ref_temp_c: 255.0,
            melt_density_ref_g_cm3: 1.0967,
            melt_alpha_v_per_k: 5.00e-4,
            activation_energy_j_mol: 29000.0,
            ref_recoverable_strain: 0.14,
            quench_retention: 1.000,
            glass_transition_c: 80.0,
            temp_window_c: (245.0, 268.0),
            recommended_temp_c: 255.0,
            fiber_volume_fraction: 0.09,
            max_volumetric_speed_04mm: 11.5,
            metal_stickiness: MetalStickiness::High,
            power_law_n: 0.45,
            extruder_slip_at_mvs: 0.018,
            is_elastomer: false,
            brand_key: Some("bambu_petg_cf".into()),
            brand: "Bambu Lab".into(),
            mfr_g_10min: Some(19.3),
            mfr_test_temp_c: Some(250.0),
            mfr_load_kg: Some(2.16),
            hdt_045mpa_c: Some(74.0),
            vicat_c: Some(85.0),
            flexural_modulus_mpa: Some(2910.0),
            thermal_expansion_provenance: "tds_density_mfr_hdt_vicat_modulus + tait_pvt_cf_rule_of_mixtures_estimated".into(),
            max_normal_fan_speed_pct: 60,
        },
        MaterialThermalProfile {
            material_id: "PLA".into(),
            label: "Bambu Lab PLA Basic (官方 TDS 实测 ρs=1.24/HDT=57°C/Vicat=57°C/弯模量=2750 MPa/MFR=23.2)".into(),
            solid_density_g_cm3: 1.24,
            ref_temp_c: 220.0,
            melt_density_ref_g_cm3: 1.064,
            melt_alpha_v_per_k: 6.0e-4,
            activation_energy_j_mol: 65000.0,
            ref_recoverable_strain: 0.22,
            quench_retention: 0.988,
            glass_transition_c: 57.0,
            temp_window_c: (190.0, 230.0),
            recommended_temp_c: 220.0,
            fiber_volume_fraction: 0.0,
            max_volumetric_speed_04mm: 21.0,
            metal_stickiness: MetalStickiness::Low,
            power_law_n: 0.40,
            extruder_slip_at_mvs: 0.015,
            is_elastomer: false,
            brand_key: Some("bambu_pla_basic".into()),
            brand: "Bambu Lab".into(),
            mfr_g_10min: Some(23.2),
            mfr_test_temp_c: Some(210.0),
            mfr_load_kg: Some(2.16),
            hdt_045mpa_c: Some(57.0),
            vicat_c: Some(57.0),
            flexural_modulus_mpa: Some(2750.0),
            thermal_expansion_provenance: "bambu_official_tds_density_mfr_hdt_vicat_modulus + tait_pvt_estimated".into(),
            max_normal_fan_speed_pct: 100,
        },
        MaterialThermalProfile {
            material_id: "PLA".into(),
            label: "Bambu Lab PLA Matte (官方 TDS 实测 ρs=1.31/HDT=58°C/Vicat=57°C/弯模量=2360 MPa/MFR=40.0)".into(),
            solid_density_g_cm3: 1.31,
            ref_temp_c: 220.0,
            melt_density_ref_g_cm3: 1.124,
            melt_alpha_v_per_k: 5.8e-4,
            activation_energy_j_mol: 63000.0,
            ref_recoverable_strain: 0.20,
            quench_retention: 0.989,
            glass_transition_c: 57.0,
            temp_window_c: (190.0, 230.0),
            recommended_temp_c: 220.0,
            fiber_volume_fraction: 0.0,
            max_volumetric_speed_04mm: 22.0,
            metal_stickiness: MetalStickiness::Low,
            power_law_n: 0.40,
            extruder_slip_at_mvs: 0.015,
            is_elastomer: false,
            brand_key: Some("bambu_pla_matte".into()),
            brand: "Bambu Lab".into(),
            mfr_g_10min: Some(40.0),
            mfr_test_temp_c: Some(190.0),
            mfr_load_kg: Some(2.16),
            hdt_045mpa_c: Some(58.0),
            vicat_c: Some(57.0),
            flexural_modulus_mpa: Some(2360.0),
            thermal_expansion_provenance: "bambu_official_tds_density_mfr_hdt_vicat_modulus + tait_pvt_estimated".into(),
            max_normal_fan_speed_pct: 100,
        },
        MaterialThermalProfile {
            material_id: "PLA-CF".into(),
            label: "Bambu Lab PLA-CF (官方 TDS 实测 ρs=1.22/HDT=55°C/弯模量=3950 MPa + 碳纤混合律)".into(),
            solid_density_g_cm3: 1.22,
            ref_temp_c: 220.0,
            melt_density_ref_g_cm3: 1.066,
            melt_alpha_v_per_k: 5.4e-4,
            activation_energy_j_mol: 65000.0,
            ref_recoverable_strain: 0.12,
            quench_retention: 0.990,
            glass_transition_c: 56.0,
            temp_window_c: (210.0, 240.0),
            recommended_temp_c: 220.0,
            fiber_volume_fraction: 0.08,
            max_volumetric_speed_04mm: 15.0,
            metal_stickiness: MetalStickiness::Low,
            power_law_n: 0.40,
            extruder_slip_at_mvs: 0.015,
            is_elastomer: false,
            brand_key: Some("bambu_pla_cf".into()),
            brand: "Bambu Lab".into(),
            mfr_g_10min: None,
            mfr_test_temp_c: None,
            mfr_load_kg: None,
            hdt_045mpa_c: Some(55.0),
            vicat_c: Some(56.0),
            flexural_modulus_mpa: Some(3950.0),
            thermal_expansion_provenance: "bambu_official_tds_density_hdt_modulus + tait_pvt_cf_rule_of_mixtures_estimated".into(),
            max_normal_fan_speed_pct: 100,
        },
        MaterialThermalProfile {
            material_id: "ABS".into(),
            label: "Bambu Lab ABS (官方 TDS 实测 ρs=1.05/HDT=87°C/Vicat=94°C/弯模量=1880 MPa/MFR=34.2)".into(),
            solid_density_g_cm3: 1.05,
            ref_temp_c: 260.0,
            melt_density_ref_g_cm3: 0.94,
            melt_alpha_v_per_k: 5.8e-4,
            activation_energy_j_mol: 45000.0,
            ref_recoverable_strain: 0.45,
            quench_retention: 0.992,
            glass_transition_c: 94.0,
            temp_window_c: (240.0, 270.0),
            recommended_temp_c: 260.0,
            fiber_volume_fraction: 0.0,
            max_volumetric_speed_04mm: 16.0,
            metal_stickiness: MetalStickiness::Medium,
            power_law_n: 0.42,
            extruder_slip_at_mvs: 0.016,
            is_elastomer: false,
            brand_key: Some("bambu_abs".into()),
            brand: "Bambu Lab".into(),
            mfr_g_10min: Some(34.2),
            mfr_test_temp_c: Some(260.0),
            mfr_load_kg: Some(2.16),
            hdt_045mpa_c: Some(87.0),
            vicat_c: Some(94.0),
            flexural_modulus_mpa: Some(1880.0),
            thermal_expansion_provenance: "bambu_official_tds_density_mfr_hdt_vicat_modulus + tait_pvt_estimated".into(),
            max_normal_fan_speed_pct: 40,
        },
        MaterialThermalProfile {
            material_id: "ASA".into(),
            label: "Bambu Lab ASA (官方 TDS 实测 ρs=1.05/HDT=100°C/Vicat=106°C/弯模量=1920 MPa/MFR=7.0)".into(),
            solid_density_g_cm3: 1.05,
            ref_temp_c: 260.0,
            melt_density_ref_g_cm3: 0.94,
            melt_alpha_v_per_k: 5.8e-4,
            activation_energy_j_mol: 47000.0,
            ref_recoverable_strain: 0.42,
            quench_retention: 0.992,
            glass_transition_c: 100.0,
            temp_window_c: (240.0, 270.0),
            recommended_temp_c: 260.0,
            fiber_volume_fraction: 0.0,
            max_volumetric_speed_04mm: 12.0,
            metal_stickiness: MetalStickiness::Medium,
            power_law_n: 0.42,
            extruder_slip_at_mvs: 0.016,
            is_elastomer: false,
            brand_key: Some("bambu_asa".into()),
            brand: "Bambu Lab".into(),
            mfr_g_10min: Some(7.0),
            mfr_test_temp_c: Some(260.0),
            mfr_load_kg: Some(2.16),
            hdt_045mpa_c: Some(100.0),
            vicat_c: Some(106.0),
            flexural_modulus_mpa: Some(1920.0),
            thermal_expansion_provenance: "bambu_official_tds_density_mfr_hdt_vicat_modulus + tait_pvt_estimated".into(),
            max_normal_fan_speed_pct: 35,
        },
        MaterialThermalProfile {
            material_id: "PA-CF".into(),
            label: "Bambu Lab PA6-CF (官方 TDS 实测 ρs=1.09/HDT=186°C/弯模量=5460 MPa, 严控干燥与硬化喷嘴)".into(),
            solid_density_g_cm3: 1.09,
            ref_temp_c: 280.0,
            melt_density_ref_g_cm3: 0.84,
            melt_alpha_v_per_k: 5.6e-4,
            activation_energy_j_mol: 54000.0,
            ref_recoverable_strain: 0.20,
            quench_retention: 0.955,
            glass_transition_c: 70.0,
            temp_window_c: (260.0, 290.0),
            recommended_temp_c: 280.0,
            fiber_volume_fraction: 0.15,
            max_volumetric_speed_04mm: 8.0,
            metal_stickiness: MetalStickiness::High,
            power_law_n: 0.45,
            extruder_slip_at_mvs: 0.018,
            is_elastomer: false,
            brand_key: Some("bambu_pa6_cf".into()),
            brand: "Bambu Lab".into(),
            mfr_g_10min: None,
            mfr_test_temp_c: None,
            mfr_load_kg: None,
            hdt_045mpa_c: Some(186.0),
            vicat_c: Some(190.0),
            flexural_modulus_mpa: Some(5460.0),
            thermal_expansion_provenance: "bambu_official_tds_density_hdt_modulus + tait_pvt_cf_rule_of_mixtures_estimated".into(),
            max_normal_fan_speed_pct: 30,
        },
        MaterialThermalProfile {
            material_id: "TPU".into(),
            label: "Bambu Lab TPU 95A HF (官方 TDS 实测 ρs=1.22/Tm=183°C/拉模量=9.8 MPa/MVS=12, 严禁走 AMS)".into(),
            solid_density_g_cm3: 1.22,
            ref_temp_c: 230.0,
            melt_density_ref_g_cm3: 1.07,
            melt_alpha_v_per_k: 6.2e-4,
            activation_energy_j_mol: 36000.0,
            ref_recoverable_strain: 0.48,
            quench_retention: 0.995,
            glass_transition_c: -30.0,
            temp_window_c: (220.0, 240.0),
            recommended_temp_c: 230.0,
            fiber_volume_fraction: 0.0,
            max_volumetric_speed_04mm: 12.0,
            metal_stickiness: MetalStickiness::High,
            power_law_n: 0.50,
            extruder_slip_at_mvs: 0.045,
            is_elastomer: true,
            brand_key: Some("bambu_tpu_95a_hf".into()),
            brand: "Bambu Lab".into(),
            mfr_g_10min: None,
            mfr_test_temp_c: None,
            mfr_load_kg: None,
            hdt_045mpa_c: None,
            vicat_c: None,
            flexural_modulus_mpa: Some(9.8),
            thermal_expansion_provenance: "bambu_official_tds_density_tm_modulus + tait_pvt_estimated".into(),
            max_normal_fan_speed_pct: 70,
        },
    ]
}

const BRAND_MATERIAL_ALIASES: &[(&str, &str)] = &[
    ("polymaker_petg", "polymaker_petg"),
    ("polymaker petg", "polymaker_petg"),
    ("poly petg", "polymaker_petg"),
    ("polylite petg", "polymaker_petg"),
    ("polymaker polylite petg", "polymaker_petg"),
    ("bambu_petg_cf", "bambu_petg_cf"),
    ("bambu petg-cf", "bambu_petg_cf"),
    ("bambu lab petg-cf", "bambu_petg_cf"),
    ("custom bambu petg-cf", "bambu_petg_cf"),
    ("bambu_pla_basic", "bambu_pla_basic"),
    ("bambu pla basic", "bambu_pla_basic"),
    ("bambu lab pla basic", "bambu_pla_basic"),
    ("bambu_pla_matte", "bambu_pla_matte"),
    ("bambu pla matte", "bambu_pla_matte"),
    ("bambu lab pla matte", "bambu_pla_matte"),
    ("bambu_pla_cf", "bambu_pla_cf"),
    ("bambu pla-cf", "bambu_pla_cf"),
    ("bambu pla cf", "bambu_pla_cf"),
    ("bambu lab pla-cf", "bambu_pla_cf"),
    ("bambu_abs", "bambu_abs"),
    ("bambu abs", "bambu_abs"),
    ("bambu lab abs", "bambu_abs"),
    ("bambu_asa", "bambu_asa"),
    ("bambu asa", "bambu_asa"),
    ("bambu lab asa", "bambu_asa"),
    ("bambu_pa6_cf", "bambu_pa6_cf"),
    ("bambu pa6-cf", "bambu_pa6_cf"),
    ("bambu pa6 cf", "bambu_pa6_cf"),
    ("bambu lab pa6-cf", "bambu_pa6_cf"),
    ("bambu_tpu_95a_hf", "bambu_tpu_95a_hf"),
    ("bambu tpu 95a hf", "bambu_tpu_95a_hf"),
    ("bambu lab tpu 95a hf", "bambu_tpu_95a_hf"),
    ("custom bambu tpu 95a hf", "bambu_tpu_95a_hf"),
];

fn normalize_space_lower(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut prev_space = true;
    for ch in s.chars() {
        if ch.is_ascii_whitespace() || ch == '_' || ch == '-' {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch.to_ascii_lowercase());
            prev_space = false;
        }
    }
    out.trim().to_string()
}

fn contains_word_boundary(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let hb = haystack.as_bytes();
    let nb = needle.as_bytes();
    let mut start = 0usize;
    while let Some(pos) = haystack[start..].find(needle) {
        let abs_pos = start + pos;
        let end_pos = abs_pos + nb.len();
        let left_ok = abs_pos == 0 || !hb[abs_pos - 1].is_ascii_alphanumeric();
        let right_ok = end_pos == hb.len() || !hb[end_pos].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        start = abs_pos + 1;
        if start >= haystack.len() {
            break;
        }
    }
    false
}

fn upper_alnum_tokens(raw: &str) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    let mut cur = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            cur.push(ch.to_ascii_uppercase());
        } else if !cur.is_empty() {
            set.insert(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        set.insert(cur);
    }
    set
}

pub fn find_brand_profile(key: &str) -> Option<MaterialThermalProfile> {
    brand_material_profiles()
        .into_iter()
        .find(|p| p.brand_key.as_deref() == Some(key))
}

pub fn find_family_profile(id: &str) -> Option<MaterialThermalProfile> {
    fdm_material_profiles()
        .into_iter()
        .find(|p| p.material_id == id)
}

pub fn get_material_profile(material_id: &str) -> Result<MaterialThermalProfile, String> {
    let raw = material_id.trim();
    let low = raw.to_ascii_lowercase();
    if let Some(p) = find_brand_profile(&low) {
        return Ok(p);
    }
    for &(alias, bkey) in BRAND_MATERIAL_ALIASES {
        if alias == low
            && let Some(p) = find_brand_profile(bkey)
        {
            return Ok(p);
        }
    }
    let norm_hyphen: String = raw
        .to_ascii_uppercase()
        .split(|c: char| c.is_ascii_whitespace() || c == '_')
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    if let Some(p) = find_family_profile(&norm_hyphen) {
        return Ok(p);
    }

    let low_norm = normalize_space_lower(raw);
    for &(alias, bkey) in BRAND_MATERIAL_ALIASES {
        let alias_norm = normalize_space_lower(alias);
        if contains_word_boundary(&low_norm, &alias_norm)
            && let Some(p) = find_brand_profile(bkey)
        {
            return Ok(p);
        }
    }

    let tokens = upper_alnum_tokens(raw);
    let has_fiber = tokens.contains("CF") || tokens.contains("GF");
    let has_pa = tokens.contains("PA")
        || tokens.contains("PA6")
        || tokens.contains("PA12")
        || tokens.contains("PPA")
        || tokens.contains("PAHT");
    if tokens.contains("PETG") && has_fiber {
        return Ok(find_family_profile("PETG-CF").unwrap());
    }
    if tokens.contains("PLA") && has_fiber {
        return Ok(find_family_profile("PLA-CF").unwrap());
    }
    if has_pa && has_fiber {
        return Ok(find_family_profile("PA-CF").unwrap());
    }
    if tokens.contains("PETG") {
        return Ok(find_family_profile("PETG").unwrap());
    }
    if tokens.contains("PLA") {
        return Ok(find_family_profile("PLA").unwrap());
    }
    if tokens.contains("ASA") {
        return Ok(find_family_profile("ASA").unwrap());
    }
    if tokens.contains("ABS") {
        return Ok(find_family_profile("ABS").unwrap());
    }
    if has_pa {
        return Ok(find_family_profile("PA").unwrap());
    }
    if tokens.contains("TPU") {
        return Ok(find_family_profile("TPU").unwrap());
    }
    Err(format!("不支持的耗材材质 {material_id:?}"))
}

pub fn resolve_material_profile_with_tier(
    filament_type: &str,
    filament_name: &str,
    filament_vendor: &str,
) -> (Option<MaterialThermalProfile>, MaterialResolutionTier) {
    let vend = filament_vendor.trim();
    let fname = filament_name.trim();
    let ftype = filament_type.trim();
    let c2 = if !vend.is_empty() && !ftype.is_empty() {
        format!("{vend} {ftype}")
    } else {
        String::new()
    };
    let c3 = if !vend.is_empty() && !fname.is_empty() {
        format!("{vend} {fname}")
    } else {
        String::new()
    };
    let candidates = [fname, c2.as_str(), c3.as_str(), ftype];

    // 1) Brand TDS priority
    for cand in candidates {
        if cand.is_empty() {
            continue;
        }
        let low = cand.to_ascii_lowercase();
        if let Some(p) = find_brand_profile(&low) {
            return (Some(p), MaterialResolutionTier::BrandTds);
        }
        for &(alias, bkey) in BRAND_MATERIAL_ALIASES {
            if alias == low
                && let Some(p) = find_brand_profile(bkey)
            {
                return (Some(p), MaterialResolutionTier::BrandTds);
            }
        }
        let low_norm = normalize_space_lower(cand);
        for &(alias, bkey) in BRAND_MATERIAL_ALIASES {
            let alias_norm = normalize_space_lower(alias);
            if contains_word_boundary(&low_norm, &alias_norm)
                && let Some(p) = find_brand_profile(bkey)
            {
                return (Some(p), MaterialResolutionTier::BrandTds);
            }
        }
    }

    // 2) Polymer family TDS
    for cand in candidates {
        if cand.is_empty() {
            continue;
        }
        if let Ok(prof) = get_material_profile(cand) {
            let tier = if prof.brand_key.is_some() {
                MaterialResolutionTier::BrandTds
            } else {
                MaterialResolutionTier::PolymerFamilyTds
            };
            return (Some(prof), tier);
        }
    }

    (None, MaterialResolutionTier::Unknown)
}

pub fn classify_material_metal_stickiness(material_id: &str) -> MetalStickiness {
    let key = material_id.trim();
    if key.is_empty() {
        return MetalStickiness::High;
    }
    let tokens = upper_alnum_tokens(key);
    for high_tok in [
        "PETG", "PCTG", "TPU", "PPA", "PAHT", "PA6", "PA12", "PA", "NYLON",
    ] {
        if tokens.contains(high_tok) {
            return MetalStickiness::High;
        }
    }
    if tokens.contains("PET") && (tokens.contains("CF") || tokens.contains("GF")) {
        return MetalStickiness::High;
    }
    if tokens.contains("PLA") {
        return MetalStickiness::Low;
    }
    for med_tok in ["ABS", "ASA", "PC"] {
        if tokens.contains(med_tok) {
            return MetalStickiness::Medium;
        }
    }
    MetalStickiness::High
}

pub fn resolve_slot_bridge_material_key(filament_type: &str, filament_name: &str) -> String {
    let low_name = filament_name.trim().to_ascii_lowercase();
    let low_type = filament_type.trim().to_ascii_lowercase();
    let low_all = format!("{low_type} {low_name}");
    if (low_name.contains("polymaker")
        || low_name.contains("poly petg")
        || low_name.starts_with("poly "))
        && low_all.contains("petg")
        && !low_all.contains("-cf")
    {
        return "polymaker_petg".to_string();
    }
    if low_name.contains("bambu") {
        if low_all.contains("petg-cf") || low_all.contains("petg cf") {
            return "bambu_petg_cf".to_string();
        }
        if low_all.contains("pla-cf") || low_all.contains("pla cf") {
            return "bambu_pla_cf".to_string();
        }
        if low_all.contains("pla matte") {
            return "bambu_pla_matte".to_string();
        }
        if low_all.contains("pla basic") {
            return "bambu_pla_basic".to_string();
        }
        if low_all.contains("pa6-cf") || low_all.contains("pa6 cf") {
            return "bambu_pa6_cf".to_string();
        }
        if low_all.contains("tpu 95a hf") || low_all.contains("tpu-95a-hf") {
            return "bambu_tpu_95a_hf".to_string();
        }
        if low_all.contains("asa") {
            return "bambu_asa".to_string();
        }
        if low_all.contains("abs") {
            return "bambu_abs".to_string();
        }
    }
    if !filament_type.trim().is_empty() {
        filament_type.trim().to_string()
    } else if !filament_name.trim().is_empty() {
        filament_name.trim().to_string()
    } else {
        "PETG-CF".to_string()
    }
}

pub fn calc_rounded_rect_spacing(width_mm: f64, layer_height_mm: f64) -> Result<f64, String> {
    let w = require_finite("width_mm", width_mm)?;
    let h = require_finite("layer_height_mm", layer_height_mm)?;
    if w <= 0.0 || h <= 0.0 {
        return Err(format!("线宽 ({w}) 与层高 ({h}) 必须 > 0"));
    }
    Ok((w - h * ONE_MINUS_PI_OVER_4).max(0.01))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BeadWeldMetrics {
    pub width_mm: f64,
    pub layer_height_mm: f64,
    pub nozzle_diameter_mm: f64,
    pub spacing_mm: f64,
    pub cross_section_mm2: f64,
    pub aspect_ratio_w_h: f64,
    pub nozzle_width_ratio: f64,
    pub flat_weld_width_mm: f64,
    pub weld_neck_ratio: f64,
    pub void_fraction: f64,
    pub is_strength_optimal: bool,
    pub plow_risk: bool,
}

pub fn calc_bead_weld_metrics(
    width_mm: f64,
    layer_height_mm: f64,
    nozzle_diameter_mm: f64,
    max_aspect_ratio_w_h: f64,
    max_nozzle_width_ratio: f64,
) -> Result<BeadWeldMetrics, String> {
    let w = require_finite("width_mm", width_mm)?;
    let h = require_finite("layer_height_mm", layer_height_mm)?;
    let dn = require_finite("nozzle_diameter_mm", nozzle_diameter_mm)?;
    if w <= 0.0 || h <= 0.0 || dn <= 0.0 {
        return Err("width_mm / layer_height_mm / nozzle_diameter_mm 必须 > 0".into());
    }
    let spacing = calc_rounded_rect_spacing(w, h)?;
    let area = spacing * h;
    let flat_weld = (w - h).max(0.0);
    let weld_neck_ratio = (flat_weld / spacing).min(1.0);
    let void_fraction = (h * ONE_MINUS_PI_OVER_4) / w;
    let aspect = w / h;
    let nozzle_ratio = w / dn;
    let plow_risk = aspect > max_aspect_ratio_w_h || nozzle_ratio > max_nozzle_width_ratio;
    let optimal =
        aspect >= 2.1 && (1.05..=max_nozzle_width_ratio).contains(&nozzle_ratio) && !plow_risk;
    Ok(BeadWeldMetrics {
        width_mm: w,
        layer_height_mm: h,
        nozzle_diameter_mm: dn,
        spacing_mm: spacing,
        cross_section_mm2: area,
        aspect_ratio_w_h: aspect,
        nozzle_width_ratio: nozzle_ratio,
        flat_weld_width_mm: flat_weld,
        weld_neck_ratio,
        void_fraction,
        is_strength_optimal: optimal,
        plow_risk,
    })
}

pub fn calc_safe_thin_layer_wall_width(
    layer_height_mm: f64,
    nozzle_diameter_mm: f64,
    base_width_mm: f64,
    max_aspect_ratio_w_h: f64,
    min_width_mm: Option<f64>,
) -> Result<f64, String> {
    let h = require_finite("layer_height_mm", layer_height_mm)?;
    let dn = require_finite("nozzle_diameter_mm", nozzle_diameter_mm)?;
    let bw = require_finite("base_width_mm", base_width_mm)?;
    let mar = require_finite("max_aspect_ratio_w_h", max_aspect_ratio_w_h)?;
    if h <= 0.0 || dn <= 0.0 || bw <= 0.0 {
        return Err("layer_height_mm / nozzle_diameter_mm / base_width_mm 必须 > 0".into());
    }
    if mar <= 1.0 {
        return Err(format!("max_aspect_ratio_w_h 必须 > 1.0, 收到 {mar}"));
    }
    let floor_w = match min_width_mm {
        Some(v) => require_finite("min_width_mm", v)?,
        None => round_n(1.05 * dn, 2),
    };
    let ceil_w = bw.min(mar * h).min(1.45 * dn);
    let clamped = floor_w.max((ceil_w * 100.0 + 1e-9).floor() / 100.0);
    Ok(round_n(bw.min(clamped), 2))
}

pub fn calc_zero_gap_wall_thickness(
    wall_loops: usize,
    outer_wall_width_mm: f64,
    inner_wall_width_mm: f64,
    layer_height_mm: f64,
    both_sides: bool,
) -> Result<f64, String> {
    if wall_loops < 1 {
        return Err(format!("wall_loops 必须 >= 1, 收到 {wall_loops}"));
    }
    let s_inner = calc_rounded_rect_spacing(inner_wall_width_mm, layer_height_mm)?;
    if !both_sides {
        return Ok(round_n(
            outer_wall_width_mm + (wall_loops - 1) as f64 * s_inner,
            4,
        ));
    }
    let overlap = layer_height_mm * ONE_MINUS_PI_OVER_4;
    let single_side = outer_wall_width_mm + (wall_loops - 1) as f64 * s_inner;
    Ok(round_n(2.0 * single_side - overlap, 4))
}

pub fn calc_iso_volumetric_speed(
    target_layer_height_mm: f64,
    ref_layer_height_mm: f64,
    ref_speed_mm_s: f64,
    line_width_mm: f64,
    min_speed_mm_s: f64,
    max_speed_mm_s: f64,
) -> Result<f64, String> {
    let s_ref = calc_rounded_rect_spacing(line_width_mm, ref_layer_height_mm)?;
    let q_target = ref_speed_mm_s * s_ref * ref_layer_height_mm;
    let s_tgt = calc_rounded_rect_spacing(line_width_mm, target_layer_height_mm)?;
    let v_raw = q_target / (s_tgt * target_layer_height_mm);
    Ok(round_n(v_raw.clamp(min_speed_mm_s, max_speed_mm_s), 1))
}

pub fn calc_volumetric_flow_speed_cap(
    max_volumetric_speed_mm3s: f64,
    width_mm: f64,
    layer_height_mm: f64,
    graetz_safety_factor: f64,
) -> Result<f64, String> {
    if max_volumetric_speed_mm3s <= 0.0 || !(0.1..=1.0).contains(&graetz_safety_factor) {
        return Err("MVS 与安全系数非法".into());
    }
    let s = calc_rounded_rect_spacing(width_mm, layer_height_mm)?;
    let q_safe = max_volumetric_speed_mm3s * graetz_safety_factor;
    Ok(round_n(q_safe / (s * layer_height_mm), 1))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InfillSpanSagReport {
    pub pattern: String,
    pub base_density_pct: f64,
    pub consolidated_density_pct: f64,
    pub infill_line_width_mm: f64,
    pub base_span_mm: f64,
    pub consolidated_span_mm: f64,
    pub span_reduction_ratio: f64,
    pub sag_reduction_factor: f64,
}

pub fn calc_infill_span_sag_ratio(
    base_density_pct: f64,
    consolidated_density_pct: f64,
    infill_line_width_mm: f64,
    pattern: &str,
) -> Result<InfillSpanSagReport, String> {
    if !(1.0 <= base_density_pct
        && base_density_pct < consolidated_density_pct
        && consolidated_density_pct <= 100.0)
    {
        return Err("密度必须满足 1 <= base_density_pct < consolidated_density_pct <= 100".into());
    }
    let factor = if pattern.eq_ignore_ascii_case("gyroid") {
        1.80
    } else {
        1.0
    };
    let d1 = base_density_pct / 100.0;
    let d2 = consolidated_density_pct / 100.0;
    let span1 = (factor * infill_line_width_mm / d1 - infill_line_width_mm).max(0.2);
    let span2 = (factor * infill_line_width_mm / d2 - infill_line_width_mm).max(0.2);
    let span_ratio = span1 / span2;
    Ok(InfillSpanSagReport {
        pattern: pattern.to_string(),
        base_density_pct,
        consolidated_density_pct,
        infill_line_width_mm,
        base_span_mm: round_n(span1, 3),
        consolidated_span_mm: round_n(span2, 3),
        span_reduction_ratio: round_n(span_ratio, 3),
        sag_reduction_factor: round_n(span_ratio.powi(4), 2),
    })
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

pub fn calc_vlh_phase_step_mm(fine_layer_h_mm: f64, coarse_layer_h_mm: f64) -> Result<f64, String> {
    if fine_layer_h_mm <= 0.0 || coarse_layer_h_mm <= 0.0 {
        return Err(format!(
            "层高必须为正数: fine={fine_layer_h_mm}, coarse={coarse_layer_h_mm}"
        ));
    }
    let fine_um = ((fine_layer_h_mm * 1000.0).round_ties_even() as i64).max(1) as u64;
    let coarse_um = ((coarse_layer_h_mm * 1000.0).round_ties_even() as i64).max(1) as u64;
    let lcm_um = (fine_um * coarse_um) / gcd_u64(fine_um, coarse_um);
    Ok(round_n(lcm_um as f64 / 1000.0, 4))
}

pub fn snap_vlh_phase_z(
    z_mm: f64,
    mode: &str,
    first_layer_h_mm: f64,
    fine_layer_h_mm: f64,
    coarse_layer_h_mm: f64,
) -> Result<f64, String> {
    if !matches!(mode, "nearest" | "down" | "up") {
        return Err(format!("未知 mode={mode:?}, 仅支持 'nearest'/'down'/'up'"));
    }
    if first_layer_h_mm <= 0.0 {
        return Err(format!(
            "首层层高必须为正数: first_layer_h_mm={first_layer_h_mm}"
        ));
    }
    let step = calc_vlh_phase_step_mm(fine_layer_h_mm, coarse_layer_h_mm)?;
    let ratio = (z_mm - first_layer_h_mm) / step;
    let k: i64 = match mode {
        "down" => ((ratio + 1e-6).floor() as i64).max(0),
        "up" => ((ratio - 1e-6).ceil() as i64).max(0),
        _ => (ratio.round_ties_even() as i64).max(0),
    };
    let snapped = round_n(first_layer_h_mm + (k as f64) * step, 3);
    if (snapped - round_n(snapped, 2)).abs() < 1e-6 {
        Ok(round_n(snapped, 2))
    } else {
        Ok(snapped)
    }
}
