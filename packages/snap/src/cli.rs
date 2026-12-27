use std::path::PathBuf;

use crate::config::CaptureMode;
use crate::coords::LogicalRect;
use crate::export::OutputFormat;
use crate::i18n::LangPref;
use crate::plugin::optimize::LosslessLevel;

/// 无头模式抓屏目标.
#[derive(Debug, Clone, PartialEq)]
pub enum HeadlessTarget {
    Fullscreen,
    Region(LogicalRect),
    Window(u32),
}

#[derive(Debug, Clone, PartialEq)]
pub struct CaptureArgs {
    pub headless: Option<HeadlessTarget>,
    pub output: Option<PathBuf>,
    pub format: Option<OutputFormat>,
    pub clipboard: bool,
    pub display: Option<usize>,
    pub preset: Option<String>,
    pub plugins: Option<String>,
    pub no_plugins: bool,
    pub quick: bool,
    pub capture_mode: Option<CaptureMode>,
    pub json: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    Version {
        json: bool,
    },
    Help {
        json: bool,
    },
    Capture(CaptureArgs),
    Doctor {
        json: bool,
    },
    Lang {
        value: Option<LangPref>,
        json: bool,
    },
    Settings,
    History,
    PresetList {
        json: bool,
    },
    PresetShow {
        name: String,
        json: bool,
    },
    PresetSet {
        name: String,
        plugins: Vec<String>,
        json: bool,
    },
    PluginList {
        json: bool,
    },
    PluginInspect {
        id: String,
        json: bool,
    },
    PluginToggle {
        id: String,
        enable: bool,
        preset: Option<String>,
        json: bool,
    },
    PerfShow {
        limit: usize,
        since_ms: Option<u64>,
        event: Option<String>,
        json: bool,
    },
    PerfClear {
        json: bool,
    },
    PerfSetEnabled {
        enabled: bool,
        json: bool,
    },
    InternalPin {
        path: PathBuf,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        primary_h: f64,
    },
    InternalScroll {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        display_id: u32,
        scale: f64,
        primary_h: f64,
        format: OutputFormat,
        lossless: LosslessLevel,
        downscale_2x: bool,
    },
    InternalExportQueue,
    InternalWarm,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedCli {
    pub lang_override: Option<LangPref>,
    pub command: Command,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CliError {
    pub code: &'static str,
    pub message: String,
    pub exit_code: i32,
    pub json: bool,
}

impl CliError {
    #[must_use]
    pub fn invalid(message: String, json: bool) -> Self {
        Self {
            code: "INVALID_ARGUMENT",
            message,
            exit_code: 2,
            json,
        }
    }
}

const MAX_INTERNAL_WINDOW_DIM: f64 = 32_768.0;
const MAX_INTERNAL_SCALE: f64 = 16.0;

fn parse_finite_f64(raw: &str, label: &str, json: bool) -> Result<f64, CliError> {
    let val = raw
        .parse::<f64>()
        .map_err(|_| CliError::invalid(format!("invalid {label}: {raw}"), json))?;
    if !val.is_finite() {
        return Err(CliError::invalid(
            format!("non-finite {label}: {raw}"),
            json,
        ));
    }
    Ok(val)
}

fn parse_bounded_dim(raw: &str, label: &str, max: f64, json: bool) -> Result<f64, CliError> {
    let val = parse_finite_f64(raw, label, json)?;
    if val <= 0.0 || val > max {
        return Err(CliError::invalid(
            format!("out-of-range {label}: {raw} (must be in (0, {max}])"),
            json,
        ));
    }
    Ok(val)
}

fn parse_region(raw: &str) -> Option<LogicalRect> {
    let parts: Vec<&str> = raw.split(',').collect();
    if parts.len() != 4 {
        return None;
    }
    let x = parts[0].trim().parse::<f64>().ok()?;
    let y = parts[1].trim().parse::<f64>().ok()?;
    let w = parts[2].trim().parse::<f64>().ok()?;
    let h = parts[3].trim().parse::<f64>().ok()?;
    if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0
    {
        return None;
    }
    Some(LogicalRect { x, y, w, h })
}

/// 第一遍扫描只提取 `--lang` 与 `--json`, 让报错消息也严格遵循目标语言和 JSON 信封契约.
fn pre_scan(args: &[String]) -> (Option<LangPref>, bool, Result<Vec<String>, String>) {
    let mut lang_override: Option<LangPref> = None;
    let mut json = false;
    let mut stripped = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "--" {
            stripped.extend_from_slice(&args[i..]);
            break;
        }
        if arg == "--json" {
            json = true;
            i += 1;
            continue;
        }
        if let Some(val) = arg.strip_prefix("--lang=") {
            match LangPref::parse(val) {
                Some(p) => lang_override = Some(p),
                None => {
                    return (
                        lang_override,
                        json,
                        Err(format!("invalid --lang value: {val}")),
                    );
                }
            }
            i += 1;
            continue;
        }
        if arg == "--lang" {
            let Some(next) = args.get(i + 1) else {
                return (
                    lang_override,
                    json,
                    Err("missing value for --lang".to_string()),
                );
            };
            match LangPref::parse(next) {
                Some(p) => lang_override = Some(p),
                None => {
                    return (
                        lang_override,
                        json,
                        Err(format!("invalid --lang value: {next}")),
                    );
                }
            }
            i += 2;
            continue;
        }
        stripped.push(arg.clone());
        i += 1;
    }
    (lang_override, json, Ok(stripped))
}

pub fn parse_args(args: &[String]) -> Result<ParsedCli, CliError> {
    let (lang_override, json, stripped_res) = pre_scan(args);
    let tokens = stripped_res.map_err(|msg| CliError::invalid(msg, json))?;

    if tokens.iter().any(|t| t == "--help" || t == "-h") {
        return Ok(ParsedCli {
            lang_override,
            command: Command::Help { json },
        });
    }
    if tokens.iter().any(|t| t == "--version" || t == "-V") {
        return Ok(ParsedCli {
            lang_override,
            command: Command::Version { json },
        });
    }

    match tokens.first().map(String::as_str) {
        Some("doctor") => {
            if let Some(extra) = tokens.get(1) {
                return Err(CliError::invalid(
                    format!("unknown argument: {extra}"),
                    json,
                ));
            }
            return Ok(ParsedCli {
                lang_override,
                command: Command::Doctor { json },
            });
        }
        Some("lang") => {
            if tokens.len() > 2 {
                return Err(CliError::invalid(
                    format!("unexpected argument: {}", tokens[2]),
                    json,
                ));
            }
            let value = match tokens.get(1) {
                None => None,
                Some(raw) => Some(
                    LangPref::parse(raw)
                        .ok_or_else(|| CliError::invalid(format!("invalid locale: {raw}"), json))?,
                ),
            };
            return Ok(ParsedCli {
                lang_override,
                command: Command::Lang { value, json },
            });
        }
        Some("settings") => {
            if let Some(extra) = tokens.get(1) {
                return Err(CliError::invalid(
                    format!("unknown argument: {extra}"),
                    json,
                ));
            }
            return Ok(ParsedCli {
                lang_override,
                command: Command::Settings,
            });
        }
        Some("history") => {
            if let Some(extra) = tokens.get(1) {
                return Err(CliError::invalid(
                    format!("unknown argument: {extra}"),
                    json,
                ));
            }
            return Ok(ParsedCli {
                lang_override,
                command: Command::History,
            });
        }
        Some("preset") => {
            return parse_preset_cmd(&tokens[1..], lang_override, json);
        }
        Some("plugin") => {
            return parse_plugin_cmd(&tokens[1..], lang_override, json);
        }
        Some("perf") => {
            return parse_perf_cmd(&tokens[1..], lang_override, json);
        }
        Some("_pin") => {
            if tokens.len() != 7 {
                return Err(CliError::invalid(
                    "invalid _pin invocation".to_string(),
                    json,
                ));
            }
            return Ok(ParsedCli {
                lang_override,
                command: Command::InternalPin {
                    path: PathBuf::from(&tokens[1]),
                    x: parse_finite_f64(&tokens[2], "_pin coordinate", json)?,
                    y: parse_finite_f64(&tokens[3], "_pin coordinate", json)?,
                    w: parse_bounded_dim(&tokens[4], "_pin width", MAX_INTERNAL_WINDOW_DIM, json)?,
                    h: parse_bounded_dim(&tokens[5], "_pin height", MAX_INTERNAL_WINDOW_DIM, json)?,
                    primary_h: parse_finite_f64(&tokens[6], "_pin primary_h", json)?,
                },
            });
        }
        Some("_scroll") => {
            if tokens.len() != 11 {
                return Err(CliError::invalid(
                    "invalid _scroll invocation".to_string(),
                    json,
                ));
            }
            let display_id = tokens[5].parse::<u32>().map_err(|_| {
                CliError::invalid(format!("invalid _scroll display_id: {}", tokens[5]), json)
            })?;
            let format = OutputFormat::parse(&tokens[8]).ok_or_else(|| {
                CliError::invalid(format!("invalid _scroll format: {}", tokens[8]), json)
            })?;
            let lossless = LosslessLevel::parse(&tokens[9]).unwrap_or(LosslessLevel::Balanced);
            let downscale_2x = tokens[10] == "1" || tokens[10] == "true";
            return Ok(ParsedCli {
                lang_override,
                command: Command::InternalScroll {
                    x: parse_finite_f64(&tokens[1], "_scroll coordinate", json)?,
                    y: parse_finite_f64(&tokens[2], "_scroll coordinate", json)?,
                    w: parse_bounded_dim(
                        &tokens[3],
                        "_scroll width",
                        MAX_INTERNAL_WINDOW_DIM,
                        json,
                    )?,
                    h: parse_bounded_dim(
                        &tokens[4],
                        "_scroll height",
                        MAX_INTERNAL_WINDOW_DIM,
                        json,
                    )?,
                    display_id,
                    scale: parse_bounded_dim(
                        &tokens[6],
                        "_scroll scale",
                        MAX_INTERNAL_SCALE,
                        json,
                    )?,
                    primary_h: parse_finite_f64(&tokens[7], "_scroll primary_h", json)?,
                    format,
                    lossless,
                    downscale_2x,
                },
            });
        }
        Some("_export-queue") => {
            if tokens.len() != 1 {
                return Err(CliError::invalid(
                    "invalid _export-queue invocation".to_string(),
                    json,
                ));
            }
            return Ok(ParsedCli {
                lang_override,
                command: Command::InternalExportQueue,
            });
        }
        Some("_warm") => {
            if tokens.len() != 1 {
                return Err(CliError::invalid(
                    "invalid _warm invocation".to_string(),
                    json,
                ));
            }
            return Ok(ParsedCli {
                lang_override,
                command: Command::InternalWarm,
            });
        }
        _ => {}
    }

    let slice = if tokens.first().map(String::as_str) == Some("capture") {
        &tokens[1..]
    } else {
        &tokens[..]
    };

    let mut headless: Option<HeadlessTarget> = None;
    let mut output: Option<PathBuf> = None;
    let mut format: Option<OutputFormat> = None;
    let mut clipboard = false;
    let mut display: Option<usize> = None;
    let mut preset: Option<String> = None;
    let mut plugins: Option<String> = None;
    let mut no_plugins = false;
    let mut quick = false;
    let mut capture_mode: Option<CaptureMode> = None;

    let mut i = 0;
    while i < slice.len() {
        let tok = &slice[i];
        match tok.as_str() {
            "--fullscreen" => {
                headless = Some(HeadlessTarget::Fullscreen);
                i += 1;
            }
            "--clipboard" | "-c" => {
                clipboard = true;
                i += 1;
            }
            "--no-plugins" => {
                no_plugins = true;
                i += 1;
            }
            "--quick" | "-q" => {
                quick = true;
                i += 1;
            }
            "--live" => {
                if capture_mode == Some(CaptureMode::Freeze) {
                    return Err(CliError::invalid(
                        "--live and --freeze cannot be combined".to_string(),
                        json,
                    ));
                }
                capture_mode = Some(CaptureMode::Live);
                i += 1;
            }
            "--freeze" => {
                if capture_mode == Some(CaptureMode::Live) {
                    return Err(CliError::invalid(
                        "--live and --freeze cannot be combined".to_string(),
                        json,
                    ));
                }
                capture_mode = Some(CaptureMode::Freeze);
                i += 1;
            }
            "--preset" => {
                let raw = slice.get(i + 1).ok_or_else(|| {
                    CliError::invalid("missing value for --preset".to_string(), json)
                })?;
                preset = Some(raw.clone());
                i += 2;
            }
            "--plugins" => {
                let raw = slice.get(i + 1).ok_or_else(|| {
                    CliError::invalid("missing value for --plugins".to_string(), json)
                })?;
                plugins = Some(raw.clone());
                i += 2;
            }
            "--region" => {
                let raw = slice.get(i + 1).ok_or_else(|| {
                    CliError::invalid("missing value for --region".to_string(), json)
                })?;
                let rect = parse_region(raw).ok_or_else(|| {
                    CliError::invalid(format!("invalid --region (expected x,y,w,h): {raw}"), json)
                })?;
                headless = Some(HeadlessTarget::Region(rect));
                i += 2;
            }
            "--window" => {
                let raw = slice.get(i + 1).ok_or_else(|| {
                    CliError::invalid("missing value for --window".to_string(), json)
                })?;
                let id = raw
                    .parse::<u32>()
                    .map_err(|_| CliError::invalid(format!("invalid --window id: {raw}"), json))?;
                headless = Some(HeadlessTarget::Window(id));
                i += 2;
            }
            "--output" | "-o" => {
                let raw = slice.get(i + 1).ok_or_else(|| {
                    CliError::invalid("missing value for --output".to_string(), json)
                })?;
                output = Some(PathBuf::from(raw));
                i += 2;
            }
            "--format" | "-f" => {
                let raw = slice.get(i + 1).ok_or_else(|| {
                    CliError::invalid("missing value for --format".to_string(), json)
                })?;
                let parsed_fmt = OutputFormat::parse(raw).ok_or_else(|| {
                    CliError::invalid(
                        format!("invalid --format (expected png, avif, webp): {raw}"),
                        json,
                    )
                })?;
                format = Some(parsed_fmt);
                i += 2;
            }
            "--display" => {
                let raw = slice.get(i + 1).ok_or_else(|| {
                    CliError::invalid("missing value for --display".to_string(), json)
                })?;
                let idx = raw.parse::<usize>().map_err(|_| {
                    CliError::invalid(format!("invalid --display index: {raw}"), json)
                })?;
                display = Some(idx);
                i += 2;
            }
            unknown => {
                if let Some(val) = unknown.strip_prefix("--preset=") {
                    preset = Some(val.to_string());
                    i += 1;
                    continue;
                }
                if let Some(val) = unknown.strip_prefix("--plugins=") {
                    plugins = Some(val.to_string());
                    i += 1;
                    continue;
                }
                if let Some(val) = unknown.strip_prefix("--format=") {
                    let parsed_fmt = OutputFormat::parse(val).ok_or_else(|| {
                        CliError::invalid(
                            format!("invalid --format (expected png, avif, webp): {val}"),
                            json,
                        )
                    })?;
                    format = Some(parsed_fmt);
                    i += 1;
                    continue;
                }
                return Err(CliError::invalid(
                    format!("unknown argument: {unknown}"),
                    json,
                ));
            }
        }
    }

    if json && headless.is_none() {
        let locale = crate::i18n::resolve_locale(lang_override);
        let message = if locale.is_zh() {
            "交互式框选模式不支持 --json; 请配合 --fullscreen / --region / --window 使用"
                .to_string()
        } else {
            "interactive overlay cannot run with --json; pass --fullscreen, --region, or --window"
                .to_string()
        };
        return Err(CliError {
            code: "NON_INTERACTIVE_UNSUPPORTED",
            message,
            exit_code: 1,
            json: true,
        });
    }

    Ok(ParsedCli {
        lang_override,
        command: Command::Capture(CaptureArgs {
            headless,
            output,
            format,
            clipboard,
            display,
            preset,
            plugins,
            no_plugins,
            quick,
            capture_mode,
            json,
        }),
    })
}

fn parse_preset_cmd(
    rest: &[String],
    lang_override: Option<LangPref>,
    json: bool,
) -> Result<ParsedCli, CliError> {
    match rest.first().map(String::as_str) {
        Some("list") if rest.len() == 1 => Ok(ParsedCli {
            lang_override,
            command: Command::PresetList { json },
        }),
        Some("show") if rest.len() == 2 => Ok(ParsedCli {
            lang_override,
            command: Command::PresetShow {
                name: rest[1].clone(),
                json,
            },
        }),
        Some("set") if rest.len() == 3 => {
            let plugins = if rest[2].trim().eq_ignore_ascii_case("none") {
                Vec::new()
            } else {
                rest[2]
                    .split(',')
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect()
            };
            Ok(ParsedCli {
                lang_override,
                command: Command::PresetSet {
                    name: rest[1].clone(),
                    plugins,
                    json,
                },
            })
        }
        _ => Err(CliError::invalid(
            "usage: snap preset <list|show <name>|set <name> <plugins|none>>".to_string(),
            json,
        )),
    }
}

fn parse_plugin_cmd(
    rest: &[String],
    lang_override: Option<LangPref>,
    json: bool,
) -> Result<ParsedCli, CliError> {
    match rest.first().map(String::as_str) {
        Some("list") if rest.len() == 1 => Ok(ParsedCli {
            lang_override,
            command: Command::PluginList { json },
        }),
        Some("inspect") if rest.len() == 2 => Ok(ParsedCli {
            lang_override,
            command: Command::PluginInspect {
                id: rest[1].clone(),
                json,
            },
        }),
        Some(sub @ ("enable" | "disable")) if rest.len() >= 2 => {
            let id = rest[1].clone();
            let enable = *sub == *"enable";
            let mut preset: Option<String> = None;
            let mut i = 2;
            while i < rest.len() {
                if rest[i] == "--preset" {
                    let Some(val) = rest.get(i + 1) else {
                        return Err(CliError::invalid(
                            "missing value for --preset".to_string(),
                            json,
                        ));
                    };
                    preset = Some(val.clone());
                    i += 2;
                } else {
                    return Err(CliError::invalid(
                        format!("unknown argument: {}", rest[i]),
                        json,
                    ));
                }
            }
            Ok(ParsedCli {
                lang_override,
                command: Command::PluginToggle {
                    id,
                    enable,
                    preset,
                    json,
                },
            })
        }
        Some("inspect") => Err(CliError::invalid(
            "usage: snap plugin inspect <id>".to_string(),
            json,
        )),
        Some(other) => Err(CliError::invalid(
            format!("unknown plugin subcommand: {other}"),
            json,
        )),
        None => Err(CliError::invalid(
            "usage: snap plugin <list|inspect <id>|enable <id>|disable <id>>".to_string(),
            json,
        )),
    }
}

fn parse_perf_cmd(
    rest: &[String],
    lang_override: Option<LangPref>,
    json: bool,
) -> Result<ParsedCli, CliError> {
    match rest.first().map(String::as_str) {
        Some("clear") => {
            if let Some(extra) = rest.get(1) {
                return Err(CliError::invalid(
                    format!("unknown argument: {extra}"),
                    json,
                ));
            }
            return Ok(ParsedCli {
                lang_override,
                command: Command::PerfClear { json },
            });
        }
        Some("enable") => {
            if let Some(extra) = rest.get(1) {
                return Err(CliError::invalid(
                    format!("unknown argument: {extra}"),
                    json,
                ));
            }
            return Ok(ParsedCli {
                lang_override,
                command: Command::PerfSetEnabled {
                    enabled: true,
                    json,
                },
            });
        }
        Some("disable") => {
            if let Some(extra) = rest.get(1) {
                return Err(CliError::invalid(
                    format!("unknown argument: {extra}"),
                    json,
                ));
            }
            return Ok(ParsedCli {
                lang_override,
                command: Command::PerfSetEnabled {
                    enabled: false,
                    json,
                },
            });
        }
        _ => {}
    }

    let slice = if rest.first().map(String::as_str) == Some("show") {
        &rest[1..]
    } else {
        rest
    };

    let mut limit = crate::perf::DEFAULT_RECENT_LIMIT;
    let mut since_ms: Option<u64> = None;
    let mut event: Option<String> = None;
    let mut i = 0;
    while i < slice.len() {
        let tok = &slice[i];
        match tok.as_str() {
            "--limit" | "-n" => {
                let raw = slice.get(i + 1).ok_or_else(|| {
                    CliError::invalid("missing value for --limit".to_string(), json)
                })?;
                let val = raw.parse::<usize>().map_err(|_| {
                    CliError::invalid(format!("invalid --limit value: {raw}"), json)
                })?;
                limit = val.min(crate::perf::MAX_PERF_RECORDS);
                i += 2;
            }
            "--since" => {
                let raw = slice.get(i + 1).ok_or_else(|| {
                    CliError::invalid("missing value for --since".to_string(), json)
                })?;
                let ms = crate::perf::parse_duration_ms(raw).ok_or_else(|| {
                    CliError::invalid(
                        format!("invalid --since duration (expected e.g. 30m, 2h, 7d): {raw}"),
                        json,
                    )
                })?;
                since_ms = Some(ms);
                i += 2;
            }
            "--event" => {
                let raw = slice.get(i + 1).ok_or_else(|| {
                    CliError::invalid("missing value for --event".to_string(), json)
                })?;
                event = Some(raw.clone());
                i += 2;
            }
            unknown => {
                if let Some(raw) = unknown.strip_prefix("--limit=") {
                    let val = raw.parse::<usize>().map_err(|_| {
                        CliError::invalid(format!("invalid --limit value: {raw}"), json)
                    })?;
                    limit = val.min(crate::perf::MAX_PERF_RECORDS);
                    i += 1;
                    continue;
                }
                if let Some(raw) = unknown.strip_prefix("--since=") {
                    let ms = crate::perf::parse_duration_ms(raw).ok_or_else(|| {
                        CliError::invalid(
                            format!("invalid --since duration (expected e.g. 30m, 2h, 7d): {raw}"),
                            json,
                        )
                    })?;
                    since_ms = Some(ms);
                    i += 1;
                    continue;
                }
                if let Some(raw) = unknown.strip_prefix("--event=") {
                    event = Some(raw.to_string());
                    i += 1;
                    continue;
                }
                return Err(CliError::invalid(
                    format!("unknown perf argument: {unknown}"),
                    json,
                ));
            }
        }
    }

    Ok(ParsedCli {
        lang_override,
        command: Command::PerfShow {
            limit,
            since_ms,
            event,
            json,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn parses_version_help_and_json_errors() {
        assert_eq!(
            parse_args(&args(&["--version", "--json"])).unwrap().command,
            Command::Version { json: true }
        );
        assert_eq!(
            parse_args(&args(&["-h"])).unwrap().command,
            Command::Help { json: false }
        );
        let err = parse_args(&args(&["--unknown-flag", "--json"])).unwrap_err();
        assert_eq!(err.code, "INVALID_ARGUMENT");
        assert_eq!(err.exit_code, 2);
        assert!(err.json);

        let block_err = parse_args(&args(&["--json"])).unwrap_err();
        assert_eq!(block_err.code, "NON_INTERACTIVE_UNSUPPORTED");
        assert_eq!(block_err.exit_code, 1);
    }

    #[test]
    fn parses_headless_region_and_plugin_commands() {
        let parsed = parse_args(&args(&[
            "--region",
            "10,20,300,200",
            "--clipboard",
            "-o",
            "/tmp/out.png",
            "--json",
        ]))
        .unwrap();
        assert_eq!(
            parsed.command,
            Command::Capture(CaptureArgs {
                headless: Some(HeadlessTarget::Region(LogicalRect {
                    x: 10.0,
                    y: 20.0,
                    w: 300.0,
                    h: 200.0
                })),
                output: Some(PathBuf::from("/tmp/out.png")),
                format: None,
                clipboard: true,
                display: None,
                preset: None,
                plugins: None,
                no_plugins: false,
                quick: false,
                capture_mode: None,
                json: true,
            })
        );
        assert_eq!(
            parse_args(&args(&["plugin", "inspect", "builtin.arrow", "--json"]))
                .unwrap()
                .command,
            Command::PluginInspect {
                id: "builtin.arrow".to_string(),
                json: true,
            }
        );
        assert_eq!(
            parse_args(&args(&["--preset", "minimal", "--quick"]))
                .unwrap()
                .command,
            Command::Capture(CaptureArgs {
                headless: None,
                output: None,
                format: None,
                clipboard: false,
                display: None,
                preset: Some("minimal".to_string()),
                plugins: None,
                no_plugins: false,
                quick: true,
                capture_mode: None,
                json: false,
            })
        );
        assert_eq!(
            parse_args(&args(&["history"])).unwrap().command,
            Command::History
        );
        assert_eq!(
            parse_args(&args(&[
                "perf", "show", "--limit", "25", "--since", "2h", "--event", "warm", "--json"
            ]))
            .unwrap()
            .command,
            Command::PerfShow {
                limit: 25,
                since_ms: Some(7_200_000),
                event: Some("warm".to_string()),
                json: true,
            }
        );
        assert_eq!(
            parse_args(&args(&["perf", "clear", "--json"]))
                .unwrap()
                .command,
            Command::PerfClear { json: true }
        );
        assert_eq!(
            parse_args(&args(&["perf", "disable"])).unwrap().command,
            Command::PerfSetEnabled {
                enabled: false,
                json: false,
            }
        );
        assert_eq!(
            parse_args(&args(&["perf", "--since", "bogus"]))
                .unwrap_err()
                .code,
            "INVALID_ARGUMENT"
        );
        assert_eq!(
            parse_args(&args(&["perf", "--limit", "nope"]))
                .unwrap_err()
                .code,
            "INVALID_ARGUMENT"
        );
        assert_eq!(
            parse_args(&args(&[
                "plugin",
                "enable",
                "builtin.loupe",
                "--preset",
                "mosaic"
            ]))
            .unwrap()
            .command,
            Command::PluginToggle {
                id: "builtin.loupe".to_string(),
                enable: true,
                preset: Some("mosaic".to_string()),
                json: false,
            }
        );
    }

    #[test]
    fn rejects_non_finite_and_out_of_bounds_internal_pin_and_scroll_args() {
        assert!(
            parse_args(&args(&[
                "_pin",
                "/tmp/snap-pin-1.rgba",
                "-10",
                "20",
                "300",
                "200",
                "900",
            ]))
            .is_ok()
        );
        assert!(
            parse_args(&args(&[
                "_scroll", "0", "0", "400", "300", "1", "2.0", "900", "png", "balanced", "0",
            ]))
            .is_ok()
        );

        for bad_pin in [
            &["_pin", "/tmp/a.png", "NaN", "0", "100", "100", "900"][..],
            &["_pin", "/tmp/a.png", "0", "inf", "100", "100", "900"][..],
            &["_pin", "/tmp/a.png", "0", "0", "0", "100", "900"][..],
            &["_pin", "/tmp/a.png", "0", "0", "-1", "100", "900"][..],
            &["_pin", "/tmp/a.png", "0", "0", "1e20", "100", "900"][..],
            &["_pin", "/tmp/a.png", "0", "0", "100", "32769", "900"][..],
            &["_pin", "/tmp/a.png", "0", "0", "100", "100", "-inf"][..],
        ] {
            let err = parse_args(&args(bad_pin)).unwrap_err();
            assert_eq!(
                err.code, "INVALID_ARGUMENT",
                "expected reject for {bad_pin:?}"
            );
        }

        for bad_scroll in [
            &[
                "_scroll", "NaN", "0", "100", "100", "1", "2.0", "900", "png", "balanced", "0",
            ][..],
            &[
                "_scroll", "0", "0", "-1", "100", "1", "2.0", "900", "png", "balanced", "0",
            ][..],
            &[
                "_scroll", "0", "0", "1e20", "100", "1", "2.0", "900", "png", "balanced", "0",
            ][..],
            &[
                "_scroll", "0", "0", "100", "0", "1", "2.0", "900", "png", "balanced", "0",
            ][..],
            &[
                "_scroll", "0", "0", "100", "100", "1", "0", "900", "png", "balanced", "0",
            ][..],
            &[
                "_scroll", "0", "0", "100", "100", "1", "-2.0", "900", "png", "balanced", "0",
            ][..],
            &[
                "_scroll", "0", "0", "100", "100", "1", "17.0", "900", "png", "balanced", "0",
            ][..],
            &[
                "_scroll", "0", "0", "100", "100", "1", "inf", "900", "png", "balanced", "0",
            ][..],
            &[
                "_scroll", "0", "0", "100", "100", "1", "2.0", "NaN", "png", "balanced", "0",
            ][..],
        ] {
            let err = parse_args(&args(bad_scroll)).unwrap_err();
            assert_eq!(
                err.code, "INVALID_ARGUMENT",
                "expected reject for {bad_scroll:?}"
            );
        }
    }

    #[test]
    fn parses_live_and_freeze_flags_and_rejects_combination() {
        match parse_args(&args(&["--live"])).unwrap().command {
            Command::Capture(c) => assert_eq!(c.capture_mode, Some(CaptureMode::Live)),
            other => panic!("expected Capture, got {other:?}"),
        }
        match parse_args(&args(&["--freeze"])).unwrap().command {
            Command::Capture(c) => assert_eq!(c.capture_mode, Some(CaptureMode::Freeze)),
            other => panic!("expected Capture, got {other:?}"),
        }
        let err = parse_args(&args(&["--live", "--freeze"])).unwrap_err();
        assert_eq!(err.code, "INVALID_ARGUMENT");
        assert_eq!(err.exit_code, 2);
    }
}
