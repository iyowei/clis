//! Bounded disk cache governance: configurable TTL, size cap, human-friendly duration
//! parsing, persistent user preference (`<config_dir>/m3f/cache.json`), and lazy/explicit
//! pruning so local caches never grow unbounded.
//!
//! Precedence (identical to `lang.rs`):
//! - TTL: `--cache-ttl` flag > `M3F_CACHE_TTL` env > `<config_dir>/m3f/cache.json` > default (7d)
//! - Max size: `M3F_CACHE_MAX_MB` env > `<config_dir>/m3f/cache.json` > default (512 MiB)

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::i18n::{Lang, config_dir};
use crate::io_util::{read_bounded_utf8_nofollow, write_private_atomic};

/// Default slice cache TTL: 7 days (604,800 seconds).
pub const DEFAULT_CACHE_TTL_SECS: u64 = 7 * 86_400;

/// Default total cache size budget: 512 MiB (0 = unlimited).
pub const DEFAULT_CACHE_MAX_MB: u64 = 512;

/// Maximum bytes read from `cache.json` (DoS / symlink safety guard).
const MAX_CACHE_CONFIG_BYTES: usize = 32 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PolicySource {
    Flag,
    Env,
    Config,
    Default,
}

impl PolicySource {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Flag => "flag",
            Self::Env => "env",
            Self::Config => "config",
            Self::Default => "default",
        }
    }

    #[must_use]
    pub const fn label(self, lang: Lang) -> &'static str {
        match (self, lang) {
            (Self::Flag, Lang::Zh) => "命令行参数",
            (Self::Flag, Lang::En) => "flag",
            (Self::Env, Lang::Zh) => "环境变量",
            (Self::Env, Lang::En) => "env",
            (Self::Config, Lang::Zh) => "用户配置",
            (Self::Config, Lang::En) => "saved",
            (Self::Default, Lang::Zh) => "默认值",
            (Self::Default, Lang::En) => "default",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CacheConfigFile {
    /// Expiration in seconds (`None` = use default 7d, `Some(0)` = never expire).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_secs: Option<u64>,
    /// Max size cap in MiB (`None` = use default 512 MiB, `Some(0)` = unlimited).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_size_mb: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedCachePolicy {
    /// `0` means never expire.
    pub ttl_secs: u64,
    pub ttl_source: PolicySource,
    /// `0` means unlimited.
    pub max_size_mb: u64,
    pub max_size_source: PolicySource,
}

impl ResolvedCachePolicy {
    #[must_use]
    pub const fn max_size_bytes(self) -> u64 {
        self.max_size_mb.saturating_mul(1024 * 1024)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheStats {
    pub slice_cache_dir: String,
    pub ambient_cache_path: Option<String>,
    pub entry_count: usize,
    pub expired_count: usize,
    pub total_bytes: u64,
    pub expired_bytes: u64,
    pub ambient_bytes: u64,
    pub oldest_age_secs: Option<u64>,
    pub ttl_secs: u64,
    pub ttl_source: String,
    pub max_size_mb: u64,
    pub max_size_source: String,
    pub config_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheCleanReport {
    pub removed_entries: usize,
    pub freed_bytes: u64,
    pub remaining_entries: usize,
    pub remaining_bytes: u64,
    pub removed_expired: usize,
    pub removed_evicted: usize,
    pub removed_ambient: bool,
}

#[must_use]
pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[must_use]
pub fn cache_config_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("cache.json"))
}

#[must_use]
pub fn read_cache_config() -> CacheConfigFile {
    let Some(path) = cache_config_path() else {
        return CacheConfigFile::default();
    };
    let Ok(raw) = read_bounded_utf8_nofollow(&path, MAX_CACHE_CONFIG_BYTES) else {
        return CacheConfigFile::default();
    };
    serde_json::from_str::<CacheConfigFile>(&raw).unwrap_or_default()
}

pub fn write_cache_config(cfg: &CacheConfigFile) -> Result<PathBuf, String> {
    let dir = config_dir().ok_or_else(|| "cannot resolve user config directory".to_string())?;
    let path = dir.join("cache.json");
    let body = serde_json::to_string_pretty(cfg)
        .map_err(|e| format!("serialize cache config failed: {e}"))?;
    write_private_atomic(&path, format!("{body}\n").as_bytes())?;
    Ok(path)
}

/// Parse user-friendly duration into:
/// - `Ok(None)` -> reset to default (`default` / `reset` / `默认`)
/// - `Ok(Some(0))` -> never expire (`0` / `never` / `off` / `unlimited` / `永不过期` / `关闭`)
/// - `Ok(Some(secs))` -> positive TTL in seconds (`30m`, `12h`, `1.5h`, `7d`, `2w`, `1d12h`, `7天`, `12小时`, `30分钟`)
pub fn parse_human_duration(raw: &str) -> Result<Option<u64>, String> {
    parse_human_duration_for_lang(raw, Lang::En)
}

pub fn parse_human_duration_for_lang(raw: &str, lang: Lang) -> Result<Option<u64>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(lang
            .pick(
                "缓存有效期不能为空 (示例: 30m, 12h, 7d, 2w, never, default)",
                "duration cannot be empty (examples: 30m, 12h, 7d, 2w, never, default)",
            )
            .into());
    }
    let low = trimmed.to_ascii_lowercase();
    if matches!(low.as_str(), "default" | "reset" | "默认" | "恢复默认") {
        return Ok(None);
    }
    if matches!(
        low.as_str(),
        "0" | "never" | "off" | "none" | "unlimited" | "inf" | "forever" | "永不过期" | "关闭"
    ) {
        return Ok(Some(0));
    }

    let norm = low
        .replace("weeks", "w")
        .replace("week", "w")
        .replace("days", "d")
        .replace("day", "d")
        .replace("hours", "h")
        .replace("hour", "h")
        .replace("hrs", "h")
        .replace("hr", "h")
        .replace("mins", "m")
        .replace("min", "m")
        .replace("secs", "s")
        .replace("sec", "s")
        .replace("星期", "w")
        .replace('周', "w")
        .replace(['天', '日'], "d")
        .replace("小时", "h")
        .replace('时', "h")
        .replace("分钟", "m")
        .replace('分', "m")
        .replace('秒', "s");

    let compact: String = norm.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = compact.as_bytes();
    let mut i = 0usize;
    let mut total_secs: u64 = 0;
    let mut parts = 0usize;

    while i < bytes.len() {
        let num_start = i;
        let mut saw_dot = false;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || (bytes[i] == b'.' && !saw_dot)) {
            if bytes[i] == b'.' {
                saw_dot = true;
            }
            i += 1;
        }
        let num_slice = &compact[num_start..i];
        if num_slice.is_empty() || num_slice == "." {
            return Err(lang
                .pick(
                    &format!("无法识别有效期 '{trimmed}' (示例: 30m, 12h, 1.5d, 7d, 2w, never, default)"),
                    &format!("invalid duration '{trimmed}' (examples: 30m, 12h, 1.5d, 7d, 2w, never, default)"),
                )
                .into());
        }
        if i >= bytes.len() {
            return Err(lang
                .pick(
                    &format!(
                        "有效期 '{trimmed}' 缺少单位 (请加 s/m/h/d/w 或 天/小时/分钟, 如 7d 或 12h)"
                    ),
                    &format!(
                        "missing unit in duration '{trimmed}' (add s/m/h/d/w, e.g. 7d or 12h)"
                    ),
                )
                .into());
        }
        let mult: u64 = match bytes[i] {
            b's' => 1,
            b'm' => 60,
            b'h' => 3_600,
            b'd' => 86_400,
            b'w' => 7 * 86_400,
            _ => {
                return Err(lang
                    .pick(
                        &format!("有效期 '{trimmed}' 含不支持的单位 (支持 s, m, h, d, w / 秒, 分, 小时, 天, 周)"),
                        &format!("unknown unit in duration '{trimmed}' (supported units: s, m, h, d, w)"),
                    )
                    .into());
            }
        };
        i += 1;

        let term: u64 = if saw_dot {
            let fv: f64 = num_slice.parse().map_err(|_| {
                lang.pick(
                    &format!("有效期数值非法: '{trimmed}'"),
                    &format!("invalid duration number: '{trimmed}'"),
                )
                .to_string()
            })?;
            if !fv.is_finite() || fv < 0.0 {
                return Err(lang
                    .pick(
                        &format!("有效期数值必须为非负有限数: '{trimmed}'"),
                        &format!("duration must be non-negative: '{trimmed}'"),
                    )
                    .into());
            }
            let prod = fv * (mult as f64);
            if !prod.is_finite() || prod > (u64::MAX as f64) {
                return Err(lang
                    .pick(
                        &format!("有效期超出范围: '{trimmed}'"),
                        &format!("duration overflow: '{trimmed}'"),
                    )
                    .into());
            }
            prod.round() as u64
        } else {
            let val: u64 = num_slice.parse().map_err(|_| {
                lang.pick(
                    &format!("有效期数值过大: '{trimmed}'"),
                    &format!("duration number too large: '{trimmed}'"),
                )
                .to_string()
            })?;
            val.checked_mul(mult).ok_or_else(|| {
                lang.pick(
                    &format!("有效期超出范围: '{trimmed}'"),
                    &format!("duration overflow: '{trimmed}'"),
                )
                .to_string()
            })?
        };
        total_secs = total_secs.checked_add(term).ok_or_else(|| {
            lang.pick(
                &format!("有效期超出范围: '{trimmed}'"),
                &format!("duration overflow: '{trimmed}'"),
            )
            .to_string()
        })?;
        parts += 1;
    }

    if parts == 0 {
        return Err(lang
            .pick(
                &format!("无法识别有效期 '{trimmed}' (示例: 30m, 12h, 7d, 2w, never, default)"),
                &format!(
                    "invalid duration '{trimmed}' (examples: 30m, 12h, 7d, 2w, never, default)"
                ),
            )
            .into());
    }
    if total_secs == 0 {
        return Err(lang
            .pick(
                &format!("有效期 '{trimmed}' 为 0 秒: 若需禁用过期请用 never / 永不过期, 若需立即清空请用 m3f cache clean"),
                &format!("duration '{trimmed}' resolves to 0s: use 'never' to disable expiration, or 'm3f cache clean' to clear now"),
            )
            .into());
    }
    // Cap at 10 years to prevent accidental u64 abuse
    const MAX_TTL_SECS: u64 = 10 * 365 * 86_400;
    if total_secs > MAX_TTL_SECS {
        return Err(lang
            .pick(
                &format!("有效期 '{trimmed}' 超过 10 年上限 (若需永不过期请用 never / 永不过期)"),
                &format!(
                    "duration '{trimmed}' exceeds 10-year limit (use 'never' to disable expiration)"
                ),
            )
            .into());
    }
    Ok(Some(total_secs))
}

/// Parse user-friendly cache size cap into MiB:
/// - `Ok(None)` -> reset to default (512 MiB)
/// - `Ok(Some(0))` -> unlimited (`0` / `unlimited` / `off`)
/// - `Ok(Some(mb))` -> MiB budget (`256`, `256MB`, `1GB`, `2G`)
pub fn parse_human_size_mb(raw: &str) -> Result<Option<u64>, String> {
    parse_human_size_mb_for_lang(raw, Lang::En)
}

pub fn parse_human_size_mb_for_lang(raw: &str, lang: Lang) -> Result<Option<u64>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(lang
            .pick(
                "缓存空间上限不能为空 (示例: 256MB, 1GB, unlimited, default)",
                "size cannot be empty (examples: 256MB, 1GB, unlimited, default)",
            )
            .into());
    }
    let low = trimmed.to_ascii_lowercase();
    if matches!(low.as_str(), "default" | "reset" | "默认" | "恢复默认") {
        return Ok(None);
    }
    if matches!(
        low.as_str(),
        "0" | "unlimited" | "off" | "none" | "无限制" | "不限" | "关闭"
    ) {
        return Ok(Some(0));
    }
    let compact: String = low.chars().filter(|c| !c.is_whitespace()).collect();
    let (num_str, mult_mb): (&str, f64) = if let Some(s) = compact.strip_suffix("gib") {
        (s, 1024.0)
    } else if let Some(s) = compact.strip_suffix("gb") {
        (s, 1024.0)
    } else if let Some(s) = compact.strip_suffix('g') {
        (s, 1024.0)
    } else if let Some(s) = compact.strip_suffix("mib") {
        (s, 1.0)
    } else if let Some(s) = compact.strip_suffix("mb") {
        (s, 1.0)
    } else if let Some(s) = compact.strip_suffix('m') {
        (s, 1.0)
    } else {
        (compact.as_str(), 1.0)
    };
    let v: f64 = num_str.parse().map_err(|_| {
        lang.pick(
            &format!("无法识别空间大小 '{trimmed}' (示例: 256MB, 1GB, unlimited, default)"),
            &format!("invalid size '{trimmed}' (examples: 256MB, 1GB, unlimited, default)"),
        )
        .to_string()
    })?;
    if !v.is_finite() || v < 0.0 {
        return Err(lang
            .pick(
                &format!("空间大小不能为负: '{trimmed}'"),
                &format!("size must be non-negative: '{trimmed}'"),
            )
            .into());
    }
    let mb = (v * mult_mb).round() as u64;
    if mb == 0 && v > 0.0 {
        return Ok(Some(1));
    }
    if mb > 1024 * 1024 {
        return Err(lang
            .pick(
                &format!("空间上限 '{trimmed}' 超过 1 TiB 上限"),
                &format!("size '{trimmed}' exceeds 1 TiB limit"),
            )
            .into());
    }
    Ok(Some(mb))
}

/// Format seconds into concise human-readable duration (`7 天` / `7d`, `12 小时` / `12h`, etc.).
#[must_use]
pub fn format_duration_human(secs: u64, lang: Lang) -> String {
    if secs == 0 {
        return lang.pick("永不过期", "never").to_string();
    }
    if secs.is_multiple_of(7 * 86_400) && secs >= 14 * 86_400 {
        let w = secs / (7 * 86_400);
        return match lang {
            Lang::Zh => format!("{w} 周"),
            Lang::En => format!("{w}w"),
        };
    }
    if secs.is_multiple_of(86_400) {
        let d = secs / 86_400;
        return match lang {
            Lang::Zh => format!("{d} 天"),
            Lang::En => format!("{d}d"),
        };
    }
    if secs.is_multiple_of(3_600) {
        let h = secs / 3_600;
        return match lang {
            Lang::Zh => format!("{h} 小时"),
            Lang::En => format!("{h}h"),
        };
    }
    if secs.is_multiple_of(60) {
        let m = secs / 60;
        return match lang {
            Lang::Zh => format!("{m} 分钟"),
            Lang::En => format!("{m}m"),
        };
    }
    if secs >= 86_400 {
        let d = secs / 86_400;
        let h = (secs % 86_400) / 3_600;
        if h > 0 {
            return match lang {
                Lang::Zh => format!("{d} 天 {h} 小时"),
                Lang::En => format!("{d}d {h}h"),
            };
        }
    }
    match lang {
        Lang::Zh => format!("{secs} 秒"),
        Lang::En => format!("{secs}s"),
    }
}

/// Format byte count into concise human-readable units (`0 B`, `14.2 KB`, `3.8 MB`, `1.2 GB`).
#[must_use]
pub fn format_bytes_human(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MIB {
        format!("{:.1} KB", b / KIB)
    } else if b < GIB {
        format!("{:.1} MB", b / MIB)
    } else {
        format!("{:.2} GB", b / GIB)
    }
}

/// Resolve effective cache policy from CLI flag > env var > persisted `cache.json` > default.
#[must_use]
pub fn resolve_cache_policy(cli_ttl_override: Option<u64>) -> ResolvedCachePolicy {
    let saved = read_cache_config();

    let (ttl_secs, ttl_source) = if let Some(v) = cli_ttl_override {
        (v, PolicySource::Flag)
    } else if let Ok(env_val) = env::var("M3F_CACHE_TTL")
        && !env_val.trim().is_empty()
        && let Ok(parsed) = parse_human_duration(&env_val)
    {
        match parsed {
            Some(secs) => (secs, PolicySource::Env),
            None => (DEFAULT_CACHE_TTL_SECS, PolicySource::Env),
        }
    } else if let Some(v) = saved.ttl_secs {
        (v, PolicySource::Config)
    } else {
        (DEFAULT_CACHE_TTL_SECS, PolicySource::Default)
    };

    let (max_size_mb, max_size_source) = if let Ok(env_val) = env::var("M3F_CACHE_MAX_MB")
        && !env_val.trim().is_empty()
        && let Ok(parsed) = parse_human_size_mb(&env_val)
    {
        match parsed {
            Some(mb) => (mb, PolicySource::Env),
            None => (DEFAULT_CACHE_MAX_MB, PolicySource::Env),
        }
    } else if let Some(v) = saved.max_size_mb {
        (v, PolicySource::Config)
    } else {
        (DEFAULT_CACHE_MAX_MB, PolicySource::Default)
    };

    ResolvedCachePolicy {
        ttl_secs,
        ttl_source,
        max_size_mb,
        max_size_source,
    }
}

/// Collect non-fatal warnings if `M3F_CACHE_TTL` or `M3F_CACHE_MAX_MB` holds an unparseable value.
#[must_use]
pub fn invalid_cache_env_warnings(lang: Lang) -> Vec<String> {
    let mut warnings = Vec::new();
    if let Ok(env_val) = env::var("M3F_CACHE_TTL")
        && !env_val.trim().is_empty()
        && let Err(e) = parse_human_duration_for_lang(&env_val, lang)
    {
        warnings.push(match lang {
            Lang::Zh => format!("环境变量 M3F_CACHE_TTL={env_val:?} 无效 ({e}), 已回退至已存/默认策略"),
            Lang::En => format!("Ignoring invalid M3F_CACHE_TTL={env_val:?} ({e}); falling back to saved/default policy"),
        });
    }
    if let Ok(env_val) = env::var("M3F_CACHE_MAX_MB")
        && !env_val.trim().is_empty()
        && let Err(e) = parse_human_size_mb_for_lang(&env_val, lang)
    {
        warnings.push(match lang {
            Lang::Zh => format!("环境变量 M3F_CACHE_MAX_MB={env_val:?} 无效 ({e}), 已回退至已存/默认策略"),
            Lang::En => format!("Ignoring invalid M3F_CACHE_MAX_MB={env_val:?} ({e}); falling back to saved/default policy"),
        });
    }
    warnings
}

/// Fast peek of `"cached_at_unix":<digits>` from the leading 512 bytes of a slice cache JSON file,
/// avoiding full JSON deserialization while keeping `inspect_cache`/`prune_cache` consistent with
/// `try_load_slice_cache_with_ttl`.
fn peek_cached_at_unix(path: &Path) -> Option<u64> {
    use std::io::Read as _;
    let mut file = fs::File::open(path).ok()?;
    let mut buf = [0u8; 512];
    let n = file.read(&mut buf).ok()?;
    let head = std::str::from_utf8(&buf[..n]).ok()?;
    let needle = "\"cached_at_unix\":";
    let idx = head.find(needle)?;
    let rest = head[idx + needle.len()..].trim_start();
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    let ts: u64 = digits.parse().ok()?;
    if ts > 0 { Some(ts) } else { None }
}

/// Extract timestamp (`cached_at_unix` fallback to file mtime) of a slice cache file.
fn entry_timestamp_unix(path: &Path, meta: &fs::Metadata) -> u64 {
    if let Some(ts) = peek_cached_at_unix(path) {
        return ts;
    }
    meta.modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Inspect cache directory + ambient weather cache file (non-mutating).
#[must_use]
pub fn inspect_cache(
    slice_dir: &Path,
    ambient_file: Option<&Path>,
    policy: &ResolvedCachePolicy,
) -> CacheStats {
    let now = now_unix_secs();
    let mut entry_count = 0usize;
    let mut expired_count = 0usize;
    let mut total_bytes = 0u64;
    let mut expired_bytes = 0u64;
    let mut oldest_age: Option<u64> = None;

    if let Ok(rd) = fs::read_dir(slice_dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            if p.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_file() {
                continue;
            }
            let sz = meta.len();
            let ts = entry_timestamp_unix(&p, &meta);
            let age = now.saturating_sub(ts);
            entry_count += 1;
            total_bytes = total_bytes.saturating_add(sz);
            oldest_age = Some(oldest_age.map_or(age, |cur| cur.max(age)));
            if policy.ttl_secs > 0 && age > policy.ttl_secs {
                expired_count += 1;
                expired_bytes = expired_bytes.saturating_add(sz);
            }
        }
    }

    let ambient_bytes = ambient_file
        .and_then(|p| fs::symlink_metadata(p).ok())
        .filter(|m| !m.file_type().is_symlink() && m.is_file())
        .map(|m| m.len())
        .unwrap_or(0);

    CacheStats {
        slice_cache_dir: slice_dir.display().to_string(),
        ambient_cache_path: ambient_file.map(|p| p.display().to_string()),
        entry_count,
        expired_count,
        total_bytes: total_bytes.saturating_add(ambient_bytes),
        expired_bytes,
        ambient_bytes,
        oldest_age_secs: oldest_age,
        ttl_secs: policy.ttl_secs,
        ttl_source: policy.ttl_source.as_str().to_string(),
        max_size_mb: policy.max_size_mb,
        max_size_source: policy.max_size_source.as_str().to_string(),
        config_path: cache_config_path()
            .map(|p| p.display().to_string())
            .unwrap_or_default(),
    }
}

/// Prune expired entries (and enforce max size cap via oldest-first eviction), or wipe all
/// cached entries when `remove_all == true`.
#[must_use]
pub fn prune_cache(
    slice_dir: &Path,
    ambient_file: Option<&Path>,
    policy: &ResolvedCachePolicy,
    remove_all: bool,
) -> CacheCleanReport {
    let now = now_unix_secs();
    let mut removed_entries = 0usize;
    let mut freed_bytes = 0u64;
    let mut removed_expired = 0usize;
    let mut removed_evicted = 0usize;
    let mut removed_ambient = false;
    let mut live_entries: Vec<(u64, u64, PathBuf)> = Vec::new(); // (mtime_unix, size, path)

    if let Ok(rd) = fs::read_dir(slice_dir) {
        for ent in rd.flatten() {
            let p = ent.path();
            if p.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.file_type().is_symlink() || !meta.is_file() {
                continue;
            }
            let sz = meta.len();
            let ts = entry_timestamp_unix(&p, &meta);
            let age = now.saturating_sub(ts);
            let is_expired = policy.ttl_secs > 0 && age > policy.ttl_secs;

            if remove_all || is_expired {
                if fs::remove_file(&p).is_ok() {
                    removed_entries += 1;
                    freed_bytes = freed_bytes.saturating_add(sz);
                    if is_expired && !remove_all {
                        removed_expired += 1;
                    }
                }
            } else {
                live_entries.push((ts, sz, p));
            }
        }
    }

    // Enforce max size cap (oldest-first eviction)
    let max_bytes = policy.max_size_bytes();
    let mut remaining_bytes: u64 = live_entries.iter().map(|e| e.1).sum();
    let mut remaining_entries = live_entries.len();

    if !remove_all && max_bytes > 0 && remaining_bytes > max_bytes {
        // Sort oldest first; tie-break deterministically by path
        live_entries.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.cmp(&b.2)));
        for (_, sz, p) in live_entries {
            if remaining_bytes <= max_bytes {
                break;
            }
            if fs::remove_file(&p).is_ok() {
                removed_entries += 1;
                removed_evicted += 1;
                freed_bytes = freed_bytes.saturating_add(sz);
                remaining_bytes = remaining_bytes.saturating_sub(sz);
                remaining_entries = remaining_entries.saturating_sub(1);
            }
        }
    }

    if remove_all
        && let Some(af) = ambient_file
        && let Ok(meta) = fs::symlink_metadata(af)
        && !meta.file_type().is_symlink()
        && meta.is_file()
        && fs::remove_file(af).is_ok()
    {
        removed_ambient = true;
        freed_bytes = freed_bytes.saturating_add(meta.len());
    }

    CacheCleanReport {
        removed_entries,
        freed_bytes,
        remaining_entries,
        remaining_bytes,
        removed_expired,
        removed_evicted,
        removed_ambient,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_english_and_chinese_durations() {
        assert_eq!(parse_human_duration("7d").unwrap(), Some(7 * 86_400));
        assert_eq!(parse_human_duration("12h").unwrap(), Some(12 * 3_600));
        assert_eq!(parse_human_duration("30m").unwrap(), Some(1_800));
        assert_eq!(parse_human_duration("2w").unwrap(), Some(14 * 86_400));
        assert_eq!(
            parse_human_duration("1d12h").unwrap(),
            Some(86_400 + 12 * 3_600)
        );
        assert_eq!(parse_human_duration("7天").unwrap(), Some(7 * 86_400));
        assert_eq!(parse_human_duration("12小时").unwrap(), Some(12 * 3_600));
        assert_eq!(parse_human_duration("30分钟").unwrap(), Some(1_800));
        assert_eq!(parse_human_duration("1.5h").unwrap(), Some(5_400));
        assert_eq!(parse_human_duration("1.5d").unwrap(), Some(129_600));
        assert_eq!(parse_human_duration("never").unwrap(), Some(0));
        assert_eq!(parse_human_duration("0").unwrap(), Some(0));
        assert_eq!(parse_human_duration("永不过期").unwrap(), Some(0));
        assert_eq!(parse_human_duration("default").unwrap(), None);
        assert_eq!(parse_human_duration("默认").unwrap(), None);
        assert!(parse_human_duration("0s").is_err());
        assert!(parse_human_duration("0d").is_err());
        assert!(parse_human_duration("abc").is_err());
        assert!(parse_human_duration("10").is_err());
    }

    #[test]
    fn inspect_cache_respects_cached_at_unix_over_fresh_mtime() {
        let td = tempfile::tempdir().unwrap();
        let dir = td.path();
        let stale_ts = now_unix_secs().saturating_sub(7200);
        let p = dir.join("stale_entry.json");
        fs::write(
            &p,
            format!("{{\"version\":\"m3f-slice-cache-v1\",\"cached_at_unix\":{stale_ts}}}"),
        )
        .unwrap();
        let policy = ResolvedCachePolicy {
            ttl_secs: 3600,
            ttl_source: PolicySource::Config,
            max_size_mb: 512,
            max_size_source: PolicySource::Default,
        };
        let stats = inspect_cache(dir, None, &policy);
        assert_eq!(stats.entry_count, 1);
        assert_eq!(
            stats.expired_count, 1,
            "expired cached_at_unix must be detected even with fresh mtime"
        );
    }

    #[test]
    fn parses_human_sizes() {
        assert_eq!(parse_human_size_mb("512MB").unwrap(), Some(512));
        assert_eq!(parse_human_size_mb("1GB").unwrap(), Some(1024));
        assert_eq!(parse_human_size_mb("256").unwrap(), Some(256));
        assert_eq!(parse_human_size_mb("unlimited").unwrap(), Some(0));
        assert_eq!(parse_human_size_mb("default").unwrap(), None);
        assert!(parse_human_size_mb("-10MB").is_err());
    }

    #[test]
    fn prunes_by_size_cap_oldest_first() {
        let td = tempfile::tempdir().unwrap();
        let dir = td.path();
        // Write 3 files of ~600 KB each (~1.8 MB total), cap at 1 MB
        let blob = vec![b'a'; 600 * 1024];
        for i in 0..3 {
            let p = dir.join(format!("k{i}.json"));
            fs::write(&p, &blob).unwrap();
        }
        let policy = ResolvedCachePolicy {
            ttl_secs: 0,
            ttl_source: PolicySource::Default,
            max_size_mb: 1,
            max_size_source: PolicySource::Config,
        };
        let rep = prune_cache(dir, None, &policy, false);
        assert_eq!(rep.removed_evicted, 2);
        assert_eq!(rep.remaining_entries, 1);
        assert!(rep.remaining_bytes <= 1024 * 1024);
    }
}
