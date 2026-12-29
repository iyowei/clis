//! Zero-dependency deterministic argument parser for `m3f`.
//!
//! Validates ALL arguments before acting on `--help` / `--version` so unknown flags,
//! malformed `--json=...`, or invalid positional arguments always fail with
//! `INVALID_ARGUMENT` while honoring `--json` and `--lang` anywhere on the command line.

use std::path::PathBuf;

use chrono::NaiveDate;

use crate::cache_policy::{parse_human_duration_for_lang, parse_human_size_mb_for_lang};
use crate::cli::help::HelpTopic;
use crate::cli::ui::suggest_closest;
use crate::i18n::{Lang, LangPref, resolve_lang};

const KNOWN_SUBCOMMANDS: &[&str] = &[
    "init",
    "setup",
    "config",
    "hardware",
    "lan",
    "audit",
    "build",
    "send",
    "print",
    "watch",
    "interop",
    "roundtrip",
    "receipt",
    "solve",
    "record",
    "materials",
    "cache",
    "doctor",
    "lang",
];

#[derive(Debug, Clone)]
pub struct CliError {
    pub code: &'static str,
    pub message: String,
    pub hint: Option<String>,
    pub exit_code: i32,
    pub json: bool,
}

impl CliError {
    #[must_use]
    pub fn invalid_arg(message: impl Into<String>, json: bool) -> Self {
        Self {
            code: "INVALID_ARGUMENT",
            message: message.into(),
            hint: None,
            exit_code: 1,
            json,
        }
    }

    #[must_use]
    pub fn invalid_arg_with_hint(
        message: impl Into<String>,
        hint: impl Into<String>,
        json: bool,
    ) -> Self {
        Self {
            code: "INVALID_ARGUMENT",
            message: message.into(),
            hint: Some(hint.into()),
            exit_code: 1,
            json,
        }
    }
}

#[derive(Debug, Clone)]
pub struct ParsedCli {
    pub lang_override: Option<LangPref>,
    pub json: bool,
    pub jobs: usize,
    pub command: Command,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone)]
pub enum Command {
    Version,
    Help(HelpTopic),
    Lang {
        set: Option<LangPref>,
    },
    Doctor {
        slicer_bin: Option<PathBuf>,
    },
    Materials,
    Interop {
        files: Vec<PathBuf>,
        max_uncompressed_mb: u64,
    },
    Roundtrip {
        file: PathBuf,
        plate: i32,
        slicer_bin: Option<PathBuf>,
        fail_on_dropped_keys: bool,
        ignore_prefixes: Vec<String>,
        no_default_ignore_prefixes: bool,
    },
    ReceiptVerify {
        file: PathBuf,
        receipt: PathBuf,
        profile: Option<String>,
        check_slicer_version: bool,
        slicer_bin: Option<PathBuf>,
    },
    Audit(AuditArgs),
    Build(BuildArgs),
    Cache(CacheArgs),
    Record(RecordArgs),
    Solve(SolveArgs),
    Init {
        profile: String,
        use_tui: bool,
    },
    Hardware(HardwareArgs),
    Lan(LanArgs),
    Send(SendArgs),
    Print(PrintArgs),
    Watch(WatchArgs),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrintMode {
    Lan,
    Connect,
}

#[derive(Debug, Clone)]
pub enum LanAction {
    Show,
    Set {
        host: String,
        serial: String,
        access_code: String,
        ftps_port: u16,
        mqtts_port: u16,
        remote_dir: String,
        url_scheme: String,
        cert_sha256: Option<String>,
    },
    Clear,
    Test {
        host: Option<String>,
        serial: Option<String>,
        access_code: Option<String>,
        mqtts_port: Option<u16>,
        cert_sha256: Option<String>,
        timeout_secs: u64,
    },
}

#[derive(Debug, Clone)]
pub struct LanArgs {
    pub action: LanAction,
}

#[derive(Debug, Clone)]
pub struct SendArgs {
    pub file: PathBuf,
    pub plate: i32,
    pub remote_name: Option<String>,
    pub remote_dir: Option<String>,
    pub host: Option<String>,
    pub access_code: Option<String>,
    pub ftps_port: Option<u16>,
    pub cert_sha256: Option<String>,
    pub slicer_bin: Option<PathBuf>,
    pub profile: Option<String>,
    pub skip_audit: bool,
    pub no_slice: bool,
    pub dry_run: bool,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone)]
pub struct PrintArgs {
    pub file: PathBuf,
    pub mode: PrintMode,
    pub plate: i32,
    pub remote_name: Option<String>,
    pub remote_dir: Option<String>,
    pub output_path: Option<PathBuf>,
    pub url_scheme: Option<String>,
    pub host: Option<String>,
    pub serial: Option<String>,
    pub access_code: Option<String>,
    pub ftps_port: Option<u16>,
    pub mqtts_port: Option<u16>,
    pub cert_sha256: Option<String>,
    pub slicer_bin: Option<PathBuf>,
    pub profile: Option<String>,
    pub skip_audit: bool,
    pub force_ams: bool,
    pub use_ams: bool,
    pub ams_mapping: Option<Vec<i32>>,
    pub bed_leveling: bool,
    pub flow_cali: bool,
    pub vibration_cali: bool,
    pub layer_inspect: bool,
    pub timelapse: bool,
    pub dry_run: bool,
    pub no_open: bool,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone)]
pub struct WatchArgs {
    pub host: Option<String>,
    pub serial: Option<String>,
    pub access_code: Option<String>,
    pub mqtts_port: Option<u16>,
    pub cert_sha256: Option<String>,
    pub once: bool,
    pub interval_secs: u64,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone)]
pub enum HardwareAction {
    Show {
        profile: Option<String>,
    },
    List {
        printers: bool,
        hotends: bool,
        plates: bool,
    },
    Setup {
        profile: String,
        use_tui: bool,
    },
    Set {
        profile: String,
        printer: String,
        hotend: String,
        plate: String,
        enclosure: Option<String>,
        left_aux_fan: Option<bool>,
        exhaust_kit: Option<bool>,
        ventobox_replaces_left_aux: Option<bool>,
    },
    Use {
        profile: String,
    },
    Delete {
        profile: String,
    },
}

#[derive(Debug, Clone)]
pub struct HardwareArgs {
    pub action: HardwareAction,
}

#[derive(Debug, Clone)]
pub enum CacheAction {
    Status,
    /// `None` = show current TTL, `Some(None)` = reset to default, `Some(Some(secs))` = set secs (0=never)
    Ttl(Option<Option<u64>>),
    /// `None` = show current max size, `Some(None)` = reset to default, `Some(Some(mb))` = set MiB (0=unlimited)
    MaxSize(Option<Option<u64>>),
    Clean {
        expired_only: bool,
    },
}

#[derive(Debug, Clone)]
pub struct CacheArgs {
    pub action: CacheAction,
}

#[derive(Debug, Clone)]
pub struct BuildArgs {
    pub inputs: Vec<PathBuf>,
    pub manifest: Option<PathBuf>,
    pub output: Option<PathBuf>,
    pub template: Option<PathBuf>,
    pub printer: Option<String>,
    pub hotend: Option<String>,
    pub plate: Option<String>,
    pub profile: Option<String>,
    pub context: Option<PathBuf>,
    pub enclosure: Option<String>,
    pub left_aux_fan: Option<bool>,
    pub exhaust_kit: Option<bool>,
    pub ventobox_replaces_left_aux: Option<bool>,
    pub material: String,
    pub stock_key: Option<String>,
    pub bed_type: String,
    pub bed_type_explicit: bool,
    pub nozzle_diameter_mm: f64,
    pub nozzle_explicit: bool,
    pub layer_height_mm: f64,
    pub layer_height_explicit: bool,
    pub wall_loops: Option<usize>,
    pub infill_pct: Option<usize>,
    pub infill_pattern: String,
    pub project_tag: String,
    pub title: Option<String>,
    pub bed_width_mm: f64,
    pub bed_depth_mm: f64,
    pub plate_size_explicit: bool,
    pub step_tolerance_mm: f64,
    pub auto_brim: bool,
    pub auto_support: bool,
    pub force_support: Option<bool>,
    pub verify_interop: bool,
    pub dry_run: bool,
    pub offline: bool,
    pub ui: bool,
}

#[derive(Debug, Clone)]
pub struct AuditArgs {
    pub files: Vec<PathBuf>,
    pub track: String,
    pub package: Option<String>,
    pub profile: Option<String>,
    pub policy_json: Option<PathBuf>,
    pub ambient_json: Option<PathBuf>,
    pub with_cli: bool,
    pub roundtrip: bool,
    pub plates: Option<Vec<i32>>,
    pub enclosure: Option<String>,
    pub intent: Option<String>,
    pub ironing_scenario: Option<String>,
    pub allow_uncalibrated_trial: bool,
    pub context: Option<PathBuf>,
    pub package_dir: Option<PathBuf>,
    pub offline: bool,
    pub ui: bool,
    pub no_cache: bool,
    pub cache_ttl_override: Option<u64>,
    pub slicer_bin: Option<PathBuf>,
    pub write_receipt: Option<PathBuf>,
    pub today: Option<NaiveDate>,
}

#[derive(Debug, Clone, Default)]
pub struct RecordArgs {
    pub context: Option<PathBuf>,
    pub file: Option<PathBuf>,
    pub dry_key: Option<String>,
    pub dry_date: Option<String>,
    pub dry_temp_c: f64,
    pub dry_hours: f64,
    pub sealed_container: bool,
    pub cal_key: Option<String>,
    pub cal_material_type: Option<String>,
    pub cal_flow_ratio: Option<f64>,
    pub cal_pa_k: Option<f64>,
    pub cal_temp_c: Option<f64>,
    pub cal_mvs_mm3s: Option<f64>,
    pub cal_verified_physical: bool,
    pub enclosure_state: Option<String>,
    pub build_plate: Option<String>,
    pub print_intent: Option<String>,
    pub tpu_external_spool: bool,
    pub nozzle_hrc: Option<i32>,
    pub custom_key: Option<String>,
    pub custom_base_family: Option<String>,
    pub custom_temp_min: Option<f64>,
    pub custom_temp_max: Option<f64>,
    pub custom_hdt: Option<f64>,
    pub custom_max_mvs: Option<f64>,
    pub custom_is_fiber_filled: Option<bool>,
    pub today: Option<NaiveDate>,
}

#[derive(Debug, Clone)]
pub struct SolveArgs {
    pub solver: String,
    pub printer: Option<String>,
    pub hotend: Option<String>,
    pub plate: Option<String>,
    pub profile: Option<String>,
    pub context: Option<PathBuf>,
    pub material: String,
    pub bed_type: String,
    pub bed_type_explicit: bool,
    pub nozzle_diameter_mm: f64,
    pub nozzle_explicit: bool,
    pub layer_height_mm: f64,
    pub layer_height_explicit: bool,
    pub heights_mm: Option<Vec<f64>>,
    pub bands_spec: Option<String>,
    pub input_path: Option<PathBuf>,
    pub max_volumetric_speed_mm3s: Option<f64>,
    pub base_iw_speed_mm_s: Option<f64>,
    pub base_sol_speed_mm_s: Option<f64>,
    pub base_sp_speed_mm_s: Option<f64>,
    pub base_gap_speed_mm_s: Option<f64>,
    pub base_iw_width_mm: Option<f64>,
    pub base_scarf_steps: Option<i32>,
    pub scarf_length_mm: Option<f64>,
    pub vlh_quality: f64,
    pub vlh_smooth_radius_mm: f64,
    pub vlh_keep_min: bool,
    pub vlh_emit_mode: String,
    pub line_width_mm: Option<f64>,
    pub nozzle_temp_c: Option<f64>,
    pub bed_temp_c: Option<f64>,
    pub flow_ratio: Option<f64>,
    pub span_mm: f64,
    pub height_mm: f64,
    pub angle_deg: f64,
    pub speed_mm_s: f64,
    pub fan_min_pct: Option<f64>,
    pub fan_max_pct: Option<f64>,
    pub aux_fan_pct: f64,
    pub wall_loops: usize,
    pub infill_pattern: String,
    pub infill_density: f64,
    pub service_temp_c: f64,
    pub intent: String,
    pub enclosure_state: String,
    pub enclosure_explicit: bool,
    pub min_layer_time_s: Option<f64>,
    pub part_min_x_mm: Option<f64>,
    pub right_occluded: bool,
    pub has_long_bridge: bool,
    pub left_aux_fan: Option<bool>,
    pub exhaust_kit: Option<bool>,
    pub ventobox_replaces_left_aux: Option<bool>,
    pub offline: bool,
}

impl Default for SolveArgs {
    fn default() -> Self {
        Self {
            solver: String::new(),
            printer: None,
            hotend: None,
            plate: None,
            profile: None,
            context: None,
            material: "PETG-CF".into(),
            bed_type: "Engineering Plate".into(),
            bed_type_explicit: false,
            nozzle_diameter_mm: 0.40,
            nozzle_explicit: false,
            layer_height_mm: 0.20,
            layer_height_explicit: false,
            heights_mm: None,
            bands_spec: None,
            input_path: None,
            max_volumetric_speed_mm3s: None,
            base_iw_speed_mm_s: None,
            base_sol_speed_mm_s: None,
            base_sp_speed_mm_s: None,
            base_gap_speed_mm_s: None,
            base_iw_width_mm: None,
            base_scarf_steps: None,
            scarf_length_mm: None,
            vlh_quality: 0.50,
            vlh_smooth_radius_mm: 5.0,
            vlh_keep_min: true,
            vlh_emit_mode: "coupled-lcr".into(),
            line_width_mm: None,
            nozzle_temp_c: None,
            bed_temp_c: None,
            flow_ratio: None,
            span_mm: 120.0,
            height_mm: 40.0,
            angle_deg: 45.0,
            speed_mm_s: 25.0,
            fan_min_pct: None,
            fan_max_pct: None,
            aux_fan_pct: 0.0,
            wall_loops: 4,
            infill_pattern: "gyroid".into(),
            infill_density: 0.20,
            service_temp_c: 40.0,
            intent: "functional_indoor".into(),
            enclosure_state: "enclosed_exhaust_100".into(),
            enclosure_explicit: false,
            min_layer_time_s: None,
            part_min_x_mm: None,
            right_occluded: false,
            has_long_bridge: false,
            left_aux_fan: None,
            exhaust_kit: None,
            ventobox_replaces_left_aux: None,
            offline: false,
        }
    }
}

/// Pre-scan args for `--json` and `--lang` so any error message or signal handler respects user formatting/locale.
pub fn prescan_output_prefs(args: &[String]) -> (bool, Option<LangPref>) {
    let mut json = false;
    let mut lang = None;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--" {
            break;
        }
        if a == "--json" {
            json = true;
        } else if a == "--lang" {
            if let Some(v) = args.get(i + 1)
                && let Some(p) = LangPref::parse(v)
            {
                lang = Some(p);
                i += 1;
            }
        } else if let Some(rest) = a.strip_prefix("--lang=")
            && let Some(p) = LangPref::parse(rest)
        {
            lang = Some(p);
        }
        i += 1;
    }
    (json, lang)
}

fn next_val<'a>(
    args: &'a [String],
    idx: &mut usize,
    flag: &str,
    lang: Lang,
    json: bool,
) -> Result<&'a str, CliError> {
    if let Some(v) = args.get(*idx + 1) {
        *idx += 1;
        Ok(v.as_str())
    } else {
        Err(CliError::invalid_arg(
            lang.pick(
                &format!("选项 {flag} 缺少参数值"),
                &format!("option {flag} requires a value"),
            ),
            json,
        ))
    }
}

fn parse_f64_opt(val: &str, flag: &str, lang: Lang, json: bool) -> Result<f64, CliError> {
    let parsed: f64 = val.trim().parse().map_err(|_| {
        CliError::invalid_arg(
            lang.pick(
                &format!("{flag} 需要合法数字, 收到: {val}"),
                &format!("{flag} requires a finite number, got: {val}"),
            ),
            json,
        )
    })?;
    if !parsed.is_finite() {
        return Err(CliError::invalid_arg(
            lang.pick(
                &format!("{flag} 必须为有限数值, 收到: {val}"),
                &format!("{flag} must be finite, got: {val}"),
            ),
            json,
        ));
    }
    Ok(parsed)
}

fn parse_usize_opt(val: &str, flag: &str, lang: Lang, json: bool) -> Result<usize, CliError> {
    val.trim().parse::<usize>().map_err(|_| {
        CliError::invalid_arg(
            lang.pick(
                &format!("{flag} 需要非负整数, 收到: {val}"),
                &format!("{flag} requires a non-negative integer, got: {val}"),
            ),
            json,
        )
    })
}

fn parse_i32_opt(val: &str, flag: &str, lang: Lang, json: bool) -> Result<i32, CliError> {
    val.trim().parse::<i32>().map_err(|_| {
        CliError::invalid_arg(
            lang.pick(
                &format!("{flag} 需要整数, 收到: {val}"),
                &format!("{flag} requires an integer, got: {val}"),
            ),
            json,
        )
    })
}

fn parse_date_opt(val: &str, flag: &str, lang: Lang, json: bool) -> Result<NaiveDate, CliError> {
    NaiveDate::parse_from_str(val.trim(), "%Y-%m-%d").map_err(|_| {
        CliError::invalid_arg(
            lang.pick(
                &format!("{flag} 需要 YYYY-MM-DD 日期, 收到: {val}"),
                &format!("{flag} requires YYYY-MM-DD date, got: {val}"),
            ),
            json,
        )
    })
}

fn parse_bool_toggle(val: &str, flag: &str, lang: Lang, json: bool) -> Result<bool, CliError> {
    match val.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "on" | "yes" | "enable" | "enabled" => Ok(true),
        "0" | "false" | "off" | "no" | "disable" | "disabled" => Ok(false),
        _ => Err(CliError::invalid_arg(
            lang.pick(
                &format!("{flag} 需要 on/off 或 true/false, 收到: {val}"),
                &format!("{flag} requires on/off or true/false, got: {val}"),
            ),
            json,
        )),
    }
}

/// Extract global flags (`--json`, `--lang`, `-j/--jobs`, `-h/--help`, `-V/--version`)
/// while leaving subcommand name and its remaining flags/positionals intact.
struct ExtractedGlobals {
    json: bool,
    lang_override: Option<LangPref>,
    jobs: usize,
    want_help: bool,
    want_version: bool,
    rest: Vec<String>,
}

fn extract_globals(args: &[String]) -> Result<ExtractedGlobals, CliError> {
    let (pre_json, pre_lang) = prescan_output_prefs(args);
    let err_lang = resolve_lang(pre_lang);

    let mut json = false;
    let mut lang_override = None;
    let mut jobs: usize = 0;
    let mut want_help = false;
    let mut want_version = false;
    let mut rest = Vec::new();
    let mut after_double_dash = false;

    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if after_double_dash {
            rest.push(args[i].clone());
            i += 1;
            continue;
        }
        if a == "--" {
            after_double_dash = true;
            rest.push(args[i].clone());
            i += 1;
            continue;
        }
        if a == "--json" {
            json = true;
        } else if a.starts_with("--json=") {
            return Err(CliError::invalid_arg(
                err_lang.pick(
                    &format!("--json 不接受赋值形式: {a}"),
                    &format!("--json does not accept an inline value: {a}"),
                ),
                pre_json,
            ));
        } else if a == "-h" || a == "--help" {
            want_help = true;
        } else if a == "-V" || a == "--version" {
            want_version = true;
        } else if a == "--lang" {
            let v = next_val(args, &mut i, "--lang", err_lang, pre_json)?;
            let parsed = LangPref::parse(v).ok_or_else(|| {
                CliError::invalid_arg(
                    err_lang.pick(
                        &format!("不支持的语言值: {v} (可选: zh | en | system)"),
                        &format!("invalid language: {v} (expected: zh | en | system)"),
                    ),
                    pre_json,
                )
            })?;
            lang_override = Some(parsed);
        } else if let Some(v) = a.strip_prefix("--lang=") {
            let parsed = LangPref::parse(v).ok_or_else(|| {
                CliError::invalid_arg(
                    err_lang.pick(
                        &format!("不支持的语言值: {v} (可选: zh | en | system)"),
                        &format!("invalid language: {v} (expected: zh | en | system)"),
                    ),
                    pre_json,
                )
            })?;
            lang_override = Some(parsed);
        } else if a == "-j" || a == "--jobs" {
            let v = next_val(args, &mut i, a, err_lang, pre_json)?;
            jobs = parse_usize_opt(v, a, err_lang, pre_json)?;
        } else if let Some(v) = a.strip_prefix("--jobs=") {
            jobs = parse_usize_opt(v, "--jobs", err_lang, pre_json)?;
        } else {
            rest.push(args[i].clone());
        }
        i += 1;
    }

    Ok(ExtractedGlobals {
        json,
        lang_override,
        jobs,
        want_help,
        want_version,
        rest,
    })
}

pub fn parse_args(args: &[String]) -> Result<ParsedCli, CliError> {
    let g = extract_globals(args)?;
    let lang = resolve_lang(g.lang_override);
    let json = g.json;

    // No positional subcommand at all
    if g.rest.is_empty() {
        if g.want_version && !g.want_help {
            return Ok(ParsedCli {
                lang_override: g.lang_override,
                json,
                jobs: g.jobs,
                command: Command::Version,
            });
        }
        return Ok(ParsedCli {
            lang_override: g.lang_override,
            json,
            jobs: g.jobs,
            command: Command::Help(HelpTopic::Root),
        });
    }

    let first = g.rest[0].as_str();
    let sub_args = &g.rest[1..];

    // Unknown top-level flag like `--unknown-contract-probe` (even if --version or --help present!)
    if first.starts_with('-') {
        return Err(CliError::invalid_arg(
            lang.pick(
                &format!("未知选项: {first}"),
                &format!("unknown option: {first}"),
            ),
            json,
        ));
    }

    // Reject `--version` mixed with subcommand arguments cleanly
    if g.want_version {
        return Err(CliError::invalid_arg(
            lang.pick(
                &format!("--version 不能与子命令 {first} 同时使用"),
                &format!("--version cannot be combined with subcommand '{first}'"),
            ),
            json,
        ));
    }

    let cmd = match first {
        "init" | "setup" | "config" => parse_init_sub(sub_args, g.want_help, lang, json)?,
        "hardware" => parse_hardware_sub(sub_args, g.want_help, lang, json)?,
        "lan" => parse_lan_sub(sub_args, g.want_help, lang, json)?,
        "send" => parse_send_sub(sub_args, g.want_help, lang, json)?,
        "print" => parse_print_sub(sub_args, g.want_help, lang, json)?,
        "watch" => parse_watch_sub(sub_args, g.want_help, lang, json)?,
        "lang" => parse_lang_sub(sub_args, g.want_help, lang, json)?,
        "doctor" => parse_doctor_sub(sub_args, g.want_help, lang, json)?,
        "materials" => parse_materials_sub(sub_args, g.want_help, lang, json)?,
        "interop" => parse_interop_sub(sub_args, g.want_help, lang, json)?,
        "roundtrip" => parse_roundtrip_sub(sub_args, g.want_help, lang, json)?,
        "receipt" => parse_receipt_sub(sub_args, g.want_help, lang, json)?,
        "audit" => parse_audit_sub(sub_args, g.want_help, lang, json)?,
        "build" => parse_build_sub(sub_args, g.want_help, lang, json)?,
        "cache" => parse_cache_sub(sub_args, g.want_help, lang, json)?,
        "record" => parse_record_sub(sub_args, g.want_help, lang, json)?,
        "solve" => parse_solve_sub(sub_args, g.want_help, lang, json)?,
        other => {
            let suggestion = suggest_closest(other, KNOWN_SUBCOMMANDS);
            let msg = match lang {
                Lang::Zh => format!("未知子命令: {other}"),
                Lang::En => format!("unknown command: {other}"),
            };
            let hint = match (lang, suggestion) {
                (Lang::Zh, Some(s)) => {
                    format!("你是不是想输入 `m3f {s}`? 运行 `m3f --help` 查看全部命令")
                }
                (Lang::En, Some(s)) => {
                    format!("Did you mean `m3f {s}`? Run `m3f --help` for available commands")
                }
                (Lang::Zh, None) => "运行 `m3f --help` 查看全部可用命令".into(),
                (Lang::En, None) => "Run `m3f --help` to see all available commands".into(),
            };
            return Err(CliError::invalid_arg_with_hint(msg, hint, json));
        }
    };

    Ok(ParsedCli {
        lang_override: g.lang_override,
        json,
        jobs: g.jobs,
        command: cmd,
    })
}

fn reject_unknown(arg: &str, lang: Lang, json: bool) -> CliError {
    if arg.starts_with('-') {
        CliError::invalid_arg(
            lang.pick(
                &format!("未知选项: {arg}"),
                &format!("unknown option: {arg}"),
            ),
            json,
        )
    } else {
        CliError::invalid_arg(
            lang.pick(
                &format!("多余或非法的位置参数: {arg}"),
                &format!("unexpected positional argument: {arg}"),
            ),
            json,
        )
    }
}

fn parse_lang_sub(
    args: &[String],
    want_help: bool,
    lang: Lang,
    json: bool,
) -> Result<Command, CliError> {
    let mut set: Option<LangPref> = None;
    for a in args {
        if a.starts_with('-') {
            return Err(reject_unknown(a, lang, json));
        }
        if set.is_some() {
            return Err(reject_unknown(a, lang, json));
        }
        let parsed = LangPref::parse(a).ok_or_else(|| {
            CliError::invalid_arg(
                lang.pick(
                    &format!("不支持的语言值: {a} (可选: zh | en | system)"),
                    &format!("invalid language: {a} (expected: zh | en | system)"),
                ),
                json,
            )
        })?;
        set = Some(parsed);
    }
    if want_help {
        return Ok(Command::Help(HelpTopic::Lang));
    }
    Ok(Command::Lang { set })
}

fn parse_doctor_sub(
    args: &[String],
    want_help: bool,
    lang: Lang,
    json: bool,
) -> Result<Command, CliError> {
    let mut slicer_bin = None;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--slicer-bin" {
            let v = next_val(args, &mut i, a, lang, json)?;
            slicer_bin = Some(PathBuf::from(v));
        } else if let Some(v) = a.strip_prefix("--slicer-bin=") {
            slicer_bin = Some(PathBuf::from(v));
        } else {
            return Err(reject_unknown(a, lang, json));
        }
        i += 1;
    }
    if want_help {
        return Ok(Command::Help(HelpTopic::Doctor));
    }
    Ok(Command::Doctor { slicer_bin })
}

fn parse_materials_sub(
    args: &[String],
    want_help: bool,
    lang: Lang,
    json: bool,
) -> Result<Command, CliError> {
    if let Some(a) = args.first() {
        return Err(reject_unknown(a, lang, json));
    }
    if want_help {
        return Ok(Command::Help(HelpTopic::Materials));
    }
    Ok(Command::Materials)
}

fn parse_interop_sub(
    args: &[String],
    want_help: bool,
    lang: Lang,
    json: bool,
) -> Result<Command, CliError> {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut max_mb: u64 = 120;
    let mut after_dd = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if !after_dd && a == "--" {
            after_dd = true;
            i += 1;
            continue;
        }
        if !after_dd && a == "--max-uncompressed-mb" {
            let v = next_val(args, &mut i, a, lang, json)?;
            max_mb = parse_usize_opt(v, a, lang, json)? as u64;
        } else if !after_dd && let Some(v) = a.strip_prefix("--max-uncompressed-mb=") {
            max_mb = parse_usize_opt(v, "--max-uncompressed-mb", lang, json)? as u64;
        } else if !after_dd && a.starts_with('-') {
            return Err(reject_unknown(a, lang, json));
        } else {
            files.push(PathBuf::from(a));
        }
        i += 1;
    }
    if want_help {
        return Ok(Command::Help(HelpTopic::Interop));
    }
    if files.is_empty() {
        return Err(CliError::invalid_arg(
            lang.pick(
                "interop 需要至少提供一个 <file.3mf> 路径",
                "interop requires at least one <file.3mf> path",
            ),
            json,
        ));
    }
    Ok(Command::Interop {
        files,
        max_uncompressed_mb: max_mb.max(1),
    })
}

fn parse_roundtrip_sub(
    args: &[String],
    want_help: bool,
    lang: Lang,
    json: bool,
) -> Result<Command, CliError> {
    let mut file: Option<PathBuf> = None;
    let mut plate = 1_i32;
    let mut slicer_bin = None;
    let mut fail_on_dropped_keys = true;
    let mut ignore_prefixes: Vec<String> = Vec::new();
    let mut no_default_ignore_prefixes = false;
    let mut after_dd = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if !after_dd && a == "--" {
            after_dd = true;
            i += 1;
            continue;
        }
        if !after_dd && a == "--plate" {
            let v = next_val(args, &mut i, a, lang, json)?;
            plate = parse_i32_opt(v, a, lang, json)?;
            if plate < 1 {
                return Err(CliError::invalid_arg(
                    lang.pick("--plate 必须 >= 1", "--plate must be >= 1"),
                    json,
                ));
            }
        } else if !after_dd && let Some(v) = a.strip_prefix("--plate=") {
            plate = parse_i32_opt(v, "--plate", lang, json)?;
            if plate < 1 {
                return Err(CliError::invalid_arg(
                    lang.pick("--plate 必须 >= 1", "--plate must be >= 1"),
                    json,
                ));
            }
        } else if !after_dd && a == "--slicer-bin" {
            let v = next_val(args, &mut i, a, lang, json)?;
            slicer_bin = Some(PathBuf::from(v));
        } else if !after_dd && let Some(v) = a.strip_prefix("--slicer-bin=") {
            slicer_bin = Some(PathBuf::from(v));
        } else if !after_dd && a == "--ignore-prefix" {
            let v = next_val(args, &mut i, a, lang, json)?;
            ignore_prefixes.push(v.to_string());
        } else if !after_dd && let Some(v) = a.strip_prefix("--ignore-prefix=") {
            ignore_prefixes.push(v.to_string());
        } else if !after_dd && a == "--allow-dropped-keys" {
            fail_on_dropped_keys = false;
        } else if !after_dd && a == "--no-default-ignore-prefixes" {
            no_default_ignore_prefixes = true;
        } else if !after_dd && a.starts_with('-') {
            return Err(reject_unknown(a, lang, json));
        } else if file.is_none() {
            file = Some(PathBuf::from(a));
        } else {
            return Err(reject_unknown(a, lang, json));
        }
        i += 1;
    }
    if want_help {
        return Ok(Command::Help(HelpTopic::Roundtrip));
    }
    let file = file.ok_or_else(|| {
        CliError::invalid_arg(
            lang.pick(
                "roundtrip 需要提供 <file.3mf> 路径",
                "roundtrip requires a <file.3mf> path",
            ),
            json,
        )
    })?;
    Ok(Command::Roundtrip {
        file,
        plate,
        slicer_bin,
        fail_on_dropped_keys,
        ignore_prefixes,
        no_default_ignore_prefixes,
    })
}

fn parse_receipt_sub(
    args: &[String],
    want_help: bool,
    lang: Lang,
    json: bool,
) -> Result<Command, CliError> {
    let mut pos: Vec<String> = Vec::new();
    let mut profile = None;
    let mut check_slicer_version = false;
    let mut slicer_bin = None;
    let mut after_dd = false;

    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if !after_dd && a == "--" {
            after_dd = true;
            i += 1;
            continue;
        }
        if !after_dd && a == "--profile" {
            profile = Some(next_val(args, &mut i, a, lang, json)?.to_string());
        } else if !after_dd && let Some(v) = a.strip_prefix("--profile=") {
            profile = Some(v.to_string());
        } else if !after_dd && a == "--check-slicer-version" {
            check_slicer_version = true;
        } else if !after_dd && a == "--slicer-bin" {
            slicer_bin = Some(PathBuf::from(next_val(args, &mut i, a, lang, json)?));
        } else if !after_dd && let Some(v) = a.strip_prefix("--slicer-bin=") {
            slicer_bin = Some(PathBuf::from(v));
        } else if !after_dd && a.starts_with('-') {
            return Err(reject_unknown(a, lang, json));
        } else {
            pos.push(a.to_string());
        }
        i += 1;
    }
    if want_help {
        if pos.len() > 3 || (pos.first().is_some_and(|p| p != "verify")) {
            return Err(reject_unknown(&pos[0], lang, json));
        }
        return Ok(Command::Help(HelpTopic::Receipt));
    }
    if pos.len() != 3 || pos[0] != "verify" {
        return Err(CliError::invalid_arg(
            lang.pick(
                "用法: m3f receipt verify <file.3mf> <receipt.json>",
                "usage: m3f receipt verify <file.3mf> <receipt.json>",
            ),
            json,
        ));
    }
    Ok(Command::ReceiptVerify {
        file: PathBuf::from(&pos[1]),
        receipt: PathBuf::from(&pos[2]),
        profile,
        check_slicer_version,
        slicer_bin,
    })
}

fn parse_audit_sub(
    args: &[String],
    want_help: bool,
    lang: Lang,
    json: bool,
) -> Result<Command, CliError> {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut track = "universal".to_string();
    let mut package = None;
    let mut profile = None;
    let mut policy_json = None;
    let mut ambient_json = None;
    let mut with_cli = false;
    let mut roundtrip = false;
    let mut plates: Option<Vec<i32>> = None;
    let mut enclosure = None;
    let mut intent = None;
    let mut ironing_scenario = None;
    let mut allow_uncalibrated_trial = false;
    let mut context = None;
    let mut package_dir = None;
    let mut offline = false;
    let mut ui = false;
    let mut no_cache = false;
    let mut cache_ttl_override: Option<u64> = None;
    let mut slicer_bin = None;
    let mut write_receipt = None;
    let mut today = None;
    let mut after_dd = false;

    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if !after_dd && a == "--" {
            after_dd = true;
            i += 1;
            continue;
        }
        if after_dd {
            files.push(PathBuf::from(a));
            i += 1;
            continue;
        }
        let (k, inline_v) = match a.split_once('=') {
            Some((kk, vv)) if kk.starts_with("--") => (kk, Some(vv)),
            _ => (a, None),
        };
        let take_v = |idx: &mut usize| -> Result<String, CliError> {
            if let Some(v) = inline_v {
                Ok(v.to_string())
            } else {
                Ok(next_val(args, idx, k, lang, json)?.to_string())
            }
        };

        match k {
            "--track" => {
                let v = take_v(&mut i)?;
                let low = v.trim().to_ascii_lowercase();
                if !matches!(
                    low.as_str(),
                    "universal"
                        | "universal_preflight"
                        | "preflight_production"
                        | "production"
                        | "production_strict"
                        | "repo_production"
                ) {
                    return Err(CliError::invalid_arg(
                        lang.pick(
                            &format!(
                                "不支持的 --track 值: {v} (可选: universal | universal_preflight | production | repo_production)"
                            ),
                            &format!(
                                "invalid --track value: {v} (expected: universal | universal_preflight | production | repo_production)"
                            ),
                        ),
                        json,
                    ));
                }
                track = low;
            }
            "--package" => package = Some(take_v(&mut i)?),
            "--profile" => profile = Some(take_v(&mut i)?),
            "--policy-json" => policy_json = Some(PathBuf::from(take_v(&mut i)?)),
            "--ambient-json" => ambient_json = Some(PathBuf::from(take_v(&mut i)?)),
            "--with-cli" | "--with-gcode" if inline_v.is_none() => with_cli = true,
            "--roundtrip" if inline_v.is_none() => roundtrip = true,
            "--plates" => {
                let v = take_v(&mut i)?;
                let mut list = Vec::new();
                for part in v.split(',') {
                    let t = part.trim();
                    if t.is_empty() {
                        continue;
                    }
                    let pid = parse_i32_opt(t, "--plates", lang, json)?;
                    if pid < 1 {
                        return Err(CliError::invalid_arg(
                            lang.pick("--plates 盘号必须 >= 1", "--plates IDs must be >= 1"),
                            json,
                        ));
                    }
                    list.push(pid);
                }
                if list.is_empty() {
                    return Err(CliError::invalid_arg(
                        lang.pick("--plates 不能为空", "--plates cannot be empty"),
                        json,
                    ));
                }
                plates = Some(list);
            }
            "--enclosure" => enclosure = Some(take_v(&mut i)?),
            "--intent" => intent = Some(take_v(&mut i)?),
            "--ironing-scenario" => ironing_scenario = Some(take_v(&mut i)?),
            "--allow-uncalibrated-trial" if inline_v.is_none() => allow_uncalibrated_trial = true,
            "--context" => context = Some(PathBuf::from(take_v(&mut i)?)),
            "--package-dir" => package_dir = Some(PathBuf::from(take_v(&mut i)?)),
            "--offline" if inline_v.is_none() => offline = true,
            "--ui" | "--gui" if inline_v.is_none() => ui = true,
            "--no-cache" if inline_v.is_none() => no_cache = true,
            "--cache-ttl" => {
                let v = take_v(&mut i)?;
                match parse_human_duration_for_lang(&v, lang) {
                    Ok(Some(secs)) => cache_ttl_override = Some(secs),
                    Ok(None) => {
                        cache_ttl_override = Some(crate::cache_policy::DEFAULT_CACHE_TTL_SECS)
                    }
                    Err(e) => return Err(CliError::invalid_arg(e, json)),
                }
            }
            "--slicer-bin" => slicer_bin = Some(PathBuf::from(take_v(&mut i)?)),
            "--write-receipt" => write_receipt = Some(PathBuf::from(take_v(&mut i)?)),
            "--today" => {
                let v = take_v(&mut i)?;
                today = Some(parse_date_opt(&v, "--today", lang, json)?);
            }
            _ => {
                if a.starts_with('-') {
                    return Err(reject_unknown(a, lang, json));
                }
                files.push(PathBuf::from(a));
            }
        }
        i += 1;
    }

    if want_help {
        return Ok(Command::Help(HelpTopic::Audit));
    }
    if files.is_empty() {
        return Err(CliError::invalid_arg(
            lang.pick(
                "audit 需要至少提供一个 <file.3mf> 路径",
                "audit requires at least one <file.3mf> path",
            ),
            json,
        ));
    }
    if files.len() > 1 && write_receipt.is_some() {
        return Err(CliError::invalid_arg(
            lang.pick(
                "--write-receipt 仅支持单文件审计模式",
                "--write-receipt is only supported for a single file",
            ),
            json,
        ));
    }
    // If --package, --profile, or --policy-json is explicitly given without --track, default to production!
    if (package.is_some() || profile.is_some() || policy_json.is_some())
        && !args
            .iter()
            .any(|x| x == "--track" || x.starts_with("--track="))
    {
        track = "production".into();
    }

    Ok(Command::Audit(AuditArgs {
        files,
        track,
        package,
        profile,
        policy_json,
        ambient_json,
        with_cli,
        roundtrip,
        plates,
        enclosure,
        intent,
        ironing_scenario,
        allow_uncalibrated_trial,
        context,
        package_dir,
        offline,
        ui,
        no_cache,
        cache_ttl_override,
        slicer_bin,
        write_receipt,
        today,
    }))
}

fn parse_cache_sub(
    args: &[String],
    want_help: bool,
    lang: Lang,
    json: bool,
) -> Result<Command, CliError> {
    let mut pos: Vec<String> = Vec::new();
    let mut expired_only = false;
    for a in args {
        if a == "--expired-only" {
            expired_only = true;
        } else if a.starts_with('-') {
            return Err(reject_unknown(a, lang, json));
        } else {
            pos.push(a.clone());
        }
    }
    if want_help {
        if pos.len() > 2
            || pos
                .first()
                .is_some_and(|p| !matches!(p.as_str(), "status" | "ttl" | "max-size" | "clean"))
        {
            return Err(reject_unknown(&pos[0], lang, json));
        }
        return Ok(Command::Help(HelpTopic::Cache));
    }
    if pos.is_empty() || (pos.len() == 1 && pos[0] == "status") {
        if expired_only {
            return Err(CliError::invalid_arg(
                lang.pick(
                    "--expired-only 仅可与 `m3f cache clean` 同用",
                    "--expired-only can only be used with `m3f cache clean`",
                ),
                json,
            ));
        }
        return Ok(Command::Cache(CacheArgs {
            action: CacheAction::Status,
        }));
    }
    match pos[0].as_str() {
        "ttl" => {
            if expired_only || pos.len() > 2 {
                return Err(CliError::invalid_arg(
                    lang.pick(
                        "用法: m3f cache ttl [时长|default|never] (如 14d, 12h, 30m)",
                        "usage: m3f cache ttl [duration|default|never] (e.g. 14d, 12h, 30m)",
                    ),
                    json,
                ));
            }
            if pos.len() == 1 {
                Ok(Command::Cache(CacheArgs {
                    action: CacheAction::Ttl(None),
                }))
            } else {
                let parsed = parse_human_duration_for_lang(&pos[1], lang)
                    .map_err(|e| CliError::invalid_arg(e, json))?;
                Ok(Command::Cache(CacheArgs {
                    action: CacheAction::Ttl(Some(parsed)),
                }))
            }
        }
        "max-size" => {
            if expired_only || pos.len() > 2 {
                return Err(CliError::invalid_arg(
                    lang.pick(
                        "用法: m3f cache max-size [大小|default|unlimited] (如 256MB, 1GB)",
                        "usage: m3f cache max-size [size|default|unlimited] (e.g. 256MB, 1GB)",
                    ),
                    json,
                ));
            }
            if pos.len() == 1 {
                Ok(Command::Cache(CacheArgs {
                    action: CacheAction::MaxSize(None),
                }))
            } else {
                let parsed = parse_human_size_mb_for_lang(&pos[1], lang)
                    .map_err(|e| CliError::invalid_arg(e, json))?;
                Ok(Command::Cache(CacheArgs {
                    action: CacheAction::MaxSize(Some(parsed)),
                }))
            }
        }
        "clean" => {
            if pos.len() > 1 {
                return Err(reject_unknown(&pos[1], lang, json));
            }
            Ok(Command::Cache(CacheArgs {
                action: CacheAction::Clean { expired_only },
            }))
        }
        other => Err(CliError::invalid_arg(
            lang.pick(
                &format!("未知 cache 操作: {other} (可选: status | ttl | max-size | clean)"),
                &format!(
                    "unknown cache action: {other} (expected: status | ttl | max-size | clean)"
                ),
            ),
            json,
        )),
    }
}

fn parse_build_sub(
    args: &[String],
    want_help: bool,
    lang: Lang,
    json: bool,
) -> Result<Command, CliError> {
    let mut b = BuildArgs {
        inputs: Vec::new(),
        manifest: None,
        output: None,
        template: None,
        printer: None,
        hotend: None,
        plate: None,
        profile: None,
        context: None,
        enclosure: None,
        left_aux_fan: None,
        exhaust_kit: None,
        ventobox_replaces_left_aux: None,
        material: "PETG-CF".into(),
        stock_key: None,
        bed_type: "Engineering Plate".into(),
        bed_type_explicit: false,
        nozzle_diameter_mm: 0.40,
        nozzle_explicit: false,
        layer_height_mm: 0.20,
        layer_height_explicit: false,
        wall_loops: None,
        infill_pct: None,
        infill_pattern: "gyroid".into(),
        project_tag: "m3f".into(),
        title: None,
        bed_width_mm: 256.0,
        bed_depth_mm: 256.0,
        plate_size_explicit: false,
        step_tolerance_mm: crate::builder::step::DEFAULT_STEP_DEFLECTION_MM,
        auto_brim: true,
        auto_support: true,
        force_support: None,
        verify_interop: true,
        dry_run: false,
        offline: true,
        ui: false,
    };
    let mut after_dd = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if !after_dd && a == "--" {
            after_dd = true;
            i += 1;
            continue;
        }
        if after_dd {
            b.inputs.push(PathBuf::from(a));
            i += 1;
            continue;
        }
        let (k, inline_v) = match a.split_once('=') {
            Some((kk, vv)) if kk.starts_with("--") => (kk, Some(vv)),
            _ => (a, None),
        };
        let take_v = |idx: &mut usize| -> Result<String, CliError> {
            if let Some(v) = inline_v {
                Ok(v.to_string())
            } else {
                Ok(next_val(args, idx, k, lang, json)?.to_string())
            }
        };
        match k {
            "-o" | "--output" => b.output = Some(PathBuf::from(take_v(&mut i)?)),
            "--manifest" => b.manifest = Some(PathBuf::from(take_v(&mut i)?)),
            "--template" => b.template = Some(PathBuf::from(take_v(&mut i)?)),
            "--printer" => b.printer = Some(take_v(&mut i)?),
            "--hotend" => b.hotend = Some(take_v(&mut i)?),
            "--plate" => {
                let v = take_v(&mut i)?;
                b.plate = Some(v);
            }
            "--profile" => b.profile = Some(take_v(&mut i)?),
            "--context" => b.context = Some(PathBuf::from(take_v(&mut i)?)),
            "--enclosure" => b.enclosure = Some(take_v(&mut i)?),
            "--left-aux-fan" => {
                let v = take_v(&mut i)?;
                b.left_aux_fan = Some(parse_bool_toggle(&v, "--left-aux-fan", lang, json)?);
            }
            "--exhaust-kit" => {
                let v = take_v(&mut i)?;
                b.exhaust_kit = Some(parse_bool_toggle(&v, "--exhaust-kit", lang, json)?);
            }
            "--ventobox-replaces-left-aux" => {
                let v = take_v(&mut i)?;
                b.ventobox_replaces_left_aux = Some(parse_bool_toggle(
                    &v,
                    "--ventobox-replaces-left-aux",
                    lang,
                    json,
                )?);
            }
            "--step-tolerance" => {
                let v = take_v(&mut i)?;
                b.step_tolerance_mm = parse_f64_opt(&v, "--step-tolerance", lang, json)?;
                if b.step_tolerance_mm <= 0.0 || b.step_tolerance_mm > 5.0 {
                    return Err(CliError::invalid_arg(
                        lang.pick(
                            "--step-tolerance 须在 (0, 5.0] mm 范围内",
                            "--step-tolerance must be in (0, 5.0] mm",
                        ),
                        json,
                    ));
                }
            }
            "--material" => b.material = take_v(&mut i)?,
            "--stock" => b.stock_key = Some(take_v(&mut i)?),
            "--bed-type" => {
                let v = take_v(&mut i)?;
                b.plate = Some(v.clone());
                b.bed_type = v;
                b.bed_type_explicit = true;
            }
            "--nozzle" => {
                let v = take_v(&mut i)?;
                b.nozzle_diameter_mm = parse_f64_opt(&v, "--nozzle", lang, json)?;
                b.nozzle_explicit = true;
            }
            "--layer-height" => {
                let v = take_v(&mut i)?;
                b.layer_height_mm = parse_f64_opt(&v, "--layer-height", lang, json)?;
                b.layer_height_explicit = true;
            }
            "--wall-loops" => {
                let v = take_v(&mut i)?;
                b.wall_loops = Some(parse_usize_opt(&v, "--wall-loops", lang, json)?);
            }
            "--infill" => {
                let v = take_v(&mut i)?;
                let trimmed = v.trim().trim_end_matches('%');
                b.infill_pct = Some(parse_usize_opt(trimmed, "--infill", lang, json)?);
            }
            "--infill-pattern" => b.infill_pattern = take_v(&mut i)?,
            "--project-tag" => b.project_tag = take_v(&mut i)?,
            "--title" => b.title = Some(take_v(&mut i)?),
            "--plate-size" => {
                let v = take_v(&mut i)?;
                let sep = if v.contains('x') { 'x' } else { 'X' };
                let Some((ws, ds)) = v.split_once(sep) else {
                    return Err(CliError::invalid_arg(
                        lang.pick(
                            &format!("--plate-size 格式应为 WxD (如 256x256), 收到: {v}"),
                            &format!("--plate-size must be WxD (e.g. 256x256), got: {v}"),
                        ),
                        json,
                    ));
                };
                b.bed_width_mm = parse_f64_opt(ws, "--plate-size", lang, json)?;
                b.bed_depth_mm = parse_f64_opt(ds, "--plate-size", lang, json)?;
                b.plate_size_explicit = true;
                if b.bed_width_mm < 50.0 || b.bed_depth_mm < 50.0 {
                    return Err(CliError::invalid_arg(
                        lang.pick(
                            "--plate-size 必须 >= 50x50 mm",
                            "--plate-size must be >= 50x50 mm",
                        ),
                        json,
                    ));
                }
            }
            "--support" => {
                let v = take_v(&mut i)?.trim().to_ascii_lowercase();
                match v.as_str() {
                    "auto" => {
                        b.auto_support = true;
                        b.force_support = None;
                    }
                    "on" | "yes" | "true" | "1" => {
                        b.auto_support = true;
                        b.force_support = Some(true);
                    }
                    "off" | "no" | "false" | "0" => {
                        b.auto_support = false;
                        b.force_support = Some(false);
                    }
                    _ => {
                        return Err(CliError::invalid_arg(
                            lang.pick(
                                &format!("--support 仅支持 auto | on | off, 收到: {v}"),
                                &format!("--support expects auto | on | off, got: {v}"),
                            ),
                            json,
                        ));
                    }
                }
            }
            "--no-auto-brim" if inline_v.is_none() => b.auto_brim = false,
            "--no-verify" if inline_v.is_none() => b.verify_interop = false,
            "--dry-run" | "--plan" if inline_v.is_none() => b.dry_run = true,
            "--offline" if inline_v.is_none() => b.offline = true,
            "--ui" | "--gui" if inline_v.is_none() => b.ui = true,
            _ => {
                if a.starts_with('-') {
                    return Err(reject_unknown(a, lang, json));
                }
                b.inputs.push(PathBuf::from(a));
            }
        }
        i += 1;
    }
    if want_help {
        return Ok(Command::Help(HelpTopic::Build));
    }
    if b.inputs.is_empty() && b.manifest.is_none() {
        return Err(CliError::invalid_arg(
            lang.pick(
                "build 需要至少一个 .stl/.3mf/.step 模型文件或 --manifest <spec.json>",
                "build requires at least one .stl/.3mf/.step model file or --manifest <spec.json>",
            ),
            json,
        ));
    }
    if !b.dry_run && b.output.is_none() {
        return Err(CliError::invalid_arg(
            lang.pick(
                "请用 -o <out.bambu.3mf> 指定输出路径 (或加 --dry-run 仅预览方案)",
                "specify output path with -o <out.bambu.3mf> (or pass --dry-run to preview)",
            ),
            json,
        ));
    }
    Ok(Command::Build(b))
}

fn parse_record_sub(
    args: &[String],
    want_help: bool,
    lang: Lang,
    json: bool,
) -> Result<Command, CliError> {
    let mut rec = RecordArgs {
        dry_temp_c: 65.0,
        dry_hours: 8.0,
        sealed_container: true,
        ..RecordArgs::default()
    };
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let (k, inline_v) = match a.split_once('=') {
            Some((kk, vv)) if kk.starts_with("--") => (kk, Some(vv)),
            _ => (a, None),
        };
        let take_v = |idx: &mut usize| -> Result<String, CliError> {
            if let Some(v) = inline_v {
                Ok(v.to_string())
            } else {
                Ok(next_val(args, idx, k, lang, json)?.to_string())
            }
        };
        match k {
            "--context" => rec.context = Some(PathBuf::from(take_v(&mut i)?)),
            "--file" => rec.file = Some(PathBuf::from(take_v(&mut i)?)),
            "--dry" => rec.dry_key = Some(take_v(&mut i)?),
            "--dry-date" => rec.dry_date = Some(take_v(&mut i)?),
            "--dry-temp" => {
                let v = take_v(&mut i)?;
                rec.dry_temp_c = parse_f64_opt(&v, "--dry-temp", lang, json)?;
            }
            "--dry-hours" => {
                let v = take_v(&mut i)?;
                rec.dry_hours = parse_f64_opt(&v, "--dry-hours", lang, json)?;
            }
            "--sealed" if inline_v.is_none() => rec.sealed_container = true,
            "--open-air" if inline_v.is_none() => rec.sealed_container = false,
            "--calibration" => rec.cal_key = Some(take_v(&mut i)?),
            "--material-type" => rec.cal_material_type = Some(take_v(&mut i)?),
            "--flow" => {
                let v = take_v(&mut i)?;
                rec.cal_flow_ratio = Some(parse_f64_opt(&v, "--flow", lang, json)?);
            }
            "--pa-k" => {
                let v = take_v(&mut i)?;
                rec.cal_pa_k = Some(parse_f64_opt(&v, "--pa-k", lang, json)?);
            }
            "--nozzle-temp" | "--temp" => {
                let v = take_v(&mut i)?;
                rec.cal_temp_c = Some(parse_f64_opt(&v, k, lang, json)?);
            }
            "--mvs" => {
                let v = take_v(&mut i)?;
                rec.cal_mvs_mm3s = Some(parse_f64_opt(&v, "--mvs", lang, json)?);
            }
            "--verified-physical" | "--verified" if inline_v.is_none() => {
                rec.cal_verified_physical = true;
            }
            "--unverified" if inline_v.is_none() => {
                rec.cal_verified_physical = false;
            }
            "--enclosure" => rec.enclosure_state = Some(take_v(&mut i)?),
            "--plate" => rec.build_plate = Some(take_v(&mut i)?),
            "--intent" => rec.print_intent = Some(take_v(&mut i)?),
            "--tpu-external-spool" if inline_v.is_none() => rec.tpu_external_spool = true,
            "--nozzle-hrc" => {
                let v = take_v(&mut i)?;
                rec.nozzle_hrc = Some(parse_i32_opt(&v, "--nozzle-hrc", lang, json)?);
            }
            "--custom-material" => rec.custom_key = Some(take_v(&mut i)?),
            "--base-family" => rec.custom_base_family = Some(take_v(&mut i)?),
            "--temp-min" => {
                let v = take_v(&mut i)?;
                rec.custom_temp_min = Some(parse_f64_opt(&v, "--temp-min", lang, json)?);
            }
            "--temp-max" => {
                let v = take_v(&mut i)?;
                rec.custom_temp_max = Some(parse_f64_opt(&v, "--temp-max", lang, json)?);
            }
            "--hdt" => {
                let v = take_v(&mut i)?;
                rec.custom_hdt = Some(parse_f64_opt(&v, "--hdt", lang, json)?);
            }
            "--max-mvs" => {
                let v = take_v(&mut i)?;
                rec.custom_max_mvs = Some(parse_f64_opt(&v, "--max-mvs", lang, json)?);
            }
            "--fiber" if inline_v.is_none() => {
                rec.custom_is_fiber_filled = Some(true);
            }
            "--today" => {
                let v = take_v(&mut i)?;
                rec.today = Some(parse_date_opt(&v, "--today", lang, json)?);
            }
            _ => return Err(reject_unknown(a, lang, json)),
        }
        i += 1;
    }
    if want_help {
        return Ok(Command::Help(HelpTopic::Record));
    }
    if rec.context.is_none() && rec.file.is_none() {
        return Err(CliError::invalid_arg(
            lang.pick(
                "record 需要提供 --context <ledger.json> 或 --file <3mf>",
                "record requires --context <ledger.json> or --file <3mf>",
            ),
            json,
        ));
    }
    Ok(Command::Record(rec))
}

fn parse_solve_sub(
    args: &[String],
    want_help: bool,
    lang: Lang,
    json: bool,
) -> Result<Command, CliError> {
    let mut s = SolveArgs::default();
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let (k, inline_v) = match a.split_once('=') {
            Some((kk, vv)) if kk.starts_with("--") => (kk, Some(vv)),
            _ => (a, None),
        };
        let take_v = |idx: &mut usize| -> Result<String, CliError> {
            if let Some(v) = inline_v {
                Ok(v.to_string())
            } else {
                Ok(next_val(args, idx, k, lang, json)?.to_string())
            }
        };
        match k {
            "--printer" => s.printer = Some(take_v(&mut i)?),
            "--hotend" => s.hotend = Some(take_v(&mut i)?),
            "--plate" => {
                let v = take_v(&mut i)?;
                s.plate = Some(v);
            }
            "--profile" => s.profile = Some(take_v(&mut i)?),
            "--context" => s.context = Some(PathBuf::from(take_v(&mut i)?)),
            "--material" => s.material = take_v(&mut i)?,
            "--bed-type" => {
                let v = take_v(&mut i)?;
                s.plate = Some(v.clone());
                s.bed_type = v;
                s.bed_type_explicit = true;
            }
            "--nozzle" => {
                let v = take_v(&mut i)?;
                s.nozzle_diameter_mm = parse_f64_opt(&v, "--nozzle", lang, json)?;
                s.nozzle_explicit = true;
            }
            "--layer-height" => {
                let v = take_v(&mut i)?;
                s.layer_height_mm = parse_f64_opt(&v, "--layer-height", lang, json)?;
                s.layer_height_explicit = true;
            }
            "--heights" => {
                let v = take_v(&mut i)?;
                let mut hs = Vec::new();
                for part in v.split(',') {
                    let t = part.trim();
                    if t.is_empty() {
                        continue;
                    }
                    hs.push(parse_f64_opt(t, "--heights", lang, json)?);
                }
                if hs.is_empty() {
                    return Err(CliError::invalid_arg(
                        lang.pick("--heights 不能为空", "--heights cannot be empty"),
                        json,
                    ));
                }
                s.heights_mm = Some(hs);
            }
            "--bands" => {
                s.bands_spec = Some(take_v(&mut i)?);
            }
            "--input" | "-i" => {
                s.input_path = Some(PathBuf::from(take_v(&mut i)?));
            }
            "--mvs" => {
                let v = take_v(&mut i)?;
                s.max_volumetric_speed_mm3s = Some(parse_f64_opt(&v, "--mvs", lang, json)?);
            }
            "--base-iw-speed" => {
                let v = take_v(&mut i)?;
                s.base_iw_speed_mm_s = Some(parse_f64_opt(&v, "--base-iw-speed", lang, json)?);
            }
            "--base-sol-speed" => {
                let v = take_v(&mut i)?;
                s.base_sol_speed_mm_s = Some(parse_f64_opt(&v, "--base-sol-speed", lang, json)?);
            }
            "--base-sp-speed" => {
                let v = take_v(&mut i)?;
                s.base_sp_speed_mm_s = Some(parse_f64_opt(&v, "--base-sp-speed", lang, json)?);
            }
            "--base-gap-speed" => {
                let v = take_v(&mut i)?;
                s.base_gap_speed_mm_s = Some(parse_f64_opt(&v, "--base-gap-speed", lang, json)?);
            }
            "--base-iw-width" => {
                let v = take_v(&mut i)?;
                s.base_iw_width_mm = Some(parse_f64_opt(&v, "--base-iw-width", lang, json)?);
            }
            "--base-scarf-steps" => {
                let v = take_v(&mut i)?;
                let parsed = v.trim().parse::<i32>().map_err(|_| {
                    CliError::invalid_arg(format!("invalid --base-scarf-steps: {v:?}"), json)
                })?;
                s.base_scarf_steps = Some(parsed);
            }
            "--scarf-length" => {
                let v = take_v(&mut i)?;
                s.scarf_length_mm = Some(parse_f64_opt(&v, "--scarf-length", lang, json)?);
            }
            "--quality" => {
                let v = take_v(&mut i)?;
                s.vlh_quality = parse_f64_opt(&v, "--quality", lang, json)?;
            }
            "--smooth-radius" => {
                let v = take_v(&mut i)?;
                s.vlh_smooth_radius_mm = parse_f64_opt(&v, "--smooth-radius", lang, json)?;
            }
            "--keep-min" => {
                s.vlh_keep_min = true;
            }
            "--no-keep-min" => {
                s.vlh_keep_min = false;
            }
            "--emit-mode" => {
                s.vlh_emit_mode = take_v(&mut i)?;
            }
            "--line-width" => {
                let v = take_v(&mut i)?;
                s.line_width_mm = Some(parse_f64_opt(&v, "--line-width", lang, json)?);
            }
            "--nozzle-temp" => {
                let v = take_v(&mut i)?;
                s.nozzle_temp_c = Some(parse_f64_opt(&v, "--nozzle-temp", lang, json)?);
            }
            "--bed-temp" => {
                let v = take_v(&mut i)?;
                s.bed_temp_c = Some(parse_f64_opt(&v, "--bed-temp", lang, json)?);
            }
            "--flow" => {
                let v = take_v(&mut i)?;
                s.flow_ratio = Some(parse_f64_opt(&v, "--flow", lang, json)?);
            }
            "--span" => {
                let v = take_v(&mut i)?;
                s.span_mm = parse_f64_opt(&v, "--span", lang, json)?;
            }
            "--height" => {
                let v = take_v(&mut i)?;
                s.height_mm = parse_f64_opt(&v, "--height", lang, json)?;
            }
            "--angle" => {
                let v = take_v(&mut i)?;
                s.angle_deg = parse_f64_opt(&v, "--angle", lang, json)?;
            }
            "--speed" => {
                let v = take_v(&mut i)?;
                s.speed_mm_s = parse_f64_opt(&v, "--speed", lang, json)?;
            }
            "--fan-min" => {
                let v = take_v(&mut i)?;
                s.fan_min_pct = Some(parse_f64_opt(&v, "--fan-min", lang, json)?);
            }
            "--fan-max" => {
                let v = take_v(&mut i)?;
                s.fan_max_pct = Some(parse_f64_opt(&v, "--fan-max", lang, json)?);
            }
            "--aux-fan" => {
                let v = take_v(&mut i)?;
                s.aux_fan_pct = parse_f64_opt(&v, "--aux-fan", lang, json)?;
            }
            "--wall-loops" => {
                let v = take_v(&mut i)?;
                s.wall_loops = parse_usize_opt(&v, "--wall-loops", lang, json)?;
            }
            "--infill-pattern" => s.infill_pattern = take_v(&mut i)?,
            "--infill-density" => {
                let v = take_v(&mut i)?;
                s.infill_density = parse_f64_opt(&v, "--infill-density", lang, json)?;
            }
            "--service-temp" => {
                let v = take_v(&mut i)?;
                s.service_temp_c = parse_f64_opt(&v, "--service-temp", lang, json)?;
            }
            "--intent" => s.intent = take_v(&mut i)?,
            "--enclosure" => {
                s.enclosure_state = take_v(&mut i)?;
                s.enclosure_explicit = true;
            }
            "--min-layer-time" => {
                let v = take_v(&mut i)?;
                s.min_layer_time_s = Some(parse_f64_opt(&v, "--min-layer-time", lang, json)?);
            }
            "--part-min-x" => {
                let v = take_v(&mut i)?;
                s.part_min_x_mm = Some(parse_f64_opt(&v, "--part-min-x", lang, json)?);
            }
            "--right-occluded" if inline_v.is_none() => s.right_occluded = true,
            "--long-bridge" if inline_v.is_none() => s.has_long_bridge = true,
            "--left-aux-fan" => {
                let v = take_v(&mut i)?;
                s.left_aux_fan = Some(parse_bool_toggle(&v, "--left-aux-fan", lang, json)?);
            }
            "--exhaust-kit" => {
                let v = take_v(&mut i)?;
                s.exhaust_kit = Some(parse_bool_toggle(&v, "--exhaust-kit", lang, json)?);
            }
            "--ventobox-replaces-left-aux" => {
                let v = take_v(&mut i)?;
                s.ventobox_replaces_left_aux = Some(parse_bool_toggle(
                    &v,
                    "--ventobox-replaces-left-aux",
                    lang,
                    json,
                )?);
            }
            "--offline" if inline_v.is_none() => s.offline = true,
            _ => {
                if a.starts_with('-') {
                    return Err(reject_unknown(a, lang, json));
                }
                if s.solver.is_empty() {
                    s.solver = a.to_ascii_lowercase();
                } else {
                    return Err(reject_unknown(a, lang, json));
                }
            }
        }
        i += 1;
    }
    if want_help {
        return Ok(Command::Help(HelpTopic::Solve));
    }
    if s.solver.is_empty() {
        return Err(CliError::invalid_arg(
            lang.pick(
                "solve 需要指定求解器名称 (initial-layer-flow|bridge|vlh-safe-speed|overhang-cooling|interlayer-adhesion|safe-speed|scarf-seam|warping|tipping|delamination|buildup|chamber|airflow|hdt|ambient)",
                "solve requires a solver name (initial-layer-flow|bridge|vlh-safe-speed|overhang-cooling|interlayer-adhesion|safe-speed|scarf-seam|warping|tipping|delamination|buildup|chamber|airflow|hdt|ambient)",
            ),
            json,
        ));
    }
    Ok(Command::Solve(s))
}

fn parse_init_sub(
    args: &[String],
    want_help: bool,
    lang: Lang,
    json: bool,
) -> Result<Command, CliError> {
    let mut profile = "default".to_string();
    let mut use_tui = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        if a == "--profile" {
            profile = next_val(args, &mut i, a, lang, json)?.to_string();
        } else if let Some(v) = a.strip_prefix("--profile=") {
            profile = v.to_string();
        } else if a == "--tui" || a == "--terminal" {
            use_tui = true;
        } else if a == "--gui" || a == "--ui" {
            use_tui = false;
        } else {
            return Err(reject_unknown(a, lang, json));
        }
        i += 1;
    }
    if want_help {
        return Ok(Command::Help(HelpTopic::Hardware));
    }
    Ok(Command::Init { profile, use_tui })
}

fn parse_hardware_sub(
    args: &[String],
    want_help: bool,
    lang: Lang,
    json: bool,
) -> Result<Command, CliError> {
    if args.is_empty() {
        if want_help {
            return Ok(Command::Help(HelpTopic::Hardware));
        }
        return Ok(Command::Hardware(HardwareArgs {
            action: HardwareAction::Show { profile: None },
        }));
    }
    let first = args[0].as_str();
    let rest = &args[1..];
    if first.starts_with('-') {
        return Err(reject_unknown(first, lang, json));
    }
    match first {
        "show" | "status" => {
            let mut profile = None;
            let mut i = 0;
            while i < rest.len() {
                let a = rest[i].as_str();
                if a == "--profile" {
                    profile = Some(next_val(rest, &mut i, a, lang, json)?.to_string());
                } else if let Some(v) = a.strip_prefix("--profile=") {
                    profile = Some(v.to_string());
                } else if a.starts_with('-') {
                    return Err(reject_unknown(a, lang, json));
                } else if profile.is_none() {
                    profile = Some(a.to_string());
                } else {
                    return Err(reject_unknown(a, lang, json));
                }
                i += 1;
            }
            if want_help {
                return Ok(Command::Help(HelpTopic::Hardware));
            }
            Ok(Command::Hardware(HardwareArgs {
                action: HardwareAction::Show { profile },
            }))
        }
        "list" => {
            let mut printers = false;
            let mut hotends = false;
            let mut plates = false;
            for a in rest {
                match a.as_str() {
                    "--printers" => printers = true,
                    "--hotends" | "--nozzles" => hotends = true,
                    "--plates" => plates = true,
                    _ => return Err(reject_unknown(a, lang, json)),
                }
            }
            if want_help {
                return Ok(Command::Help(HelpTopic::Hardware));
            }
            if !printers && !hotends && !plates {
                printers = true;
                hotends = true;
                plates = true;
            }
            Ok(Command::Hardware(HardwareArgs {
                action: HardwareAction::List {
                    printers,
                    hotends,
                    plates,
                },
            }))
        }
        "setup" => {
            let mut profile = "default".to_string();
            let mut use_tui = false;
            let mut i = 0;
            while i < rest.len() {
                let a = rest[i].as_str();
                if a == "--profile" {
                    profile = next_val(rest, &mut i, a, lang, json)?.to_string();
                } else if let Some(v) = a.strip_prefix("--profile=") {
                    profile = v.to_string();
                } else if a == "--tui" || a == "--terminal" {
                    use_tui = true;
                } else if a == "--gui" || a == "--ui" {
                    use_tui = false;
                } else {
                    return Err(reject_unknown(a, lang, json));
                }
                i += 1;
            }
            if want_help {
                return Ok(Command::Help(HelpTopic::Hardware));
            }
            Ok(Command::Hardware(HardwareArgs {
                action: HardwareAction::Setup { profile, use_tui },
            }))
        }
        "set" => {
            let mut profile = "default".to_string();
            let mut printer: Option<String> = None;
            let mut hotend: Option<String> = None;
            let mut plate: Option<String> = None;
            let mut enclosure: Option<String> = None;
            let mut left_aux_fan: Option<bool> = None;
            let mut exhaust_kit: Option<bool> = None;
            let mut ventobox_replaces_left_aux: Option<bool> = None;
            let mut i = 0;
            while i < rest.len() {
                let a = rest[i].as_str();
                let (k, inline_v) = match a.split_once('=') {
                    Some((kk, vv)) if kk.starts_with("--") => (kk, Some(vv)),
                    _ => (a, None),
                };
                let take_v = |idx: &mut usize| -> Result<String, CliError> {
                    if let Some(v) = inline_v {
                        Ok(v.to_string())
                    } else {
                        Ok(next_val(rest, idx, k, lang, json)?.to_string())
                    }
                };
                match k {
                    "--profile" => profile = take_v(&mut i)?,
                    "--printer" => printer = Some(take_v(&mut i)?),
                    "--hotend" => hotend = Some(take_v(&mut i)?),
                    "--plate" | "--bed-type" => plate = Some(take_v(&mut i)?),
                    "--enclosure" => enclosure = Some(take_v(&mut i)?),
                    "--left-aux-fan" => {
                        let v = take_v(&mut i)?;
                        left_aux_fan = Some(parse_bool_toggle(&v, "--left-aux-fan", lang, json)?);
                    }
                    "--exhaust-kit" => {
                        let v = take_v(&mut i)?;
                        exhaust_kit = Some(parse_bool_toggle(&v, "--exhaust-kit", lang, json)?);
                    }
                    "--ventobox-replaces-left-aux" => {
                        let v = take_v(&mut i)?;
                        ventobox_replaces_left_aux = Some(parse_bool_toggle(
                            &v,
                            "--ventobox-replaces-left-aux",
                            lang,
                            json,
                        )?);
                    }
                    _ => return Err(reject_unknown(a, lang, json)),
                }
                i += 1;
            }
            if want_help {
                return Ok(Command::Help(HelpTopic::Hardware));
            }
            let (Some(printer), Some(hotend), Some(plate)) = (printer, hotend, plate) else {
                return Err(CliError::invalid_arg(
                    lang.pick(
                        "用法: m3f hardware set --printer <id> --hotend <id> --plate <id> [--profile <name>] [--left-aux-fan on|off] [--exhaust-kit on|off]",
                        "usage: m3f hardware set --printer <id> --hotend <id> --plate <id> [--profile <name>] [--left-aux-fan on|off] [--exhaust-kit on|off]",
                    ),
                    json,
                ));
            };
            Ok(Command::Hardware(HardwareArgs {
                action: HardwareAction::Set {
                    profile,
                    printer,
                    hotend,
                    plate,
                    enclosure,
                    left_aux_fan,
                    exhaust_kit,
                    ventobox_replaces_left_aux,
                },
            }))
        }
        "use" => {
            if want_help {
                return Ok(Command::Help(HelpTopic::Hardware));
            }
            if rest.len() != 1 || rest[0].starts_with('-') {
                return Err(CliError::invalid_arg(
                    lang.pick(
                        "用法: m3f hardware use <profile>",
                        "usage: m3f hardware use <profile>",
                    ),
                    json,
                ));
            }
            Ok(Command::Hardware(HardwareArgs {
                action: HardwareAction::Use {
                    profile: rest[0].clone(),
                },
            }))
        }
        "delete" | "rm" => {
            if want_help {
                return Ok(Command::Help(HelpTopic::Hardware));
            }
            if rest.len() != 1 || rest[0].starts_with('-') {
                return Err(CliError::invalid_arg(
                    lang.pick(
                        "用法: m3f hardware delete <profile>",
                        "usage: m3f hardware delete <profile>",
                    ),
                    json,
                ));
            }
            Ok(Command::Hardware(HardwareArgs {
                action: HardwareAction::Delete {
                    profile: rest[0].clone(),
                },
            }))
        }
        other => Err(CliError::invalid_arg(
            lang.pick(
                &format!(
                    "未知 hardware 子操作: {other} (可选: show | list | setup | set | use | delete)"
                ),
                &format!(
                    "unknown hardware action: {other} (expected: show | list | setup | set | use | delete)"
                ),
            ),
            json,
        )),
    }
}

fn parse_u16_opt(val: &str, flag: &str, lang: Lang, json: bool) -> Result<u16, CliError> {
    let parsed = val.trim().parse::<u16>().ok().filter(|&p| p >= 1);
    parsed.ok_or_else(|| {
        CliError::invalid_arg(
            lang.pick(
                &format!("{flag} 需要 1..65535 合法端口号, 收到: {val}"),
                &format!("{flag} requires a valid TCP port (1..65535), got: {val}"),
            ),
            json,
        )
    })
}

fn parse_ams_mapping_opt(val: &str, lang: Lang, json: bool) -> Result<Vec<i32>, CliError> {
    let mut out = Vec::new();
    for tok in val.split(',') {
        let t = tok.trim();
        if t.is_empty() {
            continue;
        }
        let n = t.parse::<i32>().map_err(|_| {
            CliError::invalid_arg(
                lang.pick(
                    &format!("--ams-mapping 需要逗号分隔的槽位编号 (如 0,1 或 254), 收到: {val}"),
                    &format!("--ams-mapping requires comma-separated tray indices (e.g. 0,1 or 254), got: {val}"),
                ),
                json,
            )
        })?;
        out.push(n);
    }
    if out.is_empty() {
        return Err(CliError::invalid_arg(
            lang.pick("--ams-mapping 不能为空", "--ams-mapping must not be empty"),
            json,
        ));
    }
    Ok(out)
}

fn parse_lan_sub(
    args: &[String],
    want_help: bool,
    lang: Lang,
    json: bool,
) -> Result<Command, CliError> {
    if args.is_empty() {
        if want_help {
            return Ok(Command::Help(HelpTopic::Lan));
        }
        return Ok(Command::Lan(LanArgs {
            action: LanAction::Show,
        }));
    }
    let sub = args[0].as_str();
    let rest = &args[1..];
    match sub {
        "show" | "status" => {
            if !rest.is_empty() {
                return Err(reject_unknown(&rest[0], lang, json));
            }
            if want_help {
                return Ok(Command::Help(HelpTopic::Lan));
            }
            Ok(Command::Lan(LanArgs {
                action: LanAction::Show,
            }))
        }
        "clear" | "reset" => {
            if !rest.is_empty() {
                return Err(reject_unknown(&rest[0], lang, json));
            }
            if want_help {
                return Ok(Command::Help(HelpTopic::Lan));
            }
            Ok(Command::Lan(LanArgs {
                action: LanAction::Clear,
            }))
        }
        "set" => {
            let mut host: Option<String> = None;
            let mut serial = String::new();
            let mut access_code: Option<String> = None;
            let mut ftps_port: u16 = 990;
            let mut mqtts_port: u16 = 8883;
            let mut remote_dir = String::new();
            let mut url_scheme = "ftp".to_string();
            let mut cert_sha256: Option<String> = None;
            let mut i = 0;
            while i < rest.len() {
                let a = rest[i].as_str();
                let (k, inline_v) = match a.split_once('=') {
                    Some((kk, vv)) if kk.starts_with("--") => (kk, Some(vv)),
                    _ => (a, None),
                };
                let take_v = |idx: &mut usize| -> Result<String, CliError> {
                    if let Some(v) = inline_v {
                        Ok(v.to_string())
                    } else {
                        Ok(next_val(rest, idx, k, lang, json)?.to_string())
                    }
                };
                match k {
                    "--host" | "--ip" => host = Some(take_v(&mut i)?),
                    "--serial" | "--sn" => serial = take_v(&mut i)?,
                    "--access-code" | "--code" => access_code = Some(take_v(&mut i)?),
                    "--ftps-port" => ftps_port = parse_u16_opt(&take_v(&mut i)?, k, lang, json)?,
                    "--mqtts-port" => mqtts_port = parse_u16_opt(&take_v(&mut i)?, k, lang, json)?,
                    "--remote-dir" => remote_dir = take_v(&mut i)?,
                    "--url-scheme" => url_scheme = take_v(&mut i)?,
                    "--cert-sha256" => cert_sha256 = Some(take_v(&mut i)?),
                    _ => return Err(reject_unknown(a, lang, json)),
                }
                i += 1;
            }
            if want_help {
                return Ok(Command::Help(HelpTopic::Lan));
            }
            let (Some(host), Some(access_code)) = (host, access_code) else {
                return Err(CliError::invalid_arg(
                    lang.pick(
                        "用法: m3f lan set --host <IP> --serial <SN> --access-code <8位码>",
                        "usage: m3f lan set --host <IP> --serial <SN> --access-code <8-digit>",
                    ),
                    json,
                ));
            };
            Ok(Command::Lan(LanArgs {
                action: LanAction::Set {
                    host,
                    serial,
                    access_code,
                    ftps_port,
                    mqtts_port,
                    remote_dir,
                    url_scheme,
                    cert_sha256,
                },
            }))
        }
        "test" | "ping" => {
            let mut host = None;
            let mut serial = None;
            let mut access_code = None;
            let mut mqtts_port = None;
            let mut cert_sha256 = None;
            let mut timeout_secs = 15u64;
            let mut i = 0;
            while i < rest.len() {
                let a = rest[i].as_str();
                let (k, inline_v) = match a.split_once('=') {
                    Some((kk, vv)) if kk.starts_with("--") => (kk, Some(vv)),
                    _ => (a, None),
                };
                let take_v = |idx: &mut usize| -> Result<String, CliError> {
                    if let Some(v) = inline_v {
                        Ok(v.to_string())
                    } else {
                        Ok(next_val(rest, idx, k, lang, json)?.to_string())
                    }
                };
                match k {
                    "--host" | "--ip" => host = Some(take_v(&mut i)?),
                    "--serial" | "--sn" => serial = Some(take_v(&mut i)?),
                    "--access-code" | "--code" => access_code = Some(take_v(&mut i)?),
                    "--mqtts-port" => {
                        mqtts_port = Some(parse_u16_opt(&take_v(&mut i)?, k, lang, json)?)
                    }
                    "--cert-sha256" => cert_sha256 = Some(take_v(&mut i)?),
                    "--timeout" => {
                        timeout_secs = parse_usize_opt(&take_v(&mut i)?, k, lang, json)? as u64
                    }
                    _ => return Err(reject_unknown(a, lang, json)),
                }
                i += 1;
            }
            if want_help {
                return Ok(Command::Help(HelpTopic::Lan));
            }
            Ok(Command::Lan(LanArgs {
                action: LanAction::Test {
                    host,
                    serial,
                    access_code,
                    mqtts_port,
                    cert_sha256,
                    timeout_secs,
                },
            }))
        }
        other => Err(CliError::invalid_arg(
            lang.pick(
                &format!("未知 lan 子操作: {other} (可选: show | set | test | clear)"),
                &format!("unknown lan action: {other} (expected: show | set | test | clear)"),
            ),
            json,
        )),
    }
}

fn parse_send_sub(
    args: &[String],
    want_help: bool,
    lang: Lang,
    json: bool,
) -> Result<Command, CliError> {
    let mut file: Option<PathBuf> = None;
    let mut plate: i32 = 1;
    let mut remote_name = None;
    let mut remote_dir = None;
    let mut host = None;
    let mut access_code = None;
    let mut ftps_port = None;
    let mut cert_sha256 = None;
    let mut slicer_bin = None;
    let mut profile = None;
    let mut skip_audit = false;
    let mut no_slice = false;
    let mut dry_run = false;
    let mut timeout_secs = 60u64;

    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let (k, inline_v) = match a.split_once('=') {
            Some((kk, vv)) if kk.starts_with("--") => (kk, Some(vv)),
            _ => (a, None),
        };
        let take_v = |idx: &mut usize| -> Result<String, CliError> {
            if let Some(v) = inline_v {
                Ok(v.to_string())
            } else {
                Ok(next_val(args, idx, k, lang, json)?.to_string())
            }
        };
        match k {
            "--plate" => plate = parse_usize_opt(&take_v(&mut i)?, k, lang, json)? as i32,
            "--remote-name" | "--remote" => remote_name = Some(take_v(&mut i)?),
            "--remote-dir" => remote_dir = Some(take_v(&mut i)?),
            "--host" | "--ip" => host = Some(take_v(&mut i)?),
            "--access-code" | "--code" => access_code = Some(take_v(&mut i)?),
            "--ftps-port" => ftps_port = Some(parse_u16_opt(&take_v(&mut i)?, k, lang, json)?),
            "--cert-sha256" => cert_sha256 = Some(take_v(&mut i)?),
            "--slicer-bin" => slicer_bin = Some(PathBuf::from(take_v(&mut i)?)),
            "--profile" => profile = Some(take_v(&mut i)?),
            "--skip-audit" => skip_audit = true,
            "--no-slice" => no_slice = true,
            "--dry-run" => dry_run = true,
            "--timeout" => timeout_secs = parse_usize_opt(&take_v(&mut i)?, k, lang, json)? as u64,
            _ if a.starts_with('-') => return Err(reject_unknown(a, lang, json)),
            _ => {
                if file.is_some() {
                    return Err(reject_unknown(a, lang, json));
                }
                file = Some(PathBuf::from(a));
            }
        }
        i += 1;
    }
    if want_help {
        return Ok(Command::Help(HelpTopic::Send));
    }
    let Some(file) = file else {
        return Err(CliError::invalid_arg(
            lang.pick(
                "用法: m3f send <model.3mf> [--plate N] [--host IP] [--dry-run]",
                "usage: m3f send <model.3mf> [--plate N] [--host IP] [--dry-run]",
            ),
            json,
        ));
    };
    Ok(Command::Send(SendArgs {
        file,
        plate,
        remote_name,
        remote_dir,
        host,
        access_code,
        ftps_port,
        cert_sha256,
        slicer_bin,
        profile,
        skip_audit,
        no_slice,
        dry_run,
        timeout_secs,
    }))
}

fn parse_print_sub(
    args: &[String],
    want_help: bool,
    lang: Lang,
    json: bool,
) -> Result<Command, CliError> {
    let mut file: Option<PathBuf> = None;
    let mut mode = PrintMode::Lan;
    let mut plate: i32 = 1;
    let mut remote_name = None;
    let mut remote_dir = None;
    let mut output_path = None;
    let mut url_scheme = None;
    let mut host = None;
    let mut serial = None;
    let mut access_code = None;
    let mut ftps_port = None;
    let mut mqtts_port = None;
    let mut cert_sha256 = None;
    let mut slicer_bin = None;
    let mut profile = None;
    let mut skip_audit = false;
    let mut force_ams = false;
    let mut use_ams = true;
    let mut ams_mapping = None;
    let mut bed_leveling = true;
    let mut flow_cali = false;
    let mut vibration_cali = false;
    let mut layer_inspect = false;
    let mut timelapse = false;
    let mut dry_run = false;
    let mut no_open = false;
    let mut timeout_secs = 60u64;

    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let (k, inline_v) = match a.split_once('=') {
            Some((kk, vv)) if kk.starts_with("--") => (kk, Some(vv)),
            _ => (a, None),
        };
        let take_v = |idx: &mut usize| -> Result<String, CliError> {
            if let Some(v) = inline_v {
                Ok(v.to_string())
            } else {
                Ok(next_val(args, idx, k, lang, json)?.to_string())
            }
        };
        match k {
            "--mode" => {
                let raw_m = take_v(&mut i)?.to_ascii_lowercase();
                mode = match raw_m.as_str() {
                    "lan" => PrintMode::Lan,
                    "connect" | "bambu-connect" => PrintMode::Connect,
                    _ => {
                        return Err(CliError::invalid_arg(
                            lang.pick(
                                &format!("未知打印模式: {raw_m} (可选: lan | connect)"),
                                &format!("unknown print mode: {raw_m} (expected: lan | connect)"),
                            ),
                            json,
                        ));
                    }
                };
            }
            "--plate" => plate = parse_usize_opt(&take_v(&mut i)?, k, lang, json)? as i32,
            "--remote-name" | "--remote" | "--name" => remote_name = Some(take_v(&mut i)?),
            "--remote-dir" => remote_dir = Some(take_v(&mut i)?),
            "-o" | "--output" => output_path = Some(PathBuf::from(take_v(&mut i)?)),
            "--url-scheme" => url_scheme = Some(take_v(&mut i)?),
            "--host" | "--ip" => host = Some(take_v(&mut i)?),
            "--serial" | "--sn" => serial = Some(take_v(&mut i)?),
            "--access-code" | "--code" => access_code = Some(take_v(&mut i)?),
            "--ftps-port" => ftps_port = Some(parse_u16_opt(&take_v(&mut i)?, k, lang, json)?),
            "--mqtts-port" => mqtts_port = Some(parse_u16_opt(&take_v(&mut i)?, k, lang, json)?),
            "--cert-sha256" => cert_sha256 = Some(take_v(&mut i)?),
            "--slicer-bin" => slicer_bin = Some(PathBuf::from(take_v(&mut i)?)),
            "--profile" => profile = Some(take_v(&mut i)?),
            "--ams-mapping" => {
                ams_mapping = Some(parse_ams_mapping_opt(&take_v(&mut i)?, lang, json)?)
            }
            "--no-ams" | "--external-spool" => use_ams = false,
            "--force-ams" => force_ams = true,
            "--skip-audit" => skip_audit = true,
            "--no-bed-leveling" => bed_leveling = false,
            "--bed-leveling" => bed_leveling = true,
            "--flow-cali" => flow_cali = true,
            "--vibration-cali" => vibration_cali = true,
            "--layer-inspect" => layer_inspect = true,
            "--timelapse" => timelapse = true,
            "--dry-run" => dry_run = true,
            "--no-open" => no_open = true,
            "--timeout" => timeout_secs = parse_usize_opt(&take_v(&mut i)?, k, lang, json)? as u64,
            _ if a.starts_with('-') => return Err(reject_unknown(a, lang, json)),
            _ => {
                if file.is_some() {
                    return Err(reject_unknown(a, lang, json));
                }
                file = Some(PathBuf::from(a));
            }
        }
        i += 1;
    }
    if want_help {
        return Ok(Command::Help(HelpTopic::Print));
    }
    let Some(file) = file else {
        return Err(CliError::invalid_arg(
            lang.pick(
                "用法: m3f print <model.3mf> [--mode lan|connect] [--plate N] [--dry-run]",
                "usage: m3f print <model.3mf> [--mode lan|connect] [--plate N] [--dry-run]",
            ),
            json,
        ));
    };
    Ok(Command::Print(PrintArgs {
        file,
        mode,
        plate,
        remote_name,
        remote_dir,
        output_path,
        url_scheme,
        host,
        serial,
        access_code,
        ftps_port,
        mqtts_port,
        cert_sha256,
        slicer_bin,
        profile,
        skip_audit,
        force_ams,
        use_ams,
        ams_mapping,
        bed_leveling,
        flow_cali,
        vibration_cali,
        layer_inspect,
        timelapse,
        dry_run,
        no_open,
        timeout_secs,
    }))
}

fn parse_watch_sub(
    args: &[String],
    want_help: bool,
    lang: Lang,
    json: bool,
) -> Result<Command, CliError> {
    let mut host = None;
    let mut serial = None;
    let mut access_code = None;
    let mut mqtts_port = None;
    let mut cert_sha256 = None;
    let mut once = false;
    let mut interval_secs = 2u64;
    let mut timeout_secs = 15u64;

    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        let (k, inline_v) = match a.split_once('=') {
            Some((kk, vv)) if kk.starts_with("--") => (kk, Some(vv)),
            _ => (a, None),
        };
        let take_v = |idx: &mut usize| -> Result<String, CliError> {
            if let Some(v) = inline_v {
                Ok(v.to_string())
            } else {
                Ok(next_val(args, idx, k, lang, json)?.to_string())
            }
        };
        match k {
            "--host" | "--ip" => host = Some(take_v(&mut i)?),
            "--serial" | "--sn" => serial = Some(take_v(&mut i)?),
            "--access-code" | "--code" => access_code = Some(take_v(&mut i)?),
            "--mqtts-port" => mqtts_port = Some(parse_u16_opt(&take_v(&mut i)?, k, lang, json)?),
            "--cert-sha256" => cert_sha256 = Some(take_v(&mut i)?),
            "--once" => once = true,
            "--interval" => {
                interval_secs = parse_usize_opt(&take_v(&mut i)?, k, lang, json)? as u64
            }
            "--timeout" => timeout_secs = parse_usize_opt(&take_v(&mut i)?, k, lang, json)? as u64,
            _ => return Err(reject_unknown(a, lang, json)),
        }
        i += 1;
    }
    if want_help {
        return Ok(Command::Help(HelpTopic::Watch));
    }
    Ok(Command::Watch(WatchArgs {
        host,
        serial,
        access_code,
        mqtts_port,
        cert_sha256,
        once,
        interval_secs,
        timeout_secs,
    }))
}
