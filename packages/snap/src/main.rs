mod cli;
mod compositor;
mod config;
mod coords;
mod export;
mod export_queue;
mod history;
#[cfg(target_os = "macos")]
mod history_macos;
mod i18n;
mod lock;
mod ocr;
mod overlay;
mod pal;
mod perf;
mod pin;
#[cfg(target_os = "macos")]
mod pin_macos;
mod plugin;
mod render;
mod scene;
mod scroll;
#[cfg(target_os = "macos")]
mod scroll_macos;
#[cfg(any(not(target_os = "macos"), test))]
mod settings;
#[cfg(target_os = "macos")]
mod settings_macos;
mod telemetry;
mod text;
mod theme;
mod warm;

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process::{Command as ProcessCommand, ExitCode, Stdio};

use serde_json::{Value, json};

use crate::cli::{CaptureArgs, CliError, Command, HeadlessTarget};
use crate::config::{
    BUILTIN_CROSSHAIR, BUILTIN_OCR, BUILTIN_OPTIMIZE, BUILTIN_PIN, BUILTIN_SCROLL,
    RuntimeSessionConfig, SnapConfig, load_config, save_config, scan_external_plugins,
};
use crate::coords::LogicalRect;
use crate::export::{OutputFormat, downscale_retina_if_enabled, encode_with_optional_plugin};
use crate::i18n::{
    LangPref, Locale, UiStrings, V3UiStrings, V4UiStrings, V6UiStrings, render_help,
    resolve_locale, stdout_allows_color,
};
use crate::overlay::{InteractiveOutcome, InteractiveSessionSource};
use crate::pal::CaptureErrorKind;
use crate::plugin::arrow::ArrowPlugin;
use crate::plugin::aspect;
use crate::plugin::backdrop;
use crate::plugin::counter::CounterPlugin;
use crate::plugin::emoji::EmojiPlugin;
use crate::plugin::highlight::HighlightPlugin;
use crate::plugin::loupe::LoupePlugin;
use crate::plugin::marker::MarkerPlugin;
use crate::plugin::mosaic::MosaicPlugin;
use crate::plugin::optimize::{LosslessLevel, OptimizePlugin};
use crate::plugin::pixel_snap;
use crate::plugin::shape_annotate::ShapeAnnotatePlugin;
use crate::plugin::sticker::StickerPlugin;
use crate::plugin::text_annotate::TextAnnotatePlugin;
use crate::plugin::{CanvasToolPlugin, ExportOptimizePlugin, LoadedPlugins};
use crate::scene::SelectionShape;

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn emit_json(value: &Value) {
    if let Ok(s) = serde_json::to_string(value) {
        println!("{s}");
    }
}

fn emit_error(code: &'static str, message: &str, json_mode: bool) {
    telemetry::track(telemetry::TelemetryEvent::ErrorOccurred { code });
    if json_mode {
        let payload = json!({
            "ok": false,
            "error": {
                "code": code,
                "message": message,
            }
        });
        if let Ok(s) = serde_json::to_string(&payload) {
            eprintln!("{s}");
        }
    } else {
        eprintln!("error [{code}]: {message}");
    }
}

fn run_settings_command(locale: Locale) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        use crate::lock::{SettingsInstanceLock, SettingsLockOutcome};
        let _settings_lock = match SettingsInstanceLock::try_acquire()? {
            SettingsLockOutcome::Acquired(guard) => guard,
            SettingsLockOutcome::AlreadyRunning(pid_opt) => {
                if let Some(pid) = pid_opt {
                    use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
                    if let Some(app) =
                        NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
                    {
                        app.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows);
                    }
                }
                return Ok(());
            }
        };
        settings_macos::run_settings_window_macos(locale)
    }
    #[cfg(not(target_os = "macos"))]
    {
        settings::run_settings_window(locale)
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let parsed = match cli::parse_args(&args) {
        Ok(p) => p,
        Err(CliError {
            code,
            message,
            exit_code,
            json,
        }) => {
            emit_error(code, &message, json);
            return ExitCode::from(u8::try_from(exit_code).unwrap_or(1));
        }
    };

    // Line-1 极速热待机直通: 交互截图在读取配置、解析语言与初始化 AppKit 之前直连 Unix Socket (<3ms 客户端开销)
    if let Command::Capture(ref c) = parsed.command
        && c.headless.is_none()
    {
        let (exe_mtime_ns, exe_len) = warm::current_exe_fingerprint();
        let req = warm::WarmTriggerRequest {
            preset: c.preset.clone(),
            plugins: c.plugins.clone(),
            no_plugins: c.no_plugins,
            quick: c.quick,
            capture_mode: c.capture_mode.map(|m| m.as_str().to_string()),
            locale: parsed.lang_override.map(|p| p.as_str().to_string()),
            output: c.output.as_ref().map(|p| p.display().to_string()),
            format: c.format.map(|f| f.as_str().to_string()),
            copy: c.clipboard,
            save: c.output.is_some(),
            tcc_host_app: env::var("SNAP_TCC_HOST_APP").ok(),
            tcc_host_path: env::var("SNAP_TCC_HOST_PATH").ok(),
            exe_mtime_ns,
            exe_len,
            triggered_at_us: Some(telemetry::unix_timestamp_us()),
            shutdown: false,
        };
        match warm::try_trigger_warm_standby(&req) {
            warm::WarmTriggerResult::Dispatched => {
                telemetry::track(telemetry::TelemetryEvent::WarmDispatch {
                    outcome: "dispatched",
                });
                telemetry::flush();
                return ExitCode::SUCCESS;
            }
            warm::WarmTriggerResult::AlreadyActive => {
                telemetry::track(telemetry::TelemetryEvent::WarmDispatch {
                    outcome: "already_active",
                });
                telemetry::flush();
                return ExitCode::SUCCESS;
            }
            warm::WarmTriggerResult::FallbackCold => {
                telemetry::track(telemetry::TelemetryEvent::WarmDispatch {
                    outcome: "fallback_cold",
                });
            }
        }
    }

    let locale = resolve_locale(parsed.lang_override);
    telemetry::set_locale(locale);

    let (cmd_name, cmd_json, cmd_quick, cmd_preset_kind) = match &parsed.command {
        Command::Version { json } => ("version", *json, false, "none"),
        Command::Help { json } => ("help", *json, false, "none"),
        Command::Lang { json, .. } => ("lang", *json, false, "none"),
        Command::Settings => ("settings", false, false, "none"),
        Command::History => ("history", false, false, "none"),
        Command::PresetList { json } => ("preset_list", *json, false, "none"),
        Command::PresetShow { json, .. } => ("preset_show", *json, false, "none"),
        Command::PresetSet { json, .. } => ("preset_set", *json, false, "none"),
        Command::Doctor { json } => ("doctor", *json, false, "none"),
        Command::PluginList { json } => ("plugin_list", *json, false, "none"),
        Command::PluginInspect { json, .. } => ("plugin_inspect", *json, false, "none"),
        Command::PluginToggle { json, .. } => ("plugin_toggle", *json, false, "none"),
        Command::PerfShow { json, .. } => ("perf_show", *json, false, "none"),
        Command::PerfClear { json } => ("perf_clear", *json, false, "none"),
        Command::PerfSetEnabled { enabled, json } => (
            if *enabled {
                "perf_enable"
            } else {
                "perf_disable"
            },
            *json,
            false,
            "none",
        ),
        Command::InternalPin { .. } => ("internal_pin", false, false, "none"),
        Command::InternalScroll { .. } => ("internal_scroll", false, false, "none"),
        Command::InternalExportQueue => ("internal_export_queue", false, false, "none"),
        Command::InternalWarm => ("internal_warm", false, false, "none"),
        Command::Capture(c) => (
            if c.headless.is_some() {
                "capture_headless"
            } else {
                "capture_interactive"
            },
            c.json,
            c.quick,
            c.preset
                .as_deref()
                .map_or("default", telemetry::classify_preset_kind),
        ),
    };
    telemetry::track(telemetry::TelemetryEvent::CliInvoked {
        command: cmd_name,
        json: cmd_json,
        quick: cmd_quick,
        preset_kind: cmd_preset_kind,
    });

    match parsed.command {
        Command::Version { json } => {
            if json {
                emit_json(&json!({ "ok": true, "version": VERSION }));
            } else {
                println!("{VERSION}");
            }
            ExitCode::SUCCESS
        }
        Command::Help { json } => {
            if json {
                let text = render_help(locale, VERSION, false);
                emit_json(&json!({ "ok": true, "help": text }));
            } else {
                let text = render_help(locale, VERSION, stdout_allows_color());
                println!("{text}");
            }
            ExitCode::SUCCESS
        }
        Command::Lang { value, json } => run_lang(value, locale, json),
        Command::Settings => match run_settings_command(locale) {
            Ok(()) => ExitCode::SUCCESS,
            Err(msg) => {
                emit_error("SETTINGS_FAILED", &msg, false);
                ExitCode::from(1)
            }
        },
        Command::History => {
            #[cfg(target_os = "macos")]
            {
                match history_macos::run_history_window(locale) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(msg) => {
                        emit_error("HISTORY_FAILED", &msg, false);
                        ExitCode::from(1)
                    }
                }
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = locale;
                emit_error(
                    "UNSUPPORTED_PLATFORM",
                    "history window is currently supported on macOS only",
                    false,
                );
                ExitCode::from(1)
            }
        }
        Command::PresetList { json } => run_preset_list(json),
        Command::PresetShow { name, json } => run_preset_show(&name, json),
        Command::PresetSet {
            name,
            plugins,
            json,
        } => run_preset_set(&name, plugins, json),
        Command::Doctor { json } => run_doctor(locale, json),
        Command::PluginList { json } => run_plugin_list(locale, json),
        Command::PluginInspect { id, json } => run_plugin_inspect(&id, locale, json),
        Command::PluginToggle {
            id,
            enable,
            preset,
            json,
        } => run_plugin_toggle(&id, enable, preset.as_deref(), json),
        Command::PerfShow {
            limit,
            since_ms,
            event,
            json,
        } => run_perf_show(limit, since_ms, event, locale, json),
        Command::PerfClear { json } => run_perf_clear(locale, json),
        Command::PerfSetEnabled { enabled, json } => run_perf_set_enabled(enabled, locale, json),
        Command::InternalPin {
            path,
            x,
            y,
            w,
            h,
            primary_h,
        } => {
            let rect = LogicalRect { x, y, w, h };
            match pin::run_pin_window(path, rect, primary_h, locale) {
                Ok(()) => ExitCode::SUCCESS,
                Err(msg) => {
                    emit_error("PIN_FAILED", &msg, false);
                    ExitCode::from(1)
                }
            }
        }
        Command::InternalScroll {
            x,
            y,
            w,
            h,
            display_id,
            scale,
            primary_h,
            format,
            lossless,
            downscale_2x,
        } => {
            #[cfg(target_os = "macos")]
            {
                let rect = LogicalRect { x, y, w, h };
                match scroll_macos::run_scroll_window_macos(
                    rect,
                    display_id,
                    scale,
                    primary_h,
                    format,
                    lossless,
                    downscale_2x,
                    locale,
                ) {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(msg) => {
                        emit_error("SCROLL_FAILED", &msg, false);
                        ExitCode::from(1)
                    }
                }
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = (
                    x,
                    y,
                    w,
                    h,
                    display_id,
                    scale,
                    primary_h,
                    format,
                    lossless,
                    downscale_2x,
                    locale,
                );
                emit_error(
                    "UNSUPPORTED_PLATFORM",
                    "scrolling long screenshot is currently supported on macOS only",
                    false,
                );
                ExitCode::from(1)
            }
        }
        Command::InternalExportQueue => match export_queue::run_export_queue_worker(locale) {
            Ok(()) => ExitCode::SUCCESS,
            Err(msg) => {
                emit_error("EXPORT_QUEUE_FAILED", &msg, false);
                ExitCode::from(1)
            }
        },
        Command::InternalWarm => match overlay::run_warm_standby_server() {
            Ok(()) => ExitCode::SUCCESS,
            Err(msg) => {
                emit_error("WARM_STANDBY_FAILED", &msg, false);
                ExitCode::from(1)
            }
        },
        Command::Capture(c) => run_capture(c, locale, parsed.lang_override),
    }
}

fn run_lang(value: Option<LangPref>, locale: Locale, json_mode: bool) -> ExitCode {
    let mut cfg = load_config();
    match value {
        None => {
            let saved = cfg.lang;
            if json_mode {
                emit_json(&json!({
                    "ok": true,
                    "preference": saved.as_str(),
                    "locale": locale.as_str(),
                    "configPath": config::main_config_path().map(|p| p.display().to_string()),
                }));
            } else if locale.is_zh() {
                println!("当前语言: {} (偏好: {})", locale.as_str(), saved.as_str());
            } else {
                println!(
                    "Current locale: {} (preference: {})",
                    locale.as_str(),
                    saved.as_str()
                );
            }
            ExitCode::SUCCESS
        }
        Some(pref) => {
            cfg.lang = pref;
            match save_config(&cfg) {
                Ok(path) => {
                    let effective = resolve_locale(Some(pref));
                    if json_mode {
                        emit_json(&json!({
                            "ok": true,
                            "preference": pref.as_str(),
                            "locale": effective.as_str(),
                            "configPath": path.display().to_string(),
                        }));
                    } else if effective.is_zh() {
                        println!("已保存语言偏好 {} -> {}", pref.as_str(), path.display());
                    } else {
                        println!(
                            "Saved language preference {} -> {}",
                            pref.as_str(),
                            path.display()
                        );
                    }
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    emit_error("CONFIG_WRITE_FAILED", &err, json_mode);
                    ExitCode::from(1)
                }
            }
        }
    }
}

fn run_preset_list(json_mode: bool) -> ExitCode {
    let cfg = load_config();
    if json_mode {
        emit_json(&json!({
            "ok": true,
            "defaultPreset": cfg.default_preset,
            "presets": cfg.presets,
        }));
    } else {
        for (name, preset) in &cfg.presets {
            let marker = if name == &cfg.default_preset {
                "*"
            } else {
                " "
            };
            let plugins = if preset.plugins.is_empty() {
                "none".to_string()
            } else {
                preset.plugins.join(", ")
            };
            println!("{marker} {name:<10} plugins=[{plugins}]");
        }
    }
    ExitCode::SUCCESS
}

fn run_preset_show(name: &str, json_mode: bool) -> ExitCode {
    let cfg = load_config();
    let Some(preset) = cfg.presets.get(name) else {
        emit_error(
            "PRESET_NOT_FOUND",
            &format!("unknown preset: {name}"),
            json_mode,
        );
        return ExitCode::from(1);
    };
    if json_mode {
        emit_json(&json!({
            "ok": true,
            "name": name,
            "preset": preset,
        }));
    } else {
        println!(
            "{}",
            serde_json::to_string_pretty(preset).unwrap_or_default()
        );
    }
    ExitCode::SUCCESS
}

fn run_preset_set(name: &str, plugins: Vec<String>, json_mode: bool) -> ExitCode {
    let mut cfg = load_config();
    let entry = cfg
        .presets
        .entry(name.to_string())
        .or_insert_with(|| config::PresetConfig {
            plugins: Vec::new(),
            show_hover_settings_hint: None,
        });
    entry.plugins = plugins.clone();
    if name == "full" {
        cfg.full_preset_customized = true;
    }
    match save_config(&cfg) {
        Ok(path) => {
            if json_mode {
                emit_json(&json!({
                    "ok": true,
                    "name": name,
                    "plugins": plugins,
                    "configPath": path.display().to_string(),
                }));
            } else {
                println!("Updated preset '{name}' -> {}", path.display());
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            emit_error("CONFIG_WRITE_FAILED", &err, json_mode);
            ExitCode::from(1)
        }
    }
}

fn run_plugin_toggle(
    id: &str,
    enable: bool,
    preset_override: Option<&str>,
    json_mode: bool,
) -> ExitCode {
    let mut cfg = load_config();
    let target_name = preset_override.unwrap_or(&cfg.default_preset).to_string();
    let Some(preset) = cfg.presets.get_mut(&target_name) else {
        emit_error(
            "PRESET_NOT_FOUND",
            &format!("unknown preset: {target_name}"),
            json_mode,
        );
        return ExitCode::from(1);
    };
    if enable {
        if !preset.plugins.iter().any(|p| p == id) {
            preset.plugins.push(id.to_string());
        }
    } else {
        preset.plugins.retain(|p| p != id);
    }
    let updated = preset.plugins.clone();
    match save_config(&cfg) {
        Ok(path) => {
            if json_mode {
                emit_json(&json!({
                    "ok": true,
                    "preset": target_name,
                    "plugin": id,
                    "enabled": enable,
                    "plugins": updated,
                    "configPath": path.display().to_string(),
                }));
            } else {
                let state = if enable { "enabled" } else { "disabled" };
                println!("{state} {id} in preset '{target_name}'");
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            emit_error("CONFIG_WRITE_FAILED", &err, json_mode);
            ExitCode::from(1)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_doctor_json(
    exe_path: Option<&str>,
    canonical_exe_path: &str,
    screen_recording: bool,
    accessibility: bool,
    tcc_host: Option<&pal::TccHostApp>,
    clipboard_ready: bool,
    displays: &[pal::DisplaySummary],
    visible_windows: &[crate::coords::WindowInfo],
    plugin_dir: Option<&std::path::Path>,
    plugin_dir_exists: bool,
) -> Value {
    let display_vals: Vec<Value> = displays
        .iter()
        .map(|d| {
            json!({
                "id": d.id,
                "name": d.name,
                "widthLogical": d.width_logical,
                "heightLogical": d.height_logical,
                "scaleFactor": d.scale_factor,
                "primary": d.is_primary,
            })
        })
        .collect();
    let top_windows: Vec<Value> = visible_windows
        .iter()
        .take(5)
        .map(|w| {
            json!({
                "id": w.id,
                "app": w.app_name,
                "x": w.rect.x,
                "y": w.rect.y,
                "w": w.rect.w,
                "h": w.rect.h,
            })
        })
        .collect();
    json!({
        "ok": true,
        "os": env::consts::OS,
        "arch": env::consts::ARCH,
        "version": VERSION,
        "binaryPath": exe_path,
        "canonicalBinaryPath": canonical_exe_path,
        "screenRecordingPermission": screen_recording,
        "accessibilityPermission": accessibility,
        "tccHostApp": tcc_host.map(|h| h.display_name.as_str()),
        "tccHostPath": tcc_host.map(|h| h.bundle_path.display().to_string()),
        "clipboardReady": clipboard_ready,
        "displays": display_vals,
        "visibleWindows": visible_windows.len(),
        "topWindows": top_windows,
        "pluginDir": plugin_dir.map(|p| p.display().to_string()),
        "pluginDirExists": plugin_dir_exists,
    })
}

fn run_doctor(locale: Locale, json_mode: bool) -> ExitCode {
    let permission = pal::has_screen_recording_permission();
    let accessibility = pal::has_accessibility_permission();
    let tcc_host = pal::detect_tcc_host_app();
    let clipboard_ready = pal::check_clipboard_ready();
    let displays = pal::list_display_summaries().unwrap_or_default();
    let visible_windows = pal::collect_visible_windows();
    let plugin_dir = i18n::plugin_dir();
    let plugin_dir_exists = plugin_dir.as_ref().is_some_and(|p| p.is_dir());
    let exe_path = env::current_exe().ok().map(|p| p.display().to_string());
    let canonical_exe_path = pal::canonical_binary_path().display().to_string();

    if json_mode {
        emit_json(&build_doctor_json(
            exe_path.as_deref(),
            &canonical_exe_path,
            permission,
            accessibility,
            tcc_host.as_ref(),
            clipboard_ready,
            &displays,
            &visible_windows,
            plugin_dir.as_deref(),
            plugin_dir_exists,
        ));
    } else if locale.is_zh() {
        println!(
            "snap v{VERSION} ({} / {})",
            env::consts::OS,
            env::consts::ARCH
        );
        println!(
            "  屏幕录制权限: {}",
            if permission {
                "已授权 ✓"
            } else {
                "未授权 ✗"
            }
        );
        println!(
            "  辅助功能权限: {}",
            if accessibility {
                "已授权 ✓"
            } else {
                "未授权 (可选: Tab 元素吸附 / 长截图自动滚动)"
            }
        );
        if let Some(host) = &tcc_host {
            println!(
                "  权限归属应用: {} ({})",
                host.display_name,
                host.bundle_path.display()
            );
        }
        println!("  可执行文件:   {canonical_exe_path}");
        if cfg!(target_os = "macos") && (!permission || !accessibility) {
            if let Some(host) = &tcc_host {
                println!(
                    "  授权提示:     macOS 系统设置列表中不会显示 Snap，请在「屏幕录制」或「辅助功能 / 设备控制和数据访问」中开启「{}」",
                    host.display_name
                );
            } else {
                println!(
                    "  授权提示:     若系统设置列表中未显示 snap，请点击「+」添加 {canonical_exe_path}"
                );
            }
        }
        println!(
            "  系统剪贴板:   {}",
            if clipboard_ready {
                "可用 ✓"
            } else {
                "不可用 ✗"
            }
        );
        println!("  显示器数量:   {}", displays.len());
        println!("  可见窗口数:   {}", visible_windows.len());
        if let Some(dir) = &plugin_dir {
            println!(
                "  插件目录:     {} ({})",
                dir.display(),
                if plugin_dir_exists {
                    "存在"
                } else {
                    "未初始化"
                }
            );
        }
    } else {
        println!(
            "snap v{VERSION} ({} / {})",
            env::consts::OS,
            env::consts::ARCH
        );
        println!(
            "  Screen Recording: {}",
            if permission { "granted" } else { "denied" }
        );
        println!(
            "  Accessibility:    {}",
            if accessibility {
                "granted"
            } else {
                "denied (optional: Tab UI-element snap & auto-scroll)"
            }
        );
        if let Some(host) = &tcc_host {
            println!(
                "  Permission Host:  {} ({})",
                host.display_name,
                host.bundle_path.display()
            );
        }
        println!("  Canonical Binary: {canonical_exe_path}");
        if cfg!(target_os = "macos") && (!permission || !accessibility) {
            if let Some(host) = &tcc_host {
                println!(
                    "  Hint:             macOS lists \"{}\" instead of Snap; enable it in Screen Recording or Accessibility / Device Control & Data Access",
                    host.display_name
                );
            } else {
                println!(
                    "  Hint:             if snap is not listed in System Settings, click '+' and add {canonical_exe_path}"
                );
            }
        }
        println!(
            "  Clipboard:        {}",
            if clipboard_ready {
                "ready"
            } else {
                "unavailable"
            }
        );
        println!("  Displays:         {}", displays.len());
        println!("  Visible Windows:  {}", visible_windows.len());
        if let Some(dir) = &plugin_dir {
            println!(
                "  Plugin Dir:       {} ({})",
                dir.display(),
                if plugin_dir_exists {
                    "exists"
                } else {
                    "missing"
                }
            );
        }
    }
    ExitCode::SUCCESS
}

fn builtin_plugins(locale: Locale) -> Vec<Value> {
    let arrow = ArrowPlugin::default().meta();
    let shape_box = ShapeAnnotatePlugin::default().meta();
    let marker = MarkerPlugin::default().meta();
    let counter = CounterPlugin::default().meta();
    let text = TextAnnotatePlugin::default().meta();
    let sticker = StickerPlugin::default().meta();
    let emoji = EmojiPlugin::default().meta();
    let mosaic = MosaicPlugin::default().meta();
    let highlight = HighlightPlugin::default().meta();
    let loupe = LoupePlugin::default().meta();
    let backdrop_m = backdrop::meta();
    let pixel_snap_m = pixel_snap::meta();
    let aspect_m = aspect::meta();
    let ui = UiStrings::for_locale(locale);
    let v3 = V3UiStrings::for_locale(locale);
    let v4 = V4UiStrings::for_locale(locale);
    let v6 = V6UiStrings::for_locale(locale);

    let mut out = vec![json!({
        "id": BUILTIN_CROSSHAIR,
        "tier": "hover-builtin",
        "group": "hover",
        "name": v3.crosshair,
        "shortcut": "-",
        "defaultEnabled": false,
        "status": "ready",
    })];
    out.extend(
        [
            arrow,
            shape_box,
            marker,
            counter,
            text,
            sticker,
            emoji,
            mosaic,
            highlight,
            loupe,
            backdrop_m,
            pixel_snap_m,
            aspect_m,
        ]
        .into_iter()
        .map(|m| {
            json!({
                "id": m.id,
                "tier": "canvas-builtin",
                "group": m.group.as_str(),
                "name": m.localized_name(locale),
                "shortcut": m.shortcut.to_string(),
                "status": "ready",
            })
        }),
    );
    out.push(json!({
        "id": BUILTIN_PIN,
        "tier": "action-builtin",
        "group": "action",
        "name": ui.pin,
        "shortcut": "P",
        "status": "ready",
    }));
    out.push(json!({
        "id": BUILTIN_OCR,
        "tier": "action-builtin",
        "group": "action",
        "name": v4.ocr_label,
        "shortcut": "O",
        "status": "ready",
    }));
    out.push(json!({
        "id": BUILTIN_SCROLL,
        "tier": "action-builtin",
        "group": "action",
        "name": v4.scroll_label,
        "shortcut": "L",
        "status": "ready",
    }));
    out.push(json!({
        "id": BUILTIN_OPTIMIZE,
        "tier": "action-builtin",
        "group": "action",
        "name": v6.optimize_label,
        "shortcut": "Shift+S",
        "status": "ready",
    }));
    out
}

fn scan_external_manifests(locale: Locale) -> Vec<Value> {
    let mut items: Vec<Value> = scan_external_plugins()
        .into_iter()
        .map(|m| {
            json!({
                "id": m.id,
                "version": m.version,
                "tier": m.tier,
                "name": m.localized_name(locale),
                "shortcut": m.shortcut.map_or_else(|| "-".to_string(), |c| c.to_string()),
                "manifestPath": m.manifest_path.display().to_string(),
                "status": "ready",
            })
        })
        .collect();
    if let Some(dir) = i18n::plugin_dir()
        && let Ok(entries) = fs::read_dir(dir)
    {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir()
                && p.join("plugin.toml").is_file()
                && !p.join("plugin.json").is_file()
                && let Some(name) = p.file_name().and_then(|s| s.to_str())
            {
                items.push(json!({
                    "id": name,
                    "tier": "legacy-toml",
                    "name": name,
                    "manifestPath": p.join("plugin.toml").display().to_string(),
                    "status": "migrate-to-plugin.json",
                }));
            }
        }
    }
    items
}

fn run_plugin_list(locale: Locale, json_mode: bool) -> ExitCode {
    let mut all = builtin_plugins(locale);
    all.extend(scan_external_manifests(locale));
    if json_mode {
        emit_json(&json!({ "ok": true, "plugins": all }));
    } else {
        for p in &all {
            let id = p["id"].as_str().unwrap_or("");
            let tier = p["tier"].as_str().unwrap_or("");
            let shortcut = p["shortcut"].as_str().unwrap_or("-");
            let name = p["name"].as_str().unwrap_or(id);
            println!("{id:<20} [{tier}]  shortcut={shortcut}  {name}");
        }
    }
    ExitCode::SUCCESS
}

fn run_plugin_inspect(id: &str, locale: Locale, json_mode: bool) -> ExitCode {
    let mut all = builtin_plugins(locale);
    all.extend(scan_external_manifests(locale));
    if let Some(found) = all.into_iter().find(|p| p["id"].as_str() == Some(id)) {
        if json_mode {
            emit_json(&json!({ "ok": true, "plugin": found }));
        } else {
            println!(
                "{}",
                serde_json::to_string_pretty(&found).unwrap_or_default()
            );
        }
        ExitCode::SUCCESS
    } else {
        emit_error(
            "PLUGIN_NOT_FOUND",
            &format!("plugin not found: {id}"),
            json_mode,
        );
        ExitCode::from(1)
    }
}

fn run_perf_show(
    limit: usize,
    since_ms: Option<u64>,
    event_filter: Option<String>,
    locale: Locale,
    json_mode: bool,
) -> ExitCode {
    let cfg = load_config();
    let (enabled, disabled_reason) = telemetry::local_perf_status(cfg.record_perf_metrics);
    let Some(root) = perf::perf_root_dir() else {
        emit_error(
            "CONFIG_DIR_UNAVAILABLE",
            "unable to resolve config directory for performance metrics",
            json_mode,
        );
        return ExitCode::from(1);
    };
    let (records, storage_bytes) = perf::load_records_from_dir(&root);
    let query = perf::PerfQuery {
        limit,
        since_ms,
        event_filter,
    };
    let report = perf::build_report(
        records,
        storage_bytes,
        perf::perf_log_path(&root).display().to_string(),
        enabled,
        disabled_reason.map(str::to_string),
        &query,
        telemetry::unix_timestamp_ms(),
    );
    if json_mode {
        match serde_json::to_value(&report) {
            Ok(val) => emit_json(&val),
            Err(err) => {
                emit_error("SERIALIZE_FAILED", &err.to_string(), true);
                return ExitCode::from(1);
            }
        }
    } else {
        let text = perf::render_perf_report(&report, locale, stdout_allows_color());
        println!("{text}");
    }
    ExitCode::SUCCESS
}

fn run_perf_clear(locale: Locale, json_mode: bool) -> ExitCode {
    let Some(root) = perf::perf_root_dir() else {
        emit_error(
            "CONFIG_DIR_UNAVAILABLE",
            "unable to resolve config directory for performance metrics",
            json_mode,
        );
        return ExitCode::from(1);
    };
    match perf::clear_dir(&root) {
        Ok(res) => {
            if json_mode {
                emit_json(&json!({
                    "ok": true,
                    "path": res.path,
                    "removedBytes": res.removed_bytes,
                    "removedRecords": res.removed_records,
                }));
            } else if locale.is_zh() {
                println!(
                    "已清理 {} 条性能记录 ({} 字节) -> {}",
                    res.removed_records, res.removed_bytes, res.path
                );
            } else {
                println!(
                    "Cleared {} performance record(s) ({} bytes) from {}",
                    res.removed_records, res.removed_bytes, res.path
                );
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            emit_error("PERF_CLEAR_FAILED", &err, json_mode);
            ExitCode::from(1)
        }
    }
}

fn run_perf_set_enabled(enabled: bool, locale: Locale, json_mode: bool) -> ExitCode {
    let mut cfg = load_config();
    cfg.record_perf_metrics = enabled;
    match save_config(&cfg) {
        Ok(path) => {
            telemetry::set_local_perf_enabled(enabled);
            let (effective, disabled_reason) = telemetry::local_perf_status(enabled);
            if json_mode {
                emit_json(&json!({
                    "ok": true,
                    "recordPerfMetrics": enabled,
                    "enabled": effective,
                    "disabledReason": disabled_reason,
                    "configPath": path.display().to_string(),
                }));
            } else if locale.is_zh() {
                let state = if enabled { "已开启" } else { "已关闭" };
                println!("{state}本地性能数据记录 -> {}", path.display());
            } else {
                let state = if enabled { "Enabled" } else { "Disabled" };
                println!("{state} local performance metrics -> {}", path.display());
            }
            ExitCode::SUCCESS
        }
        Err(err) => {
            emit_error("CONFIG_WRITE_FAILED", &err, json_mode);
            ExitCode::from(1)
        }
    }
}

fn run_capture(args: CaptureArgs, locale: Locale, lang_override: Option<LangPref>) -> ExitCode {
    if let Some(target) = args.headless {
        return run_headless(
            target,
            args.output,
            args.format,
            args.clipboard,
            args.display,
            args.preset,
            args.plugins,
            args.no_plugins,
            locale,
            args.json,
        );
    }

    let cfg = load_config();
    telemetry::set_local_perf_enabled(cfg.record_perf_metrics);
    let mut session = match RuntimeSessionConfig::resolve(
        &cfg,
        args.preset.as_deref(),
        args.plugins.as_deref(),
        args.no_plugins,
    ) {
        Ok(s) => s,
        Err(msg) => {
            emit_error("INVALID_PRESET", &msg, false);
            return ExitCode::from(2);
        }
    };
    if let Some(fmt_override) = args.format {
        session.output_format = fmt_override;
    } else if let Some(out_fmt) = args.output.as_deref().and_then(OutputFormat::from_path) {
        session.output_format = out_fmt;
    }
    if args.quick {
        session.quick_mode = true;
    }
    if let Some(mode) = args.capture_mode {
        session.capture_mode = mode;
    }

    let source = InteractiveSessionSource {
        preset: args.preset.clone(),
        plugins: args.plugins.clone(),
        no_plugins: args.no_plugins,
        lang_override,
    };

    let outcome = overlay::run_interactive_capture(args.output, locale, &session, source);
    telemetry::flush();

    #[cfg(target_os = "macos")]
    if cfg.warm_standby && !matches!(&outcome, Err(_) | Ok(InteractiveOutcome::AlreadyRunning)) {
        warm::spawn_warm_standby_detached();
    }

    match outcome {
        Ok(InteractiveOutcome::Copied { width, height }) => {
            if locale.is_zh() {
                println!("已复制 {width}x{height} 截图到系统剪贴板");
            } else {
                println!("Copied {width}x{height} capture to clipboard");
            }
            ExitCode::SUCCESS
        }
        Ok(InteractiveOutcome::Saved {
            path,
            width,
            height,
        }) => {
            if locale.is_zh() {
                println!("已保存 {width}x{height} 截图到 {}", path.display());
            } else {
                println!("Saved {width}x{height} capture to {}", path.display());
            }
            ExitCode::SUCCESS
        }
        Ok(InteractiveOutcome::Queued {
            path,
            width,
            height,
        }) => {
            match (locale.is_zh(), path) {
                (true, Some(p)) => {
                    println!("已加入后台压缩队列 ({width}x{height}) -> {}", p.display());
                }
                (true, None) => {
                    println!("已加入后台压缩队列 ({width}x{height}，完成后写入剪贴板)");
                }
                (false, Some(p)) => {
                    println!(
                        "Queued lossless export ({width}x{height}) -> {}",
                        p.display()
                    );
                }
                (false, None) => {
                    println!("Queued lossless export ({width}x{height}, clipboard)");
                }
            }
            ExitCode::SUCCESS
        }
        Ok(InteractiveOutcome::PickedColor { hex }) => {
            if locale.is_zh() {
                println!("已复制色值 {hex} 到系统剪贴板");
            } else {
                println!("Copied color {hex} to clipboard");
            }
            ExitCode::SUCCESS
        }
        Ok(InteractiveOutcome::OpenSettings) => spawn_self_subcommand("settings", lang_override),
        Ok(InteractiveOutcome::OpenHistory) => spawn_self_subcommand("history", lang_override),
        Ok(InteractiveOutcome::Pinned { width, height }) => {
            if locale.is_zh() {
                println!("已置顶 {width}x{height} 悬浮贴图");
            } else {
                println!("Pinned {width}x{height} floating preview");
            }
            ExitCode::SUCCESS
        }
        Ok(InteractiveOutcome::OcrCopied { chars, lines }) => {
            if chars == 0 {
                if locale.is_zh() {
                    println!("未识别到可读文字");
                } else {
                    println!("No readable text recognized");
                }
            } else if locale.is_zh() {
                println!("已离线识别 {lines} 行 ({chars} 字) 并复制到剪贴板");
            } else {
                println!(
                    "Recognized {lines} lines ({chars} chars) locally and copied to clipboard"
                );
            }
            ExitCode::SUCCESS
        }
        Ok(InteractiveOutcome::ScrollStarted) => {
            if locale.is_zh() {
                println!("已启动滚动长图采集窗口");
            } else {
                println!("Started scrolling long screenshot session");
            }
            ExitCode::SUCCESS
        }
        Ok(InteractiveOutcome::ExternalAction {
            plugin_id,
            message,
            copied_text,
        }) => {
            if let Some(msg) = message {
                println!("{plugin_id}: {msg}");
            } else if copied_text {
                println!("{plugin_id}: copied result to clipboard");
            } else {
                println!("{plugin_id}: done");
            }
            ExitCode::SUCCESS
        }
        Ok(InteractiveOutcome::Cancelled) => ExitCode::from(130),
        Ok(InteractiveOutcome::AlreadyRunning) => ExitCode::SUCCESS,
        Err(err) => {
            emit_error(err.code, &err.message, false);
            ExitCode::from(1)
        }
    }
}

fn spawn_self_subcommand(subcmd: &str, lang_override: Option<LangPref>) -> ExitCode {
    let Ok(exe) = env::current_exe() else {
        return ExitCode::from(1);
    };
    let mut cmd = ProcessCommand::new(exe);
    cmd.arg(subcmd);
    if let Some(pref) = lang_override {
        cmd.args(["--lang", pref.as_str()]);
    }
    pal::forward_tcc_host_env(&mut cmd);
    let _ = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    ExitCode::SUCCESS
}

fn resolve_headless_optimizer(
    cfg: &SnapConfig,
    preset: Option<&str>,
    plugins: Option<&str>,
    no_plugins: bool,
) -> Result<(Option<OptimizePlugin>, LosslessLevel), String> {
    let session = RuntimeSessionConfig::resolve(cfg, preset, plugins, no_plugins)?;
    let loaded = LoadedPlugins::load_for_session(&session);
    let effective_level = loaded.optimize.map_or(LosslessLevel::Off, |opt| opt.level);
    Ok((loaded.optimize, effective_level))
}

#[allow(clippy::too_many_arguments)]
fn run_headless(
    target: HeadlessTarget,
    output: Option<PathBuf>,
    format_override: Option<OutputFormat>,
    clipboard: bool,
    display: Option<usize>,
    preset: Option<String>,
    plugins: Option<String>,
    no_plugins: bool,
    locale: Locale,
    json_mode: bool,
) -> ExitCode {
    let started_at = std::time::Instant::now();
    let cfg = load_config();
    telemetry::set_local_perf_enabled(cfg.record_perf_metrics);
    let (optimizer, effective_lossless) =
        match resolve_headless_optimizer(&cfg, preset.as_deref(), plugins.as_deref(), no_plugins) {
            Ok(res) => res,
            Err(msg) => {
                emit_error("INVALID_PRESET", &msg, json_mode);
                return ExitCode::from(2);
            }
        };

    let capture_started = std::time::Instant::now();
    let capture = match pal::capture_all_displays_and_windows() {
        Ok(c) => c,
        Err(e) => {
            let code = match e.kind {
                CaptureErrorKind::PermissionDenied => "PERMISSION_DENIED",
                CaptureErrorKind::CaptureFailed => "CAPTURE_FAILED",
            };
            emit_error(code, &e.message, json_mode);
            return ExitCode::from(1);
        }
    };
    let capture_ms = u64::try_from(capture_started.elapsed().as_millis()).unwrap_or(u64::MAX);

    let (snap, sel, mode_name) = match target {
        HeadlessTarget::Fullscreen => {
            let mon_idx = display.unwrap_or(0);
            let Some(m) = capture.monitors.get(mon_idx) else {
                emit_error(
                    "DISPLAY_NOT_FOUND",
                    &format!("display index out of range: {mon_idx}"),
                    json_mode,
                );
                return ExitCode::from(1);
            };
            let rect = coords::PhysicalRect {
                x: 0,
                y: 0,
                w: m.meta.width_px,
                h: m.meta.height_px,
            };
            (m, rect, "fullscreen")
        }
        HeadlessTarget::Region(logical) => {
            let center = coords::LogicalPt {
                x: logical.x + logical.w * 0.5,
                y: logical.y + logical.h * 0.5,
            };
            let m = display
                .and_then(|idx| capture.monitors.get(idx))
                .or_else(|| {
                    capture
                        .monitors
                        .iter()
                        .find(|mon| mon.meta.logical_rect().contains(center))
                })
                .unwrap_or(&capture.monitors[0]);
            let Some(rect) = m.meta.logical_rect_to_local_px_clamped(logical) else {
                emit_error(
                    "REGION_OUT_OF_BOUNDS",
                    "region does not intersect display",
                    json_mode,
                );
                return ExitCode::from(2);
            };
            (m, rect, "region")
        }
        HeadlessTarget::Window(win_id) => {
            let Some(win) = capture.windows.iter().find(|w| w.id == win_id) else {
                emit_error(
                    "WINDOW_NOT_FOUND",
                    &format!("window id not found: {win_id}"),
                    json_mode,
                );
                return ExitCode::from(1);
            };
            let center = coords::LogicalPt {
                x: win.rect.x + win.rect.w * 0.5,
                y: win.rect.y + win.rect.h * 0.5,
            };
            let m = capture
                .monitors
                .iter()
                .find(|mon| mon.meta.logical_rect().contains(center))
                .unwrap_or(&capture.monitors[0]);
            let Some(rect) = m.meta.logical_rect_to_local_px_clamped(win.rect) else {
                emit_error(
                    "WINDOW_OUT_OF_BOUNDS",
                    "window does not intersect display",
                    json_mode,
                );
                return ExitCode::from(1);
            };
            (m, rect, "window")
        }
    };

    let format = format_override
        .or_else(|| output.as_deref().and_then(OutputFormat::from_path))
        .unwrap_or(cfg.output_format);
    let compose_started = std::time::Instant::now();
    let (raw_w, raw_h, raw_rgba) = compositor::export_selection_rgba(
        snap,
        sel,
        &[],
        &SelectionShape::Rect,
        None,
        snap.meta.scale_factor as f32,
    );
    let (w, h, rgba) = downscale_retina_if_enabled(
        raw_w,
        raw_h,
        raw_rgba,
        snap.meta.scale_factor,
        cfg.downscale_retina_2x,
    );
    let compose_ms = u64::try_from(compose_started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let opt_ref = optimizer
        .as_ref()
        .filter(|opt| opt.level != LosslessLevel::Off)
        .map(|p| p as &dyn ExportOptimizePlugin);
    let encode_started = std::time::Instant::now();
    let encoded_bytes = match encode_with_optional_plugin(w, h, &rgba, format, opt_ref) {
        Ok(b) => b,
        Err(err) => {
            emit_error("EXPORT_FAILED", &err, json_mode);
            return ExitCode::from(1);
        }
    };
    let encode_ms = u64::try_from(encode_started.elapsed().as_millis()).unwrap_or(u64::MAX);
    let want_clipboard = clipboard || output.is_none();
    let mut saved_path: Option<String> = None;

    if let Some(ref out_path) = output {
        if let Err(err) = overlay::write_png_bytes(out_path, &encoded_bytes) {
            emit_error("EXPORT_FAILED", &err, json_mode);
            return ExitCode::from(1);
        }
        saved_path = Some(out_path.display().to_string());
    }

    if want_clipboard
        && let Err(err) = pal::copy_image_to_clipboard(w, h, &rgba, &encoded_bytes, format)
    {
        emit_error("CLIPBOARD_FAILED", &err, json_mode);
        return ExitCode::from(1);
    }

    if json_mode {
        emit_json(&json!({
            "ok": true,
            "mode": mode_name,
            "width": w,
            "height": h,
            "format": format.as_str(),
            "losslessPng": effective_lossless.as_str(),
            "optimizePlugin": optimizer.is_some(),
            "downscaleRetina2x": cfg.downscale_retina_2x,
            "bytes": encoded_bytes.len(),
            "pngBytes": encoded_bytes.len(),
            "clipboard": want_clipboard,
            "outputPath": saved_path,
        }));
    } else if locale.is_zh() {
        println!("已捕获 {w}x{h} ({mode_name})");
    } else {
        println!("Captured {w}x{h} ({mode_name})");
    }
    telemetry::track(telemetry::TelemetryEvent::HeadlessCapture {
        mode: mode_name,
        format: format.as_str(),
        bytes: u64::try_from(encoded_bytes.len()).unwrap_or(u64::MAX),
        capture_ms: Some(capture_ms),
        compose_ms: Some(compose_ms),
        encode_ms: Some(encode_ms),
        duration_ms: u64::try_from(started_at.elapsed().as_millis()).unwrap_or(u64::MAX),
        footprint_kb: perf::current_phys_footprint_kb(),
        ok: true,
    });
    telemetry::flush();
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_plugins_lists_optimize_with_zero_cjk_in_english() {
        let items = builtin_plugins(Locale::En);
        assert_eq!(items.len(), config::ALL_BUILTIN_PLUGINS.len());
        let opt = items
            .iter()
            .find(|p| p["id"].as_str() == Some(BUILTIN_OPTIMIZE))
            .expect("builtin.optimize registered");
        assert_eq!(opt["tier"].as_str(), Some("action-builtin"));
        assert_eq!(opt["shortcut"].as_str(), Some("Shift+S"));
        let name = opt["name"].as_str().unwrap_or("");
        assert!(!name.is_empty() && name.is_ascii());
    }

    #[test]
    fn headless_optimizer_respects_plugin_activation_and_no_plugins() {
        let cfg = SnapConfig::default();

        let (min_opt, min_lvl) = resolve_headless_optimizer(&cfg, None, None, false).unwrap();
        assert!(min_opt.is_none());
        assert_eq!(min_lvl, LosslessLevel::Off);

        let (full_opt, full_lvl) =
            resolve_headless_optimizer(&cfg, Some("full"), None, false).unwrap();
        assert!(full_opt.is_some());
        assert_eq!(full_lvl, LosslessLevel::Balanced);

        let (no_plug_opt, no_plug_lvl) =
            resolve_headless_optimizer(&cfg, Some("full"), None, true).unwrap();
        assert!(no_plug_opt.is_none());
        assert_eq!(no_plug_lvl, LosslessLevel::Off);

        let (explicit_opt, explicit_lvl) =
            resolve_headless_optimizer(&cfg, None, Some("optimize"), false).unwrap();
        assert!(explicit_opt.is_some());
        assert_eq!(explicit_lvl, LosslessLevel::Balanced);
    }

    #[test]
    fn doctor_json_includes_accessibility_and_tcc_host_fields() {
        let host = pal::TccHostApp {
            display_name: "Ghostty.app".to_string(),
            bundle_path: PathBuf::from("/Applications/Ghostty.app"),
            is_self_bundle: false,
        };
        let payload = build_doctor_json(
            Some("/Users/demo/.local/bin/snap"),
            "/Users/demo/clis/target/release/snap",
            true,
            false,
            Some(&host),
            true,
            &[],
            &[],
            None,
            false,
        );
        assert_eq!(payload["ok"].as_bool(), Some(true));
        assert_eq!(payload["screenRecordingPermission"].as_bool(), Some(true));
        assert_eq!(payload["accessibilityPermission"].as_bool(), Some(false));
        assert_eq!(payload["tccHostApp"].as_str(), Some("Ghostty.app"));
        assert_eq!(
            payload["tccHostPath"].as_str(),
            Some("/Applications/Ghostty.app")
        );
        assert_eq!(
            payload["canonicalBinaryPath"].as_str(),
            Some("/Users/demo/clis/target/release/snap")
        );
    }
}
