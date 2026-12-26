//! Remote-verified, exact 3D printer, hotend/nozzle, and build plate specification catalog.
//!
//! Every hardware capability parameter (build volume, kinematics, chamber heating, nozzle/bed
//! thermal limits, Rockwell hardness HRC/HRA, nozzle thermal conductivity W/(m·K), volumetric
//! flow ceiling, build-plate max temperature & material compatibility) is persisted directly
//! into `m3f` so `build`, `solve`, and `audit` compute physics from the user's actual machine
//! rather than hardcoded single-printer assumptions.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KinematicsType {
    CoreXy,
    BedSlinger,
    Delta,
}

impl KinematicsType {
    #[must_use]
    pub const fn as_physics_str(self) -> &'static str {
        match self {
            Self::CoreXy => "corexy",
            Self::BedSlinger => "bed_slinger",
            Self::Delta => "delta",
        }
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::CoreXy => "CoreXY (热床仅 Z 轴升降)",
            Self::BedSlinger => "龙门甩床 (Y 轴热床往复)",
            Self::Delta => "并联臂 Delta",
        }
    }

    #[must_use]
    pub const fn label_en(self) -> &'static str {
        match self {
            Self::CoreXy => "CoreXY (Z-only bed)",
            Self::BedSlinger => "Bed-slinger (moving Y bed)",
            Self::Delta => "Delta",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChamberType {
    OpenFrame,
    PassiveEnclosed,
    ActiveHeated,
}

impl ChamberType {
    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::OpenFrame => "开放式框架 (无封闭箱体)",
            Self::PassiveEnclosed => "全封闭被动保温/自适应风道",
            Self::ActiveHeated => "全封闭主动控温加热腔",
        }
    }

    #[must_use]
    pub const fn label_en(self) -> &'static str {
        match self {
            Self::OpenFrame => "Open-frame",
            Self::PassiveEnclosed => "Enclosed (passive / adaptive airflow)",
            Self::ActiveHeated => "Enclosed (actively heated chamber)",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum AirductArchitecture {
    /// Open-frame printer with no chamber enclosure or airduct baffle.
    OpenFrame,
    /// Enclosed printer with fixed exhaust fan and optional single-side auxiliary fan.
    #[default]
    FixedExhaustAndAux,
    /// Adaptive dual-mode airduct (`M145 P0` cooling external intake / `M145 P1` chamber-retention
    /// internal filtration on right fan `P2`, optional left auxiliary fan `P10`, and `M142`/`P3` exhaust).
    AdaptiveDualMode,
}

impl AirductArchitecture {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OpenFrame => "open_frame",
            Self::FixedExhaustAndAux => "fixed_exhaust_and_aux",
            Self::AdaptiveDualMode => "adaptive_dual_mode",
        }
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::OpenFrame => "开放式无风道",
            Self::FixedExhaustAndAux => "固定排风 + 单侧辅助风道",
            Self::AdaptiveDualMode => "自适应双模风道 (M145 冷却外吸 / 腔温保持内循环过滤)",
        }
    }

    #[must_use]
    pub const fn label_en(self) -> &'static str {
        match self {
            Self::OpenFrame => "Open-frame (no chamber airduct)",
            Self::FixedExhaustAndAux => "Fixed exhaust + single-side auxiliary fan",
            Self::AdaptiveDualMode => {
                "Adaptive dual-mode airduct (M145 cooling intake / chamber-retention filtration)"
            }
        }
    }
}

fn default_aux_fan_side() -> String {
    "left".into()
}

fn default_true_bool() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrinterSpec {
    pub id: String,
    pub vendor: String,
    pub model: String,
    pub bambu_preset_model: String,
    pub bambu_preset_tag: String,
    /// Build volume `[width_x_mm, depth_y_mm, height_z_mm]`.
    pub build_volume_mm: [f64; 3],
    pub bed_exclude_area: Vec<String>,
    pub kinematics: KinematicsType,
    pub chamber_type: ChamberType,
    pub max_chamber_temp_c: f64,
    pub max_nozzle_temp_c: f64,
    pub max_bed_temp_c: f64,
    pub max_toolhead_speed_mm_s: f64,
    pub max_accel_mm_s2: f64,
    pub has_exhaust_fan: bool,
    pub has_aux_fan: bool,
    pub has_auto_bed_leveling: bool,
    pub default_enclosure_state: String,
    /// Airduct topology governing `M145` mode switching and multi-fan channel mapping.
    #[serde(default)]
    pub airduct_architecture: AirductArchitecture,
    /// Whether the right fan (`M106 P2`) switches into internal filtration mode under `M145 P1`.
    #[serde(default)]
    pub has_right_filtration_mode: bool,
    /// Whether the printer supports an optional left auxiliary part-cooling fan (`M106 P10`).
    #[serde(default)]
    pub supports_left_aux_fan: bool,
    /// Physical mounting side of the standard auxiliary cooling fan (`"right"`, `"left"`, or `"none"`).
    #[serde(default = "default_aux_fan_side")]
    pub aux_fan_side: String,
    /// Default installation state of the optional left auxiliary fan (`M106 P10`).
    #[serde(default)]
    pub default_left_aux_fan_installed: bool,
    /// Default installation state of the external exhaust fan/duct kit (`M106 P3` / `M142`).
    #[serde(default = "default_true_bool")]
    pub default_external_exhaust_kit: bool,
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NozzleMaterial {
    TungstenCarbide,
    HardenedSteel,
    StainlessSteel,
    Brass,
    ObXidian,
}

impl NozzleMaterial {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TungstenCarbide => "Tungsten Carbide",
            Self::HardenedSteel => "Hardened Steel",
            Self::StainlessSteel => "Stainless Steel",
            Self::Brass => "Brass",
            Self::ObXidian => "ObXidian",
        }
    }

    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::TungstenCarbide => "碳化钨 (Tungsten Carbide)",
            Self::HardenedSteel => "硬化钢 (Hardened Steel)",
            Self::StainlessSteel => "不锈钢 (Stainless Steel)",
            Self::Brass => "黄铜 (Brass)",
            Self::ObXidian => "ObXidian 耐磨涂层",
        }
    }

    #[must_use]
    pub const fn display_name(self, zh: bool) -> &'static str {
        if !zh {
            return self.as_str();
        }
        match self {
            Self::TungstenCarbide => "碳化钨",
            Self::HardenedSteel => "硬化钢",
            Self::StainlessSteel => "不锈钢",
            Self::Brass => "黄铜",
            Self::ObXidian => "ObXidian 耐磨涂层",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HotendFlowClass {
    Standard,
    HighFlow,
}

impl HotendFlowClass {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "Standard",
            Self::HighFlow => "High Flow",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HotendSpec {
    pub id: String,
    pub label_zh: String,
    pub label_en: String,
    pub material: NozzleMaterial,
    pub diameter_mm: f64,
    pub flow_class: HotendFlowClass,
    /// Equivalent Rockwell C hardness used for abrasive-filament gating (`>= 40` required for CF/GF).
    pub hardness_hrc: i32,
    pub hardness_label: String,
    /// Thermal conductivity of nozzle tip metallurgy in W/(m·K).
    pub thermal_conductivity_w_mk: f64,
    pub max_temp_c: f64,
    /// Hardware volumetric flow ceiling in mm³/s (ABS reference).
    pub max_volumetric_flow_mm3s: f64,
    /// Whether this hotend is safe for fiber-filled (CF/GF) abrasive filaments.
    pub abrasive_safe: bool,
    /// Relative melt-zone thermal transfer factor vs standard hardened steel (`1.0`).
    pub thermal_flow_factor: f64,
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GluePolicy {
    None,
    ReleaseForPetgAbsPa,
    Mandatory,
}

impl GluePolicy {
    #[must_use]
    pub const fn label_zh(self) -> &'static str {
        match self {
            Self::None => "免涂胶 (常规材料直接打印)",
            Self::ReleaseForPetgAbsPa => "PLA 免胶; PETG/ABS/PA/TPU 须涂固体胶作隔离层",
            Self::Mandatory => "每次打印必涂胶棒 (兼作附着与防撕脱隔离层)",
        }
    }

    #[must_use]
    pub const fn label_en(self) -> &'static str {
        match self {
            Self::None => "No glue required for standard materials",
            Self::ReleaseForPetgAbsPa => {
                "Glue-free for PLA; release glue recommended for PETG/ABS/PA/TPU"
            }
            Self::Mandatory => {
                "Glue stick mandatory before every print (adhesion + release interface)"
            }
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BuildPlateSpec {
    pub id: String,
    pub bambu_bed_type: String,
    pub physics_plate_id: String,
    pub label_zh: String,
    pub label_en: String,
    pub max_bed_temp_c: f64,
    pub rz_mm: f64,
    pub abl_flatness_mm: f64,
    pub z_trim_mm: f64,
    pub textured_cap_bonus: f64,
    pub adhesion_factor: f64,
    pub glue_policy: GluePolicy,
    pub supported_materials: Vec<String>,
    pub forbidden_materials: Vec<String>,
    pub source: String,
}

impl BuildPlateSpec {
    /// Concise localized display name derived from `label_zh` / `label_en` (without trailing parenthetical notes).
    #[must_use]
    pub fn display_name(&self, zh: bool) -> &str {
        let raw = if zh { &self.label_zh } else { &self.label_en }.trim();
        let short = if raw.ends_with(')') {
            raw.rsplit_once(" (").map_or(raw, |(head, _)| head.trim())
        } else {
            raw
        };
        if short.is_empty() {
            &self.bambu_bed_type
        } else {
            short
        }
    }
}

/// Built-in official printer specifications (verified against manufacturer spec sheets).
#[must_use]
pub fn builtin_printers() -> Vec<PrinterSpec> {
    let bbl_256_exclude = vec![
        "0x0".to_string(),
        "18x0".to_string(),
        "18x28".to_string(),
        "0x28".to_string(),
    ];
    vec![
        PrinterSpec {
            id: "bambu_p2s".into(),
            vendor: "Bambu Lab".into(),
            model: "Bambu Lab P2S".into(),
            bambu_preset_model: "Bambu Lab P2S".into(),
            bambu_preset_tag: "P2S".into(),
            build_volume_mm: [256.0, 256.0, 256.0],
            bed_exclude_area: bbl_256_exclude.clone(),
            kinematics: KinematicsType::CoreXy,
            chamber_type: ChamberType::PassiveEnclosed,
            max_chamber_temp_c: 50.0,
            max_nozzle_temp_c: 300.0,
            max_bed_temp_c: 110.0,
            max_toolhead_speed_mm_s: 600.0,
            max_accel_mm_s2: 20_000.0,
            has_exhaust_fan: true,
            has_aux_fan: true,
            has_auto_bed_leveling: true,
            default_enclosure_state: "enclosed_exhaust_100".into(),
            airduct_architecture: AirductArchitecture::AdaptiveDualMode,
            has_right_filtration_mode: true,
            supports_left_aux_fan: true,
            aux_fan_side: "right".into(),
            default_left_aux_fan_installed: false,
            default_external_exhaust_kit: true,
            source: "Bambu Lab P2S official technical specs (256^3 mm, 300C nozzle, 110C bed, 50C adaptive airflow chamber, 600 mm/s, 20000 mm/s^2)".into(),
        },
        PrinterSpec {
            id: "bambu_p1s".into(),
            vendor: "Bambu Lab".into(),
            model: "Bambu Lab P1S".into(),
            bambu_preset_model: "Bambu Lab P1S".into(),
            bambu_preset_tag: "P1S".into(),
            build_volume_mm: [256.0, 256.0, 256.0],
            bed_exclude_area: bbl_256_exclude.clone(),
            kinematics: KinematicsType::CoreXy,
            chamber_type: ChamberType::PassiveEnclosed,
            max_chamber_temp_c: 45.0,
            max_nozzle_temp_c: 300.0,
            max_bed_temp_c: 100.0,
            max_toolhead_speed_mm_s: 500.0,
            max_accel_mm_s2: 20_000.0,
            has_exhaust_fan: true,
            has_aux_fan: true,
            has_auto_bed_leveling: true,
            default_enclosure_state: "enclosed_exhaust_100".into(),
            airduct_architecture: AirductArchitecture::FixedExhaustAndAux,
            has_right_filtration_mode: false,
            supports_left_aux_fan: false,
            aux_fan_side: "left".into(),
            default_left_aux_fan_installed: false,
            default_external_exhaust_kit: true,
            source: "Bambu Lab P1S official technical specs (256^3 mm, 300C nozzle, 100C bed, 500 mm/s, 20000 mm/s^2)".into(),
        },
        PrinterSpec {
            id: "bambu_p1p".into(),
            vendor: "Bambu Lab".into(),
            model: "Bambu Lab P1P".into(),
            bambu_preset_model: "Bambu Lab P1P".into(),
            bambu_preset_tag: "P1P".into(),
            build_volume_mm: [256.0, 256.0, 256.0],
            bed_exclude_area: bbl_256_exclude.clone(),
            kinematics: KinematicsType::CoreXy,
            chamber_type: ChamberType::OpenFrame,
            max_chamber_temp_c: 30.0,
            max_nozzle_temp_c: 300.0,
            max_bed_temp_c: 100.0,
            max_toolhead_speed_mm_s: 500.0,
            max_accel_mm_s2: 20_000.0,
            has_exhaust_fan: false,
            has_aux_fan: false,
            has_auto_bed_leveling: true,
            default_enclosure_state: "open_frame".into(),
            airduct_architecture: AirductArchitecture::OpenFrame,
            has_right_filtration_mode: false,
            supports_left_aux_fan: false,
            aux_fan_side: "none".into(),
            default_left_aux_fan_installed: false,
            default_external_exhaust_kit: false,
            source: "Bambu Lab P1P official technical specs (256^3 mm, open CoreXY, 300C nozzle, 100C bed, 500 mm/s)".into(),
        },
        PrinterSpec {
            id: "bambu_x1c".into(),
            vendor: "Bambu Lab".into(),
            model: "Bambu Lab X1 Carbon".into(),
            bambu_preset_model: "Bambu Lab X1 Carbon".into(),
            bambu_preset_tag: "X1C".into(),
            build_volume_mm: [256.0, 256.0, 256.0],
            bed_exclude_area: bbl_256_exclude.clone(),
            kinematics: KinematicsType::CoreXy,
            chamber_type: ChamberType::PassiveEnclosed,
            max_chamber_temp_c: 50.0,
            max_nozzle_temp_c: 300.0,
            max_bed_temp_c: 110.0,
            max_toolhead_speed_mm_s: 500.0,
            max_accel_mm_s2: 20_000.0,
            has_exhaust_fan: true,
            has_aux_fan: true,
            has_auto_bed_leveling: true,
            default_enclosure_state: "enclosed_exhaust_100".into(),
            airduct_architecture: AirductArchitecture::FixedExhaustAndAux,
            has_right_filtration_mode: false,
            supports_left_aux_fan: false,
            aux_fan_side: "left".into(),
            default_left_aux_fan_installed: false,
            default_external_exhaust_kit: true,
            source: "Bambu Lab X1C official technical specs (256^3 mm, 300C nozzle, 110C@220V / 120C@110V bed, 500 mm/s, 20000 mm/s^2)".into(),
        },
        PrinterSpec {
            id: "bambu_x1e".into(),
            vendor: "Bambu Lab".into(),
            model: "Bambu Lab X1E".into(),
            bambu_preset_model: "Bambu Lab X1E".into(),
            bambu_preset_tag: "X1E".into(),
            build_volume_mm: [256.0, 256.0, 256.0],
            bed_exclude_area: bbl_256_exclude,
            kinematics: KinematicsType::CoreXy,
            chamber_type: ChamberType::ActiveHeated,
            max_chamber_temp_c: 60.0,
            max_nozzle_temp_c: 320.0,
            max_bed_temp_c: 110.0,
            max_toolhead_speed_mm_s: 500.0,
            max_accel_mm_s2: 20_000.0,
            has_exhaust_fan: true,
            has_aux_fan: true,
            has_auto_bed_leveling: true,
            default_enclosure_state: "enclosed_sealed_warm".into(),
            airduct_architecture: AirductArchitecture::FixedExhaustAndAux,
            has_right_filtration_mode: true,
            supports_left_aux_fan: false,
            aux_fan_side: "left".into(),
            default_left_aux_fan_installed: false,
            default_external_exhaust_kit: true,
            source: "Bambu Lab X1E official technical specs (256^3 mm, 320C nozzle, 110C/120C bed, 60C active heated chamber)".into(),
        },
        PrinterSpec {
            id: "bambu_h2d".into(),
            vendor: "Bambu Lab".into(),
            model: "Bambu Lab H2D".into(),
            bambu_preset_model: "Bambu Lab H2D".into(),
            bambu_preset_tag: "H2D".into(),
            build_volume_mm: [325.0, 320.0, 325.0],
            bed_exclude_area: vec![],
            kinematics: KinematicsType::CoreXy,
            chamber_type: ChamberType::ActiveHeated,
            max_chamber_temp_c: 65.0,
            max_nozzle_temp_c: 350.0,
            max_bed_temp_c: 120.0,
            max_toolhead_speed_mm_s: 1000.0,
            max_accel_mm_s2: 20_000.0,
            has_exhaust_fan: true,
            has_aux_fan: true,
            has_auto_bed_leveling: true,
            default_enclosure_state: "enclosed_sealed_warm".into(),
            airduct_architecture: AirductArchitecture::AdaptiveDualMode,
            has_right_filtration_mode: true,
            supports_left_aux_fan: false,
            aux_fan_side: "left".into(),
            default_left_aux_fan_installed: false,
            default_external_exhaust_kit: true,
            source: "Bambu Lab H2D official technical specs (325x320x325 single-nozzle, 350C nozzle, 120C bed, 65C active chamber, 1000 mm/s)".into(),
        },
        PrinterSpec {
            id: "bambu_a1".into(),
            vendor: "Bambu Lab".into(),
            model: "Bambu Lab A1".into(),
            bambu_preset_model: "Bambu Lab A1".into(),
            bambu_preset_tag: "A1".into(),
            build_volume_mm: [256.0, 256.0, 256.0],
            bed_exclude_area: vec![],
            kinematics: KinematicsType::BedSlinger,
            chamber_type: ChamberType::OpenFrame,
            max_chamber_temp_c: 30.0,
            max_nozzle_temp_c: 300.0,
            max_bed_temp_c: 100.0,
            max_toolhead_speed_mm_s: 500.0,
            max_accel_mm_s2: 10_000.0,
            has_exhaust_fan: false,
            has_aux_fan: false,
            has_auto_bed_leveling: true,
            default_enclosure_state: "open_frame".into(),
            airduct_architecture: AirductArchitecture::OpenFrame,
            has_right_filtration_mode: false,
            supports_left_aux_fan: false,
            aux_fan_side: "none".into(),
            default_left_aux_fan_installed: false,
            default_external_exhaust_kit: false,
            source: "Bambu Lab A1 official technical specs (256^3 mm bed-slinger, 300C nozzle, 100C bed, 500 mm/s, 10000 mm/s^2)".into(),
        },
        PrinterSpec {
            id: "bambu_a1_mini".into(),
            vendor: "Bambu Lab".into(),
            model: "Bambu Lab A1 mini".into(),
            bambu_preset_model: "Bambu Lab A1 mini".into(),
            bambu_preset_tag: "A1 mini".into(),
            build_volume_mm: [180.0, 180.0, 180.0],
            bed_exclude_area: vec![],
            kinematics: KinematicsType::BedSlinger,
            chamber_type: ChamberType::OpenFrame,
            max_chamber_temp_c: 30.0,
            max_nozzle_temp_c: 300.0,
            max_bed_temp_c: 80.0,
            max_toolhead_speed_mm_s: 500.0,
            max_accel_mm_s2: 10_000.0,
            has_exhaust_fan: false,
            has_aux_fan: false,
            has_auto_bed_leveling: true,
            default_enclosure_state: "open_frame".into(),
            airduct_architecture: AirductArchitecture::OpenFrame,
            has_right_filtration_mode: false,
            supports_left_aux_fan: false,
            aux_fan_side: "none".into(),
            default_left_aux_fan_installed: false,
            default_external_exhaust_kit: false,
            source: "Bambu Lab A1 mini official technical specs (180^3 mm bed-slinger, 300C nozzle, 80C bed, 500 mm/s, 10000 mm/s^2)".into(),
        },
        PrinterSpec {
            id: "prusa_core_one".into(),
            vendor: "Prusa Research".into(),
            model: "Prusa CORE One".into(),
            bambu_preset_model: "Prusa CORE One".into(),
            bambu_preset_tag: "CORE One".into(),
            build_volume_mm: [250.0, 220.0, 270.0],
            bed_exclude_area: vec![],
            kinematics: KinematicsType::CoreXy,
            chamber_type: ChamberType::ActiveHeated,
            max_chamber_temp_c: 55.0,
            max_nozzle_temp_c: 290.0,
            max_bed_temp_c: 120.0,
            max_toolhead_speed_mm_s: 500.0,
            max_accel_mm_s2: 10_000.0,
            has_exhaust_fan: true,
            has_aux_fan: false,
            has_auto_bed_leveling: true,
            default_enclosure_state: "enclosed_exhaust_100".into(),
            airduct_architecture: AirductArchitecture::FixedExhaustAndAux,
            has_right_filtration_mode: false,
            supports_left_aux_fan: false,
            aux_fan_side: "none".into(),
            default_left_aux_fan_installed: false,
            default_external_exhaust_kit: true,
            source: "Prusa CORE One official specs (250x220x270 mm, 290C nozzle, 120C bed, 55C active chamber)".into(),
        },
        PrinterSpec {
            id: "prusa_mk4s".into(),
            vendor: "Prusa Research".into(),
            model: "Original Prusa MK4S".into(),
            bambu_preset_model: "Original Prusa MK4S".into(),
            bambu_preset_tag: "MK4S".into(),
            build_volume_mm: [250.0, 210.0, 220.0],
            bed_exclude_area: vec![],
            kinematics: KinematicsType::BedSlinger,
            chamber_type: ChamberType::OpenFrame,
            max_chamber_temp_c: 30.0,
            max_nozzle_temp_c: 290.0,
            max_bed_temp_c: 120.0,
            max_toolhead_speed_mm_s: 500.0,
            max_accel_mm_s2: 10_000.0,
            has_exhaust_fan: false,
            has_aux_fan: false,
            has_auto_bed_leveling: true,
            default_enclosure_state: "open_frame".into(),
            airduct_architecture: AirductArchitecture::OpenFrame,
            has_right_filtration_mode: false,
            supports_left_aux_fan: false,
            aux_fan_side: "none".into(),
            default_left_aux_fan_installed: false,
            default_external_exhaust_kit: false,
            source: "Original Prusa MK4S official specs (250x210x220 mm, 290C nozzle, 120C bed, open-frame)".into(),
        },
        PrinterSpec {
            id: "creality_k1c".into(),
            vendor: "Creality".into(),
            model: "Creality K1C".into(),
            bambu_preset_model: "Creality K1C".into(),
            bambu_preset_tag: "K1C".into(),
            build_volume_mm: [220.0, 220.0, 250.0],
            bed_exclude_area: vec![],
            kinematics: KinematicsType::CoreXy,
            chamber_type: ChamberType::PassiveEnclosed,
            max_chamber_temp_c: 45.0,
            max_nozzle_temp_c: 300.0,
            max_bed_temp_c: 100.0,
            max_toolhead_speed_mm_s: 600.0,
            max_accel_mm_s2: 20_000.0,
            has_exhaust_fan: true,
            has_aux_fan: true,
            has_auto_bed_leveling: true,
            default_enclosure_state: "enclosed_exhaust_100".into(),
            airduct_architecture: AirductArchitecture::FixedExhaustAndAux,
            has_right_filtration_mode: false,
            supports_left_aux_fan: false,
            aux_fan_side: "right".into(),
            default_left_aux_fan_installed: false,
            default_external_exhaust_kit: true,
            source: "Creality K1C official specs (220x220x250 mm, 300C nozzle, 100C bed, 600 mm/s, 20000 mm/s^2)".into(),
        },
        PrinterSpec {
            id: "creality_k2_plus".into(),
            vendor: "Creality".into(),
            model: "Creality K2 Plus".into(),
            bambu_preset_model: "Creality K2 Plus".into(),
            bambu_preset_tag: "K2 Plus".into(),
            build_volume_mm: [350.0, 350.0, 350.0],
            bed_exclude_area: vec![],
            kinematics: KinematicsType::CoreXy,
            chamber_type: ChamberType::ActiveHeated,
            max_chamber_temp_c: 60.0,
            max_nozzle_temp_c: 350.0,
            max_bed_temp_c: 120.0,
            max_toolhead_speed_mm_s: 600.0,
            max_accel_mm_s2: 30_000.0,
            has_exhaust_fan: true,
            has_aux_fan: true,
            has_auto_bed_leveling: true,
            default_enclosure_state: "enclosed_sealed_warm".into(),
            airduct_architecture: AirductArchitecture::FixedExhaustAndAux,
            has_right_filtration_mode: false,
            supports_left_aux_fan: true,
            aux_fan_side: "left".into(),
            default_left_aux_fan_installed: true,
            default_external_exhaust_kit: true,
            source: "Creality K2 Plus official specs (350^3 mm, 350C nozzle, 120C bed, 60C active chamber, 600 mm/s, 30000 mm/s^2)".into(),
        },
        PrinterSpec {
            id: "voron_2_4_350".into(),
            vendor: "Voron Design".into(),
            model: "Voron 2.4 350".into(),
            bambu_preset_model: "Voron 2.4 350".into(),
            bambu_preset_tag: "Voron 2.4".into(),
            build_volume_mm: [350.0, 350.0, 330.0],
            bed_exclude_area: vec![],
            kinematics: KinematicsType::CoreXy,
            chamber_type: ChamberType::PassiveEnclosed,
            max_chamber_temp_c: 60.0,
            max_nozzle_temp_c: 300.0,
            max_bed_temp_c: 120.0,
            max_toolhead_speed_mm_s: 500.0,
            max_accel_mm_s2: 10_000.0,
            has_exhaust_fan: true,
            has_aux_fan: false,
            has_auto_bed_leveling: true,
            default_enclosure_state: "enclosed_sealed_warm".into(),
            airduct_architecture: AirductArchitecture::FixedExhaustAndAux,
            has_right_filtration_mode: false,
            supports_left_aux_fan: false,
            aux_fan_side: "none".into(),
            default_left_aux_fan_installed: false,
            default_external_exhaust_kit: true,
            source: "Voron 2.4 r2 350 reference spec (350x350x330 mm enclosed CoreXY, 300C hotend, 120C AC bed)".into(),
        },
    ]
}

/// Built-in official hotend / nozzle specifications (metallurgy, hardness, thermal conductivity & flow).
#[must_use]
pub fn builtin_hotends() -> Vec<HotendSpec> {
    vec![
        HotendSpec {
            id: "bambu_tungsten_carbide_04".into(),
            label_zh: "Bambu 碳化钨 0.4 mm (高耐磨高导热)".into(),
            label_en: "Bambu Tungsten Carbide 0.4 mm (HRA 90, high conductivity)".into(),
            material: NozzleMaterial::TungstenCarbide,
            diameter_mm: 0.40,
            flow_class: HotendFlowClass::HighFlow,
            hardness_hrc: 75,
            hardness_label: "HRA 90 (~HRC 75 eq)".into(),
            thermal_conductivity_w_mk: 65.0,
            max_temp_c: 350.0,
            max_volumetric_flow_mm3s: 45.0,
            abrasive_safe: true,
            thermal_flow_factor: 1.15,
            source: "Bambu Lab Tungsten Carbide Hotend spec (HRA 90, ~3x thermal conductivity of hardened steel, 350C max)".into(),
        },
        HotendSpec {
            id: "bambu_tungsten_carbide_06".into(),
            label_zh: "Bambu 碳化钨 0.6 mm (高流量工程复材)".into(),
            label_en: "Bambu Tungsten Carbide 0.6 mm (HRA 90, high-flow composite)".into(),
            material: NozzleMaterial::TungstenCarbide,
            diameter_mm: 0.60,
            flow_class: HotendFlowClass::HighFlow,
            hardness_hrc: 75,
            hardness_label: "HRA 90 (~HRC 75 eq)".into(),
            thermal_conductivity_w_mk: 65.0,
            max_temp_c: 350.0,
            max_volumetric_flow_mm3s: 60.0,
            abrasive_safe: true,
            thermal_flow_factor: 1.15,
            source: "Bambu Lab Tungsten Carbide Hotend 0.6mm spec (HRA 90, 350C max)".into(),
        },
        HotendSpec {
            id: "bambu_tungsten_carbide_08".into(),
            label_zh: "Bambu 碳化钨 0.8 mm (大口径超高流量)".into(),
            label_en: "Bambu Tungsten Carbide 0.8 mm (HRA 90, max-flow structural)".into(),
            material: NozzleMaterial::TungstenCarbide,
            diameter_mm: 0.80,
            flow_class: HotendFlowClass::HighFlow,
            hardness_hrc: 75,
            hardness_label: "HRA 90 (~HRC 75 eq)".into(),
            thermal_conductivity_w_mk: 65.0,
            max_temp_c: 350.0,
            max_volumetric_flow_mm3s: 65.0,
            abrasive_safe: true,
            thermal_flow_factor: 1.15,
            source: "Bambu Lab Tungsten Carbide Hotend 0.8mm spec (HRA 90, 350C max)".into(),
        },
        HotendSpec {
            id: "bambu_hardened_steel_04".into(),
            label_zh: "Bambu 硬化钢 0.4 mm (标准流量, P2S/X1C 标配)".into(),
            label_en: "Bambu Hardened Steel 0.4 mm (Standard Flow, HRC 55+)".into(),
            material: NozzleMaterial::HardenedSteel,
            diameter_mm: 0.40,
            flow_class: HotendFlowClass::Standard,
            hardness_hrc: 55,
            hardness_label: "HRC 55+".into(),
            thermal_conductivity_w_mk: 24.0,
            max_temp_c: 350.0,
            max_volumetric_flow_mm3s: 40.0,
            abrasive_safe: true,
            thermal_flow_factor: 1.00,
            source: "Bambu Lab Hardened Steel 0.4mm spec (HRC 55+ through-hardened, 40 mm^3/s ABS ceiling)".into(),
        },
        HotendSpec {
            id: "bambu_hardened_steel_hf_04".into(),
            label_zh: "Bambu 硬化钢 0.4 mm High Flow (高流量 65 mm³/s)".into(),
            label_en: "Bambu Hardened Steel 0.4 mm High Flow (65 mm^3/s ceiling)".into(),
            material: NozzleMaterial::HardenedSteel,
            diameter_mm: 0.40,
            flow_class: HotendFlowClass::HighFlow,
            hardness_hrc: 55,
            hardness_label: "HRC 55+".into(),
            thermal_conductivity_w_mk: 24.0,
            max_temp_c: 350.0,
            max_volumetric_flow_mm3s: 65.0,
            abrasive_safe: true,
            thermal_flow_factor: 1.35,
            source: "Bambu Lab High Flow Hardened Steel 0.4mm spec (up to 65 mm^3/s ABS, 40 mm^3/s PLA Basic)".into(),
        },
        HotendSpec {
            id: "bambu_hardened_steel_06".into(),
            label_zh: "Bambu 硬化钢 0.6 mm (标准流量, 复材防堵)".into(),
            label_en: "Bambu Hardened Steel 0.6 mm (Standard Flow, HRC 55+)".into(),
            material: NozzleMaterial::HardenedSteel,
            diameter_mm: 0.60,
            flow_class: HotendFlowClass::Standard,
            hardness_hrc: 55,
            hardness_label: "HRC 55+".into(),
            thermal_conductivity_w_mk: 24.0,
            max_temp_c: 350.0,
            max_volumetric_flow_mm3s: 40.0,
            abrasive_safe: true,
            thermal_flow_factor: 1.00,
            source: "Bambu Lab Hardened Steel 0.6mm spec (HRC 55+, recommended for CF/GF)".into(),
        },
        HotendSpec {
            id: "bambu_hardened_steel_hf_06".into(),
            label_zh: "Bambu 硬化钢 0.6 mm High Flow".into(),
            label_en: "Bambu Hardened Steel 0.6 mm High Flow (HRC 55+)".into(),
            material: NozzleMaterial::HardenedSteel,
            diameter_mm: 0.60,
            flow_class: HotendFlowClass::HighFlow,
            hardness_hrc: 55,
            hardness_label: "HRC 55+".into(),
            thermal_conductivity_w_mk: 24.0,
            max_temp_c: 350.0,
            max_volumetric_flow_mm3s: 65.0,
            abrasive_safe: true,
            thermal_flow_factor: 1.35,
            source: "Bambu Lab High Flow Hardened Steel 0.6mm spec".into(),
        },
        HotendSpec {
            id: "bambu_hardened_steel_08".into(),
            label_zh: "Bambu 硬化钢 0.8 mm".into(),
            label_en: "Bambu Hardened Steel 0.8 mm (HRC 55+)".into(),
            material: NozzleMaterial::HardenedSteel,
            diameter_mm: 0.80,
            flow_class: HotendFlowClass::Standard,
            hardness_hrc: 55,
            hardness_label: "HRC 55+".into(),
            thermal_conductivity_w_mk: 24.0,
            max_temp_c: 350.0,
            max_volumetric_flow_mm3s: 40.0,
            abrasive_safe: true,
            thermal_flow_factor: 1.00,
            source: "Bambu Lab Hardened Steel 0.8mm spec".into(),
        },
        HotendSpec {
            id: "bambu_hardened_steel_02".into(),
            label_zh: "Bambu 硬化钢 0.2 mm (微细节, 禁打纤维耗材)".into(),
            label_en: "Bambu Hardened Steel 0.2 mm (micro-detail, NO fiber filaments)".into(),
            material: NozzleMaterial::HardenedSteel,
            diameter_mm: 0.20,
            flow_class: HotendFlowClass::Standard,
            hardness_hrc: 55,
            hardness_label: "HRC 55+".into(),
            thermal_conductivity_w_mk: 24.0,
            max_temp_c: 300.0,
            max_volumetric_flow_mm3s: 8.0,
            abrasive_safe: false,
            thermal_flow_factor: 0.85,
            source: "Bambu Lab 0.2mm nozzle spec (clog-prone with CF/GF/particle filaments)".into(),
        },
        HotendSpec {
            id: "bambu_stainless_steel_04".into(),
            label_zh: "Bambu 不锈钢 0.4 mm (P1S/A1 标配, 禁打碳纤)".into(),
            label_en: "Bambu Stainless Steel 0.4 mm (non-abrasive only)".into(),
            material: NozzleMaterial::StainlessSteel,
            diameter_mm: 0.40,
            flow_class: HotendFlowClass::Standard,
            hardness_hrc: 25,
            hardness_label: "HRC ~25 (soft)".into(),
            thermal_conductivity_w_mk: 16.0,
            max_temp_c: 300.0,
            max_volumetric_flow_mm3s: 28.0,
            abrasive_safe: false,
            thermal_flow_factor: 0.90,
            source: "Bambu Lab Stainless Steel 0.4mm spec (PLA/PETG/TPU/ABS only; wears rapidly on CF/GF)".into(),
        },
        HotendSpec {
            id: "bambu_stainless_steel_02".into(),
            label_zh: "Bambu 不锈钢 0.2 mm (微细节, 禁打碳纤)".into(),
            label_en: "Bambu Stainless Steel 0.2 mm (micro-detail, non-abrasive only)".into(),
            material: NozzleMaterial::StainlessSteel,
            diameter_mm: 0.20,
            flow_class: HotendFlowClass::Standard,
            hardness_hrc: 25,
            hardness_label: "HRC ~25 (soft)".into(),
            thermal_conductivity_w_mk: 16.0,
            max_temp_c: 300.0,
            max_volumetric_flow_mm3s: 6.0,
            abrasive_safe: false,
            thermal_flow_factor: 0.80,
            source: "Bambu Lab Stainless Steel 0.2mm spec".into(),
        },
        HotendSpec {
            id: "e3d_obxidian_hf_04".into(),
            label_zh: "E3D ObXidian High Flow 0.4 mm (高导热耐磨)".into(),
            label_en: "E3D ObXidian High Flow 0.4 mm (HRC 68, high conductivity)".into(),
            material: NozzleMaterial::ObXidian,
            diameter_mm: 0.40,
            flow_class: HotendFlowClass::HighFlow,
            hardness_hrc: 68,
            hardness_label: "HRC 68 (E3DLC)".into(),
            thermal_conductivity_w_mk: 55.0,
            max_temp_c: 300.0,
            max_volumetric_flow_mm3s: 55.0,
            abrasive_safe: true,
            thermal_flow_factor: 1.25,
            source: "E3D ObXidian High Flow official spec (copper-alloy core + hardened insert + E3DLC)".into(),
        },
        HotendSpec {
            id: "generic_brass_04".into(),
            label_zh: "通用黄铜 0.4 mm (高导热, 禁打碳纤/玻纤)".into(),
            label_en: "Generic Brass 0.4 mm (high conductivity, non-abrasive only)".into(),
            material: NozzleMaterial::Brass,
            diameter_mm: 0.40,
            flow_class: HotendFlowClass::Standard,
            hardness_hrc: 15,
            hardness_label: "HRC ~15 (brass)".into(),
            thermal_conductivity_w_mk: 115.0,
            max_temp_c: 300.0,
            max_volumetric_flow_mm3s: 24.0,
            abrasive_safe: false,
            thermal_flow_factor: 1.10,
            source: "Standard C36000 brass nozzle reference (115 W/m*K, non-abrasive)".into(),
        },
        HotendSpec {
            id: "generic_brass_06".into(),
            label_zh: "通用黄铜 0.6 mm (禁打碳纤/玻纤)".into(),
            label_en: "Generic Brass 0.6 mm (non-abrasive only)".into(),
            material: NozzleMaterial::Brass,
            diameter_mm: 0.60,
            flow_class: HotendFlowClass::Standard,
            hardness_hrc: 15,
            hardness_label: "HRC ~15 (brass)".into(),
            thermal_conductivity_w_mk: 115.0,
            max_temp_c: 300.0,
            max_volumetric_flow_mm3s: 36.0,
            abrasive_safe: false,
            thermal_flow_factor: 1.10,
            source: "Standard C36000 brass 0.6mm reference".into(),
        },
        HotendSpec {
            id: "generic_hardened_04".into(),
            label_zh: "通用硬化钢 0.4 mm (Prusa/Creality/Voron)".into(),
            label_en: "Generic Hardened Steel 0.4 mm (HRC 55+)".into(),
            material: NozzleMaterial::HardenedSteel,
            diameter_mm: 0.40,
            flow_class: HotendFlowClass::Standard,
            hardness_hrc: 55,
            hardness_label: "HRC 55+".into(),
            thermal_conductivity_w_mk: 24.0,
            max_temp_c: 300.0,
            max_volumetric_flow_mm3s: 24.0,
            abrasive_safe: true,
            thermal_flow_factor: 0.95,
            source: "Standard tool-steel hardened 0.4mm reference".into(),
        },
        HotendSpec {
            id: "generic_hardened_06".into(),
            label_zh: "通用硬化钢 0.6 mm (Prusa/Creality/Voron)".into(),
            label_en: "Generic Hardened Steel 0.6 mm (HRC 55+)".into(),
            material: NozzleMaterial::HardenedSteel,
            diameter_mm: 0.60,
            flow_class: HotendFlowClass::Standard,
            hardness_hrc: 55,
            hardness_label: "HRC 55+".into(),
            thermal_conductivity_w_mk: 24.0,
            max_temp_c: 300.0,
            max_volumetric_flow_mm3s: 34.0,
            abrasive_safe: true,
            thermal_flow_factor: 0.95,
            source: "Standard tool-steel hardened 0.6mm reference".into(),
        },
    ]
}

/// Built-in official build plate specifications (max bed temp, surface roughness, glue & material matrix).
#[must_use]
pub fn builtin_plates() -> Vec<BuildPlateSpec> {
    let all_eng = vec![
        "PLA", "PLA-CF", "PETG", "PETG-CF", "ABS", "ASA", "PC", "PA", "PA-CF", "PA6-CF", "PPA-CF",
        "TPU",
    ]
    .into_iter()
    .map(String::from)
    .collect::<Vec<_>>();
    vec![
        BuildPlateSpec {
            id: "engineering_plate".into(),
            bambu_bed_type: "Engineering Plate".into(),
            physics_plate_id: "Engineering Plate".into(),
            label_zh: "工程打印板 (Engineering Plate, 高温耐磨, 须涂胶)".into(),
            label_en: "Engineering Plate (high-temp composite, glue mandatory)".into(),
            max_bed_temp_c: 120.0,
            rz_mm: 0.006,
            abl_flatness_mm: 0.002,
            z_trim_mm: 0.0,
            textured_cap_bonus: 0.0,
            adhesion_factor: 1.05,
            glue_policy: GluePolicy::Mandatory,
            supported_materials: all_eng.clone(),
            forbidden_materials: vec![],
            source: "Bambu Lab Engineering Plate official spec (up to 120C, glue stick mandatory as adhesion + release layer)".into(),
        },
        BuildPlateSpec {
            id: "textured_pei".into(),
            bambu_bed_type: "Textured PEI Plate".into(),
            physics_plate_id: "Textured PEI".into(),
            label_zh: "纹理 PEI 打印板 (Textured PEI, 通用全能免胶)".into(),
            label_en: "Textured PEI Plate (all-rounder, matte finish, glue-free)".into(),
            max_bed_temp_c: 120.0,
            rz_mm: 0.048,
            abl_flatness_mm: 0.004,
            z_trim_mm: -0.020,
            textured_cap_bonus: 0.015,
            adhesion_factor: 1.00,
            glue_policy: GluePolicy::None,
            supported_materials: all_eng.clone(),
            forbidden_materials: vec![],
            source: "Bambu Lab Textured PEI Plate official spec (powder-coated spring steel, up to 120C)".into(),
        },
        BuildPlateSpec {
            id: "smooth_pei".into(),
            bambu_bed_type: "High Temp Plate".into(),
            physics_plate_id: "Smooth PEI".into(),
            label_zh: "光滑 PEI / 高温板 (Smooth PEI, 镜面底面)".into(),
            label_en: "Smooth PEI / High Temp Plate (flat mirror bottom)".into(),
            max_bed_temp_c: 120.0,
            rz_mm: 0.002,
            abl_flatness_mm: 0.002,
            z_trim_mm: 0.0,
            textured_cap_bonus: 0.0,
            adhesion_factor: 1.10,
            glue_policy: GluePolicy::ReleaseForPetgAbsPa,
            supported_materials: all_eng,
            forbidden_materials: vec![],
            source: "Bambu Lab Smooth PEI / High Temp Plate official spec (up to 120C; release glue for PETG/TPU/ABS/PA)".into(),
        },
        BuildPlateSpec {
            id: "cool_plate_supertack".into(),
            bambu_bed_type: "Cool Plate SuperTack".into(),
            physics_plate_id: "Cool Plate SuperTack".into(),
            label_zh: "低温增稳板 SuperTack (35-45°C 专打 PLA/PETG, 禁高温料)".into(),
            label_en: "Cool Plate SuperTack (low-temp 35-45C PLA/PETG only)".into(),
            max_bed_temp_c: 65.0,
            rz_mm: 0.004,
            abl_flatness_mm: 0.002,
            z_trim_mm: 0.0,
            textured_cap_bonus: 0.0,
            adhesion_factor: 1.25,
            glue_policy: GluePolicy::None,
            supported_materials: vec![
                "PLA".into(),
                "PLA-CF".into(),
                "PETG".into(),
                "PETG-CF".into(),
            ],
            forbidden_materials: vec![
                "ABS".into(),
                "ASA".into(),
                "PC".into(),
                "PA".into(),
                "PA-CF".into(),
                "PA6-CF".into(),
                "PPA-CF".into(),
                "TPU".into(),
            ],
            source: "Bambu Lab Cool Plate SuperTack official spec (glue-free high-grip coating for PLA/PETG, max ~65C)".into(),
        },
        BuildPlateSpec {
            id: "cool_plate".into(),
            bambu_bed_type: "Cool Plate".into(),
            physics_plate_id: "Cool Plate".into(),
            label_zh: "低温打印板 (Cool Plate, 仅 PLA/TPU, 须涂胶)".into(),
            label_en: "Cool Plate (PLA/TPU only, max 55C, glue mandatory)".into(),
            max_bed_temp_c: 55.0,
            rz_mm: 0.003,
            abl_flatness_mm: 0.002,
            z_trim_mm: 0.0,
            textured_cap_bonus: 0.0,
            adhesion_factor: 1.00,
            glue_policy: GluePolicy::Mandatory,
            supported_materials: vec!["PLA".into(), "PLA-CF".into(), "TPU".into()],
            forbidden_materials: vec![
                "PETG".into(),
                "PETG-CF".into(),
                "ABS".into(),
                "ASA".into(),
                "PC".into(),
                "PA".into(),
                "PA-CF".into(),
                "PA6-CF".into(),
                "PPA-CF".into(),
            ],
            source: "Bambu Lab Cool Plate official spec (35-55C, glue required, PLA/TPU only)".into(),
        },
        BuildPlateSpec {
            id: "cryogrip_pro".into(),
            bambu_bed_type: "Cool Plate SuperTack".into(),
            physics_plate_id: "CryoGrip Pro".into(),
            label_zh: "低温冷板 CryoGrip Pro (免胶低温 PLA/PETG)".into(),
            label_en: "CryoGrip Pro Cold Plate (glue-free low-temp PLA/PETG)".into(),
            max_bed_temp_c: 70.0,
            rz_mm: 0.020,
            abl_flatness_mm: 0.003,
            z_trim_mm: -0.010,
            textured_cap_bonus: 0.008,
            adhesion_factor: 1.20,
            glue_policy: GluePolicy::None,
            supported_materials: vec![
                "PLA".into(),
                "PLA-CF".into(),
                "PETG".into(),
                "PETG-CF".into(),
            ],
            forbidden_materials: vec![
                "ABS".into(),
                "ASA".into(),
                "PC".into(),
                "PA".into(),
                "PA-CF".into(),
                "PA6-CF".into(),
                "PPA-CF".into(),
            ],
            source: "BIQU CryoGrip Pro cold-plate reference spec (30-55C PLA/PETG, max 70C)".into(),
        },
    ]
}

fn norm_key(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .replace([' ', '-', '/', '.'], "_")
        .replace("__", "_")
}

/// Resolve a printer by ID, model name, or short alias (checking custom entries first).
#[must_use]
pub fn find_printer(query: &str, custom: &[PrinterSpec]) -> Option<PrinterSpec> {
    let q = query.trim();
    if q.is_empty() {
        return None;
    }
    let ql = q.to_ascii_lowercase();
    let qn = norm_key(q);
    let all = custom.iter().cloned().chain(builtin_printers());
    let list: Vec<PrinterSpec> = all.collect();

    // 1. Exact ID or model match
    if let Some(p) = list.iter().find(|p| {
        p.id.eq_ignore_ascii_case(q)
            || p.model.eq_ignore_ascii_case(q)
            || p.bambu_preset_model.eq_ignore_ascii_case(q)
            || p.bambu_preset_tag.eq_ignore_ascii_case(q)
            || norm_key(&p.id) == qn
            || norm_key(&p.model) == qn
    }) {
        return Some(p.clone());
    }

    // 2. Common short aliases (e.g. "x1c", "a1mini", "coreone", "k2plus", "voron")
    let alias_id = match ql.replace([' ', '-', '_'], "").as_str() {
        "p2s" | "bblp2s" | "bambulabp2s" => Some("bambu_p2s"),
        "p1s" | "bblp1s" | "bambulabp1s" => Some("bambu_p1s"),
        "p1p" | "bblp1p" | "bambulabp1p" => Some("bambu_p1p"),
        "x1c" | "x1carbon" | "bambulabx1c" | "bambulabx1carbon" => Some("bambu_x1c"),
        "x1e" | "bambulabx1e" => Some("bambu_x1e"),
        "h2d" | "h2dpro" | "bambulabh2d" => Some("bambu_h2d"),
        "a1" | "bambulaba1" => Some("bambu_a1"),
        "a1mini" | "bambulaba1mini" => Some("bambu_a1_mini"),
        "coreone" | "prusacoreone" => Some("prusa_core_one"),
        "mk4s" | "prusamk4s" => Some("prusa_mk4s"),
        "k1c" | "crealityk1c" => Some("creality_k1c"),
        "k2plus" | "crealityk2plus" => Some("creality_k2_plus"),
        "voron" | "voron24" | "voron24350" => Some("voron_2_4_350"),
        _ => None,
    };
    if let Some(target) = alias_id {
        return list.into_iter().find(|p| p.id == target);
    }

    // 3. Substring match on model when unambiguous
    let subs: Vec<PrinterSpec> = list
        .into_iter()
        .filter(|p| {
            p.model.to_ascii_lowercase().contains(&ql)
                || p.bambu_preset_tag.to_ascii_lowercase() == ql
        })
        .collect();
    if subs.len() == 1 {
        return subs.into_iter().next();
    }
    None
}

/// Resolve a hotend/nozzle by ID, short alias, or descriptive label.
#[must_use]
pub fn find_hotend(query: &str, custom: &[HotendSpec]) -> Option<HotendSpec> {
    let q = query.trim();
    if q.is_empty() {
        return None;
    }
    let ql = q.to_ascii_lowercase();
    let qn = norm_key(q);
    let list: Vec<HotendSpec> = custom.iter().cloned().chain(builtin_hotends()).collect();

    if let Some(h) = list
        .iter()
        .find(|h| h.id.eq_ignore_ascii_case(q) || norm_key(&h.id) == qn)
    {
        return Some(h.clone());
    }

    let compact = ql.replace([' ', '-', '_', '.'], "");
    let alias_id = match compact.as_str() {
        "wc04" | "tc04" | "carbide04" | "tungstencarbide04" | "bambutc04" | "p2scarbide04" => {
            Some("bambu_tungsten_carbide_04")
        }
        "wc06" | "tc06" | "carbide06" | "tungstencarbide06" => Some("bambu_tungsten_carbide_06"),
        "wc08" | "tc08" | "carbide08" | "tungstencarbide08" => Some("bambu_tungsten_carbide_08"),
        "hs04" | "hardened04" | "hardenedsteel04" => Some("bambu_hardened_steel_04"),
        "hshf04" | "hf04" | "hardenedhf04" | "highflow04" => Some("bambu_hardened_steel_hf_04"),
        "hs06" | "hardened06" | "hardenedsteel06" => Some("bambu_hardened_steel_06"),
        "hshf06" | "hf06" | "hardenedhf06" => Some("bambu_hardened_steel_hf_06"),
        "hs08" | "hardened08" | "hardenedsteel08" => Some("bambu_hardened_steel_08"),
        "hs02" | "hardened02" => Some("bambu_hardened_steel_02"),
        "ss04" | "stainless04" | "stainlesssteel04" => Some("bambu_stainless_steel_04"),
        "ss02" | "stainless02" | "stainlesssteel02" => Some("bambu_stainless_steel_02"),
        "brass04" => Some("generic_brass_04"),
        "brass06" => Some("generic_brass_06"),
        "obxidian04" | "obxidianhf04" => Some("e3d_obxidian_hf_04"),
        _ => None,
    };
    if let Some(target) = alias_id {
        return list.into_iter().find(|h| h.id == target);
    }
    None
}

/// Resolve a build plate by ID, Bambu `curr_bed_type`, or short alias.
#[must_use]
pub fn find_plate(query: &str, custom: &[BuildPlateSpec]) -> Option<BuildPlateSpec> {
    let q = query.trim();
    if q.is_empty() {
        return None;
    }
    let ql = q.to_ascii_lowercase();
    let qn = norm_key(q);
    let list: Vec<BuildPlateSpec> = custom.iter().cloned().chain(builtin_plates()).collect();

    if let Some(p) = list.iter().find(|p| {
        p.id.eq_ignore_ascii_case(q)
            || p.bambu_bed_type.eq_ignore_ascii_case(q)
            || p.physics_plate_id.eq_ignore_ascii_case(q)
            || norm_key(&p.id) == qn
            || norm_key(&p.bambu_bed_type) == qn
    }) {
        return Some(p.clone());
    }

    let compact = ql.replace([' ', '-', '_'], "");
    let alias_id = match compact.as_str() {
        "eng" | "engineering" | "engineeringplate" | "engplate" => Some("engineering_plate"),
        "textured" | "texturedpei" | "texturedpeiplate" | "pei" => Some("textured_pei"),
        "smooth" | "smoothpei" | "smoothpeiplate" | "hightemp" | "hightempplate" | "hotplate" => {
            Some("smooth_pei")
        }
        "supertack" | "coolplatesupertack" | "coolsupertack" => Some("cool_plate_supertack"),
        "cool" | "coolplate" => Some("cool_plate"),
        "cryogrip" | "cryogrippro" => Some("cryogrip_pro"),
        _ => None,
    };
    if let Some(target) = alias_id {
        return list.into_iter().find(|p| p.id == target);
    }
    None
}

/// Match a `PrinterBaselineSpec` (e.g., from `docs/print_readiness.json`) into catalog IDs.
#[must_use]
pub fn infer_hotend_from_baseline(
    material: &str,
    diameter_mm: f64,
    volume_type: &str,
    custom: &[HotendSpec],
) -> Option<HotendSpec> {
    let ml = material.to_ascii_lowercase();
    let is_hf = volume_type.to_ascii_lowercase().contains("high");
    let d_tag = if (diameter_mm - 0.2).abs() < 0.05 {
        "02"
    } else if (diameter_mm - 0.6).abs() < 0.05 {
        "06"
    } else if (diameter_mm - 0.8).abs() < 0.05 {
        "08"
    } else {
        "04"
    };
    let candidate = if ml.contains("tungsten") || ml.contains("carbide") || ml.contains("碳化钨")
    {
        format!("bambu_tungsten_carbide_{d_tag}")
    } else if ml.contains("obxidian") {
        "e3d_obxidian_hf_04".to_string()
    } else if ml.contains("hardened") || ml.contains("硬化钢") {
        if is_hf && (d_tag == "04" || d_tag == "06") {
            format!("bambu_hardened_steel_hf_{d_tag}")
        } else {
            format!("bambu_hardened_steel_{d_tag}")
        }
    } else if ml.contains("stainless") || ml.contains("不锈钢") {
        format!("bambu_stainless_steel_{d_tag}")
    } else if ml.contains("brass") || ml.contains("黄铜") {
        format!("generic_brass_{d_tag}")
    } else {
        return None;
    };
    find_hotend(&candidate, custom)
}
