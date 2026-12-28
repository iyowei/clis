//! CLI argument parsing, Rayon thread pool wiring, and command execution.

pub mod help;
pub mod ui;

use std::io::Read as _;
use std::path::PathBuf;

use serde_json::{Value, json};

use crate::cache::{
    format_bytes_human, format_duration_human, inspect_cache, load_cache_config,
    parse_duration_secs_for_lang, parse_max_size_mb_for_lang, prune_cache, resolve_cache_dir,
    resolve_cache_policy, save_cache_config,
};
use crate::cli::help::{HelpTopic, VERSION, render_help};
use crate::cli::ui::{
    format_error_block, gauge_bar, header_lines, kv_line, neutral_line, ok_line, pad_end_display,
    paint, sanitize_cli_text, stderr_allows_color, suggest_command, warn_line,
};
use crate::i18n::{
    Lang, LangPref, config_dir, lang_config_path, resolve_lang, resolve_lang_detail,
    save_lang_pref, stdout_allows_color,
};
use crate::io_util::read_bounded_utf8;
use crate::kernels::fea::{SectionFeaRequest, solve_section_fea};
use crate::kernels::kinematics::{
    DofConstraintsRequest, PokaYokeRequest, analyze_dof_constraints, check_poka_yoke_symmetry,
};
use crate::kernels::retention::{
    EnvironmentProfileRequest, FastenerRetentionRequest, ServiceRetentionRequest,
    VirtualDrop26Request, audit_environment_profile, audit_fastener_retention,
    audit_in_service_retention, audit_virtual_drop_26,
};
use crate::kernels::tolerance::{
    LinearStackupRequest, MonteCarloRequest, UncertaintyRequest, audit_measurement_uncertainty,
    run_tolerance_monte_carlo, solve_linear_stackup,
};

const KNOWN_COMMANDS: &[&str] = &[
    "tolerance",
    "kinematics",
    "retention",
    "fea",
    "serve",
    "doctor",
    "cache",
    "lang",
];

#[derive(Debug)]
pub struct CliError {
    pub code: &'static str,
    pub message: String,
    pub exit_code: i32,
    pub json: bool,
}

#[derive(Debug)]
pub struct ExecOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
}

impl ExecOutput {
    #[must_use]
    pub fn ok_text(stdout: String) -> Self {
        Self {
            stdout,
            stderr: String::new(),
            exit_code: 0,
        }
    }

    #[must_use]
    pub fn ok_json(val: &serde_json::Value) -> Self {
        Self {
            stdout: serde_json::to_string(val).unwrap_or_else(|_| "{\"ok\":true}".into()),
            stderr: String::new(),
            exit_code: 0,
        }
    }

    #[must_use]
    pub fn err(code: &str, message: &str, exit_code: i32, json_mode: bool) -> Self {
        let clean = sanitize_cli_text(message);
        let stderr = if json_mode {
            serde_json::to_string(&json!({
                "ok": false,
                "error": { "code": code, "message": clean }
            }))
            .unwrap_or_else(|_| format!("{{\"ok\":false,\"error\":{{\"code\":\"{code}\"}}}}"))
        } else {
            format_error_block(&clean, stderr_allows_color(), None)
        };
        Self {
            stdout: String::new(),
            stderr,
            exit_code,
        }
    }
}

#[derive(Debug)]
pub enum MechOp {
    ToleranceMonteCarlo,
    ToleranceStackup,
    ToleranceUncertainty,
    KinematicsDof,
    KinematicsPokaYoke,
    RetentionService,
    RetentionFastener,
    RetentionEnvironment,
    RetentionDrop26,
    FeaSection,
}

#[derive(Debug)]
pub enum Command {
    Help(HelpTopic),
    Version,
    Doctor,
    Cache(CacheAction),
    Lang(Option<LangPref>),
    Serve,
    RunOp { op: MechOp, input: Option<PathBuf> },
}

#[derive(Debug)]
pub enum CacheAction {
    Status,
    Ttl(Option<String>),
    MaxSize(Option<String>),
    Clean { expired_only: bool },
}

#[derive(Debug)]
pub struct ParsedCli {
    pub command: Command,
    pub json: bool,
    pub lang_override: Option<LangPref>,
    pub jobs: usize,
}

#[must_use]
pub fn prescan_output_prefs(args: &[String]) -> (bool, Option<LangPref>) {
    let mut json = false;
    let mut lang = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => json = true,
            "--lang" if i + 1 < args.len() => {
                lang = LangPref::parse(&args[i + 1]).ok();
                i += 1;
            }
            s if s.starts_with("--lang=") => {
                lang = LangPref::parse(&s["--lang=".len()..]).ok();
            }
            _ => {}
        }
        i += 1;
    }
    (json, lang)
}

pub fn parse_args(args: &[String]) -> Result<ParsedCli, CliError> {
    let (json_hint, lang_hint) = prescan_output_prefs(args);
    let err_lang = resolve_lang(lang_hint);
    let mut json = false;
    let mut lang_override = None;
    let mut jobs: usize = 0;
    let mut rest: Vec<&str> = Vec::new();

    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "--json" => json = true,
            "--lang" => {
                i += 1;
                if i >= args.len() {
                    return Err(CliError {
                        code: "INVALID_ARGUMENT",
                        message: err_lang
                            .pick("缺少 --lang 参数值", "missing value for --lang")
                            .into(),
                        exit_code: 1,
                        json: json_hint,
                    });
                }
                lang_override = Some(LangPref::parse(&args[i]).map_err(|e| CliError {
                    code: "INVALID_ARGUMENT",
                    message: e,
                    exit_code: 1,
                    json: json_hint,
                })?);
            }
            s if s.starts_with("--lang=") => {
                lang_override =
                    Some(
                        LangPref::parse(&s["--lang=".len()..]).map_err(|e| CliError {
                            code: "INVALID_ARGUMENT",
                            message: e,
                            exit_code: 1,
                            json: json_hint,
                        })?,
                    );
            }
            "-j" | "--jobs" => {
                i += 1;
                if i >= args.len() {
                    return Err(CliError {
                        code: "INVALID_ARGUMENT",
                        message: err_lang
                            .pick("缺少 --jobs 参数值", "missing value for --jobs")
                            .into(),
                        exit_code: 1,
                        json: json_hint,
                    });
                }
                jobs = args[i].parse().map_err(|_| CliError {
                    code: "INVALID_ARGUMENT",
                    message: err_lang
                        .pick(
                            &format!("非法 --jobs 线程数: {}", args[i]),
                            &format!("invalid --jobs value: {}", args[i]),
                        )
                        .into(),
                    exit_code: 1,
                    json: json_hint,
                })?;
            }
            s if s.starts_with("--jobs=") => {
                let raw = &s["--jobs=".len()..];
                jobs = raw.parse().map_err(|_| CliError {
                    code: "INVALID_ARGUMENT",
                    message: err_lang
                        .pick(
                            &format!("非法 --jobs 线程数: {raw}"),
                            &format!("invalid --jobs value: {raw}"),
                        )
                        .into(),
                    exit_code: 1,
                    json: json_hint,
                })?;
            }
            _ => rest.push(a),
        }
        i += 1;
    }

    if rest.is_empty() {
        return Ok(ParsedCli {
            command: Command::Help(HelpTopic::Root),
            json,
            lang_override,
            jobs,
        });
    }
    if rest[0] == "-h" || rest[0] == "--help" {
        if rest.len() > 1 {
            return Err(CliError {
                code: "INVALID_ARGUMENT",
                message: err_lang
                    .pick(
                        &format!("未知参数: {}", rest[1]),
                        &format!("unknown argument: {}", rest[1]),
                    )
                    .into(),
                exit_code: 1,
                json: json_hint,
            });
        }
        return Ok(ParsedCli {
            command: Command::Help(HelpTopic::Root),
            json,
            lang_override,
            jobs,
        });
    }
    if rest[0] == "-V" || rest[0] == "--version" {
        if rest.len() > 1 {
            return Err(CliError {
                code: "INVALID_ARGUMENT",
                message: err_lang
                    .pick(
                        &format!("未知参数: {}", rest[1]),
                        &format!("unknown argument: {}", rest[1]),
                    )
                    .into(),
                exit_code: 1,
                json: json_hint,
            });
        }
        return Ok(ParsedCli {
            command: Command::Version,
            json,
            lang_override,
            jobs,
        });
    }

    let sub = rest[0];
    let sub_args = &rest[1..];
    let wants_help = sub_args.iter().any(|&a| a == "-h" || a == "--help");

    let command = match sub {
        "tolerance" => parse_op_sub(
            sub_args,
            wants_help,
            HelpTopic::Tolerance,
            &[
                ("montecarlo", MechOp::ToleranceMonteCarlo),
                ("mc", MechOp::ToleranceMonteCarlo),
                ("stackup", MechOp::ToleranceStackup),
                ("uncertainty", MechOp::ToleranceUncertainty),
                ("tur", MechOp::ToleranceUncertainty),
            ],
            "tolerance",
            err_lang,
            json_hint,
        )?,
        "kinematics" => parse_op_sub(
            sub_args,
            wants_help,
            HelpTopic::Kinematics,
            &[
                ("dof", MechOp::KinematicsDof),
                ("poka-yoke", MechOp::KinematicsPokaYoke),
                ("poka_yoke", MechOp::KinematicsPokaYoke),
            ],
            "kinematics",
            err_lang,
            json_hint,
        )?,
        "retention" => parse_op_sub(
            sub_args,
            wants_help,
            HelpTopic::Retention,
            &[
                ("service", MechOp::RetentionService),
                ("fastener", MechOp::RetentionFastener),
                ("environment", MechOp::RetentionEnvironment),
                ("env", MechOp::RetentionEnvironment),
                ("drop26", MechOp::RetentionDrop26),
                ("drop", MechOp::RetentionDrop26),
            ],
            "retention",
            err_lang,
            json_hint,
        )?,
        "fea" => parse_op_sub(
            sub_args,
            wants_help,
            HelpTopic::Fea,
            &[("section", MechOp::FeaSection)],
            "fea",
            err_lang,
            json_hint,
        )?,
        "serve" => {
            if wants_help {
                Command::Help(HelpTopic::Root)
            } else if !sub_args.is_empty() {
                return Err(CliError {
                    code: "INVALID_ARGUMENT",
                    message: err_lang
                        .pick(
                            &format!("serve 不支持参数: {}", sub_args[0]),
                            &format!("unknown option for serve: {}", sub_args[0]),
                        )
                        .into(),
                    exit_code: 1,
                    json: json_hint,
                });
            } else {
                Command::Serve
            }
        }
        "doctor" => {
            if wants_help {
                Command::Help(HelpTopic::Doctor)
            } else if !sub_args.is_empty() {
                return Err(CliError {
                    code: "INVALID_ARGUMENT",
                    message: err_lang
                        .pick(
                            &format!("doctor 不支持参数: {}", sub_args[0]),
                            &format!("unknown option for doctor: {}", sub_args[0]),
                        )
                        .into(),
                    exit_code: 1,
                    json: json_hint,
                });
            } else {
                Command::Doctor
            }
        }
        "cache" => {
            if wants_help {
                Command::Help(HelpTopic::Cache)
            } else {
                parse_cache_sub(sub_args, err_lang, json_hint)?
            }
        }
        "lang" => {
            if wants_help {
                for &arg in sub_args {
                    if arg != "-h" && arg != "--help" {
                        return Err(CliError {
                            code: "INVALID_ARGUMENT",
                            message: err_lang
                                .pick(
                                    &format!("lang 未知参数: {arg}"),
                                    &format!("unexpected argument for lang: {arg}"),
                                )
                                .into(),
                            exit_code: 1,
                            json: json_hint,
                        });
                    }
                }
                Command::Help(HelpTopic::Lang)
            } else if sub_args.is_empty() {
                Command::Lang(None)
            } else if sub_args.len() == 1 {
                let p = LangPref::parse(sub_args[0]).map_err(|e| CliError {
                    code: "INVALID_ARGUMENT",
                    message: e,
                    exit_code: 1,
                    json: json_hint,
                })?;
                Command::Lang(Some(p))
            } else {
                return Err(CliError {
                    code: "INVALID_ARGUMENT",
                    message: err_lang
                        .pick(
                            &format!("lang 多余参数: {}", sub_args[1]),
                            &format!("unexpected argument for lang: {}", sub_args[1]),
                        )
                        .into(),
                    exit_code: 1,
                    json: json_hint,
                });
            }
        }
        other => {
            let suggestion = suggest_command(other, KNOWN_COMMANDS);
            let msg = match (err_lang, suggestion) {
                (Lang::Zh, Some(s)) => format!("未知命令或参数 '{other}' (你是不是想输入 '{s}'?)"),
                (Lang::En, Some(s)) => {
                    format!("unknown command or option '{other}' (did you mean '{s}'?)")
                }
                (Lang::Zh, None) => format!("未知命令或参数 '{other}'"),
                (Lang::En, None) => format!("unknown command or option '{other}'"),
            };
            return Err(CliError {
                code: "INVALID_ARGUMENT",
                message: msg,
                exit_code: 1,
                json: json_hint,
            });
        }
    };

    Ok(ParsedCli {
        command,
        json,
        lang_override,
        jobs,
    })
}

fn parse_cache_sub(args: &[&str], err_lang: Lang, json_hint: bool) -> Result<Command, CliError> {
    if args.is_empty() {
        return Ok(Command::Cache(CacheAction::Status));
    }
    if args[0] == "status" {
        if args.len() > 1 {
            return Err(CliError {
                code: "INVALID_ARGUMENT",
                message: err_lang
                    .pick(
                        &format!("cache status 不支持额外参数: {}", args[1]),
                        &format!("unexpected argument for cache status: {}", args[1]),
                    )
                    .into(),
                exit_code: 1,
                json: json_hint,
            });
        }
        return Ok(Command::Cache(CacheAction::Status));
    }
    match args[0] {
        "ttl" => {
            if args.len() > 2 {
                return Err(CliError {
                    code: "INVALID_ARGUMENT",
                    message: err_lang
                        .pick(
                            &format!("cache ttl 多余参数: {}", args[2]),
                            &format!("unexpected argument for cache ttl: {}", args[2]),
                        )
                        .into(),
                    exit_code: 1,
                    json: json_hint,
                });
            }
            Ok(Command::Cache(CacheAction::Ttl(
                args.get(1).map(|s| (*s).to_string()),
            )))
        }
        "max-size" | "maxsize" => {
            if args.len() > 2 {
                return Err(CliError {
                    code: "INVALID_ARGUMENT",
                    message: err_lang
                        .pick(
                            &format!("cache max-size 多余参数: {}", args[2]),
                            &format!("unexpected argument for cache max-size: {}", args[2]),
                        )
                        .into(),
                    exit_code: 1,
                    json: json_hint,
                });
            }
            Ok(Command::Cache(CacheAction::MaxSize(
                args.get(1).map(|s| (*s).to_string()),
            )))
        }
        "clean" | "clear" | "prune" => {
            let mut expired_only = false;
            for &extra in &args[1..] {
                if extra == "--expired-only" {
                    expired_only = true;
                } else {
                    return Err(CliError {
                        code: "INVALID_ARGUMENT",
                        message: err_lang
                            .pick(
                                &format!("cache clean 未知选项: {extra}"),
                                &format!("unknown option for cache clean: {extra}"),
                            )
                            .into(),
                        exit_code: 1,
                        json: json_hint,
                    });
                }
            }
            Ok(Command::Cache(CacheAction::Clean { expired_only }))
        }
        other => Err(CliError {
            code: "INVALID_ARGUMENT",
            message: err_lang
                .pick(
                    &format!("未知缓存操作: {other} (可选: status | ttl | max-size | clean)"),
                    &format!(
                        "unknown cache action: {other} (expected: status | ttl | max-size | clean)"
                    ),
                )
                .into(),
            exit_code: 1,
            json: json_hint,
        }),
    }
}

pub fn execute(parsed: &ParsedCli) -> ExecOutput {
    if parsed.jobs > 0
        && let Ok(pool) = rayon::ThreadPoolBuilder::new()
            .num_threads(parsed.jobs)
            .build()
    {
        return pool.install(|| execute_inner(parsed));
    }
    execute_inner(parsed)
}

fn execute_inner(parsed: &ParsedCli) -> ExecOutput {
    let lang = resolve_lang(parsed.lang_override);
    match &parsed.command {
        Command::Version => {
            if parsed.json {
                ExecOutput::ok_json(&json!({ "ok": true, "version": VERSION }))
            } else {
                ExecOutput::ok_text(VERSION.to_string())
            }
        }
        Command::Help(topic) => {
            let text = render_help(*topic, lang, !parsed.json && stdout_allows_color());
            if parsed.json {
                ExecOutput::ok_json(&json!({ "ok": true, "help": text }))
            } else {
                ExecOutput::ok_text(text)
            }
        }
        Command::Doctor => run_doctor(lang, parsed.json),
        Command::Cache(act) => run_cache(act, lang, parsed.json),
        Command::Lang(pref) => run_lang(parsed.lang_override, *pref, parsed.json),
        Command::Serve => match crate::serve::run_serve_loop() {
            Ok(()) => ExecOutput::ok_text(String::new()),
            Err(e) => ExecOutput::err("SERVE_ERROR", &e, 1, parsed.json),
        },
        Command::RunOp { op, input } => run_mech_op(op, input.as_deref(), lang, parsed.json),
    }
}

fn parse_op_sub(
    args: &[&str],
    wants_help: bool,
    topic: HelpTopic,
    table: &[(&str, MechOp)],
    group_name: &str,
    err_lang: Lang,
    json_hint: bool,
) -> Result<Command, CliError> {
    if wants_help || args.is_empty() {
        if wants_help {
            return Ok(Command::Help(topic));
        }
        let choices: Vec<&str> = table.iter().map(|(k, _)| *k).collect();
        return Err(CliError {
            code: "INVALID_ARGUMENT",
            message: err_lang
                .pick(
                    &format!("{group_name} 需指定子操作: {}", choices.join(" | ")),
                    &format!("{group_name} requires an action: {}", choices.join(" | ")),
                )
                .into(),
            exit_code: 1,
            json: json_hint,
        });
    }
    let act_raw = args[0];
    let op = table
        .iter()
        .find(|(k, _)| *k == act_raw)
        .map(|(_, o)| match o {
            MechOp::ToleranceMonteCarlo => MechOp::ToleranceMonteCarlo,
            MechOp::ToleranceStackup => MechOp::ToleranceStackup,
            MechOp::ToleranceUncertainty => MechOp::ToleranceUncertainty,
            MechOp::KinematicsDof => MechOp::KinematicsDof,
            MechOp::KinematicsPokaYoke => MechOp::KinematicsPokaYoke,
            MechOp::RetentionService => MechOp::RetentionService,
            MechOp::RetentionFastener => MechOp::RetentionFastener,
            MechOp::RetentionEnvironment => MechOp::RetentionEnvironment,
            MechOp::RetentionDrop26 => MechOp::RetentionDrop26,
            MechOp::FeaSection => MechOp::FeaSection,
        })
        .ok_or_else(|| {
            let choices: Vec<&str> = table.iter().map(|(k, _)| *k).collect();
            CliError {
                code: "INVALID_ARGUMENT",
                message: err_lang
                    .pick(
                        &format!(
                            "未知 {group_name} 子操作: {act_raw} (可选: {})",
                            choices.join(" | ")
                        ),
                        &format!(
                            "unknown {group_name} action: {act_raw} (expected: {})",
                            choices.join(" | ")
                        ),
                    )
                    .into(),
                exit_code: 1,
                json: json_hint,
            }
        })?;
    let mut input: Option<PathBuf> = None;
    let rest = &args[1..];
    let mut i = 0;
    while i < rest.len() {
        let a = rest[i];
        if a == "-i" || a == "--input" {
            i += 1;
            if i >= rest.len() {
                return Err(CliError {
                    code: "INVALID_ARGUMENT",
                    message: err_lang
                        .pick("缺少 --input 路径参数", "missing value for --input")
                        .into(),
                    exit_code: 1,
                    json: json_hint,
                });
            }
            input = Some(PathBuf::from(rest[i]));
        } else if let Some(v) = a.strip_prefix("--input=") {
            input = Some(PathBuf::from(v));
        } else if !a.starts_with('-') && input.is_none() {
            input = Some(PathBuf::from(a));
        } else {
            return Err(CliError {
                code: "INVALID_ARGUMENT",
                message: err_lang
                    .pick(&format!("未知参数: {a}"), &format!("unknown argument: {a}"))
                    .into(),
                exit_code: 1,
                json: json_hint,
            });
        }
        i += 1;
    }
    Ok(Command::RunOp { op, input })
}

fn read_json_payload(input: Option<&std::path::Path>) -> Result<String, String> {
    const MAX_JSON_BYTES: usize = 64 * 1024 * 1024;
    match input {
        Some(p) if p.as_os_str() != "-" => read_bounded_utf8(p, MAX_JSON_BYTES as u64),
        _ => {
            let mut buf = Vec::new();
            std::io::stdin()
                .take((MAX_JSON_BYTES + 1) as u64)
                .read_to_end(&mut buf)
                .map_err(|e| format!("failed to read stdin JSON: {e}"))?;
            if buf.len() > MAX_JSON_BYTES {
                return Err("stdin JSON payload exceeds 64 MiB safety limit".to_string());
            }
            String::from_utf8(buf).map_err(|_| "stdin payload is not valid UTF-8".to_string())
        }
    }
}

fn run_mech_op(
    op: &MechOp,
    input: Option<&std::path::Path>,
    lang: Lang,
    json_mode: bool,
) -> ExecOutput {
    let raw = match read_json_payload(input) {
        Ok(s) => s,
        Err(e) => return ExecOutput::err("INPUT_ERROR", &e, 1, json_mode),
    };
    let result: Result<(Value, bool, String), String> = match op {
        MechOp::ToleranceMonteCarlo => serde_json::from_str::<MonteCarloRequest>(&raw)
            .map_err(|e| format!("invalid MonteCarloRequest JSON: {e}"))
            .and_then(|req| run_tolerance_monte_carlo(&req))
            .and_then(|res| {
                let summary = format!(
                    "mean={:.4} mm · std={:.4} mm · pass_rate={:.2}% · ppm={:.1}",
                    res.mean,
                    res.std,
                    res.pass_rate * 100.0,
                    res.defect_ppm
                );
                let v = serde_json::to_value(&res).map_err(|e| e.to_string())?;
                Ok((v, true, summary))
            }),
        MechOp::ToleranceStackup => serde_json::from_str::<LinearStackupRequest>(&raw)
            .map_err(|e| format!("invalid LinearStackupRequest JSON: {e}"))
            .and_then(|req| solve_linear_stackup(&req))
            .and_then(|res| {
                let ok = res.wc_passed && res.rss_passed;
                let summary = format!(
                    "mean={:.4} mm · WC=[{:.4}, {:.4}] · RSS=[{:.4}, {:.4}]",
                    res.mean_mm, res.wc_min_mm, res.wc_max_mm, res.rss_min_mm, res.rss_max_mm
                );
                let v = serde_json::to_value(&res).map_err(|e| e.to_string())?;
                Ok((v, ok, summary))
            }),
        MechOp::ToleranceUncertainty => serde_json::from_str::<UncertaintyRequest>(&raw)
            .map_err(|e| format!("invalid UncertaintyRequest JSON: {e}"))
            .and_then(|req| audit_measurement_uncertainty(&req))
            .and_then(|res| {
                let ok = res.passed;
                let summary = res.status.clone();
                let v = serde_json::to_value(&res).map_err(|e| e.to_string())?;
                Ok((v, ok, summary))
            }),
        MechOp::KinematicsDof => serde_json::from_str::<DofConstraintsRequest>(&raw)
            .map_err(|e| format!("invalid DofConstraintsRequest JSON: {e}"))
            .and_then(|req| analyze_dof_constraints(&req))
            .and_then(|res| {
                let summary = format!(
                    "rank={} · free_dof={} · redundant={} · modes={:?}",
                    res.rank, res.free_dof, res.redundant_constraints, res.free_mode_labels
                );
                let v = serde_json::to_value(&res).map_err(|e| e.to_string())?;
                Ok((v, true, summary))
            }),
        MechOp::KinematicsPokaYoke => serde_json::from_str::<PokaYokeRequest>(&raw)
            .map_err(|e| format!("invalid PokaYokeRequest JSON: {e}"))
            .and_then(|req| check_poka_yoke_symmetry(&req))
            .and_then(|res| {
                let ok = !res.symmetry_hazard;
                let summary = format!(
                    "symmetry_hazard={} · checks={}",
                    res.symmetry_hazard,
                    res.checks.len()
                );
                let v = serde_json::to_value(&res).map_err(|e| e.to_string())?;
                Ok((v, ok, summary))
            }),
        MechOp::RetentionService => serde_json::from_str::<ServiceRetentionRequest>(&raw)
            .map_err(|e| format!("invalid ServiceRetentionRequest JSON: {e}"))
            .and_then(|req| audit_in_service_retention(&req))
            .and_then(|res| {
                let ok = res.passed;
                let summary = format!(
                    "passed={} · aged_sf={:.2} · creep={:.1}%",
                    res.passed,
                    res.aged_creep_sf,
                    res.creep_retention * 100.0
                );
                let v = serde_json::to_value(&res).map_err(|e| e.to_string())?;
                Ok((v, ok, summary))
            }),
        MechOp::RetentionFastener => serde_json::from_str::<FastenerRetentionRequest>(&raw)
            .map_err(|e| format!("invalid FastenerRetentionRequest JSON: {e}"))
            .and_then(|req| audit_fastener_retention(&req))
            .and_then(|res| {
                let ok = res.passed;
                let summary = format!(
                    "passed={} · pullout={:.1} N · torque={:.3} N*m",
                    res.passed, res.pullout_capacity_n, res.recommended_torque_nm
                );
                let v = serde_json::to_value(&res).map_err(|e| e.to_string())?;
                Ok((v, ok, summary))
            }),
        MechOp::RetentionEnvironment => serde_json::from_str::<EnvironmentProfileRequest>(&raw)
            .map_err(|e| format!("invalid EnvironmentProfileRequest JSON: {e}"))
            .and_then(|req| audit_environment_profile(&req))
            .and_then(|res| {
                let ok = res.passed;
                let summary = format!(
                    "passed={} · hdt_margin={:.1}C · f1={:.1} Hz",
                    res.passed, res.hdt_margin_c, res.natural_freq_hz
                );
                let v = serde_json::to_value(&res).map_err(|e| e.to_string())?;
                Ok((v, ok, summary))
            }),
        MechOp::RetentionDrop26 => serde_json::from_str::<VirtualDrop26Request>(&raw)
            .map_err(|e| format!("invalid VirtualDrop26Request JSON: {e}"))
            .and_then(|req| audit_virtual_drop_26(&req))
            .and_then(|res| {
                let ok = res.passed;
                let summary = format!(
                    "passed={} · min_sf={:.2} · worst={}",
                    res.passed, res.min_safety_factor, res.worst_orientation
                );
                let v = serde_json::to_value(&res).map_err(|e| e.to_string())?;
                Ok((v, ok, summary))
            }),
        MechOp::FeaSection => serde_json::from_str::<SectionFeaRequest>(&raw)
            .map_err(|e| format!("invalid SectionFeaRequest JSON: {e}"))
            .and_then(|req| solve_section_fea(&req))
            .and_then(|res| {
                let summary = format!("ndof={} · max_abs_disp={:.6}", res.ndof, res.max_abs_disp);
                let v = serde_json::to_value(&res).map_err(|e| e.to_string())?;
                Ok((v, true, summary))
            }),
    };

    match result {
        Ok((val, passed, summary)) => {
            if json_mode {
                let mut payload = json!({
                    "ok": true,
                    "passed": passed,
                    "result": val,
                });
                if let Some(m) = payload.as_object_mut()
                    && let Some(inner) = val.as_object()
                {
                    for (k, v) in inner {
                        m.entry(k.clone()).or_insert_with(|| v.clone());
                    }
                }
                ExecOutput::ok_json(&payload)
            } else {
                let color = stdout_allows_color();
                let mut lines = header_lines(
                    lang.pick("力学计算结果", "Mechanics Solver Result"),
                    if passed { "PASS" } else { "FAIL" },
                    None,
                    color,
                );
                if passed {
                    lines.push(ok_line(&summary, color));
                } else {
                    lines.push(warn_line(&summary, color));
                }
                lines.push(String::new());
                ExecOutput::ok_text(lines.join("\n"))
            }
        }
        Err(e) => ExecOutput::err("SOLVER_ERROR", &e, 1, json_mode),
    }
}

fn run_doctor(lang: Lang, json_mode: bool) -> ExecOutput {
    let cores = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1);
    let cache_dir = resolve_cache_dir();
    let policy = resolve_cache_policy(None);
    let stats = inspect_cache(&cache_dir, &policy);
    let cfg_dir = config_dir();

    if json_mode {
        return ExecOutput::ok_json(&json!({
            "ok": true,
            "version": VERSION,
            "platform": std::env::consts::OS,
            "arch": std::env::consts::ARCH,
            "cpu_cores": cores,
            "cache_dir": cache_dir.display().to_string(),
            "config_dir": cfg_dir.display().to_string(),
            "cache": stats,
        }));
    }

    let color = stdout_allows_color();
    let right = match lang {
        Lang::Zh => format!(
            "v{VERSION} · {}/{} · {cores} 核",
            std::env::consts::OS,
            std::env::consts::ARCH
        ),
        Lang::En => format!(
            "v{VERSION} · {}/{} · {cores} cores",
            std::env::consts::OS,
            std::env::consts::ARCH
        ),
    };
    let mut lines = header_lines(
        lang.pick("环境诊断", "Environment Health"),
        &right,
        Some(&paint(&right, "2", color)),
        color,
    );
    let lw_check = if matches!(lang, Lang::Zh) { 14 } else { 18 };
    lines.push(ok_line(
        &format!(
            "{}  {}",
            paint(
                &pad_end_display(lang.pick("内置原生引擎", "Native Engine"), lw_check),
                "1",
                color
            ),
            paint(
                lang.pick(
                    "纯原生运行 · 零外部运行时依赖 · 内存安全",
                    "Native binary · zero external runtime · memory-safe"
                ),
                "2",
                color
            )
        ),
        color,
    ));
    lines.push(ok_line(
        &format!(
            "{}  {}",
            paint(
                &pad_end_display(lang.pick("多核并发能力", "Multi-Core Ready"), lw_check),
                "1",
                color
            ),
            paint(
                &match lang {
                    Lang::Zh => format!("已检测 {cores} 个逻辑核心 (支持 -j/--jobs 控制)"),
                    Lang::En => format!("{cores} logical cores detected (tune via -j/--jobs)"),
                },
                "2",
                color
            )
        ),
        color,
    ));
    lines.push(String::new());

    let ratio = if stats.max_size_mb > 0 {
        (stats.total_bytes as f64) / ((stats.max_size_mb * 1024 * 1024) as f64)
    } else {
        0.0
    };
    let bar = gauge_bar(ratio, 10, color);
    let cap_str = if stats.max_size_mb == 0 {
        lang.pick("不限", "unlimited").to_string()
    } else {
        format_bytes_human(stats.max_size_mb * 1024 * 1024)
    };
    let lw = if matches!(lang, Lang::Zh) { 10 } else { 11 };
    lines.push(kv_line(
        lang.pick("缓存状态", "Cache"),
        &format!(
            "{bar} {} / {cap_str} ({}, {})",
            format_bytes_human(stats.total_bytes),
            match lang {
                Lang::Zh => format!("{} 条", stats.entry_count),
                Lang::En => format!("{} items", stats.entry_count),
            },
            format_duration_human(stats.ttl_secs, lang)
        ),
        lw,
        color,
    ));
    lines.push(kv_line(
        lang.pick("缓存目录", "Cache dir"),
        &stats.cache_dir,
        lw,
        color,
    ));
    lines.push(kv_line(
        lang.pick("配置目录", "Config dir"),
        &cfg_dir.display().to_string(),
        lw,
        color,
    ));
    lines.push(String::new());
    if stats.expired_count > 0 {
        lines.push(warn_line(
            &match lang {
                Lang::Zh => format!(
                    "有 {} 条缓存已过期 · 运行 mech cache clean --expired-only 清理",
                    stats.expired_count
                ),
                Lang::En => format!(
                    "{} expired cache entries · run 'mech cache clean --expired-only'",
                    stats.expired_count
                ),
            },
            color,
        ));
    } else {
        lines.push(neutral_line(
            lang.pick(
                "修改缓存有效期: mech cache ttl 14d · 查看详情: mech cache",
                "Tune TTL: 'mech cache ttl 14d' · Details: 'mech cache'",
            ),
            color,
        ));
    }
    lines.push(String::new());
    ExecOutput::ok_text(lines.join("\n"))
}

fn run_cache(action: &CacheAction, lang: Lang, json_mode: bool) -> ExecOutput {
    let dir = resolve_cache_dir();
    match action {
        CacheAction::Status => {
            let policy = resolve_cache_policy(None);
            let stats = inspect_cache(&dir, &policy);
            if json_mode {
                return ExecOutput::ok_json(&json!({ "ok": true, "cache": stats }));
            }
            let color = stdout_allows_color();
            let used = format_bytes_human(stats.total_bytes);
            let cap = if stats.max_size_mb == 0 {
                lang.pick("不限", "unlimited").to_string()
            } else {
                format_bytes_human(stats.max_size_mb * 1024 * 1024)
            };
            let ratio = if stats.max_size_mb > 0 {
                (stats.total_bytes as f64) / ((stats.max_size_mb * 1024 * 1024) as f64)
            } else {
                0.0
            };
            let bar = gauge_bar(ratio, 12, color);
            let mut lines = header_lines(
                lang.pick("缓存状态与策略", "Cache Status & Policy"),
                &used,
                Some(&paint(&used, "36", color)),
                color,
            );
            let lw = if matches!(lang, Lang::Zh) { 10 } else { 12 };
            lines.push(kv_line(
                lang.pick("空间占用", "Usage"),
                &format!(
                    "{bar}  {used} / {cap} ({} {})",
                    stats.entry_count,
                    lang.pick("条", "items")
                ),
                lw,
                color,
            ));
            lines.push(kv_line(
                lang.pick("有效期", "TTL"),
                &format!(
                    "{} ({})",
                    format_duration_human(policy.ttl_secs, lang),
                    policy.ttl_source.label(lang)
                ),
                lw,
                color,
            ));
            lines.push(kv_line(
                lang.pick("空间上限", "Size cap"),
                &format!("{cap} ({})", policy.max_size_source.label(lang)),
                lw,
                color,
            ));
            lines.push(kv_line(
                lang.pick("缓存目录", "Cache dir"),
                &stats.cache_dir,
                lw,
                color,
            ));
            lines.push(kv_line(
                lang.pick("策略文件", "Policy"),
                &stats.config_path,
                lw,
                color,
            ));
            lines.push(String::new());
            lines.push(neutral_line(
                lang.pick(
                    "改有效期: mech cache ttl 14d (支持 30m/12h/7d/never/default)",
                    "Set TTL: 'mech cache ttl 14d' (30m/12h/7d/never/default)",
                ),
                color,
            ));
            lines.push(String::new());
            ExecOutput::ok_text(lines.join("\n"))
        }
        CacheAction::Ttl(None) => {
            let policy = resolve_cache_policy(None);
            if json_mode {
                return ExecOutput::ok_json(&json!({
                    "ok": true,
                    "ttl_secs": policy.ttl_secs,
                    "source": policy.ttl_source.as_str(),
                }));
            }
            ExecOutput::ok_text(format_duration_human(policy.ttl_secs, lang))
        }
        CacheAction::Ttl(Some(raw)) => {
            let parsed = match parse_duration_secs_for_lang(raw, lang) {
                Ok(v) => v,
                Err(e) => return ExecOutput::err("INVALID_ARGUMENT", &e, 1, json_mode),
            };
            let mut cfg = load_cache_config();
            cfg.ttl_secs = parsed;
            if let Err(e) = save_cache_config(&cfg) {
                return ExecOutput::err("IO_ERROR", &e, 1, json_mode);
            }
            let policy = resolve_cache_policy(None);
            let pruned = prune_cache(&dir, &policy, false);
            if json_mode {
                return ExecOutput::ok_json(&json!({
                    "ok": true,
                    "ttl_secs": policy.ttl_secs,
                    "source": policy.ttl_source.as_str(),
                    "pruned": pruned,
                }));
            }
            ExecOutput::ok_text(ok_line(
                &format!(
                    "{}: {}",
                    lang.pick("缓存有效期已更新", "Cache TTL updated"),
                    format_duration_human(policy.ttl_secs, lang)
                ),
                stdout_allows_color(),
            ))
        }
        CacheAction::MaxSize(None) => {
            let policy = resolve_cache_policy(None);
            if json_mode {
                return ExecOutput::ok_json(&json!({
                    "ok": true,
                    "max_size_mb": policy.max_size_mb,
                    "source": policy.max_size_source.as_str(),
                }));
            }
            let cap = if policy.max_size_mb == 0 {
                lang.pick("不限", "unlimited").to_string()
            } else {
                format_bytes_human(policy.max_size_mb * 1024 * 1024)
            };
            ExecOutput::ok_text(cap)
        }
        CacheAction::MaxSize(Some(raw)) => {
            let parsed = match parse_max_size_mb_for_lang(raw, lang) {
                Ok(v) => v,
                Err(e) => return ExecOutput::err("INVALID_ARGUMENT", &e, 1, json_mode),
            };
            let mut cfg = load_cache_config();
            cfg.max_size_mb = parsed;
            if let Err(e) = save_cache_config(&cfg) {
                return ExecOutput::err("IO_ERROR", &e, 1, json_mode);
            }
            let policy = resolve_cache_policy(None);
            let pruned = prune_cache(&dir, &policy, false);
            let cap = if policy.max_size_mb == 0 {
                lang.pick("不限", "unlimited").to_string()
            } else {
                format_bytes_human(policy.max_size_mb * 1024 * 1024)
            };
            if json_mode {
                return ExecOutput::ok_json(&json!({
                    "ok": true,
                    "max_size_mb": policy.max_size_mb,
                    "source": policy.max_size_source.as_str(),
                    "pruned": pruned,
                }));
            }
            ExecOutput::ok_text(ok_line(
                &format!(
                    "{}: {cap}",
                    lang.pick("缓存上限已更新", "Cache size cap updated"),
                ),
                stdout_allows_color(),
            ))
        }
        CacheAction::Clean { expired_only } => {
            let policy = resolve_cache_policy(None);
            let rep = prune_cache(&dir, &policy, !expired_only);
            if json_mode {
                return ExecOutput::ok_json(&json!({ "ok": true, "report": rep }));
            }
            ExecOutput::ok_text(ok_line(
                &match lang {
                    Lang::Zh => format!(
                        "已清理 {} 条缓存, 释放 {}",
                        rep.removed_entries,
                        format_bytes_human(rep.freed_bytes)
                    ),
                    Lang::En => format!(
                        "Removed {} entries, freed {}",
                        rep.removed_entries,
                        format_bytes_human(rep.freed_bytes)
                    ),
                },
                stdout_allows_color(),
            ))
        }
    }
}

fn run_lang(cli_override: Option<LangPref>, pref: Option<LangPref>, json_mode: bool) -> ExecOutput {
    if let Some(p) = pref {
        let saved_path = match save_lang_pref(p) {
            Ok(path) => path,
            Err(e) => return ExecOutput::err("CONFIG_WRITE_ERROR", &e, 1, json_mode),
        };
        let after = resolve_lang_detail(cli_override);
        if json_mode {
            return ExecOutput::ok_json(&json!({
                "ok": true,
                "updated": true,
                "savedPreference": p.as_str(),
                "locale": after.locale.code(),
                "source": after.source.as_str(),
                "configPath": saved_path.display().to_string(),
            }));
        }
        return ExecOutput::ok_text(ok_line(
            &format!(
                "{}: {} (active: {}, source: {})",
                after
                    .locale
                    .pick("已保存语言偏好", "Saved language preference"),
                p.as_str(),
                after.locale.code(),
                after.source.as_str()
            ),
            stdout_allows_color(),
        ));
    }

    let detail = resolve_lang_detail(cli_override);
    let cfg_path = lang_config_path().display().to_string();
    if json_mode {
        ExecOutput::ok_json(&json!({
            "ok": true,
            "locale": detail.locale.code(),
            "preference": detail.saved_preference.as_str(),
            "source": detail.source.as_str(),
            "configPath": cfg_path,
        }))
    } else {
        ExecOutput::ok_text(format!(
            "{} (preference: {}, source: {})",
            detail.locale.code(),
            detail.saved_preference.as_str(),
            detail.source.as_str()
        ))
    }
}
