//! Zero-dependency deterministic argument parser for `m3f`.
//!
//! Validates ALL arguments before acting on `--help` / `--version` so unknown flags,
//! malformed `--json=...`, or invalid positional arguments always fail with
//! `INVALID_ARGUMENT` while honoring `--json` and `--lang` anywhere on the command line.

use std::path::PathBuf;

use chrono::NaiveDate;

use crate::cli::help::HelpTopic;
use crate::i18n::{Lang, LangPref, resolve_lang};

#[derive(Debug, Clone)]
pub struct CliError {
    pub code: &'static str,
    pub message: String,
    pub exit_code: i32,
    pub json: bool,
}

impl CliError {
    #[must_use]
    pub fn invalid_arg(message: impl Into<String>, json: bool) -> Self {
        Self {
            code: "INVALID_ARGUMENT",
            message: message.into(),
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
        file: PathBuf,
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
    Record(RecordArgs),
    Solve(SolveArgs),
}

#[derive(Debug, Clone)]
pub struct AuditArgs {
    pub file: PathBuf,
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
    pub no_cache: bool,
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
    pub material: String,
    pub bed_type: String,
    pub nozzle_diameter_mm: f64,
    pub layer_height_mm: f64,
    pub heights_mm: Option<Vec<f64>>,
    pub line_width_mm: f64,
    pub nozzle_temp_c: Option<f64>,
    pub bed_temp_c: Option<f64>,
    pub flow_ratio: f64,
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
    pub offline: bool,
}

impl Default for SolveArgs {
    fn default() -> Self {
        Self {
            solver: String::new(),
            material: "PETG-CF".into(),
            bed_type: "Engineering Plate".into(),
            nozzle_diameter_mm: 0.40,
            layer_height_mm: 0.20,
            heights_mm: None,
            line_width_mm: 0.45,
            nozzle_temp_c: None,
            bed_temp_c: None,
            flow_ratio: 0.98,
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
        "lang" => parse_lang_sub(sub_args, g.want_help, lang, json)?,
        "doctor" => parse_doctor_sub(sub_args, g.want_help, lang, json)?,
        "materials" => parse_materials_sub(sub_args, g.want_help, lang, json)?,
        "interop" => parse_interop_sub(sub_args, g.want_help, lang, json)?,
        "roundtrip" => parse_roundtrip_sub(sub_args, g.want_help, lang, json)?,
        "receipt" => parse_receipt_sub(sub_args, g.want_help, lang, json)?,
        "audit" => parse_audit_sub(sub_args, g.want_help, lang, json)?,
        "record" => parse_record_sub(sub_args, g.want_help, lang, json)?,
        "solve" => parse_solve_sub(sub_args, g.want_help, lang, json)?,
        other => {
            return Err(CliError::invalid_arg(
                lang.pick(
                    &format!("未知子命令: {other} (运行 `m3f --help` 查看可用命令)"),
                    &format!("unknown command: {other} (run `m3f --help` for usage)"),
                ),
                json,
            ));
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
    let mut file: Option<PathBuf> = None;
    let mut max_mb: u64 = 512;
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
        } else if file.is_none() {
            file = Some(PathBuf::from(a));
        } else {
            return Err(reject_unknown(a, lang, json));
        }
        i += 1;
    }
    if want_help {
        return Ok(Command::Help(HelpTopic::Interop));
    }
    let file = file.ok_or_else(|| {
        CliError::invalid_arg(
            lang.pick(
                "interop 需要提供 <file.3mf> 路径",
                "interop requires a <file.3mf> path",
            ),
            json,
        )
    })?;
    Ok(Command::Interop {
        file,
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
    let mut file: Option<PathBuf> = None;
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
    let mut no_cache = false;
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
            if file.is_none() {
                file = Some(PathBuf::from(a));
                i += 1;
                continue;
            }
            return Err(reject_unknown(a, lang, json));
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
            "--no-cache" if inline_v.is_none() => no_cache = true,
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
                if file.is_none() {
                    file = Some(PathBuf::from(a));
                } else {
                    return Err(reject_unknown(a, lang, json));
                }
            }
        }
        i += 1;
    }

    if want_help {
        return Ok(Command::Help(HelpTopic::Audit));
    }
    let file = file.ok_or_else(|| {
        CliError::invalid_arg(
            lang.pick(
                "audit 需要提供 <file.3mf> 路径",
                "audit requires a <file.3mf> path",
            ),
            json,
        )
    })?;
    // If --package, --profile, or --policy-json is explicitly given without --track, default to production!
    if (package.is_some() || profile.is_some() || policy_json.is_some())
        && !args
            .iter()
            .any(|x| x == "--track" || x.starts_with("--track="))
    {
        track = "production".into();
    }

    Ok(Command::Audit(AuditArgs {
        file,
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
        no_cache,
        slicer_bin,
        write_receipt,
        today,
    }))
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
            "--material" => s.material = take_v(&mut i)?,
            "--bed-type" => s.bed_type = take_v(&mut i)?,
            "--nozzle" => {
                let v = take_v(&mut i)?;
                s.nozzle_diameter_mm = parse_f64_opt(&v, "--nozzle", lang, json)?;
            }
            "--layer-height" => {
                let v = take_v(&mut i)?;
                s.layer_height_mm = parse_f64_opt(&v, "--layer-height", lang, json)?;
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
            "--line-width" => {
                let v = take_v(&mut i)?;
                s.line_width_mm = parse_f64_opt(&v, "--line-width", lang, json)?;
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
                s.flow_ratio = parse_f64_opt(&v, "--flow", lang, json)?;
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
            "--enclosure" => s.enclosure_state = take_v(&mut i)?,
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
                "solve 需要指定求解器名称 (initial-layer-flow|bridge|vlh-safe-speed|overhang-cooling|interlayer-adhesion|safe-speed|scarf-seam|warping|tipping|delamination|buildup|chamber|hdt|ambient)",
                "solve requires a solver name (initial-layer-flow|bridge|vlh-safe-speed|overhang-cooling|interlayer-adhesion|safe-speed|scarf-seam|warping|tipping|delamination|buildup|chamber|hdt|ambient)",
            ),
            json,
        ));
    }
    Ok(Command::Solve(s))
}
