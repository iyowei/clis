//! Bounded local cache governance with user-friendly TTL & size-cap management.
//!
//! Defaults: `7d` TTL + `256 MB` max size.
//! Precedence: `--cache-ttl` > `MECH_CACHE_TTL` > `cache.json` > default (`7d`).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::i18n::{Lang, TOOL_DIR_NAME, config_dir};
use crate::io_util::{read_bounded_utf8, write_private_atomic};

pub const DEFAULT_CACHE_TTL_SECS: u64 = 7 * 86_400;
pub const DEFAULT_CACHE_MAX_SIZE_MB: u64 = 256;
pub const ENV_CACHE_DIR: &str = "MECH_CACHE_DIR";
pub const ENV_CACHE_TTL: &str = "MECH_CACHE_TTL";
pub const ENV_CACHE_MAX_MB: &str = "MECH_CACHE_MAX_MB";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttl_secs: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_size_mb: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedCachePolicy {
    pub ttl_secs: u64,
    pub ttl_source: PolicySource,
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
    pub cache_dir: String,
    pub config_path: String,
    pub entry_count: usize,
    pub expired_count: usize,
    pub total_bytes: u64,
    pub expired_bytes: u64,
    pub ttl_secs: u64,
    pub ttl_source: String,
    pub max_size_mb: u64,
    pub max_size_source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CacheCleanReport {
    pub removed_entries: usize,
    pub freed_bytes: u64,
    pub remaining_entries: usize,
    pub remaining_bytes: u64,
    pub removed_expired: usize,
    pub removed_evicted: usize,
}

#[must_use]
pub fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[must_use]
pub fn cache_config_path() -> PathBuf {
    config_dir().join("cache.json")
}

#[must_use]
pub fn resolve_cache_dir() -> PathBuf {
    if let Ok(raw) = env::var(ENV_CACHE_DIR)
        && !raw.trim().is_empty()
    {
        return PathBuf::from(raw.trim());
    }
    #[cfg(target_os = "windows")]
    {
        if let Ok(local) = env::var("LOCALAPPDATA")
            && !local.trim().is_empty()
        {
            return PathBuf::from(local).join(TOOL_DIR_NAME).join("cache");
        }
    }
    if let Ok(xdg) = env::var("XDG_CACHE_HOME")
        && !xdg.trim().is_empty()
    {
        return PathBuf::from(xdg).join(TOOL_DIR_NAME);
    }
    if let Ok(home) = env::var("HOME").or_else(|_| env::var("USERPROFILE"))
        && !home.trim().is_empty()
    {
        return PathBuf::from(home).join(".cache").join(TOOL_DIR_NAME);
    }
    env::temp_dir().join(format!("{TOOL_DIR_NAME}-cache"))
}

pub fn load_cache_config() -> CacheConfigFile {
    let Ok(text) = read_bounded_utf8(&cache_config_path(), 32 * 1024) else {
        return CacheConfigFile::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn save_cache_config(cfg: &CacheConfigFile) -> Result<PathBuf, String> {
    let p = cache_config_path();
    let bytes = serde_json::to_vec_pretty(cfg).map_err(|e| e.to_string())?;
    write_private_atomic(&p, &bytes)?;
    Ok(p)
}

pub fn parse_duration_secs(raw: &str) -> Result<Option<u64>, String> {
    parse_duration_secs_for_lang(raw, Lang::En)
}

pub fn parse_duration_secs_for_lang(raw: &str, lang: Lang) -> Result<Option<u64>, String> {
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
    if matches!(low.as_str(), "default" | "reset") || trimmed == "默认" || trimmed == "恢复默认"
    {
        return Ok(None);
    }
    if matches!(low.as_str(), "0" | "never" | "off" | "none" | "inf")
        || trimmed == "永不过期"
        || trimmed == "永久"
    {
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
    let mut total: u64 = 0;
    let mut found = false;

    while i < bytes.len() {
        let start = i;
        let mut saw_dot = false;
        while i < bytes.len() && (bytes[i].is_ascii_digit() || (bytes[i] == b'.' && !saw_dot)) {
            if bytes[i] == b'.' {
                saw_dot = true;
            }
            i += 1;
        }
        let num_str = &compact[start..i];
        if num_str.is_empty() || num_str == "." {
            return Err(lang
                .pick(
                    &format!("无法识别有效期 '{trimmed}' (示例: 30m, 12h, 1.5d, 7d, never, default)"),
                    &format!("invalid duration '{trimmed}' (examples: 30m, 12h, 1.5d, 7d, never, default)"),
                )
                .into());
        }
        if i >= bytes.len() {
            return Err(lang
                .pick(
                    &format!("有效期 '{trimmed}' 缺少单位 (请加 s/m/h/d/w, 如 7d 或 12h)"),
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
                        &format!("有效期 '{trimmed}' 含不支持的单位 (支持 s, m, h, d, w)"),
                        &format!("unknown duration unit in '{trimmed}' (supported: s, m, h, d, w)"),
                    )
                    .into());
            }
        };
        i += 1;
        let term = if saw_dot {
            let fv: f64 = num_str.parse().map_err(|_| {
                lang.pick(
                    &format!("有效期数值非法: '{trimmed}'"),
                    &format!("invalid duration number in '{trimmed}'"),
                )
                .to_string()
            })?;
            if !fv.is_finite() || fv < 0.0 {
                return Err(lang
                    .pick(
                        &format!("有效期不能为负: '{trimmed}'"),
                        &format!("duration must be non-negative: '{trimmed}'"),
                    )
                    .into());
            }
            (fv * (mult as f64)).round() as u64
        } else {
            let v: u64 = num_str.parse().map_err(|_| {
                lang.pick(
                    &format!("有效期数值过大: '{trimmed}'"),
                    &format!("invalid duration number in '{trimmed}'"),
                )
                .to_string()
            })?;
            v.saturating_mul(mult)
        };
        total = total.saturating_add(term);
        found = true;
    }

    if !found {
        return Err(lang
            .pick(
                &format!("无法解析有效期 '{trimmed}'"),
                &format!("could not parse duration '{trimmed}'"),
            )
            .into());
    }
    if total == 0 {
        return Err(lang
            .pick(
                &format!("有效期 '{trimmed}' 为 0 秒: 禁用过期请用 never, 立即清空请用 mech cache clean"),
                &format!("duration '{trimmed}' is 0s: use 'never' to disable expiration, or 'mech cache clean'"),
            )
            .into());
    }
    Ok(Some(total))
}

pub fn parse_max_size_mb(raw: &str) -> Result<Option<u64>, String> {
    parse_max_size_mb_for_lang(raw, Lang::En)
}

pub fn parse_max_size_mb_for_lang(raw: &str, lang: Lang) -> Result<Option<u64>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(lang
            .pick(
                "缓存空间上限不能为空 (示例: 256MB, 1GB, unlimited, default)",
                "empty size value (examples: 256MB, 1GB, unlimited, default)",
            )
            .into());
    }
    let low = trimmed.to_ascii_lowercase();
    if matches!(low.as_str(), "default" | "reset") || trimmed == "默认" || trimmed == "恢复默认"
    {
        return Ok(None);
    }
    if matches!(low.as_str(), "0" | "unlimited" | "off" | "none")
        || trimmed == "不限"
        || trimmed == "无限制"
    {
        return Ok(Some(0));
    }
    let clean: String = low.chars().filter(|c| !c.is_whitespace()).collect();
    let (num_str, mult_mb): (&str, f64) = if let Some(s) = clean.strip_suffix("gib") {
        (s, 1024.0)
    } else if let Some(s) = clean.strip_suffix("gb") {
        (s, 1024.0)
    } else if let Some(s) = clean.strip_suffix('g') {
        (s, 1024.0)
    } else if let Some(s) = clean.strip_suffix("mib") {
        (s, 1.0)
    } else if let Some(s) = clean.strip_suffix("mb") {
        (s, 1.0)
    } else if let Some(s) = clean.strip_suffix('m') {
        (s, 1.0)
    } else {
        (clean.as_str(), 1.0)
    };
    let v: f64 = num_str.parse().map_err(|_| {
        lang.pick(
            &format!("无法识别缓存空间上限 '{trimmed}' (示例: 256MB, 1GB, unlimited, default)"),
            &format!("invalid cache size '{trimmed}' (e.g. 256MB, 1GB, unlimited, default)"),
        )
        .to_string()
    })?;
    if !v.is_finite() || v < 0.0 {
        return Err(lang
            .pick(
                &format!("缓存空间上限不能为负: '{trimmed}'"),
                &format!("cache size must be non-negative: '{trimmed}'"),
            )
            .into());
    }
    let mb = (v * mult_mb).round() as u64;
    if mb == 0 && v > 0.0 {
        return Ok(Some(1));
    }
    Ok(Some(mb))
}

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
    match lang {
        Lang::Zh => format!("{secs} 秒"),
        Lang::En => format!("{secs}s"),
    }
}

#[must_use]
pub fn format_bytes_human(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GB {
        format!("{:.2} GB", b / GB)
    } else if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[must_use]
pub fn resolve_cache_policy(cli_ttl_override: Option<u64>) -> ResolvedCachePolicy {
    let cfg = load_cache_config();
    let (ttl_secs, ttl_source) = if let Some(v) = cli_ttl_override {
        (v, PolicySource::Flag)
    } else if let Ok(raw) = env::var(ENV_CACHE_TTL)
        && let Ok(Some(v)) = parse_duration_secs(&raw)
    {
        (v, PolicySource::Env)
    } else if let Some(v) = cfg.ttl_secs {
        (v, PolicySource::Config)
    } else {
        (DEFAULT_CACHE_TTL_SECS, PolicySource::Default)
    };

    let (max_size_mb, max_size_source) = if let Ok(raw) = env::var(ENV_CACHE_MAX_MB)
        && let Ok(Some(v)) = parse_max_size_mb(&raw)
    {
        (v, PolicySource::Env)
    } else if let Some(v) = cfg.max_size_mb {
        (v, PolicySource::Config)
    } else {
        (DEFAULT_CACHE_MAX_SIZE_MB, PolicySource::Default)
    };

    ResolvedCachePolicy {
        ttl_secs,
        ttl_source,
        max_size_mb,
        max_size_source,
    }
}

struct EntryMeta {
    path: PathBuf,
    size: u64,
    mtime_secs: u64,
}

fn scan_entries(dir: &Path) -> Vec<EntryMeta> {
    let Ok(rd) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for ent in rd.flatten() {
        let p = ent.path();
        let Ok(meta) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            continue;
        }
        let mtime_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        out.push(EntryMeta {
            path: p,
            size: meta.len(),
            mtime_secs,
        });
    }
    out
}

#[must_use]
pub fn inspect_cache(dir: &Path, policy: &ResolvedCachePolicy) -> CacheStats {
    let now = now_unix_secs();
    let entries = scan_entries(dir);
    let mut total_bytes = 0u64;
    let mut expired_count = 0usize;
    let mut expired_bytes = 0u64;
    for e in &entries {
        total_bytes = total_bytes.saturating_add(e.size);
        let age = now.saturating_sub(e.mtime_secs);
        if policy.ttl_secs > 0 && age > policy.ttl_secs {
            expired_count += 1;
            expired_bytes = expired_bytes.saturating_add(e.size);
        }
    }
    CacheStats {
        cache_dir: dir.display().to_string(),
        config_path: cache_config_path().display().to_string(),
        entry_count: entries.len(),
        expired_count,
        total_bytes,
        expired_bytes,
        ttl_secs: policy.ttl_secs,
        ttl_source: policy.ttl_source.as_str().into(),
        max_size_mb: policy.max_size_mb,
        max_size_source: policy.max_size_source.as_str().into(),
    }
}

pub fn prune_cache(dir: &Path, policy: &ResolvedCachePolicy, remove_all: bool) -> CacheCleanReport {
    let now = now_unix_secs();
    let mut entries = scan_entries(dir);
    let mut removed_entries = 0usize;
    let mut freed_bytes = 0u64;
    let mut removed_expired = 0usize;
    let mut removed_evicted = 0usize;

    if remove_all {
        for e in &entries {
            if fs::remove_file(&e.path).is_ok() {
                removed_entries += 1;
                freed_bytes = freed_bytes.saturating_add(e.size);
            }
        }
        return CacheCleanReport {
            removed_entries,
            freed_bytes,
            remaining_entries: 0,
            remaining_bytes: 0,
            removed_expired: 0,
            removed_evicted: 0,
        };
    }

    let mut survivors = Vec::new();
    for e in entries.drain(..) {
        let age = now.saturating_sub(e.mtime_secs);
        if policy.ttl_secs > 0 && age > policy.ttl_secs {
            if fs::remove_file(&e.path).is_ok() {
                removed_entries += 1;
                removed_expired += 1;
                freed_bytes = freed_bytes.saturating_add(e.size);
            }
        } else {
            survivors.push(e);
        }
    }

    let cap = policy.max_size_bytes();
    let mut rem_bytes: u64 = survivors.iter().map(|e| e.size).sum();
    if cap > 0 && rem_bytes > cap {
        survivors.sort_by_key(|e| e.mtime_secs);
        let mut keep = Vec::new();
        for e in survivors {
            if rem_bytes > cap && fs::remove_file(&e.path).is_ok() {
                rem_bytes = rem_bytes.saturating_sub(e.size);
                removed_entries += 1;
                removed_evicted += 1;
                freed_bytes = freed_bytes.saturating_add(e.size);
            } else {
                keep.push(e);
            }
        }
        survivors = keep;
    }

    CacheCleanReport {
        removed_entries,
        freed_bytes,
        remaining_entries: survivors.len(),
        remaining_bytes: rem_bytes,
        removed_expired,
        removed_evicted,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_bilingual_durations() {
        assert_eq!(parse_duration_secs("30m").unwrap(), Some(1_800));
        assert_eq!(parse_duration_secs("1.5h").unwrap(), Some(5_400));
        assert_eq!(parse_duration_secs("12小时").unwrap(), Some(43_200));
        assert_eq!(parse_duration_secs("7天").unwrap(), Some(7 * 86_400));
        assert_eq!(parse_duration_secs("never").unwrap(), Some(0));
        assert_eq!(parse_duration_secs("default").unwrap(), None);
        assert!(parse_duration_secs("0s").is_err());
        assert!(parse_duration_secs("10").is_err());
        assert!(parse_duration_secs("bogus").is_err());
    }

    #[test]
    fn parses_human_sizes() {
        assert_eq!(parse_max_size_mb("256MB").unwrap(), Some(256));
        assert_eq!(parse_max_size_mb("0.1MB").unwrap(), Some(1));
        assert_eq!(parse_max_size_mb("1GB").unwrap(), Some(1024));
        assert_eq!(parse_max_size_mb("unlimited").unwrap(), Some(0));
        assert_eq!(parse_max_size_mb("default").unwrap(), None);
    }
}
