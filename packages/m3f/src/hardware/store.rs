//! Persistent hardware profile storage, layered resolution (CLI flags -> project config
//! -> user profile), fail-closed missing-hardware interrogation, and interactive TTY wizard.

use std::collections::BTreeMap;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cli::ui::{
    header_lines, hint_line, kv_line, ok_line, paint, section_heading, warn_line,
};
use crate::hardware::catalog::{
    BuildPlateSpec, HotendSpec, PrinterSpec, builtin_hotends, builtin_plates, builtin_printers,
    find_hotend, find_plate, find_printer, infer_hotend_from_baseline,
};
use crate::i18n::{Lang, config_dir, stdout_allows_color};
use crate::io_util::{read_bounded_utf8, write_file_atomic};
use crate::physics::print_readiness::{
    find_project_readiness_manifest, load_print_readiness_manifest,
};

pub const HARDWARE_STORE_SCHEMA_VERSION: u32 = 1;
const MAX_HARDWARE_CONFIG_BYTES: usize = 2 * 1024 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedHardwareProfile {
    pub printer_id: String,
    pub hotend_id: String,
    pub plate_id: String,
    #[serde(default)]
    pub enclosure_state: Option<String>,
    /// Whether an optional left auxiliary part-cooling fan (`M106 P10`, e.g. P2S) is installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub left_aux_fan_installed: Option<bool>,
    /// Whether the external chamber exhaust fan/duct kit (`M106 P3` / `M142`) is installed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_exhaust_kit: Option<bool>,
    /// Mirrors Bambu P2S firmware flag `ventobox_replace_aux1_fan_flag`: when `true`, the left
    /// auxiliary fan channel (`M106 P10`) is replaced by a filtration/exhaust module.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ventobox_replaces_left_aux: Option<bool>,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HardwareStore {
    #[serde(default = "default_schema_ver")]
    pub schema_version: u32,
    #[serde(default)]
    pub active_profile: Option<String>,
    #[serde(default)]
    pub profiles: BTreeMap<String, SavedHardwareProfile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub custom_printers: Vec<PrinterSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub custom_hotends: Vec<HotendSpec>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub custom_plates: Vec<BuildPlateSpec>,
}

fn default_schema_ver() -> u32 {
    HARDWARE_STORE_SCHEMA_VERSION
}

/// Project-level `.m3f.json` hardware declaration (optional, checked in CWD and ancestor dirs).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ProjectHardwareFile {
    #[serde(default)]
    pub printer: Option<String>,
    #[serde(default)]
    pub hotend: Option<String>,
    #[serde(default)]
    pub plate: Option<String>,
    #[serde(default)]
    pub enclosure_state: Option<String>,
    #[serde(default)]
    pub left_aux_fan_installed: Option<bool>,
    #[serde(default)]
    pub external_exhaust_kit: Option<bool>,
    #[serde(default)]
    pub ventobox_replaces_left_aux: Option<bool>,
    #[serde(default)]
    pub profile: Option<String>,
}

/// Fully resolved concrete machine hardware used by `build`, `solve`, and `audit`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolvedHardware {
    pub printer: PrinterSpec,
    pub hotend: HotendSpec,
    pub plate: BuildPlateSpec,
    pub enclosure_state: String,
    /// Effective left auxiliary fan (`M106 P10`) hardware installation state.
    #[serde(default)]
    pub left_aux_fan_installed: bool,
    /// Effective external exhaust fan/duct (`M106 P3` / `M142`) installation state.
    #[serde(default)]
    pub external_exhaust_kit: bool,
    /// Effective `ventobox_replace_aux1_fan_flag` state (disables left aux `M106 P10` when true).
    #[serde(default)]
    pub ventobox_replaces_left_aux: bool,
    /// Provenance string describing where this hardware config came from
    /// (e.g. `cli_flags`, `profile:default`, `project:.m3f.json`, `project:docs/print_readiness.json`).
    pub source: String,
}

impl ResolvedHardware {
    /// Returns `true` when the machine physically has an active left auxiliary cooling fan
    /// (`M106 P10`) that is not displaced by a Ventobox / filtration module.
    #[must_use]
    pub fn effective_left_aux_available(&self) -> bool {
        self.printer.supports_left_aux_fan
            && self.left_aux_fan_installed
            && !self.ventobox_replaces_left_aux
    }
}

/// Explicit CLI / manifest overrides passed to hardware resolution.
#[derive(Debug, Clone, Default)]
pub struct HardwareResolveRequest<'a> {
    pub printer: Option<&'a str>,
    pub hotend: Option<&'a str>,
    pub plate: Option<&'a str>,
    pub nozzle_diameter_mm: Option<f64>,
    pub enclosure_state: Option<&'a str>,
    pub left_aux_fan_installed: Option<bool>,
    pub external_exhaust_kit: Option<bool>,
    pub ventobox_replaces_left_aux: Option<bool>,
    pub profile_name: Option<&'a str>,
    pub context_path: Option<&'a Path>,
    pub project_hint_dir: Option<&'a Path>,
}

/// Structured missing-hardware payload returned when fail-closed (`NEEDS_PREREQUISITES`, exit code 3).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MissingHardwareReport {
    pub missing_fields: Vec<String>,
    pub message_zh: String,
    pub message_en: String,
    pub setup_command: String,
    pub flags_example: String,
    pub available_printers: Vec<String>,
    pub available_hotends: Vec<String>,
    pub available_plates: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum HardwareResolution {
    Resolved(Box<ResolvedHardware>),
    NeedsSetup(MissingHardwareReport),
}

/// Resolve the persistent hardware store path (`$M3F_CONFIG_DIR/hardware.json` or `~/.config/m3f/hardware.json`).
#[must_use]
pub fn hardware_config_path() -> Option<PathBuf> {
    if let Ok(override_dir) = std::env::var("M3F_CONFIG_DIR") {
        let trimmed = override_dir.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed).join("hardware.json"));
        }
    }
    config_dir().map(|d| d.join("hardware.json"))
}

/// Load user's persistent hardware profile store (returns empty default if not yet created).
pub fn load_hardware_store() -> Result<HardwareStore, String> {
    let Some(path) = hardware_config_path() else {
        return Ok(HardwareStore::default());
    };
    if !path.is_file() {
        return Ok(HardwareStore::default());
    }
    let raw = read_bounded_utf8(&path, MAX_HARDWARE_CONFIG_BYTES)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    serde_json::from_str::<HardwareStore>(&raw)
        .map_err(|e| format!("invalid hardware config JSON in {}: {e}", path.display()))
}

/// Atomically persist user's hardware profile store to disk.
pub fn save_hardware_store(store: &HardwareStore) -> Result<PathBuf, String> {
    let path = hardware_config_path()
        .ok_or_else(|| "cannot resolve user config directory for m3f hardware.json".to_string())?;
    let mut payload = serde_json::to_string_pretty(store)
        .map_err(|e| format!("failed to serialize hardware store: {e}"))?;
    payload.push('\n');
    write_file_atomic(&path, payload.as_bytes())?;
    Ok(path)
}

fn find_project_m3f_json(start: &Path) -> Option<PathBuf> {
    let cur = crate::io_util::canonicalize_clean(start);
    let dir = if cur.is_file() {
        cur.parent().unwrap_or(&cur)
    } else {
        cur.as_path()
    };
    for anc in dir.ancestors() {
        let cand = anc.join(".m3f.json");
        if cand.is_file() {
            return Some(cand);
        }
        if anc.join(".git").exists() {
            break;
        }
    }
    None
}

#[derive(Default)]
struct ProjectHardwareHints {
    printer: Option<PrinterSpec>,
    hotend: Option<HotendSpec>,
    plate: Option<BuildPlateSpec>,
    enclosure: Option<String>,
    left_aux: Option<bool>,
    exhaust_kit: Option<bool>,
    ventobox_replaces_left_aux: Option<bool>,
    source: Option<String>,
}

fn load_project_hardware_hints(
    context_path: Option<&Path>,
    project_hint_dir: Option<&Path>,
    store: &HardwareStore,
) -> ProjectHardwareHints {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let search_root = project_hint_dir.unwrap_or(&cwd);

    // 1. `.m3f.json` in project directory or ancestors
    if let Some(m3f_json) = find_project_m3f_json(search_root)
        && let Ok(raw) = read_bounded_utf8(&m3f_json, 256 * 1024)
        && let Ok(cfg) = serde_json::from_str::<ProjectHardwareFile>(&raw)
    {
        let mut p = cfg
            .printer
            .as_deref()
            .and_then(|s| find_printer(s, &store.custom_printers));
        let mut h = cfg
            .hotend
            .as_deref()
            .and_then(|s| find_hotend(s, &store.custom_hotends));
        let mut pl = cfg
            .plate
            .as_deref()
            .and_then(|s| find_plate(s, &store.custom_plates));
        let mut enc = cfg.enclosure_state.clone();
        let mut left_aux = cfg.left_aux_fan_installed;
        let mut exhaust_kit = cfg.external_exhaust_kit;
        let mut ventobox = cfg.ventobox_replaces_left_aux;
        if let Some(ref prof_name) = cfg.profile
            && let Some(saved) = store.profiles.get(prof_name)
        {
            if p.is_none() {
                p = find_printer(&saved.printer_id, &store.custom_printers);
            }
            if h.is_none() {
                h = find_hotend(&saved.hotend_id, &store.custom_hotends);
            }
            if pl.is_none() {
                pl = find_plate(&saved.plate_id, &store.custom_plates);
            }
            if enc.is_none() {
                enc = saved.enclosure_state.clone();
            }
            if left_aux.is_none() {
                left_aux = saved.left_aux_fan_installed;
            }
            if exhaust_kit.is_none() {
                exhaust_kit = saved.external_exhaust_kit;
            }
            if ventobox.is_none() {
                ventobox = saved.ventobox_replaces_left_aux;
            }
        }
        if p.is_some() || h.is_some() || pl.is_some() {
            return ProjectHardwareHints {
                printer: p,
                hotend: h,
                plate: pl,
                enclosure: enc,
                left_aux,
                exhaust_kit,
                ventobox_replaces_left_aux: ventobox,
                source: Some(format!("project:{}", m3f_json.display())),
            };
        }
    }

    // 2. Explicit `--context` or project `docs/print_readiness.json` (`printer_baseline`)
    let readiness_path = context_path
        .map(Path::to_path_buf)
        .filter(|p| p.is_file())
        .or_else(|| find_project_readiness_manifest(Some(search_root)));
    if let Some(rpath) = readiness_path
        && let Ok(manifest) = load_print_readiness_manifest(&rpath)
    {
        let b = &manifest.printer_baseline;
        let p = find_printer(&b.printer_model, &store.custom_printers);
        let h = infer_hotend_from_baseline(
            &b.nozzle_material,
            b.nozzle_diameter_mm,
            &b.nozzle_volume_type,
            &store.custom_hotends,
        );
        let pl = find_plate(&b.bed_type, &store.custom_plates);
        let enc = manifest
            .shop_floor_context
            .get("enclosure_state")
            .and_then(Value::as_str)
            .map(str::to_string);
        let left_aux = manifest
            .shop_floor_context
            .get("left_aux_fan_installed")
            .and_then(Value::as_bool);
        let exhaust_kit = manifest
            .shop_floor_context
            .get("external_exhaust_kit")
            .and_then(Value::as_bool);
        let ventobox = manifest
            .shop_floor_context
            .get("ventobox_replaces_left_aux")
            .and_then(Value::as_bool);
        if p.is_some() || h.is_some() || pl.is_some() {
            return ProjectHardwareHints {
                printer: p,
                hotend: h,
                plate: pl,
                enclosure: enc,
                left_aux,
                exhaust_kit,
                ventobox_replaces_left_aux: ventobox,
                source: Some(format!("readiness:{}", rpath.display())),
            };
        }
    }

    ProjectHardwareHints::default()
}

/// Resolve machine hardware strictly without silent single-printer hardcoding.
///
/// Precedence:
/// 1. Explicit CLI flags / manifest fields (`--printer`, `--hotend`, `--plate`)
/// 2. Named `--profile <name>` from `~/.config/m3f/hardware.json`
/// 3. Project `.m3f.json` or `docs/print_readiness.json` (`printer_baseline`)
/// 4. User's persisted active profile in `~/.config/m3f/hardware.json`
pub fn resolve_hardware_profile(
    req: &HardwareResolveRequest<'_>,
) -> Result<HardwareResolution, String> {
    let store = load_hardware_store()?;

    let mut printer: Option<PrinterSpec> = None;
    let mut hotend: Option<HotendSpec> = None;
    let mut plate: Option<BuildPlateSpec> = None;
    let mut enclosure: Option<String> = None;
    let mut left_aux: Option<bool> = req.left_aux_fan_installed;
    let mut exhaust_kit: Option<bool> = req.external_exhaust_kit;
    let mut ventobox: Option<bool> = req.ventobox_replaces_left_aux;
    let mut sources: Vec<String> = Vec::new();

    // Validate explicit flags immediately so typos never silently fall back
    if let Some(pq) = req.printer {
        let p = find_printer(pq, &store.custom_printers).ok_or_else(|| {
            let ids: Vec<String> = builtin_printers().into_iter().map(|x| x.id).collect();
            format!(
                "unknown printer '{pq}'. Run `m3f hardware list --printers` (available: {})",
                ids.join(", ")
            )
        })?;
        printer = Some(p);
        sources.push("cli:--printer".into());
    }
    if let Some(hq) = req.hotend {
        let h = find_hotend(hq, &store.custom_hotends).ok_or_else(|| {
            let ids: Vec<String> = builtin_hotends().into_iter().map(|x| x.id).collect();
            format!(
                "unknown hotend '{hq}'. Run `m3f hardware list --hotends` (available: {})",
                ids.join(", ")
            )
        })?;
        hotend = Some(h);
        sources.push("cli:--hotend".into());
    }
    if let Some(plq) = req.plate {
        let pl = find_plate(plq, &store.custom_plates).ok_or_else(|| {
            let ids: Vec<String> = builtin_plates().into_iter().map(|x| x.id).collect();
            format!(
                "unknown build plate '{plq}'. Run `m3f hardware list --plates` (available: {})",
                ids.join(", ")
            )
        })?;
        plate = Some(pl);
        sources.push("cli:--plate".into());
    }
    if let Some(eq) = req.enclosure_state {
        enclosure = Some(eq.to_string());
    }

    // Layer 2: explicit `--profile <name>`
    if let Some(pname) = req.profile_name {
        let saved = store.profiles.get(pname).ok_or_else(|| {
            let names: Vec<&String> = store.profiles.keys().collect();
            format!(
                "hardware profile '{pname}' not found (saved: {:?}). Run `m3f hardware show` or `m3f init`.",
                names
            )
        })?;
        if printer.is_none() {
            printer = find_printer(&saved.printer_id, &store.custom_printers);
        }
        if hotend.is_none() {
            hotend = find_hotend(&saved.hotend_id, &store.custom_hotends);
        }
        if plate.is_none() {
            plate = find_plate(&saved.plate_id, &store.custom_plates);
        }
        if enclosure.is_none() {
            enclosure = saved.enclosure_state.clone();
        }
        if left_aux.is_none() {
            left_aux = saved.left_aux_fan_installed;
        }
        if exhaust_kit.is_none() {
            exhaust_kit = saved.external_exhaust_kit;
        }
        if ventobox.is_none() {
            ventobox = saved.ventobox_replaces_left_aux;
        }
        sources.push(format!("profile:{pname}"));
    }

    // Layer 3: project-level `.m3f.json` or `docs/print_readiness.json`
    if printer.is_none() || hotend.is_none() || plate.is_none() {
        let hints = load_project_hardware_hints(req.context_path, req.project_hint_dir, &store);
        let mut used_proj = false;
        if printer.is_none() && hints.printer.is_some() {
            printer = hints.printer;
            used_proj = true;
        }
        if hotend.is_none() && hints.hotend.is_some() {
            hotend = hints.hotend;
            used_proj = true;
        }
        if plate.is_none() && hints.plate.is_some() {
            plate = hints.plate;
            used_proj = true;
        }
        if enclosure.is_none() && hints.enclosure.is_some() {
            enclosure = hints.enclosure;
        }
        if left_aux.is_none() && hints.left_aux.is_some() {
            left_aux = hints.left_aux;
        }
        if exhaust_kit.is_none() && hints.exhaust_kit.is_some() {
            exhaust_kit = hints.exhaust_kit;
        }
        if ventobox.is_none() && hints.ventobox_replaces_left_aux.is_some() {
            ventobox = hints.ventobox_replaces_left_aux;
        }
        if used_proj && let Some(s) = hints.source {
            sources.push(s);
        }
    }

    // Layer 4: user's persisted default active profile
    if (printer.is_none()
        || hotend.is_none()
        || plate.is_none()
        || left_aux.is_none()
        || exhaust_kit.is_none()
        || ventobox.is_none())
        && let Some(ref active_name) = store.active_profile
        && let Some(saved) = store.profiles.get(active_name)
    {
        let mut used_active = false;
        if printer.is_none() {
            printer = find_printer(&saved.printer_id, &store.custom_printers);
            used_active |= printer.is_some();
        }
        if hotend.is_none() {
            hotend = find_hotend(&saved.hotend_id, &store.custom_hotends);
            used_active |= hotend.is_some();
        }
        if plate.is_none() {
            plate = find_plate(&saved.plate_id, &store.custom_plates);
            used_active |= plate.is_some();
        }
        if enclosure.is_none() {
            enclosure = saved.enclosure_state.clone();
        }
        if left_aux.is_none() {
            left_aux = saved.left_aux_fan_installed;
        }
        if exhaust_kit.is_none() {
            exhaust_kit = saved.external_exhaust_kit;
        }
        if ventobox.is_none() {
            ventobox = saved.ventobox_replaces_left_aux;
        }
        if used_active {
            sources.push(format!("active_profile:{active_name}"));
        }
    }

    // Apply explicit `--nozzle <mm>` diameter override if hotend resolved
    if let (Some(h), Some(d)) = (&mut hotend, req.nozzle_diameter_mm)
        && d.is_finite()
        && d > 0.0
        && (h.diameter_mm - d).abs() > 0.01
    {
        h.diameter_mm = d;
        h.abrasive_safe = h.hardness_hrc >= 50 && d >= 0.4;
    }

    let mut missing = Vec::new();
    if printer.is_none() {
        missing.push("printer".to_string());
    }
    if hotend.is_none() {
        missing.push("hotend".to_string());
    }
    if plate.is_none() {
        missing.push("plate".to_string());
    }

    if !missing.is_empty() {
        return Ok(HardwareResolution::NeedsSetup(MissingHardwareReport {
            missing_fields: missing.clone(),
            message_zh: format!(
                "尚未配置打印机硬件信息 (缺少: {}), 为避免物理参数与切片预设失真, m3f 拒绝静默猜测机型",
                missing.join(", ")
            ),
            message_en: format!(
                "Machine hardware profile is not configured (missing: {}). m3f refuses to silently assume a printer/nozzle/plate.",
                missing.join(", ")
            ),
            setup_command:
                "m3f init  # or: m3f hardware set --printer <id> --hotend <id> --plate <id>".into(),
            flags_example:
                "--printer bambu_p2s --hotend bambu_tungsten_carbide_04 --plate engineering_plate"
                    .into(),
            available_printers: builtin_printers().into_iter().map(|p| p.id).collect(),
            available_hotends: builtin_hotends().into_iter().map(|h| h.id).collect(),
            available_plates: builtin_plates().into_iter().map(|p| p.id).collect(),
        }));
    }

    let printer = printer.unwrap();
    let hotend = hotend.unwrap();
    let plate = plate.unwrap();
    let enclosure_state = enclosure.unwrap_or_else(|| printer.default_enclosure_state.clone());
    let left_aux_fan_installed =
        left_aux.unwrap_or(printer.default_left_aux_fan_installed) && printer.supports_left_aux_fan;
    let external_exhaust_kit =
        exhaust_kit.unwrap_or(printer.default_external_exhaust_kit) && printer.has_exhaust_fan;
    let ventobox_replaces_left_aux = ventobox.unwrap_or(false) && printer.supports_left_aux_fan;
    let source = if sources.is_empty() {
        "resolved".to_string()
    } else {
        sources.join("+")
    };

    Ok(HardwareResolution::Resolved(Box::new(ResolvedHardware {
        printer,
        hotend,
        plate,
        enclosure_state,
        left_aux_fan_installed,
        external_exhaust_kit,
        ventobox_replaces_left_aux,
        source,
    })))
}

/// Interactive terminal wizard (`m3f init` / first-run onboarding when stdin+stderr are TTY).
/// Guides the user through selecting printer, hotend/nozzle, and build plate, shows the
/// verified physical capability card, and persists the profile to `~/.config/m3f/hardware.json`.
pub fn run_interactive_hardware_wizard(
    profile_name: &str,
    lang: Lang,
) -> Result<ResolvedHardware, String> {
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Err(lang
            .pick(
                "当前不是交互式终端, 请使用 `m3f hardware set --printer <id> --hotend <id> --plate <id>` 配置硬件",
                "Non-interactive terminal detected. Use `m3f hardware set --printer <id> --hotend <id> --plate <id>`.",
            )
            .to_string());
    }
    let color = stdout_allows_color();
    let mut store = load_hardware_store()?;
    let printers = builtin_printers();
    let hotends = builtin_hotends();
    let plates = builtin_plates();

    let mut out = io::stderr();
    for line in header_lines(
        lang.pick("硬件配置向导", "Hardware Setup Wizard"),
        &format!("profile: {profile_name}"),
        Some(lang.pick(
            "只需设置一次, 精确硬件物理参数将持久化供 build / solve / audit 自动运算",
            "Set once — verified machine specs persist locally for build / solve / audit",
        )),
        color,
        lang,
    ) {
        let _ = writeln!(out, "{line}");
    }

    // Step 1: Printer
    let _ = writeln!(
        out,
        "{}",
        section_heading(lang.pick("1/3 选择打印机型号", "1/3 Select Printer"), color)
    );
    for (idx, p) in printers.iter().enumerate() {
        let _ = writeln!(
            out,
            "    {:>2}. {:<22} {}  ({:.0}×{:.0}×{:.0} mm · 喷嘴 {:.0}°C · 热床 {:.0}°C)",
            idx + 1,
            paint(&p.model, "1", color),
            paint(&p.id, "2", color),
            p.build_volume_mm[0],
            p.build_volume_mm[1],
            p.build_volume_mm[2],
            p.max_nozzle_temp_c,
            p.max_bed_temp_c,
        );
    }
    let printer = prompt_pick(
        &mut out,
        lang.pick(
            "输入编号或机型 ID [1]: ",
            "Enter number or printer ID [1]: ",
        ),
        &printers,
        |q| find_printer(q, &store.custom_printers),
        lang,
    )?;

    // Step 2: Hotend / Nozzle
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "{}",
        section_heading(
            lang.pick("2/3 选择热端 / 喷嘴规格", "2/3 Select Hotend / Nozzle"),
            color
        )
    );
    for (idx, h) in hotends.iter().enumerate() {
        let lbl = match lang {
            Lang::Zh => &h.label_zh,
            Lang::En => &h.label_en,
        };
        let cf_tag = if h.abrasive_safe {
            paint("CF✓", "32", color)
        } else {
            paint("非耐磨", "33", color)
        };
        let _ = writeln!(
            out,
            "    {:>2}. {}  {}  [{} · {:.0} W/m·K · {:.0} mm³/s · {cf_tag}]",
            idx + 1,
            paint(lbl, "1", color),
            paint(&h.id, "2", color),
            h.hardness_label,
            h.thermal_conductivity_w_mk,
            h.max_volumetric_flow_mm3s,
        );
    }
    let hotend = prompt_pick(
        &mut out,
        lang.pick("输入编号或热端 ID [1]: ", "Enter number or hotend ID [1]: "),
        &hotends,
        |q| find_hotend(q, &store.custom_hotends),
        lang,
    )?;

    // Step 3: Build Plate
    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "{}",
        section_heading(lang.pick("3/3 选择打印板", "3/3 Select Build Plate"), color)
    );
    for (idx, pl) in plates.iter().enumerate() {
        let lbl = match lang {
            Lang::Zh => &pl.label_zh,
            Lang::En => &pl.label_en,
        };
        let _ = writeln!(
            out,
            "    {:>2}. {}  {}  (上限 {:.0}°C)",
            idx + 1,
            paint(lbl, "1", color),
            paint(&pl.id, "2", color),
            pl.max_bed_temp_c,
        );
    }
    let plate = prompt_pick(
        &mut out,
        lang.pick(
            "输入编号或打印板 ID [1]: ",
            "Enter number or plate ID [1]: ",
        ),
        &plates,
        |q| find_plate(q, &store.custom_plates),
        lang,
    )?;

    let saved = SavedHardwareProfile {
        printer_id: printer.id.clone(),
        hotend_id: hotend.id.clone(),
        plate_id: plate.id.clone(),
        enclosure_state: Some(printer.default_enclosure_state.clone()),
        left_aux_fan_installed: Some(printer.default_left_aux_fan_installed),
        external_exhaust_kit: Some(printer.default_external_exhaust_kit),
        ventobox_replaces_left_aux: Some(false),
        notes: String::new(),
    };
    store.profiles.insert(profile_name.to_string(), saved);
    store.active_profile = Some(profile_name.to_string());
    let path = save_hardware_store(&store)?;

    let resolved = ResolvedHardware {
        enclosure_state: printer.default_enclosure_state.clone(),
        left_aux_fan_installed: printer.default_left_aux_fan_installed,
        external_exhaust_kit: printer.default_external_exhaust_kit,
        ventobox_replaces_left_aux: false,
        printer,
        hotend,
        plate,
        source: format!("active_profile:{profile_name}"),
    };

    let _ = writeln!(out);
    let _ = writeln!(
        out,
        "{}",
        ok_line(
            &match lang {
                Lang::Zh => format!("硬件配置已持久化至 {}", path.display()),
                Lang::En => format!("Hardware profile saved to {}", path.display()),
            },
            color
        )
    );
    let _ = writeln!(out, "{}", format_hardware_summary(&resolved, lang, color));
    Ok(resolved)
}

fn prompt_pick<T: Clone, F: Fn(&str) -> Option<T>>(
    out: &mut impl Write,
    prompt: &str,
    items: &[T],
    lookup: F,
    lang: Lang,
) -> Result<T, String> {
    let stdin = io::stdin();
    let mut line = String::new();
    for _ in 0..5 {
        let _ = write!(out, "\n  {prompt}");
        let _ = out.flush();
        line.clear();
        stdin
            .read_line(&mut line)
            .map_err(|e| format!("failed to read input: {e}"))?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return Ok(items[0].clone());
        }
        if let Ok(n) = trimmed.parse::<usize>()
            && n >= 1
            && n <= items.len()
        {
            return Ok(items[n - 1].clone());
        }
        if let Some(hit) = lookup(trimmed) {
            return Ok(hit);
        }
        let _ = writeln!(
            out,
            "  {}",
            lang.pick(
                "输入无效, 请输入列表编号或合法 ID。",
                "Invalid selection. Enter a list number or valid ID."
            )
        );
    }
    Err(lang
        .pick(
            "输入重试次数过多, 已取消硬件配置",
            "Too many invalid attempts; setup aborted.",
        )
        .to_string())
}

/// Format a crisp human-readable summary card of a resolved hardware setup.
#[must_use]
pub fn format_hardware_summary(hw: &ResolvedHardware, lang: Lang, color: bool) -> String {
    let lw = match lang {
        Lang::Zh => 12,
        Lang::En => 14,
    };
    let mut lines = Vec::new();
    let vol = format!(
        "{:.0} × {:.0} × {:.0} mm",
        hw.printer.build_volume_mm[0], hw.printer.build_volume_mm[1], hw.printer.build_volume_mm[2]
    );
    let kin = match lang {
        Lang::Zh => hw.printer.kinematics.label_zh(),
        Lang::En => hw.printer.kinematics.label_en(),
    };
    let chm = match lang {
        Lang::Zh => hw.printer.chamber_type.label_zh(),
        Lang::En => hw.printer.chamber_type.label_en(),
    };
    let glue = match lang {
        Lang::Zh => hw.plate.glue_policy.label_zh(),
        Lang::En => hw.plate.glue_policy.label_en(),
    };
    match lang {
        Lang::Zh => {
            lines.push(kv_line(
                "打印机",
                &format!("{} ({}) · {vol} · {kin}", hw.printer.model, hw.printer.id),
                lw,
                color,
            ));
            lines.push(kv_line(
                "热端与喷嘴",
                &format!(
                    "{} ({}) · {} · {:.0} W/m·K · {:.0} mm³/s · 最高 {:.0}°C",
                    hw.hotend.label_zh,
                    hw.hotend.id,
                    hw.hotend.hardness_label,
                    hw.hotend.thermal_conductivity_w_mk,
                    hw.hotend.max_volumetric_flow_mm3s,
                    hw.hotend.max_temp_c.min(hw.printer.max_nozzle_temp_c),
                ),
                lw,
                color,
            ));
            lines.push(kv_line(
                "打印板",
                &format!(
                    "{} ({}) · 上限 {:.0}°C · {glue}",
                    hw.plate.display_name(true),
                    hw.plate.id,
                    hw.plate.max_bed_temp_c.min(hw.printer.max_bed_temp_c),
                ),
                lw,
                color,
            ));
            let enc_label = crate::cli::solve_ui::loc_enclosure(&hw.enclosure_state, Lang::Zh);
            lines.push(kv_line(
                "腔体与温控",
                &format!(
                    "{chm} (最高 {:.0}°C) · 当前状态 {enc_label} · 最大加速度 {:.0} mm/s²",
                    hw.printer.max_chamber_temp_c, hw.printer.max_accel_mm_s2
                ),
                lw,
                color,
            ));
            let duct_lbl = hw.printer.airduct_architecture.label_zh();
            let left_aux_lbl = if !hw.printer.supports_left_aux_fan {
                "不支持"
            } else if hw.ventobox_replaces_left_aux {
                "被过滤/外排模块占用 (关闭)"
            } else if hw.left_aux_fan_installed {
                "已加装 (M106 P10 可用)"
            } else {
                "未加装 (关闭)"
            };
            let exh_lbl = if !hw.printer.has_exhaust_fan {
                "无"
            } else if hw.external_exhaust_kit {
                "已启用"
            } else {
                "未装外排套件"
            };
            lines.push(kv_line(
                "风道与风扇",
                &format!("{duct_lbl} · 左辅助: {left_aux_lbl} · 外排: {exh_lbl}"),
                lw,
                color,
            ));
            lines.push(kv_line("配置来源", &hw.source, lw, color));
        }
        Lang::En => {
            lines.push(kv_line(
                "Printer",
                &format!("{} ({}) · {vol} · {kin}", hw.printer.model, hw.printer.id),
                lw,
                color,
            ));
            lines.push(kv_line(
                "Hotend",
                &format!(
                    "{} ({}) · {} · {:.0} W/mK · {:.0} mm3/s · max {:.0}C",
                    hw.hotend.label_en,
                    hw.hotend.id,
                    hw.hotend.hardness_label,
                    hw.hotend.thermal_conductivity_w_mk,
                    hw.hotend.max_volumetric_flow_mm3s,
                    hw.hotend.max_temp_c.min(hw.printer.max_nozzle_temp_c),
                ),
                lw,
                color,
            ));
            lines.push(kv_line(
                "Build Plate",
                &format!(
                    "{} ({}) · max {:.0}C · {glue}",
                    hw.plate.display_name(false),
                    hw.plate.id,
                    hw.plate.max_bed_temp_c.min(hw.printer.max_bed_temp_c),
                ),
                lw,
                color,
            ));
            let enc_label = crate::cli::solve_ui::loc_enclosure(&hw.enclosure_state, Lang::En);
            lines.push(kv_line(
                "Chamber",
                &format!(
                    "{chm} (max {:.0}C) · state {enc_label} · max accel {:.0} mm/s2",
                    hw.printer.max_chamber_temp_c, hw.printer.max_accel_mm_s2
                ),
                lw,
                color,
            ));
            let duct_lbl = hw.printer.airduct_architecture.label_en();
            let left_aux_lbl = if !hw.printer.supports_left_aux_fan {
                "unsupported"
            } else if hw.ventobox_replaces_left_aux {
                "replaced by filter/exhaust (off)"
            } else if hw.left_aux_fan_installed {
                "installed (M106 P10 active)"
            } else {
                "not installed (off)"
            };
            let exh_lbl = if !hw.printer.has_exhaust_fan {
                "none"
            } else if hw.external_exhaust_kit {
                "enabled"
            } else {
                "no exhaust kit"
            };
            lines.push(kv_line(
                "Airduct",
                &format!("{duct_lbl} · Left aux: {left_aux_lbl} · Exhaust: {exh_lbl}"),
                lw,
                color,
            ));
            lines.push(kv_line("Source", &hw.source, lw, color));
        }
    }
    lines.join("\n")
}

/// Format missing-hardware error block (human text) or structured JSON envelope (exit code 3).
#[must_use]
pub fn format_missing_hardware_text(
    rep: &MissingHardwareReport,
    lang: Lang,
    color: bool,
) -> String {
    let mut lines = Vec::new();
    lines.push(warn_line(
        match lang {
            Lang::Zh => &rep.message_zh,
            Lang::En => &rep.message_en,
        },
        color,
    ));
    lines.push(hint_line(
        &match lang {
            Lang::Zh => format!("交互向导(推荐, 设一次永久生效): {}", rep.setup_command),
            Lang::En => format!(
                "Interactive setup (recommended, saved once): {}",
                rep.setup_command
            ),
        },
        color,
    ));
    lines.push(hint_line(
        &match lang {
            Lang::Zh => format!("或单次传参: {}", rep.flags_example),
            Lang::En => format!("Or pass flags directly: {}", rep.flags_example),
        },
        color,
    ));
    lines.push(hint_line(
        match lang {
            Lang::Zh => "查看全部内置硬件精确参数库: m3f hardware list",
            Lang::En => "List all verified built-in hardware specs: m3f hardware list",
        },
        color,
    ));
    lines.join("\n")
}

#[must_use]
pub fn missing_hardware_to_json(rep: &MissingHardwareReport, lang: Lang) -> Value {
    let msg = match lang {
        Lang::Zh => &rep.message_zh,
        Lang::En => &rep.message_en,
    };
    json!({
        "ok": false,
        "verdict": "NEEDS_PREREQUISITES",
        "exit_code": 3,
        "error": {
            "code": "NEEDS_PREREQUISITES",
            "message": msg,
            "hint": rep.setup_command,
        },
        "missing_prerequisites": [
            {
                "question_id": "Q_HARDWARE_PROFILE",
                "category": "hardware",
                "blocking": true,
                "missing_fields": rep.missing_fields,
                "prompt": msg,
                "setup_command": rep.setup_command,
                "flags_example": rep.flags_example,
                "available_printers": rep.available_printers,
                "available_hotends": rep.available_hotends,
                "available_plates": rep.available_plates,
            }
        ]
    })
}
