//! Deterministic 80-column East-Asian bilingual help renderer (`zh` / `en`).
//!
//! Strictly satisfies `clis` cross-CLI contract rules:
//! - Header before 76-col divider has at most 2 non-empty lines
//! - Every line has East-Asian display width `<= 80`
//! - Zero soft-wrapped continuation lines (`^ {8,}\S`)
//! - Zero ANSI escapes under `NO_COLOR=1` / `TERM=dumb`
//! - Zero CJK characters under `--lang en`
//! - Includes `Exit Codes` / `退出码` section and explicitly documents `--json`

use crate::i18n::Lang;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const DIVIDER: &str =
    "────────────────────────────────────────────────────────────────────────────";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelpTopic {
    Root,
    Audit,
    Interop,
    Roundtrip,
    Receipt,
    Solve,
    Record,
    Materials,
    Doctor,
    Lang,
}

#[must_use]
pub fn render_help(topic: HelpTopic, lang: Lang) -> String {
    match (topic, lang) {
        (HelpTopic::Root, Lang::En) => format!(
            "\
m3f {VERSION}
Pure-Rust 3MF / FDM deterministic auditor, physics solver & preflight CLI
{DIVIDER}

Usage:
  m3f <command> [options]

Commands:
  audit <file.3mf>      Run Track 1/2 static & optional Stage-2 CLI audit
  interop <file.3mf>    Validate 3MF Core 1.3, OPC, XML & manifold integrity
  roundtrip <file.3mf>  Verify Bambu Studio CLI config roundtrip fidelity
  receipt verify ...    Verify a slice_audit.json receipt against a 3MF
  solve <solver>        Evaluate closed-form FDM thermal & rheology physics
  record [options]      Update drying, calibration & shop-floor ledger
  materials             List built-in material & build-plate physics specs
  doctor                Check pure-Rust status & Bambu Studio CLI readiness
  lang [zh|en|system]   Show or set display language preference

Global Options:
  --json                Emit deterministic machine-readable JSON output
  --lang <zh|en|system> Set output language (flag > M3F_LANG > CLIS_LANG)
  -j, --jobs <N>        Worker threads (0=auto, 1=serial byte-identical)
  -V, --version         Print version
  -h, --help            Print this help

Exit Codes:
  0  Audit passed / command succeeded (PASS_VERIFIED)
  1  Audit failed or invalid arguments
  2  Provisional pass pending calibration (PASS_PROVISIONAL_UNCALIBRATED)
  3  Missing physical prerequisites (NEEDS_PREREQUISITES)
  4  Bambu Studio CLI missing or slicing failed (SLICER_NOT_FOUND)
  130 Interrupted by SIGINT (CANCELLED)
"
        ),
        (HelpTopic::Root, Lang::Zh) => format!(
            "\
m3f {VERSION}
纯 Rust 3MF / FDM 确定性工程审计、物理闭式求解与打印前置体检 CLI
{DIVIDER}

用法:
  m3f <子命令> [选项]

子命令:
  audit <file.3mf>      执行轨道 1/2 静态体检与可选 Stage-2 真切审计
  interop <file.3mf>    校验 3MF Core 1.3、OPC、XML 与网格流形完整性
  roundtrip <file.3mf>  校验 Bambu Studio CLI 配置往返保真度
  receipt verify ...    校验 slice_audit.json 切片回执与 3MF 指纹
  solve <solver>        计算闭式 FDM 热力学、流变与层间焊合模型
  record [选项]         登记耗材烘干、流量/PA 校准与车间上下文账本
  materials             列出内置耗材物理参数、热床与实库耗材目录
  doctor                诊断纯 Rust 运行状态与 Bambu Studio CLI 就绪度
  lang [zh|en|system]   查看或设置显示语言偏好

全局选项:
  --json                输出确定性机器可读 JSON 信封
  --lang <zh|en|system> 指定输出语言 (旗标 > M3F_LANG > CLIS_LANG)
  -j, --jobs <N>        并行线程数 (0=自动, 1=串行逐字节一致)
  -V, --version         打印版本号
  -h, --help            打印本帮助信息

退出码:
  0   体检通过 / 命令执行成功 (PASS_VERIFIED)
  1   体检失败或参数错误
  2   未校准试打放行 (PASS_PROVISIONAL_UNCALIBRATED)
  3   缺少物理前置前提 (NEEDS_PREREQUISITES)
  4   缺少 Bambu Studio CLI 或真切失败 (SLICER_NOT_FOUND)
  130 收到 SIGINT 中断信号 (CANCELLED)
"
        ),
        (HelpTopic::Audit, Lang::En) => format!(
            "\
m3f audit {VERSION}
Run Track 1 production or Track 2 universal preflight 3MF audit
{DIVIDER}

Usage:
  m3f audit <file.3mf> [options]

Options:
  --track <mode>        universal (default) or production / repo_production
  --package <name>      Apply solidware package audit policy by name
  --profile <name>      draft|prototype|production|precision_cf|mechanical_fit
  --policy-json <path>  Load full BambuAuditPolicy override JSON
  --ambient-json <path> Load AmbientEnvironment override JSON
  --with-cli            Run Stage-2 Bambu Studio CLI G-code (alias --with-gcode)
  --roundtrip           Verify Bambu Studio CLI config roundtrip fidelity
  --plates <1,2>        Comma-separated 1-based plate IDs to slice
  --enclosure <state>   door_open_or_lid_vented|enclosed_exhaust_100|open_frame
  --intent <mode>       prototype_fit_test|functional_indoor|... (4 intents)
  --ironing-scenario    slide | seal | cosmetic_flat
  --allow-uncalibrated-trial  Allow provisional pass without calibration
  --context <path>      Print-readiness JSON ledger path
  --offline             Disable live weather probe (use 23C / 45% RH)
  --no-cache            Bypass SHA-256 Stage-2 slice cache
  --slicer-bin <path>   Explicit Bambu Studio CLI executable path
  --write-receipt <p>   Write slice_audit.json receipt (with --with-cli)
  -j, --jobs <N>        Parallel jobs (0=auto, 1=serial)
  --json                Emit JSON envelope
  --lang <zh|en|system> Set output language
  -h, --help            Print this help

Exit Codes:
  0  PASS / PASS_VERIFIED    1  FAIL / invalid args
  2  PASS_PROVISIONAL        3  NEEDS_PREREQUISITES
  4  SLICER_NOT_FOUND        130 CANCELLED
"
        ),
        (HelpTopic::Audit, Lang::Zh) => format!(
            "\
m3f audit {VERSION}
执行轨道 1 生产静态/真切审计或轨道 2 通用 3MF 前置体检
{DIVIDER}

用法:
  m3f audit <file.3mf> [选项]

选项:
  --track <mode>        universal (默认) 或 production / repo_production
  --package <name>      按包名加载 solidware 生产审计策略
  --profile <name>      draft|prototype|production|precision_cf|mechanical_fit
  --policy-json <path>  加载完整 BambuAuditPolicy JSON 覆写
  --ambient-json <path> 加载 AmbientEnvironment JSON 覆写
  --with-cli            启用 Stage-2 Bambu Studio CLI 真切 (别名 --with-gcode)
  --roundtrip           启用 Bambu Studio CLI 配置往返零替换校验
  --plates <1,2>        逗号分隔的 1 基盘号子集
  --enclosure <state>   机箱 (door_open_or_lid_vented/enclosed_exhaust_100)
  --intent <mode>       用途温区 (prototype_fit_test / functional_high_temp)
  --ironing-scenario    熨烫场景: slide | seal | cosmetic_flat
  --allow-uncalibrated-trial  允许未校准耗材走试打放行
  --context <path>      打印前置账本 JSON 路径
  --offline             禁用在线天气探测 (回退 23C / 45% RH)
  --no-cache            绕过 Stage-2 SHA-256 切片缓存
  --slicer-bin <path>   显式指定 Bambu Studio CLI 可执行路径
  --write-receipt <p>   写出 slice_audit.json 回执 (需配合 --with-cli)
  -j, --jobs <N>        并行线程数 (0=自动, 1=串行)
  --json                输出确定性 JSON 信封
  --lang <zh|en|system> 指定输出语言
  -h, --help            打印本帮助信息

退出码:
  0  通过 / PASS_VERIFIED   1  失败或参数错误
  2  试打放行               3  缺少前置前提
  4  缺少 Bambu Studio CLI  130 中断退出
"
        ),
        (HelpTopic::Interop, Lang::En) => format!(
            "\
m3f interop {VERSION}
Pure-Rust 3MF Core 1.3, Production, OPC & mesh manifold validator
{DIVIDER}

Usage:
  m3f interop <file.3mf> [options]

Options:
  --max-uncompressed-mb <N>  ZIP bomb total expansion limit (default 512)
  --json                     Emit JSON envelope
  --lang <zh|en|system>      Set output language
  -h, --help                 Print this help

Exit Codes:
  0  Interop checks passed
  1  Interop check failed or invalid arguments
  130 Interrupted by SIGINT
"
        ),
        (HelpTopic::Interop, Lang::Zh) => format!(
            "\
m3f interop {VERSION}
纯 Rust 3MF Core 1.3、Production 扩展、OPC 与网格流形严格校验器
{DIVIDER}

用法:
  m3f interop <file.3mf> [选项]

选项:
  --max-uncompressed-mb <N>  ZIP 炸弹总解压上限 MiB (默认 512)
  --json                     输出 JSON 信封
  --lang <zh|en|system>      指定输出语言
  -h, --help                 打印本帮助信息

退出码:
  0   互通与流形校验通过
  1   校验未通过或参数错误
  130 收到 SIGINT 中断
"
        ),
        (HelpTopic::Roundtrip, Lang::En) => format!(
            "\
m3f roundtrip {VERSION}
Verify Bambu Studio CLI project_settings.config roundtrip fidelity
{DIVIDER}

Usage:
  m3f roundtrip <file.3mf> [options]

Options:
  --plate <N>           1-based plate ID to slice (default 1)
  --slicer-bin <path>   Explicit Bambu Studio CLI executable path
  --allow-dropped-keys  Do not fail on dropped keys
  --json                Emit JSON envelope
  --lang <zh|en|system> Set output language
  -h, --help            Print this help

Exit Codes:
  0  Roundtrip passed
  1  Config drift detected or invalid arguments
  4  Bambu Studio CLI missing (SLICER_NOT_FOUND)
  130 Interrupted by SIGINT
"
        ),
        (HelpTopic::Roundtrip, Lang::Zh) => format!(
            "\
m3f roundtrip {VERSION}
校验 Bambu Studio CLI 打开再导出后的 project_settings.config 往返保真度
{DIVIDER}

用法:
  m3f roundtrip <file.3mf> [选项]

选项:
  --plate <N>           1 基盘号 (默认 1)
  --slicer-bin <path>   显式指定 Bambu Studio CLI 可执行路径
  --allow-dropped-keys  不因丢键判定失败
  --json                输出 JSON 信封
  --lang <zh|en|system> 指定输出语言
  -h, --help            打印本帮助信息

退出码:
  0   往返校验通过
  1   检出配置漂移或参数错误
  4   缺少 Bambu Studio CLI (SLICER_NOT_FOUND)
  130 收到 SIGINT 中断
"
        ),
        (HelpTopic::Receipt, Lang::En) => format!(
            "\
m3f receipt {VERSION}
Verify a slice_audit.json receipt against a 3MF archive
{DIVIDER}

Usage:
  m3f receipt verify <file.3mf> <receipt.json> [options]

Options:
  --profile <name>         Require expected profile name in receipt
  --check-slicer-version   Require slicer version match with installed CLI
  --slicer-bin <path>      Explicit Bambu Studio CLI executable path
  --json                   Emit JSON envelope
  --lang <zh|en|system>    Set output language
  -h, --help               Print this help

Exit Codes:
  0  Receipt verified
  1  Receipt mismatch or invalid arguments
  4  Bambu Studio CLI missing (with --check-slicer-version)
  130 Interrupted by SIGINT
"
        ),
        (HelpTopic::Receipt, Lang::Zh) => format!(
            "\
m3f receipt {VERSION}
校验 slice_audit.json 切片回执与目标 3MF 归档一致性
{DIVIDER}

用法:
  m3f receipt verify <file.3mf> <receipt.json> [选项]

选项:
  --profile <name>         校验回执声明的 AuditProfile 名称
  --check-slicer-version   校验回执切片器版本与本机 CLI 一致
  --slicer-bin <path>      显式指定 Bambu Studio CLI 可执行路径
  --json                   输出 JSON 信封
  --lang <zh|en|system>    指定输出语言
  -h, --help               打印本帮助信息

退出码:
  0   回执校验通过
  1   回执失配或参数错误
  4   缺少 Bambu Studio CLI (--check-slicer-version)
  130 收到 SIGINT 中断
"
        ),
        (HelpTopic::Solve, Lang::En) => format!(
            "\
m3f solve {VERSION}
Evaluate closed-form FDM thermal, rheology & structural physics solvers
{DIVIDER}

Usage:
  m3f solve <solver> [options]

Solvers:
  initial-layer-flow (ilf) | bridge | vlh-safe-speed (vlh)
  overhang-cooling (overhang) | interlayer-adhesion (adhesion)
  safe-speed (speed) | scarf-seam (scarf) | warping | tipping
  delamination | buildup | chamber | hdt | ambient

Common Options:
  --material <id>       Material ID (default PETG-CF)
  --bed-type <name>     Build plate (default Engineering Plate)
  --nozzle <mm>         Nozzle diameter mm (default 0.4)
  --layer-height <mm>   Layer height mm (default 0.2)
  --heights <0.2,0.12>  Comma-separated VLH heights mm (vlh-safe-speed)
  --line-width <mm>     Line width mm (default 0.45)
  --nozzle-temp <C>     Nozzle temperature C
  --bed-temp <C>        Bed temperature C
  --flow <ratio>        Filament flow ratio (default 0.98)
  --span <mm>           Footprint span mm (default 120)
  --height <mm>         Part height mm (default 40)
  --angle <deg>         Overhang angle deg (default 45)
  --offline             Disable live weather probe (ambient solver)
  --json                Emit JSON envelope
  --lang <zh|en|system> Set output language
  -h, --help            Print this help

Exit Codes:
  0  Solver succeeded
  1  Invalid arguments or domain error
  130 Interrupted by SIGINT
"
        ),
        (HelpTopic::Solve, Lang::Zh) => format!(
            "\
m3f solve {VERSION}
计算 FDM 热力学、流变、悬垂、翘曲、防倾倒与层间焊合闭式物理模型
{DIVIDER}

用法:
  m3f solve <solver> [选项]

求解器:
  initial-layer-flow (ilf) | bridge | vlh-safe-speed (vlh)
  overhang-cooling (overhang) | interlayer-adhesion (adhesion)
  safe-speed (speed) | scarf-seam (scarf) | warping | tipping
  delamination | buildup | chamber | hdt | ambient

常用选项:
  --material <id>       耗材标识 (默认 PETG-CF)
  --bed-type <name>     热床面板 (默认 Engineering Plate)
  --nozzle <mm>         喷嘴直径 mm (默认 0.4)
  --layer-height <mm>   层高 mm (默认 0.2)
  --heights <0.2,0.12>  逗号分隔 VLH 多档层高 mm (vlh-safe-speed)
  --line-width <mm>     线宽 mm (默认 0.45)
  --nozzle-temp <C>     喷嘴温度 C
  --bed-temp <C>        热床温度 C
  --flow <ratio>        耗材流量比 (默认 0.98)
  --span <mm>           底面跨距 mm (默认 120)
  --height <mm>         零件高度 mm (默认 40)
  --angle <deg>         悬垂角 deg (默认 45)
  --offline             禁用在线天气探测 (ambient 求解器)
  --json                输出 JSON 信封
  --lang <zh|en|system> 指定输出语言
  -h, --help            打印本帮助信息

退出码:
  0   求解成功
  1   参数非法或越出物理定义域
  130 收到 SIGINT 中断
"
        ),
        (HelpTopic::Record, Lang::En) => format!(
            "\
m3f record {VERSION}
Record filament drying, flow/PA calibration & shop-floor ledger facts
{DIVIDER}

Usage:
  m3f record --context <ledger.json> [options]

Options:
  --context <path>      Ledger JSON path (or --file <3mf>)
  --dry <key>           Record drying for filament key
  --dry-date <date>     Drying date YYYY-MM-DD (default today)
  --dry-temp <C>        Drying temperature C (default 65)
  --dry-hours <h>       Drying duration hours (default 8)
  --sealed / --open-air Storage state after drying
  --calibration <key>   Record flow & PA calibration for key
  --flow <ratio>        Calibrated flow ratio
  --pa-k <value>        Calibrated Pressure Advance K
  --nozzle-temp <C>     Calibrated nozzle temp C (alias --temp)
  --mvs <mm3s>          Calibrated/custom max volumetric speed mm3/s
  --verified-physical   Mark calibration physically verified (alias --verified)
  --custom-material <k> Register custom filament TDS key (--base-family/--fiber)
  --enclosure <state>   Save enclosure state
  --plate <bed_type>    Save default build plate
  --intent <mode>       Save default service intent
  --tpu-external-spool  Confirm TPU external direct feed
  --nozzle-hrc <N>      Record nozzle hardness HRC
  --json                Emit JSON envelope
  --lang <zh|en|system> Set output language
  -h, --help            Print this help

Exit Codes:
  0  Ledger updated
  1  Invalid arguments or I/O error
  130 Interrupted by SIGINT
"
        ),
        (HelpTopic::Record, Lang::Zh) => format!(
            "\
m3f record {VERSION}
向打印前置账本原子登记耗材烘干、流量/PA 校准与机台车间事实
{DIVIDER}

用法:
  m3f record --context <ledger.json> [选项]

选项:
  --context <path>      账本 JSON 路径 (或 --file <3mf>)
  --dry <key>           登记指定耗材键的烘干记录
  --dry-date <date>     烘干日期 YYYY-MM-DD (默认今日)
  --dry-temp <C>        烘干温度 C (默认 65)
  --dry-hours <h>       烘干时长 h (默认 8)
  --sealed / --open-air 烘干后是否密封保存
  --calibration <key>   登记指定耗材键的流量/PA 校准
  --flow <ratio>        实测流量比
  --pa-k <value>        实测压力提前 K 值
  --nozzle-temp <C>     实测喷嘴温度 C (别名 --temp)
  --mvs <mm3s>          实测/自定义最大体积流量 mm3/s
  --verified-physical   标记为已完成实打物理验证 (别名 --verified)
  --custom-material <k> 登记自定义耗材 TDS (--base-family/--fiber)
  --enclosure <state>   保存机箱状态
  --plate <bed_type>    保存热床面板
  --intent <mode>       保存服役温区用途
  --tpu-external-spool  确认 TPU 外挂直供不经 AMS
  --nozzle-hrc <N>      登记喷嘴硬度 HRC
  --json                输出 JSON 信封
  --lang <zh|en|system> 指定输出语言
  -h, --help            打印本帮助信息

退出码:
  0   账本写入成功
  1   参数非法或读写错误
  130 收到 SIGINT 中断
"
        ),
        (HelpTopic::Materials, Lang::En) => format!(
            "\
m3f materials {VERSION}
List built-in FDM material physics profiles & build plate catalog
{DIVIDER}

Usage:
  m3f materials [options]

Options:
  --json                Emit JSON envelope
  --lang <zh|en|system> Set output language
  -h, --help            Print this help

Exit Codes:
  0  Catalog listed
  1  Invalid arguments
  130 Interrupted by SIGINT
"
        ),
        (HelpTopic::Materials, Lang::Zh) => format!(
            "\
m3f materials {VERSION}
列出内置 FDM 耗材物理参数库、热床特性与实库耗材目录
{DIVIDER}

用法:
  m3f materials [选项]

选项:
  --json                输出 JSON 信封
  --lang <zh|en|system> 指定输出语言
  -h, --help            打印本帮助信息

退出码:
  0   输出成功
  1   参数非法
  130 收到 SIGINT 中断
"
        ),
        (HelpTopic::Doctor, Lang::En) => format!(
            "\
m3f doctor {VERSION}
Inspect pure-Rust runtime, paths & Bambu Studio CLI Stage-2 readiness
{DIVIDER}

Usage:
  m3f doctor [options]

Options:
  --slicer-bin <path>   Probe a custom Bambu Studio CLI binary path
  --json                Emit JSON envelope
  --lang <zh|en|system> Set output language
  -h, --help            Print this help

Exit Codes:
  0  Diagnostics completed (check stage2_slicer_ready field)
  1  Invalid arguments
  130 Interrupted by SIGINT
"
        ),
        (HelpTopic::Doctor, Lang::Zh) => format!(
            "\
m3f doctor {VERSION}
诊断纯 Rust 运行状态、缓存/配置路径与 Bambu Studio CLI 就绪度
{DIVIDER}

用法:
  m3f doctor [选项]

选项:
  --slicer-bin <path>   探测自定义 Bambu Studio CLI 可执行路径
  --json                输出 JSON 信封
  --lang <zh|en|system> 指定输出语言
  -h, --help            打印本帮助信息

退出码:
  0   诊断完成 (见 stage2_slicer_ready 字段)
  1   参数非法
  130 收到 SIGINT 中断
"
        ),
        (HelpTopic::Lang, Lang::En) => format!(
            "\
m3f lang {VERSION}
Inspect or persist display language preference
{DIVIDER}

Usage:
  m3f lang [zh|en|system] [options]

Options:
  --json                Emit JSON envelope
  --lang <zh|en|system> Override language for this invocation only
  -h, --help            Print this help

Exit Codes:
  0  Language displayed or updated
  1  Invalid language or arguments
  130 Interrupted by SIGINT
"
        ),
        (HelpTopic::Lang, Lang::Zh) => format!(
            "\
m3f lang {VERSION}
查看或持久化保存显示语言偏好
{DIVIDER}

用法:
  m3f lang [zh|en|system] [选项]

选项:
  --json                输出 JSON 信封
  --lang <zh|en|system> 仅本次运行覆盖输出语言
  -h, --help            打印本帮助信息

退出码:
  0   语言查看或保存成功
  1   语言值非法或参数错误
  130 收到 SIGINT 中断
"
        ),
    }
}
