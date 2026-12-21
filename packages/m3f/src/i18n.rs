//! Native bilingual (`zh` / `en`) localization, terminal color policy, and
//! bounded cross-platform config storage for `m3f`.
//!
//! Precedence matches the `clis` workspace `cli-i18n` contract:
//! `--lang` > `M3F_LANG` > `CLIS_LANG` > `<config_dir>/m3f/lang.json` > OS locale.

use std::env;
use std::fs;
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use unicode_width::UnicodeWidthChar;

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

fn read_bounded_utf8(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let file = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take((MAX_CONFIG_BYTES as u64) + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() > MAX_CONFIG_BYTES {
        return None;
    }
    String::from_utf8(buf).ok()
}

#[must_use]
pub fn read_saved_lang_pref() -> LangPref {
    let Some(path) = lang_config_path() else {
        return LangPref::System;
    };
    let Some(raw) = read_bounded_utf8(&path) else {
        return LangPref::System;
    };
    serde_json::from_str::<LangConfigFile>(&raw)
        .map(|c| c.lang)
        .unwrap_or(LangPref::System)
}

pub fn save_lang_pref(pref: LangPref) -> Result<PathBuf, String> {
    let dir = config_dir().ok_or_else(|| "cannot resolve user config directory".to_string())?;
    fs::create_dir_all(&dir)
        .map_err(|e| format!("failed to create config dir {}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::symlink_metadata(&dir)
            && !meta.file_type().is_symlink()
            && meta.is_dir()
        {
            let _ = fs::set_permissions(&dir, fs::Permissions::from_mode(0o700));
        }
    }
    let path = dir.join("lang.json");
    if let Ok(meta) = fs::symlink_metadata(&path)
        && meta.file_type().is_symlink()
    {
        return Err(format!(
            "refusing to write through symlink: {}",
            path.display()
        ));
    }
    let body = serde_json::to_string_pretty(&LangConfigFile { lang: pref })
        .map_err(|e| format!("serialize lang config failed: {e}"))?;
    let tmp = dir.join(format!(".lang.json.{}.tmp", std::process::id()));
    fs::write(&tmp, format!("{body}\n"))
        .map_err(|e| format!("failed to write temp config {}: {e}", tmp.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, &path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("failed to commit config {}: {e}", path.display())
    })?;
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

/// Returns true if `text` contains any CJK Unified Ideograph (`\u{4E00}..\u{9FFF}`).
#[must_use]
pub fn contains_cjk(text: &str) -> bool {
    text.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
}
