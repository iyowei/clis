//! Subcommand execution layer wiring pure-Rust audit, interop, roundtrip, receipt,
//! physics solvers, ledger recording, materials catalog, doctor & lang commands.

use std::io::IsTerminal as _;
use std::path::{Path, PathBuf};
use std::time::Instant;

use rayon::prelude::*;
use serde_json::{Value, json};

use crate::archive::interop::{
    InteropCheckOptions, MAX_3MF_UNCOMPRESSED_BYTES_DEFAULT, audit_3mf_interop,
};
use crate::builder::BuildManifestFile;
use crate::builder::analyze::BuildOptions;
use crate::builder::build_3mf_from_files;
use crate::cache_policy::{
    DEFAULT_CACHE_MAX_MB, DEFAULT_CACHE_TTL_SECS, format_bytes_human, format_duration_human,
    inspect_cache, invalid_cache_env_warnings, prune_cache, read_cache_config,
    resolve_cache_policy, write_cache_config,
};
use crate::cli::args::{
    AuditArgs, BuildArgs, CacheAction, CacheArgs, CliError, Command, HardwareAction, HardwareArgs,
    LanAction, LanArgs, ParsedCli, PrintArgs, PrintMode, RecordArgs, SendArgs, SolveArgs,
    WatchArgs,
};
use crate::cli::doctor::{collect_doctor, doctor_to_json, format_doctor_text};
use crate::cli::help::{VERSION, render_help, render_help_styled};
use crate::cli::solve_ui::format_solve_card;
use crate::cli::ui::{
    fail_line, format_error_block, gauge_bar, header_lines, hint_line, kv_line, neutral_line,
    ok_line, ok_note_line, pad_end_display, paint, sanitize_cli_text, section_heading,
    stderr_allows_color, suggest_closest, warn_line,
};
use crate::gcode::cache::resolve_slice_cache_dir;
use crate::gcode::receipt::{
    build_slice_audit_receipt, verify_slice_audit_receipt, write_slice_audit_receipt,
};
use crate::gcode::runner::{
    DEFAULT_ROUNDTRIP_IGNORE_PREFIXES, audit_bambu_3mf_with_cli_ttl, audit_bambu_config_roundtrip,
};
use crate::hardware::{
    FormMode, FormRequest, HardwareResolution, HardwareResolveRequest, SavedHardwareProfile,
    builtin_hotends, builtin_plates, builtin_printers, can_launch_gui_window, find_hotend,
    find_plate, find_printer, format_hardware_summary, format_missing_hardware_text,
    hardware_config_path, load_hardware_store, missing_hardware_to_json, resolve_hardware_profile,
    run_gui_form, run_interactive_hardware_wizard, save_hardware_store,
};
use crate::i18n::{
    Lang, LangPref, lang_config_path, localize_json_for_lang, localize_message,
    resolve_lang_detail, save_lang_pref, stdout_allows_color,
};
use crate::lan::dispatch::{
    ConnectDispatchOptions, PrintDispatchOptions, SendDispatchOptions, dispatch_print,
    dispatch_print_connect, dispatch_send,
};
use crate::lan::mqtts::{
    BambuMqttsClient, MqttsConnectSpec, PrinterTelemetry, merge_bambu_print_delta,
};
use crate::lan::{
    LAN_CONFIG_SCHEMA_VERSION, LanOverrides, LanPrinterConfig, clear_lan_config,
    inspect_lan_config_view, lan_config_path, mask_access_code, resolve_lan_config,
    save_lan_config,
};
use crate::physics::ambient::{
    AmbientEnvironment, default_ambient_cache_path, fetch_or_resolve_ambient_environment,
};
use crate::physics::ilf_buildup::{
    BottomFusionParams, InitialLayerFlowParams, derive_scarf_physics_closed_form,
    solve_anti_buildup_process_budget, solve_bottom_fusion_budget, solve_initial_layer_flow,
};
use crate::physics::interlayer_adhesion::{
    InterlayerAdhesionWindowParams, solve_delamination_geometry_inverse,
    solve_interlayer_adhesion_window,
};
use crate::physics::materials::{
    BUILD_PLATE_PROFILES, brand_material_profiles, fdm_material_profiles, get_material_profile,
};
use crate::physics::mechanics_speed::{
    SafeSpeedParams, calc_post_bridge_dwell_recovery_speed, calc_vlh_min_safe_layer_height_mm,
    calc_vlh_scarf_clearance_override, calc_vlh_squeeze_speed_cap, calc_vlh_thin_layer_widths,
    solve_multi_vlh_stack_plan, solve_overhang_cooling_coupling, solve_safe_speed_budget,
    solve_tipping_stability_margin, solve_warping_risk_budget,
};
use crate::physics::thermal_bridge::{
    FlowRatioMode, evaluate_chamber_thermal_gate, evaluate_hdt_service_gate, solve_bridge_physics,
};
use crate::physics::vlh_adaptive::{VlhAdaptiveParams, VlhEmitMode, solve_vlh_adaptive_for_mesh};
use crate::physics::vlh_smoothing::{VlhSmoothingParams, VlhTargetBand, solve_vlh_smooth_curve};
use crate::rules::bambu_audit::audit_bambu_3mf_static;
use crate::rules::profiles::{
    AuditProfile, BambuAuditPolicy, make_bambu_audit_policy, make_package_audit_policy,
    make_universal_preflight_policy, package_audit_profile,
};
use crate::rules::stock_catalog::FILAMENT_STOCK_CATALOG;
use crate::rules::universal_preflight::{
    LedgerUpdateRequest, PreflightOptions, audit_3mf_preflight, resolve_default_context_path,
    update_print_context_ledger,
};

pub struct ExecOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl ExecOutput {
    #[must_use]
    pub fn ok_text(text: String) -> Self {
        Self {
            exit_code: 0,
            stdout: text,
            stderr: String::new(),
        }
    }

    #[must_use]
    pub fn ok_json(val: &Value, exit_code: i32) -> Self {
        Self {
            exit_code,
            stdout: serde_json::to_string(val).unwrap_or_else(|_| "{\"ok\":true}".into()),
            stderr: String::new(),
        }
    }

    #[must_use]
    pub fn err(code: &str, message: &str, exit_code: i32, json_mode: bool) -> Self {
        Self::err_with_hint(code, message, None, exit_code, json_mode)
    }

    #[must_use]
    pub fn err_with_hint(
        code: &str,
        message: &str,
        hint: Option<&str>,
        exit_code: i32,
        json_mode: bool,
    ) -> Self {
        let clean = sanitize_cli_text(message);
        let clean_hint = hint.map(sanitize_cli_text).filter(|h| !h.is_empty());
        if json_mode {
            let mut err_obj = serde_json::Map::new();
            err_obj.insert("code".into(), json!(code));
            let json_msg = match clean_hint {
                Some(ref h) => format!("{clean} ({h})"),
                None => clean,
            };
            err_obj.insert("message".into(), json!(json_msg));
            if let Some(ref h) = clean_hint {
                err_obj.insert("hint".into(), json!(h));
            }
            let payload = json!({
                "ok": false,
                "error": Value::Object(err_obj),
            });
            Self {
                exit_code,
                stdout: String::new(),
                stderr: serde_json::to_string(&payload)
                    .unwrap_or_else(|_| "{\"ok\":false,\"error\":{\"code\":\"INTERNAL\",\"message\":\"serialization error\"}}".into()),
            }
        } else {
            Self {
                exit_code,
                stdout: String::new(),
                stderr: format_error_block(&clean, stderr_allows_color(), clean_hint.as_deref()),
            }
        }
    }
}

fn ok_json_for_lang(mut val: Value, exit_code: i32, lang: Lang) -> ExecOutput {
    localize_json_for_lang(&mut val, lang);
    ExecOutput::ok_json(&val, exit_code)
}

fn err_for_lang(
    code: &str,
    message: &str,
    exit_code: i32,
    lang: Lang,
    json_mode: bool,
) -> ExecOutput {
    let localized = localize_message(message, lang);
    ExecOutput::err(code, &localized, exit_code, json_mode)
}

fn parse_audit_profile(raw: &str, lang: Lang, json: bool) -> Result<AuditProfile, CliError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "draft" | "prototype" => Ok(AuditProfile::Draft),
        "production" | "prod" => Ok(AuditProfile::Production),
        "precision_cf" | "precision-cf" | "cf" => Ok(AuditProfile::PrecisionCf),
        "mechanical_fit" | "mechanical-fit" | "mech" => Ok(AuditProfile::MechanicalFit),
        _ => Err(CliError::invalid_arg(
            lang.pick(
                &format!(
                    "未知 --profile: {raw} (可选: draft | prototype | production | precision_cf | mechanical_fit)"
                ),
                &format!(
                    "unknown --profile: {raw} (expected: draft | prototype | production | precision_cf | mechanical_fit)"
                ),
            ),
            json,
        )),
    }
}

fn classify_err_code(err: &str) -> (&'static str, i32) {
    if err.contains("SLICER_NOT_FOUND") {
        ("SLICER_NOT_FOUND", 4)
    } else if err.contains("不存在")
        || err.contains("No such file")
        || err.contains("cannot find the file")
        || err.contains("cannot find the path")
        || err.contains("os error 2")
        || err.contains("not found")
    {
        ("FILE_NOT_FOUND", 1)
    } else {
        ("AUDIT_ERROR", 1)
    }
}

fn localize_preflight_report_en(
    rep: &mut crate::rules::universal_preflight::UniversalThreeMFAuditReport,
) {
    let fname = Path::new(&rep.archive_path)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| rep.archive_path.clone());
    rep.detail = format!(
        "[{}] {fname}: failures={}, warnings={}, missing_prerequisites={}",
        rep.verdict,
        rep.failures.len(),
        rep.warnings.len(),
        rep.missing_prerequisites.len()
    );
    for q in &mut rep.missing_prerequisites {
        let key = q
            .question_id
            .split_once(':')
            .map_or(q.question_id.as_str(), |(_, k)| k);
        q.prompt_zh = match q.category.as_str() {
            "material_tds" => format!(
                "Unknown material ({key}): provide base polymer family and official TDS parameters (base_family/HDT/temp window/MVS/fiber)."
            ),
            "drying" => format!(
                "Filament drying status required ({key}): confirm spool drying date/temp/hours and sealed storage."
            ),
            "calibration" => format!(
                "Flow / Pressure Advance calibration required ({key}): record measured flow ratio & PA K, or pass --allow-uncalibrated-trial."
            ),
            "enclosure" => {
                "Enclosure-sensitive filament detected: confirm current printer door/lid & exhaust fan state."
                    .to_string()
            }
            "intent" => {
                "Service temperature / print intent required: confirm prototype_fit_test vs functional indoor/outdoor/high-temp intent."
                    .to_string()
            }
            "hardware" if q.question_id == "Q_TPU_DIRECT_FEED" => {
                "Flexible TPU detected: confirm external direct spool feed (bypassing AMS)."
                    .to_string()
            }
            "hardware" => {
                "Fiber-filled filament detected: confirm hardened steel / tungsten carbide nozzle (HRC >= 40)."
                    .to_string()
            }
            "ironing" => {
                "Ironing enabled in 3MF: confirm target ironing scenario (slide | seal | cosmetic_flat)."
                    .to_string()
            }
            _ => localize_message(&q.prompt_zh, Lang::En),
        };
        q.physics_reason = match q.category.as_str() {
            "material_tds" => {
                "Closed-form thermal, flow, and HDT gates require verified polymer family & TDS limits."
                    .to_string()
            }
            "drying" => {
                "Fick-Arrhenius moisture kinetics show wet filament vapor bubbles inflate die swell and cause stringing/buildup; dry status must be confirmed physically."
                    .to_string()
            }
            "calibration" => {
                "Scarf seam gap, initial-layer flow k_first, and anti-buildup gates depend on measured flow ratio and Pressure Advance K; uncalibrated runs cannot earn PASS_VERIFIED."
                    .to_string()
            }
            "enclosure" => {
                "Low-Tg filaments (PLA/TPU) risk heat-creep clogs in closed chambers (T_ch > Tg - 15 K), while high-temp polymers (ABS/ASA/PA) warp/delaminate in open air (T_ch < 40 C)."
                    .to_string()
            }
            "intent" => {
                "HDT-01 requires >= 10 K safety margin between material HDT(0.45 MPa) and real service temperature, distinguishing prototypes from functional loads."
                    .to_string()
            }
            "hardware" if q.question_id == "Q_TPU_DIRECT_FEED" => {
                "Elastomer TPU buckles under AMS PTFE push loads and must feed directly from an external spool."
                    .to_string()
            }
            "hardware" => {
                "Brass/stainless nozzles wear rapidly on short-fiber CF/GF filaments, shifting extrusion width and flow calibration."
                    .to_string()
            }
            "ironing" => {
                "IRN decision tree permits ironing only for slide, seal, or unreinforced cosmetic_flat (>= 400 mm^2) surfaces."
                    .to_string()
            }
            _ => localize_message(&q.physics_reason, Lang::En),
        };
        if q.category == "intent" {
            q.record_hint = "--intent prototype_fit_test (or --intent functional_indoor | m3f record --intent functional_indoor)".to_string();
        }
        for opt in &mut q.options {
            opt.label = match opt.value.as_str() {
                "PLA" => "PLA family (low-Tg rigid)".into(),
                "PLA-CF" => "PLA-CF carbon-fiber family".into(),
                "PETG" => "PETG family (tough, hygroscopic)".into(),
                "PETG-CF" => "PETG-CF carbon-fiber family".into(),
                "ABS" => "ABS family (enclosed warm chamber)".into(),
                "ASA" => "ASA family (UV-resistant, enclosed chamber)".into(),
                "PA" => "PA nylon family (high-temp, highly hygroscopic)".into(),
                "PA-CF" => "PA-CF carbon-fiber nylon family (stiff, highly hygroscopic)".into(),
                "TPU" => "TPU elastomer family (direct feed, low retraction)".into(),
                "dried_sealed" => {
                    "Dried at recommended temp/duration and stored sealed (record today)".into()
                }
                "fresh_vacuum_sealed" => {
                    "Freshly opened vacuum-sealed spool kept dry (record baseline)".into()
                }
                "not_dried" => "Not dried yet (dry spool before printing)".into(),
                "record_measured" => {
                    "Record measured PA K & flow ratio into ledger (PASS_VERIFIED)".into()
                }
                "allow_uncalibrated_trial" => {
                    "Run provisional trial with defaults (--allow-uncalibrated-trial)".into()
                }
                "door_open_or_lid_vented" => {
                    "Door open or top lid vented (recommended for PLA / PLA-CF / TPU)".into()
                }
                "enclosed_exhaust_100" => {
                    "Door closed + 100% chamber exhaust (recommended for PETG / PETG-CF)".into()
                }
                "enclosed_sealed_warm" => {
                    "Door closed & warm chamber (recommended for ABS / ASA / PA6-CF)".into()
                }
                "open_frame" => "Open-frame printer without enclosure".into(),
                "prototype_fit_test" => {
                    "Dimensional/fit prototype only (exempts HDT service-temp block)".into()
                }
                "functional_indoor" => "Functional indoor service (<= 40 C)".into(),
                "functional_outdoor_warm" => "Functional outdoor / warm service (<= 60 C)".into(),
                "functional_high_temp" => {
                    "Functional automotive / high-temp service (> 65 C)".into()
                }
                "hardened_or_carbide" => {
                    "Hardened steel / tungsten carbide nozzle installed (HRC >= 40)".into()
                }
                "brass_abort" => {
                    "Brass / stainless nozzle installed (replace before printing)".into()
                }
                "external_spool" => "External direct spool feed confirmed (bypassing AMS)".into(),
                "ams_abort" => "Currently loaded in AMS (move to external spool first)".into(),
                "slide" => "Low-friction sliding / guide surface (slide)".into(),
                "seal" => "Flat sealing / dust-gasket face (seal)".into(),
                "cosmetic_flat" => {
                    "Unreinforced large cosmetic flat surface (cosmetic_flat, >= 400 mm^2)".into()
                }
                _ => localize_message(&opt.label, Lang::En),
            };
        }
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
    let resolved = resolve_lang_detail(parsed.lang_override);
    let lang = resolved.locale;
    let json_mode = parsed.json;

    match &parsed.command {
        Command::Version => {
            if json_mode {
                ExecOutput::ok_json(&json!({ "ok": true, "version": VERSION }), 0)
            } else {
                ExecOutput::ok_text(VERSION.to_string())
            }
        }
        Command::Help(topic) => {
            if json_mode {
                let help = render_help(*topic, lang);
                ExecOutput::ok_json(&json!({ "ok": true, "help": help }), 0)
            } else {
                let help = render_help_styled(*topic, lang, stdout_allows_color());
                ExecOutput::ok_text(help.trim_end_matches('\n').to_string())
            }
        }
        Command::Lang { set } => run_lang(parsed.lang_override, *set, json_mode),
        Command::Doctor { slicer_bin } => {
            let rep = collect_doctor(slicer_bin.as_deref());
            if json_mode {
                ExecOutput::ok_json(&doctor_to_json(&rep), 0)
            } else {
                ExecOutput::ok_text(format_doctor_text(&rep, lang))
            }
        }
        Command::Materials => run_materials(lang, json_mode),
        Command::Interop {
            files,
            max_uncompressed_mb,
        } => run_interop(files, *max_uncompressed_mb, lang, json_mode),
        Command::Roundtrip {
            file,
            plate,
            slicer_bin,
            fail_on_dropped_keys,
            ignore_prefixes,
            no_default_ignore_prefixes,
        } => run_roundtrip(
            file,
            *plate,
            slicer_bin.as_deref(),
            *fail_on_dropped_keys,
            ignore_prefixes,
            *no_default_ignore_prefixes,
            lang,
            json_mode,
        ),
        Command::ReceiptVerify {
            file,
            receipt,
            profile,
            check_slicer_version,
            slicer_bin,
        } => run_receipt_verify(
            file,
            receipt,
            profile.as_deref(),
            *check_slicer_version,
            slicer_bin.as_deref(),
            lang,
            json_mode,
        ),
        Command::Audit(a) => run_audit(a, parsed.jobs, lang, json_mode),
        Command::Build(b) => run_build(b, lang, json_mode),
        Command::Cache(c) => run_cache(c, lang, json_mode),
        Command::Record(r) => run_record(r, lang, json_mode),
        Command::Solve(s) => run_solve(s, lang, json_mode),
        Command::Init { profile, use_tui } => {
            run_hardware_setup(profile, *use_tui, lang, json_mode)
        }
        Command::Hardware(h) => run_hardware(h, lang, json_mode),
        Command::Lan(l) => run_lan(l, lang, json_mode),
        Command::Send(s) => run_send(s, lang, json_mode),
        Command::Print(p) => run_print(p, lang, json_mode),
        Command::Watch(w) => run_watch(w, lang, json_mode),
    }
}

fn run_lang(cli_override: Option<LangPref>, set: Option<LangPref>, json_mode: bool) -> ExecOutput {
    if let Some(pref) = set {
        let saved_path = match save_lang_pref(pref) {
            Ok(p) => p,
            Err(e) => return ExecOutput::err("CONFIG_WRITE_ERROR", &e, 1, json_mode),
        };
        let after = resolve_lang_detail(cli_override);
        if json_mode {
            return ExecOutput::ok_json(
                &json!({
                    "ok": true,
                    "updated": true,
                    "savedPreference": pref.as_str(),
                    "locale": after.locale.as_str(),
                    "source": after.source.as_str(),
                    "configPath": saved_path.display().to_string(),
                }),
                0,
            );
        }
        let color = stdout_allows_color();
        let mut lines = header_lines(
            after.locale.pick("显示语言", "Display Language"),
            after.locale.as_str(),
            Some(&paint(after.locale.as_str(), "36", color)),
            color,
            after.locale,
        );
        lines.push(ok_line(
            &match after.locale {
                Lang::En => format!(
                    "Saved language preference: {} (active: {}, source: {})",
                    paint(pref.as_str(), "1", color),
                    after.locale.as_str(),
                    after.source.as_str()
                ),
                Lang::Zh => format!(
                    "已保存语言偏好: {} (当前生效: {}, 来源: {})",
                    paint(pref.as_str(), "1", color),
                    after.locale.as_str(),
                    after.source.as_str()
                ),
            },
            color,
        ));
        lines.push(neutral_line(&saved_path.display().to_string(), color));
        lines.push(String::new());
        return ExecOutput::ok_text(lines.join("\n"));
    }

    let detail = resolve_lang_detail(cli_override);
    let cfg_path = lang_config_path()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    if json_mode {
        ExecOutput::ok_json(
            &json!({
                "ok": true,
                "locale": detail.locale.as_str(),
                "preference": detail.saved_preference.as_str(),
                "source": detail.source.as_str(),
                "configPath": cfg_path,
            }),
            0,
        )
    } else {
        let color = stdout_allows_color();
        let mut lines = header_lines(
            detail.locale.pick("显示语言", "Display Language"),
            detail.locale.as_str(),
            Some(&paint(detail.locale.as_str(), "36", color)),
            color,
            detail.locale,
        );
        let lw = if matches!(detail.locale, Lang::Zh) {
            10
        } else {
            11
        };
        lines.push(kv_line(
            detail.locale.pick("当前生效", "Active"),
            &format!(
                "{} {}",
                paint(detail.locale.as_str(), "1", color),
                paint(&format!("({})", detail.source.as_str()), "2", color)
            ),
            lw,
            color,
        ));
        lines.push(kv_line(
            detail.locale.pick("已存偏好", "Saved"),
            detail.saved_preference.as_str(),
            lw,
            color,
        ));
        lines.push(kv_line(
            detail.locale.pick("配置文件", "Config"),
            &cfg_path,
            lw,
            color,
        ));
        lines.push(String::new());
        lines.push(neutral_line(
            detail.locale.pick(
                "切换语言: m3f lang zh | m3f lang en | m3f lang system",
                "Switch language: m3f lang en | m3f lang zh | m3f lang system",
            ),
            color,
        ));
        lines.push(String::new());
        ExecOutput::ok_text(lines.join("\n"))
    }
}

fn run_materials(lang: Lang, json_mode: bool) -> ExecOutput {
    let mut profiles = fdm_material_profiles();
    profiles.extend(brand_material_profiles());
    if json_mode {
        let mats: Vec<Value> = profiles
            .iter()
            .map(|m| {
                json!({
                    "material_id": m.brand_key.as_deref().unwrap_or(&m.material_id),
                    "family_id": m.material_id,
                    "recommended_temp_c": m.recommended_temp_c,
                    "temp_window_c": [m.temp_window_c.0, m.temp_window_c.1],
                    "max_volumetric_speed_04mm": m.max_volumetric_speed_04mm,
                    "hdt_045mpa_c": m.hdt_045mpa_c,
                    "fiber_volume_fraction": m.fiber_volume_fraction,
                    "is_elastomer": m.is_elastomer,
                    "requires_hardened_nozzle": m.fiber_volume_fraction > 0.0,
                })
            })
            .collect();
        let plates: Vec<Value> = BUILD_PLATE_PROFILES
            .iter()
            .map(|p| {
                json!({
                    "plate_id": p.plate_id,
                    "label": if matches!(lang, Lang::En) { p.plate_id } else { p.label },
                    "rz_mm": p.rz_mm,
                    "abl_flatness_mm": p.abl_flatness_mm,
                    "p2s_z_trim_mm": p.p2s_z_trim_mm,
                })
            })
            .collect();
        let stock: Vec<Value> = FILAMENT_STOCK_CATALOG
            .iter()
            .map(|s| {
                json!({
                    "key": s.key,
                    "brand": s.brand,
                    "material_type": s.material_type,
                    "en_name": s.en_name,
                    "benchmark_key": s.benchmark_key,
                    "color_hex": s.color_hex,
                })
            })
            .collect();
        return ExecOutput::ok_json(
            &json!({
                "ok": true,
                "materials": mats,
                "build_plates": plates,
                "stock_filaments": stock,
            }),
            0,
        );
    }

    let color = stdout_allows_color();
    let right = format!(
        "{} {} · {} {} · {} {}",
        profiles.len(),
        lang.pick("种耗材", "materials"),
        BUILD_PLATE_PROFILES.len(),
        lang.pick("种热床", "plates"),
        FILAMENT_STOCK_CATALOG.len(),
        lang.pick("卷实库", "stock")
    );
    let mut lines = header_lines(
        lang.pick("内置耗材与热床库", "Material & Plate Catalog"),
        &right,
        None,
        color,
        lang,
    );
    lines.push(section_heading(
        lang.pick(
            "耗材物理参数 (0.4 mm 喷嘴基准)",
            "Material Thermal & Flow Specs (0.4 mm nozzle)",
        ),
        color,
    ));
    let hdr = match lang {
        Lang::Zh => format!(
            "    {}  {}  {}  {}  {}  {}",
            pad_end_display("耗材标识", 22),
            pad_end_display("推荐温", 6),
            pad_end_display("温度窗口", 11),
            pad_end_display("流量上限", 9),
            pad_end_display("热变形", 6),
            "纤维增强"
        ),
        Lang::En => format!(
            "    {}  {}  {}  {}  {}  {}",
            pad_end_display("MATERIAL", 22),
            pad_end_display("TEMP", 6),
            pad_end_display("WINDOW", 11),
            pad_end_display("MAX FLOW", 9),
            pad_end_display("HDT", 6),
            "FIBER"
        ),
    };
    lines.push(paint(&hdr, "2", color));
    for m in &profiles {
        let name = m.brand_key.as_deref().unwrap_or(&m.material_id);
        let temp = format!("{:>4.0}°C", m.recommended_temp_c);
        let win = format!("{:>3.0}..{:<3.0}°C", m.temp_window_c.0, m.temp_window_c.1);
        let mvs = format!("{:>4.1} mm³/s", m.max_volumetric_speed_04mm);
        let hdt = m
            .hdt_045mpa_c
            .map(|v| format!("{v:>4.0}°C"))
            .unwrap_or_else(|| "   -  ".into());
        let cf = if m.fiber_volume_fraction > 0.0 {
            paint(lang.pick("硬化嘴", "CF/GF"), "33", color)
        } else {
            paint(lang.pick("普通", "no"), "2", color)
        };
        lines.push(format!(
            "    {}  {}  {}  {}  {}  {cf}",
            paint(&pad_end_display(name, 22), "1", color),
            paint(&pad_end_display(&temp, 6), "36", color),
            pad_end_display(&win, 11),
            pad_end_display(&mvs, 9),
            pad_end_display(&hdt, 6),
        ));
    }

    lines.push(String::new());
    lines.push(section_heading(
        lang.pick(
            "热床面板 (--bed-type 可直接选用)",
            "Build Plates (usable via --bed-type)",
        ),
        color,
    ));
    let plate_hdr = match lang {
        Lang::Zh => format!(
            "    {}  {}  {}  {}",
            pad_end_display("面板标识", 22),
            pad_end_display("粗糙度 Rz", 10),
            pad_end_display("平整度", 10),
            "Z 轴补偿"
        ),
        Lang::En => format!(
            "    {}  {}  {}  {}",
            pad_end_display("PLATE", 22),
            pad_end_display("ROUGHNESS", 10),
            pad_end_display("FLATNESS", 10),
            "Z TRIM"
        ),
    };
    lines.push(paint(&plate_hdr, "2", color));
    for p in BUILD_PLATE_PROFILES {
        let rz = format!("{:.3} mm", p.rz_mm);
        let flat = format!("{:.3} mm", p.abl_flatness_mm);
        let zt = format!("{:+.3} mm", p.p2s_z_trim_mm);
        lines.push(format!(
            "    {}  {}  {}  {}",
            paint(&pad_end_display(p.plate_id, 22), "36", color),
            pad_end_display(&rz, 10),
            pad_end_display(&flat, 10),
            paint(&zt, "2", color)
        ));
    }

    lines.push(String::new());
    lines.push(section_heading(
        lang.pick(
            "实库耗材 (--stock 可直接选用)",
            "Stock Spools (usable via --stock)",
        ),
        color,
    ));
    for s in FILAMENT_STOCK_CATALOG {
        let label = match lang {
            Lang::Zh => s.zh_name,
            Lang::En => s.en_name,
        };
        lines.push(format!(
            "    {}  {}  {}",
            paint(&pad_end_display(s.key, 24), "36", color),
            pad_end_display(label, 30),
            paint(s.color_hex, "2", color)
        ));
    }
    lines.push(String::new());
    ExecOutput::ok_text(lines.join("\n"))
}

fn run_interop(files: &[PathBuf], max_mb: u64, lang: Lang, json_mode: bool) -> ExecOutput {
    let t0 = Instant::now();
    let opts = InteropCheckOptions {
        max_uncompressed_bytes: max_mb.saturating_mul(1024 * 1024),
        ..InteropCheckOptions::default()
    };

    // Single-file mode preserves exact backward-compatible JSON envelope
    if files.len() == 1 {
        let file = &files[0];
        let rep = match audit_3mf_interop(file, &opts) {
            Ok(r) => r,
            Err(e) => {
                let (ec, exit) = classify_err_code(&e);
                return err_for_lang(ec, &e, exit, lang, json_mode);
            }
        };
        let code = if rep.passed { 0 } else { 1 };
        if json_mode {
            let mut val = serde_json::to_value(&rep).unwrap_or_else(|_| json!({}));
            if let Some(m) = val.as_object_mut() {
                m.insert("ok".into(), json!(true));
            }
            return ok_json_for_lang(val, code, lang);
        }
        let color = stdout_allows_color();
        let elapsed_ms = t0.elapsed().as_millis();
        let fname = file
            .file_name()
            .map(|s| sanitize_cli_text(&s.to_string_lossy()))
            .unwrap_or_else(|| sanitize_cli_text(&file.display().to_string()));
        let badge_plain = if rep.passed {
            format!("{} · {elapsed_ms} ms", lang.pick("通过", "PASS"))
        } else {
            format!(
                "{} ({}) · {elapsed_ms} ms",
                lang.pick("未通过", "FAIL"),
                rep.failures.len()
            )
        };
        let badge_styled = if rep.passed {
            format!(
                "{} {}",
                paint(lang.pick("✓ 通过", "✓ PASS"), "1;32", color),
                paint(&format!("· {elapsed_ms} ms"), "2", color)
            )
        } else {
            format!(
                "{} {}",
                paint(lang.pick("✗ 未通过", "✗ FAIL"), "1;31", color),
                paint(&format!("· {elapsed_ms} ms"), "2", color)
            )
        };
        let mut lines = header_lines(
            lang.pick("3MF 规范与互通校验", "3MF Spec & Interop Check"),
            &badge_plain,
            Some(&badge_styled),
            color,
            lang,
        );
        let lw = if matches!(lang, Lang::Zh) { 10 } else { 12 };
        let ratio = (rep.uncompressed_bytes as f64) / (opts.max_uncompressed_bytes.max(1) as f64);
        let bar = gauge_bar(ratio, 10, color);
        lines.push(kv_line(lang.pick("目标文件", "Archive"), &fname, lw, color));
        lines.push(kv_line(
            lang.pick("体积边界", "Size Budget"),
            &format!(
                "{bar} {} {} / {} {}",
                format_bytes_human(rep.uncompressed_bytes),
                paint(
                    &format!("(ZIP {})", format_bytes_human(rep.compressed_bytes as u64)),
                    "2",
                    color
                ),
                format_bytes_human(opts.max_uncompressed_bytes),
                paint(lang.pick("上限", "cap"), "2", color)
            ),
            lw,
            color,
        ));
        lines.push(kv_line(
            lang.pick("网格规模", "Geometry"),
            &format!(
                "{} {} · {} {} · {} {} · {} {}",
                rep.build_item_count,
                lang.pick("件", "items"),
                rep.mesh_object_count,
                lang.pick("网格", "meshes"),
                rep.total_vertices,
                lang.pick("顶点", "verts"),
                rep.total_triangles,
                lang.pick("三角面", "tris")
            ),
            lw,
            color,
        ));
        if rep.passed {
            lines.push(String::new());
            lines.push(ok_note_line(
                lang.pick(
                    "Shapr3D 与 Bambu Studio 双端 3MF 1.3 规范、包内引用关系与水密流形全部通过",
                    "Passed 3MF Core 1.3, package links, and watertight manifold checks (Shapr3D & Bambu)",
                ),
                color,
            ));
        } else {
            lines.push(String::new());
            for f in &rep.failures {
                lines.push(fail_line(
                    &sanitize_cli_text(&localize_message(f, lang)),
                    color,
                ));
            }
        }
        for w in &rep.strict_3mf_warnings {
            lines.push(warn_line(
                &sanitize_cli_text(&localize_message(w, lang)),
                color,
            ));
        }
        lines.push(String::new());
        return ExecOutput {
            exit_code: code,
            stdout: lines.join("\n"),
            stderr: String::new(),
        };
    }

    // Multi-file parallel batch mode across all CPU cores (deterministic input order)
    let results: Vec<(
        PathBuf,
        Result<crate::archive::interop::ThreeMFInteropReport, String>,
    )> = files
        .par_iter()
        .map(|f| (f.clone(), audit_3mf_interop(f, &opts)))
        .collect();
    let passed_count = results
        .iter()
        .filter(|(_, r)| r.as_ref().is_ok_and(|x| x.passed))
        .count();
    let failed_count = results.len() - passed_count;
    let all_passed = failed_count == 0;
    let code = if all_passed { 0 } else { 1 };
    let elapsed_ms = t0.elapsed().as_millis();

    if json_mode {
        let items: Vec<Value> = results
            .iter()
            .map(|(f, res)| match res {
                Ok(rep) => serde_json::to_value(rep).unwrap_or_else(|_| json!({})),
                Err(e) => json!({
                    "archive_path": f.display().to_string(),
                    "passed": false,
                    "failures": [e],
                }),
            })
            .collect();
        return ok_json_for_lang(
            json!({
                "ok": true,
                "batch": true,
                "passed": all_passed,
                "total": results.len(),
                "passed_count": passed_count,
                "failed_count": failed_count,
                "results": items,
            }),
            code,
            lang,
        );
    }

    let color = stdout_allows_color();
    let right_plain = format!("{passed_count}/{} · {elapsed_ms} ms", results.len());
    let right_styled = format!(
        "{} {}",
        paint(
            &format!("{passed_count}/{}", results.len()),
            if all_passed { "1;32" } else { "1;31" },
            color
        ),
        paint(&format!("· {elapsed_ms} ms"), "2", color)
    );
    let mut lines = header_lines(
        lang.pick("3MF 批量互通校验", "3MF Batch Interop Check"),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );
    for (f, res) in &results {
        let fname = f
            .file_name()
            .map(|s| sanitize_cli_text(&s.to_string_lossy()))
            .unwrap_or_else(|| sanitize_cli_text(&f.display().to_string()));
        match res {
            Ok(rep) if rep.passed => {
                lines.push(ok_line(
                    &format!(
                        "{}  {}",
                        paint(&pad_end_display(&fname, 34), "1", color),
                        paint(
                            &format!(
                                "{} · {} {}",
                                format_bytes_human(rep.uncompressed_bytes),
                                rep.total_triangles,
                                lang.pick("三角面", "tris")
                            ),
                            "2",
                            color
                        )
                    ),
                    color,
                ));
            }
            Ok(rep) => {
                lines.push(fail_line(
                    &format!(
                        "{}  {} {}",
                        paint(&pad_end_display(&fname, 34), "1", color),
                        rep.failures.len(),
                        lang.pick("项违规", "issues")
                    ),
                    color,
                ));
                for fail_msg in rep.failures.iter().take(3) {
                    lines.push(hint_line(
                        &sanitize_cli_text(&localize_message(fail_msg, lang)),
                        color,
                    ));
                }
            }
            Err(e) => {
                lines.push(fail_line(
                    &format!(
                        "{}  {}",
                        paint(&pad_end_display(&fname, 34), "1", color),
                        sanitize_cli_text(&localize_message(e, lang))
                    ),
                    color,
                ));
            }
        }
    }
    lines.push(String::new());
    ExecOutput {
        exit_code: code,
        stdout: lines.join("\n"),
        stderr: String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn run_roundtrip(
    file: &Path,
    plate: i32,
    slicer_bin: Option<&Path>,
    fail_on_dropped_keys: bool,
    ignore_prefixes: &[String],
    no_default_ignore_prefixes: bool,
    lang: Lang,
    json_mode: bool,
) -> ExecOutput {
    let custom_refs: Vec<&str> = ignore_prefixes.iter().map(|s| s.as_str()).collect();
    let effective_prefixes: &[&str] = if !custom_refs.is_empty() || no_default_ignore_prefixes {
        &custom_refs
    } else {
        DEFAULT_ROUNDTRIP_IGNORE_PREFIXES
    };
    match audit_bambu_config_roundtrip(
        file,
        plate,
        slicer_bin,
        effective_prefixes,
        fail_on_dropped_keys,
    ) {
        Ok(rep) => {
            let code = if rep.passed { 0 } else { 1 };
            if json_mode {
                let mut val = serde_json::to_value(&rep).unwrap_or_else(|_| json!({}));
                if let Some(m) = val.as_object_mut() {
                    m.insert("ok".into(), json!(true));
                }
                return ok_json_for_lang(val, code, lang);
            }
            let color = stdout_allows_color();
            let fname = file
                .file_name()
                .map(|s| sanitize_cli_text(&s.to_string_lossy()))
                .unwrap_or_else(|| sanitize_cli_text(&file.display().to_string()));
            let badge_plain = lang.pick(
                if rep.passed { "通过" } else { "漂移" },
                if rep.passed { "PASS" } else { "DRIFT" },
            );
            let badge_styled = paint(
                if rep.passed {
                    lang.pick("✓ 通过", "✓ PASS")
                } else {
                    lang.pick("✗ 检出漂移", "✗ DRIFT")
                },
                if rep.passed { "1;32" } else { "1;31" },
                color,
            );
            let mut lines = header_lines(
                lang.pick("Bambu 配置往返保真校验", "Bambu Config Roundtrip Check"),
                badge_plain,
                Some(&badge_styled),
                color,
                lang,
            );
            let lw = if matches!(lang, Lang::Zh) { 10 } else { 11 };
            lines.push(kv_line(lang.pick("目标文件", "Archive"), &fname, lw, color));
            lines.push(kv_line(
                lang.pick("校验结果", "Diff"),
                &format!(
                    "{} {} · {}={} · {}={} · {}={}",
                    lang.pick("盘", "plate"),
                    rep.plate_id,
                    lang.pick("被替换", "replaced"),
                    rep.replaced_keys.len(),
                    lang.pick("被丢弃", "dropped"),
                    rep.dropped_keys.len(),
                    lang.pick("新增", "added"),
                    rep.added_keys.len()
                ),
                lw,
                color,
            ));
            if !rep.failures.is_empty() {
                lines.push(String::new());
                for f in &rep.failures {
                    lines.push(fail_line(
                        &sanitize_cli_text(&localize_message(f, lang)),
                        color,
                    ));
                }
            }
            lines.push(String::new());
            ExecOutput {
                exit_code: code,
                stdout: lines.join("\n"),
                stderr: String::new(),
            }
        }
        Err(e) => {
            let (ec, exit) = classify_err_code(&e);
            err_for_lang(ec, &e, exit, lang, json_mode)
        }
    }
}

fn run_receipt_verify(
    file: &Path,
    receipt: &Path,
    profile: Option<&str>,
    check_slicer_version: bool,
    slicer_bin: Option<&Path>,
    lang: Lang,
    json_mode: bool,
) -> ExecOutput {
    let vr = verify_slice_audit_receipt(file, receipt, profile, slicer_bin, check_slicer_version);
    if let Some(ref missing_msg) = vr.slicer_not_found {
        return err_for_lang("SLICER_NOT_FOUND", missing_msg, 4, lang, json_mode);
    }
    let code = if vr.passed { 0 } else { 1 };
    let detail_str = match lang {
        Lang::Zh => vr.detail.clone(),
        Lang::En => {
            let arch_name = vr
                .archive_path
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let sha_p = &vr.archive_sha256[..vr.archive_sha256.len().min(16)];
            let sv_s = if vr.slicer_version.is_empty() {
                "N/A"
            } else {
                vr.slicer_version.as_str()
            };
            format!(
                "{arch_name}: SHA-256={sha_p}... | slicer={sv_s} | plates={:?} | {}",
                vr.plates,
                if vr.passed { "PASS" } else { "FAIL" }
            )
        }
    };
    if json_mode {
        return ok_json_for_lang(
            json!({
                "ok": true,
                "passed": vr.passed,
                "archive_path": vr.archive_path,
                "receipt_path": vr.receipt_path,
                "archive_sha256": vr.archive_sha256,
                "plates": vr.plates,
                "slicer_version": vr.slicer_version,
                "failures": vr.failures,
                "detail": detail_str,
            }),
            code,
            lang,
        );
    }
    let color = stdout_allows_color();
    let badge_styled = paint(
        if vr.passed {
            lang.pick("✓ 一致", "✓ VERIFIED")
        } else {
            lang.pick("✗ 失配", "✗ MISMATCH")
        },
        if vr.passed { "1;32" } else { "1;31" },
        color,
    );
    let mut lines = header_lines(
        lang.pick("切片回执核验", "Slice Receipt Verification"),
        if vr.passed { "VERIFIED" } else { "MISMATCH" },
        Some(&badge_styled),
        color,
        lang,
    );
    let lw = if matches!(lang, Lang::Zh) { 10 } else { 11 };
    lines.push(kv_line(
        lang.pick("目标 3MF", "Archive"),
        &sanitize_cli_text(&file.display().to_string()),
        lw,
        color,
    ));
    lines.push(kv_line(
        lang.pick("回执文件", "Receipt"),
        &sanitize_cli_text(&receipt.display().to_string()),
        lw,
        color,
    ));
    let sha_short = &vr.archive_sha256[..vr.archive_sha256.len().min(16)];
    lines.push(kv_line(
        lang.pick("指纹 / 盘数", "Fingerprint"),
        &format!(
            "{sha_short}... · {} {}",
            vr.plates.len(),
            lang.pick("盘", "plates")
        ),
        lw,
        color,
    ));
    if !vr.failures.is_empty() {
        lines.push(String::new());
        for f in &vr.failures {
            lines.push(fail_line(
                &sanitize_cli_text(&localize_message(f, lang)),
                color,
            ));
        }
    }
    lines.push(String::new());
    ExecOutput {
        exit_code: code,
        stdout: lines.join("\n"),
        stderr: String::new(),
    }
}

fn resolve_policy_for_audit(
    args: &AuditArgs,
    lang: Lang,
    json_mode: bool,
) -> Result<(BambuAuditPolicy, String), CliError> {
    if let Some(ref pol_path) = args.policy_json {
        let raw = crate::io_util::read_bounded_bytes(pol_path, 1024 * 1024).map_err(|e| {
            CliError::invalid_arg(
                lang.pick(
                    &format!("无法读取 --policy-json {}: {e}", pol_path.display()),
                    &format!("failed to read --policy-json {}: {e}", pol_path.display()),
                ),
                json_mode,
            )
        })?;
        let mut pol: BambuAuditPolicy = serde_json::from_slice(&raw).map_err(|e| {
            CliError::invalid_arg(
                lang.pick(
                    &format!("--policy-json JSON 解析失败: {e}"),
                    &format!("invalid --policy-json payload: {e}"),
                ),
                json_mode,
            )
        })?;
        if args.roundtrip {
            pol.verify_config_roundtrip = true;
        }
        let prof_name = args
            .profile
            .as_deref()
            .map(|p| p.trim().to_ascii_uppercase())
            .unwrap_or_else(|| "CUSTOM".to_string());
        return Ok((pol, prof_name));
    }
    let rt_override = args.roundtrip.then_some(true);
    if let Some(ref pkg) = args.package {
        if let Some(ref p) = args.profile {
            let prof = parse_audit_profile(p, lang, json_mode)?;
            let mut pol = make_bambu_audit_policy(prof);
            if args.roundtrip {
                pol.verify_config_roundtrip = true;
            }
            return Ok((pol, prof.as_str().to_ascii_uppercase()));
        }
        let pol = make_package_audit_policy(pkg, rt_override).map_err(|e| {
            CliError::invalid_arg(
                lang.pick(
                    &format!("加载包策略 {pkg} 失败: {e}"),
                    &format!(
                        "failed to resolve package policy '{pkg}': {}",
                        localize_message(&e, Lang::En)
                    ),
                ),
                json_mode,
            )
        })?;
        let prof = package_audit_profile(pkg).map_err(|e| {
            CliError::invalid_arg(
                lang.pick(
                    &format!("解析包档位 {pkg} 失败: {e}"),
                    &format!(
                        "failed to resolve package profile '{pkg}': {}",
                        localize_message(&e, Lang::En)
                    ),
                ),
                json_mode,
            )
        })?;
        return Ok((pol, prof.as_str().to_ascii_uppercase()));
    }
    if let Some(ref p) = args.profile {
        let prof = parse_audit_profile(p, lang, json_mode)?;
        let mut pol = make_bambu_audit_policy(prof);
        if args.roundtrip {
            pol.verify_config_roundtrip = true;
        }
        return Ok((pol, prof.as_str().to_ascii_uppercase()));
    }
    let mut pol = make_bambu_audit_policy(AuditProfile::Production);
    if args.roundtrip {
        pol.verify_config_roundtrip = true;
    }
    Ok((pol, "PRODUCTION".to_string()))
}

fn run_audit(args: &AuditArgs, jobs: usize, lang: Lang, json_mode: bool) -> ExecOutput {
    if args.files.len() > 1 {
        return run_audit_batch(args, jobs, lang, json_mode);
    }
    let file = &args.files[0];
    run_audit_single(file, args, jobs, lang, json_mode)
}

fn run_audit_batch(args: &AuditArgs, jobs: usize, lang: Lang, json_mode: bool) -> ExecOutput {
    let t0 = Instant::now();
    // Run every file concurrently across all CPU cores (deterministic input order preserved)
    let per_file: Vec<(PathBuf, ExecOutput)> = args
        .files
        .par_iter()
        .map(|f| (f.clone(), run_audit_single(f, args, jobs, lang, true)))
        .collect();

    let mut worst_exit = 0_i32;
    let mut passed_count = 0usize;
    let mut results_json = Vec::with_capacity(per_file.len());
    for (f, out) in &per_file {
        if out.exit_code == 0 {
            passed_count += 1;
        } else if worst_exit == 0 || out.exit_code == 4 || (worst_exit != 4 && out.exit_code == 1) {
            worst_exit = out.exit_code;
        }
        let raw_txt = if !out.stdout.is_empty() {
            &out.stdout
        } else {
            &out.stderr
        };
        let mut parsed: Value = serde_json::from_str(raw_txt).unwrap_or_else(|_| {
            json!({
                "ok": false,
                "archive_path": f.display().to_string(),
                "exit_code": out.exit_code,
            })
        });
        if let Some(m) = parsed.as_object_mut() {
            m.entry("archive_path".to_string())
                .or_insert_with(|| json!(f.display().to_string()));
            m.insert("exit_code".into(), json!(out.exit_code));
        }
        results_json.push(parsed);
    }

    let failed_count = per_file.len() - passed_count;
    let all_passed = failed_count == 0;
    let elapsed_ms = t0.elapsed().as_millis();

    if json_mode {
        return ok_json_for_lang(
            json!({
                "ok": true,
                "batch": true,
                "passed": all_passed,
                "total": per_file.len(),
                "passed_count": passed_count,
                "failed_count": failed_count,
                "results": results_json,
            }),
            worst_exit,
            lang,
        );
    }

    let color = stdout_allows_color();
    let trial_count = per_file.iter().filter(|(_, o)| o.exit_code == 2).count();
    let prereq_count = per_file.iter().filter(|(_, o)| o.exit_code == 3).count();
    let hard_fail_count = per_file
        .iter()
        .filter(|(_, o)| o.exit_code != 0 && o.exit_code != 2 && o.exit_code != 3)
        .count();
    let (summary_plain, summary_sgr) = if all_passed {
        (format!("{passed_count}/{}", per_file.len()), "1;32")
    } else if hard_fail_count == 0 && prereq_count == 0 && trial_count > 0 {
        (
            format!("{} {}", trial_count, lang.pick("项试打放行", "trial pass")),
            "1;33",
        )
    } else if hard_fail_count == 0 && prereq_count > 0 {
        (
            format!(
                "{} {}",
                prereq_count,
                lang.pick("项待确认前提", "need info")
            ),
            "1;33",
        )
    } else {
        (format!("{passed_count}/{}", per_file.len()), "1;31")
    };
    let right_plain = format!("{summary_plain} · {elapsed_ms} ms");
    let right_styled = format!(
        "{} {}",
        paint(&summary_plain, summary_sgr, color),
        paint(&format!("· {elapsed_ms} ms"), "2", color)
    );
    let mut lines = header_lines(
        lang.pick("3MF 批量工艺审计", "3MF Batch Process Audit"),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );

    for ((f, out), val) in per_file.iter().zip(results_json.iter()) {
        let fname = f
            .file_name()
            .map(|s| sanitize_cli_text(&s.to_string_lossy()))
            .unwrap_or_else(|| sanitize_cli_text(&f.display().to_string()));
        let n_fail = val["failures"].as_array().map(Vec::len).unwrap_or(0);
        let n_prereq = val["missing_prerequisites"]
            .as_array()
            .map(Vec::len)
            .unwrap_or(0);
        if out.exit_code == 0 {
            lines.push(ok_line(
                &format!(
                    "{}  {}",
                    paint(&pad_end_display(&fname, 34), "1", color),
                    paint(lang.pick("通过", "PASS"), "32", color)
                ),
                color,
            ));
        } else if out.exit_code == 3 {
            lines.push(warn_line(
                &format!(
                    "{}  {} {}",
                    pad_end_display(&fname, 34),
                    n_prereq,
                    lang.pick("项前置前提待确认", "prerequisites needed")
                ),
                color,
            ));
        } else if out.exit_code == 2 {
            lines.push(warn_line(
                &format!(
                    "{}  {}",
                    pad_end_display(&fname, 34),
                    lang.pick("试打放行 (未校准)", "Provisional pass (uncalibrated)")
                ),
                color,
            ));
        } else {
            let err_msg = val["error"]["message"].as_str();
            let detail = match err_msg {
                Some(m) => sanitize_cli_text(m),
                None => format!("{n_fail} {}", lang.pick("项问题", "issues")),
            };
            lines.push(fail_line(
                &format!(
                    "{}  {detail}",
                    paint(&pad_end_display(&fname, 34), "1", color)
                ),
                color,
            ));
            if let Some(arr) = val["failures"].as_array() {
                for f_item in arr.iter().take(2) {
                    if let Some(s) = f_item.as_str() {
                        lines.push(hint_line(
                            &sanitize_cli_text(&localize_message(s, lang)),
                            color,
                        ));
                    }
                }
            }
        }
    }
    lines.push(String::new());
    ExecOutput {
        exit_code: worst_exit,
        stdout: lines.join("\n"),
        stderr: String::new(),
    }
}

fn run_audit_single(
    file: &Path,
    args: &AuditArgs,
    jobs: usize,
    lang: Lang,
    json_mode: bool,
) -> ExecOutput {
    let t0 = Instant::now();
    let is_production = matches!(
        args.track.as_str(),
        "production" | "production_strict" | "repo_production"
    );
    let explicit_ambient: Option<AmbientEnvironment> = if let Some(ref amb_path) = args.ambient_json
    {
        let raw = match crate::io_util::read_bounded_bytes(amb_path, 64 * 1024) {
            Ok(b) => b,
            Err(e) => {
                return err_for_lang(
                    "INVALID_ARGUMENT",
                    &format!("无法读取 --ambient-json {}: {e}", amb_path.display()),
                    1,
                    lang,
                    json_mode,
                );
            }
        };
        match serde_json::from_slice::<AmbientEnvironment>(&raw) {
            Ok(a) => Some(a),
            Err(e) => {
                return err_for_lang(
                    "INVALID_ARGUMENT",
                    &format!("--ambient-json JSON 解析失败: {e}"),
                    1,
                    lang,
                    json_mode,
                );
            }
        }
    } else {
        None
    };
    let resolve_prod_ambient = || -> AmbientEnvironment {
        if let Some(ref a) = explicit_ambient {
            a.clone()
        } else if args.offline {
            AmbientEnvironment::nominal()
        } else {
            fetch_or_resolve_ambient_environment(None, false, None, None)
        }
    };

    if is_production {
        let ambient = resolve_prod_ambient();
        let (pol, prof_name) = match resolve_policy_for_audit(args, lang, json_mode) {
            Ok(v) => v,
            Err(e) => return ExecOutput::err(e.code, &e.message, e.exit_code, json_mode),
        };
        let irn_sc = args.ironing_scenario.as_deref().unwrap_or("slide");

        if args.with_cli {
            let full = match audit_bambu_3mf_with_cli_ttl(
                file,
                args.plates.as_deref(),
                Some(&pol),
                args.slicer_bin.as_deref(),
                jobs,
                !args.no_cache,
                args.cache_ttl_override,
                Some(&ambient),
                irn_sc,
                args.enclosure.as_deref(),
            ) {
                Ok(r) => r,
                Err(e) => {
                    let (ec, exit) = classify_err_code(&e);
                    return err_for_lang(ec, &e, exit, lang, json_mode);
                }
            };
            if let Some(ref out_receipt) = args.write_receipt
                && let Err(e) =
                    write_slice_audit_receipt(&full, file, out_receipt, &pol, &prof_name)
            {
                return err_for_lang("RECEIPT_WRITE_ERROR", &e, 1, lang, json_mode);
            }
            let code = if full.passed { 0 } else { 1 };
            let receipt_summary = build_slice_audit_receipt(&full, file, &pol, &prof_name);
            if json_mode {
                return ok_json_for_lang(
                    json!({
                        "ok": true,
                        "track": "production",
                        "stage": "stage1+stage2",
                        "passed": full.passed,
                        "exit_code": code,
                        "archive_path": file.display().to_string(),
                        "archive_sha256": full.archive_sha256,
                        "slicer_version": full.slicer_version,
                        "static_report": full.static_report,
                        "plates": full.plates,
                        "config_roundtrip": full.config_roundtrip,
                        "receipt": receipt_summary,
                        "failures": full.failures,
                    }),
                    code,
                    lang,
                );
            }
            return format_production_audit_text(
                file,
                full.passed,
                full.plates.len(),
                full.static_report.audited_object_count,
                full.static_report.total_object_count,
                &full.static_report.plates_inventory,
                &full.failures,
                &full.static_report.ambient_warnings,
                true,
                &prof_name,
                t0.elapsed().as_millis(),
                lang,
                code,
            );
        }

        let rep = match audit_bambu_3mf_static(
            file,
            Some(&pol),
            Some(&ambient),
            irn_sc,
            args.enclosure.as_deref(),
        ) {
            Ok(r) => r,
            Err(e) => {
                let (ec, exit) = classify_err_code(&e);
                return err_for_lang(ec, &e, exit, lang, json_mode);
            }
        };
        let mut combined_failures = rep.failures.clone();
        let mut rt_rep = None;
        if args.roundtrip {
            let first_plate = args
                .plates
                .as_ref()
                .and_then(|v| v.first().copied())
                .or_else(|| rep.plate_ids.first().copied())
                .unwrap_or(1);
            let rt = match audit_bambu_config_roundtrip(
                file,
                first_plate,
                args.slicer_bin.as_deref(),
                DEFAULT_ROUNDTRIP_IGNORE_PREFIXES,
                true,
            ) {
                Ok(r) => r,
                Err(e) => {
                    let (ec, exit) = classify_err_code(&e);
                    return err_for_lang(ec, &e, exit, lang, json_mode);
                }
            };
            combined_failures.extend(rt.failures.iter().cloned());
            rt_rep = Some(rt);
        }
        let passed = combined_failures.is_empty();
        let code = if passed { 0 } else { 1 };
        if json_mode {
            let mut payload = json!({
                "ok": true,
                "track": "production",
                "stage": if args.roundtrip { "stage1+roundtrip" } else { "stage1" },
                "passed": passed,
                "exit_code": code,
                "archive_path": file.display().to_string(),
                "static_report": rep,
                "failures": combined_failures,
            });
            if let Some(rt) = rt_rep
                && let Some(obj) = payload.as_object_mut()
            {
                obj.insert("config_roundtrip".into(), json!(rt));
            }
            return ok_json_for_lang(payload, code, lang);
        }
        return format_production_audit_text(
            file,
            passed,
            rep.plate_ids.len(),
            rep.audited_object_count,
            rep.total_object_count,
            &rep.plates_inventory,
            &combined_failures,
            &rep.ambient_warnings,
            args.roundtrip,
            &prof_name,
            t0.elapsed().as_millis(),
            lang,
            code,
        );
    }

    // Track 2: universal_preflight (or preflight_production -> repo_production)
    let preflight_track = if args.track == "preflight_production" {
        "repo_production"
    } else {
        "universal_preflight"
    };
    let opts = PreflightOptions {
        track: preflight_track,
        context_path: args.context.as_deref(),
        package_dir: args.package_dir.as_deref(),
        enclosure_state: args.enclosure.as_deref(),
        print_intent: args.intent.as_deref(),
        ironing_scenario: args.ironing_scenario.as_deref(),
        allow_uncalibrated_trial: args.allow_uncalibrated_trial,
        ambient: explicit_ambient.clone(),
        offline_ambient: args.offline,
        today: args.today,
    };
    let mut rep = match audit_3mf_preflight(file, &opts) {
        Ok(r) => r,
        Err(e) => {
            let (ec, exit) = classify_err_code(&e);
            return err_for_lang(ec, &e, exit, lang, json_mode);
        }
    };

    // Interactive desktop TTY: pop up local form window when prerequisites are missing (or --ui requested),
    // persist the user's confirmation into the readiness ledger & hardware store, and seamlessly re-audit.
    if ((rep.exit_code == 3 && !rep.missing_prerequisites.is_empty()) || args.ui)
        && can_launch_gui_window(json_mode)
    {
        let mut form_preqs = rep.missing_prerequisites.clone();
        if matches!(lang, Lang::En) {
            let mut tmp = rep.clone();
            localize_preflight_report_en(&mut tmp);
            form_preqs = tmp.missing_prerequisites;
        }
        let store_cur = load_hardware_store().ok();
        let active_name = store_cur
            .as_ref()
            .and_then(|s| s.active_profile.clone())
            .unwrap_or_else(|| "default".into());
        let current_profile = store_cur
            .as_ref()
            .and_then(|s| s.profiles.get(&active_name).cloned());

        let form_req = FormRequest {
            mode: FormMode::PrerequisitesAndHardware,
            lang,
            profile_name: active_name,
            current_profile,
            missing_hardware_fields: vec![],
            missing_prerequisites: form_preqs,
            context_label: Some(file.display().to_string()),
        };
        if let Ok((sub, resolved_hw)) = run_gui_form(form_req) {
            let ctx_path = args
                .context
                .clone()
                .unwrap_or_else(|| resolve_default_context_path(file, args.package_dir.as_deref()));
            let base_req = LedgerUpdateRequest {
                enclosure_state: sub.enclosure_state.clone(),
                active_build_plate: resolved_hw.as_ref().map(|h| h.plate.bambu_bed_type.clone()),
                print_intent: sub.print_intent.clone(),
                tpu_external_spool: sub.tpu_external_spool.then_some(true),
                nozzle_hrc: sub.nozzle_hrc,
                today: args.today,
                ..LedgerUpdateRequest::default()
            };
            let _ = update_print_context_ledger(&ctx_path, &base_req);
            for d in &sub.drying {
                let dreq = LedgerUpdateRequest {
                    dry_key: Some(d.key.clone()),
                    dry_date: d.dried_date.clone(),
                    dry_temp_c: d.temp_c,
                    dry_hours: d.hours,
                    sealed_container: d.sealed_container,
                    today: args.today,
                    ..LedgerUpdateRequest::default()
                };
                let _ = update_print_context_ledger(&ctx_path, &dreq);
            }
            for c in &sub.calibrations {
                let creq = LedgerUpdateRequest {
                    cal_key: Some(c.key.clone()),
                    cal_material_type: Some(c.material_type.clone()),
                    cal_flow_ratio: c.flow_ratio,
                    cal_pa_k: c.pa_k,
                    cal_temp_c: c.temp_c,
                    cal_mvs_mm3s: c.mvs_mm3s,
                    cal_verified_physical: c.verified_physical,
                    today: args.today,
                    ..LedgerUpdateRequest::default()
                };
                let _ = update_print_context_ledger(&ctx_path, &creq);
            }
            let enc_override = sub.enclosure_state.as_deref().or(args.enclosure.as_deref());
            let intent_override = sub.print_intent.as_deref().or(args.intent.as_deref());
            let irn_override = sub
                .ironing_scenario
                .as_deref()
                .or(args.ironing_scenario.as_deref());
            let refreshed_opts = PreflightOptions {
                track: preflight_track,
                context_path: Some(&ctx_path),
                package_dir: args.package_dir.as_deref(),
                enclosure_state: enc_override,
                print_intent: intent_override,
                ironing_scenario: irn_override,
                allow_uncalibrated_trial: args.allow_uncalibrated_trial
                    || sub.allow_uncalibrated_trial,
                ambient: explicit_ambient.clone(),
                offline_ambient: args.offline,
                today: args.today,
            };
            if let Ok(r2) = audit_3mf_preflight(file, &refreshed_opts) {
                rep = r2;
            }
        }
    }

    // Optional real Bambu Studio CLI verification when --with-cli/--with-gcode is explicitly requested
    let mut stage2_report: Option<Value> = None;
    let mut rt_only_report: Option<Value> = None;
    if args.with_cli && rep.exit_code != 3 {
        let stage2_ambient = resolve_prod_ambient();
        let (mut pol, prof_label) = if preflight_track == "repo_production" {
            let pkg_key = args.package.as_deref().or_else(|| {
                args.package_dir
                    .as_deref()
                    .and_then(|d| d.file_name())
                    .and_then(|n| n.to_str())
            });
            if let Some(pk) = pkg_key {
                let p = match make_package_audit_policy(pk, args.roundtrip.then_some(true)) {
                    Ok(v) => v,
                    Err(e) => {
                        return err_for_lang("INVALID_ARG", &e, 2, lang, json_mode);
                    }
                };
                let prof = match package_audit_profile(pk) {
                    Ok(v) => v.as_str().to_ascii_uppercase(),
                    Err(e) => {
                        return err_for_lang("INVALID_ARG", &e, 2, lang, json_mode);
                    }
                };
                (p, prof)
            } else {
                (
                    make_bambu_audit_policy(AuditProfile::Production),
                    AuditProfile::Production.as_str().to_ascii_uppercase(),
                )
            }
        } else {
            (
                make_universal_preflight_policy(false, false, false, args.roundtrip),
                "UNIVERSAL".to_string(),
            )
        };
        if args.roundtrip {
            pol.verify_config_roundtrip = true;
        }
        let full = match audit_bambu_3mf_with_cli_ttl(
            file,
            args.plates.as_deref(),
            Some(&pol),
            args.slicer_bin.as_deref(),
            jobs,
            !args.no_cache,
            args.cache_ttl_override,
            Some(&stage2_ambient),
            args.ironing_scenario.as_deref().unwrap_or("slide"),
            args.enclosure.as_deref(),
        ) {
            Ok(r) => r,
            Err(e) => {
                let (ec, exit) = classify_err_code(&e);
                return err_for_lang(ec, &e, exit, lang, json_mode);
            }
        };
        if let Some(ref out_receipt) = args.write_receipt
            && let Err(e) = write_slice_audit_receipt(&full, file, out_receipt, &pol, &prof_label)
        {
            return err_for_lang("RECEIPT_WRITE_ERROR", &e, 1, lang, json_mode);
        }
        if !full.passed {
            for f in &full.failures {
                if !rep.failures.contains(f) {
                    rep.failures.push(f.clone());
                }
            }
            rep.verdict = "FAIL".into();
            rep.exit_code = 1;
        }
        stage2_report = serde_json::to_value(&full).ok();
    } else if args.roundtrip && rep.exit_code != 3 {
        let first_plate = args
            .plates
            .as_ref()
            .and_then(|v| v.first().copied())
            .unwrap_or(1);
        let rt = match audit_bambu_config_roundtrip(
            file,
            first_plate,
            args.slicer_bin.as_deref(),
            DEFAULT_ROUNDTRIP_IGNORE_PREFIXES,
            true,
        ) {
            Ok(r) => r,
            Err(e) => {
                let (ec, exit) = classify_err_code(&e);
                return err_for_lang(ec, &e, exit, lang, json_mode);
            }
        };
        if !rt.passed {
            for f in &rt.failures {
                if !rep.failures.contains(f) {
                    rep.failures.push(f.clone());
                }
            }
            rep.verdict = "FAIL".into();
            rep.exit_code = 1;
        }
        rt_only_report = serde_json::to_value(&rt).ok();
    }

    if matches!(lang, Lang::En) {
        localize_preflight_report_en(&mut rep);
    }

    if json_mode {
        let mut val = serde_json::to_value(&rep).unwrap_or_else(|_| json!({}));
        if let Some(m) = val.as_object_mut() {
            m.insert("ok".into(), json!(true));
            if let Some(s2) = stage2_report {
                m.insert("stage2".into(), s2);
            }
            if let Some(rt) = rt_only_report {
                m.insert("config_roundtrip".into(), rt);
            }
        }
        return ok_json_for_lang(val, rep.exit_code, lang);
    }

    let color = stdout_allows_color();
    let elapsed_ms = t0.elapsed().as_millis();
    let fname = file
        .file_name()
        .map(|s| sanitize_cli_text(&s.to_string_lossy()))
        .unwrap_or_else(|| sanitize_cli_text(&file.display().to_string()));
    let (v_label, v_sgr) = match rep.exit_code {
        0 => (lang.pick("✓ 通过", "✓ PASS"), "1;32"),
        2 => (lang.pick("! 试打放行", "! TRIAL PASS"), "1;33"),
        3 => (lang.pick("! 需确认前提", "! NEEDS INFO"), "1;33"),
        _ => (lang.pick("✗ 未通过", "✗ FAIL"), "1;31"),
    };
    let right_plain = format!("{} · {elapsed_ms} ms", rep.verdict);
    let right_styled = format!(
        "{} {}",
        paint(v_label, v_sgr, color),
        paint(&format!("· {elapsed_ms} ms"), "2", color)
    );
    let mut lines = header_lines(
        lang.pick("3MF 打印前置体检", "3MF Print Preflight Audit"),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );
    let lw = if matches!(lang, Lang::Zh) { 10 } else { 11 };
    lines.push(kv_line(lang.pick("目标文件", "Archive"), &fname, lw, color));
    lines.push(kv_line(
        lang.pick("体检汇总", "Summary"),
        &format!(
            "{} {} · {} {} · {} {}",
            rep.failures.len(),
            lang.pick("项失败", "failures"),
            rep.warnings.len(),
            lang.pick("项提示", "warnings"),
            rep.missing_prerequisites.len(),
            lang.pick("项待确认", "prerequisites")
        ),
        lw,
        color,
    ));
    if !rep.missing_prerequisites.is_empty() {
        lines.push(String::new());
        lines.push(section_heading(
            lang.pick("打印前需确认的前提条件", "Prerequisites Required"),
            color,
        ));
        for q in &rep.missing_prerequisites {
            lines.push(warn_line(&sanitize_cli_text(&q.prompt_zh), color));
            lines.push(hint_line(&sanitize_cli_text(&q.record_hint), color));
        }
    }
    if !rep.failures.is_empty() {
        lines.push(String::new());
        lines.push(section_heading(
            lang.pick("检出的问题", "Issues Found"),
            color,
        ));
        for f in &rep.failures {
            lines.push(fail_line(
                &sanitize_cli_text(&localize_message(f, lang)),
                color,
            ));
        }
    }
    if !rep.warnings.is_empty() {
        lines.push(String::new());
        lines.push(section_heading(lang.pick("提示与建议", "Warnings"), color));
        for w in &rep.warnings {
            lines.push(warn_line(
                &sanitize_cli_text(&localize_message(w, lang)),
                color,
            ));
        }
    }
    if rep.exit_code == 0 {
        lines.push(String::new());
        lines.push(ok_note_line(
            lang.pick(
                "全部规范、物理与工艺门禁均已通过, 可直接切片打印",
                "All spec, physics, and process gates passed; ready to print",
            ),
            color,
        ));
    }
    lines.push(String::new());
    ExecOutput {
        exit_code: rep.exit_code,
        stdout: lines.join("\n"),
        stderr: String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn format_production_audit_text(
    file: &Path,
    passed: bool,
    plate_count: usize,
    audited_object_count: usize,
    total_object_count: usize,
    plates_inventory: &[crate::rules::bambu_audit::PlateAuditSummary],
    failures: &[String],
    warnings: &[String],
    with_slicer: bool,
    prof_name: &str,
    elapsed_ms: u128,
    lang: Lang,
    exit_code: i32,
) -> ExecOutput {
    let color = stdout_allows_color();
    let fname = file
        .file_name()
        .map(|s| sanitize_cli_text(&s.to_string_lossy()))
        .unwrap_or_else(|| sanitize_cli_text(&file.display().to_string()));
    let right_plain = format!("{} · {elapsed_ms} ms", if passed { "PASS" } else { "FAIL" });
    let right_styled = format!(
        "{} {}",
        paint(
            if passed {
                lang.pick("✓ 通过", "✓ PASS")
            } else {
                lang.pick("✗ 未通过", "✗ FAIL")
            },
            if passed { "1;32" } else { "1;31" },
            color
        ),
        paint(&format!("· {elapsed_ms} ms"), "2", color)
    );
    let mut lines = header_lines(
        lang.pick("3MF 生产级工艺审计", "3MF Production Process Audit"),
        &right_plain,
        Some(&right_styled),
        color,
        lang,
    );
    let lw = if matches!(lang, Lang::Zh) { 10 } else { 11 };
    let mode_label = if with_slicer {
        lang.pick("静态体检 + Bambu 实切", "Static + Real Slicer")
    } else {
        lang.pick("静态全栈体检", "Static Full Audit")
    };
    lines.push(kv_line(lang.pick("目标文件", "Archive"), &fname, lw, color));
    lines.push(kv_line(
        lang.pick("审计档位", "Profile"),
        &format!(
            "{} · {} · {} {} · {}/{} {}",
            paint(prof_name, "36", color),
            mode_label,
            plate_count,
            lang.pick("盘", "plates"),
            audited_object_count,
            total_object_count,
            lang.pick("件已穷举", "objects audited"),
        ),
        lw,
        color,
    ));
    if !plates_inventory.is_empty() {
        let summary_parts: Vec<String> = plates_inventory
            .iter()
            .map(|p| format!("P{}({}{})", p.plate_id, p.object_count, lang.pick("件", "")))
            .collect();
        lines.push(kv_line(
            lang.pick("分盘清单", "Plates"),
            &summary_parts.join(" · "),
            lw,
            color,
        ));
    }
    if passed {
        lines.push(String::new());
        lines.push(ok_note_line(
            lang.pick(
                "全部规范、流形、热力学与工艺门禁均已通过",
                "All spec, manifold, thermal, and process gates passed",
            ),
            color,
        ));
    } else {
        lines.push(String::new());
        lines.push(section_heading(
            lang.pick("检出的问题", "Issues Found"),
            color,
        ));
        for f in failures {
            lines.push(fail_line(
                &sanitize_cli_text(&localize_message(f, lang)),
                color,
            ));
        }
    }
    for w in warnings {
        lines.push(warn_line(
            &sanitize_cli_text(&localize_message(w, lang)),
            color,
        ));
    }
    lines.push(String::new());
    ExecOutput {
        exit_code,
        stdout: lines.join("\n"),
        stderr: String::new(),
    }
}

fn run_cache(args: &CacheArgs, lang: Lang, json_mode: bool) -> ExecOutput {
    let slice_dir = resolve_slice_cache_dir(Path::new("."));
    let ambient_path = default_ambient_cache_path();

    match args.action {
        CacheAction::Status => {
            let policy = resolve_cache_policy(None);
            let stats = inspect_cache(&slice_dir, ambient_path.as_deref(), &policy);
            if json_mode {
                return ExecOutput::ok_json(
                    &json!({
                        "ok": true,
                        "action": "status",
                        "cache": stats,
                    }),
                    0,
                );
            }
            let color = stdout_allows_color();
            let ttl_str = format_duration_human(stats.ttl_secs, lang);
            let used_str = format_bytes_human(stats.total_bytes);
            let cap_str = if stats.max_size_mb == 0 {
                lang.pick("无限制", "unlimited").to_string()
            } else {
                format_bytes_human(stats.max_size_mb.saturating_mul(1024 * 1024))
            };
            let ratio = if stats.max_size_mb > 0 {
                (stats.total_bytes as f64) / ((stats.max_size_mb * 1024 * 1024) as f64)
            } else {
                0.0
            };
            let bar = gauge_bar(ratio, 12, color);
            let mut lines = header_lines(
                lang.pick("缓存状态与策略", "Cache Status & Policy"),
                &used_str,
                Some(&paint(&used_str, "36", color)),
                color,
                lang,
            );
            let lw = if matches!(lang, Lang::Zh) { 10 } else { 12 };
            lines.push(kv_line(
                lang.pick("空间占用", "Disk Usage"),
                &format!(
                    "{bar}  {used_str} / {cap_str} {}",
                    paint(
                        &format!(
                            "({} {})",
                            stats.entry_count,
                            lang.pick("条切片缓存", "slice entries")
                        ),
                        "2",
                        color
                    )
                ),
                lw,
                color,
            ));
            lines.push(kv_line(
                lang.pick("有效期", "Expiration"),
                &format!(
                    "{} {}",
                    paint(&ttl_str, "1", color),
                    paint(&format!("({})", policy.ttl_source.label(lang)), "2", color)
                ),
                lw,
                color,
            ));
            lines.push(kv_line(
                lang.pick("空间上限", "Size Cap"),
                &format!(
                    "{} {}",
                    paint(&cap_str, "1", color),
                    paint(
                        &format!("({})", policy.max_size_source.label(lang)),
                        "2",
                        color
                    )
                ),
                lw,
                color,
            ));
            lines.push(kv_line(
                lang.pick("缓存目录", "Cache Dir"),
                &stats.slice_cache_dir,
                lw,
                color,
            ));
            lines.push(kv_line(
                lang.pick("策略文件", "Config File"),
                &stats.config_path,
                lw,
                color,
            ));
            lines.push(String::new());
            for env_warn in invalid_cache_env_warnings(lang) {
                lines.push(warn_line(&env_warn, color));
            }
            if stats.expired_count > 0 {
                lines.push(warn_line(
                    &match lang {
                        Lang::Zh => format!(
                            "有 {} 条缓存已过期 ({}) · 运行 m3f cache clean --expired-only 释放空间",
                            stats.expired_count,
                            format_bytes_human(stats.expired_bytes)
                        ),
                        Lang::En => format!(
                            "{} expired entries ({}) · run 'm3f cache clean --expired-only' to reclaim",
                            stats.expired_count,
                            format_bytes_human(stats.expired_bytes)
                        ),
                    },
                    color,
                ));
            }
            lines.push(neutral_line(
                lang.pick(
                    "改有效期: m3f cache ttl 14d (支持 30m/12h/7d/never/default)",
                    "Change TTL: m3f cache ttl 14d (accepts 30m, 12h, 7d, never, default)",
                ),
                color,
            ));
            lines.push(neutral_line(
                lang.pick(
                    "改空间上限: m3f cache max-size 1GB · 一键清空: m3f cache clean",
                    "Change cap: m3f cache max-size 1GB · Clear all: m3f cache clean",
                ),
                color,
            ));
            lines.push(String::new());
            ExecOutput::ok_text(lines.join("\n"))
        }
        CacheAction::Ttl(None) => {
            let policy = resolve_cache_policy(None);
            let human = format_duration_human(policy.ttl_secs, lang);
            if json_mode {
                return ExecOutput::ok_json(
                    &json!({
                        "ok": true,
                        "action": "ttl",
                        "ttl_secs": policy.ttl_secs,
                        "ttl_human": human,
                        "source": policy.ttl_source.as_str(),
                        "default_ttl_secs": DEFAULT_CACHE_TTL_SECS,
                    }),
                    0,
                );
            }
            let color = stdout_allows_color();
            let mut lines = header_lines(
                lang.pick("缓存有效期", "Cache Expiration (TTL)"),
                &human,
                Some(&paint(&human, "36", color)),
                color,
                lang,
            );
            lines.push(ok_line(
                &match lang {
                    Lang::Zh => format!(
                        "当前有效期: {} ({})",
                        paint(&human, "1", color),
                        policy.ttl_source.label(lang)
                    ),
                    Lang::En => format!(
                        "Active TTL: {} ({})",
                        paint(&human, "1", color),
                        policy.ttl_source.label(lang)
                    ),
                },
                color,
            ));
            lines.push(neutral_line(
                lang.pick(
                    "随时修改: m3f cache ttl 14d | m3f cache ttl 12h | m3f cache ttl never | m3f cache ttl default",
                    "Update anytime: m3f cache ttl 14d | 12h | never | default",
                ),
                color,
            ));
            lines.push(String::new());
            ExecOutput::ok_text(lines.join("\n"))
        }
        CacheAction::Ttl(Some(new_val)) => {
            let before = resolve_cache_policy(None);
            let mut cfg = read_cache_config();
            cfg.ttl_secs = new_val;
            let saved_path = match write_cache_config(&cfg) {
                Ok(p) => p,
                Err(e) => return ExecOutput::err("CONFIG_WRITE_ERROR", &e, 1, json_mode),
            };
            let after = resolve_cache_policy(None);
            // Immediately prune entries that are now expired under the new TTL!
            let cleaned = prune_cache(&slice_dir, None, &after, false);
            let before_h = format_duration_human(before.ttl_secs, lang);
            let after_h = format_duration_human(after.ttl_secs, lang);
            if json_mode {
                return ExecOutput::ok_json(
                    &json!({
                        "ok": true,
                        "action": "ttl",
                        "updated": true,
                        "previous_ttl_secs": before.ttl_secs,
                        "ttl_secs": after.ttl_secs,
                        "ttl_human": after_h,
                        "source": after.ttl_source.as_str(),
                        "config_path": saved_path.display().to_string(),
                        "pruned": cleaned,
                    }),
                    0,
                );
            }
            let color = stdout_allows_color();
            let mut lines = header_lines(
                lang.pick("缓存有效期已更新", "Cache TTL Updated"),
                &after_h,
                Some(&paint(&after_h, "1;32", color)),
                color,
                lang,
            );
            lines.push(ok_line(
                &match lang {
                    Lang::Zh => {
                        let suffix = if new_val.is_none() {
                            " (已恢复默认 7 天)"
                        } else {
                            ""
                        };
                        format!(
                            "有效期已调整: {} -> {}{suffix}",
                            paint(&before_h, "2", color),
                            paint(&after_h, "1;32", color)
                        )
                    }
                    Lang::En => {
                        let suffix = if new_val.is_none() {
                            " (reset to 7d default)"
                        } else {
                            ""
                        };
                        format!(
                            "Expiration updated: {} -> {}{suffix}",
                            paint(&before_h, "2", color),
                            paint(&after_h, "1;32", color)
                        )
                    }
                },
                color,
            ));
            if cleaned.removed_entries > 0 {
                lines.push(ok_note_line(
                    &match lang {
                        Lang::Zh => format!(
                            "已顺手清理 {} 条过期缓存, 释放 {}",
                            cleaned.removed_entries,
                            format_bytes_human(cleaned.freed_bytes)
                        ),
                        Lang::En => format!(
                            "Auto-pruned {} expired entries, freed {}",
                            cleaned.removed_entries,
                            format_bytes_human(cleaned.freed_bytes)
                        ),
                    },
                    color,
                ));
            }
            if after.ttl_source == crate::cache_policy::PolicySource::Env {
                lines.push(warn_line(
                    lang.pick(
                        "注意: 当前环境变量 M3F_CACHE_TTL 正在覆盖已保存配置",
                        "Note: M3F_CACHE_TTL environment variable is currently overriding saved config",
                    ),
                    color,
                ));
            }
            lines.push(neutral_line(&saved_path.display().to_string(), color));
            lines.push(String::new());
            ExecOutput::ok_text(lines.join("\n"))
        }
        CacheAction::MaxSize(None) => {
            let policy = resolve_cache_policy(None);
            let cap_h = if policy.max_size_mb == 0 {
                lang.pick("无限制", "unlimited").to_string()
            } else {
                format_bytes_human(policy.max_size_mb.saturating_mul(1024 * 1024))
            };
            if json_mode {
                return ExecOutput::ok_json(
                    &json!({
                        "ok": true,
                        "action": "max-size",
                        "max_size_mb": policy.max_size_mb,
                        "source": policy.max_size_source.as_str(),
                        "default_max_size_mb": DEFAULT_CACHE_MAX_MB,
                    }),
                    0,
                );
            }
            let color = stdout_allows_color();
            let mut lines = header_lines(
                lang.pick("缓存空间上限", "Cache Size Cap"),
                &cap_h,
                Some(&paint(&cap_h, "36", color)),
                color,
                lang,
            );
            lines.push(ok_line(
                &match lang {
                    Lang::Zh => format!(
                        "当前空间上限: {} ({})",
                        paint(&cap_h, "1", color),
                        policy.max_size_source.label(lang)
                    ),
                    Lang::En => format!(
                        "Active size cap: {} ({})",
                        paint(&cap_h, "1", color),
                        policy.max_size_source.label(lang)
                    ),
                },
                color,
            ));
            lines.push(neutral_line(
                lang.pick(
                    "调整上限: m3f cache max-size 1GB | 256MB | unlimited | default",
                    "Change cap: m3f cache max-size 1GB | 256MB | unlimited | default",
                ),
                color,
            ));
            lines.push(String::new());
            ExecOutput::ok_text(lines.join("\n"))
        }
        CacheAction::MaxSize(Some(new_mb)) => {
            let mut cfg = read_cache_config();
            cfg.max_size_mb = new_mb;
            let saved_path = match write_cache_config(&cfg) {
                Ok(p) => p,
                Err(e) => return ExecOutput::err("CONFIG_WRITE_ERROR", &e, 1, json_mode),
            };
            let after = resolve_cache_policy(None);
            let cleaned = prune_cache(&slice_dir, None, &after, false);
            let cap_h = if after.max_size_mb == 0 {
                lang.pick("无限制", "unlimited").to_string()
            } else {
                format_bytes_human(after.max_size_mb.saturating_mul(1024 * 1024))
            };
            if json_mode {
                return ExecOutput::ok_json(
                    &json!({
                        "ok": true,
                        "action": "max-size",
                        "updated": true,
                        "max_size_mb": after.max_size_mb,
                        "source": after.max_size_source.as_str(),
                        "config_path": saved_path.display().to_string(),
                        "pruned": cleaned,
                    }),
                    0,
                );
            }
            let color = stdout_allows_color();
            let mut lines = header_lines(
                lang.pick("缓存空间上限已更新", "Cache Size Cap Updated"),
                &cap_h,
                Some(&paint(&cap_h, "1;32", color)),
                color,
                lang,
            );
            lines.push(ok_line(
                &match lang {
                    Lang::Zh => format!("空间上限已设为 {}", paint(&cap_h, "1;32", color)),
                    Lang::En => format!("Cache size cap set to {}", paint(&cap_h, "1;32", color)),
                },
                color,
            ));
            if cleaned.removed_entries > 0 {
                lines.push(ok_note_line(
                    &match lang {
                        Lang::Zh => format!(
                            "已自动淘汰 {} 条超限/过期缓存, 释放 {}",
                            cleaned.removed_entries,
                            format_bytes_human(cleaned.freed_bytes)
                        ),
                        Lang::En => format!(
                            "Evicted {} old/expired entries, freed {}",
                            cleaned.removed_entries,
                            format_bytes_human(cleaned.freed_bytes)
                        ),
                    },
                    color,
                ));
            }
            lines.push(String::new());
            ExecOutput::ok_text(lines.join("\n"))
        }
        CacheAction::Clean { expired_only } => {
            let policy = resolve_cache_policy(None);
            let rep = prune_cache(&slice_dir, ambient_path.as_deref(), &policy, !expired_only);
            if json_mode {
                return ExecOutput::ok_json(
                    &json!({
                        "ok": true,
                        "action": "clean",
                        "expired_only": expired_only,
                        "report": rep,
                    }),
                    0,
                );
            }
            let color = stdout_allows_color();
            let freed_h = format_bytes_human(rep.freed_bytes);
            let mut lines = header_lines(
                lang.pick("缓存清理完成", "Cache Cleaned"),
                &freed_h,
                Some(&paint(&freed_h, "1;32", color)),
                color,
                lang,
            );
            lines.push(ok_line(
                &match lang {
                    Lang::Zh => format!(
                        "已移除 {} 条缓存, 释放 {} (剩余 {} 条 / {})",
                        rep.removed_entries,
                        paint(&freed_h, "1", color),
                        rep.remaining_entries,
                        format_bytes_human(rep.remaining_bytes)
                    ),
                    Lang::En => format!(
                        "Removed {} entries, freed {} ({} remaining / {})",
                        rep.removed_entries,
                        paint(&freed_h, "1", color),
                        rep.remaining_entries,
                        format_bytes_human(rep.remaining_bytes)
                    ),
                },
                color,
            ));
            lines.push(String::new());
            ExecOutput::ok_text(lines.join("\n"))
        }
    }
}

fn run_build(args: &BuildArgs, lang: Lang, json_mode: bool) -> ExecOutput {
    let t0 = Instant::now();

    // Peek optional manifest hardware fields so manifest-driven builds resolve hardware without extra flags
    let mut mf_printer: Option<String> = None;
    let mut mf_hotend: Option<String> = None;
    let mut mf_plate: Option<String> = None;
    let mut mf_enclosure: Option<String> = None;
    let mut mf_left_aux: Option<bool> = None;
    let mut mf_exhaust_kit: Option<bool> = None;
    let mut mf_ventobox: Option<bool> = None;
    if let Some(ref mpath) = args.manifest
        && let Ok(raw) = crate::io_util::read_bounded_utf8(mpath, 4 * 1024 * 1024)
        && let Ok(mf) = serde_json::from_str::<BuildManifestFile>(&raw)
    {
        mf_printer = mf.printer;
        mf_hotend = mf.hotend;
        mf_plate = mf.plate.or(mf.bed_type);
        mf_enclosure = mf.enclosure_state;
        mf_left_aux = mf.left_aux_fan_installed;
        mf_exhaust_kit = mf.external_exhaust_kit;
        mf_ventobox = mf.ventobox_replaces_left_aux;
    }

    let hint_dir = args
        .manifest
        .as_deref()
        .and_then(Path::parent)
        .or_else(|| args.inputs.first().and_then(|p| p.parent()))
        .filter(|p| !p.as_os_str().is_empty());

    let hw_req = HardwareResolveRequest {
        printer: args.printer.as_deref().or(mf_printer.as_deref()),
        hotend: args.hotend.as_deref().or(mf_hotend.as_deref()),
        plate: args.plate.as_deref().or(mf_plate.as_deref()),
        nozzle_diameter_mm: args.nozzle_explicit.then_some(args.nozzle_diameter_mm),
        enclosure_state: args.enclosure.as_deref().or(mf_enclosure.as_deref()),
        left_aux_fan_installed: args.left_aux_fan.or(mf_left_aux),
        external_exhaust_kit: args.exhaust_kit.or(mf_exhaust_kit),
        ventobox_replaces_left_aux: args.ventobox_replaces_left_aux.or(mf_ventobox),
        profile_name: args.profile.as_deref(),
        context_path: args.context.as_deref(),
        project_hint_dir: hint_dir,
    };

    let hw = if args.ui && can_launch_gui_window(json_mode) {
        let store_cur = load_hardware_store().ok();
        let pname = args
            .profile
            .clone()
            .or_else(|| store_cur.as_ref().and_then(|s| s.active_profile.clone()))
            .unwrap_or_else(|| "default".into());
        let current_profile = store_cur
            .as_ref()
            .and_then(|s| s.profiles.get(&pname).cloned());
        let form_req = FormRequest {
            mode: FormMode::HardwareOnly,
            lang,
            profile_name: pname,
            current_profile,
            missing_hardware_fields: vec![],
            missing_prerequisites: vec![],
            context_label: None,
        };
        match run_gui_form(form_req) {
            Ok((_, Some(h))) => h,
            Ok((_, None)) => {
                return err_for_lang(
                    "HARDWARE_SETUP_ABORTED",
                    "hardware profile not selected in form",
                    3,
                    lang,
                    json_mode,
                );
            }
            Err(e) => return err_for_lang("HARDWARE_SETUP_ABORTED", &e, 3, lang, json_mode),
        }
    } else {
        match resolve_hardware_profile(&hw_req) {
            Ok(HardwareResolution::Resolved(h)) => *h,
            Ok(HardwareResolution::NeedsSetup(missing)) => {
                let pname = args.profile.as_deref().unwrap_or("default");
                if can_launch_gui_window(json_mode) {
                    let form_req = FormRequest {
                        mode: FormMode::HardwareOnly,
                        lang,
                        profile_name: pname.to_string(),
                        current_profile: None,
                        missing_hardware_fields: missing.missing_fields.clone(),
                        missing_prerequisites: vec![],
                        context_label: None,
                    };
                    match run_gui_form(form_req) {
                        Ok((_, Some(h))) => h,
                        Ok((_, None)) => {
                            return err_for_lang(
                                "HARDWARE_SETUP_ABORTED",
                                "hardware profile not selected in form",
                                3,
                                lang,
                                json_mode,
                            );
                        }
                        Err(e) => {
                            return err_for_lang("HARDWARE_SETUP_ABORTED", &e, 3, lang, json_mode);
                        }
                    }
                } else if !json_mode
                    && std::io::stdin().is_terminal()
                    && std::io::stderr().is_terminal()
                {
                    match run_interactive_hardware_wizard(pname, lang) {
                        Ok(h) => h,
                        Err(e) => {
                            return err_for_lang("HARDWARE_SETUP_ABORTED", &e, 3, lang, json_mode);
                        }
                    }
                } else if json_mode {
                    return ExecOutput::ok_json(&missing_hardware_to_json(&missing, lang), 3);
                } else {
                    let color = stderr_allows_color();
                    return ExecOutput {
                        exit_code: 3,
                        stdout: String::new(),
                        stderr: format!(
                            "{}\n",
                            format_missing_hardware_text(&missing, lang, color)
                        ),
                    };
                }
            }
            Err(e) => return err_for_lang("INVALID_ARGUMENT", &e, 1, lang, json_mode),
        }
    };

    let default_title = args
        .manifest
        .as_ref()
        .and_then(|p| p.file_stem())
        .map(|s| s.to_string_lossy().into_owned())
        .or_else(|| {
            args.inputs
                .first()
                .and_then(|p| p.file_stem())
                .map(|s| s.to_string_lossy().trim_end_matches(".bambu").to_string())
        })
        .or_else(|| {
            args.output
                .as_ref()
                .and_then(|p| p.file_stem())
                .map(|s| s.to_string_lossy().trim_end_matches(".bambu").to_string())
        })
        .unwrap_or_else(|| "m3f-build".into());

    let mut opts = BuildOptions::for_hardware(hw);
    opts.material = args.material.clone();
    opts.stock_key = args.stock_key.clone();
    if args.bed_type_explicit {
        opts.bed_type = args.bed_type.clone();
    }
    if args.nozzle_explicit {
        opts.nozzle_diameter_mm = args.nozzle_diameter_mm;
        if !args.layer_height_explicit {
            opts.layer_height_mm = ((args.nozzle_diameter_mm * 0.50) * 100.0).round() / 100.0;
        }
    }
    if args.layer_height_explicit {
        opts.layer_height_mm = args.layer_height_mm;
    }
    opts.wall_loops = args.wall_loops;
    opts.infill_pct = args.infill_pct;
    opts.infill_pattern = args.infill_pattern.clone();
    opts.project_tag = args.project_tag.clone();
    opts.title = args.title.clone().unwrap_or(default_title);
    if args.plate_size_explicit {
        opts.bed_width_mm = args.bed_width_mm;
        opts.bed_depth_mm = args.bed_depth_mm;
    }
    opts.step_tolerance_mm = args.step_tolerance_mm;
    opts.auto_brim = args.auto_brim;
    opts.auto_support = args.auto_support;
    opts.force_support = args.force_support;
    opts.verify_interop = args.verify_interop;
    opts.offline = args.offline;

    let rep = match build_3mf_from_files(
        &args.inputs,
        args.manifest.as_deref(),
        args.output.as_deref(),
        args.template.as_deref(),
        opts,
        args.dry_run,
    ) {
        Ok(r) => r,
        Err(e) => {
            let (ec, exit) = classify_err_code(&e);
            return err_for_lang(ec, &e, exit, lang, json_mode);
        }
    };

    if json_mode {
        let mut val = serde_json::to_value(&rep).unwrap_or_else(|_| json!({}));
        if let Some(m) = val.as_object_mut() {
            m.insert("ok".into(), json!(true));
        }
        return ok_json_for_lang(val, 0, lang);
    }

    let color = stdout_allows_color();
    let elapsed_ms = t0.elapsed().as_millis();
    let title = if rep.dry_run {
        lang.pick(
            "3MF 几何分析与工艺方案 (预览)",
            "3MF Geometry & Process Plan (Dry Run)",
        )
    } else {
        lang.pick("3MF 工程生成完成", "3MF Project Built")
    };
    let right_plain = format!(
        "{} · {elapsed_ms} ms",
        if rep.dry_run { "PLAN" } else { "READY" }
    );
    let right_styled = format!(
        "{} {}",
        paint(
            if rep.dry_run {
                lang.pick("预览方案", "DRY RUN")
            } else {
                lang.pick("✓ 已自检", "✓ VERIFIED")
            },
            if rep.dry_run { "36" } else { "1;32" },
            color
        ),
        paint(&format!("· {elapsed_ms} ms"), "2", color)
    );
    let mut lines = header_lines(title, &right_plain, Some(&right_styled), color, lang);
    let lw = if matches!(lang, Lang::Zh) { 10 } else { 12 };

    if !rep.dry_run {
        lines.push(kv_line(
            lang.pick("输出文件", "Output"),
            &sanitize_cli_text(&rep.output_path),
            lw,
            color,
        ));
        let ratio = (rep.uncompressed_bytes as f64) / (MAX_3MF_UNCOMPRESSED_BYTES_DEFAULT as f64);
        let bar = gauge_bar(ratio, 10, color);
        lines.push(kv_line(
            lang.pick("归档体积", "Archive Size"),
            &format!(
                "{bar} {} {} · SHA {}",
                format_bytes_human(rep.compressed_bytes as u64),
                paint(
                    &format!(
                        "({} {})",
                        lang.pick("解压", "uncompressed"),
                        format_bytes_human(rep.uncompressed_bytes)
                    ),
                    "2",
                    color
                ),
                &rep.archive_sha256[..rep.archive_sha256.len().min(12)]
            ),
            lw,
            color,
        ));
    }

    let f = &rep.filament;
    let p = &rep.process;
    let hw = &rep.hardware;
    let is_zh = matches!(lang, Lang::Zh);
    let bed_label = hw.plate.display_name(is_zh);
    let infill_label = crate::cli::solve_ui::loc_infill_pattern(&p.sparse_infill_pattern, lang);
    lines.push(kv_line(
        lang.pick("硬件配置", "Hardware"),
        &format!(
            "{} · {} ({:.2} mm) · {} ({})",
            paint(&hw.printer.model, "1", color),
            hw.hotend.material.display_name(is_zh),
            hw.hotend.diameter_mm,
            bed_label,
            hw.source
        ),
        lw,
        color,
    ));
    lines.push(kv_line(
        lang.pick("耗材与热床", "Filament"),
        &format!(
            "{} ({}) · {:.0}°C / {:.0}°C · {} · {} {:.1} mm³/s",
            paint(&f.preset_name, "1", color),
            f.material_type,
            f.nozzle_temp_c,
            f.bed_temp_c,
            bed_label,
            lang.pick("最大流量", "max flow"),
            f.max_volumetric_speed_mm3s
        ),
        lw,
        color,
    ));
    lines.push(kv_line(
        lang.pick("最优工艺", "Process"),
        &format!(
            "{} · {:.2} mm · {} {} · {}% {} · {} {:.0}/{:.0} mm/s · {} {:.3}",
            paint(&p.preset_name, "36", color),
            p.layer_height_mm,
            p.wall_loops,
            lang.pick("壁", "walls"),
            p.sparse_infill_density_pct,
            infill_label,
            lang.pick("外/内墙", "wall"),
            p.outer_wall_speed_mm_s,
            p.inner_wall_speed_mm_s,
            lang.pick("首层流量", "ILF"),
            p.initial_layer_flow_ratio
        ),
        lw,
        color,
    ));
    let af = &rep.airflow;
    let mode_lbl = match lang {
        Lang::Zh => af.airduct_mode.label_zh(),
        Lang::En => af.airduct_mode.label_en(),
    };
    let right_lbl = match (af.right_fan_role.as_str(), lang) {
        ("internal_filtration", Lang::Zh) => format!("右(过滤) {:.0}%", af.right_fan_pct),
        ("internal_filtration", Lang::En) => format!("right(filter) {:.0}%", af.right_fan_pct),
        ("cooling_intake", Lang::Zh) => format!("右(冷却) {:.0}%", af.right_fan_pct),
        ("cooling_intake", Lang::En) => format!("right(cool) {:.0}%", af.right_fan_pct),
        ("side_aux", Lang::Zh) => format!("侧吹 {:.0}%", af.right_fan_pct),
        ("side_aux", Lang::En) => format!("side-aux {:.0}%", af.right_fan_pct),
        (_, Lang::Zh) => "右(无)".into(),
        (_, Lang::En) => "right(off)".into(),
    };
    let left_lbl = if af.left_aux_fan_pct > 0.0 {
        format!(
            "{} {:.0}%",
            lang.pick("左(辅助)", "left(aux)"),
            af.left_aux_fan_pct
        )
    } else {
        lang.pick("左(辅助) 关闭", "left(aux) off").into()
    };
    lines.push(kv_line(
        lang.pick("风道与风扇", "Airflow"),
        &format!(
            "{mode_lbl} · {} {:.0}~{:.0}% · {right_lbl} · {left_lbl} · {} {:.0}% · vitrif {}°C / ch {}°C",
            lang.pick("部件", "part"),
            f.fan_min_pct,
            f.fan_max_pct,
            lang.pick("外排", "exhaust"),
            f.exhaust_fan_pct,
            f.temperature_vitrification_c,
            f.chamber_temperature_target_c
        ),
        lw,
        color,
    ));
    lines.push(kv_line(
        lang.pick("排盘与支撑", "Layout"),
        &format!(
            "{} {} · {} {} · {} {} · {}: {} · {}: {}",
            rep.plate_count,
            lang.pick("盘", "plates"),
            rep.part_count,
            lang.pick("件", "parts"),
            rep.total_triangles,
            lang.pick("三角面", "tris"),
            lang.pick("支撑", "support"),
            if p.enable_support {
                lang.pick("开启", "on")
            } else {
                lang.pick("关闭", "off")
            },
            lang.pick("废料塔", "prime tower"),
            if p.enable_prime_tower {
                lang.pick("开启", "on")
            } else {
                lang.pick("零废料", "off")
            }
        ),
        lw,
        color,
    ));

    lines.push(String::new());
    lines.push(section_heading(
        lang.pick("零件几何与风险分析", "Part Geometry & Risk Analysis"),
        color,
    ));
    for part in &rep.parts {
        let icon_ok = part.is_manifold_oriented && part.is_valid_mesh;
        let dims_str = format!(
            "P{} {:.1}×{:.1}×{:.1}mm",
            part.plate_id, part.dims_mm[0], part.dims_mm[1], part.dims_mm[2]
        );
        let line_text = format!(
            "{}  {}  {}  {}",
            paint(&pad_end_display(&part.name, 22), "1", color),
            paint(&pad_end_display(&dims_str, 20), "36", color),
            paint(
                &match lang {
                    Lang::Zh => format!(
                        "抗翘曲 {:.1}× · 抗倾倒 {:.1}× · 陡悬垂 {:.1}%",
                        part.warping_sf, part.tipping_sf, part.overhang.overhang_60_pct
                    ),
                    Lang::En => format!(
                        "warp {:.1}x · tip {:.1}x · overhang>60° {:.1}%",
                        part.warping_sf, part.tipping_sf, part.overhang.overhang_60_pct
                    ),
                },
                "2",
                color
            ),
            if part.recommended_brim != "no_brim" {
                paint(
                    &match lang {
                        Lang::Zh => format!("外裙边 {:.0}mm", part.recommended_brim_width_mm),
                        Lang::En => format!("+{:.0}mm brim", part.recommended_brim_width_mm),
                    },
                    "33",
                    color,
                )
            } else {
                paint(lang.pick("无裙边", "no brim"), "2", color)
            }
        );
        if icon_ok {
            lines.push(ok_line(&line_text, color));
        } else {
            lines.push(warn_line(&line_text, color));
        }
    }

    for w in &rep.warnings {
        lines.push(warn_line(&sanitize_cli_text(w), color));
    }
    if rep.interop_verified
        && rep.interop_passed
        && rep.static_audit_verified
        && rep.static_audit_passed
    {
        lines.push(String::new());
        lines.push(ok_note_line(
            lang.pick(
                "已通过双端 3MF 1.3 互通、水密流形与全套打印物理工艺自检",
                "Self-verified: 3MF Core 1.3 interop, watertight manifold, and full FDM process audit passed",
            ),
            color,
        ));
    } else if rep.interop_verified && rep.interop_passed {
        lines.push(String::new());
        lines.push(ok_note_line(
            lang.pick(
                "已通过 Shapr3D 与 Bambu Studio 双端 3MF 1.3 互通与流形自检",
                "Self-verified against strict 3MF Core 1.3 + Shapr3D/Bambu interop & manifold rules",
            ),
            color,
        ));
    }
    lines.push(String::new());
    ExecOutput::ok_text(lines.join("\n"))
}

fn run_record(args: &RecordArgs, lang: Lang, json_mode: bool) -> ExecOutput {
    let ctx_path = if let Some(ref c) = args.context {
        c.clone()
    } else if let Some(ref f) = args.file {
        resolve_default_context_path(f, None)
    } else {
        return ExecOutput::err(
            "INVALID_ARGUMENT",
            lang.pick("缺少 --context 或 --file", "missing --context or --file"),
            1,
            json_mode,
        );
    };

    let custom_mat = args.custom_key.as_ref().map(|ck| {
        let mut m = serde_json::Map::new();
        m.insert("key".into(), json!(ck));
        if let Some(ref bf) = args.custom_base_family {
            m.insert("base_family".into(), json!(bf));
        }
        match (args.custom_temp_min, args.custom_temp_max) {
            (Some(lo), Some(hi)) => {
                m.insert("temp_window_c".into(), json!([lo.min(hi), lo.max(hi)]));
            }
            (Some(lo), None) => {
                m.insert("temp_window_c".into(), json!([lo, lo + 30.0]));
            }
            (None, Some(hi)) => {
                m.insert("temp_window_c".into(), json!([(hi - 30.0).max(150.0), hi]));
            }
            (None, None) => {}
        }
        if let Some(v) = args.custom_hdt {
            m.insert("hdt_045mpa_c".into(), json!(v));
        }
        if let Some(v) = args.custom_max_mvs.or(args.cal_mvs_mm3s) {
            m.insert("mvs_04mm".into(), json!(v));
        }
        if let Some(fib) = args.custom_is_fiber_filled {
            m.insert("is_fiber_filled".into(), json!(fib));
        }
        m
    });

    let req = LedgerUpdateRequest {
        dry_key: args.dry_key.clone(),
        dry_date: args.dry_date.clone(),
        dry_temp_c: args.dry_temp_c,
        dry_hours: args.dry_hours,
        sealed_container: args.sealed_container,
        cal_key: args.cal_key.clone(),
        cal_material_type: args.cal_material_type.clone(),
        cal_flow_ratio: args.cal_flow_ratio,
        cal_pa_k: args.cal_pa_k,
        cal_temp_c: args.cal_temp_c,
        cal_mvs_mm3s: args.cal_mvs_mm3s,
        cal_verified_physical: args.cal_verified_physical,
        enclosure_state: args.enclosure_state.clone(),
        active_build_plate: args.build_plate.clone(),
        print_intent: args.print_intent.clone(),
        tpu_external_spool: if args.tpu_external_spool {
            Some(true)
        } else {
            None
        },
        nozzle_hrc: args.nozzle_hrc,
        custom_material: custom_mat,
        today: args.today,
    };

    match update_print_context_ledger(&ctx_path, &req) {
        Ok(saved_path) => {
            if json_mode {
                ExecOutput::ok_json(
                    &json!({
                        "ok": true,
                        "context_path": saved_path.display().to_string(),
                    }),
                    0,
                )
            } else {
                let color = stdout_allows_color();
                let mut lines = header_lines(
                    lang.pick("打印前置账本已更新", "Readiness Ledger Updated"),
                    lang.pick("已保存", "SAVED"),
                    Some(&paint(lang.pick("✓ 已保存", "✓ SAVED"), "1;32", color)),
                    color,
                    lang,
                );
                lines.push(ok_line(
                    &match lang {
                        Lang::En => format!("Updated ledger: {}", saved_path.display()),
                        Lang::Zh => format!("已原子写入账本: {}", saved_path.display()),
                    },
                    color,
                ));
                lines.push(String::new());
                ExecOutput::ok_text(lines.join("\n"))
            }
        }
        Err(e) => err_for_lang("RECORD_ERROR", &e, 1, lang, json_mode),
    }
}

fn run_solve(args: &SolveArgs, lang: Lang, json_mode: bool) -> ExecOutput {
    let mut args = args.clone();
    // Apply hardware profile automatically when configured or explicitly passed!
    let hw_req = HardwareResolveRequest {
        printer: args.printer.as_deref(),
        hotend: args.hotend.as_deref(),
        plate: args.plate.as_deref(),
        nozzle_diameter_mm: args.nozzle_explicit.then_some(args.nozzle_diameter_mm),
        enclosure_state: args
            .enclosure_explicit
            .then_some(args.enclosure_state.as_str()),
        left_aux_fan_installed: args.left_aux_fan,
        external_exhaust_kit: args.exhaust_kit,
        ventobox_replaces_left_aux: args.ventobox_replaces_left_aux,
        profile_name: args.profile.as_deref(),
        context_path: args.context.as_deref(),
        project_hint_dir: None,
    };
    let resolved_hw = match resolve_hardware_profile(&hw_req) {
        Ok(HardwareResolution::Resolved(h)) => {
            if !args.bed_type_explicit {
                args.bed_type = h.plate.physics_plate_id.clone();
            }
            if !args.nozzle_explicit {
                args.nozzle_diameter_mm = h.hotend.diameter_mm;
            }
            if !args.enclosure_explicit {
                args.enclosure_state = h.enclosure_state.clone();
            }
            Some(*h)
        }
        Ok(HardwareResolution::NeedsSetup(_)) => None,
        Err(e) => return err_for_lang("INVALID_ARGUMENT", &e, 1, lang, json_mode),
    };
    let kinematics_str = resolved_hw
        .as_ref()
        .map(|h| h.printer.kinematics.as_physics_str())
        .unwrap_or("corexy");
    let max_accel_cap = resolved_hw
        .as_ref()
        .map(|h| h.printer.max_accel_mm_s2)
        .unwrap_or(20_000.0);

    let amb = if args.offline || args.solver != "ambient" {
        AmbientEnvironment::nominal()
    } else {
        fetch_or_resolve_ambient_environment(None, false, None, None)
    };

    let norm_solver = args.solver.replace('_', "-");
    let result: Result<Value, String> = match norm_solver.as_str() {
        "ilf" | "initial-layer-flow" => {
            let mut p = InitialLayerFlowParams::defaults_for(&args.material, &args.bed_type);
            p.nozzle_diameter_mm = args.nozzle_diameter_mm;
            if let Some(lw) = args.line_width_mm {
                p.initial_layer_line_width_mm = lw;
            }
            p.initial_layer_height_mm = args.layer_height_mm;
            p.nozzle_temp_c = args.nozzle_temp_c;
            if let Some(fl) = args.flow_ratio {
                p.filament_flow_ratio = Some(fl);
            }
            p.ambient = Some(&amb);
            solve_initial_layer_flow(&p)
                .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string()))
        }
        "bottom-fusion" | "bottom" => {
            let mut p = BottomFusionParams::defaults_for(&args.material, &args.bed_type);
            p.nozzle_diameter_mm = args.nozzle_diameter_mm;
            p.initial_layer_height_mm = args.layer_height_mm;
            if let Some(lw) = args.line_width_mm {
                p.initial_layer_line_width_mm = lw.max(args.layer_height_mm + 0.1);
            }
            p.initial_layer_speed_mm_s = args.speed_mm_s.clamp(15.0, 50.0);
            p.initial_layer_infill_speed_mm_s = (args.speed_mm_s * 1.15).clamp(25.0, 60.0);
            if let Some(fl) = args.flow_ratio {
                p.filament_flow_ratio = Some(fl);
            }
            p.ambient = Some(&amb);
            solve_bottom_fusion_budget(&p)
                .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string()))
        }
        "vlh-smooth" | "smooth-vlh" => (|| -> Result<Value, String> {
            let z_max = args.height_mm.max(4.0);
            let mut p =
                VlhSmoothingParams::defaults_for(&args.material, args.nozzle_diameter_mm, z_max);
            p.bed_type = &args.bed_type;
            p.base_layer_height_mm = args.layer_height_mm;
            p.initial_layer_height_mm = args.layer_height_mm;
            p.base_outer_wall_speed_mm_s = if args.speed_mm_s >= 30.0 {
                args.speed_mm_s
            } else {
                45.0
            };
            p.max_volumetric_speed_mm3s = args.max_volumetric_speed_mm3s;
            p.base_inner_wall_speed_mm_s = args.base_iw_speed_mm_s;
            p.base_solid_infill_speed_mm_s = args.base_sol_speed_mm_s;
            p.base_sparse_infill_speed_mm_s = args.base_sp_speed_mm_s;
            p.base_gap_infill_speed_mm_s = args.base_gap_speed_mm_s;
            if let Some(iw_w) = args.base_iw_width_mm {
                p.base_inner_wall_width_mm = iw_w;
            }
            if let Some(lw) = args.line_width_mm {
                p.base_outer_wall_width_mm = lw;
            }
            if let Some(st) = args.base_scarf_steps {
                p.base_scarf_steps = st;
            }
            if let Some(sl) = args.scarf_length_mm {
                p.scarf_min_length_mm = sl;
            }
            if let Some(ref spec) = args.bands_spec {
                for item in spec.split(',') {
                    let t = item.trim();
                    if t.is_empty() {
                        continue;
                    }
                    let cols: Vec<&str> = t.split(':').collect();
                    if cols.len() < 3 {
                        return Err(format!(
                            "invalid --bands entry {t:?}; expected min_z:max_z:layer_h[:locked]"
                        ));
                    }
                    let min_z: f64 = cols[0]
                        .trim()
                        .parse()
                        .map_err(|_| format!("invalid min_z in --bands: {}", cols[0]))?;
                    let max_z: f64 = cols[1]
                        .trim()
                        .parse()
                        .map_err(|_| format!("invalid max_z in --bands: {}", cols[1]))?;
                    let lh_t: f64 = cols[2]
                        .trim()
                        .parse()
                        .map_err(|_| format!("invalid layer_h in --bands: {}", cols[2]))?;
                    let locked = cols.get(3).is_some_and(|f| {
                        matches!(
                            f.trim().to_ascii_lowercase().as_str(),
                            "1" | "true" | "locked" | "lock"
                        )
                    });
                    p.bands.push(VlhTargetBand {
                        min_z_mm: min_z,
                        max_z_mm: max_z,
                        target_layer_height_mm: lh_t,
                        locked,
                        label: "cli_band".into(),
                    });
                }
            } else {
                let fine_h = (args.layer_height_mm * 0.60).clamp(0.10, args.layer_height_mm - 0.04);
                p.bands.push(VlhTargetBand {
                    min_z_mm: (z_max * 0.20).max(0.60),
                    max_z_mm: (z_max * 0.75).max(2.0),
                    target_layer_height_mm: (fine_h * 100.0).round() / 100.0,
                    locked: false,
                    label: "default_fine_band".into(),
                });
            }
            let rep = solve_vlh_smooth_curve(&p)?;
            serde_json::to_value(rep).map_err(|e| e.to_string())
        })(),
        "vlh-adaptive" | "adaptive-vlh" => (|| -> Result<Value, String> {
            let input_path = args
                .input_path
                .as_deref()
                .ok_or_else(|| "vlh-adaptive 必须指定 --input <mesh.step|stl|3mf>".to_string())?;
            let meshes =
                crate::builder::stl::load_meshes_from_file_with_tolerance(input_path, 0.02)?;
            let mesh = meshes
                .into_iter()
                .next()
                .map(|(_, m)| m)
                .ok_or_else(|| format!("文件 {input_path:?} 未包含任何可用三角网格"))?;
            let emit_mode = VlhEmitMode::parse_cli(&args.vlh_emit_mode).ok_or_else(|| {
                format!(
                    "非法 --emit-mode={:?}, 期望 coupled-lcr 或 hybrid",
                    args.vlh_emit_mode
                )
            })?;
            let mut p = VlhAdaptiveParams::defaults_for(&args.material, args.nozzle_diameter_mm);
            p.bed_type = &args.bed_type;
            p.base_layer_height_mm = args.layer_height_mm;
            p.initial_layer_height_mm = args.layer_height_mm;
            p.detail_speed_quality = args.vlh_quality;
            p.smooth_radius_mm = args.vlh_smooth_radius_mm;
            p.keep_min = args.vlh_keep_min;
            p.emit_mode = emit_mode;
            p.base_outer_wall_speed_mm_s = if args.speed_mm_s >= 30.0 {
                args.speed_mm_s
            } else {
                40.0
            };
            p.max_volumetric_speed_mm3s = args.max_volumetric_speed_mm3s;
            p.base_inner_wall_speed_mm_s = args.base_iw_speed_mm_s;
            p.base_solid_infill_speed_mm_s = args.base_sol_speed_mm_s;
            p.base_sparse_infill_speed_mm_s = args.base_sp_speed_mm_s;
            p.base_gap_infill_speed_mm_s = args.base_gap_speed_mm_s;
            if let Some(iw_w) = args.base_iw_width_mm {
                p.base_inner_wall_width_mm = iw_w;
            }
            if let Some(lw) = args.line_width_mm {
                p.base_outer_wall_width_mm = lw;
            }
            if let Some(st) = args.base_scarf_steps {
                p.base_scarf_steps = st;
            }
            if let Some(sl) = args.scarf_length_mm {
                p.scarf_min_length_mm = sl;
            }
            p.wall_loops = Some(args.wall_loops);
            if let Some(ref spec) = args.bands_spec {
                for item in spec.split(',') {
                    let t = item.trim();
                    if t.is_empty() {
                        continue;
                    }
                    let cols: Vec<&str> = t.split(':').collect();
                    if cols.len() < 3 {
                        return Err(format!(
                            "invalid --bands entry {t:?}; expected min_z:max_z:layer_h[:locked]"
                        ));
                    }
                    let min_z: f64 = cols[0]
                        .trim()
                        .parse()
                        .map_err(|_| format!("invalid min_z in --bands: {}", cols[0]))?;
                    let max_z: f64 = cols[1]
                        .trim()
                        .parse()
                        .map_err(|_| format!("invalid max_z in --bands: {}", cols[1]))?;
                    let lh_t: f64 = cols[2]
                        .trim()
                        .parse()
                        .map_err(|_| format!("invalid layer_h in --bands: {}", cols[2]))?;
                    let locked = cols.get(3).is_some_and(|f| {
                        matches!(
                            f.trim().to_ascii_lowercase().as_str(),
                            "1" | "true" | "locked" | "lock"
                        )
                    });
                    p.locked_bands.push(VlhTargetBand {
                        min_z_mm: min_z,
                        max_z_mm: max_z,
                        target_layer_height_mm: lh_t,
                        locked,
                        label: "cli_locked_band".into(),
                    });
                }
            }
            let rep = solve_vlh_adaptive_for_mesh(&mesh, &p)?;
            serde_json::to_value(rep).map_err(|e| e.to_string())
        })(),
        "bridge" => {
            let eff_flow = args.flow_ratio.unwrap_or_else(|| {
                crate::physics::materials::lookup_benchmark_defaults(&args.material)
                    .map(|b| b.flow_ratio)
                    .or_else(|| {
                        InitialLayerFlowParams::defaults_for(&args.material, &args.bed_type)
                            .filament_flow_ratio
                    })
                    .unwrap_or(0.95)
            });
            solve_bridge_physics(
                &args.material,
                args.nozzle_diameter_mm,
                args.layer_height_mm,
                0.33,
                None,
                eff_flow,
                FlowRatioMode::Calibrated,
                args.nozzle_temp_c,
                None,
                Some(&amb),
            )
            .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string()))
        }
        "vlh-safe-speed" | "vlh" => (|| -> Result<Value, String> {
            let eval_h = if args.heights_mm.is_some() {
                args.heights_mm
                    .as_ref()
                    .and_then(|hs| hs.iter().copied().reduce(f64::min))
                    .unwrap_or(0.12)
            } else if (args.layer_height_mm - 0.20).abs() > 1e-6 {
                args.layer_height_mm
            } else {
                0.12
            };
            let heights = args.heights_mm.clone().unwrap_or_else(|| {
                if (eval_h - 0.20).abs() > 1e-6 {
                    vec![0.20, eval_h]
                } else {
                    vec![0.20, 0.12]
                }
            });
            let eff_lw = args.line_width_mm.unwrap_or(0.45);
            let stack = solve_multi_vlh_stack_plan(
                &args.material,
                &heights,
                args.nozzle_diameter_mm,
                &args.bed_type,
                None,
                eff_lw,
                0.45,
                0.45,
                0.45,
                1.35,
                1.45,
                0.20,
                Some(&amb),
            )?;
            let h_min_safe =
                calc_vlh_min_safe_layer_height_mm(&args.material, args.nozzle_diameter_mm)?;
            let sqz_ow = calc_vlh_squeeze_speed_cap(
                &args.material,
                eval_h,
                args.nozzle_diameter_mm,
                "outer_wall",
            )?;
            let sqz_iw = calc_vlh_squeeze_speed_cap(
                &args.material,
                eval_h,
                args.nozzle_diameter_mm,
                "inner_wall",
            )?;
            let sqz_sol = calc_vlh_squeeze_speed_cap(
                &args.material,
                eval_h,
                args.nozzle_diameter_mm,
                "internal_solid",
            )?;
            let sqz_sp = calc_vlh_squeeze_speed_cap(
                &args.material,
                eval_h,
                args.nozzle_diameter_mm,
                "sparse_infill",
            )?;
            let nom_w = ((args.nozzle_diameter_mm * 1.125) * 1000.0).round() / 1000.0;
            let thin_w = calc_vlh_thin_layer_widths(
                &args.material,
                eval_h,
                args.nozzle_diameter_mm,
                eff_lw,
                nom_w,
                nom_w,
                nom_w,
            )?;
            let scarf_ov =
                calc_vlh_scarf_clearance_override(&args.material, eval_h, args.nozzle_diameter_mm)?;
            let dwell_rec_v = calc_post_bridge_dwell_recovery_speed(
                &args.material,
                args.layer_height_mm,
                args.nozzle_diameter_mm,
                0.36,
            )?;
            Ok(json!({
                "material_id": args.material,
                "nozzle_diameter_mm": args.nozzle_diameter_mm,
                "evaluated_thin_height_mm": eval_h,
                "min_safe_layer_height_mm": h_min_safe,
                "squeeze_speed_caps_mm_s": {
                    "outer_wall": sqz_ow,
                    "inner_wall": sqz_iw,
                    "internal_solid": sqz_sol,
                    "sparse_infill": sqz_sp,
                },
                "thin_layer_widths_mm": thin_w,
                "scarf_clearance_override": scarf_ov.map(|(iw, sh)| json!({
                    "seam_slope_inner_walls": iw,
                    "seam_slope_start_height": sh,
                })),
                "post_bridge_dwell_recovery_speed_mm_s": dwell_rec_v,
                "multi_vlh_stack_plan": stack,
            }))
        })(),
        "speed" | "safe-speed" => {
            let mut p = SafeSpeedParams::defaults_for(&args.material);
            p.nozzle_diameter_mm = args.nozzle_diameter_mm;
            p.layer_height_mm = args.layer_height_mm;
            if let Some(lw) = args.line_width_mm {
                p.outer_wall_line_width_mm = lw;
            }
            p.bed_type = &args.bed_type;
            p.machine_kinematics = kinematics_str;
            if let Some(ref hw) = resolved_hw {
                let bore_scale = (hw.hotend.diameter_mm / 0.40).powi(2);
                if let Ok(spec) =
                    crate::physics::mechanics_speed::get_safe_speed_material_spec(&args.material)
                {
                    let mat_cap = spec.mvs_mm3s * bore_scale;
                    p.max_volumetric_speed_mm3s =
                        Some(mat_cap.min(hw.hotend.max_volumetric_flow_mm3s).max(1.5));
                }
            }
            p.ambient = Some(&amb);
            solve_safe_speed_budget(&p)
                .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string()))
        }
        "scarf" | "scarf-seam" => derive_scarf_physics_closed_form(
            &args.material,
            args.layer_height_mm,
            None,
            args.line_width_mm.unwrap_or(0.45),
            20.0,
            args.nozzle_diameter_mm,
            args.nozzle_temp_c,
            args.speed_mm_s,
            args.flow_ratio,
            false,
        )
        .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string())),
        "warping" => solve_warping_risk_budget(
            &args.material,
            &args.bed_type,
            args.span_mm,
            args.height_mm,
            3.0,
            args.wall_loops,
            args.infill_density,
            args.aux_fan_pct,
            100.0,
            args.bed_temp_c,
            args.bed_temp_c,
            "no_brim",
            0.0,
            0.10,
            Some(&amb),
        )
        .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string())),
        "tipping" => {
            let bed_area = (args.span_mm * args.span_mm * 0.5).max(10.0);
            solve_tipping_stability_margin(
                args.height_mm,
                bed_area,
                &args.material,
                &args.bed_type,
                Some(args.span_mm * 0.5),
                None,
                None,
                0.0,
                0.35,
                200.0,
                5000.0_f64.min(max_accel_cap),
                0.4,
                kinematics_str,
                "no_brim",
                0.0,
                0.10,
                1.5,
            )
            .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string()))
        }
        "overhang" | "overhang-cooling" => solve_overhang_cooling_coupling(
            &args.material,
            args.angle_deg,
            args.layer_height_mm,
            args.line_width_mm.unwrap_or(0.45),
            args.speed_mm_s,
            45.0,
            args.nozzle_diameter_mm,
            args.nozzle_temp_c,
            args.fan_max_pct,
            args.fan_min_pct,
            Some(&amb),
        )
        .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string())),
        "adhesion" | "interlayer-adhesion" => {
            let mut p = InterlayerAdhesionWindowParams::default_for(&args.material);
            p.nozzle_temp_c = args.nozzle_temp_c;
            p.bed_temp_c = args.bed_temp_c;
            p.bed_type = &args.bed_type;
            if let Some(lw) = args.line_width_mm {
                p.line_width_mm = lw;
            }
            p.layer_height_mm = args.layer_height_mm;
            p.nozzle_diameter_mm = args.nozzle_diameter_mm;
            p.fan_min_pct = args.fan_min_pct;
            p.fan_max_pct = args.fan_max_pct;
            p.aux_fan_pct = args.aux_fan_pct;
            p.wall_loops = args.wall_loops;
            p.infill_pattern = &args.infill_pattern;
            p.infill_density = args.infill_density;
            p.span_length_mm = args.span_mm;
            p.z_height_mm = args.height_mm;
            p.ambient = Some(&amb);
            solve_interlayer_adhesion_window(&p)
                .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string()))
        }
        "delamination" => {
            let eff_lw = args.line_width_mm.unwrap_or(0.45);
            let mut p = InterlayerAdhesionWindowParams::default_for(&args.material);
            p.nozzle_temp_c = args.nozzle_temp_c;
            p.bed_temp_c = args.bed_temp_c;
            p.bed_type = &args.bed_type;
            if let Some(lw) = args.line_width_mm {
                p.line_width_mm = lw;
            }
            p.layer_height_mm = args.layer_height_mm;
            p.nozzle_diameter_mm = args.nozzle_diameter_mm;
            p.fan_min_pct = args.fan_min_pct;
            p.fan_max_pct = args.fan_max_pct;
            p.aux_fan_pct = args.aux_fan_pct;
            p.wall_loops = args.wall_loops;
            p.infill_pattern = &args.infill_pattern;
            p.infill_density = args.infill_density;
            p.span_length_mm = args.span_mm;
            p.z_height_mm = args.height_mm;
            p.ambient = Some(&amb);
            solve_interlayer_adhesion_window(&p).and_then(|r| {
                let wall_t = (args.wall_loops.max(1) as f64) * eff_lw.max(0.2);
                let inv = solve_delamination_geometry_inverse(
                    r.sf_dlm.max(1e-3),
                    r.min_dlm_sf.max(1.0),
                    wall_t,
                    0.35,
                    0.0,
                    3.0,
                    args.span_mm.max(1.0),
                    (args.span_mm * 0.5).max(1.0),
                    1.0,
                    eff_lw.max(0.2),
                    "step_fillet_r_mm",
                    "span_length_mm",
                )?;
                Ok(json!({
                    "adhesion_window": r,
                    "sf_dlm": r.sf_dlm,
                    "min_dlm_sf": r.min_dlm_sf,
                    "delamination_geometry_inverse": inv,
                }))
            })
        }
        "buildup" | "anti-buildup" => solve_anti_buildup_process_budget(
            &args.material,
            args.nozzle_diameter_mm,
            args.layer_height_mm,
            None,
            args.wall_loops,
            args.flow_ratio,
            0.65,
            None,
            &args.bed_type,
            Some(&amb),
        )
        .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string())),
        "chamber" => evaluate_chamber_thermal_gate(
            &args.material,
            args.bed_temp_c.unwrap_or(70.0),
            &args.enclosure_state,
            Some(&amb),
            Some(args.aux_fan_pct),
        )
        .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string())),
        "airflow" | "fans" | "airduct" => {
            let mut p =
                crate::physics::airflow::AirflowSolveParams::default_p2s_for(&args.material);
            p.bed_temp_c = args.bed_temp_c;
            p.nozzle_diameter_mm = args.nozzle_diameter_mm;
            p.layer_height_mm = args.layer_height_mm;
            p.footprint_diag_mm = args.span_mm;
            p.part_height_mm = args.height_mm;
            p.min_layer_time_s = args.min_layer_time_s;
            p.max_overhang_deg = args.angle_deg;
            p.has_long_bridge = args.has_long_bridge;
            p.part_min_x_mm = args.part_min_x_mm;
            p.right_airflow_occluded = args.right_occluded;
            p.enclosure_state = &args.enclosure_state;
            p.ambient = Some(&amb);
            if let Some(ref hw) = resolved_hw {
                p.bed_width_mm = hw.printer.build_volume_mm[0];
                p.max_chamber_temp_c = hw.printer.max_chamber_temp_c;
                p.airduct_architecture = hw.printer.airduct_architecture;
                p.has_right_filtration_mode = hw.printer.has_right_filtration_mode;
                p.has_aux_fan = hw.printer.has_aux_fan;
                p.supports_left_aux_fan = hw.printer.supports_left_aux_fan;
                p.left_aux_fan_installed = hw.left_aux_fan_installed;
                p.external_exhaust_installed = hw.external_exhaust_kit;
                p.ventobox_replaces_left_aux = hw.ventobox_replaces_left_aux;
            } else if let Some(ref pq) = args.printer
                && let Some(pspec) = find_printer(pq, &[])
            {
                p.bed_width_mm = pspec.build_volume_mm[0];
                p.max_chamber_temp_c = pspec.max_chamber_temp_c;
                p.airduct_architecture = pspec.airduct_architecture;
                p.has_right_filtration_mode = pspec.has_right_filtration_mode;
                p.has_aux_fan = pspec.has_aux_fan;
                p.supports_left_aux_fan = pspec.supports_left_aux_fan;
                p.left_aux_fan_installed = pspec.default_left_aux_fan_installed;
                p.external_exhaust_installed = pspec.default_external_exhaust_kit;
                p.ventobox_replaces_left_aux = false;
            }
            if let Some(v) = args.left_aux_fan {
                p.left_aux_fan_installed = v;
            }
            if let Some(v) = args.exhaust_kit {
                p.external_exhaust_installed = v;
            }
            if let Some(v) = args.ventobox_replaces_left_aux {
                p.ventobox_replaces_left_aux = v;
            }
            crate::physics::airflow::solve_airflow_control_plan(&p)
                .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string()))
        }
        "hdt" => match get_material_profile(&args.material) {
            Ok(mp) => {
                let key = mp.brand_key.as_deref().unwrap_or(&mp.material_id);
                evaluate_hdt_service_gate(key, args.service_temp_c, &args.intent, 10.0)
                    .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string()))
            }
            Err(e) => Err(e),
        },
        "ambient" => serde_json::to_value(&amb).map_err(|e| e.to_string()),
        other => {
            const KNOWN_SOLVERS: &[&str] = &[
                "initial-layer-flow",
                "ilf",
                "bottom-fusion",
                "bottom",
                "bridge",
                "vlh-safe-speed",
                "vlh",
                "vlh-smooth",
                "vlh-adaptive",
                "smooth-vlh",
                "overhang-cooling",
                "overhang",
                "interlayer-adhesion",
                "adhesion",
                "safe-speed",
                "speed",
                "scarf-seam",
                "scarf",
                "warping",
                "tipping",
                "delamination",
                "anti-buildup",
                "buildup",
                "chamber",
                "airflow",
                "fans",
                "airduct",
                "hdt",
                "ambient",
            ];
            let suggestion = suggest_closest(other, KNOWN_SOLVERS);
            let hint = match (lang, suggestion) {
                (Lang::Zh, Some(s)) => {
                    format!(
                        "你是不是想输入 `m3f solve {s}`? 运行 `m3f solve --help` 查看全部求解器"
                    )
                }
                (Lang::En, Some(s)) => {
                    format!("Did you mean `m3f solve {s}`? Run `m3f solve --help` for all solvers")
                }
                (Lang::Zh, None) => "运行 `m3f solve --help` 查看全部支持的物理求解器".into(),
                (Lang::En, None) => {
                    "Run `m3f solve --help` to list all supported physics solvers".into()
                }
            };
            return ExecOutput::err_with_hint(
                "INVALID_ARGUMENT",
                lang.pick(
                    &format!("未知求解器: {other}"),
                    &format!("unknown solver: {other}"),
                ),
                Some(&hint),
                1,
                json_mode,
            );
        }
    };

    match result {
        Ok(mut val) => {
            if json_mode {
                localize_json_for_lang(&mut val, lang);
                ExecOutput::ok_json(
                    &json!({
                        "ok": true,
                        "solver": args.solver,
                        "result": val,
                    }),
                    0,
                )
            } else {
                ExecOutput::ok_text(format_solve_card(&args.solver, &args.material, &val, lang))
            }
        }
        Err(e) => err_for_lang("SOLVER_ERROR", &e, 1, lang, json_mode),
    }
}

fn run_hardware_setup(profile: &str, use_tui: bool, lang: Lang, json_mode: bool) -> ExecOutput {
    if json_mode {
        return ExecOutput::err(
            "NON_INTERACTIVE",
            lang.pick(
                "交互向导不支持 --json; 请使用 `m3f hardware set --printer <id> --hotend <id> --plate <id> --json`",
                "Interactive setup is unavailable with --json; use `m3f hardware set --printer <id> --hotend <id> --plate <id> --json`",
            ),
            1,
            true,
        );
    }
    if !use_tui && can_launch_gui_window(json_mode) {
        let store_cur = load_hardware_store().ok();
        let current_profile = store_cur
            .as_ref()
            .and_then(|s| s.profiles.get(profile).cloned());
        let form_req = FormRequest {
            mode: FormMode::HardwareOnly,
            lang,
            profile_name: profile.to_string(),
            current_profile,
            missing_hardware_fields: vec![],
            missing_prerequisites: vec![],
            context_label: None,
        };
        return match run_gui_form(form_req) {
            Ok((_, Some(hw))) => {
                let color = stdout_allows_color();
                let mut lines = header_lines(
                    lang.pick("硬件配置已保存", "Hardware Profile Saved"),
                    &hw.printer.model,
                    Some(&paint(lang.pick("✓ 已保存", "✓ SAVED"), "1;32", color)),
                    color,
                    lang,
                );
                lines.push(format_hardware_summary(&hw, lang, color));
                lines.push(String::new());
                ExecOutput::ok_text(lines.join("\n"))
            }
            Ok((_, None)) => ExecOutput::ok_text(String::new()),
            Err(e) => err_for_lang("HARDWARE_SETUP_ERROR", &e, 1, lang, false),
        };
    }
    match run_interactive_hardware_wizard(profile, lang) {
        Ok(_) => ExecOutput::ok_text(String::new()),
        Err(e) => err_for_lang("HARDWARE_SETUP_ERROR", &e, 1, lang, false),
    }
}

fn run_hardware(args: &HardwareArgs, lang: Lang, json_mode: bool) -> ExecOutput {
    match &args.action {
        HardwareAction::Setup { profile, use_tui } => {
            run_hardware_setup(profile, *use_tui, lang, json_mode)
        }
        HardwareAction::List {
            printers,
            hotends,
            plates,
        } => {
            let store = match load_hardware_store() {
                Ok(s) => s,
                Err(e) => return err_for_lang("CONFIG_READ_ERROR", &e, 1, lang, json_mode),
            };
            let mut all_p = store.custom_printers;
            all_p.extend(builtin_printers());
            let mut all_h = store.custom_hotends;
            all_h.extend(builtin_hotends());
            let mut all_pl = store.custom_plates;
            all_pl.extend(builtin_plates());

            if json_mode {
                let mut obj = serde_json::Map::new();
                obj.insert("ok".into(), json!(true));
                if *printers {
                    obj.insert("printers".into(), json!(all_p));
                }
                if *hotends {
                    obj.insert("hotends".into(), json!(all_h));
                }
                if *plates {
                    obj.insert("plates".into(), json!(all_pl));
                }
                return ExecOutput::ok_json(&Value::Object(obj), 0);
            }
            let color = stdout_allows_color();
            let right = format!(
                "{} {} · {} {} · {} {}",
                all_p.len(),
                lang.pick("机型", "printers"),
                all_h.len(),
                lang.pick("热端", "hotends"),
                all_pl.len(),
                lang.pick("打印板", "plates")
            );
            let mut lines = header_lines(
                lang.pick("内置精确硬件参数库", "Verified Hardware Spec Catalog"),
                &right,
                None,
                color,
                lang,
            );
            if *printers {
                lines.push(section_heading(
                    lang.pick("打印机机型 (--printer)", "Printers (--printer)"),
                    color,
                ));
                for p in &all_p {
                    lines.push(format!(
                        "    {}  {}  ({:.0}×{:.0}×{:.0} mm · {:.0}°C/{:.0}°C · {:.0} mm/s²)",
                        paint(&pad_end_display(&p.id, 18), "36", color),
                        paint(&pad_end_display(&p.model, 22), "1", color),
                        p.build_volume_mm[0],
                        p.build_volume_mm[1],
                        p.build_volume_mm[2],
                        p.max_nozzle_temp_c,
                        p.max_bed_temp_c,
                        p.max_accel_mm_s2,
                    ));
                }
                lines.push(String::new());
            }
            if *hotends {
                lines.push(section_heading(
                    lang.pick("热端与喷嘴 (--hotend)", "Hotends & Nozzles (--hotend)"),
                    color,
                ));
                for h in &all_h {
                    let cf = if h.abrasive_safe {
                        paint("CF✓", "32", color)
                    } else {
                        paint(lang.pick("禁碳纤", "no-CF"), "33", color)
                    };
                    lines.push(format!(
                        "    {}  {:.1}mm · {:<18} · {:>3.0} W/m·K · {:>2.0} mm³/s · {cf}",
                        paint(&pad_end_display(&h.id, 28), "36", color),
                        h.diameter_mm,
                        h.hardness_label,
                        h.thermal_conductivity_w_mk,
                        h.max_volumetric_flow_mm3s,
                    ));
                }
                lines.push(String::new());
            }
            if *plates {
                lines.push(section_heading(
                    lang.pick("打印板 (--plate)", "Build Plates (--plate)"),
                    color,
                ));
                let is_zh = matches!(lang, Lang::Zh);
                let name_col_w = all_pl
                    .iter()
                    .map(|pl| crate::i18n::display_width(pl.display_name(is_zh)))
                    .max()
                    .unwrap_or(22)
                    .max(22);
                let max_lbl = lang.pick("最高", "max");
                for pl in &all_pl {
                    let name = pl.display_name(is_zh);
                    lines.push(format!(
                        "    {}  {}  ({max_lbl} {:.0}°C · Rz {:.3}mm)",
                        paint(&pad_end_display(&pl.id, 22), "36", color),
                        paint(&pad_end_display(name, name_col_w), "1", color),
                        pl.max_bed_temp_c,
                        pl.rz_mm,
                    ));
                }
                lines.push(String::new());
            }
            lines.push(neutral_line(
                lang.pick(
                    "交互配置: m3f init · 一行保存: m3f hardware set --printer <id> --hotend <id> --plate <id>",
                    "Guided setup: m3f init · One-liner: m3f hardware set --printer <id> --hotend <id> --plate <id>",
                ),
                color,
            ));
            lines.push(String::new());
            ExecOutput::ok_text(lines.join("\n"))
        }
        HardwareAction::Show { profile } => {
            let store = match load_hardware_store() {
                Ok(s) => s,
                Err(e) => return err_for_lang("CONFIG_READ_ERROR", &e, 1, lang, json_mode),
            };
            let cfg_path = hardware_config_path()
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            let req = HardwareResolveRequest {
                profile_name: profile.as_deref(),
                ..HardwareResolveRequest::default()
            };
            match resolve_hardware_profile(&req) {
                Ok(HardwareResolution::Resolved(hw)) => {
                    if json_mode {
                        return ExecOutput::ok_json(
                            &json!({
                                "ok": true,
                                "configured": true,
                                "active_profile": store.active_profile,
                                "profiles": store.profiles,
                                "config_path": cfg_path,
                                "resolved": hw,
                            }),
                            0,
                        );
                    }
                    let color = stdout_allows_color();
                    let mut lines = header_lines(
                        lang.pick("当前硬件配置", "Active Hardware Profile"),
                        &hw.printer.model,
                        Some(&paint(&hw.printer.model, "36", color)),
                        color,
                        lang,
                    );
                    lines.push(format_hardware_summary(&hw, lang, color));
                    lines.push(String::new());
                    lines.push(neutral_line(&cfg_path, color));
                    lines.push(String::new());
                    ExecOutput::ok_text(lines.join("\n"))
                }
                Ok(HardwareResolution::NeedsSetup(missing)) => {
                    if json_mode {
                        return ExecOutput::ok_json(
                            &json!({
                                "ok": true,
                                "configured": false,
                                "active_profile": store.active_profile,
                                "profiles": store.profiles,
                                "config_path": cfg_path,
                                "missing": missing,
                            }),
                            0,
                        );
                    }
                    let color = stdout_allows_color();
                    let mut lines = header_lines(
                        lang.pick("当前硬件配置", "Active Hardware Profile"),
                        lang.pick("未配置", "UNCONFIGURED"),
                        Some(&paint(lang.pick("未配置", "UNCONFIGURED"), "33", color)),
                        color,
                        lang,
                    );
                    lines.push(format_missing_hardware_text(&missing, lang, color));
                    lines.push(String::new());
                    ExecOutput::ok_text(lines.join("\n"))
                }
                Err(e) => err_for_lang("INVALID_ARGUMENT", &e, 1, lang, json_mode),
            }
        }
        HardwareAction::Set {
            profile,
            printer,
            hotend,
            plate,
            enclosure,
            left_aux_fan,
            exhaust_kit,
            ventobox_replaces_left_aux,
        } => {
            let mut store = match load_hardware_store() {
                Ok(s) => s,
                Err(e) => return err_for_lang("CONFIG_READ_ERROR", &e, 1, lang, json_mode),
            };
            let Some(p_spec) = find_printer(printer, &store.custom_printers) else {
                return err_for_lang(
                    "INVALID_ARGUMENT",
                    &format!("unknown printer '{printer}'; run `m3f hardware list --printers`"),
                    1,
                    lang,
                    json_mode,
                );
            };
            let Some(h_spec) = find_hotend(hotend, &store.custom_hotends) else {
                return err_for_lang(
                    "INVALID_ARGUMENT",
                    &format!("unknown hotend '{hotend}'; run `m3f hardware list --hotends`"),
                    1,
                    lang,
                    json_mode,
                );
            };
            let Some(pl_spec) = find_plate(plate, &store.custom_plates) else {
                return err_for_lang(
                    "INVALID_ARGUMENT",
                    &format!("unknown plate '{plate}'; run `m3f hardware list --plates`"),
                    1,
                    lang,
                    json_mode,
                );
            };
            let prev = store.profiles.get(profile);
            let enc_val = enclosure
                .clone()
                .unwrap_or_else(|| p_spec.default_enclosure_state.clone());
            let left_aux_val = left_aux_fan
                .or_else(|| prev.and_then(|s| s.left_aux_fan_installed))
                .unwrap_or(p_spec.default_left_aux_fan_installed)
                && p_spec.supports_left_aux_fan;
            let exhaust_val = exhaust_kit
                .or_else(|| prev.and_then(|s| s.external_exhaust_kit))
                .unwrap_or(p_spec.default_external_exhaust_kit)
                && p_spec.has_exhaust_fan;
            let ventobox_val = ventobox_replaces_left_aux
                .or_else(|| prev.and_then(|s| s.ventobox_replaces_left_aux))
                .unwrap_or(false)
                && p_spec.supports_left_aux_fan;
            store.profiles.insert(
                profile.clone(),
                SavedHardwareProfile {
                    printer_id: p_spec.id.clone(),
                    hotend_id: h_spec.id.clone(),
                    plate_id: pl_spec.id.clone(),
                    enclosure_state: Some(enc_val.clone()),
                    left_aux_fan_installed: Some(left_aux_val),
                    external_exhaust_kit: Some(exhaust_val),
                    ventobox_replaces_left_aux: Some(ventobox_val),
                    notes: String::new(),
                },
            );
            store.active_profile = Some(profile.clone());
            let saved_path = match save_hardware_store(&store) {
                Ok(p) => p,
                Err(e) => return err_for_lang("CONFIG_WRITE_ERROR", &e, 1, lang, json_mode),
            };
            let resolved = crate::hardware::ResolvedHardware {
                printer: p_spec,
                hotend: h_spec,
                plate: pl_spec,
                enclosure_state: enc_val,
                left_aux_fan_installed: left_aux_val,
                external_exhaust_kit: exhaust_val,
                ventobox_replaces_left_aux: ventobox_val,
                source: format!("active_profile:{profile}"),
            };
            if json_mode {
                return ExecOutput::ok_json(
                    &json!({
                        "ok": true,
                        "profile": profile,
                        "config_path": saved_path.display().to_string(),
                        "hardware": resolved,
                    }),
                    0,
                );
            }
            let color = stdout_allows_color();
            let mut lines = header_lines(
                lang.pick("硬件配置已保存", "Hardware Profile Saved"),
                profile,
                Some(&paint(lang.pick("✓ 已保存", "✓ SAVED"), "1;32", color)),
                color,
                lang,
            );
            lines.push(format_hardware_summary(&resolved, lang, color));
            lines.push(String::new());
            lines.push(neutral_line(&saved_path.display().to_string(), color));
            lines.push(String::new());
            ExecOutput::ok_text(lines.join("\n"))
        }
        HardwareAction::Use { profile } => {
            let mut store = match load_hardware_store() {
                Ok(s) => s,
                Err(e) => return err_for_lang("CONFIG_READ_ERROR", &e, 1, lang, json_mode),
            };
            if !store.profiles.contains_key(profile) {
                return err_for_lang(
                    "INVALID_ARGUMENT",
                    &format!("hardware profile '{profile}' does not exist"),
                    1,
                    lang,
                    json_mode,
                );
            }
            store.active_profile = Some(profile.clone());
            let saved_path = match save_hardware_store(&store) {
                Ok(p) => p,
                Err(e) => return err_for_lang("CONFIG_WRITE_ERROR", &e, 1, lang, json_mode),
            };
            if json_mode {
                ExecOutput::ok_json(
                    &json!({
                        "ok": true,
                        "active_profile": profile,
                        "config_path": saved_path.display().to_string(),
                    }),
                    0,
                )
            } else {
                let color = stdout_allows_color();
                ExecOutput::ok_text(format!(
                    "{}\n",
                    ok_line(
                        &match lang {
                            Lang::Zh => format!("已切换默认硬件配置为: {profile}"),
                            Lang::En => format!("Switched active hardware profile to: {profile}"),
                        },
                        color
                    )
                ))
            }
        }
        HardwareAction::Delete { profile } => {
            let mut store = match load_hardware_store() {
                Ok(s) => s,
                Err(e) => return err_for_lang("CONFIG_READ_ERROR", &e, 1, lang, json_mode),
            };
            if store.profiles.remove(profile).is_none() {
                return err_for_lang(
                    "INVALID_ARGUMENT",
                    &format!("hardware profile '{profile}' does not exist"),
                    1,
                    lang,
                    json_mode,
                );
            }
            if store.active_profile.as_deref() == Some(profile.as_str()) {
                store.active_profile = store.profiles.keys().next().cloned();
            }
            let saved_path = match save_hardware_store(&store) {
                Ok(p) => p,
                Err(e) => return err_for_lang("CONFIG_WRITE_ERROR", &e, 1, lang, json_mode),
            };
            if json_mode {
                ExecOutput::ok_json(
                    &json!({
                        "ok": true,
                        "deleted": profile,
                        "active_profile": store.active_profile,
                        "config_path": saved_path.display().to_string(),
                    }),
                    0,
                )
            } else {
                let color = stdout_allows_color();
                ExecOutput::ok_text(format!(
                    "{}\n",
                    ok_line(
                        &match lang {
                            Lang::Zh => format!("已删除硬件配置: {profile}"),
                            Lang::En => format!("Deleted hardware profile: {profile}"),
                        },
                        color
                    )
                ))
            }
        }
    }
}

fn parse_optional_audit_profile(raw: Option<&str>) -> Result<AuditProfile, String> {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(AuditProfile::Production),
        Some(p) => AuditProfile::parse(p),
    }
}

fn format_telemetry_block(t: &PrinterTelemetry, lang: Lang, color: bool) -> Vec<String> {
    let mut lines = Vec::new();
    let lw = 12;
    let state_tone = match t.gcode_state.as_str() {
        "RUNNING" | "PREPARE" => "36",
        "FINISH" | "IDLE" => "32",
        "PAUSE" => "33",
        "FAILED" => "31",
        _ => "2",
    };
    lines.push(kv_line(
        lang.pick("状态", "State"),
        &paint(&t.gcode_state, state_tone, color),
        lw,
        color,
    ));
    if !t.subtask_name.is_empty() {
        lines.push(kv_line(
            lang.pick("任务名", "Job"),
            &t.subtask_name,
            lw,
            color,
        ));
    }
    if let Some(pct) = t.mc_percent {
        let bar = gauge_bar((pct.clamp(0, 100) as f64) / 100.0, 14, color);
        let layer_s = match (t.layer_num, t.total_layer_num) {
            (Some(l), Some(tot)) if tot > 0 => format!(" · L{l}/{tot}"),
            _ => String::new(),
        };
        let eta_s = match t.mc_remaining_time_min {
            Some(m) if m >= 0 => format!(" · ETA {m}m"),
            _ => String::new(),
        };
        lines.push(kv_line(
            lang.pick("进度", "Progress"),
            &format!("{bar} {pct}%{layer_s}{eta_s}"),
            lw,
            color,
        ));
    }
    let fmt_temp = |cur: Option<f64>, tgt: Option<f64>| -> String {
        match (cur, tgt) {
            (Some(c), Some(g)) => format!("{c:.1} / {g:.0} °C"),
            (Some(c), None) => format!("{c:.1} °C"),
            _ => "-".into(),
        }
    };
    let mut temp_parts = Vec::new();
    if t.nozzle_temper_c.is_some() {
        temp_parts.push(format!(
            "{} {}",
            lang.pick("喷嘴", "Nozzle"),
            fmt_temp(t.nozzle_temper_c, t.nozzle_target_temper_c)
        ));
    }
    if t.bed_temper_c.is_some() {
        temp_parts.push(format!(
            "{} {}",
            lang.pick("热床", "Bed"),
            fmt_temp(t.bed_temper_c, t.bed_target_temper_c)
        ));
    }
    if let Some(ch) = t.chamber_temper_c {
        temp_parts.push(format!("{} {ch:.1} °C", lang.pick("腔温", "Chamber")));
    }
    if !temp_parts.is_empty() {
        lines.push(kv_line(
            lang.pick("温控", "Temps"),
            &temp_parts.join("  |  "),
            lw,
            color,
        ));
    }
    let mut fan_parts = Vec::new();
    if let Some(ref mode) = t.airduct_mode {
        let mode_s = match (mode.as_str(), lang) {
            ("cooling", Lang::Zh) => "冷却模式 (M145 P0)",
            ("cooling", Lang::En) => "Cooling (M145 P0)",
            ("chamber_retention", Lang::Zh) => "腔温保持模式 (M145 P1)",
            ("chamber_retention", Lang::En) => "Chamber Retention (M145 P1)",
            (other, _) => other,
        };
        fan_parts.push(paint(mode_s, "36", color));
    }
    if let Some(p1) = t.cooling_fan_pct {
        fan_parts.push(format!("{} {p1}%", lang.pick("部件", "Part")));
    }
    if let Some(p2) = t.aux_fan_pct {
        let lbl = if t.airduct_mode.as_deref() == Some("chamber_retention") {
            lang.pick("右(过滤)", "Right(Filter)")
        } else {
            lang.pick("右(辅助)", "Right(Aux)")
        };
        fan_parts.push(format!("{lbl} {p2}%"));
    }
    if let Some(p10) = t.left_aux_fan_pct {
        fan_parts.push(format!("{} {p10}%", lang.pick("左(辅助)", "Left(Aux)")));
    }
    if let Some(p3) = t.chamber_fan_pct {
        fan_parts.push(format!("{} {p3}%", lang.pick("外排", "Exhaust")));
    }
    if !fan_parts.is_empty() {
        lines.push(kv_line(
            lang.pick("风道风扇", "Airflow"),
            &fan_parts.join("  |  "),
            lw,
            color,
        ));
    }
    if !t.ams_trays.is_empty() {
        lines.push(String::new());
        lines.push(section_heading(
            lang.pick("实时 AMS 槽位", "Live AMS Trays"),
            color,
        ));
        for tray in &t.ams_trays {
            let slot_label = if tray.global_slot == 254 {
                lang.pick("外挂料盘 (254)", "External (254)").to_string()
            } else {
                format!(
                    "AMS{}·T{} (#{})",
                    tray.ams_id + 1,
                    tray.tray_id + 1,
                    tray.global_slot
                )
            };
            let rem = tray
                .remain_pct
                .map(|p| format!(" · {p}%"))
                .unwrap_or_default();
            lines.push(ok_note_line(
                &format!(
                    "{:<16} {} {} {rem}",
                    slot_label, tray.filament_type, tray.color_hex
                ),
                color,
            ));
        }
    }
    if !t.hms_codes.is_empty() {
        lines.push(warn_line(
            &format!(
                "{}: {}",
                lang.pick("HMS 告警", "HMS Warnings"),
                t.hms_codes.join(", ")
            ),
            color,
        ));
    }
    lines
}

fn run_lan(args: &LanArgs, lang: Lang, json_mode: bool) -> ExecOutput {
    match &args.action {
        LanAction::Show => {
            let view = inspect_lan_config_view(&LanOverrides::default());
            if json_mode {
                return ExecOutput::ok_json(
                    &json!({
                        "ok": true,
                        "lan": view,
                    }),
                    0,
                );
            }
            let color = stdout_allows_color();
            let mut lines = header_lines(
                lang.pick("局域网打印机配置", "LAN Printer Configuration"),
                &view.source,
                Some(&paint(
                    if view.configured {
                        lang.pick("✓ 已就绪", "✓ READY")
                    } else {
                        lang.pick("! 未配置", "! UNCONFIGURED")
                    },
                    if view.configured { "1;32" } else { "1;33" },
                    color,
                )),
                color,
                lang,
            );
            let lw = 12;
            lines.push(kv_line(
                lang.pick("主机地址", "Host"),
                view.host.as_deref().unwrap_or("-"),
                lw,
                color,
            ));
            lines.push(kv_line(
                lang.pick("序列号", "Serial"),
                view.serial.as_deref().unwrap_or("-"),
                lw,
                color,
            ));
            lines.push(kv_line(
                lang.pick("访问码", "Access Code"),
                if view.access_code_configured {
                    &view.access_code_masked
                } else {
                    "-"
                },
                lw,
                color,
            ));
            lines.push(kv_line(
                lang.pick("端口", "Ports"),
                &format!("FTPS {} / MQTTS {}", view.ftps_port, view.mqtts_port),
                lw,
                color,
            ));
            lines.push(kv_line(
                lang.pick("证书钉扎", "Cert Pin"),
                view.cert_sha256.as_deref().unwrap_or("-"),
                lw,
                color,
            ));
            lines.push(kv_line(
                lang.pick("凭据路径", "Config Path"),
                &view.config_path.display().to_string(),
                lw,
                color,
            ));
            if !view.configured {
                lines.push(String::new());
                lines.push(hint_line(
                    lang.pick(
                        "请在机器屏幕开启 LAN Only Mode + Developer Mode, 然后运行 `m3f lan set --host <IP> --serial <SN> --access-code <8位码>`",
                        "Enable LAN Only + Developer Mode on the printer screen, then run `m3f lan set --host <IP> --serial <SN> --access-code <8-digit>`",
                    ),
                    color,
                ));
            }
            lines.push(String::new());
            ExecOutput::ok_text(lines.join("\n"))
        }
        LanAction::Set {
            host,
            serial,
            access_code,
            ftps_port,
            mqtts_port,
            remote_dir,
            url_scheme,
            cert_sha256,
        } => {
            let path = lan_config_path();
            let cfg = LanPrinterConfig {
                schema_version: LAN_CONFIG_SCHEMA_VERSION,
                host: host.clone(),
                serial: serial.clone(),
                access_code: access_code.clone(),
                ftps_port: *ftps_port,
                mqtts_port: *mqtts_port,
                remote_dir: remote_dir.clone(),
                url_scheme: url_scheme.clone(),
                cert_sha256: cert_sha256.clone(),
            };
            if let Err(e) = save_lan_config(&path, &cfg) {
                return ExecOutput::err("CONFIG_WRITE_ERROR", &e, 1, json_mode);
            }
            let view = inspect_lan_config_view(&LanOverrides::default());
            if json_mode {
                return ExecOutput::ok_json(
                    &json!({
                        "ok": true,
                        "saved": true,
                        "lan": view,
                    }),
                    0,
                );
            }
            let color = stdout_allows_color();
            ExecOutput::ok_text(format!(
                "{}\n{}\n",
                ok_line(
                    &match lang {
                        Lang::Zh => format!(
                            "已安全保存局域网打印机凭据 (0600): {} (SN={}, 访问码={})",
                            cfg.host,
                            if cfg.serial.is_empty() {
                                "-"
                            } else {
                                &cfg.serial
                            },
                            mask_access_code(&cfg.access_code)
                        ),
                        Lang::En => format!(
                            "Saved LAN printer credentials (0600): {} (SN={}, code={})",
                            cfg.host,
                            if cfg.serial.is_empty() {
                                "-"
                            } else {
                                &cfg.serial
                            },
                            mask_access_code(&cfg.access_code)
                        ),
                    },
                    color
                ),
                neutral_line(&path.display().to_string(), color)
            ))
        }
        LanAction::Clear => {
            let path = lan_config_path();
            let removed = match clear_lan_config(&path) {
                Ok(b) => b,
                Err(e) => return ExecOutput::err("CONFIG_WRITE_ERROR", &e, 1, json_mode),
            };
            if json_mode {
                return ExecOutput::ok_json(
                    &json!({
                        "ok": true,
                        "removed": removed,
                        "config_path": path.display().to_string(),
                    }),
                    0,
                );
            }
            let color = stdout_allows_color();
            ExecOutput::ok_text(format!(
                "{}\n",
                ok_line(
                    if removed {
                        lang.pick(
                            "已删除本地局域网打印机凭据文件",
                            "Removed saved LAN printer credentials",
                        )
                    } else {
                        lang.pick(
                            "未发现本地局域网打印机凭据文件",
                            "No saved LAN printer credentials found",
                        )
                    },
                    color
                )
            ))
        }
        LanAction::Test {
            host,
            serial,
            access_code,
            mqtts_port,
            cert_sha256,
            timeout_secs,
        } => {
            let overrides = LanOverrides {
                host: host.clone(),
                serial: serial.clone(),
                access_code: access_code.clone(),
                mqtts_port: *mqtts_port,
                cert_sha256: cert_sha256.clone(),
                ..LanOverrides::default()
            };
            let (cfg, _) = match resolve_lan_config(&overrides, true) {
                Ok(v) => v,
                Err(e) => return ExecOutput::err("LAN_NOT_CONFIGURED", &e, 1, json_mode),
            };
            let spec = MqttsConnectSpec {
                host: cfg.host.clone(),
                port: cfg.mqtts_port,
                serial: cfg.serial.clone(),
                access_code: cfg.access_code.clone(),
                cert_sha256: cfg.cert_sha256.clone(),
                timeout_secs: *timeout_secs,
            };
            let mut client = match BambuMqttsClient::connect(&spec) {
                Ok(c) => c,
                Err(e) => return ExecOutput::err("LAN_CONNECT_FAILED", &e, 1, json_mode),
            };
            let telemetry = match client
                .fetch_telemetry_snapshot(std::time::Duration::from_secs((*timeout_secs).max(5)))
            {
                Ok(t) => t,
                Err(e) => {
                    client.disconnect();
                    return ExecOutput::err("LAN_TELEMETRY_FAILED", &e, 1, json_mode);
                }
            };
            client.disconnect();
            if json_mode {
                return ExecOutput::ok_json(
                    &json!({
                        "ok": true,
                        "host": cfg.host,
                        "mqtts_port": cfg.mqtts_port,
                        "telemetry": telemetry,
                    }),
                    0,
                );
            }
            let color = stdout_allows_color();
            let mut lines = header_lines(
                lang.pick("局域网打印机连通性测试", "LAN Printer Connectivity Test"),
                &format!("{}:{}", cfg.host, cfg.mqtts_port),
                Some(&paint(lang.pick("✓ 已连通", "✓ ONLINE"), "1;32", color)),
                color,
                lang,
            );
            lines.extend(format_telemetry_block(&telemetry, lang, color));
            if let Some(ref fp) = telemetry.cert_sha256 {
                lines.push(String::new());
                lines.push(kv_line(
                    lang.pick("证书 SHA256", "Cert SHA256"),
                    fp,
                    12,
                    color,
                ));
            }
            lines.push(String::new());
            ExecOutput::ok_text(lines.join("\n"))
        }
    }
}

fn run_send(args: &SendArgs, lang: Lang, json_mode: bool) -> ExecOutput {
    let audit_profile = match parse_optional_audit_profile(args.profile.as_deref()) {
        Ok(p) => p,
        Err(e) => return ExecOutput::err("INVALID_ARGUMENT", &e, 1, json_mode),
    };
    let overrides = LanOverrides {
        host: args.host.clone(),
        access_code: args.access_code.clone(),
        ftps_port: args.ftps_port,
        remote_dir: args.remote_dir.clone(),
        cert_sha256: args.cert_sha256.clone(),
        ..LanOverrides::default()
    };
    let lan_cfg = match resolve_lan_config(&overrides, false) {
        Ok((cfg, _)) => cfg,
        Err(_) if args.dry_run => LanPrinterConfig {
            schema_version: LAN_CONFIG_SCHEMA_VERSION,
            host: args.host.clone().unwrap_or_else(|| "dry-run.local".into()),
            serial: String::new(),
            access_code: "dry-run".into(),
            ftps_port: args.ftps_port.unwrap_or(990),
            mqtts_port: 8883,
            remote_dir: args.remote_dir.clone().unwrap_or_default(),
            url_scheme: "ftp".into(),
            cert_sha256: args.cert_sha256.clone(),
        },
        Err(e) => return ExecOutput::err("LAN_NOT_CONFIGURED", &e, 1, json_mode),
    };
    let opts = SendDispatchOptions {
        archive_path: args.file.clone(),
        plate_id: args.plate,
        remote_name: args.remote_name.clone(),
        slicer_bin: args.slicer_bin.clone(),
        audit_profile,
        skip_audit: args.skip_audit,
        no_slice: args.no_slice,
        dry_run: args.dry_run,
        timeout_secs: args.timeout_secs,
    };
    let rep = match dispatch_send(&lan_cfg, &opts) {
        Ok(r) => r,
        Err(e) => {
            let code = if e.contains("SLICER_NOT_FOUND") {
                "SLICER_NOT_FOUND"
            } else {
                "LAN_SEND_FAILED"
            };
            let exit_code = if code == "SLICER_NOT_FOUND" { 4 } else { 1 };
            return ExecOutput::err(code, &e, exit_code, json_mode);
        }
    };
    let exit_code = if rep.ok { 0 } else { 1 };
    if json_mode {
        return ExecOutput::ok_json(&json!(rep), exit_code);
    }
    let color = stdout_allows_color();
    let badge = if rep.ok {
        if rep.dry_run {
            paint(lang.pick("✓ 演练通过", "✓ DRY-RUN OK"), "1;36", color)
        } else {
            paint(lang.pick("✓ 已上传", "✓ UPLOADED"), "1;32", color)
        }
    } else {
        paint(lang.pick("✗ 已拦截", "✗ BLOCKED"), "1;31", color)
    };
    let mut lines = header_lines(
        lang.pick("FTPS 990 局域网上传", "FTPS 990 LAN Upload"),
        &rep.remote_path,
        Some(&badge),
        color,
        lang,
    );
    let lw = 12;
    lines.push(kv_line(
        lang.pick("目标路径", "Remote"),
        &format!("{}:{} {}", lan_cfg.host, lan_cfg.ftps_port, rep.remote_path),
        lw,
        color,
    ));
    if let Some(ref up) = rep.upload {
        lines.push(kv_line(
            lang.pick("传输统计", "Transfer"),
            &format!(
                "{} · {} ms · sha256={}",
                format_bytes_human(up.bytes_uploaded),
                up.elapsed_ms,
                &up.sha256[..12.min(up.sha256.len())]
            ),
            lw,
            color,
        ));
    }
    if let Some(ref msg) = rep.error_message {
        lines.push(fail_line(msg, color));
        for f in rep.audit_failures.iter().take(6) {
            lines.push(fail_line(f, color));
        }
    }
    lines.push(String::new());
    ExecOutput {
        exit_code,
        stdout: lines.join("\n"),
        stderr: String::new(),
    }
}

fn run_print(args: &PrintArgs, lang: Lang, json_mode: bool) -> ExecOutput {
    let audit_profile = match parse_optional_audit_profile(args.profile.as_deref()) {
        Ok(p) => p,
        Err(e) => return ExecOutput::err("INVALID_ARGUMENT", &e, 1, json_mode),
    };

    if args.mode == PrintMode::Connect {
        let interactive_open =
            !args.dry_run && !args.no_open && !json_mode && std::io::stdout().is_terminal();
        let opts = ConnectDispatchOptions {
            archive_path: args.file.clone(),
            plate_id: args.plate,
            output_path: args.output_path.clone(),
            display_name: args.remote_name.clone(),
            slicer_bin: args.slicer_bin.clone(),
            audit_profile,
            skip_audit: args.skip_audit,
            dry_run: args.dry_run,
            open_gui: interactive_open,
            timeout_secs: args.timeout_secs,
        };
        let rep = match dispatch_print_connect(&opts) {
            Ok(r) => r,
            Err(e) => {
                let code = if e.contains("SLICER_NOT_FOUND") {
                    "SLICER_NOT_FOUND"
                } else {
                    "CONNECT_DISPATCH_FAILED"
                };
                let exit_code = if code == "SLICER_NOT_FOUND" { 4 } else { 1 };
                return ExecOutput::err(code, &e, exit_code, json_mode);
            }
        };
        let exit_code = if rep.ok { 0 } else { 1 };
        if json_mode {
            return ExecOutput::ok_json(&json!(rep), exit_code);
        }
        let color = stdout_allows_color();
        let badge = if rep.ok {
            if rep.dry_run {
                paint(lang.pick("✓ 演练通过", "✓ DRY-RUN OK"), "1;36", color)
            } else if rep.opened {
                paint(
                    lang.pick("✓ 已交接 Connect", "✓ OPENED CONNECT"),
                    "1;32",
                    color,
                )
            } else {
                paint(lang.pick("✓ 已生成 URI", "✓ URI READY"), "1;32", color)
            }
        } else {
            paint(lang.pick("✗ 已拦截", "✗ BLOCKED"), "1;31", color)
        };
        let mut lines = header_lines(
            lang.pick("Bambu Connect 打印交接", "Bambu Connect Handoff"),
            &format!("plate {}", rep.plate_id),
            Some(&badge),
            color,
            lang,
        );
        let lw = 12;
        lines.push(kv_line(
            lang.pick("切片产物", "Sliced 3MF"),
            &rep.sliced_gcode_3mf_path.display().to_string(),
            lw,
            color,
        ));
        lines.push(kv_line("Connect URI", &rep.connect_uri, lw, color));
        if let Some(ref msg) = rep.error_message {
            lines.push(fail_line(msg, color));
            for f in rep.audit_failures.iter().take(6) {
                lines.push(fail_line(f, color));
            }
        }
        lines.push(String::new());
        return ExecOutput {
            exit_code,
            stdout: lines.join("\n"),
            stderr: String::new(),
        };
    }

    // PrintMode::Lan (FTPS 990 + MQTTS 8883)
    let overrides = LanOverrides {
        host: args.host.clone(),
        serial: args.serial.clone(),
        access_code: args.access_code.clone(),
        ftps_port: args.ftps_port,
        mqtts_port: args.mqtts_port,
        remote_dir: args.remote_dir.clone(),
        url_scheme: args.url_scheme.clone(),
        cert_sha256: args.cert_sha256.clone(),
    };
    let lan_cfg = match resolve_lan_config(&overrides, true) {
        Ok((cfg, _)) => cfg,
        Err(_) if args.dry_run => LanPrinterConfig {
            schema_version: LAN_CONFIG_SCHEMA_VERSION,
            host: args.host.clone().unwrap_or_else(|| "dry-run.local".into()),
            serial: args
                .serial
                .clone()
                .unwrap_or_else(|| "DRYRUN000000000".into()),
            access_code: "dry-run".into(),
            ftps_port: args.ftps_port.unwrap_or(990),
            mqtts_port: args.mqtts_port.unwrap_or(8883),
            remote_dir: args.remote_dir.clone().unwrap_or_default(),
            url_scheme: args.url_scheme.clone().unwrap_or_else(|| "ftp".into()),
            cert_sha256: args.cert_sha256.clone(),
        },
        Err(e) => return ExecOutput::err("LAN_NOT_CONFIGURED", &e, 1, json_mode),
    };

    let opts = PrintDispatchOptions {
        archive_path: args.file.clone(),
        plate_id: args.plate,
        remote_name: args.remote_name.clone(),
        slicer_bin: args.slicer_bin.clone(),
        audit_profile,
        skip_audit: args.skip_audit,
        force_ams: args.force_ams,
        use_ams: args.use_ams,
        explicit_ams_mapping: args.ams_mapping.clone(),
        bed_leveling: args.bed_leveling,
        flow_cali: args.flow_cali,
        vibration_cali: args.vibration_cali,
        layer_inspect: args.layer_inspect,
        timelapse: args.timelapse,
        dry_run: args.dry_run,
        timeout_secs: args.timeout_secs,
    };
    let rep = match dispatch_print(&lan_cfg, &opts) {
        Ok(r) => r,
        Err(e) => {
            let code = if e.contains("SLICER_NOT_FOUND") {
                "SLICER_NOT_FOUND"
            } else {
                "LAN_PRINT_FAILED"
            };
            let exit_code = if code == "SLICER_NOT_FOUND" { 4 } else { 1 };
            return ExecOutput::err(code, &e, exit_code, json_mode);
        }
    };
    let exit_code = if rep.ok { 0 } else { 1 };
    if json_mode {
        return ExecOutput::ok_json(&json!(rep), exit_code);
    }
    let color = stdout_allows_color();
    let badge = if rep.ok {
        if rep.dry_run {
            paint(lang.pick("✓ 演练通过", "✓ DRY-RUN OK"), "1;36", color)
        } else {
            paint(lang.pick("✓ 已下发开打", "✓ PRINT STARTED"), "1;32", color)
        }
    } else {
        paint(lang.pick("✗ 已拦截", "✗ BLOCKED"), "1;31", color)
    };
    let mut lines = header_lines(
        lang.pick(
            "局域网直连打印 (FTPS+MQTTS)",
            "LAN Direct Print (FTPS+MQTTS)",
        ),
        &format!("{} · plate {}", lan_cfg.host, rep.plate_id),
        Some(&badge),
        color,
        lang,
    );
    let lw = 12;
    lines.push(kv_line(
        lang.pick("远程文件", "Remote File"),
        &rep.remote_path,
        lw,
        color,
    ));
    if let Some(ref ac) = rep.ams_check {
        lines.push(kv_line(
            lang.pick("AMS 映射", "AMS Mapping"),
            &format!("{:?}", ac.ams_mapping),
            lw,
            color,
        ));
        for d in &ac.matched_details {
            lines.push(ok_note_line(d, color));
        }
        for w in &ac.warnings {
            lines.push(warn_line(w, color));
        }
    }
    for aw in &rep.airduct_warnings {
        lines.push(warn_line(aw, color));
    }
    if let Some(ref up) = rep.upload {
        lines.push(kv_line(
            lang.pick("FTPS 上传", "FTPS Upload"),
            &format!(
                "{} · {} ms",
                format_bytes_human(up.bytes_uploaded),
                up.elapsed_ms
            ),
            lw,
            color,
        ));
    }
    if let Some(ref msg) = rep.error_message {
        lines.push(fail_line(msg, color));
        for f in rep.audit_failures.iter().take(6) {
            lines.push(fail_line(f, color));
        }
    }
    lines.push(String::new());
    ExecOutput {
        exit_code,
        stdout: lines.join("\n"),
        stderr: String::new(),
    }
}

fn run_watch(args: &WatchArgs, lang: Lang, json_mode: bool) -> ExecOutput {
    let overrides = LanOverrides {
        host: args.host.clone(),
        serial: args.serial.clone(),
        access_code: args.access_code.clone(),
        mqtts_port: args.mqtts_port,
        cert_sha256: args.cert_sha256.clone(),
        ..LanOverrides::default()
    };
    let (cfg, _) = match resolve_lan_config(&overrides, true) {
        Ok(v) => v,
        Err(e) => return ExecOutput::err("LAN_NOT_CONFIGURED", &e, 1, json_mode),
    };
    let spec = MqttsConnectSpec {
        host: cfg.host.clone(),
        port: cfg.mqtts_port,
        serial: cfg.serial.clone(),
        access_code: cfg.access_code.clone(),
        cert_sha256: cfg.cert_sha256.clone(),
        timeout_secs: args.timeout_secs,
    };
    let mut client = match BambuMqttsClient::connect(&spec) {
        Ok(c) => c,
        Err(e) => return ExecOutput::err("LAN_CONNECT_FAILED", &e, 1, json_mode),
    };
    let wait = std::time::Duration::from_secs(args.timeout_secs.max(5));
    let (snapshot, mut merged_print) = match client.fetch_telemetry_snapshot_with_raw(wait) {
        Ok(t) => t,
        Err(e) => {
            client.disconnect();
            return ExecOutput::err("LAN_TELEMETRY_FAILED", &e, 1, json_mode);
        }
    };
    if args.once || json_mode || !std::io::stdout().is_terminal() {
        client.disconnect();
        if json_mode {
            return ExecOutput::ok_json(
                &json!({
                    "ok": true,
                    "host": cfg.host,
                    "mqtts_port": cfg.mqtts_port,
                    "telemetry": snapshot,
                }),
                0,
            );
        }
        let color = stdout_allows_color();
        let mut lines = header_lines(
            lang.pick("实时打印机遥测", "Live Printer Telemetry"),
            &format!("{} ({})", cfg.host, cfg.serial),
            None,
            color,
            lang,
        );
        lines.extend(format_telemetry_block(&snapshot, lang, color));
        lines.push(String::new());
        return ExecOutput::ok_text(lines.join("\n"));
    }

    // Interactive streaming watch loop (exits cleanly on Ctrl+C / SIGINT via ctrlc handler).
    // Merges incremental Bambu `print` deltas into `merged_print` so unchanged fields
    // (`gcode_state`, `ams`, `vt_tray`, bed temp, progress) are never wiped on partial updates.
    let color = stdout_allows_color();
    let mut current = snapshot;
    let interval = std::time::Duration::from_secs(args.interval_secs.clamp(1, 30));
    loop {
        let mut lines = header_lines(
            lang.pick(
                "实时打印机遥测 (Ctrl+C 退出)",
                "Live Printer Telemetry (Ctrl+C)",
            ),
            &format!("{} ({})", cfg.host, cfg.serial),
            None,
            color,
            lang,
        );
        lines.extend(format_telemetry_block(&current, lang, color));
        println!("\x1b[2J\x1b[H{}", lines.join("\n"));
        let _ = client.ping();
        match client.read_next_report(interval) {
            Ok(Some(val)) => {
                if let Some(pobj) = val.get("print").and_then(|v| v.as_object()) {
                    merge_bambu_print_delta(&mut merged_print, pobj);
                    current = crate::lan::mqtts::parse_bambu_telemetry(
                        &cfg.serial,
                        &Value::Object(merged_print.clone()),
                        current.cert_sha256.clone(),
                    );
                }
            }
            Ok(None) => {}
            Err(_) => break,
        }
    }
    client.disconnect();
    ExecOutput::ok_text(String::new())
}
