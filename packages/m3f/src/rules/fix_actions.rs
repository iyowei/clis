//! Structured fix-action synthesis engine mapping gate failures/warnings into
//! machine-readable, carrier-specific remediation instructions.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixAction {
    pub gate_id: String,
    pub carrier: String,
    pub parameter: String,
    pub recommended_value: String,
    pub physics_basis: String,
    pub severity: String,
    pub auto_applicable: bool,
    #[serde(default)]
    pub feedback_kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cad_action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_scope: Option<String>,
}

static GATE_RE: OnceLock<Regex> = OnceLock::new();
static PLATE_SCOPE_RE: OnceLock<Regex> = OnceLock::new();
static OBJ_SCOPE_RE: OnceLock<Regex> = OnceLock::new();
static Z_SCOPE_RE: OnceLock<Regex> = OnceLock::new();

fn gate_re() -> &'static Regex {
    GATE_RE.get_or_init(|| {
        Regex::new(
            r"\b((?:AIRDUCT|BYOBJ|PLW|MMU|SUP|ARC|TML|HULL|EFC|SMF|VFA|PA|WRP|TIP|MLT|LAY|DIM|CFN|PRV|SPD|OHC|ILA|DLM|TSP|BSP|BTM|IRN|VLH|SCARF-STICKY-IW|SCARF-STICKY|SCARF-VLH|SCARF-CF|WALL-PACK|BRG-DWELL|DRY-PROV|CAL-CONSIST|BRG|SC|STR|AST|RPL|SRF|CHD|CHAMBER|HDT|CUSTOM-TDS|ENUM|HSI|NOZ|GUI-SLOT|STK-CATALOG|ROUNDTRIP|MESH|ZIP|OPC)(?:-[A-Za-z0-9]+)*)\b",
        )
        .expect("static gate regex is valid")
    })
}

fn infer_target_scope(msg: &str) -> Option<String> {
    let mut parts = Vec::new();
    let plate_re = PLATE_SCOPE_RE
        .get_or_init(|| Regex::new(r"(?:盘\s*|plate[=_ ]+)(\d+)").expect("valid plate regex"));
    if let Some(c) = plate_re.captures(msg).and_then(|c| c.get(1)) {
        parts.push(format!("plate={}", c.as_str()));
    }
    let obj_re = OBJ_SCOPE_RE.get_or_init(|| {
        Regex::new(r"(?:object_id[=_ ]+|oid[=_ ]+)(\d+)").expect("valid obj regex")
    });
    if let Some(c) = obj_re.captures(msg).and_then(|c| c.get(1)) {
        parts.push(format!("object_id={}", c.as_str()));
    }
    let z_re = Z_SCOPE_RE.get_or_init(|| {
        Regex::new(r"(?i)z\s*=\s*(\d+(?:\.\d+)?)\s*(?:\.\.|-|~|to)\s*(\d+(?:\.\d+)?)")
            .expect("valid z-band regex")
    });
    if let Some(caps) = z_re.captures(msg)
        && let (Some(z0), Some(z1)) = (caps.get(1), caps.get(2))
    {
        parts.push(format!("z={}..{}", z0.as_str(), z1.as_str()));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(","))
    }
}

fn classify_feedback(gate_id: &str, auto_applicable: bool) -> (&'static str, Option<&'static str>) {
    match gate_id {
        "HSI-02" => ("geometry_feedback", Some("resize_bore_to_heatset_pilot_mm")),
        "HSI-03" => (
            "geometry_feedback",
            Some("increase_bore_depth_or_backing_mm"),
        ),
        "HSI-04" => ("geometry_feedback", Some("increase_boss_outer_diameter_mm")),
        "HSI-06" => (
            "geometry_feedback",
            Some("replace_self_tap_with_heatset_insert"),
        ),
        "DLM-01" | "DLM-02" => (
            "geometry_feedback",
            Some("add_step_fillet_or_reduce_span_mm"),
        ),
        "STR-07" | "MESH" => (
            "geometry_feedback",
            Some("repair_non_manifold_or_floating_mesh"),
        ),
        "CHD-01" | "CHD-02" | "CHD-03" | "CHD-04" | "CHD-05" | "CHD-06" => {
            ("process_override", None)
        }
        "LAY-01" | "LAY-02" | "LAY-03" | "LAY-04" | "LAY-05" | "LAY-06" => {
            ("carrier_sync", Some("repack_plate_layout_mm"))
        }
        "CFN-01" | "CHAMBER-01" | "CHAMBER-02" | "HDT-01" => ("hardware_spec", None),
        "PRV-01" | "PRV-02" | "PRV-03" | "PRV-04" | "PRV-05" | "PRV-06" | "ENUM-02"
        | "ROUNDTRIP" | "GUI-SLOT" => ("carrier_sync", None),
        "CUSTOM-TDS-01" | "CUSTOM-TDS-02" | "STK-CATALOG" => ("workflow", None),
        "WRP-01" | "WRP-02" | "WRP-03" | "WRP-04" => {
            if auto_applicable {
                ("process_override", None)
            } else {
                (
                    "geometry_feedback",
                    Some("add_chamfer_or_reduce_footprint_mm"),
                )
            }
        }
        _ if gate_id.starts_with("HSI-") && !auto_applicable => {
            ("geometry_feedback", Some("revise_fastener_geometry_mm"))
        }
        _ if gate_id.starts_with("STR-07") || gate_id.starts_with("MESH-") => {
            ("geometry_feedback", Some("repair_mesh_topology"))
        }
        _ if gate_id.starts_with("ZIP-") || gate_id.starts_with("OPC-") => ("carrier_sync", None),
        _ if auto_applicable => ("process_override", None),
        _ => ("workflow", None),
    }
}

fn infer_carrier(msg: &str) -> &'static str {
    if msg.contains("layer_config_ranges") || msg.contains("LCR") {
        return "Metadata/layer_config_ranges.xml";
    }
    if msg.contains("process_settings_1") {
        return "Metadata/process_settings_1.config";
    }
    if msg.contains("filament_settings_") {
        return "Metadata/filament_settings_*.config";
    }
    if msg.contains("model_settings") || msg.contains("对象 ") || msg.contains("object_id=") {
        return "Metadata/model_settings.config";
    }
    if msg.contains("G-code") || msg.contains("M900") || msg.contains("盘 ") {
        return "Stage2:gcode";
    }
    "Metadata/project_settings.config"
}

const FIX_RULES: &[(&str, &str, &str, &str, bool)] = &[
    (
        "NOZ-01",
        "internal_solid_infill_pattern",
        "将 internal_solid_infill_pattern 设为 'monotonic' (或 'monotonicline'/'concentric'), 严禁自交叉或非单调迎头碰脊填充",
        "多层实心内填采用单调单向铺道可根除孔洞周边的相向汇合凸脊, 消除喷嘴平底铲起粘性料粘附热端",
        true,
    ),
    (
        "NOZ-02",
        "infill_wall_overlap / bottom_solid_infill_flow_ratio / retract_lift_below / wipe",
        "全载体(含 part/range)钳位 infill_wall_overlap <= 12~15%(CF)、bottom_solid_infill_flow_ratio ∈ [0.92, 1.05]、高粘料开启 wipe='1' (1.0~2.0mm) 且 retract_lift_below='0' 或 >= 模型顶高",
        "堵住多载体过重叠积料、底层双重流量叠乘铲料、半高静默关 Z-hop 贴面刮料与关擦料挂珠四大热端积料入口",
        true,
    ),
    (
        "NOZ-03",
        "filament_z_hop / filament_z_hop_types / retraction_minimum_travel / retract_lift_below",
        "高粘料设 Slope Lift >= 0.40 mm、retraction_minimum_travel <= 2.0 mm、retract_lift_below='0' 或 >= 249 mm, 消除贴面空移横刮已打实心面",
        "未抬升空移拖过同层刚挤出的 100% 实心填充或内墙会把热膨胀微峰刮成料屑粘在喷嘴锥面逐步滚大成碳化黑坨",
        true,
    ),
    (
        "NOZ-04",
        "filament_flow_ratio / top_solid_infill_flow_ratio / internal_solid_infill_line_width",
        "收紧实心填充/顶面有效挤出比至 <= 1.05x (PETG-CF 0.95 / PETG 0.99~1.00), 消除多余熔料向上鼓脊",
        "100% 满实心层无侧向泄料空腔, 实挤体积比 > 1.06x 会将多余熔体直接推向喷嘴底面引发粘料拖坨",
        true,
    ),
    (
        "STR-08",
        "inner_wall_line_width / outer_wall_line_width / internal_solid_infill_line_width",
        "常规层 (H >= 0.45*D_n) 保持 inner_wall_line_width >= 1.00*D_n (推荐 1.12–1.25*D_n 即 0.45–0.50 mm) 与外墙/实心 >= 0.95*D_n, 保平焊颈 η_weld >= 0.65",
        "无退火条件下层间与走线间粘合力由平焊颈接触宽度 (W-H) 与熔合热历史决定, 过窄线宽直接产生走线微缝并暴跌 Z 向强度",
        true,
    ),
    (
        "HSI-01",
        "Metadata/hardware_kit_fasteners.config / ObjectFastenerSpec",
        "为每个 3MF 对象在构包期显式声明实库热熔螺母规格 (HEATSET_INSERT_CATALOG), 严禁使用自攻螺丝孔或未入库规格",
        "所有 M2~M6 紧固位必须使用标准黄铜热熔螺母并满足底孔径、埋深、36 方位壁厚与 >=3 圈外壁",
        true,
    ),
    (
        "AIRDUCT-01",
        "temperature_vitrification",
        "PLA/PLA-CF 设 45°C (TPU 建议 <= 40°C) 触发 M145 P0 冷却模式; PETG/CF 设 55°C、ABS/ASA/PA/PC 设 >= 75°C 触发 M145 P1 腔温保持模式",
        "P2S 自适应风道启动宏以 min_vitrification_temperature <= 50 切换外吸冷风与内循环过滤",
        true,
    ),
    (
        "AIRDUCT-02",
        "chamber_temperatures",
        "ABS/ASA/PA/PC 在 P2S/封箱机设 chamber_temperatures=50..60°C (跳过 M142 P6 低温外排降温); PLA/PLA-CF 必须设为 0°C",
        "P2S 启动宏以 overall_chamber_temperature >= 40 区分高温锁温内循环与 PETG 自动外排降温",
        true,
    ),
    (
        "AIRDUCT-03",
        "first_x_layer_fan_speed / close_additional_fan_first_x_layers / additional_fan_full_speed_layer",
        "PETG/ABS/ASA/PA/PC 须将 first_x_layer_fan_speed 置 0%; PLA/TPU <= 40% 且确保爬坡满速层 >= 首层关风层",
        "P2S 换层宏会在首层直接向 M106 P10 左辅助风扇下发 first_x_layer_fan_speed, 过冷引发首层翘脱",
        true,
    ),
    (
        "AIRDUCT-04",
        "additional_cooling_fan_speed / 排盘 X 偏移",
        "零件贴近左侧出风口 (< 35 mm) 时将左辅助风限速 <= 30% 或排盘右移避让",
        "近出风口高速射流冲刷引发单侧过冷翘边与薄壁变形",
        true,
    ),
    (
        "AIRDUCT-GC-01",
        "M145 P0/P1 风道模式指令",
        "核对 temperature_vitrification 与 chamber_temperatures 使实切 G-code 为低温料输出 M145 P0、为 PETG/工程料输出 M145 P1",
        "错误风道模式会导致低温料热蠕变堵头或工程料冷风急冷翘曲",
        true,
    ),
    (
        "AIRDUCT-GC-02",
        "M142 腔温自动外排曲线 / chamber_temperatures",
        "ABS/ASA/PA/PC 将 chamber_temperatures 设为 50..60°C 避免实切生成 M142 P6 R30 S40 低温抽风",
        "30~40°C 自动外排会抽散高温工程料热边界层引发层裂翘曲",
        true,
    ),
    (
        "VLH-SQZ-01",
        "inner_wall_speed / internal_solid_infill_speed / sparse_infill_speed / outer_wall_speed",
        "按 calc_vlh_squeeze_speed_cap(mat, H) 钳位 (0.12mm 高粘: 66/60/75/67.2 mm/s)",
        "库埃特剪切–挤压润滑方程 P_sq ~ (v/H)^n * (D_flat/H)^2",
        true,
    ),
    (
        "VLH-W-01",
        "outer_wall_line_width / inner_wall_line_width / sparse_infill_line_width",
        "按 calc_vlh_thin_layer_widths(mat, H) 钳位 (0.12mm 高粘: 外 0.38 / 内 0.36 mm)",
        "薄层宽扁比上限兼顾平焊颈 η_weld>=65% 与喷嘴最小稳态宽",
        true,
    ),
    (
        "SCARF-VLH-01",
        "seam_slope_inner_walls / seam_slope_start_height",
        "薄层高粘 LCR 设 seam_slope_inner_walls='0', 起坡按 h0>=24μm(CF)/20μm(纯料) 换算",
        "短纤直径清隙与不可见内墙防微米刨削",
        true,
    ),
    (
        "SCARF-CF-01",
        "seam_slope_start_height / filament_scarf_height",
        "CF 料全继承链 (LCR→part→object→filament/ps) 均须 h_start = pct * H >= 24 μm (0.20mm 设 >=15%, 0.12mm 设 >=20%)",
        "全层高短纤微清隙与哑光表面防喷嘴平底二次热熨烫亮斑",
        true,
    ),
    (
        "OHC-05",
        "enable_overhang_speed / overhang_2_4_speed",
        "含 >=50 mm² 的 30°..60° 悬垂面时须开启 enable_overhang_speed='1' 且 overhang_2_4_speed <= 25 mm/s (推荐 22..25 mm/s 兼顾 owQ<=2.15x)",
        "短悬垂弧冷却驻留与防光泽断层 owQ 耦合安全窗",
        true,
    ),
    (
        "AST-07",
        "retraction_minimum_travel / retract_lift_above",
        "高粘附料设 retraction_minimum_travel ∈ [0.80, 3.0] mm (高粘附料须 <= 0.80 mm 以满足 NOZ-02e, 即锁定 0.80 mm) 且 retract_lift_above <= 0.40 mm (推荐 0.0 mm 全高启用 Z-hop)",
        "相邻壁距 (>0.5mm) 防高频擦嘴震荡 × 细槽防未抬升跨外墙耦合窗 + 全高 Z-hop 零盲区",
        true,
    ),
    (
        "VLH-BUF-01",
        "layer_config_ranges min_z",
        "首层 k_first>1.005 时薄层起点移至 Z >= H_1 + 2*H_nom (0.60 mm)",
        "首层压实正余量需 2 层常规层高缓冲吸收",
        true,
    ),
    (
        "BRG-DWELL-01",
        "internal_solid_infill_speed (桥后第 +3 层及以上)",
        "桥层/+1/+2 保持 10 mm/s, 第 +3 层起按 calc_post_bridge_dwell_recovery_speed 提速至 25..40 mm/s",
        "一维导热穿透 δ_T/H = sqrt(α*D_flat/v)/H <= 0.36",
        true,
    ),
    (
        "BRG-DWELL-02",
        "桥接封顶区间拆分与 internal_solid_infill_speed",
        "将桥接净层 (10 mm/s, <=1.5*H) 与桥后封顶实心层拆开并提速至 >=25..35 mm/s, 控制单层慢速挤出耗时 <=180s (纯料)/240s (CF)",
        "单层超长低速驻留热积聚导致焦黑滴胶与软化刮擦",
        true,
    ),
    (
        "DRY-PROV-01",
        "filament_dry_records",
        "强吸湿耗材 (>=18h@65–70°C) 重烘密封并运行 m3f record --dry 登记",
        "Fick-Arrhenius 吸湿动力学保守 23°C/60%RH 基准防湿料汽爆与拉丝",
        false,
    ),
    (
        "CAL-CONSIST-01",
        "docs/print_readiness.json ↔ filament_flow_ratio / pressure_advance",
        "修正矛盾账本标记或重标定 Flow/PA 后用 m3f record --calibration 回填, 未实测生产轨流量不得 >0.96",
        "反脏账本假绿与跨载体流量/压力提前一致性约束",
        false,
    ),
    (
        "PA-02",
        "filament_start_gcode (M900 K)",
        "开启 enable_pressure_advance=1 时在 filament_start_gcode 显式写入 M900 K<val> L1000 M10 并同步双载体",
        "防止切片静默漏发 PA 指令致拐角鼓包/内腔拉丝",
        true,
    ),
    (
        "AST-09",
        "filament_deretraction_speed / filament_wipe / filament_wipe_distance / filament_retract_before_wipe / filament_retraction_length",
        "显式设定 deretraction_speed <= retraction_speed (禁 'nil'); 高粘纯料设 wipe='1', wipe_distance>=1.2mm, retract_before_wipe ∈ [75%, 85%], retraction_length>=1.0mm",
        "防复挤过快泵瘤与残压拉丝 (兼容 SC-08 <=85%)",
        true,
    ),
    (
        "AST-10",
        "wall_loops / detect_narrow_internal_solid_infill / 几何壁厚",
        "降低窄筋区 wall_loops 或优化凹槽壁厚, 消除大量未擦拭微岛回抽 (>300/件且 >25%)",
        "未擦拭微岛回抽爆炸诱发蛛网粗丝与瘤粒",
        true,
    ),
    (
        "AST-11",
        "max_travel_detour_distance / 回抽与擦拭策略",
        "收敛 max_travel_detour_distance 至 20..25 mm 并消除窄筋碎岛, 控制连续空移折线 <=80 mm",
        "超长串联绕行空移导致热端持续流涎滴胶",
        true,
    ),
    (
        "SCARF-STICKY-02",
        "seam_slope_start_height / filament_scarf_height",
        "高粘纯料全继承链满足 h_start = pct * H >= 24 μm (0.20mm 设 >=15%, 0.12mm 设 >=20%)",
        "高粘熔体薄层斜接缝最小清隙防二次热熨烫刮毛",
        true,
    ),
    (
        "SC-14",
        "seam_position / rot_z_deg / overhang_fan_threshold / 速度平滑",
        "将接缝迁至平滑直筒光面并避免悬垂孔口中途变速 (>1.8x) 或风扇阶跃 (>=30%)",
        "斜接缝段内速度/冷却阶跃诱发局部压力冲击与撕裂刮痕",
        true,
    ),
    (
        "VLH-CHURN-01",
        "layer_config_ranges (VLH 平滑带合并)",
        "合并 <=5 mm Z 窗内高频往返震荡的层高区间 (切换 <6 次或保持单调过渡)",
        "短距非单调层高往返震荡导致熔腔压力失稳与横纹",
        true,
    ),
    (
        "VLH-CF-MIN-01",
        "layer_height",
        "纤维增强料 H >= 0.25*D_n (0.10 mm @ 0.40); 纯聚合物 H >= 0.15*D_n (0.06 mm)",
        "短纤团聚卡滞与超薄挤压极限",
        true,
    ),
    (
        "VLH-STEP-01",
        "layer_config_ranges layer_height 过渡段",
        "在相邻层高比 > 2.0x 处插入中间过渡层高 (如 0.20 -> 0.12 -> 0.08 mm)",
        "消除体积流与粗糙度断崖阶跃",
        true,
    ),
    (
        "BYOBJ-01",
        "print_sequence / 对象排布间距",
        "切回 'by layer' 或拉开对象中心距 >= extruder_clearance_radius + 5 mm",
        "喷头护罩与 X 龙门 3D 物理防撞包络",
        true,
    ),
    (
        "BYOBJ-02",
        "print_sequence / enable_prime_tower / 打印顺序",
        "逐件打印禁开擦料塔, 且高件不得高于 extruder_clearance_height_to_rod 排在低件前",
        "龙门净高防扫撞已打件",
        true,
    ),
    (
        "PLW-01",
        "top_shell_layers / top_shell_thickness / sparse_infill_density",
        "按 solve_pillowing_top_shell_budget 同步提升顶壳层数/厚度或提高稀疏填充密度",
        "稀疏胞元跨距桥接挠度与枕头效应防塌方程",
        true,
    ),
    (
        "MMU-01",
        "同盘耗材槽材质组合",
        "拆分不兼容高分子(如 PLA+PETG/ABS)至独立盘, 或仅将异质料用于专用支撑界面并隔离仓温",
        "热降解温度窗与高分子界面零粘合约束",
        false,
    ),
    (
        "MMU-02",
        "flush_volumes_matrix",
        "异质高分子冲洗量 >= 500 mm³, 同族跨色 >= 200 mm³",
        "防换料交叉污染致层间脆断",
        true,
    ),
    (
        "MMU-03",
        "enable_prime_tower / prime_tower_width",
        "增大 prime_tower_width 使高宽比 H/W <= 5.0 (且 >= 20 mm)",
        "防高瘦废料塔打印中倾覆撞件",
        true,
    ),
    (
        "SUP-01",
        "support_top_z_distance",
        "同料支撑设为 [0.75H, 1.35H] (0.20mm -> 0.16..0.24 mm); 异质专用界面料设 0.0 mm",
        "防支撑焊死不可拆或过远塌面",
        true,
    ),
    (
        "SUP-02",
        "support_interface_top_layers / support_interface_spacing",
        "设 support_interface_top_layers >= 2 且 support_interface_spacing <= 0.25 mm",
        "保证支撑接触面平整度",
        true,
    ),
    (
        "SUP-03",
        "independent_support_layer_height",
        "设 independent_support_layer_height='0'",
        "消除支撑与本体 Z 错层刮擦",
        true,
    ),
    (
        "ARC-01",
        "min_bead_width / min_feature_size / wall_transition_angle",
        "CF 料 min_bead_width >= 65%, 纯料 >= 60%; min_feature_size ∈ [10%, 50%]",
        "Arachne 细壁防纤维架桥断丝与欠挤断丝",
        true,
    ),
    (
        "ARC-02",
        "ensure_vertical_shell_thickness",
        "斜面网格保持开启 ensure_vertical_shell_thickness 防露洞; 薄层高粘避免 ensure_all 碎料",
        "斜面垂直壳厚守恒与防碎实心积料",
        true,
    ),
    (
        "TML-01",
        "timelapse_type",
        "高粘附料无擦料塔时改 timelapse_type='traditional' (禁 'smooth')",
        "消除每层停靠流涎与热冷却断层",
        true,
    ),
    (
        "HULL-01",
        "wall_sequence / 层耗时平滑 / 内部倒角",
        "对实心↔稀疏突变层启用渐变缓冲或增加内倒角, 降低层间收缩阶跃",
        "Benchy 船体线热收缩与层耗时阶跃方程",
        false,
    ),
    (
        "EFC-01",
        "elefant_foot_compensation / precise_outer_wall",
        "有 CAD 底倒角或底孔时锁 0.0 mm; 外部 90° 直底设 0.10..0.20 mm",
        "首层压扁外扩与内凹孔防抽弦耦合",
        true,
    ),
    (
        "STR-03b",
        "infill_combination / infill_anchor_max",
        "设 infill_combination='0', infill_anchor_max <= 15 mm (或 <= 400%)",
        "防跨层填充击穿 0.75*D_n 与墙交界堆料",
        true,
    ),
    (
        "SMF-01",
        "seam_gap / small_area_infill_flow_compensation",
        "非斜接缝 seam_gap 锁 [0%, 20%], 小面积实心开启流量补偿防起瘤",
        "端头压力泄放与小折返过挤抑制",
        true,
    ),
    (
        "VFA-01",
        "outer_wall_speed",
        "避开 CoreXY 2GT 低频步进共振带 [45, 55] mm/s (微调至 <=42 或 >=58 mm/s 且不超材料上限)",
        "2GT 齿距步进谐波共振避让",
        true,
    ),
    (
        "PA-01",
        "filament_pressure_advance (M900 K)",
        "按材料刚性校准 PA: 刚性直驱 [0.008, 0.060], 弹性体 [0.040, 0.160]",
        "喷嘴压力提前滞后动力学窗",
        true,
    ),
    (
        "WRP-05",
        "brim_type / draft_shield",
        "长条尖角大底件配 brim_ears/outer_only; 半封闭高缩料启 draft_shield",
        "Suhir 端部剥离应力与对流热冲击抑制",
        true,
    ),
    (
        "BSP-01",
        "bottom_surface_pattern",
        "全局锁 'monotonic'; 仅 Rust -Z 拓扑合格的窄底环在 <object> 级启用同心圆",
        "首层热收缩对称性与床面粘附面积",
        true,
    ),
    (
        "BSP-02",
        "process_settings_1.config bottom_surface_pattern",
        "同步 project_settings 与 process_settings_1 的 bottom_surface_pattern, 删去 <part>/LCR 覆写",
        "双载体零漂移一致性",
        true,
    ),
    (
        "BSP-03",
        "bottom_surface_pattern (object level)",
        "贴床窄圆环/开口C环对象在 <object> 级设置 bottom_surface_pattern='concentric', 消除直线折返 U 弯缝隙",
        "窄环首层连续弧线无折返无缝融合",
        true,
    ),
    (
        "TSP-03",
        "top_surface_pattern (object level)",
        "窄圆环/开口C环对象在 <object> 级设置 top_surface_pattern='concentric', 消除顶面斜线锯齿与微缝",
        "窄弧面顶层连续同心弧线零锯齿",
        true,
    ),
    (
        "TSP-04",
        "top_one_wall_type (object level)",
        "多墙窄环/开口C环对象在 <object> 级同步设置 top_one_wall_type='not apply' + top_surface_pattern='concentric'",
        "顶底同心多墙连贯性与环向抗拉一致度",
        true,
    ),
    (
        "TSP-05",
        "wall_loops (object level)",
        "存在双头/偏心螺纹或临界合拢窄缝的同心环肩对象, 按建议值提高对象级 wall_loops 彻底吞没月牙细缝与多余起停",
        "消除临界壁厚残留的弯月形顶面补丁与收尖空隙",
        true,
    ),
    (
        "SRF-GC-01",
        "infill_direction / top_surface_line_width (or top_surface_pattern when TSP-01 allows)",
        "仅当 TSP-01 放行 concentric 时在 <object> 级设 top_surface_pattern='concentric' + top_one_wall_type='not apply'; 对 M1_MONOTONIC_REQUIRED 对象严禁强改 concentric, 改调 infill_direction (如 90°)、top_surface_line_width (如 0.44 mm) 或顶面层高",
        "消除短距急折返锯齿且保持 TSP-01 拓扑合规",
        true,
    ),
    (
        "OHC-GC-01",
        "overhang_fan_threshold / overhang_fan_speed",
        "排查高频悬垂/锯齿特征引发的单层风扇 PWM 狂抖, 适当提高悬垂冷却阈值或平滑几何细分",
        "风扇转速热惯性边界防单层高频振荡",
        false,
    ),
    (
        "ENUM-01",
        "plates_inventory / model_settings.config",
        "确保 3MF 内每一盘的每一个实体对象均映射到显式 <plate>、含有效世界网格并 100% 通过全部静态规则域穷举扫描",
        "全盘全对象全规则域 100% 确定性零漏检覆盖",
        true,
    ),
    (
        "ENUM-02",
        "3D/3dmodel.model / model_settings.config / layer_config_ranges.xml",
        "修复 <build><item>、model_settings <object>/<plate>、世界/底面网格与 layer_config_ranges.xml 的 1-to-1 双射绑定并消除重复 LCR object id",
        "3MF 四载体全对象双射完整性闭环",
        true,
    ),
    (
        "ENUM-GC-01",
        "Stage-2 G-code (; OBJECT_ID: / unique label id)",
        "确认实切 G-code 逐对象覆盖当前盘全部非修改器实体对象, 不得发生切片静默丢件或漏审",
        "实切 G-code 全对象 100% 覆盖校验",
        true,
    ),
    (
        "AST-08",
        "filament_z_hop_types (Slope Lift)",
        "高粘附/碳纤耗材将 filament_z_hop_types 设为 'Slope Lift' (避免 Spiral Lift 螺旋抬刀甩出外壁到空中拉出硬胡须与积料坨)",
        "外墙抬刀轨迹包络内收防拉丝积料约束",
        true,
    ),
    (
        "HSI-02",
        "CAD 螺丝底孔直径 (pilot_hole_d_mm)",
        "禁止螺丝直接自攻塑料: 将盲端螺丝孔改为实库热熔螺母标准底孔 (如 M3*4*4 -> Ø3.60 mm, M2*3*3.5 -> Ø3.15 mm) 并优先反向反拉",
        "热熔螺母零自攻底孔直径与配合公差准则",
        false,
    ),
    (
        "HSI-03",
        "CAD 热熔孔深/底背厚/反拉过孔台阶",
        "保证盲孔深度 >= L_insert + 0.40 mm 熔料退让槽且背厚 >= min_blind_backing_mm, 双侧通达位优先反向反拉过孔",
        "热熔压入防顶底顶穿与反拉防拔出几何准则",
        false,
    ),
    (
        "HSI-04",
        "CAD 热熔螺柱外径 (36 方位最小径向壁厚)",
        "增大热熔螺柱外径至 pilot_hole_d + 2*min_radial_wall_mm (如 M3*4*4 >= Ø7.80 mm), 防热压涨裂爆柱",
        "热熔铜套滚花径向胀应力包覆壁厚准则",
        false,
    ),
    (
        "HSI-05",
        "wall_loops (object / part / LCR)",
        "热熔螺母所在对象及 Z 区间保持 wall_loops >= 3 (建议 >= 4), 确保铜套滚花熔入实心壁而非稀疏空腔",
        "热熔螺母实心壁环向咬合抗拉准则",
        true,
    ),
    (
        "HSI-06",
        "Metadata/hardware_kit_fasteners.config (mode)",
        "严禁 mode='self_tapping' 塑料自攻设计, 改为 mode='heatset' + 实库滚花黄铜热熔螺母",
        "热熔螺母零自攻铁律",
        false,
    ),
    (
        "BTM-GAP-01",
        "initial_layer_flow_ratio / filament_flow_ratio",
        "保证等效底面流量 f_cal*k_1 >= 1.015 (CF) / 1.005 (纯料) 且不越防铲上限, 并做 S7 巡航流量校准卡",
        "首层圆角矩形底尖隙全湿润闭合方程",
        true,
    ),
    (
        "BTM-GAP-02",
        "initial_layer_infill_speed",
        "将 initial_layer_infill_speed 降至 <= 1.40*initial_layer_speed (建议 30~35 mm/s), 防 PA 短程折返欠挤留缝",
        "压力提前短行程加减速欠压抑制",
        true,
    ),
    (
        "VLH-SMOOTH-01",
        "layer_config_ranges.xml (layer_height curve)",
        "运行 `m3f solve vlh-smooth` 插入余弦平滑过渡层高 (如 0.20->0.18->0.16->0.14->0.12 mm), 相邻跳变比 <= 1.28x 且 |ΔH| <= 0.040 mm",
        "变层高流率与表面光泽连续性平滑方程",
        true,
    ),
    (
        "VLH-SMOOTH-02",
        "layer_config_ranges.xml (outer_wall_speed / outer_wall_line_width)",
        "在变层高过渡区间同步平滑外墙速度 (|ΔV| <= 16 mm/s) 与线宽 (|ΔW| <= 0.050 mm), 消除色带与刮料",
        "喷嘴背压与外墙光泽连续过渡约束",
        true,
    ),
    (
        "VLH-SMOOTH-03",
        "G-code 变层高曲线平滑度",
        "平滑 3MF 变层高曲线区间或 Bambu Studio 变层高平滑半径, 消除相邻实切层高陡崖跳变",
        "实切层高连续性闭环验证",
        true,
    ),
    (
        "SC-11",
        "filament_scarf_gap / seam_slope_gap",
        "碳纤料低流量 (<=0.98) 下将斜接缝间隙收紧至 8%~10% (<=12%), 消除斜接端头水平微缝",
        "碳纤低离模膨胀下斜接缝端面熔合方程",
        true,
    ),
    (
        "SC-12",
        "seam_slope_steps (thin VLH band)",
        "碳纤全层高降低 seam_slope_steps (如 0.16 mm <= 15 步, 0.12 mm <= 11 步) 使单步抬升 Δz >= 7.5 μm 且 ΔL >= 0.95 mm",
        "碳纤直径相对斜坡步进清隙防刨约束",
        true,
    ),
    (
        "SC-13",
        "seam_slope_inner_walls / seam_slope_steps",
        "高粘附/CF 盘实切 inner_wall_scarf_len_m <= 0.50 m 且 <= 2.0%，outer_scarf_median_step_mm >= 0.95 mm",
        "实切内墙零刨削与外墙防碎步验收",
        true,
    ),
    (
        "SCARF-STICKY-IW-01",
        "seam_slope_inner_walls",
        "高粘附材料 (PETG/PETG-CF/PETG-GF/TPU) 全层高设为 seam_slope_inner_walls='0'",
        "高粘料内墙斜接缝碳纤刨削堆料根治",
        true,
    ),
    (
        "VLH-ZMAX-01",
        "layer_config_ranges.xml (max_z / span)",
        "所有 LCR max_z <= 对象床高 z_max + 0.15 mm，非锁定段厚度 >= 1.8 * H",
        "防止世界坐标误传顶缘反向拉粗与亚层薄片",
        true,
    ),
    (
        "VLH-LHP-01",
        "Metadata/layer_heights_profile.txt + layer_config_ranges.xml",
        "高粘附对象默认使用 CoupledLcrOnly；若含 layer_heights_profile.txt 必须配齐同步钳位线宽/速度的 LCR 包络",
        "防止切片器变层高样条绕过工艺包络",
        true,
    ),
    (
        "VLH-W-GC-01",
        "wall_distribution_count / detect_narrow_internal_solid_infill",
        "高粘附薄层对象设 wall_distribution_count=1 且 detect_narrow_internal_solid_infill=0，压低实切 W/H>4.0 至 <= 0.05 m",
        "防止 Arachne 与窄实心绕过 VLH-W-01 吹爆线宽",
        true,
    ),
    (
        "WALL-PACK-01",
        "wall_distribution_count / detect_narrow_internal_solid_infill",
        "高粘附薄层 VLH 对象设为 wall_distribution_count='1' 且 detect_narrow_internal_solid_infill='0'",
        "抑制薄层多圈联合膨胀与窄实心超宽挤出",
        true,
    ),
    (
        "OHC-06",
        "overhang_1_4_speed / no_slow_down_for_cooling_on_outwalls",
        "高粘附大悬垂 (>30°>=100 mm²) 设 overhang_1_4_speed<=40 (建议 35) 且关闭所在槽 no_slow_down_for_cooling_on_outwalls",
        "大悬垂件外墙冷却降速与防卷边耦合",
        true,
    ),
    (
        "NOZ-02e",
        "retract_lift_above / retraction_minimum_travel",
        "高粘附全槽设 retract_lift_above <= 0.40 mm 且 retraction_minimum_travel <= 0.80 mm",
        "消除低空及短距空移跳过回抽与 Z-hop 擦刮粘料",
        true,
    ),
    (
        "NOZ-05",
        "inner_wall_speed / wall_loops / wipe",
        "过夜长耗时盘 (>=6h 或 >=500层) 控 inner_wall_q_p95 <= 0.80*MVS、q>0.82*MVS <= 2%、wipe_per_layer_p95 <= 20",
        "过夜累积剪切热负荷与频繁回抽擦嘴风险控制",
        true,
    ),
    (
        "IRN-01",
        "top_surface_pattern / fuzzy_skin",
        "开启熨烫的对象必须锁 top_surface_pattern='monotonic' 且关闭 fuzzy_skin",
        "单向等距微沟槽与平底熨压兼容",
        true,
    ),
    (
        "IRN-02",
        "ironing_speed / ironing_spacing / ironing_inset / ironing_flow",
        "锁 speed∈[30,50], spacing∈[0.12,0.20], inset∈[0.18,0.25], flow∈[8%,18%]",
        "熨烫平底热滞留与微沟槽填补方程",
        true,
    ),
    (
        "IRN-04",
        "process_settings_1.config ironing_type",
        "同步 project_settings 与 process_settings_1 的 ironing_type 并消除重复 LCR object",
        "双载体零漂移一致性",
        true,
    ),
    (
        "AST-01",
        "retraction_length / retract_when_changing_layer / wipe",
        "开启换层回抽、擦料 wipe='1' 并按材料窗口标定 retraction_length, 禁止关闭长空移回抽",
        "热熔丝拉丝与挂珠抑制物理窗口",
        true,
    ),
    (
        "BRG-FLOW",
        "bridge_flow",
        "将 bridge_flow 锁入窄锁丝安全窗 (PETG-CF 0.90~0.95 / PLA 0.95~1.00), 严禁过挤拖垂",
        "悬空桥接拉伸张力与截面积守恒方程",
        true,
    ),
    (
        "BRG-SPEED",
        "bridge_speed",
        "锁 bridge_speed <= 15 mm/s (推荐 10 mm/s) 并冻结封印层提速",
        "悬空丝散热定型时间与下垂挠度耦合约束",
        true,
    ),
    (
        "BRG-THICK",
        "thick_bridges",
        "关闭 thick_bridges='0', 使用受控窄锁丝多层桥接封印",
        "厚桥过度挤出易触头挂料并破坏尺寸精度",
        true,
    ),
    (
        "BRG-THIN-LAYER",
        "layer_config_ranges.xml (bridge layer_height)",
        "桥接层与后继 2 层封印带禁止落入超薄层高 (< 0.14 mm), 防止薄桥断裂与刮头",
        "悬空桥丝宽高比与冷芯断裂极限",
        true,
    ),
    (
        "CHAMBER-01",
        "enclosure_state / chamber_temperatures",
        "按耗材玻璃化与收缩特性配置封箱/外排/腔温目标, 低 Tg 料禁高温闷仓蠕变",
        "仓温热蠕变与高收缩翘曲热管理窗口",
        false,
    ),
    (
        "CHD-01",
        "inner_outer_wall_order / overhang_speed / initial_layer_speed",
        "内凹圆孔区保持 inner-outer 墙序并降低圆弧切向速度至抽弦安全裕度 SF >= 1.5",
        "内凹圆弧熔丝环向拉应力防抽弦方程",
        true,
    ),
    (
        "CUSTOM-TDS-01",
        "print_readiness.json (custom_tds)",
        "补齐自定义耗材 TDS 喷嘴/热床/HDT/MVS 参数或改用官方预置卡",
        "未知热物性耗材 fail-closed 禁盲打",
        false,
    ),
    (
        "CUSTOM-TDS-02",
        "filament_max_volumetric_speed",
        "将 MVS 降至自定义 TDS 申报上限以内并执行 Flow/PA 实测校准",
        "高流速欠熔与挤出机打滑保护",
        true,
    ),
    (
        "DIM-01",
        "layer_height / filament_shrink_xy",
        "精密配合或螺纹特征收紧层高并启用材料实测 XY 收缩补偿",
        "尺寸公差堆栈与台阶误差控制",
        true,
    ),
    (
        "DLM-01",
        "CAD 台阶圆角 / 跨距 / wall_loops",
        "在突变台阶根部增加过渡圆角 R >= 0.8 mm 或缩短悬臂跨距, 同步提高层间温度与减少冷却",
        "热弹层间剥离应力集中 Kt 抑制方程",
        false,
    ),
    (
        "HDT-01",
        "material_selection / service_temp_c",
        "所选材料官方 HDT 低于服役温度, 请切换更高耐温材料 (如 PETG-CF / ABS / ASA / PA-CF)",
        "热变形温度安全裕度防服役软化",
        false,
    ),
    (
        "ILA-01",
        "nozzle_temp / fan_max_speed / volumetric_flow",
        "提高熔体出口温度、压低常规层风扇并钳位流速以消除 Graetz 冷芯, 保证自然出仓愈合比 Dh 达标",
        "Graetz–Hausen 冷芯温降与 Wool–O'Connor 界面愈合方程",
        true,
    ),
    (
        "IRN-03",
        "ironing_type / material_id",
        "短纤增强 (CF) 或窄薄特征严禁开启熨烫, 请置 ironing_type='no ironing'",
        "纤维磨蚀与局部过热重熔塌陷保护",
        true,
    ),
    (
        "LAY-01",
        "model_settings.config (plater coordinates)",
        "按 compute_bambu_plate_centers 网格公式重排各盘坐标, 避开 bed_exclude_area 与左风道冲刷区",
        "热床越界、碰撞与非对称风场保护",
        true,
    ),
    (
        "MLT-01",
        "slow_down_layer_time",
        "提高 slow_down_layer_time 以保证小截面积热充分散热, 防层间塌陷融化",
        "最小层时间热积聚控制",
        true,
    ),
    (
        "OHC-01",
        "overhang_fan_speed / overhang_fan_threshold / overhang_speed",
        "按悬垂瞬态冷却耦合预算锁风扇与分段降速, 开启 detect_overhang_wall='1'",
        "悬垂凝固时间与热翘曲耦合方程",
        true,
    ),
    (
        "PRV-01",
        "Metadata/hardware_kit_provenance.json",
        "重新由确定性构建流水线生成 3MF 与溯源指纹, 严禁 GUI 脏回存绕过门禁",
        "产物与参数真源 SHA-256 防篡改锁定",
        true,
    ),
    (
        "RPL-01",
        "initial_layer_flow_ratio / initial_layer_speed",
        "按闭式首层流量方程调整首层流量与速度, 消除首层挤压波浪纹与过挤铲料",
        "首层圆角矩形间隙湿润与溢料抑制",
        true,
    ),
    (
        "SC-01",
        "seam_slope_type / seam_slope_start_height / seam_slope_steps / scarf_joint_flow_ratio",
        "按 120° 决策树与四方程闭式推导重设斜接缝斜率、步长、起始层与流量, 保持多载体一致",
        "隐形斜接缝接缝熔合与外壁平顺约束",
        true,
    ),
    (
        "SPD-01",
        "outer_wall_speed / outer_wall_accel / internal_mvs_ratio",
        "将外墙速度/加速度与内部流速钳位至 SafeSpeedBudget 安全包络以内",
        "质量一等公民无振纹安全提速边界",
        true,
    ),
    (
        "SRF-01",
        "top_surface_flow_ratio / top_surface_speed",
        "收紧顶面有效流量与速度, 消除过挤拖痕与表面粗糙度劣化",
        "顶面平滑光泽与零刮痕预算",
        true,
    ),
    (
        "STR-01",
        "wall_loops / sparse_infill_pattern / top_shell_layers",
        "满足最小壁厚圈数、禁用交叉填充 (改 gyroid/alignedrectilinear/cubic) 并保顶底实心壳厚",
        "结构承载刚度与防撞刀强度基线",
        true,
    ),
    (
        "STR-07",
        "CAD 网格拓扑 (watertight / normals / floating shells)",
        "在源 CAD/msh repair 修复非流形边、翻转法向、退化面或悬空浮岛壳体后重新导出",
        "双零流形与正体积拓扑有效性门禁",
        false,
    ),
    (
        "TIP-01",
        "brim_type / outer_wall_accel / travel_accel",
        "高瘦件 (H/D_eq > 4.5) 降低加速度或显式启用外裙边/底托支撑面积",
        "倾覆力矩与热床粘附稳态安全系数",
        true,
    ),
    (
        "TSP-01",
        "top_surface_pattern / top_one_wall_type",
        "仅 R1 窄圆环与合格 R1+D1 轴对称杯盖用对象级 concentric, 宽面/矩形/熨烫件锁 monotonic",
        "顶面环向增强与短折返铲料抑制决策树",
        true,
    ),
    (
        "BSP-01",
        "bottom_surface_pattern",
        "悬空底与宽底锁 monotonic, 仅纯贴床窄圆环 B-R1 可用对象级 concentric",
        "底面防悬空剥离与圆心料豆抑制决策树",
        true,
    ),
    (
        "VLH-OWQ-01",
        "layer_config_ranges.xml (outer_wall_speed)",
        "按层高比例降低薄层外墙速度, 抑制外墙流速突跃造成的亮度色带",
        "外墙体积流率连续性与表面光泽一致性",
        true,
    ),
    (
        "WRP-01",
        "bed_temperature / aux_fan / enclosure / CAD bottom chamfer",
        "关闭首层与主体辅助冷风、保热床恒温与封箱, 大跨距高收缩件增加底面破棱倒角或减小底面积",
        "热收缩应力与热床剥离临界判据",
        false,
    ),
    (
        "GUI-SLOT",
        "Metadata/project_settings.config (filament_settings_id)",
        "使用短预设名与标准系统基类继承, 确保 Bambu Studio GUI 开箱即识别对应耗材槽",
        "双端 GUI 槽位解析一致性",
        true,
    ),
    (
        "STK-CATALOG",
        "filament_stock_key / FILAMENT_STOCK_CATALOG",
        "正式交付包仅允许选用实库 5 卷已入库耗材 (PETG-CF / Polymaker PETG)",
        "仓内实库耗材零越权约束",
        false,
    ),
    (
        "ROUNDTRIP",
        "Metadata/project_settings.config",
        "消除被 Bambu Studio CLI 静默丢弃或替换的废弃/非法键名, 确保配置往返 0/0",
        "切片器配置保真度闭环",
        true,
    ),
    (
        "MESH",
        "3D/Objects/*.model",
        "修复 3MF 内嵌网格开放边、非流形边或负体积壳体后重打包",
        "3MF 网格拓扑完好性门禁",
        false,
    ),
    (
        "ZIP",
        "3MF ZIP archive",
        "经 `m3f build` 重新生成符合 Core 1.3 与解压上限的安全 ZIP 归档",
        "归档完整性与防解压炸弹门禁",
        true,
    ),
    (
        "OPC",
        "_rels/.rels / [Content_Types].xml",
        "修复悬空关系引用与缺失 Content_Types MIME 声明",
        "OPC 3MF 双端互通契约",
        true,
    ),
];

pub fn build_fix_actions(failures: &[String], warnings: &[String]) -> Vec<FixAction> {
    let re = gate_re();
    let mut actions = Vec::new();
    let mut seen: BTreeSet<(String, String, String)> = BTreeSet::new();

    let mut emit = |msg: &str, severity: &str| {
        let carrier = infer_carrier(msg);
        for caps in re.captures_iter(msg) {
            let Some(m) = caps.get(1) else {
                continue;
            };
            let gid = m.as_str();
            let matched = FIX_RULES
                .iter()
                .find(|r| r.0 == gid)
                .or_else(|| FIX_RULES.iter().find(|r| gid.starts_with(r.0)));
            let Some(&(rule_gid, param, rec, basis, auto_ok)) = matched else {
                continue;
            };
            let dedup = (rule_gid.to_string(), carrier.to_string(), param.to_string());
            if !seen.insert(dedup) {
                continue;
            }
            let (fb_kind, cad_act) = classify_feedback(rule_gid, auto_ok);
            actions.push(FixAction {
                gate_id: rule_gid.to_string(),
                carrier: carrier.to_string(),
                parameter: param.to_string(),
                recommended_value: rec.to_string(),
                physics_basis: basis.to_string(),
                severity: severity.to_string(),
                auto_applicable: auto_ok,
                feedback_kind: fb_kind.to_string(),
                cad_action: cad_act.map(str::to_string),
                target_scope: infer_target_scope(msg),
            });
        }
    };

    for f in failures {
        emit(f, "error");
    }
    for w in warnings {
        emit(w, "warning");
    }
    actions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fix_actions_extract_multiple_gates_classify_geometry_and_scope() {
        let fails = vec![
            "盘 2 object_id=7 HSI-04 热熔柱壁厚不足且 DLM-01 z=1.2..3.6 台阶应力集中".to_string(),
            "VLH-SMOOTH-01 跳变超限".to_string(),
            "HSI-01 缺少声明".to_string(),
        ];
        let acts = build_fix_actions(&fails, &[]);
        assert_eq!(acts.len(), 4);
        let hsi04 = acts.iter().find(|a| a.gate_id == "HSI-04").unwrap();
        assert_eq!(hsi04.feedback_kind, "geometry_feedback");
        assert_eq!(
            hsi04.cad_action.as_deref(),
            Some("increase_boss_outer_diameter_mm")
        );
        assert_eq!(
            hsi04.target_scope.as_deref(),
            Some("plate=2,object_id=7,z=1.2..3.6")
        );
        let dlm01 = acts.iter().find(|a| a.gate_id == "DLM-01").unwrap();
        assert_eq!(dlm01.feedback_kind, "geometry_feedback");
        let vlh = acts.iter().find(|a| a.gate_id == "VLH-SMOOTH-01").unwrap();
        assert!(vlh.recommended_value.contains("0.040"));
        assert_eq!(vlh.feedback_kind, "process_override");
        let hsi01_count = FIX_RULES.iter().filter(|r| r.0 == "HSI-01").count();
        assert_eq!(hsi01_count, 1, "HSI-01 must not be duplicated in FIX_RULES");
    }
}
