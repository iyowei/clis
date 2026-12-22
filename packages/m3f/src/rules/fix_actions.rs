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
}

static GATE_RE: OnceLock<Regex> = OnceLock::new();

fn gate_re() -> &'static Regex {
    GATE_RE.get_or_init(|| {
        Regex::new(
            r"\b((?:BYOBJ|PLW|MMU|SUP|ARC|TML|HULL|EFC|SMF|VFA|PA|WRP|TIP|MLT|LAY|DIM|CFN|PRV|SPD|OHC|ILA|DLM|TSP|BSP|BTM|IRN|VLH|SCARF-VLH|SCARF-CF|BRG-DWELL|BRG|SC|STR|AST|RPL|SRF|CHD|CHAMBER|HDT|CUSTOM-TDS)(?:-[A-Za-z0-9]+)*)\b",
        )
        .expect("static gate regex is valid")
    })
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
        "高粘附料设 retraction_minimum_travel ∈ [1.0, 3.0] mm (推荐 1.0 mm 兼顾零未抬升跨外墙) 且 retract_lift_above <= 0.60 mm (推荐 0.0 mm 全高启用 Z-hop)",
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
        "贴床窄圆环对象在 <object> 级设置 bottom_surface_pattern='concentric', 消除直线折返 U 弯缝隙",
        "窄环首层连续弧线无折返无缝融合",
        true,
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
        "运行 `m3f solve vlh-smooth` 插入余弦平滑过渡层高 (如 0.20->0.18->0.16->0.14->0.12 mm), 相邻跳变比 <= 1.28x 且 |ΔH| <= 0.035 mm",
        "变层高流率与表面光泽连续性平滑方程",
        true,
    ),
    (
        "VLH-SMOOTH-02",
        "layer_config_ranges.xml (outer_wall_speed / outer_wall_line_width)",
        "在变层高过渡区间同步平滑外墙速度 (|ΔV| <= 16 mm/s) 与线宽 (|ΔW| <= 0.055 mm), 消除色带与刮料",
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
        "碳纤薄层降低 seam_slope_steps (如 0.12 mm 用 10 步) 使单步抬升 Δz >= 7.5 μm, 防止平底喷嘴刨碎碳纤颗粒",
        "碳纤直径相对斜坡步进清隙防刨约束",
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
];

pub fn build_fix_actions(failures: &[String], warnings: &[String]) -> Vec<FixAction> {
    let re = gate_re();
    let mut actions = Vec::new();
    let mut seen: BTreeSet<(String, String, String)> = BTreeSet::new();

    let mut emit = |msg: &str, severity: &str| {
        let Some(caps) = re.captures(msg) else {
            return;
        };
        let Some(m) = caps.get(1) else {
            return;
        };
        let gid = m.as_str();
        let matched = FIX_RULES
            .iter()
            .find(|r| r.0 == gid)
            .or_else(|| FIX_RULES.iter().find(|r| gid.starts_with(r.0)));
        let Some(&(rule_gid, param, rec, basis, auto_ok)) = matched else {
            return;
        };
        let carrier = infer_carrier(msg);
        let dedup = (rule_gid.to_string(), carrier.to_string(), param.to_string());
        if !seen.insert(dedup) {
            return;
        }
        actions.push(FixAction {
            gate_id: rule_gid.to_string(),
            carrier: carrier.to_string(),
            parameter: param.to_string(),
            recommended_value: rec.to_string(),
            physics_basis: basis.to_string(),
            severity: severity.to_string(),
            auto_applicable: auto_ok,
        });
    };

    for f in failures {
        emit(f, "error");
    }
    for w in warnings {
        emit(w, "warning");
    }
    actions
}
