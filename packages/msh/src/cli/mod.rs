//! CLI argument parsing, Rayon thread pool wiring, and command execution for `msh`.

pub mod help;
pub mod ui;

use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};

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
use crate::io_util::{read_bounded_bytes, read_bounded_utf8, write_file_atomic as write_atomic};
use crate::kernels::{
    geom_common,
    mesh_disjoint::{self, IDENTITY_TRSF, TriBvh},
    mesh_repair, scan_ops,
    scan_sdf::ScanSdfBvh,
    stl_ops, svg_ops, wall_bvh,
};

const KNOWN_COMMANDS: &[&str] = &[
    "inspect",
    "repair",
    "wall",
    "clearance",
    "sdf",
    "fit",
    "align",
    "svg",
    "serve",
    "doctor",
    "cache",
    "lang",
];
const MAX_STL_BYTES: u64 = 256 * 1024 * 1024;
const MAX_JSON_BYTES: u64 = 64 * 1024 * 1024;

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
    pub fn ok_json(val: &Value) -> Self {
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
pub enum Command {
    Help(HelpTopic),
    Version,
    Doctor,
    Cache(CacheAction),
    Lang(Option<LangPref>),
    Serve,
    Inspect {
        path: PathBuf,
        overhang: bool,
        quantize_mm: f64,
        bed_exclude_z_mm: f64,
    },
    Repair {
        input: PathBuf,
        output: Option<PathBuf>,
        min_ratio: f64,
        inpaint: bool,
        fair: bool,
        normal_iters: usize,
        vertex_iters: usize,
        sigma_n: f64,
    },
    Wall {
        path: PathBuf,
        samples: usize,
        eps: f64,
    },
    Clearance {
        path_a: PathBuf,
        path_b: PathBuf,
        threshold_mm: f64,
        deflection_mm: f64,
    },
    Sdf {
        ref_stl: PathBuf,
        input: String,
        bestfit: bool,
        quantize_mm: f64,
    },
    Fit {
        kind: String,
        input: String,
    },
    Align {
        kind: String,
        input: String,
    },
    Svg {
        kind: String,
        input: String,
        output: Option<PathBuf>,
    },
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

fn cli_err(msg: String, json: bool) -> CliError {
    CliError {
        code: "INVALID_ARGUMENT",
        message: msg,
        exit_code: 1,
        json,
    }
}

fn next_val<'a>(
    args: &[&'a str],
    idx: &mut usize,
    flag: &str,
    json: bool,
) -> Result<&'a str, CliError> {
    *idx += 1;
    args.get(*idx)
        .copied()
        .ok_or_else(|| cli_err(format!("missing value for {flag}"), json))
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
                    return Err(cli_err(
                        err_lang
                            .pick("缺少 --lang 参数值", "missing value for --lang")
                            .into(),
                        json_hint,
                    ));
                }
                lang_override = Some(LangPref::parse(&args[i]).map_err(|e| cli_err(e, json_hint))?);
            }
            s if s.starts_with("--lang=") => {
                lang_override = Some(
                    LangPref::parse(&s["--lang=".len()..]).map_err(|e| cli_err(e, json_hint))?,
                );
            }
            "-j" | "--jobs" => {
                i += 1;
                if i >= args.len() {
                    return Err(cli_err(
                        err_lang
                            .pick("缺少 --jobs 参数值", "missing value for --jobs")
                            .into(),
                        json_hint,
                    ));
                }
                jobs = args[i].parse().map_err(|_| {
                    cli_err(
                        err_lang
                            .pick(
                                &format!("非法 --jobs 线程数: {}", args[i]),
                                &format!("invalid --jobs value: {}", args[i]),
                            )
                            .into(),
                        json_hint,
                    )
                })?;
            }
            s if s.starts_with("--jobs=") => {
                let raw = &s["--jobs=".len()..];
                jobs = raw.parse().map_err(|_| {
                    cli_err(
                        err_lang
                            .pick(
                                &format!("非法 --jobs 线程数: {raw}"),
                                &format!("invalid --jobs value: {raw}"),
                            )
                            .into(),
                        json_hint,
                    )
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
            return Err(cli_err(
                err_lang
                    .pick(
                        &format!("未知参数: {}", rest[1]),
                        &format!("unknown argument: {}", rest[1]),
                    )
                    .into(),
                json_hint,
            ));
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
            return Err(cli_err(
                err_lang
                    .pick(
                        &format!("未知参数: {}", rest[1]),
                        &format!("unknown argument: {}", rest[1]),
                    )
                    .into(),
                json_hint,
            ));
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
        "inspect" => {
            if wants_help {
                Command::Help(HelpTopic::Inspect)
            } else {
                parse_inspect(sub_args, json_hint)?
            }
        }
        "repair" => {
            if wants_help {
                Command::Help(HelpTopic::Repair)
            } else {
                parse_repair(sub_args, json_hint)?
            }
        }
        "wall" => {
            if wants_help {
                Command::Help(HelpTopic::Wall)
            } else {
                parse_wall(sub_args, json_hint)?
            }
        }
        "clearance" => {
            if wants_help {
                Command::Help(HelpTopic::Clearance)
            } else {
                parse_clearance(sub_args, json_hint)?
            }
        }
        "sdf" => {
            if wants_help {
                Command::Help(HelpTopic::Sdf)
            } else {
                parse_sdf(sub_args, json_hint)?
            }
        }
        "fit" => {
            if wants_help {
                Command::Help(HelpTopic::Fit)
            } else {
                parse_fit(sub_args, json_hint)?
            }
        }
        "align" => {
            if wants_help {
                Command::Help(HelpTopic::Align)
            } else {
                parse_align(sub_args, json_hint)?
            }
        }
        "svg" => {
            if wants_help {
                Command::Help(HelpTopic::Svg)
            } else {
                parse_svg(sub_args, json_hint)?
            }
        }
        "serve" => {
            if wants_help {
                Command::Help(HelpTopic::Serve)
            } else if !sub_args.is_empty() {
                return Err(cli_err(
                    format!("unexpected argument for serve: {}", sub_args[0]),
                    json_hint,
                ));
            } else {
                Command::Serve
            }
        }
        "doctor" => {
            if wants_help {
                Command::Help(HelpTopic::Doctor)
            } else if !sub_args.is_empty() {
                return Err(cli_err(
                    err_lang
                        .pick(
                            &format!("doctor 不支持参数: {}", sub_args[0]),
                            &format!("unknown option for doctor: {}", sub_args[0]),
                        )
                        .into(),
                    json_hint,
                ));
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
                        return Err(cli_err(
                            err_lang
                                .pick(
                                    &format!("lang 未知参数: {arg}"),
                                    &format!("unexpected argument for lang: {arg}"),
                                )
                                .into(),
                            json_hint,
                        ));
                    }
                }
                Command::Help(HelpTopic::Lang)
            } else if sub_args.is_empty() {
                Command::Lang(None)
            } else if sub_args.len() == 1 {
                let p = LangPref::parse(sub_args[0]).map_err(|e| cli_err(e, json_hint))?;
                Command::Lang(Some(p))
            } else {
                return Err(cli_err(
                    err_lang
                        .pick(
                            &format!("lang 多余参数: {}", sub_args[1]),
                            &format!("unexpected argument for lang: {}", sub_args[1]),
                        )
                        .into(),
                    json_hint,
                ));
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
            return Err(cli_err(msg, json_hint));
        }
    };

    Ok(ParsedCli {
        command,
        json,
        lang_override,
        jobs,
    })
}

fn parse_inspect(args: &[&str], json: bool) -> Result<Command, CliError> {
    let mut path: Option<PathBuf> = None;
    let mut overhang = false;
    let mut quantize_mm = 1e-4;
    let mut bed_exclude_z_mm = 0.25;
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--overhang" => overhang = true,
            "--quantize" => {
                let v = next_val(args, &mut i, "--quantize", json)?;
                quantize_mm = v
                    .parse()
                    .map_err(|_| cli_err(format!("invalid --quantize: {v}"), json))?;
            }
            "--bed-exclude" => {
                let v = next_val(args, &mut i, "--bed-exclude", json)?;
                bed_exclude_z_mm = v
                    .parse()
                    .map_err(|_| cli_err(format!("invalid --bed-exclude: {v}"), json))?;
            }
            s if s.starts_with('-') => {
                return Err(cli_err(format!("unknown option for inspect: {s}"), json));
            }
            s => {
                if path.is_some() {
                    return Err(cli_err(format!("unexpected extra file: {s}"), json));
                }
                path = Some(PathBuf::from(s));
            }
        }
        i += 1;
    }
    let path = path.ok_or_else(|| cli_err("inspect requires <file.stl>".into(), json))?;
    Ok(Command::Inspect {
        path,
        overhang,
        quantize_mm,
        bed_exclude_z_mm,
    })
}

fn parse_repair(args: &[&str], json: bool) -> Result<Command, CliError> {
    let mut input: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut min_ratio = 0.05;
    let mut inpaint = false;
    let mut fair = false;
    let mut normal_iters = 10usize;
    let mut vertex_iters = 8usize;
    let mut sigma_n = 0.25;
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "-o" | "--output" => {
                output = Some(PathBuf::from(next_val(args, &mut i, "-o", json)?));
            }
            "--min-ratio" => {
                let v = next_val(args, &mut i, "--min-ratio", json)?;
                min_ratio = v
                    .parse()
                    .map_err(|_| cli_err(format!("invalid --min-ratio: {v}"), json))?;
            }
            "--inpaint" => inpaint = true,
            "--fair" => fair = true,
            "--normal-iters" => {
                let v = next_val(args, &mut i, "--normal-iters", json)?;
                normal_iters = v
                    .parse()
                    .map_err(|_| cli_err(format!("invalid --normal-iters: {v}"), json))?;
            }
            "--vertex-iters" => {
                let v = next_val(args, &mut i, "--vertex-iters", json)?;
                vertex_iters = v
                    .parse()
                    .map_err(|_| cli_err(format!("invalid --vertex-iters: {v}"), json))?;
            }
            "--sigma-n" => {
                let v = next_val(args, &mut i, "--sigma-n", json)?;
                sigma_n = v
                    .parse()
                    .map_err(|_| cli_err(format!("invalid --sigma-n: {v}"), json))?;
            }
            s if s.starts_with('-') => {
                return Err(cli_err(format!("unknown option for repair: {s}"), json));
            }
            s => {
                if input.is_some() {
                    return Err(cli_err(format!("unexpected extra arg: {s}"), json));
                }
                input = Some(PathBuf::from(s));
            }
        }
        i += 1;
    }
    let input = input.ok_or_else(|| cli_err("repair requires <in.stl>".into(), json))?;
    Ok(Command::Repair {
        input,
        output,
        min_ratio,
        inpaint,
        fair,
        normal_iters,
        vertex_iters,
        sigma_n,
    })
}

fn parse_wall(args: &[&str], json: bool) -> Result<Command, CliError> {
    let mut path: Option<PathBuf> = None;
    let mut samples = 4000usize;
    let mut eps = 0.02;
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--samples" => {
                let v = next_val(args, &mut i, "--samples", json)?;
                samples = v
                    .parse()
                    .map_err(|_| cli_err(format!("invalid --samples: {v}"), json))?;
            }
            "--eps" => {
                let v = next_val(args, &mut i, "--eps", json)?;
                eps = v
                    .parse()
                    .map_err(|_| cli_err(format!("invalid --eps: {v}"), json))?;
            }
            s if s.starts_with('-') => {
                return Err(cli_err(format!("unknown option for wall: {s}"), json));
            }
            s => {
                if path.is_some() {
                    return Err(cli_err(format!("unexpected extra arg: {s}"), json));
                }
                path = Some(PathBuf::from(s));
            }
        }
        i += 1;
    }
    let path = path.ok_or_else(|| cli_err("wall requires <file.stl>".into(), json))?;
    Ok(Command::Wall { path, samples, eps })
}

fn parse_clearance(args: &[&str], json: bool) -> Result<Command, CliError> {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut threshold_mm = 0.0;
    let mut deflection_mm = 0.05;
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--threshold" => {
                let v = next_val(args, &mut i, "--threshold", json)?;
                threshold_mm = v
                    .parse()
                    .map_err(|_| cli_err(format!("invalid --threshold: {v}"), json))?;
            }
            "--deflection" => {
                let v = next_val(args, &mut i, "--deflection", json)?;
                deflection_mm = v
                    .parse()
                    .map_err(|_| cli_err(format!("invalid --deflection: {v}"), json))?;
            }
            s if s.starts_with('-') => {
                return Err(cli_err(format!("unknown option for clearance: {s}"), json));
            }
            s => files.push(PathBuf::from(s)),
        }
        i += 1;
    }
    if files.len() != 2 {
        return Err(cli_err("clearance requires <a.stl> <b.stl>".into(), json));
    }
    Ok(Command::Clearance {
        path_a: files.remove(0),
        path_b: files.remove(0),
        threshold_mm,
        deflection_mm,
    })
}

fn parse_sdf(args: &[&str], json: bool) -> Result<Command, CliError> {
    let mut ref_stl: Option<PathBuf> = None;
    let mut input = "-".to_string();
    let mut bestfit = false;
    let mut quantize_mm = 1e-4;
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "-i" | "--input" => input = next_val(args, &mut i, "-i", json)?.to_string(),
            "--bestfit" => bestfit = true,
            "--quantize" => {
                let v = next_val(args, &mut i, "--quantize", json)?;
                quantize_mm = v
                    .parse()
                    .map_err(|_| cli_err(format!("invalid --quantize: {v}"), json))?;
            }
            s if s.starts_with('-') => {
                return Err(cli_err(format!("unknown option for sdf: {s}"), json));
            }
            s => {
                if ref_stl.is_some() {
                    return Err(cli_err(format!("unexpected extra arg: {s}"), json));
                }
                ref_stl = Some(PathBuf::from(s));
            }
        }
        i += 1;
    }
    let ref_stl = ref_stl.ok_or_else(|| cli_err("sdf requires <ref.stl>".into(), json))?;
    Ok(Command::Sdf {
        ref_stl,
        input,
        bestfit,
        quantize_mm,
    })
}

fn parse_fit(args: &[&str], json: bool) -> Result<Command, CliError> {
    if args.is_empty() {
        return Err(cli_err(
            "fit requires <circle|axis|sector-circle>".into(),
            json,
        ));
    }
    let kind = args[0].to_string();
    if !matches!(kind.as_str(), "circle" | "axis" | "sector-circle") {
        return Err(cli_err(
            format!("unknown fit kind `{kind}` (expected: circle | axis | sector-circle)"),
            json,
        ));
    }
    let mut input = "-".to_string();
    let mut i = 1;
    while i < args.len() {
        match args[i] {
            "-i" | "--input" => input = next_val(args, &mut i, "-i", json)?.to_string(),
            s => return Err(cli_err(format!("unknown option for fit: {s}"), json)),
        }
        i += 1;
    }
    Ok(Command::Fit { kind, input })
}

fn parse_align(args: &[&str], json: bool) -> Result<Command, CliError> {
    if args.is_empty() {
        return Err(cli_err("align requires <ransac|icp>".into(), json));
    }
    let kind = args[0].to_string();
    if !matches!(kind.as_str(), "ransac" | "icp") {
        return Err(cli_err(
            format!("unknown align kind `{kind}` (expected: ransac | icp)"),
            json,
        ));
    }
    let mut input = "-".to_string();
    let mut i = 1;
    while i < args.len() {
        match args[i] {
            "-i" | "--input" => input = next_val(args, &mut i, "-i", json)?.to_string(),
            s => return Err(cli_err(format!("unknown option for align: {s}"), json)),
        }
        i += 1;
    }
    Ok(Command::Align { kind, input })
}

fn parse_svg(args: &[&str], json: bool) -> Result<Command, CliError> {
    if args.is_empty() {
        return Err(cli_err(
            "svg requires <section|panorama|comparison|canonical-json>".into(),
            json,
        ));
    }
    let kind = args[0].to_string();
    if !matches!(
        kind.as_str(),
        "section" | "panorama" | "comparison" | "canonical-json"
    ) {
        return Err(cli_err(format!("unknown svg kind `{kind}`"), json));
    }
    let mut input = "-".to_string();
    let mut output: Option<PathBuf> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i] {
            "-i" | "--input" => input = next_val(args, &mut i, "-i", json)?.to_string(),
            "-o" | "--output" => {
                output = Some(PathBuf::from(next_val(args, &mut i, "-o", json)?));
            }
            s => return Err(cli_err(format!("unknown option for svg: {s}"), json)),
        }
        i += 1;
    }
    Ok(Command::Svg {
        kind,
        input,
        output,
    })
}

fn parse_cache_sub(args: &[&str], err_lang: Lang, json_hint: bool) -> Result<Command, CliError> {
    if args.is_empty() {
        return Ok(Command::Cache(CacheAction::Status));
    }
    if args[0] == "status" {
        if args.len() > 1 {
            return Err(cli_err(
                err_lang
                    .pick(
                        &format!("cache status 不支持额外参数: {}", args[1]),
                        &format!("unexpected argument for cache status: {}", args[1]),
                    )
                    .into(),
                json_hint,
            ));
        }
        return Ok(Command::Cache(CacheAction::Status));
    }
    match args[0] {
        "ttl" => {
            if args.len() > 2 {
                return Err(cli_err(
                    err_lang
                        .pick(
                            &format!("cache ttl 多余参数: {}", args[2]),
                            &format!("unexpected argument for cache ttl: {}", args[2]),
                        )
                        .into(),
                    json_hint,
                ));
            }
            Ok(Command::Cache(CacheAction::Ttl(
                args.get(1).map(|s| (*s).to_string()),
            )))
        }
        "max-size" | "maxsize" => {
            if args.len() > 2 {
                return Err(cli_err(
                    err_lang
                        .pick(
                            &format!("cache max-size 多余参数: {}", args[2]),
                            &format!("unexpected argument for cache max-size: {}", args[2]),
                        )
                        .into(),
                    json_hint,
                ));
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
                    return Err(cli_err(
                        err_lang
                            .pick(
                                &format!("cache clean 未知选项: {extra}"),
                                &format!("unknown option for cache clean: {extra}"),
                            )
                            .into(),
                        json_hint,
                    ));
                }
            }
            Ok(Command::Cache(CacheAction::Clean { expired_only }))
        }
        other => Err(cli_err(
            err_lang
                .pick(
                    &format!("未知缓存操作: {other} (可选: status | ttl | max-size | clean)"),
                    &format!(
                        "unknown cache action: {other} (expected: status | ttl | max-size | clean)"
                    ),
                )
                .into(),
            json_hint,
        )),
    }
}

fn read_text_input(spec: &str) -> Result<String, String> {
    if spec == "-" {
        let mut buf = Vec::new();
        std::io::stdin()
            .take(MAX_JSON_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| format!("read stdin failed: {e}"))?;
        if buf.len() as u64 > MAX_JSON_BYTES {
            return Err(format!("stdin exceeds {MAX_JSON_BYTES} bytes"));
        }
        String::from_utf8(buf).map_err(|e| format!("stdin invalid UTF-8: {e}"))
    } else {
        read_bounded_utf8(Path::new(spec), MAX_JSON_BYTES)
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
        Command::Serve => match crate::serve::run_serve_loop() {
            Ok(()) => ExecOutput::ok_text(String::new()),
            Err(e) => ExecOutput::err("RPC_ERROR", &e, 1, parsed.json),
        },
        Command::Inspect {
            path,
            overhang,
            quantize_mm,
            bed_exclude_z_mm,
        } => run_inspect(
            path,
            *overhang,
            *quantize_mm,
            *bed_exclude_z_mm,
            lang,
            parsed.json,
        ),
        Command::Repair {
            input,
            output,
            min_ratio,
            inpaint,
            fair,
            normal_iters,
            vertex_iters,
            sigma_n,
        } => run_repair(
            input,
            output.as_deref(),
            *min_ratio,
            *inpaint,
            *fair,
            *normal_iters,
            *vertex_iters,
            *sigma_n,
            lang,
            parsed.json,
        ),
        Command::Wall { path, samples, eps } => run_wall(path, *samples, *eps, lang, parsed.json),
        Command::Clearance {
            path_a,
            path_b,
            threshold_mm,
            deflection_mm,
        } => run_clearance(
            path_a,
            path_b,
            *threshold_mm,
            *deflection_mm,
            lang,
            parsed.json,
        ),
        Command::Sdf {
            ref_stl,
            input,
            bestfit,
            quantize_mm,
        } => run_sdf(ref_stl, input, *bestfit, *quantize_mm, parsed.json),
        Command::Fit { kind, input } => run_fit(kind, input, parsed.json),
        Command::Align { kind, input } => run_align(kind, input, parsed.json),
        Command::Svg {
            kind,
            input,
            output,
        } => run_svg(kind, input, output.as_deref(), parsed.json),
        Command::Doctor => run_doctor(lang, parsed.json),
        Command::Cache(act) => run_cache(act, lang, parsed.json),
        Command::Lang(pref) => run_lang(parsed.lang_override, *pref, parsed.json),
    }
}

fn run_inspect(
    path: &Path,
    overhang: bool,
    quantize_mm: f64,
    bed_exclude_z_mm: f64,
    lang: Lang,
    json_mode: bool,
) -> ExecOutput {
    let bytes = match read_bounded_bytes(path, MAX_STL_BYTES) {
        Ok(b) => b,
        Err(e) => return ExecOutput::err("IO_ERROR", &e, 1, json_mode),
    };
    let manifold = match stl_ops::analyze_stl_manifold(&bytes, quantize_mm) {
        Ok(m) => m,
        Err(e) => return ExecOutput::err("MESH_ERROR", &e, 1, json_mode),
    };
    let ov = if overhang {
        match stl_ops::analyze_stl_overhang(&bytes, bed_exclude_z_mm) {
            Ok(o) => Some(o),
            Err(e) => return ExecOutput::err("MESH_ERROR", &e, 1, json_mode),
        }
    } else {
        None
    };
    let vlh_bands = if overhang {
        stl_ops::detect_stl_vlh_bands(&bytes, 0.20, 0.12).unwrap_or_default()
    } else {
        Vec::new()
    };

    if json_mode {
        return ExecOutput::ok_json(&json!({
            "ok": true,
            "file": path.display().to_string(),
            "manifold": manifold,
            "overhang": ov,
            "vlh_recommended_bands": vlh_bands,
        }));
    }
    let color = stdout_allows_color();
    let status_tag = if manifold.is_watertight {
        lang.pick("水密流形", "Watertight")
    } else {
        lang.pick("存在缺陷", "Non-manifold")
    };
    let mut lines = header_lines(
        lang.pick("STL 网格体检", "STL Mesh Inspection"),
        status_tag,
        None,
        color,
    );
    let lw = 14;
    lines.push(kv_line(
        lang.pick("文件", "File"),
        &path.display().to_string(),
        lw,
        color,
    ));
    lines.push(kv_line(
        lang.pick("三角面数", "Triangles"),
        &manifold.triangle_count.to_string(),
        lw,
        color,
    ));
    lines.push(kv_line(
        lang.pick("开放边 / 非流形", "Open / Non-man"),
        &format!("{} / {}", manifold.open_edges, manifold.non_manifold_edges),
        lw,
        color,
    ));
    if let Some(o) = ov {
        lines.push(kv_line(
            lang.pick("悬垂面积 (>50°/>60°)", "Overhang >50/>60"),
            &format!(
                "{:.2} / {:.2} mm² (max {:.1}°)",
                o.overhang_50_area_mm2, o.overhang_60_area_mm2, o.max_overhang_angle_deg
            ),
            lw,
            color,
        ));
    }
    lines.push(String::new());
    ExecOutput::ok_text(lines.join("\n"))
}

#[allow(clippy::too_many_arguments)]
fn run_repair(
    input: &Path,
    output: Option<&Path>,
    min_ratio: f64,
    inpaint: bool,
    fair: bool,
    normal_iters: usize,
    vertex_iters: usize,
    sigma_n: f64,
    lang: Lang,
    json_mode: bool,
) -> ExecOutput {
    let bytes = match read_bounded_bytes(input, MAX_STL_BYTES) {
        Ok(b) => b,
        Err(e) => return ExecOutput::err("IO_ERROR", &e, 1, json_mode),
    };
    let (verts, tris) = match geom_common::stl_to_indexed(&bytes, 1e-4) {
        Ok(m) => m,
        Err(e) => return ExecOutput::err("MESH_ERROR", &e, 1, json_mode),
    };
    let (v_flat, n_v, t_flat, n_t, removed_cc) =
        match mesh_repair::remove_small_connected_components(&verts, &tris, min_ratio) {
            Ok(r) => r,
            Err(e) => return ExecOutput::err("MESH_ERROR", &e, 1, json_mode),
        };
    let mut cur_v: Vec<[f64; 3]> = v_flat.as_chunks::<3>().0.to_vec();
    let cur_t: Vec<[usize; 3]> = t_flat
        .as_chunks::<3>()
        .0
        .iter()
        .map(|c| [c[0] as usize, c[1] as usize, c[2] as usize])
        .collect();
    let mut inpainted_verts = 0usize;
    if inpaint {
        match mesh_repair::inpaint_isolated_surface_patches(
            &cur_v, &cur_t, 11.5, 1.2, 16.0, 0.16, 12, 2, 500, None,
        ) {
            Ok((nv, cnt)) => {
                cur_v = nv;
                inpainted_verts = cnt;
            }
            Err(e) => return ExecOutput::err("MESH_ERROR", &e, 1, json_mode),
        }
    }
    if fair {
        match mesh_repair::bilateral_normal_fairing(
            &cur_v,
            &cur_t,
            normal_iters,
            vertex_iters,
            sigma_n,
        ) {
            Ok(nv) => cur_v = nv,
            Err(e) => return ExecOutput::err("MESH_ERROR", &e, 1, json_mode),
        }
    }
    if let Some(out_path) = output {
        let stl_out = geom_common::indexed_to_binary_stl(&cur_v, &cur_t);
        if let Err(e) = write_atomic(out_path, &stl_out) {
            return ExecOutput::err("IO_ERROR", &e, 1, json_mode);
        }
    }
    if json_mode {
        return ExecOutput::ok_json(&json!({
            "ok": true,
            "input": input.display().to_string(),
            "output": output.map(|p| p.display().to_string()),
            "vertices": n_v,
            "triangles": n_t,
            "removed_components": removed_cc,
            "inpainted_vertices": inpainted_verts,
            "faired": fair,
        }));
    }
    ExecOutput::ok_text(ok_line(
        &format!(
            "{}: {} tris, removed {} small CCs, inpainted {} verts",
            lang.pick("网格修复完成", "Mesh repair completed"),
            n_t,
            removed_cc,
            inpainted_verts
        ),
        stdout_allows_color(),
    ))
}

fn run_wall(path: &Path, samples: usize, eps: f64, lang: Lang, json_mode: bool) -> ExecOutput {
    let bytes = match read_bounded_bytes(path, MAX_STL_BYTES) {
        Ok(b) => b,
        Err(e) => return ExecOutput::err("IO_ERROR", &e, 1, json_mode),
    };
    let summary = match wall_bvh::summarize_stl_wall_thickness(&bytes, samples, -0.25, eps) {
        Ok(s) => s,
        Err(e) => return ExecOutput::err("MESH_ERROR", &e, 1, json_mode),
    };
    if json_mode {
        return ExecOutput::ok_json(&json!({ "ok": true, "wall": summary }));
    }
    ExecOutput::ok_text(ok_line(
        &format!(
            "{}: min={:.3} mm, P02={:.3} mm, median={:.3} mm ({}/{})",
            lang.pick("3D 壁厚体检", "3D Wall Audit"),
            summary.min_mm,
            summary.p02_mm,
            summary.median_mm,
            summary.hit_rays,
            summary.sampled_rays
        ),
        stdout_allows_color(),
    ))
}

fn run_clearance(
    path_a: &Path,
    path_b: &Path,
    threshold_mm: f64,
    deflection_mm: f64,
    lang: Lang,
    json_mode: bool,
) -> ExecOutput {
    let ba = match read_bounded_bytes(path_a, MAX_STL_BYTES) {
        Ok(b) => b,
        Err(e) => return ExecOutput::err("IO_ERROR", &e, 1, json_mode),
    };
    let bb = match read_bounded_bytes(path_b, MAX_STL_BYTES) {
        Ok(b) => b,
        Err(e) => return ExecOutput::err("IO_ERROR", &e, 1, json_mode),
    };
    let bvh_a = match TriBvh::from_stl_bytes(&ba, deflection_mm) {
        Ok(b) => b,
        Err(e) => return ExecOutput::err("MESH_ERROR", &e, 1, json_mode),
    };
    let bvh_b = match TriBvh::from_stl_bytes(&bb, deflection_mm) {
        Ok(b) => b,
        Err(e) => return ExecOutput::err("MESH_ERROR", &e, 1, json_mode),
    };
    let disjoint = mesh_disjoint::bvh_disjoint_gt_threshold(
        &bvh_a,
        IDENTITY_TRSF,
        &bvh_b,
        IDENTITY_TRSF,
        threshold_mm,
        0.0,
        0.0,
    );
    if json_mode {
        return ExecOutput::ok_json(&json!({
            "ok": true,
            "disjoint_gt_threshold": disjoint,
            "threshold_mm": threshold_mm,
            "tris_a": bvh_a.tri_count(),
            "tris_b": bvh_b.tri_count(),
        }));
    }
    ExecOutput::ok_text(ok_line(
        &format!(
            "{}: disjoint > {:.3} mm = {}",
            lang.pick("双 BVH 间隙校验", "Dual-BVH Clearance"),
            threshold_mm,
            disjoint
        ),
        stdout_allows_color(),
    ))
}

fn parse_pts3_json(val: &Value, key: &str) -> Result<Vec<[f64; 3]>, String> {
    let arr = val
        .get(key)
        .and_then(Value::as_array)
        .or_else(|| val.as_array())
        .ok_or_else(|| format!("missing 3D points array `{key}`"))?;
    let mut pts = Vec::with_capacity(arr.len());
    for row in arr {
        let r = row.as_array().ok_or("point must be [x, y, z]")?;
        if r.len() != 3 {
            return Err("point must have length 3".to_string());
        }
        pts.push([
            r[0].as_f64().ok_or("non-float x")?,
            r[1].as_f64().ok_or("non-float y")?,
            r[2].as_f64().ok_or("non-float z")?,
        ]);
    }
    Ok(pts)
}

fn parse_f64_vec_json(val: &Value, key: &str) -> Result<Vec<f64>, String> {
    let arr = val
        .get(key)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("missing float array `{key}`"))?;
    let mut out = Vec::with_capacity(arr.len());
    for v in arr {
        out.push(v.as_f64().ok_or_else(|| format!("non-float in `{key}`"))?);
    }
    Ok(out)
}

fn run_sdf(
    ref_stl: &Path,
    input: &str,
    bestfit: bool,
    quantize_mm: f64,
    json_mode: bool,
) -> ExecOutput {
    let bytes = match read_bounded_bytes(ref_stl, MAX_STL_BYTES) {
        Ok(b) => b,
        Err(e) => return ExecOutput::err("IO_ERROR", &e, 1, json_mode),
    };
    let bvh = match ScanSdfBvh::from_stl_bytes(&bytes, quantize_mm) {
        Ok(b) => b,
        Err(e) => return ExecOutput::err("MESH_ERROR", &e, 1, json_mode),
    };
    let raw = match read_text_input(input) {
        Ok(s) => s,
        Err(e) => return ExecOutput::err("IO_ERROR", &e, 1, json_mode),
    };
    let v: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => {
            return ExecOutput::err("INVALID_JSON", &format!("parse JSON: {e}"), 1, json_mode);
        }
    };
    let pts = match parse_pts3_json(&v, "points") {
        Ok(p) => p,
        Err(e) => return ExecOutput::err("INVALID_INPUT", &e, 1, json_mode),
    };
    if bestfit {
        let res = match bvh.bestfit_point_to_plane(&pts, 15, 0.85, 1.0) {
            Ok(r) => r,
            Err(e) => return ExecOutput::err("MESH_ERROR", &e, 1, json_mode),
        };
        return ExecOutput::ok_json(&json!({ "ok": true, "bestfit": res }));
    }
    let dists = match bvh.query_sdf(&pts) {
        Ok(d) => d,
        Err(e) => return ExecOutput::err("MESH_ERROR", &e, 1, json_mode),
    };
    ExecOutput::ok_json(&json!({ "ok": true, "sdf_mm": dists }))
}

fn run_fit(kind: &str, input: &str, json_mode: bool) -> ExecOutput {
    let raw = match read_text_input(input) {
        Ok(s) => s,
        Err(e) => return ExecOutput::err("IO_ERROR", &e, 1, json_mode),
    };
    let v: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => {
            return ExecOutput::err("INVALID_JSON", &format!("parse JSON: {e}"), 1, json_mode);
        }
    };
    match kind {
        "circle" => {
            let y = match parse_f64_vec_json(&v, "y") {
                Ok(x) => x,
                Err(e) => return ExecOutput::err("INVALID_INPUT", &e, 1, json_mode),
            };
            let z = match parse_f64_vec_json(&v, "z") {
                Ok(x) => x,
                Err(e) => return ExecOutput::err("INVALID_INPUT", &e, 1, json_mode),
            };
            let fs = v.get("f_scale").and_then(Value::as_f64).unwrap_or(0.25);
            match mesh_repair::fit_circle_2d(&y, &z, fs) {
                Ok((cy, cz, rad, res)) => ExecOutput::ok_json(&json!({
                    "ok": true, "cy": cy, "cz": cz, "radius": rad, "residuals": res
                })),
                Err(e) => ExecOutput::err("FIT_ERROR", &e, 1, json_mode),
            }
        }
        "sector-circle" => {
            let x = match parse_f64_vec_json(&v, "x") {
                Ok(a) => a,
                Err(e) => return ExecOutput::err("INVALID_INPUT", &e, 1, json_mode),
            };
            let y = match parse_f64_vec_json(&v, "y") {
                Ok(a) => a,
                Err(e) => return ExecOutput::err("INVALID_INPUT", &e, 1, json_mode),
            };
            let n_sec = v.get("n_sectors").and_then(Value::as_u64).unwrap_or(360) as usize;
            let ref_p = v
                .get("ref_percentile")
                .and_then(Value::as_f64)
                .unwrap_or(75.0);
            let band = v.get("band_mm").and_then(Value::as_f64).unwrap_or(0.35);
            let min_pts = v
                .get("min_points_per_sector")
                .and_then(Value::as_u64)
                .unwrap_or(3) as usize;
            let fs = v.get("f_scale").and_then(Value::as_f64).unwrap_or(0.05);
            match mesh_repair::fit_circle_sector_binned(&x, &y, n_sec, ref_p, band, min_pts, fs) {
                Ok((cx, cy, rad, med_err, used)) => ExecOutput::ok_json(&json!({
                    "ok": true, "cx": cx, "cy": cy, "radius": rad,
                    "median_err": med_err, "used_sectors": used
                })),
                Err(e) => ExecOutput::err("FIT_ERROR", &e, 1, json_mode),
            }
        }
        "axis" => {
            let pts = match parse_pts3_json(&v, "points") {
                Ok(p) => p,
                Err(e) => return ExecOutput::err("INVALID_INPUT", &e, 1, json_mode),
            };
            let nrm = match parse_pts3_json(&v, "normals") {
                Ok(p) => p,
                Err(e) => return ExecOutput::err("INVALID_INPUT", &e, 1, json_mode),
            };
            let init_o = parse_f64_vec_json(&v, "init_origin").unwrap_or_else(|_| vec![0.0; 3]);
            let init_d = parse_f64_vec_json(&v, "init_dir").unwrap_or_else(|_| vec![1.0, 0.0, 0.0]);
            if init_o.len() != 3 || init_d.len() != 3 {
                return ExecOutput::err(
                    "INVALID_INPUT",
                    "init_origin and init_dir must have length 3",
                    1,
                    json_mode,
                );
            }
            let fs = v.get("f_scale").and_then(Value::as_f64).unwrap_or(0.5);
            let max_nfev = v.get("max_nfev").and_then(Value::as_u64).unwrap_or(100) as usize;
            match mesh_repair::fit_revolution_axis(
                &pts,
                &nrm,
                [init_o[0], init_o[1], init_o[2]],
                [init_d[0], init_d[1], init_d[2]],
                fs,
                max_nfev,
            ) {
                Ok((o, u, med, p90)) => ExecOutput::ok_json(&json!({
                    "ok": true, "origin": o, "direction": u, "median_ecc": med, "p90_ecc": p90
                })),
                Err(e) => ExecOutput::err("FIT_ERROR", &e, 1, json_mode),
            }
        }
        other => ExecOutput::err(
            "INVALID_ARGUMENT",
            &format!("unknown fit kind: {other}"),
            1,
            json_mode,
        ),
    }
}

fn run_align(kind: &str, input: &str, json_mode: bool) -> ExecOutput {
    let raw = match read_text_input(input) {
        Ok(s) => s,
        Err(e) => return ExecOutput::err("IO_ERROR", &e, 1, json_mode),
    };
    let v: Value = match serde_json::from_str(&raw) {
        Ok(v) => v,
        Err(e) => {
            return ExecOutput::err("INVALID_JSON", &format!("parse JSON: {e}"), 1, json_mode);
        }
    };
    match kind {
        "ransac" => {
            let pts = match parse_pts3_json(&v, "points") {
                Ok(p) => p,
                Err(e) => return ExecOutput::err("INVALID_INPUT", &e, 1, json_mode),
            };
            let trips_arr = match v.get("triplets").and_then(Value::as_array) {
                Some(a) => a,
                None => {
                    return ExecOutput::err(
                        "INVALID_INPUT",
                        "missing triplets array",
                        1,
                        json_mode,
                    );
                }
            };
            let mut trips = Vec::with_capacity(trips_arr.len());
            for row in trips_arr {
                let Some(r) = row.as_array() else {
                    return ExecOutput::err(
                        "INVALID_INPUT",
                        "triplet must be [i, j, k]",
                        1,
                        json_mode,
                    );
                };
                if r.len() != 3 {
                    return ExecOutput::err(
                        "INVALID_INPUT",
                        "triplet must have length 3",
                        1,
                        json_mode,
                    );
                }
                trips.push([
                    r[0].as_u64().unwrap_or(usize::MAX as u64) as usize,
                    r[1].as_u64().unwrap_or(usize::MAX as u64) as usize,
                    r[2].as_u64().unwrap_or(usize::MAX as u64) as usize,
                ]);
            }
            let thresh = v
                .get("dist_thresh_mm")
                .and_then(Value::as_f64)
                .unwrap_or(0.2);
            match scan_ops::fit_plane_ransac(&pts, &trips, thresh) {
                Ok(r) => ExecOutput::ok_json(&json!({ "ok": true, "plane": r })),
                Err(e) => ExecOutput::err("ALIGN_ERROR", &e, 1, json_mode),
            }
        }
        "icp" => {
            let src = match parse_pts3_json(&v, "source") {
                Ok(p) => p,
                Err(e) => return ExecOutput::err("INVALID_INPUT", &e, 1, json_mode),
            };
            let tgt = match parse_pts3_json(&v, "target") {
                Ok(p) => p,
                Err(e) => return ExecOutput::err("INVALID_INPUT", &e, 1, json_mode),
            };
            let init_rot = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
            let init_trans = [0.0; 3];
            let max_iters = v.get("max_iters").and_then(Value::as_u64).unwrap_or(30) as usize;
            let trim_q = v
                .get("trim_quantile")
                .and_then(Value::as_f64)
                .unwrap_or(0.85);
            let tol = v.get("tol_mm").and_then(Value::as_f64).unwrap_or(1e-4);
            let max_src = v
                .get("max_source_points")
                .and_then(Value::as_u64)
                .unwrap_or(8000) as usize;
            match scan_ops::align_point_clouds_icp(
                &src, &tgt, init_rot, init_trans, max_iters, trim_q, tol, max_src,
            ) {
                Ok(r) => ExecOutput::ok_json(&json!({
                    "ok": true,
                    "rot": r.rot,
                    "trans": r.trans,
                    "rmse_mm": r.rmse_mm,
                    "p90_error_mm": r.p90_error_mm,
                    "iterations": r.iterations,
                    "converged": r.converged,
                })),
                Err(e) => ExecOutput::err("ALIGN_ERROR", &e, 1, json_mode),
            }
        }
        other => ExecOutput::err(
            "INVALID_ARGUMENT",
            &format!("unknown align kind: {other}"),
            1,
            json_mode,
        ),
    }
}

fn run_svg(kind: &str, input: &str, output: Option<&Path>, json_mode: bool) -> ExecOutput {
    let raw = match read_text_input(input) {
        Ok(s) => s,
        Err(e) => return ExecOutput::err("IO_ERROR", &e, 1, json_mode),
    };
    if kind == "canonical-json" {
        return match svg_ops::canonicalize_workbench_json_core(&raw) {
            Ok((canon, sha)) => {
                if let Some(p) = output
                    && let Err(e) = write_atomic(p, canon.as_bytes())
                {
                    return ExecOutput::err("IO_ERROR", &e, 1, json_mode);
                }
                if json_mode {
                    ExecOutput::ok_json(&json!({ "ok": true, "sha256": sha, "canonical": canon }))
                } else {
                    ExecOutput::ok_text(canon)
                }
            }
            Err(e) => ExecOutput::err("JSON_ERROR", &e, 1, json_mode),
        };
    }
    let res = match kind {
        "section" => svg_ops::render_section_svg_core(&raw),
        "panorama" => svg_ops::render_panorama_svg_core(&raw),
        "comparison" => svg_ops::render_comparison_svg_core(&raw),
        other => Err(format!("unknown svg kind: {other}")),
    };
    match res {
        Ok(svg) => {
            if let Some(p) = output
                && let Err(e) = write_atomic(p, svg.as_bytes())
            {
                return ExecOutput::err("IO_ERROR", &e, 1, json_mode);
            }
            if json_mode {
                ExecOutput::ok_json(&json!({ "ok": true, "bytes": svg.len(), "svg": svg }))
            } else {
                ExecOutput::ok_text(svg)
            }
        }
        Err(e) => ExecOutput::err("SVG_ERROR", &e, 1, json_mode),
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
                    "有 {} 条缓存已过期 · 运行 msh cache clean --expired-only 清理",
                    stats.expired_count
                ),
                Lang::En => format!(
                    "{} expired cache entries · run 'msh cache clean --expired-only'",
                    stats.expired_count
                ),
            },
            color,
        ));
    } else {
        lines.push(neutral_line(
            lang.pick(
                "修改缓存有效期: msh cache ttl 14d · 查看详情: msh cache",
                "Tune TTL: 'msh cache ttl 14d' · Details: 'msh cache'",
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
                    "改有效期: msh cache ttl 14d (支持 30m/12h/7d/never/default)",
                    "Set TTL: 'msh cache ttl 14d' (30m/12h/7d/never/default)",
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
