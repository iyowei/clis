//! Pure-Rust Bambu Lab LAN direct dispatch (`FTPS 990` + `MQTTS 8883`).
//!
//! Completes the zero-Bambu-Studio-GUI closed loop:
//! `Model/3MF -> Audit -> Headless Slice -> AMS Cross-Check -> FTPS 990 Upload -> MQTTS 8883 Start`.
//!
//! Security & credential isolation:
//! - Credentials are stored in a dedicated `~/.config/m3f/lan_printer.json` file with Unix `0o600`
//!   permissions (separate from non-sensitive `hardware.json` / `cache.json`);
//! - Environment variables (`M3F_PRINTER_IP`, `M3F_PRINTER_SERIAL`, `M3F_PRINTER_ACCESS_CODE`,
//!   `M3F_PRINTER_CERT_SHA256`, `M3F_PRINTER_FTPS_PORT`, `M3F_PRINTER_MQTTS_PORT`) override disk;
//! - Raw `access_code` is NEVER serialized in `doctor`, `status`, logs, or redacted JSON reports.

pub mod dispatch;
pub mod ftps;
pub mod mqtts;
pub mod tls;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};

use crate::hardware::hardware_config_path;
use crate::lan::ftps::DEFAULT_FTPS_PORT;
use crate::lan::mqtts::DEFAULT_MQTTS_PORT;
use crate::lan::tls::normalize_sha256_hex;

pub const LAN_CONFIG_SCHEMA_VERSION: u32 = 1;
static TMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LanPrinterConfig {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    pub host: String,
    pub serial: String,
    pub access_code: String,
    #[serde(default = "default_ftps_port")]
    pub ftps_port: u16,
    #[serde(default = "default_mqtts_port")]
    pub mqtts_port: u16,
    #[serde(default)]
    pub remote_dir: String,
    #[serde(default = "default_url_scheme")]
    pub url_scheme: String,
    #[serde(default)]
    pub cert_sha256: Option<String>,
}

fn default_schema_version() -> u32 {
    LAN_CONFIG_SCHEMA_VERSION
}
fn default_ftps_port() -> u16 {
    DEFAULT_FTPS_PORT
}
fn default_mqtts_port() -> u16 {
    DEFAULT_MQTTS_PORT
}
fn default_url_scheme() -> String {
    "ftp".to_string()
}

/// Safe redacted view of `LanPrinterConfig` (never leaks raw `access_code`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LanPrinterConfigView {
    pub configured: bool,
    pub config_path: PathBuf,
    pub host: Option<String>,
    pub serial: Option<String>,
    pub access_code_configured: bool,
    pub access_code_masked: String,
    pub ftps_port: u16,
    pub mqtts_port: u16,
    pub remote_dir: String,
    pub url_scheme: String,
    pub cert_sha256: Option<String>,
    pub source: String,
}

#[derive(Debug, Clone, Default)]
pub struct LanOverrides {
    pub host: Option<String>,
    pub serial: Option<String>,
    pub access_code: Option<String>,
    pub ftps_port: Option<u16>,
    pub mqtts_port: Option<u16>,
    pub remote_dir: Option<String>,
    pub url_scheme: Option<String>,
    pub cert_sha256: Option<String>,
}

/// Resolve the dedicated LAN credential file path (`~/.config/m3f/lan_printer.json` or `M3F_LAN_CONFIG`).
#[must_use]
pub fn lan_config_path() -> PathBuf {
    if let Ok(env_p) = std::env::var("M3F_LAN_CONFIG") {
        let trimmed = env_p.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed);
        }
    }
    hardware_config_path()
        .and_then(|p| p.parent().map(|d| d.join("lan_printer.json")))
        .unwrap_or_else(|| PathBuf::from("lan_printer.json"))
}

#[must_use]
pub fn mask_access_code(code: &str) -> String {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let chars: Vec<char> = trimmed.chars().collect();
    if chars.len() <= 4 {
        return "*".repeat(chars.len());
    }
    let tail: String = chars[chars.len() - 2..].iter().collect();
    format!("{}{tail}", "*".repeat(chars.len() - 2))
}

pub fn load_lan_config(path: &Path) -> Result<Option<LanPrinterConfig>, String> {
    if !path.is_file() {
        return Ok(None);
    }
    let raw = std::fs::read_to_string(path)
        .map_err(|e| format!("failed to read LAN printer config {}: {e}", path.display()))?;
    let cfg: LanPrinterConfig = serde_json::from_str(&raw)
        .map_err(|e| format!("invalid JSON in LAN printer config {}: {e}", path.display()))?;
    Ok(Some(cfg))
}

/// Atomically save LAN printer credentials with strict Unix `0o600` file permissions.
pub fn save_lan_config(path: &Path, cfg: &LanPrinterConfig) -> Result<(), String> {
    if cfg.host.trim().is_empty() {
        return Err("LAN printer host/IP must not be empty".into());
    }
    if cfg.access_code.trim().is_empty() {
        return Err("LAN printer access_code must not be empty".into());
    }
    let mut clean = cfg.clone();
    clean.schema_version = LAN_CONFIG_SCHEMA_VERSION;
    clean.host = clean.host.trim().to_string();
    clean.serial = clean.serial.trim().to_string();
    clean.access_code = clean.access_code.trim().to_string();
    clean.remote_dir = clean.remote_dir.trim().to_string();
    clean.url_scheme = if clean.url_scheme.trim().is_empty() {
        "ftp".to_string()
    } else {
        clean.url_scheme.trim().to_ascii_lowercase()
    };
    if let Some(ref fp) = clean.cert_sha256 {
        let t = fp.trim();
        clean.cert_sha256 = if t.is_empty() {
            None
        } else {
            Some(normalize_sha256_hex(t)?)
        };
    }

    if let Ok(meta) = std::fs::symlink_metadata(path)
        && meta.file_type().is_symlink()
    {
        return Err(format!(
            "refusing to write LAN printer credentials through symlink target {}",
            path.display()
        ));
    }

    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create config dir {}: {e}", parent.display()))?;
    }
    let serialized = serde_json::to_string_pretty(&clean)
        .map_err(|e| format!("failed to serialize LAN printer config: {e}"))?
        + "\n";
    let seq = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let fname = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("lan_printer.json");
    let tmp = path.with_file_name(format!(".{fname}.{}.{seq}.tmp", std::process::id()));

    // Create temp file with 0o600 atomically BEFORE writing secret access_code bytes (zero TOCTOU window).
    let mut open_opts = std::fs::OpenOptions::new();
    open_opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        open_opts.mode(0o600);
    }
    let mut file = open_opts
        .open(&tmp)
        .map_err(|e| format!("failed to create temp LAN config {}: {e}", tmp.display()))?;
    if let Err(e) = file
        .write_all(serialized.as_bytes())
        .and_then(|()| file.sync_all())
    {
        drop(file);
        let _ = std::fs::remove_file(&tmp);
        return Err(format!(
            "failed to write temp LAN config {}: {e}",
            tmp.display()
        ));
    }
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("failed to enforce 0600 on {}: {e}", tmp.display())
        })?;
    }
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("failed to atomically replace {}: {e}", path.display())
    })?;
    Ok(())
}

pub fn clear_lan_config(path: &Path) -> Result<bool, String> {
    if !path.exists() {
        return Ok(false);
    }
    std::fs::remove_file(path).map_err(|e| {
        format!(
            "failed to remove LAN printer config {}: {e}",
            path.display()
        )
    })?;
    Ok(true)
}

fn non_empty_env(name: &str) -> Option<String> {
    std::env::var(name)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// Resolve effective LAN printer config (`CLI overrides > env vars > lan_printer.json`).
pub fn resolve_lan_config(
    overrides: &LanOverrides,
    require_serial: bool,
) -> Result<(LanPrinterConfig, String), String> {
    let cfg_path = lan_config_path();
    let disk = load_lan_config(&cfg_path)?;
    let mut sources: Vec<&'static str> = Vec::new();
    if disk.is_some() {
        sources.push("config");
    }

    let env_host = non_empty_env("M3F_PRINTER_IP");
    let env_serial = non_empty_env("M3F_PRINTER_SERIAL");
    let env_code = non_empty_env("M3F_PRINTER_ACCESS_CODE");
    let env_cert = non_empty_env("M3F_PRINTER_CERT_SHA256");
    let env_ftps = non_empty_env("M3F_PRINTER_FTPS_PORT").and_then(|s| s.parse::<u16>().ok());
    let env_mqtts = non_empty_env("M3F_PRINTER_MQTTS_PORT").and_then(|s| s.parse::<u16>().ok());
    let env_remote_dir = non_empty_env("M3F_PRINTER_REMOTE_DIR");
    let env_url_scheme = non_empty_env("M3F_PRINTER_URL_SCHEME");
    if env_host.is_some()
        || env_serial.is_some()
        || env_code.is_some()
        || env_cert.is_some()
        || env_remote_dir.is_some()
        || env_url_scheme.is_some()
    {
        sources.push("env");
    }
    if overrides.host.is_some()
        || overrides.serial.is_some()
        || overrides.access_code.is_some()
        || overrides.cert_sha256.is_some()
    {
        sources.push("cli");
    }

    let host = overrides
        .host
        .clone()
        .or(env_host)
        .or_else(|| disk.as_ref().map(|d| d.host.clone()))
        .unwrap_or_default();
    let serial = overrides
        .serial
        .clone()
        .or(env_serial)
        .or_else(|| disk.as_ref().map(|d| d.serial.clone()))
        .unwrap_or_default();
    let access_code = overrides
        .access_code
        .clone()
        .or(env_code)
        .or_else(|| disk.as_ref().map(|d| d.access_code.clone()))
        .unwrap_or_default();
    let ftps_port = overrides
        .ftps_port
        .or(env_ftps)
        .or_else(|| disk.as_ref().map(|d| d.ftps_port))
        .unwrap_or(DEFAULT_FTPS_PORT);
    let mqtts_port = overrides
        .mqtts_port
        .or(env_mqtts)
        .or_else(|| disk.as_ref().map(|d| d.mqtts_port))
        .unwrap_or(DEFAULT_MQTTS_PORT);
    let remote_dir = overrides
        .remote_dir
        .clone()
        .or(env_remote_dir)
        .or_else(|| disk.as_ref().map(|d| d.remote_dir.clone()))
        .unwrap_or_default();
    let url_scheme = overrides
        .url_scheme
        .clone()
        .or(env_url_scheme)
        .or_else(|| disk.as_ref().map(|d| d.url_scheme.clone()))
        .unwrap_or_else(|| "ftp".to_string());
    let raw_cert = overrides
        .cert_sha256
        .clone()
        .or(env_cert)
        .or_else(|| disk.as_ref().and_then(|d| d.cert_sha256.clone()));
    let cert_sha256 = match raw_cert {
        Some(s) if !s.trim().is_empty() => Some(normalize_sha256_hex(&s)?),
        _ => None,
    };

    let prereq_hint = "Enable LAN Only Mode + Developer Mode on your Bambu printer screen (Settings -> WLAN -> LAN Only Mode / Developer Mode), then run `m3f lan set --host <IP> --serial <SN> --access-code <8-DIGIT>` or set M3F_PRINTER_IP / M3F_PRINTER_SERIAL / M3F_PRINTER_ACCESS_CODE.";

    if host.trim().is_empty() {
        return Err(format!(
            "LAN_NOT_CONFIGURED: missing printer IP/host. {prereq_hint}"
        ));
    }
    if access_code.trim().is_empty() {
        return Err(format!(
            "LAN_NOT_CONFIGURED: missing 8-digit LAN access code for {host}. {prereq_hint}"
        ));
    }
    if require_serial && serial.trim().is_empty() {
        return Err(format!(
            "LAN_NOT_CONFIGURED: missing printer serial number (required for MQTTS device/<serial>/request). {prereq_hint}"
        ));
    }

    let source = if sources.is_empty() {
        "none".to_string()
    } else {
        sources.join("+")
    };
    Ok((
        LanPrinterConfig {
            schema_version: LAN_CONFIG_SCHEMA_VERSION,
            host: host.trim().to_string(),
            serial: serial.trim().to_string(),
            access_code: access_code.trim().to_string(),
            ftps_port,
            mqtts_port,
            remote_dir: remote_dir.trim().to_string(),
            url_scheme: url_scheme.trim().to_ascii_lowercase(),
            cert_sha256,
        },
        source,
    ))
}

#[must_use]
pub fn inspect_lan_config_view(overrides: &LanOverrides) -> LanPrinterConfigView {
    let path = lan_config_path();
    match resolve_lan_config(overrides, false) {
        Ok((cfg, source)) => LanPrinterConfigView {
            configured: true,
            config_path: path,
            host: Some(cfg.host),
            serial: if cfg.serial.is_empty() {
                None
            } else {
                Some(cfg.serial)
            },
            access_code_configured: !cfg.access_code.is_empty(),
            access_code_masked: mask_access_code(&cfg.access_code),
            ftps_port: cfg.ftps_port,
            mqtts_port: cfg.mqtts_port,
            remote_dir: cfg.remote_dir,
            url_scheme: cfg.url_scheme,
            cert_sha256: cfg.cert_sha256,
            source,
        },
        Err(_) => {
            let disk = load_lan_config(&path).ok().flatten();
            LanPrinterConfigView {
                configured: false,
                config_path: path,
                host: disk
                    .as_ref()
                    .map(|d| d.host.clone())
                    .filter(|s| !s.is_empty()),
                serial: disk
                    .as_ref()
                    .map(|d| d.serial.clone())
                    .filter(|s| !s.is_empty()),
                access_code_configured: disk
                    .as_ref()
                    .is_some_and(|d| !d.access_code.trim().is_empty()),
                access_code_masked: disk
                    .as_ref()
                    .map(|d| mask_access_code(&d.access_code))
                    .unwrap_or_default(),
                ftps_port: disk
                    .as_ref()
                    .map(|d| d.ftps_port)
                    .unwrap_or(DEFAULT_FTPS_PORT),
                mqtts_port: disk
                    .as_ref()
                    .map(|d| d.mqtts_port)
                    .unwrap_or(DEFAULT_MQTTS_PORT),
                remote_dir: disk
                    .as_ref()
                    .map(|d| d.remote_dir.clone())
                    .unwrap_or_default(),
                url_scheme: disk
                    .as_ref()
                    .map(|d| d.url_scheme.clone())
                    .unwrap_or_else(|| "ftp".into()),
                cert_sha256: disk.and_then(|d| d.cert_sha256),
                source: "unconfigured".into(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_and_load_lan_config_sets_0600_and_masks_secret() {
        let td = tempfile::tempdir().unwrap();
        let path = td.path().join("lan_printer.json");
        let cfg = LanPrinterConfig {
            schema_version: 1,
            host: "192.168.1.88".into(),
            serial: "01P00A123456789".into(),
            access_code: "12345678".into(),
            ftps_port: 990,
            mqtts_port: 8883,
            remote_dir: String::new(),
            url_scheme: "ftp".into(),
            cert_sha256: None,
        };
        save_lan_config(&path, &cfg).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "lan_printer.json must be chmod 0600");
        }
        let loaded = load_lan_config(&path).unwrap().unwrap();
        assert_eq!(loaded, cfg);
        assert_eq!(mask_access_code("12345678"), "******78");
        assert!(!mask_access_code("12345678").contains("123456"));
    }
}
