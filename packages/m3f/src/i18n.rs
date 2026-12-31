//! Native bilingual (`zh` / `en`) localization, terminal color policy, and
//! bounded cross-platform config storage for `m3f`.
//!
//! Precedence matches the `clis` workspace `cli-i18n` contract:
//! `--lang` > `M3F_LANG` > `CLIS_LANG` > `<config_dir>/m3f/lang.json` > OS locale.

use std::env;
use std::io::IsTerminal;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use unicode_width::UnicodeWidthChar;

use crate::io_util::{read_bounded_utf8_nofollow, write_private_atomic};

/// Max bytes read from local config files (DoS / symlink safety guard).
const MAX_CONFIG_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Zh,
    En,
}

impl Lang {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Zh => "zh",
            Self::En => "en",
        }
    }

    #[must_use]
    pub fn parse_tag(raw: &str) -> Option<Self> {
        let norm = raw
            .trim()
            .split(['.', '@'])
            .next()
            .unwrap_or("")
            .replace('_', "-")
            .to_ascii_lowercase();
        if norm.is_empty() {
            return None;
        }
        if norm == "zh" || norm.starts_with("zh-") {
            return Some(Self::Zh);
        }
        if norm == "en" || norm.starts_with("en-") || norm == "c" || norm == "posix" {
            return Some(Self::En);
        }
        None
    }

    /// Pick localized string (zero post-hoc translation; source-native bilingual).
    #[must_use]
    pub const fn pick<'a>(self, zh: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::Zh => zh,
            Self::En => en,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LangPref {
    #[default]
    System,
    Zh,
    En,
}

impl LangPref {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let t = raw.trim().to_ascii_lowercase();
        match t.as_str() {
            "system" | "auto" => Some(Self::System),
            "zh" | "zh-cn" | "zh_cn" | "zh-hans" | "zh-hk" | "zh-tw" => Some(Self::Zh),
            "en" | "en-us" | "en_us" | "en-gb" => Some(Self::En),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Zh => "zh",
            Self::En => "en",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LangSource {
    Flag,
    ToolEnv,
    SuiteEnv,
    Config,
    System,
}

impl LangSource {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Flag => "flag",
            Self::ToolEnv => "tool-env",
            Self::SuiteEnv => "suite-env",
            Self::Config => "config",
            Self::System => "system",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedLang {
    pub locale: Lang,
    pub saved_preference: LangPref,
    pub source: LangSource,
}

#[derive(Debug, Serialize, Deserialize)]
struct LangConfigFile {
    lang: LangPref,
}

/// Cross-platform config directory:
/// `$XDG_CONFIG_HOME/m3f` -> (Windows `%APPDATA%\m3f`) -> `$HOME/.config/m3f` -> `$USERPROFILE/.config/m3f`.
#[must_use]
pub fn config_dir() -> Option<PathBuf> {
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME") {
        let t = xdg.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t).join("m3f"));
        }
    }
    #[cfg(target_os = "windows")]
    if let Ok(appdata) = env::var("APPDATA") {
        let t = appdata.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t).join("m3f"));
        }
    }
    if let Ok(home) = env::var("HOME") {
        let t = home.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t).join(".config").join("m3f"));
        }
    }
    if let Ok(up) = env::var("USERPROFILE") {
        let t = up.trim();
        if !t.is_empty() {
            return Some(PathBuf::from(t).join(".config").join("m3f"));
        }
    }
    None
}

#[must_use]
pub fn lang_config_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("lang.json"))
}

#[must_use]
pub fn read_saved_lang_pref() -> LangPref {
    let Some(path) = lang_config_path() else {
        return LangPref::System;
    };
    let Ok(raw) = read_bounded_utf8_nofollow(&path, MAX_CONFIG_BYTES) else {
        return LangPref::System;
    };
    serde_json::from_str::<LangConfigFile>(&raw)
        .map(|c| c.lang)
        .unwrap_or(LangPref::System)
}

pub fn save_lang_pref(pref: LangPref) -> Result<PathBuf, String> {
    let dir = config_dir().ok_or_else(|| "cannot resolve user config directory".to_string())?;
    let path = dir.join("lang.json");
    let body = serde_json::to_string_pretty(&LangConfigFile { lang: pref })
        .map_err(|e| format!("serialize lang config failed: {e}"))?;
    write_private_atomic(&path, format!("{body}\n").as_bytes())?;
    Ok(path)
}

#[must_use]
pub fn detect_system_locale() -> Lang {
    if let Ok(test_os) = env::var("CLIS_TEST_OS_LOCALE") {
        let t = test_os.trim();
        if !t.is_empty() {
            return Lang::parse_tag(t).unwrap_or(Lang::En);
        }
    }
    for key in ["LC_ALL", "LC_MESSAGES", "LANG", "AppleLocale"] {
        if let Ok(val) = env::var(key) {
            let trimmed = val.trim();
            if trimmed.is_empty() {
                continue;
            }
            let lower = trimmed.to_ascii_lowercase();
            if lower == "c" || lower == "posix" || lower.starts_with("c.") {
                return Lang::En;
            }
            return Lang::parse_tag(trimmed).unwrap_or(Lang::En);
        }
    }
    Lang::En
}

#[must_use]
pub fn resolve_lang_detail(cli_override: Option<LangPref>) -> ResolvedLang {
    let saved = read_saved_lang_pref();

    if let Some(pref) = cli_override {
        return match pref {
            LangPref::Zh => ResolvedLang {
                locale: Lang::Zh,
                saved_preference: saved,
                source: LangSource::Flag,
            },
            LangPref::En => ResolvedLang {
                locale: Lang::En,
                saved_preference: saved,
                source: LangSource::Flag,
            },
            LangPref::System => ResolvedLang {
                locale: detect_system_locale(),
                saved_preference: saved,
                source: LangSource::System,
            },
        };
    }

    if let Ok(v) = env::var("M3F_LANG")
        && let Some(pref) = LangPref::parse(&v)
    {
        return match pref {
            LangPref::Zh => ResolvedLang {
                locale: Lang::Zh,
                saved_preference: saved,
                source: LangSource::ToolEnv,
            },
            LangPref::En => ResolvedLang {
                locale: Lang::En,
                saved_preference: saved,
                source: LangSource::ToolEnv,
            },
            LangPref::System => ResolvedLang {
                locale: detect_system_locale(),
                saved_preference: saved,
                source: LangSource::System,
            },
        };
    }

    if let Ok(v) = env::var("CLIS_LANG")
        && let Some(pref) = LangPref::parse(&v)
    {
        return match pref {
            LangPref::Zh => ResolvedLang {
                locale: Lang::Zh,
                saved_preference: saved,
                source: LangSource::SuiteEnv,
            },
            LangPref::En => ResolvedLang {
                locale: Lang::En,
                saved_preference: saved,
                source: LangSource::SuiteEnv,
            },
            LangPref::System => ResolvedLang {
                locale: detect_system_locale(),
                saved_preference: saved,
                source: LangSource::System,
            },
        };
    }

    match saved {
        LangPref::Zh => ResolvedLang {
            locale: Lang::Zh,
            saved_preference: saved,
            source: LangSource::Config,
        },
        LangPref::En => ResolvedLang {
            locale: Lang::En,
            saved_preference: saved,
            source: LangSource::Config,
        },
        LangPref::System => ResolvedLang {
            locale: detect_system_locale(),
            saved_preference: saved,
            source: LangSource::System,
        },
    }
}

#[must_use]
pub fn resolve_lang(cli_override: Option<LangPref>) -> Lang {
    resolve_lang_detail(cli_override).locale
}

/// Color output guard honoring `NO_COLOR`, `TERM=dumb`, and TTY detection.
#[must_use]
pub fn stdout_allows_color() -> bool {
    if env::var_os("NO_COLOR").is_some() {
        return false;
    }
    if let Ok(term) = env::var("TERM")
        && term.trim().eq_ignore_ascii_case("dumb")
    {
        return false;
    }
    std::io::stdout().is_terminal()
}

/// East-Asian terminal display width (mirrors `lint-cli-contracts.ts`).
#[must_use]
pub fn display_width(text: &str) -> usize {
    text.chars()
        .map(|ch| {
            let cp = ch as u32;
            if cp < 32 || (0x7f..=0x9f).contains(&cp) {
                0
            } else {
                UnicodeWidthChar::width(ch).unwrap_or(1)
            }
        })
        .sum()
}

/// Returns true if `text` contains any CJK Unified Ideograph (`\u{3400}..\u{9FFF}` or `\u{F900}..\u{FAFF}`).
#[must_use]
pub fn contains_cjk(text: &str) -> bool {
    text.chars()
        .any(|c| ('\u{3400}'..='\u{9fff}').contains(&c) || ('\u{f900}'..='\u{faff}').contains(&c))
}

/// Canonical English summary catalog for deterministic 3MF / FDM gate codes.
#[must_use]
pub fn english_gate_family_summary(code: &str) -> Option<&'static str> {
    let prefix = code.split('-').next().unwrap_or(code);
    match code {
        "SCARF-VLH-01" => Some("Scarf seam clearance violated under variable layer height"),
        "SCARF-CF-01" => {
            Some("Carbon/glass-fiber scarf seam minimum start height clearance violated")
        }
        "SCARF-STICKY-02" => {
            Some("High-stickiness neat polymer scarf seam start height clearance below 24 um")
        }
        "SC-14" => Some("Scarf seam mid-ramp speed or cooling fan shock exceeded safe threshold"),
        "BRG-DWELL-01" => Some("Post-bridge dwell thermal penetration recovery speed violated"),
        "BRG-DWELL-02" => Some("Single-layer low-speed crawl dwell exceeded thermal budget"),
        "DRY-PROV-01" => {
            Some("Provisional drying window expired under conservative 23C/60%RH model")
        }
        "CAL-CONSIST-01" => {
            Some("Calibration ledger contradicts 3MF settings or physical verification note")
        }
        "PA-02" => Some("Missing or mismatched M900 K command in filament_start_gcode"),
        "AST-09" => {
            Some("High-stickiness deretraction speed or neat-polymer wipe/retract rule violated")
        }
        "AST-10" => Some("Excessive unwiped micro-island retractions in sliced G-code"),
        "AST-11" => Some("Excessive chained travel detour distance in sliced G-code"),
        "VLH-CHURN-01" => Some("Non-monotonic high-frequency VLH oscillation within 5 mm Z window"),
        "VLH-BUF-01" => Some("Variable layer height first-layer buffer height below 0.60 mm"),
        "VLH-SQZ-01" => {
            Some("Variable layer height thin-layer extrusion squeeze/aspect ratio exceeded")
        }
        "VLH-W-01" => Some("Variable layer height thin-layer line width exceeds safe threshold"),
        "VLH-STEP-01" => Some("Variable layer height step transition jump exceeds safe ratio"),
        "VLH-CF-MIN-01" => Some("Carbon-fiber minimum layer height floor violated"),
        "VLH-OWQ-01" => Some("Variable layer height outer-wall volumetric flow stability violated"),
        "CUSTOM-TDS-01" => Some("Custom filament nozzle temperature outside declared TDS window"),
        "CUSTOM-TDS-02" => Some("Custom filament volumetric speed exceeds declared TDS MVS cap"),
        "AIRDUCT-01" => Some(
            "Adaptive airduct temperature_vitrification mismatches material cooling vs chamber-retention mode",
        ),
        "AIRDUCT-02" => Some(
            "Adaptive airduct chamber_temperatures triggers wrong heating/exhaust branch on P2S",
        ),
        "AIRDUCT-03" => Some(
            "First-layer auxiliary/left-aux fan speed or ramp layer violates thermal-shock protection",
        ),
        "AIRDUCT-04" => Some(
            "Part sits within 35 mm of left auxiliary fan outlet under high aux cooling; shift right or cap <= 30%",
        ),
        "AIRDUCT-GC-01" => Some(
            "Sliced G-code M145 airduct mode conflicts with filament thermal class (cooling vs chamber retention)",
        ),
        "AIRDUCT-GC-02" => Some(
            "Sliced G-code emits low-temperature M142 exhaust cooling for a high-temp chamber-retention polymer",
        ),
        "CHAMBER-01" => Some("Chamber thermal creep risk for low-Tg filament in closed enclosure"),
        "CHAMBER-01-WARN" => {
            Some("Chamber temperature approaching upper heat-creep limit for low-Tg filament")
        }
        "CHAMBER-02" => {
            Some("Chamber warping/delamination risk for high-temp filament in open enclosure")
        }
        "CHAMBER-02-WARN" => Some(
            "Chamber temperature below 40 C warm-enclosure target; preheat bed before printing",
        ),
        "HDT-01" => {
            Some("Material HDT(0.45 MPa) safety margin below 10 K above service temperature")
        }
        "HDT-01-PROTOTYPE-EXEMPT" => Some(
            "Prototype fit-test exemption applied; material HDT is insufficient for functional hot service",
        ),
        "HDT-01-ELASTOMER" => Some(
            "Thermoplastic elastomer has no rigid HDT; verify compression set and creep at service temperature",
        ),
        "HULL-01" => Some("Benchy hull-line layer-time shrinkage jump ratio exceeded"),
        "PA-01" => Some("G-code Pressure Advance M900 K value outside calibrated material window"),
        "BYOBJ-01" | "BYOBJ-02" => Some("Print-by-object gantry clearance or collision violation"),
        "PLW-01" => Some("Top-shell pillowing risk (insufficient top layers or sparse infill)"),
        "MMU-01" | "MMU-02" | "MMU-03" => Some(
            "Multi-material thermal compatibility, flush volume, or prime-tower collision violation",
        ),
        "SUP-01" | "SUP-02" | "SUP-03" => {
            Some("Support interface material compatibility or top Z-distance violation")
        }
        "ARC-01" | "ARC-02" => Some("Arachne minimum line width below fiber-clogging floor"),
        "TML-01" => Some("Smooth timelapse nozzle oozing risk without prime tower"),
        "EFC-01" => Some("Elephant-foot compensation conflicts with CAD bed chamfer"),
        "SMF-01" => Some("Small-area flow compensation missing or out of bounds"),
        "VFA-01" => Some("Outer-wall speed falls inside CoreXY 2GT belt VFA resonance band"),
        "TSP-03" => Some(
            "Narrow/split curved ring top surface must use concentric pattern to avoid jagged diagonal monotonic zigzags",
        ),
        "TSP-04" => Some(
            "Multi-wall concentric ring requires object-level top_one_wall_type=\"not apply\" so top walls match seamless concentric bottom walls",
        ),
        "TSP-05" => Some(
            "Multi-wall annular shoulder leaves a near-closure crescent sliver (often from helical/multi-start thread bore variation); increase object-level wall_loops to close it cleanly",
        ),
        "SRF-GC-01" => Some(
            "Stage-2 top surface shattered into short high-angle monotonic zigzags; use object-level top_surface_pattern=\"concentric\" (+ top_one_wall_type=\"not apply\") only when TSP-01 allows concentric, or adjust infill_direction / top_surface_line_width / top layer height on M1_MONOTONIC_REQUIRED objects",
        ),
        "OHC-GC-01" => Some(
            "Single-layer part-cooling fan thrash burst exceeded threshold; adjust overhang fan threshold or simplify dense overhang transitions",
        ),
        "ENUM-01" => Some(
            "Exhaustive per-plate and per-object rule-domain audit coverage is incomplete (one or more objects missed an active static linter domain)",
        ),
        "ENUM-02" => Some(
            "3MF build-item / model_settings / mesh / layer_config_ranges 1-to-1 object bijection check failed (duplicate LCR ID, orphan build item, or missing mesh)",
        ),
        "ENUM-GC-01" => Some(
            "Stage-2 G-code per-object audit coverage is incomplete (fewer objects observed in sliced G-code than declared on plate)",
        ),
        "AST-08" => Some(
            "Outer-wall Spiral Lift swings outside the printed perimeter into open air on sticky/CF material, whipping whiskers and blobs onto the outer wall; switch to Slope Lift",
        ),
        "HSI-01" => Some(
            "Declared heat-set insert code is missing or not in the stock HEATSET_INSERT_CATALOG",
        ),
        "HSI-02" => Some(
            "Screw bore is sized for self-tapping plastic or mismatches the stock brass heat-set insert pilot diameter; convert to a stock heat-set insert bore",
        ),
        "HSI-03" => Some(
            "Heat-set insert bore depth, blind backing thickness, or coaxial reverse-pullthrough clearance step is insufficient",
        ),
        "HSI-04" => Some(
            "Heat-set insert radial boss wall thickness around the 36-azimuth perimeter is below the stock insert minimum",
        ),
        "HSI-05" => Some(
            "Effective wall_loops around the heat-set insert is below 3 perimeters; brass knurls would embed into hollow sparse infill",
        ),
        "HSI-06" => Some(
            "Self-tapping plastic screw mode is strictly forbidden; replace with stock brass knurled heat-set inserts",
        ),
        "PRV-06" => Some(
            "Fastener declaration sidecar (Metadata/hardware_kit_fasteners.config) is corrupted or mismatches provenance SHA-256",
        ),
        "NOZ-01" => Some(
            "Internal solid infill uses a self-crossing/non-monotonic pattern that builds colliding ridges prone to sticking to the nozzle flat",
        ),
        "NOZ-02" => Some(
            "Multi-carrier overlap, bottom solid flow ratio, wipe, or retract_lift_below allows excess buildup/scraping onto the hotend",
        ),
        "NOZ-03" => Some(
            "Sticky/CF filament allows unlifted surface travel scraping; enable Slope Lift >= 0.40 mm and retract_lift_below='0' or >= part top Z",
        ),
        "NOZ-04" => Some(
            "Effective solid/top-surface extrusion ratio exceeds anti-buildup ceiling (<= 1.05x), pushing excess melt onto the nozzle tip",
        ),
        "STR-08" => Some(
            "Normal-layer wall/solid line width is below the weld-neck strength floor (inner wall >= 1.00*D_n, outer/solid >= 0.95*D_n)",
        ),
        "VLH-SMOOTH-01" => Some(
            "Variable layer height transition exceeds continuity limits (step ratio <= 1.28x, |dH| <= 0.040 mm); insert cosine transition bands",
        ),
        "VLH-SMOOTH-02" => Some(
            "Outer wall speed (|dV| <= 16 mm/s) or line width (|dW| <= 0.050 mm) jumps sharply across a VLH transition",
        ),
        "VLH-SMOOTH-03" => {
            Some("Sliced G-code exhibits an abrupt cliff between adjacent variable layer heights")
        }
        "BTM-GAP-01" => Some(
            "Effective initial-layer flow ratio is below the bottom-wetting closure floor (CF >= 1.015, neat >= 1.005)",
        ),
        "BTM-GAP-02" => Some(
            "initial_layer_infill_speed exceeds 1.40x initial_layer_speed, causing short-stroke PA under-extrusion gaps",
        ),
        "SC-11" => Some(
            "CF filament scarf gap exceeds the tight fusion ceiling (<= 12%, target 8%-10%) under low flow ratio",
        ),
        "SC-12" => Some(
            "Thin-layer CF scarf step lift dz is below fiber-safe clearance; reduce seam_slope_steps to avoid grinding fibers",
        ),
        _ => match prefix {
            "NOZ" => Some("Nozzle buildup / hotend sticking prevention gate failed"),
            "BTM" => Some("Initial-layer bottom-fusion gap closure gate failed"),
            "HSI" => Some("Per-object heat-set insert screw-hole design audit failed"),
            "ENUM" => Some("Exhaustive per-plate/per-object 3MF audit coverage gate failed"),
            "AIRDUCT" => Some("Adaptive chamber airduct / 4-fan coherence gate failed"),
            "SC" => Some("Invisible scarf seam physics/carrier consistency gate failed"),
            "OHC" => Some("Overhang speed-cooling coupling gate failed"),
            "VLH" => Some("Variable layer height anti-buildup physics gate failed"),
            "BRG" => Some("Bridge rheology/sealing physics gate failed"),
            "STR" => Some("Structural slicing strength or embedded mesh integrity gate failed"),
            "AST" => Some("Anti-stringing retraction/travel gate failed"),
            "RPL" => Some("Initial-layer ripple/flow coupling gate failed"),
            "SRF" => Some("Top-surface quality / non-ironing finish gate failed"),
            "CHD" => Some("Concave hole chord-pulling safety factor gate failed"),
            "ILA" => Some("Interlayer thermal adhesion window gate failed"),
            "DLM" => Some("Thermo-elastic delamination safety factor gate failed"),
            "WRP" => Some("Thermal warping risk budget gate failed"),
            "TIP" => Some("Tall-part tipping stability / brim requirement gate failed"),
            "MLT" => Some("Minimum layer time cooling floor gate failed"),
            "LAY" => Some("Plate layout bounds / collision / forbidden-zone gate failed"),
            "DIM" => Some("Dimensional precision / thread layer-height gate failed"),
            "CFN" => Some("Hardened nozzle requirement for fiber-filled filament failed"),
            "PRV" => Some("3MF provenance / anti-dirty-resave fingerprint gate failed"),
            "SPD" => Some("Bounded safe-speed / acceleration envelope gate failed"),
            "TSP" => Some("Top-surface pattern physics decision-tree gate failed"),
            "BSP" => Some("Bottom-surface pattern physics decision-tree gate failed"),
            "IRN" => Some("Ironing carrier / scenario compatibility gate failed"),
            _ => None,
        },
    }
}

fn extract_first_gate_code(msg: &str) -> Option<&str> {
    for raw_tok in msg.split(|c: char| {
        c.is_whitespace() || matches!(c, '[' | ']' | '(' | ')' | ':' | ',' | ';' | '"' | '\'')
    }) {
        let tok = raw_tok.trim();
        if tok.len() >= 4
            && tok.contains('-')
            && tok.bytes().all(|b| {
                b.is_ascii_uppercase()
                    || b.is_ascii_digit()
                    || b == b'-'
                    || b == b'a'
                    || b == b'b'
                    || b == b'c'
            })
            && tok.bytes().next().is_some_and(|b| b.is_ascii_uppercase())
            && tok.bytes().any(|b| b.is_ascii_digit())
        {
            return Some(tok);
        }
    }
    None
}

/// Extract clean ASCII technical tokens (keys, numbers, paths, symbols) from a diagnostic string
/// so English diagnostics never lose quantitative engineering telemetry when stripping CJK prose.
fn extract_ascii_context(msg: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for tok in msg.split_whitespace() {
        let trimmed = tok.trim_matches(|c: char| {
            matches!(
                c,
                '。' | '，' | '；' | '：' | '（' | '）' | '、' | '「' | '」'
            )
        });
        if trimmed.is_empty() || contains_cjk(trimmed) {
            // Keep pure-ASCII inner pieces separated by CJK characters (e.g. "min_z=0.2" inside CJK sentence)
            let mut start: Option<usize> = None;
            for (idx, ch) in trimmed.char_indices() {
                let is_tech = ch.is_ascii() && !ch.is_ascii_control() && !matches!(ch, '"' | '\'');
                if is_tech {
                    if start.is_none() {
                        start = Some(idx);
                    }
                } else if let Some(s) = start.take() {
                    let piece = trimmed[s..idx]
                        .trim_matches(|c: char| matches!(c, '(' | ')' | ',' | ';' | ':' | '.'));
                    if piece.len() >= 2 && piece.bytes().any(|b| b.is_ascii_alphanumeric()) {
                        kept.push(piece);
                    }
                }
            }
            if let Some(s) = start {
                let piece = trimmed[s..]
                    .trim_matches(|c: char| matches!(c, '(' | ')' | ',' | ';' | ':' | '.'));
                if piece.len() >= 2 && piece.bytes().any(|b| b.is_ascii_alphanumeric()) {
                    kept.push(piece);
                }
            }
        } else {
            let mut clean = trimmed.trim_matches(|c: char| matches!(c, ',' | ';'));
            while clean.starts_with('(') && !clean.contains(')') {
                clean = &clean[1..];
            }
            while clean.ends_with(')') && !clean.contains('(') {
                clean = &clean[..clean.len() - 1];
            }
            if !clean.is_empty() {
                kept.push(clean);
            }
        }
    }
    kept.join(" ")
}

/// Translate domain airflow/airduct rationale and advisory notes cleanly into English.
/// Returns `Some(...)` for known airflow planner sentences so both CLI cards and `--lang en --json`
/// preserve complete, readable engineering explanations without CJK-stripping artifacts.
#[must_use]
pub fn translate_airflow_note_en(raw: &str) -> Option<String> {
    if raw.contains("严禁侧吹") {
        Some("Zero-aux polymer lock (0% cap): side cooling blast breaks the thermal boundary layer and causes asymmetric warping and Z-axis delamination (ILA-01/WRP-01)".into())
    } else if raw.contains("短层时间") {
        Some("Short layer time heat accumulation (<= 8s): boost auxiliary cooling to solidify previous layer".into())
    } else if raw.contains("显著悬垂") {
        Some("Steep overhang or long bridge detected: boost auxiliary cooling to prevent curl and sag".into())
    } else if raw.contains("背风散热盲区") {
        Some("Right-side airflow occluded by neighboring part: enable left auxiliary fan to balance cooling".into())
    } else if raw.contains("腔温偏高") {
        Some(
            "Elevated chamber temperature: boost auxiliary airflow to prevent heat-creep clogs"
                .into(),
        )
    } else if raw.contains("大底盘/低温") && raw.contains("PLA-CF") {
        Some("Large footprint or cold ambient for PLA-CF: disable side aux fan to prevent edge warping".into())
    } else if raw.contains("大底盘/低温") {
        Some(
            "Large footprint or cold ambient: cap auxiliary fan at <= 30% to avoid thermal warp"
                .into(),
        )
    } else if raw.contains("承力结构件") {
        Some("Structural load-bearing PLA-CF: cap auxiliary fan at <= 20% to preserve interlayer weld strength".into())
    } else if raw.contains("紧贴左辅助出风口") {
        Some("Part sits within 35 mm of left auxiliary fan outlet: cap speed <= 30% or shift right on plate".into())
    } else if raw.contains("ventobox_replace_aux1_fan_flag") {
        Some("Filtration/exhaust module occupies left aux slot (ventobox_replace_aux1_fan_flag=1); firmware disables M106 P10".into())
    } else if raw.contains("未启用左辅助风扇") {
        Some("Left auxiliary fan is not enabled in hardware profile (enable with `m3f hardware set --left-aux-fan on`)".into())
    } else if raw.contains("不支持左辅助风扇") {
        Some("Current printer model does not have a left auxiliary fan channel (M106 P10)".into())
    } else if raw.contains("低温快冷材质") {
        Some("Low-Tg fast-cooling polymer: moderate-to-high auxiliary cooling improves surface consistency and speed ceiling".into())
    } else if raw.contains("未启用外排套件") {
        Some("External exhaust kit disabled for high-VOC polymer: verify chamber sealing, filtration, and room ventilation".into())
    } else if raw.contains("微掀顶盖") {
        Some("Estimated chamber temp > 38 C: vent top lid or door in addition to M145 P0 cooling mode to prevent heat creep".into())
    } else {
        None
    }
}

/// Render a domain diagnostic/error message cleanly in `lang`:
/// - `Lang::Zh`: returned verbatim (100% parity with `solidware`).
/// - `Lang::En`: guarantees zero CJK while preserving gate codes, file paths, parameter keys, and values.
#[must_use]
pub fn localize_message(msg: &str, lang: Lang) -> String {
    if matches!(lang, Lang::Zh) || !contains_cjk(msg) {
        return msg.to_string();
    }
    if let Some(en) = translate_airflow_note_en(msg) {
        return en;
    }
    let ctx = extract_ascii_context(msg);
    if let Some(code) = extract_first_gate_code(msg) {
        let summary = english_gate_family_summary(code)
            .unwrap_or("Deterministic 3MF / FDM engineering gate violation");
        if ctx.is_empty() {
            return format!("[{code}] {summary}");
        }
        return format!("[{code}] {summary} ({ctx})");
    }
    if msg.contains("is_elastomer") {
        let mat = msg
            .split('"')
            .nth(1)
            .filter(|s| !s.is_empty())
            .unwrap_or("elastomer");
        return format!(
            "soft elastomer \"{mat}\" lacks self-supporting rigidity for rigid zero-gap bridge solving; shorten the bridge span or enable supports"
        );
    }
    if msg.contains("不支持的热床类型") {
        return "unsupported build plate type (expected: Engineering Plate, Smooth PEI, Textured PEI, Cool Plate SuperTack, Cool Plate, or CryoGrip Pro)".to_string();
    }
    if msg.contains("不存在") || msg.contains("无法读取") || msg.contains("缺少") {
        return if ctx.is_empty() {
            "required file or resource missing / unreadable".to_string()
        } else {
            format!("file or resource missing/unreadable: {ctx}")
        };
    }
    if msg.contains("未声明") {
        return if ctx.is_empty() {
            "undeclared OPC content type or archive entry".to_string()
        } else {
            format!("undeclared entry/extension: {ctx}")
        };
    }
    if msg.contains("必须 > 0")
        || msg.contains("必须为正")
        || msg.contains("须 > 0")
        || msg.contains("需 > 0")
        || msg.contains("应 > 0")
        || msg.contains("大于 0")
        || (msg.contains("> 0") && !msg.contains("ZIP") && !msg.contains("3MF"))
    {
        return if ctx.is_empty() || ctx == "> 0" {
            "parameter must be strictly positive (> 0)".to_string()
        } else {
            format!("parameter must be strictly positive: {ctx}")
        };
    }
    if msg.contains("必须 >= ") || msg.contains("须 >= ") || msg.contains("需 >= ") {
        return if ctx.is_empty() {
            "parameter below minimum allowed value".to_string()
        } else {
            format!("parameter below minimum allowed value: {ctx}")
        };
    }
    if msg.contains("超出上限") || msg.contains("超过上限") || msg.contains("超过防炸弹阈值")
    {
        return if ctx.is_empty() {
            "archive or parameter exceeds safety limit".to_string()
        } else {
            format!("exceeds safety limit: {ctx}")
        };
    }
    if msg.contains("越出") || msg.contains("物理范围") || msg.contains("定义域") {
        return if ctx.is_empty() {
            "parameter out of valid physical domain".to_string()
        } else {
            format!("parameter out of valid physical domain: {ctx}")
        };
    }
    if msg.contains("未知") || msg.contains("非法") || msg.contains("不支持") {
        return if ctx.is_empty() {
            "invalid or unsupported parameter value".to_string()
        } else {
            format!("invalid or unsupported value: {ctx}")
        };
    }
    if msg.contains("ZIP") || msg.contains("XML") || msg.contains("3MF") || msg.contains("OPC") {
        return if ctx.is_empty() {
            "3MF / OPC / XML archive validation error".to_string()
        } else {
            format!("3MF / OPC / XML validation failed: {ctx}")
        };
    }
    if ctx.is_empty() {
        "deterministic engineering audit violation".to_string()
    } else {
        ctx
    }
}

/// Recursively localize CJK strings inside a JSON response payload when `--lang en --json` is active,
/// ensuring strict ADR 0042 §3.2 zero-CJK compliance while leaving `--lang zh` untouched.
pub fn localize_json_for_lang(val: &mut serde_json::Value, lang: Lang) {
    if matches!(lang, Lang::Zh) {
        return;
    }
    match val {
        serde_json::Value::String(s) => {
            if contains_cjk(s) {
                *s = localize_message(s, Lang::En);
            }
        }
        serde_json::Value::Array(arr) => {
            for item in arr {
                localize_json_for_lang(item, lang);
            }
        }
        serde_json::Value::Object(map) => {
            for (_, v) in map.iter_mut() {
                localize_json_for_lang(v, lang);
            }
        }
        _ => {}
    }
}
