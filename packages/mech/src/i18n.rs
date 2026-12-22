//! Bilingual runtime localization (`zh` / `en` / `system`) and terminal color detection.

use std::env;
use std::io::IsTerminal;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::io_util::{read_bounded_utf8, write_private_atomic};

pub const ENV_LANG_KEY: &str = "MECH_LANG";
pub const TOOL_DIR_NAME: &str = "mech";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Zh,
    En,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LangPref {
    Zh,
    En,
    System,
}

impl Lang {
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::Zh => "zh",
            Self::En => "en",
        }
    }

    #[must_use]
    pub fn pick<'a>(self, zh: &'a str, en: &'a str) -> &'a str {
        match self {
            Self::Zh => zh,
            Self::En => en,
        }
    }
}

impl LangPref {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "zh" | "zh-cn" | "zh_cn" | "cn" => Ok(Self::Zh),
            "en" | "en-us" | "en_us" => Ok(Self::En),
            "system" | "auto" => Ok(Self::System),
            other => Err(format!(
                "invalid language '{other}' (expected zh | en | system)"
            )),
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Zh => "zh",
            Self::En => "en",
            Self::System => "system",
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct LangConfigFile {
    lang: String,
}

#[must_use]
pub fn config_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(appdata) = env::var("APPDATA")
            && !appdata.trim().is_empty()
        {
            return PathBuf::from(appdata).join(TOOL_DIR_NAME);
        }
    }
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME")
        && !xdg.trim().is_empty()
    {
        return PathBuf::from(xdg).join(TOOL_DIR_NAME);
    }
    if let Ok(home) = env::var("HOME").or_else(|_| env::var("USERPROFILE"))
        && !home.trim().is_empty()
    {
        return PathBuf::from(home).join(".config").join(TOOL_DIR_NAME);
    }
    PathBuf::from(".").join(format!(".{TOOL_DIR_NAME}"))
}

#[must_use]
pub fn lang_config_path() -> PathBuf {
    config_dir().join("lang.json")
}

#[must_use]
pub fn read_saved_lang_pref() -> Option<LangPref> {
    let text = read_bounded_utf8(&lang_config_path(), 16 * 1024).ok()?;
    let parsed: LangConfigFile = serde_json::from_str(&text).ok()?;
    LangPref::parse(&parsed.lang).ok()
}

pub fn save_lang_pref(pref: LangPref) -> Result<PathBuf, String> {
    let p = lang_config_path();
    let payload = LangConfigFile {
        lang: pref.as_str().to_string(),
    };
    let bytes = serde_json::to_vec_pretty(&payload).map_err(|e| e.to_string())?;
    write_private_atomic(&p, &bytes)?;
    Ok(p)
}

#[must_use]
pub fn detect_system_lang() -> Lang {
    for key in ["LC_ALL", "LC_MESSAGES", "LANG"] {
        if let Ok(v) = env::var(key) {
            let low = v.trim().to_ascii_lowercase();
            if low.starts_with("zh") {
                return Lang::Zh;
            }
            if !low.is_empty() && low != "c" && low != "posix" {
                return Lang::En;
            }
        }
    }
    Lang::En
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

#[must_use]
pub fn resolve_lang_detail(cli_override: Option<LangPref>) -> ResolvedLang {
    let pick = |pref: LangPref| match pref {
        LangPref::Zh => Lang::Zh,
        LangPref::En => Lang::En,
        LangPref::System => detect_system_lang(),
    };
    let saved_preference = read_saved_lang_pref().unwrap_or(LangPref::System);
    if let Some(p) = cli_override {
        return ResolvedLang {
            locale: pick(p),
            saved_preference,
            source: LangSource::Flag,
        };
    }
    if let Ok(v) = env::var(ENV_LANG_KEY)
        && let Ok(p) = LangPref::parse(&v)
    {
        return ResolvedLang {
            locale: pick(p),
            saved_preference,
            source: LangSource::ToolEnv,
        };
    }
    if let Ok(v) = env::var("CLIS_LANG")
        && let Ok(p) = LangPref::parse(&v)
    {
        return ResolvedLang {
            locale: pick(p),
            saved_preference,
            source: LangSource::SuiteEnv,
        };
    }
    if let Some(p) = read_saved_lang_pref() {
        let source = if matches!(p, LangPref::System) {
            LangSource::System
        } else {
            LangSource::Config
        };
        return ResolvedLang {
            locale: pick(p),
            saved_preference: p,
            source,
        };
    }
    ResolvedLang {
        locale: detect_system_lang(),
        saved_preference: LangPref::System,
        source: LangSource::System,
    }
}

#[must_use]
pub fn resolve_lang(cli_override: Option<LangPref>) -> Lang {
    resolve_lang_detail(cli_override).locale
}

#[must_use]
pub fn stdout_allows_color() -> bool {
    if env::var_os("NO_COLOR").is_some() {
        return false;
    }
    if env::var("TERM").is_ok_and(|t| t.eq_ignore_ascii_case("dumb")) {
        return false;
    }
    std::io::stdout().is_terminal()
}
