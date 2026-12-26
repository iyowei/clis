//! End-to-end LAN dispatch orchestrator (`m3f send` & `m3f print`).
//!
//! Enforces strict safety interlocks before dispatching any job to a physical printer:
//! 1. **Audit Interlock**: refuses to send/print a `.3mf` that fails `m3f audit` (unless `--skip-audit`);
//! 2. **Headless Slicing**: automatically slices unsliced `.3mf` inputs via `SlicerBackend` (OrbStack
//!    headless Linux container on macOS, zero GUI/Dock popups) when `Metadata/plate_<N>.gcode` is absent;
//! 3. **Live AMS Cross-Check** (`m3f print`): queries live printer AMS trays over MQTTS 8883 and refuses
//!    material mismatches fail-closed (unless `--force-ams`);
//! 4. **Dry-Run Support**: `--dry-run` validates audit + slicing + target payload without touching the printer.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::archive::interop::{InteropCheckOptions, MAX_3MF_BYTES_DEFAULT, audit_3mf_interop};
use crate::archive::xml::parse_safe_xml;
use crate::archive::zip::{ZipArchive, ZipReadLimits};
use crate::gcode::cache::resolve_slice_cache_dir;
use crate::gcode::runner::{SlicerBackend, require_slicer_backend};
use crate::lan::LanPrinterConfig;
use crate::lan::ftps::{
    FtpsUploadRequest, FtpsUploadResult, format_remote_path, sanitize_remote_filename,
    upload_file_ftps,
};
use crate::lan::mqtts::{
    AmsCrossCheckResult, BambuMqttsClient, ExpectedFilamentSlot, MqttsConnectSpec,
    PrinterTelemetry, ProjectFileCommandOptions, build_project_file_command, cross_check_ams_trays,
    cross_check_external_spool,
};
use crate::rules::bambu_audit::audit_bambu_3mf_static;
use crate::rules::profiles::{AuditProfile, make_bambu_audit_policy};
use crate::rules::stock_catalog::as_list_exact;

#[derive(Debug, Clone)]
pub struct SendDispatchOptions {
    pub archive_path: PathBuf,
    pub plate_id: i32,
    pub remote_name: Option<String>,
    pub slicer_bin: Option<PathBuf>,
    pub audit_profile: AuditProfile,
    pub skip_audit: bool,
    pub no_slice: bool,
    pub dry_run: bool,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendDispatchReport {
    pub ok: bool,
    pub dry_run: bool,
    pub archive_path: PathBuf,
    pub plate_id: i32,
    pub audit_checked: bool,
    pub audit_passed: bool,
    pub audit_failures: Vec<String>,
    pub sliced_in_dispatch: bool,
    pub slicer_backend: Option<String>,
    pub remote_path: String,
    pub expected_slots: Vec<ExpectedFilamentSlot>,
    pub upload: Option<FtpsUploadResult>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PrintDispatchOptions {
    pub archive_path: PathBuf,
    pub plate_id: i32,
    pub remote_name: Option<String>,
    pub slicer_bin: Option<PathBuf>,
    pub audit_profile: AuditProfile,
    pub skip_audit: bool,
    pub force_ams: bool,
    pub use_ams: bool,
    pub explicit_ams_mapping: Option<Vec<i32>>,
    pub bed_leveling: bool,
    pub flow_cali: bool,
    pub vibration_cali: bool,
    pub layer_inspect: bool,
    pub timelapse: bool,
    pub dry_run: bool,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrintDispatchReport {
    pub ok: bool,
    pub dry_run: bool,
    pub archive_path: PathBuf,
    pub plate_id: i32,
    pub audit_checked: bool,
    pub audit_passed: bool,
    pub audit_failures: Vec<String>,
    pub sliced_in_dispatch: bool,
    pub slicer_backend: Option<String>,
    pub remote_path: String,
    pub expected_slots: Vec<ExpectedFilamentSlot>,
    pub telemetry: Option<PrinterTelemetry>,
    pub ams_check: Option<AmsCrossCheckResult>,
    #[serde(default)]
    pub airduct_warnings: Vec<String>,
    pub upload: Option<FtpsUploadResult>,
    pub mqtt_command: Option<Value>,
    pub dispatched: bool,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ArchivePlateSummary {
    pub has_plate_gcode: bool,
    pub expected_slots: Vec<ExpectedFilamentSlot>,
}

/// Inspect a `.3mf` / `.gcode.3mf` archive in pure Rust to check whether `plate_id` already
/// contains sliced G-code and which filament slots (`type` + `color`) are required on that plate.
pub fn inspect_3mf_plate_summary(
    archive_path: &Path,
    plate_id: i32,
) -> Result<ArchivePlateSummary, String> {
    let raw = crate::io_util::read_bounded_bytes(archive_path, MAX_3MF_BYTES_DEFAULT)
        .map_err(|e| format!("failed to read 3MF {}: {e}", archive_path.display()))?;
    let zf = ZipArchive::from_bytes(raw, &ZipReadLimits::default())
        .map_err(|e| format!("invalid 3MF ZIP {}: {e}", archive_path.display()))?;

    let gcode_member = format!("Metadata/plate_{plate_id}.gcode");
    let has_plate_gcode = zf.contains(&gcode_member);

    let mut ftypes: Vec<String> = Vec::new();
    let mut fcols: Vec<String> = Vec::new();
    if let Ok(ps_bytes) = zf.read_entry("Metadata/project_settings.config", 16 * 1024 * 1024)
        && let Ok(ps_val) = serde_json::from_slice::<Value>(&ps_bytes)
    {
        ftypes = as_list_exact(ps_val.get("filament_type"));
        fcols = as_list_exact(ps_val.get("filament_colour"));
    }

    // Parse Metadata/model_settings.config to find object_ids on `plate_id` and all object/part extruders.
    let mut used_slots_1based: BTreeSet<usize> = BTreeSet::new();
    if let Ok(ms_bytes) = zf.read_entry("Metadata/model_settings.config", 16 * 1024 * 1024)
        && let Ok(doc) = parse_safe_xml(&ms_bytes, "Metadata/model_settings.config")
    {
        let mut obj_extruders: std::collections::BTreeMap<String, Vec<usize>> =
            std::collections::BTreeMap::new();
        for obj_el in doc.children_by_local("object") {
            if let Some(oid) = obj_el.attr("id") {
                let mut ex_set: BTreeSet<usize> = BTreeSet::new();
                let mut obj_default = 1usize;
                for m in obj_el.children_by_local("metadata") {
                    if m.attr("key") == Some("extruder")
                        && let Some(v) = m.attr("value").and_then(|s| s.parse::<usize>().ok())
                        && v >= 1
                    {
                        obj_default = v;
                        ex_set.insert(v);
                    }
                }
                for part_el in obj_el.children_by_local("part") {
                    let mut part_ex = None;
                    for m in part_el.children_by_local("metadata") {
                        if m.attr("key") == Some("extruder")
                            && let Some(v) = m.attr("value").and_then(|s| s.parse::<usize>().ok())
                            && v >= 1
                        {
                            part_ex = Some(v);
                        }
                    }
                    ex_set.insert(part_ex.unwrap_or(obj_default));
                }
                if ex_set.is_empty() {
                    ex_set.insert(obj_default);
                }
                obj_extruders.insert(oid.to_string(), ex_set.into_iter().collect());
            }
        }
        let pid_str = plate_id.to_string();
        for pl in doc.children_by_local("plate") {
            let pid_match = pl
                .children_by_local("metadata")
                .any(|m| m.attr("key") == Some("plater_id") && m.attr("value") == Some(&pid_str));
            if !pid_match {
                continue;
            }
            for mi in pl.children_by_local("model_instance") {
                for m in mi.children_by_local("metadata") {
                    if m.attr("key") == Some("object_id")
                        && let Some(oid) = m.attr("value")
                        && let Some(exs) = obj_extruders.get(oid)
                    {
                        used_slots_1based.extend(exs.iter().copied());
                    }
                }
            }
        }
    }
    if used_slots_1based.is_empty() && !ftypes.is_empty() {
        used_slots_1based.insert(1);
    }

    let mut expected_slots = Vec::new();
    for slot_1based in used_slots_1based {
        let idx = slot_1based.saturating_sub(1);
        let ftype = ftypes.get(idx).cloned().unwrap_or_default();
        let color = fcols.get(idx).cloned().unwrap_or_default();
        if !ftype.is_empty() {
            expected_slots.push(ExpectedFilamentSlot {
                slot_1based,
                filament_type: ftype,
                color_hex: color,
            });
        }
    }

    Ok(ArchivePlateSummary {
        has_plate_gcode,
        expected_slots,
    })
}

fn default_remote_filename(archive_path: &Path, plate_id: i32, has_gcode: bool) -> String {
    let fname = archive_path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("job.3mf");
    if has_gcode && fname.ends_with(".gcode.3mf") {
        return fname.to_string();
    }
    let stem = fname
        .strip_suffix(".bambu.3mf")
        .or_else(|| fname.strip_suffix(".gcode.3mf"))
        .or_else(|| fname.strip_suffix(".3mf"))
        .unwrap_or(fname);
    if plate_id == 1 {
        format!("{stem}.gcode.3mf")
    } else {
        format!("{stem}_p{plate_id}.gcode.3mf")
    }
}

fn run_audit_interlock(
    archive_path: &Path,
    profile: AuditProfile,
) -> Result<(bool, Vec<String>), String> {
    let mut failures = Vec::new();
    match audit_3mf_interop(archive_path, &InteropCheckOptions::default()) {
        Ok(interop) => {
            if !interop.passed {
                failures.extend(interop.failures);
            }
        }
        Err(e) => failures.push(e),
    }
    let pol = make_bambu_audit_policy(profile);
    match audit_bambu_3mf_static(archive_path, Some(&pol), None, "cosmetic_flat", None) {
        Ok(stat) => {
            if !stat.passed {
                failures.extend(stat.failures);
            }
        }
        Err(e) => failures.push(e),
    }
    Ok((failures.is_empty(), failures))
}

fn slice_plate_for_dispatch(
    archive_path: &Path,
    plate_id: i32,
    slicer_bin: Option<&Path>,
    timeout_secs: u64,
    workdir: &Path,
) -> Result<(PathBuf, SlicerBackend), String> {
    let backend = require_slicer_backend(slicer_bin)?;
    let abs = crate::io_util::canonicalize_clean(archive_path);
    let out_name = format!("dispatch_plate_{plate_id}.gcode.3mf");
    let out_path = workdir.join(&out_name);
    let slice_timeout = Duration::from_secs(timeout_secs).max(backend.default_slice_timeout());
    let out = backend.run_slice_export(&abs, plate_id, workdir, &out_name, None, slice_timeout)?;
    let rc = out.status.code().unwrap_or(-1);
    if rc != 0 || !out_path.is_file() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let tail: String = stderr
            .lines()
            .rev()
            .take(6)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        return Err(format!(
            "SLICER_FAILED: headless slicer ({}) failed on plate {plate_id} (rc={rc}): {tail}",
            backend.display_label()
        ));
    }
    let summary = inspect_3mf_plate_summary(&out_path, plate_id)?;
    if !summary.has_plate_gcode {
        return Err(format!(
            "SLICER_NO_GCODE: sliced archive {} does not contain Metadata/plate_{plate_id}.gcode",
            out_path.display()
        ));
    }
    Ok((out_path, backend))
}

/// Execute `m3f send`: audit interlock -> optional headless slice -> FTPS 990 upload.
pub fn dispatch_send(
    lan: &LanPrinterConfig,
    opts: &SendDispatchOptions,
) -> Result<SendDispatchReport, String> {
    if opts.plate_id < 1 {
        return Err(format!(
            "INVALID_ARGUMENT: plate_id must be >= 1, got {}",
            opts.plate_id
        ));
    }
    let summary = inspect_3mf_plate_summary(&opts.archive_path, opts.plate_id)?;
    let remote_fname = match opts.remote_name {
        Some(ref custom) => sanitize_remote_filename(custom)?,
        None => sanitize_remote_filename(&default_remote_filename(
            &opts.archive_path,
            opts.plate_id,
            summary.has_plate_gcode,
        ))?,
    };
    let remote_path = format_remote_path(&lan.remote_dir, &remote_fname)?;

    let (audit_checked, audit_passed, audit_failures) = if opts.skip_audit {
        (false, true, Vec::new())
    } else {
        let (ok, fails) = run_audit_interlock(&opts.archive_path, opts.audit_profile)?;
        (true, ok, fails)
    };
    if audit_checked && !audit_passed {
        return Ok(SendDispatchReport {
            ok: false,
            dry_run: opts.dry_run,
            archive_path: opts.archive_path.clone(),
            plate_id: opts.plate_id,
            audit_checked,
            audit_passed,
            audit_failures,
            sliced_in_dispatch: false,
            slicer_backend: None,
            remote_path,
            expected_slots: summary.expected_slots,
            upload: None,
            error_code: Some("AUDIT_INTERLOCK_BLOCKED".into()),
            error_message: Some(
                "Refused to upload 3MF that failed `m3f audit` (fix issues or pass explicit --skip-audit)".into(),
            ),
        });
    }

    let need_slice = !opts.no_slice && !summary.has_plate_gcode;
    let slice_td = if need_slice && !opts.dry_run {
        Some(
            tempfile::Builder::new()
                .prefix("m3f-dispatch-send-")
                .tempdir()
                .map_err(|e| format!("failed to create slice tempdir: {e}"))?,
        )
    } else {
        None
    };

    if opts.dry_run {
        let slicer_label = if need_slice {
            require_slicer_backend(opts.slicer_bin.as_deref())
                .ok()
                .map(|b| b.display_label())
        } else {
            None
        };
        return Ok(SendDispatchReport {
            ok: true,
            dry_run: true,
            archive_path: opts.archive_path.clone(),
            plate_id: opts.plate_id,
            audit_checked,
            audit_passed,
            audit_failures,
            sliced_in_dispatch: need_slice,
            slicer_backend: slicer_label,
            remote_path,
            expected_slots: summary.expected_slots,
            upload: None,
            error_code: None,
            error_message: None,
        });
    }

    let (upload_path, sliced_in_dispatch, slicer_backend) = if let Some(ref td) = slice_td {
        let (sliced, backend) = slice_plate_for_dispatch(
            &opts.archive_path,
            opts.plate_id,
            opts.slicer_bin.as_deref(),
            opts.timeout_secs,
            td.path(),
        )?;
        (sliced, true, Some(backend.display_label()))
    } else {
        (opts.archive_path.clone(), false, None)
    };

    let upload_req = FtpsUploadRequest {
        host: lan.host.clone(),
        port: lan.ftps_port,
        access_code: lan.access_code.clone(),
        remote_filename: remote_fname,
        remote_dir: lan.remote_dir.clone(),
        cert_sha256: lan.cert_sha256.clone(),
        timeout_secs: opts.timeout_secs.max(30),
    };
    let upload = upload_file_ftps(&upload_path, &upload_req)?;

    Ok(SendDispatchReport {
        ok: true,
        dry_run: false,
        archive_path: opts.archive_path.clone(),
        plate_id: opts.plate_id,
        audit_checked,
        audit_passed,
        audit_failures,
        sliced_in_dispatch,
        slicer_backend,
        remote_path: upload.remote_path.clone(),
        expected_slots: summary.expected_slots,
        upload: Some(upload),
        error_code: None,
        error_message: None,
    })
}

/// Execute `m3f print`: audit interlock -> headless slice -> live AMS cross-check -> FTPS 990 upload -> MQTTS 8883 `project_file` start.
pub fn dispatch_print(
    lan: &LanPrinterConfig,
    opts: &PrintDispatchOptions,
) -> Result<PrintDispatchReport, String> {
    if opts.plate_id < 1 {
        return Err(format!(
            "INVALID_ARGUMENT: plate_id must be >= 1, got {}",
            opts.plate_id
        ));
    }
    let summary = inspect_3mf_plate_summary(&opts.archive_path, opts.plate_id)?;
    let remote_fname = match opts.remote_name {
        Some(ref custom) => sanitize_remote_filename(custom)?,
        None => sanitize_remote_filename(&default_remote_filename(
            &opts.archive_path,
            opts.plate_id,
            summary.has_plate_gcode,
        ))?,
    };
    let remote_path = format_remote_path(&lan.remote_dir, &remote_fname)?;
    let subtask_name = remote_fname
        .strip_suffix(".gcode.3mf")
        .or_else(|| remote_fname.strip_suffix(".3mf"))
        .unwrap_or(&remote_fname)
        .to_string();

    let (audit_checked, audit_passed, audit_failures) = if opts.skip_audit {
        (false, true, Vec::new())
    } else {
        let (ok, fails) = run_audit_interlock(&opts.archive_path, opts.audit_profile)?;
        (true, ok, fails)
    };
    if audit_checked && !audit_passed {
        return Ok(PrintDispatchReport {
            ok: false,
            dry_run: opts.dry_run,
            archive_path: opts.archive_path.clone(),
            plate_id: opts.plate_id,
            audit_checked,
            audit_passed,
            audit_failures,
            sliced_in_dispatch: false,
            slicer_backend: None,
            remote_path,
            expected_slots: summary.expected_slots,
            telemetry: None,
            ams_check: None,
            airduct_warnings: Vec::new(),
            upload: None,
            mqtt_command: None,
            dispatched: false,
            error_code: Some("AUDIT_INTERLOCK_BLOCKED".into()),
            error_message: Some(
                "Refused to print 3MF that failed `m3f audit` (fix issues or pass explicit --skip-audit)".into(),
            ),
        });
    }

    let need_slice = !summary.has_plate_gcode;
    if opts.dry_run {
        let slicer_label = if need_slice {
            require_slicer_backend(opts.slicer_bin.as_deref())
                .ok()
                .map(|b| b.display_label())
        } else {
            None
        };
        let mapping = opts.explicit_ams_mapping.clone().unwrap_or_else(|| {
            let max_slot = summary
                .expected_slots
                .iter()
                .map(|s| s.slot_1based)
                .max()
                .unwrap_or(0);
            let mut m = vec![-1i32; max_slot];
            for (idx, exp) in summary.expected_slots.iter().enumerate() {
                if exp.slot_1based >= 1 && exp.slot_1based <= m.len() {
                    m[exp.slot_1based - 1] = idx as i32;
                }
            }
            m
        });
        let preview_cmd = build_project_file_command(&ProjectFileCommandOptions {
            remote_path: remote_path.clone(),
            plate_id: opts.plate_id,
            subtask_name,
            url_scheme: lan.url_scheme.clone(),
            md5: String::new(),
            bed_leveling: opts.bed_leveling,
            flow_cali: opts.flow_cali,
            vibration_cali: opts.vibration_cali,
            layer_inspect: opts.layer_inspect,
            timelapse: opts.timelapse,
            use_ams: opts.use_ams,
            ams_mapping: mapping,
        });
        return Ok(PrintDispatchReport {
            ok: true,
            dry_run: true,
            archive_path: opts.archive_path.clone(),
            plate_id: opts.plate_id,
            audit_checked,
            audit_passed,
            audit_failures,
            sliced_in_dispatch: need_slice,
            slicer_backend: slicer_label,
            remote_path,
            expected_slots: summary.expected_slots,
            telemetry: None,
            ams_check: None,
            airduct_warnings: Vec::new(),
            upload: None,
            mqtt_command: Some(preview_cmd),
            dispatched: false,
            error_code: None,
            error_message: None,
        });
    }

    // Step 1: Connect MQTTS 8883 first to verify printer reachability, idle state & live AMS/spool
    // BEFORE spending time slicing/uploading, then disconnect cleanly so slow Rosetta slicing
    // (> 45s) never trips the broker's MQTT 3.1.1 keep_alive disconnect timer!
    let mqtt_spec = MqttsConnectSpec {
        host: lan.host.clone(),
        port: lan.mqtts_port,
        serial: lan.serial.clone(),
        access_code: lan.access_code.clone(),
        cert_sha256: lan.cert_sha256.clone(),
        timeout_secs: opts.timeout_secs.max(15),
    };
    let mut mqtt_probe = BambuMqttsClient::connect(&mqtt_spec)?;
    let telemetry =
        mqtt_probe.fetch_telemetry_snapshot(Duration::from_secs(opts.timeout_secs.clamp(5, 20)))?;
    mqtt_probe.disconnect();

    if matches!(
        telemetry.gcode_state.to_ascii_uppercase().as_str(),
        "RUNNING" | "PREPARE"
    ) {
        return Ok(PrintDispatchReport {
            ok: false,
            dry_run: false,
            archive_path: opts.archive_path.clone(),
            plate_id: opts.plate_id,
            audit_checked,
            audit_passed,
            audit_failures,
            sliced_in_dispatch: false,
            slicer_backend: None,
            remote_path,
            expected_slots: summary.expected_slots,
            telemetry: Some(telemetry.clone()),
            ams_check: None,
            airduct_warnings: Vec::new(),
            upload: None,
            mqtt_command: None,
            dispatched: false,
            error_code: Some("PRINTER_BUSY".into()),
            error_message: Some(format!(
                "Refused to start print while printer state is '{}' (wait for current job '{}' to finish)",
                telemetry.gcode_state, telemetry.subtask_name
            )),
        });
    }

    let ams_check = if !summary.expected_slots.is_empty() {
        if opts.use_ams {
            Some(cross_check_ams_trays(
                &summary.expected_slots,
                &telemetry.ams_trays,
                opts.explicit_ams_mapping.as_deref(),
            ))
        } else {
            Some(cross_check_external_spool(
                &summary.expected_slots,
                &telemetry.ams_trays,
            ))
        }
    } else {
        None
    };

    let mut airduct_warnings: Vec<String> = Vec::new();
    for slot in &summary.expected_slots {
        let fam = crate::physics::airflow::classify_airflow_polymer_family(&slot.filament_type);
        if let Some(ch_t) = telemetry.chamber_temper_c {
            if crate::physics::airflow::is_low_tg_cooling_material(fam) && ch_t >= 38.0 {
                airduct_warnings.push(format!(
                    "LIVE_CHAMBER_HEAT_CREEP_WARN: live chamber temp {ch_t:.1}C >= 38C for {fam} (verify M145 P0 cooling mode or vent lid)"
                ));
            } else if crate::physics::airflow::is_high_temp_chamber_material(fam) && ch_t < 35.0 {
                airduct_warnings.push(format!(
                    "LIVE_CHAMBER_PREHEAT_ADVISORY: live chamber temp {ch_t:.1}C < 35C for {fam} (preheat bed 10-15 min in M145 P1 chamber retention mode)"
                ));
            }
        }
        if let Some(ref mode) = telemetry.airduct_mode {
            if matches!(fam, "PLA" | "PLA-CF") && mode == "chamber_retention" {
                airduct_warnings.push(format!(
                    "LIVE_AIRDUCT_MODE_WARN: printer currently in chamber_retention mode for {fam}; verify start G-code switches to M145 P0 cooling mode"
                ));
            } else if crate::physics::airflow::is_high_temp_chamber_material(fam)
                && mode == "cooling"
            {
                airduct_warnings.push(format!(
                    "LIVE_AIRDUCT_MODE_WARN: printer currently in cooling mode for {fam}; verify start G-code switches to M145 P1 chamber retention mode"
                ));
            }
        }
    }

    if let Some(ref ac) = ams_check
        && !ac.passed
        && !opts.force_ams
    {
        return Ok(PrintDispatchReport {
            ok: false,
            dry_run: false,
            archive_path: opts.archive_path.clone(),
            plate_id: opts.plate_id,
            audit_checked,
            audit_passed,
            audit_failures,
            sliced_in_dispatch: false,
            slicer_backend: None,
            remote_path,
            expected_slots: summary.expected_slots,
            telemetry: Some(telemetry),
            ams_check: Some(ac.clone()),
            airduct_warnings,
            upload: None,
            mqtt_command: None,
            dispatched: false,
            error_code: Some("AMS_MISMATCH_BLOCKED".into()),
            error_message: Some(format!(
                "Live filament check failed (load matching filament or pass --force-ams): {}",
                ac.failures.join("; ")
            )),
        });
    }

    // Step 2: Headless slice if needed (zero Bambu Studio GUI!)
    let slice_td = if need_slice {
        Some(
            tempfile::Builder::new()
                .prefix("m3f-dispatch-print-")
                .tempdir()
                .map_err(|e| format!("failed to create slice tempdir: {e}"))?,
        )
    } else {
        None
    };
    let (upload_path, sliced_in_dispatch, slicer_backend) = if let Some(ref td) = slice_td {
        let (sliced, backend) = slice_plate_for_dispatch(
            &opts.archive_path,
            opts.plate_id,
            opts.slicer_bin.as_deref(),
            opts.timeout_secs,
            td.path(),
        )?;
        (sliced, true, Some(backend.display_label()))
    } else {
        (opts.archive_path.clone(), false, None)
    };

    // Step 3: Upload sliced `.gcode.3mf` over FTPS port 990
    let upload_req = FtpsUploadRequest {
        host: lan.host.clone(),
        port: lan.ftps_port,
        access_code: lan.access_code.clone(),
        remote_filename: remote_fname,
        remote_dir: lan.remote_dir.clone(),
        cert_sha256: lan.cert_sha256.clone(),
        timeout_secs: opts.timeout_secs.max(30),
    };
    let upload = upload_file_ftps(&upload_path, &upload_req)?;

    // Step 4: Open a fresh MQTTS port 8883 connection and publish `project_file` start command
    let effective_use_ams = opts.use_ams
        && !ams_check
            .as_ref()
            .is_some_and(AmsCrossCheckResult::uses_only_external_spool);
    let final_ams_mapping = if !effective_use_ams {
        Vec::new()
    } else if let Some(ref ac) = ams_check {
        ac.ams_mapping.clone()
    } else if let Some(ref explicit) = opts.explicit_ams_mapping {
        explicit.clone()
    } else {
        Vec::new()
    };
    let cmd_opts = ProjectFileCommandOptions {
        remote_path: upload.remote_path.clone(),
        plate_id: opts.plate_id,
        subtask_name,
        url_scheme: lan.url_scheme.clone(),
        md5: String::new(),
        bed_leveling: opts.bed_leveling,
        flow_cali: opts.flow_cali,
        vibration_cali: opts.vibration_cali,
        layer_inspect: opts.layer_inspect,
        timelapse: opts.timelapse,
        use_ams: effective_use_ams,
        ams_mapping: final_ams_mapping,
    };
    let mut mqtt_dispatch = BambuMqttsClient::connect(&mqtt_spec)?;
    let mqtt_cmd = mqtt_dispatch.send_project_file(&cmd_opts)?;
    mqtt_dispatch.disconnect();

    Ok(PrintDispatchReport {
        ok: true,
        dry_run: false,
        archive_path: opts.archive_path.clone(),
        plate_id: opts.plate_id,
        audit_checked,
        audit_passed,
        audit_failures,
        sliced_in_dispatch,
        slicer_backend,
        remote_path: upload.remote_path.clone(),
        expected_slots: summary.expected_slots,
        telemetry: Some(telemetry),
        ams_check,
        airduct_warnings,
        upload: Some(upload),
        mqtt_command: Some(mqtt_cmd),
        dispatched: true,
        error_code: None,
        error_message: None,
    })
}

#[derive(Debug, Clone)]
pub struct ConnectDispatchOptions {
    pub archive_path: PathBuf,
    pub plate_id: i32,
    pub output_path: Option<PathBuf>,
    pub display_name: Option<String>,
    pub slicer_bin: Option<PathBuf>,
    pub audit_profile: AuditProfile,
    pub skip_audit: bool,
    pub dry_run: bool,
    pub open_gui: bool,
    pub timeout_secs: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConnectDispatchReport {
    pub ok: bool,
    pub mode: String,
    pub dry_run: bool,
    pub archive_path: PathBuf,
    pub plate_id: i32,
    pub audit_checked: bool,
    pub audit_passed: bool,
    pub audit_failures: Vec<String>,
    pub sliced_in_dispatch: bool,
    pub slicer_backend: Option<String>,
    pub sliced_gcode_3mf_path: PathBuf,
    pub connect_uri: String,
    pub opened: bool,
    pub expected_slots: Vec<ExpectedFilamentSlot>,
    pub error_code: Option<String>,
    pub error_message: Option<String>,
}

/// RFC 3986 percent-encoding for URL query parameters (UTF-8 safe).
#[must_use]
pub fn percent_encode_rfc3986(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    for b in input.as_bytes() {
        let unreserved = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~');
        if unreserved {
            out.push(*b as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(&mut out, "%{b:02X}");
        }
    }
    out
}

/// Build the official Bambu Connect URL scheme handoff URI:
/// `bambu-connect://import-file?path=<url-encoded-abs-path>&name=<url-encoded-name>&version=1.0.0`
#[must_use]
pub fn build_bambu_connect_uri(abs_file_path: &Path, name: &str) -> String {
    let path_str = abs_file_path.to_string_lossy();
    format!(
        "bambu-connect://import-file?path={}&name={}&version=1.0.0",
        percent_encode_rfc3986(&path_str),
        percent_encode_rfc3986(name)
    )
}

fn open_uri_in_os(uri: &str) -> Result<bool, String> {
    if std::env::var("M3F_NO_OPEN").ok().is_some_and(|v| {
        matches!(
            v.trim().to_ascii_lowercase().as_str(),
            "1" | "true" | "yes" | "on"
        )
    }) {
        return Ok(false);
    }
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("/usr/bin/open");
        c.arg(uri);
        c
    };
    #[cfg(target_os = "linux")]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(uri);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", "", uri]);
        c
    };
    let status = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("failed to launch Bambu Connect URL handler: {e}"))?;
    if !status.success() {
        return Err(format!(
            "OS URL handler exited with status {:?} for bambu-connect:// (is Bambu Connect installed?)",
            status.code()
        ));
    }
    Ok(true)
}

/// Execute `m3f print --mode connect`: audit interlock -> headless slice (to persistent path)
/// -> `bambu-connect://import-file?...` handoff (no Bambu Studio GUI, compatible with Bambu Cloud/Handy).
pub fn dispatch_print_connect(
    opts: &ConnectDispatchOptions,
) -> Result<ConnectDispatchReport, String> {
    if opts.plate_id < 1 {
        return Err(format!(
            "INVALID_ARGUMENT: plate_id must be >= 1, got {}",
            opts.plate_id
        ));
    }
    let summary = inspect_3mf_plate_summary(&opts.archive_path, opts.plate_id)?;
    let default_fname =
        default_remote_filename(&opts.archive_path, opts.plate_id, summary.has_plate_gcode);
    let clean_name = opts
        .display_name
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| {
            default_fname
                .strip_suffix(".gcode.3mf")
                .or_else(|| default_fname.strip_suffix(".3mf"))
                .unwrap_or(&default_fname)
                .to_string()
        });

    let abs_input = crate::io_util::canonicalize_clean(&opts.archive_path);
    let target_gcode_path = if summary.has_plate_gcode {
        abs_input.clone()
    } else if let Some(ref custom_out) = opts.output_path {
        if custom_out.is_absolute() {
            custom_out.clone()
        } else {
            std::env::current_dir()
                .unwrap_or_else(|_| PathBuf::from("."))
                .join(custom_out)
        }
    } else {
        resolve_slice_cache_dir(&abs_input)
            .join("connect")
            .join(&default_fname)
    };

    let (audit_checked, audit_passed, audit_failures) = if opts.skip_audit {
        (false, true, Vec::new())
    } else {
        let (ok, fails) = run_audit_interlock(&opts.archive_path, opts.audit_profile)?;
        (true, ok, fails)
    };
    let preview_uri = build_bambu_connect_uri(&target_gcode_path, &clean_name);

    if audit_checked && !audit_passed {
        return Ok(ConnectDispatchReport {
            ok: false,
            mode: "connect".into(),
            dry_run: opts.dry_run,
            archive_path: opts.archive_path.clone(),
            plate_id: opts.plate_id,
            audit_checked,
            audit_passed,
            audit_failures,
            sliced_in_dispatch: false,
            slicer_backend: None,
            sliced_gcode_3mf_path: target_gcode_path,
            connect_uri: preview_uri,
            opened: false,
            expected_slots: summary.expected_slots,
            error_code: Some("AUDIT_INTERLOCK_BLOCKED".into()),
            error_message: Some(
                "Refused to hand off 3MF that failed `m3f audit` (fix issues or pass explicit --skip-audit)".into(),
            ),
        });
    }

    let need_slice = !summary.has_plate_gcode;
    if opts.dry_run {
        let slicer_label = if need_slice {
            require_slicer_backend(opts.slicer_bin.as_deref())
                .ok()
                .map(|b| b.display_label())
        } else {
            None
        };
        return Ok(ConnectDispatchReport {
            ok: true,
            mode: "connect".into(),
            dry_run: true,
            archive_path: opts.archive_path.clone(),
            plate_id: opts.plate_id,
            audit_checked,
            audit_passed,
            audit_failures,
            sliced_in_dispatch: need_slice,
            slicer_backend: slicer_label,
            sliced_gcode_3mf_path: target_gcode_path,
            connect_uri: preview_uri,
            opened: false,
            expected_slots: summary.expected_slots,
            error_code: None,
            error_message: None,
        });
    }

    let (final_path, sliced_in_dispatch, slicer_backend) = if need_slice {
        let td = tempfile::Builder::new()
            .prefix("m3f-connect-slice-")
            .tempdir()
            .map_err(|e| format!("failed to create connect slice tempdir: {e}"))?;
        let (sliced_tmp, backend) = slice_plate_for_dispatch(
            &opts.archive_path,
            opts.plate_id,
            opts.slicer_bin.as_deref(),
            opts.timeout_secs,
            td.path(),
        )?;
        if let Some(parent) = target_gcode_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "failed to create Bambu Connect output dir {}: {e}",
                    parent.display()
                )
            })?;
        }
        std::fs::copy(&sliced_tmp, &target_gcode_path).map_err(|e| {
            format!(
                "failed to persist sliced .gcode.3mf to {}: {e}",
                target_gcode_path.display()
            )
        })?;
        let canon = crate::io_util::canonicalize_clean(&target_gcode_path);
        (canon, true, Some(backend.display_label()))
    } else {
        (abs_input, false, None)
    };

    let final_uri = build_bambu_connect_uri(&final_path, &clean_name);
    let opened = if opts.open_gui {
        open_uri_in_os(&final_uri)?
    } else {
        false
    };

    Ok(ConnectDispatchReport {
        ok: true,
        mode: "connect".into(),
        dry_run: false,
        archive_path: opts.archive_path.clone(),
        plate_id: opts.plate_id,
        audit_checked,
        audit_passed,
        audit_failures,
        sliced_in_dispatch,
        slicer_backend,
        sliced_gcode_3mf_path: final_path,
        connect_uri: final_uri,
        opened,
        expected_slots: summary.expected_slots,
        error_code: None,
        error_message: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bambu_connect_uri_encodes_spaces_and_cjk_cleanly() {
        let uri = build_bambu_connect_uri(
            Path::new("/Users/me/My Prints/测试件 p1.gcode.3mf"),
            "测试件 p1",
        );
        assert!(uri.starts_with("bambu-connect://import-file?path=%2FUsers%2Fme%2FMy%20Prints%2F"));
        assert!(uri.contains("&name=%E6%B5%8B%E8%AF%95%E4%BB%B6%20p1&version=1.0.0"));
    }
}
