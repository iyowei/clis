//! Subcommand execution layer wiring pure-Rust audit, interop, roundtrip, receipt,
//! physics solvers, ledger recording, materials catalog, doctor & lang commands.

use std::path::Path;

use serde_json::{Value, json};

use crate::archive::interop::{InteropCheckOptions, audit_3mf_interop};
use crate::cli::args::{AuditArgs, CliError, Command, ParsedCli, RecordArgs, SolveArgs};
use crate::cli::doctor::{collect_doctor, doctor_to_json, format_doctor_text};
use crate::cli::help::{VERSION, render_help};
use crate::gcode::receipt::{
    build_slice_audit_receipt, verify_slice_audit_receipt, write_slice_audit_receipt,
};
use crate::gcode::runner::{
    DEFAULT_ROUNDTRIP_IGNORE_PREFIXES, audit_bambu_3mf_with_cli, audit_bambu_config_roundtrip,
};
use crate::i18n::{Lang, LangPref, lang_config_path, resolve_lang_detail, save_lang_pref};
use crate::physics::ambient::{AmbientEnvironment, fetch_or_resolve_ambient_environment};
use crate::physics::ilf_buildup::{
    InitialLayerFlowParams, derive_scarf_physics_closed_form, solve_anti_buildup_process_budget,
    solve_initial_layer_flow,
};
use crate::physics::interlayer_adhesion::{
    InterlayerAdhesionWindowParams, solve_interlayer_adhesion_window,
};
use crate::physics::materials::{
    BUILD_PLATE_PROFILES, brand_material_profiles, fdm_material_profiles, get_material_profile,
};
use crate::physics::mechanics_speed::{
    SafeSpeedParams, solve_overhang_cooling_coupling, solve_safe_speed_budget,
    solve_tipping_stability_margin, solve_warping_risk_budget,
};
use crate::physics::thermal_bridge::{
    FlowRatioMode, evaluate_chamber_thermal_gate, evaluate_hdt_service_gate, solve_bridge_physics,
};
use crate::rules::bambu_audit::audit_bambu_3mf_static;
use crate::rules::profiles::{
    AuditProfile, BambuAuditPolicy, make_bambu_audit_policy, make_package_audit_policy,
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
        if json_mode {
            let payload = json!({
                "ok": false,
                "error": {
                    "code": code,
                    "message": message,
                }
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
                stderr: format!("error [{code}]: {message}"),
            }
        }
    }
}

fn parse_audit_profile(raw: &str, lang: Lang, json: bool) -> Result<AuditProfile, CliError> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "draft" => Ok(AuditProfile::Draft),
        "production" | "prod" => Ok(AuditProfile::Production),
        "precision_cf" | "precision-cf" | "cf" => Ok(AuditProfile::PrecisionCf),
        _ => Err(CliError::invalid_arg(
            lang.pick(
                &format!("未知 --profile: {raw} (可选: draft | production | precision_cf)"),
                &format!("unknown --profile: {raw} (expected: draft | production | precision_cf)"),
            ),
            json,
        )),
    }
}

fn classify_err_code(err: &str) -> (&'static str, i32) {
    if err.contains("SLICER_NOT_FOUND") {
        ("SLICER_NOT_FOUND", 4)
    } else if err.contains("不存在") || err.contains("No such file") || err.contains("not found")
    {
        ("FILE_NOT_FOUND", 1)
    } else {
        ("AUDIT_ERROR", 1)
    }
}

pub fn execute(parsed: &ParsedCli) -> ExecOutput {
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
            let help = render_help(*topic, lang);
            if json_mode {
                ExecOutput::ok_json(&json!({ "ok": true, "help": help }), 0)
            } else {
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
            file,
            max_uncompressed_mb,
        } => run_interop(file, *max_uncompressed_mb, lang, json_mode),
        Command::Roundtrip {
            file,
            plate,
            slicer_bin,
            fail_on_dropped_keys,
        } => run_roundtrip(
            file,
            *plate,
            slicer_bin.as_deref(),
            *fail_on_dropped_keys,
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
        Command::Record(r) => run_record(r, lang, json_mode),
        Command::Solve(s) => run_solve(s, lang, json_mode),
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
        let msg = match after.locale {
            Lang::En => format!(
                "Saved language preference: {} (effective: {}, source: {})",
                pref.as_str(),
                after.locale.as_str(),
                after.source.as_str()
            ),
            Lang::Zh => format!(
                "已保存语言偏好: {} (当前生效: {}, 来源: {})",
                pref.as_str(),
                after.locale.as_str(),
                after.source.as_str()
            ),
        };
        return ExecOutput::ok_text(msg);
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
        let msg = match detail.locale {
            Lang::En => format!(
                "locale: {} (saved: {}, source: {})",
                detail.locale.as_str(),
                detail.saved_preference.as_str(),
                detail.source.as_str()
            ),
            Lang::Zh => format!(
                "当前语言: {} (已保存偏好: {}, 来源: {})",
                detail.locale.as_str(),
                detail.saved_preference.as_str(),
                detail.source.as_str()
            ),
        };
        ExecOutput::ok_text(msg)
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

    let mut lines = Vec::new();
    match lang {
        Lang::En => {
            lines.push(format!(
                "Built-in FDM Material Profiles ({} materials, {} plates, {} stock):",
                profiles.len(),
                BUILD_PLATE_PROFILES.len(),
                FILAMENT_STOCK_CATALOG.len()
            ));
            lines.push(format!(
                "  {:<16} {:>7} {:>12} {:>8} {:>6} {:>6}",
                "MATERIAL", "T_REC", "WINDOW(C)", "MVS_0.4", "HDT", "CF/GF"
            ));
        }
        Lang::Zh => {
            lines.push(format!(
                "内置 FDM 耗材物理参数库 ({} 种耗材, {} 种热床, {} 卷实库):",
                profiles.len(),
                BUILD_PLATE_PROFILES.len(),
                FILAMENT_STOCK_CATALOG.len()
            ));
            lines.push(format!(
                "  {:<16} {:>7} {:>12} {:>8} {:>6} {:>6}",
                "耗材", "推荐温", "窗口(C)", "MVS_0.4", "HDT", "纤维"
            ));
        }
    }
    for m in &profiles {
        let cf = if m.fiber_volume_fraction > 0.0 {
            "yes"
        } else {
            "no"
        };
        let hdt = m
            .hdt_045mpa_c
            .map(|v| format!("{v:.0}C"))
            .unwrap_or_else(|| "n/a".into());
        let name = m.brand_key.as_deref().unwrap_or(&m.material_id);
        lines.push(format!(
            "  {:<22} {:>6.0}C {:>5.0}..{:<5.0} {:>8.1} {:>6} {:>6}",
            name,
            m.recommended_temp_c,
            m.temp_window_c.0,
            m.temp_window_c.1,
            m.max_volumetric_speed_04mm,
            hdt,
            cf
        ));
    }
    ExecOutput::ok_text(lines.join("\n"))
}

fn run_interop(file: &Path, max_mb: u64, lang: Lang, json_mode: bool) -> ExecOutput {
    let opts = InteropCheckOptions {
        max_uncompressed_bytes: max_mb.saturating_mul(1024 * 1024),
        ..InteropCheckOptions::default()
    };
    let rep = match audit_3mf_interop(file, &opts) {
        Ok(r) => r,
        Err(e) => {
            let (ec, exit) = classify_err_code(&e);
            return ExecOutput::err(ec, &e, exit, json_mode);
        }
    };
    let code = if rep.passed { 0 } else { 1 };
    if json_mode {
        let mut val = serde_json::to_value(&rep).unwrap_or_else(|_| json!({}));
        if let Some(m) = val.as_object_mut() {
            m.insert("ok".into(), json!(true));
        }
        return ExecOutput::ok_json(&val, code);
    }
    let mut lines = Vec::new();
    match lang {
        Lang::En => {
            lines.push(format!(
                "[interop:{}] {} (items={}, meshes={}, vertices={}, triangles={}, failures={})",
                if rep.passed { "PASS" } else { "FAIL" },
                file.display(),
                rep.build_item_count,
                rep.mesh_object_count,
                rep.total_vertices,
                rep.total_triangles,
                rep.failures.len()
            ));
        }
        Lang::Zh => {
            lines.push(format!(
                "[互通校验:{}] {} (项={}, 网格={}, 顶点={}, 三角={}, 失败={})",
                if rep.passed { "PASS" } else { "FAIL" },
                file.display(),
                rep.build_item_count,
                rep.mesh_object_count,
                rep.total_vertices,
                rep.total_triangles,
                rep.failures.len()
            ));
        }
    }
    for f in &rep.failures {
        lines.push(format!("  [FAIL] {f}"));
    }
    for w in &rep.strict_3mf_warnings {
        lines.push(format!("  [WARN] {w}"));
    }
    ExecOutput {
        exit_code: code,
        stdout: lines.join("\n"),
        stderr: String::new(),
    }
}

fn run_roundtrip(
    file: &Path,
    plate: i32,
    slicer_bin: Option<&Path>,
    fail_on_dropped_keys: bool,
    lang: Lang,
    json_mode: bool,
) -> ExecOutput {
    match audit_bambu_config_roundtrip(
        file,
        plate,
        slicer_bin,
        DEFAULT_ROUNDTRIP_IGNORE_PREFIXES,
        fail_on_dropped_keys,
    ) {
        Ok(rep) => {
            let code = if rep.passed { 0 } else { 1 };
            if json_mode {
                let mut val = serde_json::to_value(&rep).unwrap_or_else(|_| json!({}));
                if let Some(m) = val.as_object_mut() {
                    m.insert("ok".into(), json!(true));
                }
                return ExecOutput::ok_json(&val, code);
            }
            let mut lines = Vec::new();
            match lang {
                Lang::En => lines.push(format!(
                    "[roundtrip:{}] {} plate {} (replaced={}, dropped={}, added={})",
                    if rep.passed { "PASS" } else { "FAIL" },
                    file.display(),
                    rep.plate_id,
                    rep.replaced_keys.len(),
                    rep.dropped_keys.len(),
                    rep.added_keys.len()
                )),
                Lang::Zh => lines.push(format!(
                    "[配置往返:{}] {} 盘 {} (被替换={}, 被丢弃={}, 新增={})",
                    if rep.passed { "PASS" } else { "FAIL" },
                    file.display(),
                    rep.plate_id,
                    rep.replaced_keys.len(),
                    rep.dropped_keys.len(),
                    rep.added_keys.len()
                )),
            }
            for f in &rep.failures {
                lines.push(format!("  [FAIL] {f}"));
            }
            ExecOutput {
                exit_code: code,
                stdout: lines.join("\n"),
                stderr: String::new(),
            }
        }
        Err(e) => {
            let (ec, exit) = classify_err_code(&e);
            ExecOutput::err(ec, &e, exit, json_mode)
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
    let code = if vr.passed { 0 } else { 1 };
    if json_mode {
        return ExecOutput::ok_json(
            &json!({
                "ok": true,
                "passed": vr.passed,
                "archive_path": vr.archive_path,
                "receipt_path": vr.receipt_path,
                "archive_sha256": vr.archive_sha256,
                "plates": vr.plates,
                "slicer_version": vr.slicer_version,
                "failures": vr.failures,
                "detail": vr.detail,
            }),
            code,
        );
    }
    let mut lines = Vec::new();
    match lang {
        Lang::En => lines.push(format!(
            "[receipt:{}] {} <- {} (plates={}, failures={})",
            if vr.passed { "PASS" } else { "FAIL" },
            file.display(),
            receipt.display(),
            vr.plates.len(),
            vr.failures.len()
        )),
        Lang::Zh => lines.push(format!(
            "[切片回执:{}] {} <- {} (盘数={}, 失败={})",
            if vr.passed { "PASS" } else { "FAIL" },
            file.display(),
            receipt.display(),
            vr.plates.len(),
            vr.failures.len()
        )),
    }
    for f in &vr.failures {
        lines.push(format!("  [FAIL] {f}"));
    }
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
    if let Some(ref pkg) = args.package {
        let pol = make_package_audit_policy(pkg, None).map_err(|e| {
            CliError::invalid_arg(
                lang.pick(
                    &format!("加载包策略 {pkg} 失败: {e}"),
                    &format!("failed to resolve package policy '{pkg}': {e}"),
                ),
                json_mode,
            )
        })?;
        let prof_name = args
            .profile
            .as_deref()
            .map(|p| parse_audit_profile(p, lang, json_mode))
            .transpose()?
            .map(|p| p.as_str().to_ascii_uppercase())
            .unwrap_or_else(|| "PRECISION_CF".to_string());
        return Ok((pol, prof_name));
    }
    if let Some(ref p) = args.profile {
        let prof = parse_audit_profile(p, lang, json_mode)?;
        return Ok((
            make_bambu_audit_policy(prof),
            prof.as_str().to_ascii_uppercase(),
        ));
    }
    Ok((
        make_bambu_audit_policy(AuditProfile::Production),
        "PRODUCTION".to_string(),
    ))
}

fn run_audit(args: &AuditArgs, jobs: usize, lang: Lang, json_mode: bool) -> ExecOutput {
    let is_production = args.track == "production" || args.track == "production_strict";
    let ambient = if args.offline {
        AmbientEnvironment::nominal()
    } else {
        fetch_or_resolve_ambient_environment(None, false, None, None)
    };

    if is_production {
        let (pol, prof_name) = match resolve_policy_for_audit(args, lang, json_mode) {
            Ok(v) => v,
            Err(e) => return ExecOutput::err(e.code, &e.message, e.exit_code, json_mode),
        };

        if args.with_cli {
            let full = match audit_bambu_3mf_with_cli(
                &args.file,
                args.plates.as_deref(),
                Some(&pol),
                args.slicer_bin.as_deref(),
                jobs,
                !args.no_cache,
                Some(&ambient),
            ) {
                Ok(r) => r,
                Err(e) => {
                    let (ec, exit) = classify_err_code(&e);
                    return ExecOutput::err(ec, &e, exit, json_mode);
                }
            };
            if let Some(ref out_receipt) = args.write_receipt
                && let Err(e) =
                    write_slice_audit_receipt(&full, &args.file, out_receipt, &pol, &prof_name)
            {
                return ExecOutput::err("RECEIPT_WRITE_ERROR", &e, 1, json_mode);
            }
            let code = if full.passed { 0 } else { 1 };
            let receipt_summary = build_slice_audit_receipt(&full, &args.file, &pol, &prof_name);
            if json_mode {
                return ExecOutput::ok_json(
                    &json!({
                        "ok": true,
                        "track": "production",
                        "stage": "stage1+stage2",
                        "passed": full.passed,
                        "exit_code": code,
                        "archive_path": args.file.display().to_string(),
                        "static_report": full.static_report,
                        "plates": full.plates,
                        "config_roundtrip": full.config_roundtrip,
                        "receipt": receipt_summary,
                        "failures": full.failures,
                    }),
                    code,
                );
            }
            let mut lines = Vec::new();
            match lang {
                Lang::En => lines.push(format!(
                    "[m3f audit:{}] {} (track=production, plates={}, failures={})",
                    if full.passed { "PASS" } else { "FAIL" },
                    args.file.display(),
                    full.plates.len(),
                    full.failures.len(),
                )),
                Lang::Zh => lines.push(format!(
                    "[m3f 审计:{}] {} (轨道=production, 盘数={}, 失败={})",
                    if full.passed { "PASS" } else { "FAIL" },
                    args.file.display(),
                    full.plates.len(),
                    full.failures.len(),
                )),
            }
            for f in &full.failures {
                lines.push(format!("  [FAIL] {f}"));
            }
            return ExecOutput {
                exit_code: code,
                stdout: lines.join("\n"),
                stderr: String::new(),
            };
        }

        let irn_sc = args.ironing_scenario.as_deref().unwrap_or("");
        let rep = match audit_bambu_3mf_static(
            &args.file,
            Some(&pol),
            Some(&ambient),
            irn_sc,
            args.enclosure.as_deref(),
        ) {
            Ok(r) => r,
            Err(e) => {
                let (ec, exit) = classify_err_code(&e);
                return ExecOutput::err(ec, &e, exit, json_mode);
            }
        };
        let code = if rep.passed { 0 } else { 1 };
        if json_mode {
            return ExecOutput::ok_json(
                &json!({
                    "ok": true,
                    "track": "production",
                    "stage": "stage1",
                    "passed": rep.passed,
                    "exit_code": code,
                    "archive_path": args.file.display().to_string(),
                    "static_report": rep,
                    "failures": rep.failures,
                }),
                code,
            );
        }
        let mut lines = Vec::new();
        match lang {
            Lang::En => lines.push(format!(
                "[m3f audit:{}] {} (track=production, plates={}, failures={})",
                if rep.passed { "PASS" } else { "FAIL" },
                args.file.display(),
                rep.plate_ids.len(),
                rep.failures.len(),
            )),
            Lang::Zh => lines.push(format!(
                "[m3f 审计:{}] {} (轨道=production, 盘数={}, 失败={})",
                if rep.passed { "PASS" } else { "FAIL" },
                args.file.display(),
                rep.plate_ids.len(),
                rep.failures.len(),
            )),
        }
        for f in &rep.failures {
            lines.push(format!("  [FAIL] {f}"));
        }
        return ExecOutput {
            exit_code: code,
            stdout: lines.join("\n"),
            stderr: String::new(),
        };
    }

    // Track 2: universal_preflight
    let opts = PreflightOptions {
        track: "universal_preflight",
        context_path: args.context.as_deref(),
        package_dir: args.package_dir.as_deref(),
        enclosure_state: args.enclosure.as_deref(),
        print_intent: args.intent.as_deref(),
        ironing_scenario: args.ironing_scenario.as_deref(),
        allow_uncalibrated_trial: args.allow_uncalibrated_trial,
        ambient: Some(ambient.clone()),
        offline_ambient: args.offline,
        today: args.today,
    };
    let mut rep = match audit_3mf_preflight(&args.file, &opts) {
        Ok(r) => r,
        Err(e) => {
            let (ec, exit) = classify_err_code(&e);
            return ExecOutput::err(ec, &e, exit, json_mode);
        }
    };

    // Optional Stage-2 Bambu Studio CLI upgrade when --with-cli is explicitly requested
    let mut stage2_report: Option<Value> = None;
    if args.with_cli && rep.exit_code != 3 {
        let pol = make_bambu_audit_policy(AuditProfile::Production);
        let full = match audit_bambu_3mf_with_cli(
            &args.file,
            args.plates.as_deref(),
            Some(&pol),
            args.slicer_bin.as_deref(),
            jobs,
            !args.no_cache,
            Some(&ambient),
        ) {
            Ok(r) => r,
            Err(e) => {
                let (ec, exit) = classify_err_code(&e);
                return ExecOutput::err(ec, &e, exit, json_mode);
            }
        };
        if let Some(ref out_receipt) = args.write_receipt
            && let Err(e) =
                write_slice_audit_receipt(&full, &args.file, out_receipt, &pol, "PRODUCTION")
        {
            return ExecOutput::err("RECEIPT_WRITE_ERROR", &e, 1, json_mode);
        }
        if !full.passed {
            rep.failures.extend(full.failures.iter().cloned());
            rep.verdict = "FAIL".into();
            rep.exit_code = 1;
        }
        stage2_report = serde_json::to_value(&full).ok();
    }

    if json_mode {
        let mut val = serde_json::to_value(&rep).unwrap_or_else(|_| json!({}));
        if let Some(m) = val.as_object_mut() {
            m.insert("ok".into(), json!(true));
            if let Some(s2) = stage2_report {
                m.insert("stage2".into(), s2);
            }
        }
        return ExecOutput::ok_json(&val, rep.exit_code);
    }

    let mut lines = Vec::new();
    match lang {
        Lang::En => lines.push(format!(
            "[m3f preflight:{}] {} (exit={}, failures={}, warnings={}, prerequisites={})",
            rep.verdict,
            args.file.display(),
            rep.exit_code,
            rep.failures.len(),
            rep.warnings.len(),
            rep.missing_prerequisites.len()
        )),
        Lang::Zh => lines.push(format!(
            "[m3f 前置体检:{}] {} (退出码={}, 失败={}, 警告={}, 待确认前提={})",
            rep.verdict,
            args.file.display(),
            rep.exit_code,
            rep.failures.len(),
            rep.warnings.len(),
            rep.missing_prerequisites.len()
        )),
    }
    for q in &rep.missing_prerequisites {
        lines.push(format!("  [PREREQ {}] {}", q.question_id, q.prompt_zh));
        lines.push(format!("    -> {}", q.record_hint));
    }
    for f in &rep.failures {
        lines.push(format!("  [FAIL] {f}"));
    }
    for w in &rep.warnings {
        lines.push(format!("  [WARN] {w}"));
    }
    ExecOutput {
        exit_code: rep.exit_code,
        stdout: lines.join("\n"),
        stderr: String::new(),
    }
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
        if let Some(v) = args.custom_temp_min {
            m.insert("temp_min_c".into(), json!(v));
        }
        if let Some(v) = args.custom_temp_max {
            m.insert("temp_max_c".into(), json!(v));
        }
        if let Some(v) = args.custom_hdt {
            m.insert("hdt_045mpa_c".into(), json!(v));
        }
        if let Some(v) = args.custom_max_mvs {
            m.insert("max_volumetric_speed_04mm".into(), json!(v));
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
                let msg = match lang {
                    Lang::En => format!("Updated print-readiness ledger: {}", saved_path.display()),
                    Lang::Zh => format!("已更新打印前置账本: {}", saved_path.display()),
                };
                ExecOutput::ok_text(msg)
            }
        }
        Err(e) => ExecOutput::err("RECORD_ERROR", &e, 1, json_mode),
    }
}

fn run_solve(args: &SolveArgs, lang: Lang, json_mode: bool) -> ExecOutput {
    let amb = if args.offline || args.solver != "ambient" {
        AmbientEnvironment::nominal()
    } else {
        fetch_or_resolve_ambient_environment(None, false, None, None)
    };

    let result: Result<Value, String> = match args.solver.as_str() {
        "ilf" => {
            let mut p = InitialLayerFlowParams::defaults_for(&args.material, &args.bed_type);
            p.nozzle_diameter_mm = args.nozzle_diameter_mm;
            p.initial_layer_line_width_mm = args.line_width_mm.max(0.45);
            p.initial_layer_height_mm = args.layer_height_mm;
            p.nozzle_temp_c = args.nozzle_temp_c;
            p.filament_flow_ratio = Some(args.flow_ratio);
            p.ambient = Some(&amb);
            solve_initial_layer_flow(&p)
                .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string()))
        }
        "bridge" => solve_bridge_physics(
            &args.material,
            args.nozzle_diameter_mm,
            args.layer_height_mm,
            0.33,
            None,
            args.flow_ratio,
            FlowRatioMode::Calibrated,
            args.nozzle_temp_c,
            None,
            Some(&amb),
        )
        .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string())),
        "speed" => {
            let mut p = SafeSpeedParams::defaults_for(&args.material);
            p.layer_height_mm = args.layer_height_mm;
            p.outer_wall_line_width_mm = args.line_width_mm;
            p.bed_type = &args.bed_type;
            p.ambient = Some(&amb);
            solve_safe_speed_budget(&p)
                .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string()))
        }
        "scarf" => derive_scarf_physics_closed_form(
            &args.material,
            args.layer_height_mm,
            None,
            args.line_width_mm,
            20.0,
            args.nozzle_diameter_mm,
            args.nozzle_temp_c,
            args.speed_mm_s.max(25.0),
            Some(args.flow_ratio),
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
                5000.0,
                0.4,
                "corexy",
                "no_brim",
                0.0,
                0.10,
                1.5,
            )
            .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string()))
        }
        "overhang" => solve_overhang_cooling_coupling(
            &args.material,
            args.angle_deg,
            args.layer_height_mm,
            args.line_width_mm,
            args.speed_mm_s,
            45.0,
            args.nozzle_diameter_mm,
            args.nozzle_temp_c,
            args.fan_max_pct,
            args.fan_min_pct,
            Some(&amb),
        )
        .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string())),
        "adhesion" | "delamination" => {
            let mut p = InterlayerAdhesionWindowParams::default_for(&args.material);
            p.nozzle_temp_c = args.nozzle_temp_c;
            p.bed_temp_c = args.bed_temp_c;
            p.bed_type = &args.bed_type;
            p.line_width_mm = args.line_width_mm;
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
        "buildup" => solve_anti_buildup_process_budget(
            &args.material,
            args.nozzle_diameter_mm,
            args.layer_height_mm,
            None,
            args.wall_loops,
            Some(args.flow_ratio),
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
        "hdt" => match get_material_profile(&args.material) {
            Ok(mp) => evaluate_hdt_service_gate(
                &mp.material_id,
                args.service_temp_c,
                "functional_indoor",
                10.0,
            )
            .and_then(|r| serde_json::to_value(r).map_err(|e| e.to_string())),
            Err(e) => Err(e),
        },
        "ambient" => serde_json::to_value(&amb).map_err(|e| e.to_string()),
        other => {
            return ExecOutput::err(
                "INVALID_ARGUMENT",
                lang.pick(
                    &format!("未知求解器: {other}"),
                    &format!("unknown solver: {other}"),
                ),
                1,
                json_mode,
            );
        }
    };

    match result {
        Ok(val) => {
            if json_mode {
                ExecOutput::ok_json(
                    &json!({
                        "ok": true,
                        "solver": args.solver,
                        "result": val,
                    }),
                    0,
                )
            } else {
                let pretty = serde_json::to_string_pretty(&val).unwrap_or_else(|_| val.to_string());
                ExecOutput::ok_text(pretty)
            }
        }
        Err(e) => ExecOutput::err("SOLVER_ERROR", &e, 1, json_mode),
    }
}
