#![cfg_attr(unix, allow(unsafe_code))]

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::export::OutputFormat;
use crate::i18n::{
    LangPref, Locale, MAX_CONFIG_BYTES, config_dir, plugin_dir, read_bounded_utf8_file,
    read_saved_lang_pref,
};
use crate::plugin::optimize::LosslessLevel;

pub const BUILTIN_CROSSHAIR: &str = "builtin.crosshair";
pub const BUILTIN_ARROW: &str = "builtin.arrow";
pub const BUILTIN_SHAPE: &str = "builtin.shape";
pub const BUILTIN_TEXT: &str = "builtin.text";
pub const BUILTIN_STICKER: &str = "builtin.sticker";
pub const BUILTIN_EMOJI: &str = "builtin.emoji";
pub const BUILTIN_MOSAIC: &str = "builtin.mosaic";
pub const BUILTIN_HIGHLIGHT: &str = "builtin.highlight";
pub const BUILTIN_LOUPE: &str = "builtin.loupe";
pub const BUILTIN_PIN: &str = "builtin.pin";
pub const BUILTIN_OCR: &str = "builtin.ocr";
pub const BUILTIN_SCROLL: &str = "builtin.scroll";
pub const BUILTIN_ASPECT: &str = "builtin.aspect";
pub const BUILTIN_PIXEL_SNAP: &str = "builtin.pixel_snap";
pub const BUILTIN_MARKER: &str = "builtin.marker";
pub const BUILTIN_COUNTER: &str = "builtin.counter";
pub const BUILTIN_BACKDROP: &str = "builtin.backdrop";
pub const BUILTIN_OPTIMIZE: &str = "builtin.optimize";

pub const ALL_BUILTIN_PLUGINS: [&str; 18] = [
    BUILTIN_CROSSHAIR,
    BUILTIN_ARROW,
    BUILTIN_SHAPE,
    BUILTIN_MARKER,
    BUILTIN_COUNTER,
    BUILTIN_TEXT,
    BUILTIN_STICKER,
    BUILTIN_EMOJI,
    BUILTIN_MOSAIC,
    BUILTIN_HIGHLIGHT,
    BUILTIN_LOUPE,
    BUILTIN_BACKDROP,
    BUILTIN_ASPECT,
    BUILTIN_PIXEL_SNAP,
    BUILTIN_PIN,
    BUILTIN_OCR,
    BUILTIN_SCROLL,
    BUILTIN_OPTIMIZE,
];

/// 全功能预设内置工具列表 (`builtin.crosshair` 默认不激活, 仅按需加入).
pub const FULL_PRESET_PLUGINS: [&str; 17] = [
    BUILTIN_ARROW,
    BUILTIN_SHAPE,
    BUILTIN_MARKER,
    BUILTIN_COUNTER,
    BUILTIN_TEXT,
    BUILTIN_STICKER,
    BUILTIN_EMOJI,
    BUILTIN_MOSAIC,
    BUILTIN_HIGHLIGHT,
    BUILTIN_LOUPE,
    BUILTIN_BACKDROP,
    BUILTIN_ASPECT,
    BUILTIN_PIXEL_SNAP,
    BUILTIN_PIN,
    BUILTIN_OCR,
    BUILTIN_SCROLL,
    BUILTIN_OPTIMIZE,
];

#[must_use]
pub fn is_builtin_plugin_id(id: &str) -> bool {
    ALL_BUILTIN_PLUGINS.iter().any(|b| {
        let short = b.strip_prefix("builtin.").unwrap_or(b);
        id == *b || id.eq_ignore_ascii_case(short)
    })
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[must_use]
pub fn is_builtin_preset_name(name: &str) -> bool {
    matches!(name, "minimal" | "mosaic" | "full")
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresetConfig {
    #[serde(default)]
    pub plugins: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_hover_settings_hint: Option<bool>,
}

pub const DEFAULT_MAX_CONCURRENT_EXPORTS: usize = 3;
pub const MIN_CONCURRENT_EXPORTS: usize = 1;
pub const MAX_CONCURRENT_EXPORTS: usize = 6;

fn default_true() -> bool {
    true
}

fn default_warm_standby() -> bool {
    true
}

fn default_max_concurrent_exports() -> usize {
    DEFAULT_MAX_CONCURRENT_EXPORTS
}

#[must_use]
pub const fn clamp_max_concurrent_exports(val: usize) -> usize {
    if val < MIN_CONCURRENT_EXPORTS {
        MIN_CONCURRENT_EXPORTS
    } else if val > MAX_CONCURRENT_EXPORTS {
        MAX_CONCURRENT_EXPORTS
    } else {
        val
    }
}

fn default_preset_name() -> String {
    "minimal".to_string()
}

/// 交互截图启动时的背景模式 (默认 Live 实时透视, 便于截取播放中的视频; Freeze 启动即冻结桌面, 便于保留右键菜单与 Tooltip).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum CaptureMode {
    #[default]
    Live,
    Freeze,
}

impl CaptureMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Live => "live",
            Self::Freeze => "freeze",
        }
    }

    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "live" => Some(Self::Live),
            "freeze" | "frozen" => Some(Self::Freeze),
            _ => None,
        }
    }
}

/// 窗口独立吸附截取时的背景处理策略 (默认 Transparent 透明抠出独立窗口).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum WindowBackgroundMode {
    #[default]
    Transparent,
    WithWallpaper,
}

/// 选区/窗口捕捉完成后的流转动作配置 (默认仅打开编辑工具栏; 关闭即可进入批量快速截图模式).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfterCaptureConfig {
    #[serde(default = "default_true")]
    pub open_editor: bool,
    #[serde(default)]
    pub copy_to_clipboard: bool,
    #[serde(default)]
    pub save_to_disk: bool,
    #[serde(default)]
    pub pin_to_screen: bool,
}

impl Default for AfterCaptureConfig {
    fn default() -> Self {
        Self {
            open_editor: true,
            copy_to_clipboard: false,
            save_to_disk: false,
            pin_to_screen: false,
        }
    }
}

/// 全局持久化配置 (`<config_dir>/config.json`), 单一权威来源.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapConfig {
    #[serde(default)]
    pub lang: LangPref,
    #[serde(default)]
    pub output_format: OutputFormat,
    #[serde(default)]
    pub lossless_png: LosslessLevel,
    #[serde(default = "default_max_concurrent_exports")]
    pub max_concurrent_exports: usize,
    #[serde(default)]
    pub downscale_retina_2x: bool,
    #[serde(default)]
    pub add_1px_border: bool,
    #[serde(default)]
    pub window_background: WindowBackgroundMode,
    #[serde(default)]
    pub capture_mode: CaptureMode,
    #[serde(default)]
    pub save_capture_history: bool,
    #[serde(default)]
    pub after_capture: AfterCaptureConfig,
    #[serde(default)]
    pub scroll_onboarding_dismissed: bool,
    #[serde(default)]
    pub full_preset_customized: bool,
    #[serde(default = "default_true")]
    pub show_hover_settings_hint: bool,
    #[serde(default)]
    pub highlight_outline: bool,
    #[serde(default = "default_warm_standby")]
    pub warm_standby: bool,
    #[serde(default = "default_true")]
    pub record_perf_metrics: bool,
    #[serde(default = "default_preset_name")]
    pub default_preset: String,
    #[serde(default = "default_presets_map")]
    pub presets: BTreeMap<String, PresetConfig>,
}

impl Default for SnapConfig {
    fn default() -> Self {
        Self {
            lang: LangPref::System,
            output_format: OutputFormat::Png,
            lossless_png: LosslessLevel::Balanced,
            max_concurrent_exports: DEFAULT_MAX_CONCURRENT_EXPORTS,
            downscale_retina_2x: false,
            add_1px_border: false,
            window_background: WindowBackgroundMode::Transparent,
            capture_mode: CaptureMode::Live,
            save_capture_history: false,
            after_capture: AfterCaptureConfig::default(),
            scroll_onboarding_dismissed: false,
            full_preset_customized: false,
            show_hover_settings_hint: true,
            highlight_outline: false,
            warm_standby: true,
            record_perf_metrics: true,
            default_preset: default_preset_name(),
            presets: default_presets_map(),
        }
    }
}

#[must_use]
pub fn default_presets_map() -> BTreeMap<String, PresetConfig> {
    let mut presets = BTreeMap::new();
    presets.insert(
        "minimal".to_string(),
        PresetConfig {
            plugins: Vec::new(),
            show_hover_settings_hint: Some(false),
        },
    );
    presets.insert(
        "mosaic".to_string(),
        PresetConfig {
            plugins: vec![BUILTIN_MOSAIC.to_string()],
            show_hover_settings_hint: None,
        },
    );
    presets.insert(
        "full".to_string(),
        PresetConfig {
            plugins: FULL_PRESET_PLUGINS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            show_hover_settings_hint: None,
        },
    );
    presets
}

impl SnapConfig {
    /// 规范化持久化配置字段边界 (并发导出队列槽位始终夹紧到 `1..=6`, 默认预设非空).
    pub fn normalize(&mut self) {
        self.max_concurrent_exports = clamp_max_concurrent_exports(self.max_concurrent_exports);
        if self.default_preset.trim().is_empty() {
            self.default_preset = default_preset_name();
        }
    }

    /// 基于选定插件集合创建新预设 (拒绝空名称或同名覆盖).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn create_preset(&mut self, name: &str, plugins: Vec<String>) -> Result<String, String> {
        let clean = name.trim();
        if clean.is_empty() {
            return Err("preset name must not be empty".to_string());
        }
        if self.presets.contains_key(clean) {
            return Err(format!("preset already exists: {clean}"));
        }
        let mut dedup = Vec::new();
        for p in plugins {
            if !dedup.contains(&p) {
                dedup.push(p);
            }
        }
        self.presets.insert(
            clean.to_string(),
            PresetConfig {
                plugins: dedup,
                show_hover_settings_hint: None,
            },
        );
        Ok(clean.to_string())
    }

    /// 删除自定义预设 (内置预设 `minimal` / `mosaic` / `full` 受保护不可删除).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn delete_preset(&mut self, name: &str) -> bool {
        if is_builtin_preset_name(name) || self.presets.remove(name).is_none() {
            return false;
        }
        if self.default_preset == name {
            self.default_preset = default_preset_name();
        }
        true
    }

    /// 向指定预设添加单个插件 (去重).
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn add_plugin_to_preset(&mut self, preset_name: &str, plugin_id: &str) -> bool {
        let Some(preset) = self.presets.get_mut(preset_name) else {
            return false;
        };
        if preset.plugins.iter().any(|p| p == plugin_id) {
            return false;
        }
        preset.plugins.push(plugin_id.to_string());
        if preset_name == "full" {
            self.full_preset_customized = true;
        }
        true
    }

    /// 从指定预设移除单个插件.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn remove_plugin_from_preset(&mut self, preset_name: &str, plugin_id: &str) -> bool {
        let Some(preset) = self.presets.get_mut(preset_name) else {
            return false;
        };
        if let Some(pos) = preset.plugins.iter().position(|p| p == plugin_id) {
            preset.plugins.remove(pos);
            if preset_name == "full" {
                self.full_preset_customized = true;
            }
            true
        } else {
            false
        }
    }
}

/// 幂等升级未手工修改过的 `full` 内置预设: 保留用户原有 `minimal`/`mosaic` 与自定义预设不动.
pub fn migrate_legacy_full_preset(cfg: &mut SnapConfig) {
    if cfg.full_preset_customized {
        return;
    }
    let Some(full) = cfg.presets.get_mut("full") else {
        return;
    };
    let legacy_seed = [
        BUILTIN_ARROW,
        BUILTIN_MOSAIC,
        BUILTIN_HIGHLIGHT,
        BUILTIN_LOUPE,
        BUILTIN_PIN,
    ];
    if legacy_seed
        .iter()
        .all(|id| full.plugins.iter().any(|p| p == id))
    {
        for &id in &FULL_PRESET_PLUGINS {
            if !full.plugins.iter().any(|p| p == id) {
                full.plugins.push(id.to_string());
            }
        }
    }
}

#[must_use]
pub fn main_config_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("config.json"))
}

#[must_use]
pub fn main_config_mtime() -> Option<std::time::SystemTime> {
    let path = main_config_path()?;
    fs::metadata(path).ok().and_then(|m| m.modified().ok())
}

/// 加载配置; 若 `config.json` 尚不存在, 自动继承旧版 `lang.json` 并补全三大内置预设.
#[must_use]
pub fn load_config() -> SnapConfig {
    let mut cfg = if let Some(path) = main_config_path()
        && let Some(raw) = read_bounded_utf8_file(&path, MAX_CONFIG_BYTES)
        && let Ok(parsed) = serde_json::from_str::<SnapConfig>(&raw)
    {
        parsed
    } else {
        SnapConfig {
            lang: read_saved_lang_pref(),
            ..SnapConfig::default()
        }
    };

    for (name, def_preset) in default_presets_map() {
        cfg.presets.entry(name).or_insert(def_preset);
    }
    migrate_legacy_full_preset(&mut cfg);
    cfg.normalize();
    cfg
}

fn ensure_private_dir(dir: &Path) -> Result<(), String> {
    if let Ok(pre_meta) = fs::symlink_metadata(dir)
        && (pre_meta.file_type().is_symlink() || !pre_meta.is_dir())
    {
        return Err(format!(
            "refusing to use symlink or non-directory config path: {}",
            dir.display()
        ));
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let meta = fs::symlink_metadata(dir).map_err(|e| e.to_string())?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!(
            "refusing to use symlink or non-directory config path: {}",
            dir.display()
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        // SAFETY: POSIX `geteuid()` 无副作用.
        let my_uid = unsafe { libc::geteuid() };
        if meta.uid() != my_uid {
            return Err(format!(
                "refusing to use config directory not owned by current user: {}",
                dir.display()
            ));
        }
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

fn write_private_atomic(target: &Path, body: &[u8]) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        ensure_private_dir(parent)?;
    }
    let tmp_name = format!(
        "{}.{}.tmp",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("snap"),
        std::process::id()
    );
    let tmp_path = target.with_file_name(tmp_name);
    let _ = fs::remove_file(&tmp_path);
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut f = opts.open(&tmp_path).map_err(|e| e.to_string())?;
    f.write_all(body).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        e.to_string()
    })?;
    let _ = f.flush();
    fs::rename(&tmp_path, target).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        e.to_string()
    })
}

pub fn save_config(cfg: &SnapConfig) -> Result<PathBuf, String> {
    let path =
        main_config_path().ok_or_else(|| "Unable to resolve config directory".to_string())?;
    let mut body = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    body.push('\n');
    write_private_atomic(&path, body.as_bytes())?;
    Ok(path)
}

/// 社区开放外部插件清单 (`<plugin_dir>/<id>/plugin.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExternalPluginManifest {
    pub id: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub name: HashMap<String, String>,
    #[serde(default = "default_tier")]
    pub tier: String,
    #[serde(default)]
    pub shortcut: Option<char>,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    #[serde(skip)]
    pub manifest_path: PathBuf,
}

fn default_tier() -> String {
    "action".to_string()
}

impl ExternalPluginManifest {
    #[must_use]
    pub fn localized_name(&self, locale: Locale) -> &str {
        if let Some(s) = self.name.get(locale.as_str()) {
            return s.as_str();
        }
        if locale.is_zh()
            && let Some(s) = self.name.get("zh").or_else(|| self.name.get("zh-CN"))
        {
            return s.as_str();
        }
        if let Some(s) = self
            .name
            .get("en")
            .or_else(|| self.name.get("default"))
            .or_else(|| self.name.values().next())
        {
            return s.as_str();
        }
        &self.id
    }
}

fn is_valid_external_plugin_id(id: &str) -> bool {
    let trimmed = id.trim();
    !trimmed.is_empty()
        && !trimmed.contains('/')
        && !trimmed.contains('\\')
        && !trimmed.contains("..")
        && !trimmed.contains('\0')
}

/// 校验外部 B 层插件入口点必须位于其自身插件目录边界之内, 禁止符号链接逃逸与裸 PATH 查找.
pub fn validate_external_plugin_entrypoint(
    plugin_root: &Path,
    raw_command: &str,
) -> Result<(PathBuf, PathBuf), String> {
    let cmd = raw_command.trim();
    if cmd.is_empty() || cmd.contains('\0') {
        return Err("plugin command is empty or invalid".to_string());
    }
    let canon_root = fs::canonicalize(plugin_root)
        .map_err(|e| format!("failed to canonicalize plugin dir: {e}"))?;
    let cmd_path = Path::new(cmd);
    let candidate = if cmd_path.is_absolute() {
        cmd_path.to_path_buf()
    } else {
        canon_root.join(cmd_path)
    };
    let meta_link = fs::symlink_metadata(&candidate).map_err(|e| {
        format!(
            "plugin entrypoint unavailable ({}): {e}",
            candidate.display()
        )
    })?;
    if meta_link.file_type().is_symlink() {
        let canon_target = fs::canonicalize(&candidate)
            .map_err(|e| format!("failed to resolve plugin symlink: {e}"))?;
        if !canon_target.starts_with(&canon_root) {
            return Err("plugin command symlink escapes plugin directory".to_string());
        }
    }
    let canon_cmd = fs::canonicalize(&candidate)
        .map_err(|e| format!("failed to resolve plugin entrypoint: {e}"))?;
    if !canon_cmd.starts_with(&canon_root) {
        return Err("plugin command escapes plugin directory".to_string());
    }
    let meta =
        fs::metadata(&canon_cmd).map_err(|e| format!("plugin entrypoint metadata error: {e}"))?;
    if !meta.is_file() {
        return Err("plugin entrypoint is not a regular file".to_string());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: POSIX `geteuid()` 为纯只读系统调用.
        let my_uid = unsafe { libc::geteuid() };
        let root_meta = fs::metadata(&canon_root)
            .map_err(|e| format!("plugin directory metadata error: {e}"))?;
        if root_meta.uid() != my_uid || (root_meta.mode() & 0o022) != 0 {
            return Err(
                "plugin directory must be owned by current user and not group/world-writable"
                    .to_string(),
            );
        }
        if meta.uid() != my_uid || (meta.mode() & 0o022) != 0 {
            return Err(
                "plugin entrypoint must be owned by current user and not group/world-writable"
                    .to_string(),
            );
        }
    }
    Ok((canon_root, canon_cmd))
}

/// 扫描 `<plugin_dir>/<id>/plugin.json` (仅接纳边界校验通过且未逃逸的外部插件).
#[must_use]
pub fn scan_external_plugins() -> Vec<ExternalPluginManifest> {
    let Some(dir) = plugin_dir() else {
        return Vec::new();
    };
    let Ok(canon_base) = fs::canonicalize(&dir) else {
        return Vec::new();
    };
    let Ok(entries) = fs::read_dir(&canon_base) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if fs::symlink_metadata(&p)
            .map(|m| m.file_type().is_symlink() || !m.is_dir())
            .unwrap_or(true)
        {
            continue;
        }
        let Ok(canon_p) = fs::canonicalize(&p) else {
            continue;
        };
        if !canon_p.starts_with(&canon_base) {
            continue;
        }
        let json_manifest = canon_p.join("plugin.json");
        if fs::symlink_metadata(&json_manifest)
            .map(|m| m.file_type().is_symlink() || !m.is_file())
            .unwrap_or(true)
        {
            continue;
        }
        if let Some(raw) = read_bounded_utf8_file(&json_manifest, MAX_CONFIG_BYTES)
            && let Ok(mut parsed) = serde_json::from_str::<ExternalPluginManifest>(&raw)
            && is_valid_external_plugin_id(&parsed.id)
            && validate_external_plugin_entrypoint(&canon_p, &parsed.command).is_ok()
        {
            parsed.manifest_path = json_manifest;
            out.push(parsed);
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// 本次交互会话解析后的运行时插件/预设开关.
#[derive(Debug, Clone)]
pub struct RuntimeSessionConfig {
    pub crosshair: bool,
    pub arrow: bool,
    pub shape_annotate: bool,
    pub marker: bool,
    pub counter: bool,
    pub text: bool,
    pub sticker: bool,
    pub emoji: bool,
    pub mosaic: bool,
    pub highlight: bool,
    pub highlight_outline: bool,
    pub loupe: bool,
    pub backdrop: bool,
    pub aspect: bool,
    pub pixel_snap: bool,
    pub pin: bool,
    pub ocr: bool,
    pub scroll: bool,
    pub optimize: bool,
    pub external_actions: Vec<ExternalPluginManifest>,
    pub show_hover_settings_hint: bool,
    pub output_format: OutputFormat,
    pub lossless_png: LosslessLevel,
    pub downscale_retina_2x: bool,
    pub add_1px_border: bool,
    pub window_background: WindowBackgroundMode,
    pub capture_mode: CaptureMode,
    pub save_capture_history: bool,
    pub after_capture: AfterCaptureConfig,
    pub quick_mode: bool,
}

impl RuntimeSessionConfig {
    #[cfg(test)]
    #[must_use]
    pub fn is_minimal(&self) -> bool {
        !self.crosshair
            && !self.arrow
            && !self.shape_annotate
            && !self.marker
            && !self.counter
            && !self.text
            && !self.sticker
            && !self.emoji
            && !self.mosaic
            && !self.highlight
            && !self.loupe
            && !self.backdrop
            && !self.aspect
            && !self.pixel_snap
            && !self.pin
            && !self.ocr
            && !self.scroll
            && !self.optimize
            && self.external_actions.is_empty()
    }

    pub fn resolve(
        cfg: &SnapConfig,
        preset_override: Option<&str>,
        plugins_override: Option<&str>,
        no_plugins: bool,
    ) -> Result<Self, String> {
        if no_plugins || plugins_override.is_some_and(|raw| raw.trim().eq_ignore_ascii_case("none"))
        {
            return Ok(Self {
                crosshair: false,
                arrow: false,
                shape_annotate: false,
                marker: false,
                counter: false,
                text: false,
                sticker: false,
                emoji: false,
                mosaic: false,
                highlight: false,
                highlight_outline: cfg.highlight_outline,
                loupe: false,
                backdrop: false,
                aspect: false,
                pixel_snap: false,
                pin: false,
                ocr: false,
                scroll: false,
                optimize: false,
                external_actions: Vec::new(),
                show_hover_settings_hint: false,
                output_format: cfg.output_format,
                lossless_png: cfg.lossless_png,
                downscale_retina_2x: cfg.downscale_retina_2x,
                add_1px_border: cfg.add_1px_border,
                window_background: cfg.window_background,
                capture_mode: cfg.capture_mode,
                save_capture_history: cfg.save_capture_history,
                after_capture: cfg.after_capture,
                quick_mode: !cfg.after_capture.open_editor,
            });
        }

        let (plugin_ids, preset_hint) = if let Some(csv) = plugins_override {
            let list: Vec<String> = csv
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            (list, None)
        } else {
            let name = preset_override.unwrap_or(&cfg.default_preset).trim();
            let preset = cfg
                .presets
                .get(name)
                .ok_or_else(|| format!("unknown preset: {name}"))?;
            (preset.plugins.clone(), preset.show_hover_settings_hint)
        };

        let has_id = |target: &str| -> bool {
            let short = target.strip_prefix("builtin.").unwrap_or(target);
            plugin_ids
                .iter()
                .any(|id| id == target || id.eq_ignore_ascii_case(short))
        };

        let crosshair = has_id(BUILTIN_CROSSHAIR);
        let arrow = has_id(BUILTIN_ARROW);
        let shape_annotate = has_id(BUILTIN_SHAPE);
        let marker = has_id(BUILTIN_MARKER);
        let counter = has_id(BUILTIN_COUNTER);
        let text = has_id(BUILTIN_TEXT);
        let sticker = has_id(BUILTIN_STICKER);
        let emoji = has_id(BUILTIN_EMOJI);
        let mosaic = has_id(BUILTIN_MOSAIC);
        let highlight = has_id(BUILTIN_HIGHLIGHT);
        let loupe = has_id(BUILTIN_LOUPE);
        let backdrop = has_id(BUILTIN_BACKDROP);
        let aspect = has_id(BUILTIN_ASPECT);
        let pixel_snap = has_id(BUILTIN_PIXEL_SNAP);
        let pin = has_id(BUILTIN_PIN);
        let ocr = has_id(BUILTIN_OCR);
        let scroll = has_id(BUILTIN_SCROLL);
        let optimize = has_id(BUILTIN_OPTIMIZE);

        // 严格按需加载: 若当前预设只包含内置插件或零插件, 完全跳过外部插件目录扫描与 JSON 解析
        let has_external_ids = plugin_ids.iter().any(|id| !is_builtin_plugin_id(id));
        let external_actions: Vec<ExternalPluginManifest> = if has_external_ids {
            scan_external_plugins()
                .into_iter()
                .filter(|ext| {
                    !ext.command.trim().is_empty()
                        && plugin_ids.iter().any(|id| id == &ext.id)
                        && ext.tier == "action"
                })
                .collect()
        } else {
            Vec::new()
        };

        let show_hover_settings_hint = preset_hint.unwrap_or(cfg.show_hover_settings_hint);

        Ok(Self {
            crosshair,
            arrow,
            shape_annotate,
            marker,
            counter,
            text,
            sticker,
            emoji,
            mosaic,
            highlight,
            highlight_outline: cfg.highlight_outline,
            loupe,
            backdrop,
            aspect,
            pixel_snap,
            pin,
            ocr,
            scroll,
            optimize,
            external_actions,
            show_hover_settings_hint,
            output_format: cfg.output_format,
            lossless_png: cfg.lossless_png,
            downscale_retina_2x: cfg.downscale_retina_2x,
            add_1px_border: cfg.add_1px_border,
            window_background: cfg.window_background,
            capture_mode: cfg.capture_mode,
            save_capture_history: cfg.save_capture_history,
            after_capture: cfg.after_capture,
            quick_mode: !cfg.after_capture.open_editor,
        })
    }
}

#[derive(Debug, Clone)]
pub struct ExternalActionResult {
    pub copy_text: Option<String>,
    pub message: Option<String>,
}

const MAX_PLUGIN_STDOUT_BYTES: u64 = 1_048_576;
const MAX_PLUGIN_STDERR_BYTES: u64 = 65_536;

/// 按开放 JSON stdin/stdout 协议调用外部 B 层插件 (目录沙箱隔离 + 并发限额流读取 + 超时强杀).
pub fn execute_external_action(
    manifest: &ExternalPluginManifest,
    image_path: &Path,
    width: u32,
    height: u32,
    locale: Locale,
) -> Result<ExternalActionResult, String> {
    if !is_valid_external_plugin_id(&manifest.id) {
        return Err(format!("plugin {} has invalid id", manifest.id));
    }
    let work_dir = manifest
        .manifest_path
        .parent()
        .ok_or_else(|| format!("plugin {} has missing directory", manifest.id))?;
    let (canon_root, canon_cmd) = validate_external_plugin_entrypoint(work_dir, &manifest.command)
        .map_err(|e| format!("plugin {} blocked: {e}", manifest.id))?;

    let mut cmd = Command::new(&canon_cmd);
    cmd.args(&manifest.args)
        .current_dir(&canon_root)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // 严格按白名单透传最小基础环境, 防止把 AWS/GitHub/SSH/DYLD 等宿主机敏感凭证暴露给外部插件
    for key in [
        "PATH",
        "HOME",
        "USER",
        "LOGNAME",
        "LANG",
        "LC_ALL",
        "LC_CTYPE",
        "TMPDIR",
        "TEMP",
        "TMP",
        "SYSTEMROOT",
        "COMSPEC",
    ] {
        if let Some(val) = std::env::var_os(key) {
            cmd.env(key, val);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // 独立进程组确保超时时可通过 `killpg` 终结整棵子/孙进程树, 防止孙进程持有管道写端造成死锁
        // SAFETY: `pre_exec` 仅调用异步信号安全的 `setpgid(0, 0)`.
        unsafe {
            cmd.pre_exec(|| {
                let _ = libc::setpgid(0, 0);
                Ok(())
            });
        }
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to launch plugin {}: {e}", manifest.id))?;
    #[cfg(unix)]
    let child_pid = child.id();

    let req = json!({
        "protocolVersion": 1,
        "pluginId": manifest.id,
        "imagePath": image_path.display().to_string(),
        "width": width,
        "height": height,
        "locale": locale.as_str(),
    });
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(req.to_string().as_bytes());
        let _ = stdin.write_all(b"\n");
    }

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_reader = std::thread::spawn(move || -> Vec<u8> {
        let mut buf = Vec::new();
        if let Some(pipe) = stdout_pipe {
            let _ = pipe.take(MAX_PLUGIN_STDOUT_BYTES + 1).read_to_end(&mut buf);
        }
        buf
    });
    let stderr_reader = std::thread::spawn(move || -> Vec<u8> {
        let mut buf = Vec::new();
        if let Some(pipe) = stderr_pipe {
            let _ = pipe.take(MAX_PLUGIN_STDERR_BYTES + 1).read_to_end(&mut buf);
        }
        buf
    });

    let kill_process_tree = |child: &mut std::process::Child| {
        #[cfg(unix)]
        if let Ok(pgid) = i32::try_from(child_pid)
            && pgid > 1
        {
            // SAFETY: 子进程已通过 `setpgid(0, 0)` 自建独立进程组, 负号向整组发 SIGKILL.
            unsafe {
                let _ = libc::kill(-pgid, libc::SIGKILL);
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    };

    let timeout = Duration::from_millis(manifest.timeout_ms.unwrap_or(10_000).clamp(500, 60_000));
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if start.elapsed() >= timeout => {
                kill_process_tree(&mut child);
                // 超时后不无限阻塞等待读取线程 (防止极端情况下孤儿进程继承句柄卡死主线程)
                drop(stdout_reader);
                drop(stderr_reader);
                return Err(format!("plugin {} timed out", manifest.id));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(15)),
            Err(e) => {
                kill_process_tree(&mut child);
                drop(stdout_reader);
                drop(stderr_reader);
                return Err(format!("plugin wait failed: {e}"));
            }
        }
    };

    let stdout_buf = stdout_reader.join().unwrap_or_default();
    let stderr_buf = stderr_reader.join().unwrap_or_default();
    if !status.success() {
        let stderr = String::from_utf8_lossy(&stderr_buf);
        return Err(format!(
            "plugin {} exited with error: {}",
            manifest.id,
            stderr.trim()
        ));
    }
    if stdout_buf.len() as u64 > MAX_PLUGIN_STDOUT_BYTES {
        return Err(format!("plugin {} exceeded stdout limit", manifest.id));
    }

    let stdout = String::from_utf8_lossy(&stdout_buf);
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Ok(ExternalActionResult {
            copy_text: None,
            message: None,
        });
    }
    let parsed: Value = serde_json::from_str(trimmed)
        .map_err(|e| format!("plugin {} returned invalid JSON: {e}", manifest.id))?;
    if parsed.get("ok").and_then(Value::as_bool) == Some(false) {
        let err = parsed
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("plugin reported failure");
        return Err(err.to_string());
    }
    Ok(ExternalActionResult {
        copy_text: parsed
            .get("copyText")
            .and_then(Value::as_str)
            .map(ToString::to_string),
        message: parsed
            .get("message")
            .and_then(Value::as_str)
            .map(ToString::to_string),
    })
}

const MAX_CAPTURE_HISTORY: usize = 20;

/// 单条截屏选区历史元数据 (零常驻、纯轻量 JSON 坐标记录, 不存任何像素数据).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CaptureHistoryEntry {
    pub monitor_idx: usize,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    #[serde(default)]
    pub shape_kind: usize,
    #[serde(default)]
    pub shape_text: String,
}

#[must_use]
pub fn capture_history_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("history.json"))
}

#[must_use]
pub fn load_capture_history() -> Vec<CaptureHistoryEntry> {
    let Some(path) = capture_history_path() else {
        return Vec::new();
    };
    let Some(raw) = read_bounded_utf8_file(&path, MAX_CONFIG_BYTES) else {
        return Vec::new();
    };
    let mut entries: Vec<CaptureHistoryEntry> = serde_json::from_str(&raw).unwrap_or_default();
    entries.truncate(MAX_CAPTURE_HISTORY);
    entries
}

pub fn push_history_entry(entries: &mut Vec<CaptureHistoryEntry>, entry: CaptureHistoryEntry) {
    if entry.w < 6 || entry.h < 6 {
        return;
    }
    if entries.first() == Some(&entry) {
        return;
    }
    entries.insert(0, entry);
    entries.truncate(MAX_CAPTURE_HISTORY);
}

pub fn record_capture_history(entry: CaptureHistoryEntry) {
    if entry.w < 6 || entry.h < 6 {
        return;
    }
    let Some(path) = capture_history_path() else {
        return;
    };
    let mut entries = load_capture_history();
    let prev_len = entries.len();
    let same_top = entries.first() == Some(&entry);
    if same_top && prev_len > 0 {
        return;
    }
    push_history_entry(&mut entries, entry);
    if let Ok(json) = serde_json::to_string(&entries) {
        let _ = write_private_atomic(&path, json.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_minimal_mosaic_full_and_overrides() {
        let cfg = SnapConfig::default();
        assert!(!cfg.highlight_outline);

        let min = RuntimeSessionConfig::resolve(&cfg, Some("minimal"), None, false).unwrap();
        assert!(min.is_minimal());
        assert!(
            !min.arrow && !min.mosaic && !min.highlight && !min.loupe && !min.pin && !min.optimize
        );
        assert!(!min.show_hover_settings_hint && !min.highlight_outline);

        let mos = RuntimeSessionConfig::resolve(&cfg, Some("mosaic"), None, false).unwrap();
        assert!(!mos.is_minimal());
        assert!(
            mos.mosaic && !mos.arrow && !mos.highlight && !mos.loupe && !mos.pin && !mos.optimize
        );
        assert!(mos.show_hover_settings_hint);

        let full = RuntimeSessionConfig::resolve(&cfg, Some("full"), None, false).unwrap();
        assert!(
            !full.crosshair
                && full.arrow
                && full.mosaic
                && full.highlight
                && full.loupe
                && full.pin
                && full.optimize
        );

        let custom =
            RuntimeSessionConfig::resolve(&cfg, None, Some("crosshair,arrow,pin"), false).unwrap();
        assert!(
            custom.crosshair
                && custom.arrow
                && custom.pin
                && !custom.mosaic
                && !custom.highlight
                && !custom.loupe
                && !custom.optimize
        );

        let opt_only = RuntimeSessionConfig::resolve(&cfg, None, Some("optimize"), false).unwrap();
        assert!(opt_only.optimize && !opt_only.is_minimal());

        let none = RuntimeSessionConfig::resolve(&cfg, Some("full"), None, true).unwrap();
        assert!(none.is_minimal());
        assert!(!none.optimize);
    }

    #[test]
    fn legacy_full_preset_migrates_idempotently_to_include_v6_plugins() {
        let mut cfg = SnapConfig::default();
        cfg.presets.insert(
            "full".to_string(),
            PresetConfig {
                plugins: vec![
                    BUILTIN_ARROW,
                    BUILTIN_MOSAIC,
                    BUILTIN_HIGHLIGHT,
                    BUILTIN_LOUPE,
                    BUILTIN_PIN,
                    BUILTIN_SHAPE,
                    BUILTIN_TEXT,
                    BUILTIN_STICKER,
                ]
                .into_iter()
                .map(str::to_string)
                .collect(),
                show_hover_settings_hint: None,
            },
        );
        migrate_legacy_full_preset(&mut cfg);
        let full = &cfg.presets["full"].plugins;
        assert!(full.iter().any(|p| p == BUILTIN_OCR));
        assert!(full.iter().any(|p| p == BUILTIN_SCROLL));
        assert!(full.iter().any(|p| p == BUILTIN_PIXEL_SNAP));
        assert!(full.iter().any(|p| p == BUILTIN_BACKDROP));
        assert!(full.iter().any(|p| p == BUILTIN_COUNTER));
        assert!(full.iter().any(|p| p == BUILTIN_MARKER));
        assert!(full.iter().any(|p| p == BUILTIN_ASPECT));
        assert!(full.iter().any(|p| p == BUILTIN_OPTIMIZE));
        assert!(!full.iter().any(|p| p == BUILTIN_CROSSHAIR));
    }

    #[test]
    fn preset_crud_manages_custom_presets_and_protects_builtins() {
        let mut cfg = SnapConfig::default();
        assert!(cfg.create_preset("", vec![]).is_err());
        assert!(cfg.create_preset("minimal", vec![]).is_err());
        let name = cfg
            .create_preset("focus", vec![BUILTIN_HIGHLIGHT.to_string()])
            .unwrap();
        assert_eq!(name, "focus");
        assert!(cfg.add_plugin_to_preset("focus", BUILTIN_ARROW));
        assert!(!cfg.add_plugin_to_preset("focus", BUILTIN_ARROW));
        assert_eq!(
            cfg.presets["focus"].plugins,
            vec![BUILTIN_HIGHLIGHT, BUILTIN_ARROW]
        );
        assert!(cfg.remove_plugin_from_preset("focus", BUILTIN_HIGHLIGHT));
        assert_eq!(cfg.presets["focus"].plugins, vec![BUILTIN_ARROW]);
        assert!(!cfg.delete_preset("minimal"));
        cfg.default_preset = "focus".to_string();
        assert!(cfg.delete_preset("focus"));
        assert_eq!(cfg.default_preset, "minimal");
    }

    #[test]
    fn push_history_deduplicates_prepends_and_caps_at_twenty() {
        let mut entries = Vec::new();
        for i in 0..25 {
            push_history_entry(
                &mut entries,
                CaptureHistoryEntry {
                    monitor_idx: 0,
                    x: i * 10,
                    y: 20,
                    w: 200,
                    h: 120,
                    shape_kind: 0,
                    shape_text: String::new(),
                },
            );
        }
        assert_eq!(entries.len(), 20);
        assert_eq!(entries[0].x, 240);

        let latest = entries[0].clone();
        push_history_entry(&mut entries, latest);
        assert_eq!(entries.len(), 20);
        assert_eq!(entries[0].x, 240);
    }

    #[test]
    fn external_plugin_blocks_bare_path_and_symlink_escape() {
        let root = std::env::temp_dir().join(format!("snap-sec-plugin-{}", std::process::id()));
        let plug_dir = root.join("demo");
        let outside = root.join("outside.sh");
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&plug_dir).unwrap();
        fs::write(&outside, "#!/bin/sh\necho hi\n").unwrap();

        let inside = plug_dir.join("run.sh");
        fs::write(&inside, "#!/bin/sh\necho ok\n").unwrap();
        assert!(validate_external_plugin_entrypoint(&plug_dir, "./run.sh").is_ok());

        // 禁止裸命令名从 PATH 解析或绝对路径越界
        assert!(validate_external_plugin_entrypoint(&plug_dir, "sh").is_err());
        assert!(validate_external_plugin_entrypoint(&plug_dir, "/bin/sh").is_err());
        assert!(validate_external_plugin_entrypoint(&plug_dir, "../outside.sh").is_err());

        #[cfg(unix)]
        {
            let link = plug_dir.join("escape.sh");
            std::os::unix::fs::symlink(&outside, &link).unwrap();
            assert!(validate_external_plugin_entrypoint(&plug_dir, "./escape.sh").is_err());
        }

        assert!(is_valid_external_plugin_id("community.ocr"));
        assert!(!is_valid_external_plugin_id("../bad"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn max_concurrent_exports_defaults_roundtrips_and_clamps() {
        let mut parsed: SnapConfig = serde_json::from_str("{}").expect("empty config");
        assert_eq!(
            parsed.max_concurrent_exports,
            DEFAULT_MAX_CONCURRENT_EXPORTS
        );
        parsed.normalize();
        assert_eq!(parsed.max_concurrent_exports, 3);

        let mut low: SnapConfig =
            serde_json::from_str(r#"{"maxConcurrentExports": 0}"#).expect("low value");
        low.normalize();
        assert_eq!(low.max_concurrent_exports, 1);

        let mut high: SnapConfig =
            serde_json::from_str(r#"{"maxConcurrentExports": 99}"#).expect("high value");
        high.normalize();
        assert_eq!(high.max_concurrent_exports, 6);

        let mut six: SnapConfig =
            serde_json::from_str(r#"{"maxConcurrentExports": 6}"#).expect("six value");
        six.normalize();
        assert_eq!(six.max_concurrent_exports, 6);
        let serialized = serde_json::to_string(&six).expect("serialize");
        assert!(serialized.contains(r#""maxConcurrentExports":6"#));
    }

    #[test]
    fn warm_standby_defaults_true_and_roundtrips() {
        let parsed: SnapConfig = serde_json::from_str("{}").expect("empty config");
        assert!(parsed.warm_standby);

        let disabled: SnapConfig =
            serde_json::from_str(r#"{"warmStandby": false}"#).expect("disabled warmStandby");
        assert!(!disabled.warm_standby);
        assert_eq!(disabled.capture_mode, CaptureMode::Live);
        let serialized = serde_json::to_string(&disabled).expect("serialize");
        assert!(serialized.contains(r#""warmStandby":false"#));

        let freeze_cfg: SnapConfig =
            serde_json::from_str(r#"{"captureMode": "freeze"}"#).expect("freeze captureMode");
        assert_eq!(freeze_cfg.capture_mode, CaptureMode::Freeze);
        assert!(
            serde_json::to_string(&freeze_cfg)
                .expect("serialize")
                .contains(r#""captureMode":"freeze""#)
        );
    }

    #[test]
    fn bounded_utf8_read_rejects_oversized_files_and_ensure_private_dir_rejects_symlinks() {
        let root = std::env::temp_dir().join(format!("snap-cfg-sec-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let small = root.join("small.json");
        fs::write(&small, "{\"ok\":true}").unwrap();
        assert_eq!(
            read_bounded_utf8_file(&small, 16).as_deref(),
            Some("{\"ok\":true}")
        );
        assert!(read_bounded_utf8_file(&small, 4).is_none());

        let owned_dir = root.join("owned");
        assert!(ensure_private_dir(&owned_dir).is_ok());

        #[cfg(unix)]
        {
            let link_dir = root.join("link-dir");
            std::os::unix::fs::symlink(&owned_dir, &link_dir).unwrap();
            assert!(ensure_private_dir(&link_dir).is_err());
        }

        let _ = fs::remove_dir_all(&root);
    }
}
