use std::env;
use std::fs;
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// 本地化语言枚举 (UN 五常、东亚日韩朝、中东及俄罗斯, 中文支持简体/香港繁体/澳门繁体).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Locale {
    ZhCn,
    ZhHk,
    ZhMo,
    En,
    Fr,
    Ru,
    Ja,
    Ko,
    KoKp,
    Ar,
    Fa,
    He,
    Tr,
}

impl Locale {
    pub const ALL: [Self; 13] = [
        Self::ZhCn,
        Self::ZhHk,
        Self::ZhMo,
        Self::En,
        Self::Fr,
        Self::Ru,
        Self::Ja,
        Self::Ko,
        Self::KoKp,
        Self::Ar,
        Self::Fa,
        Self::He,
        Self::Tr,
    ];

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::ZhHk => "zh-HK",
            Self::ZhMo => "zh-MO",
            Self::En => "en",
            Self::Fr => "fr",
            Self::Ru => "ru",
            Self::Ja => "ja",
            Self::Ko => "ko-KR",
            Self::KoKp => "ko-KP",
            Self::Ar => "ar",
            Self::Fa => "fa",
            Self::He => "he",
            Self::Tr => "tr",
        }
    }

    #[must_use]
    pub fn native_name(self) -> &'static str {
        match self {
            Self::ZhCn => "简体中文",
            Self::ZhHk => "繁體中文（香港）",
            Self::ZhMo => "繁體中文（澳門）",
            Self::En => "English",
            Self::Fr => "Français",
            Self::Ru => "Русский",
            Self::Ja => "日本語",
            Self::Ko => "한국어",
            Self::KoKp => "조선말",
            Self::Ar => "العربية",
            Self::Fa => "فارسی",
            Self::He => "עברית",
            Self::Tr => "Türkçe",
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
        if norm == "zh-mo" || norm == "zh-hant-mo" || norm.starts_with("zh-mo-") {
            return Some(Self::ZhMo);
        }
        if norm == "zh-hk"
            || norm == "zh-hant-hk"
            || norm.starts_with("zh-hk-")
            || norm == "zh-tw"
            || norm.starts_with("zh-hant")
            || norm.starts_with("zh-tw-")
        {
            return Some(Self::ZhHk);
        }
        if norm == "zh" || norm.starts_with("zh-hans") || norm.starts_with("zh-") {
            return Some(Self::ZhCn);
        }
        if norm == "ko-kp" || norm.starts_with("ko-kp-") {
            return Some(Self::KoKp);
        }
        let base = norm.split('-').next().unwrap_or("");
        match base {
            "en" => Some(Self::En),
            "fr" => Some(Self::Fr),
            "ru" => Some(Self::Ru),
            "ja" => Some(Self::Ja),
            "ko" => Some(Self::Ko),
            "ar" => Some(Self::Ar),
            "fa" => Some(Self::Fa),
            "he" | "iw" => Some(Self::He),
            "tr" => Some(Self::Tr),
            _ => None,
        }
    }

    #[must_use]
    pub fn is_zh(self) -> bool {
        matches!(self, Self::ZhCn | Self::ZhHk | Self::ZhMo)
    }
}

impl Serialize for Locale {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for Locale {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse_tag(&s).ok_or_else(|| serde::de::Error::custom(format!("unknown locale: {s}")))
    }
}

/// 持久化语言偏好 (`system` 跟随操作系统, 否则锁定指定语种).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LangPref {
    #[default]
    System,
    Fixed(Locale),
}

impl LangPref {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let trimmed = raw.trim().to_ascii_lowercase();
        if trimmed == "system" || trimmed == "auto" {
            return Some(Self::System);
        }
        Locale::parse_tag(&trimmed).map(Self::Fixed)
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Fixed(loc) => loc.as_str(),
        }
    }
}

impl Serialize for LangPref {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for LangPref {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        Self::parse(&s).ok_or_else(|| serde::de::Error::custom(format!("unknown lang: {s}")))
    }
}

#[derive(Debug, Deserialize)]
struct LegacyLangOnly {
    #[serde(default)]
    lang: LangPref,
}

/// 解析 `snap` 配置根目录 (`$XDG_CONFIG_HOME/snap` 或 `~/.config/snap`).
#[must_use]
pub fn config_dir() -> Option<PathBuf> {
    if let Ok(xdg) = env::var("XDG_CONFIG_HOME")
        && !xdg.trim().is_empty()
    {
        return Some(PathBuf::from(xdg).join("snap"));
    }
    #[cfg(target_os = "windows")]
    if let Ok(appdata) = env::var("APPDATA")
        && !appdata.trim().is_empty()
    {
        return Some(PathBuf::from(appdata).join("snap"));
    }
    if let Ok(home) = env::var("HOME")
        && !home.trim().is_empty()
    {
        return Some(PathBuf::from(home).join(".config").join("snap"));
    }
    None
}

/// 插件目录路径 (`$SNAP_PLUGIN_DIR` 优先, 否则 `<config_dir>/plugins`).
#[must_use]
pub fn plugin_dir() -> Option<PathBuf> {
    if let Ok(override_dir) = env::var("SNAP_PLUGIN_DIR")
        && !override_dir.trim().is_empty()
    {
        return Some(PathBuf::from(override_dir));
    }
    config_dir().map(|d| d.join("plugins"))
}

#[must_use]
pub fn lang_config_path() -> Option<PathBuf> {
    config_dir().map(|d| d.join("lang.json"))
}

/// 配置、语言与外部插件清单文本读取单文件上限 (2 MiB)，防止恶意超大文件触发内存 DoS.
pub(crate) const MAX_CONFIG_BYTES: usize = 2 * 1024 * 1024;

/// 以严格字节上限读取 UTF-8 文本文件；超过 `max_bytes` 直接返回 `None`.
pub(crate) fn read_bounded_utf8_file(path: &Path, max_bytes: usize) -> Option<String> {
    let file = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() > max_bytes {
        return None;
    }
    String::from_utf8(buf).ok()
}

#[must_use]
pub fn read_saved_lang_pref() -> LangPref {
    if let Some(cfg_dir) = config_dir() {
        let main_cfg = cfg_dir.join("config.json");
        if let Some(raw) = read_bounded_utf8_file(&main_cfg, MAX_CONFIG_BYTES)
            && let Ok(parsed) = serde_json::from_str::<LegacyLangOnly>(&raw)
        {
            return parsed.lang;
        }
    }
    let Some(path) = lang_config_path() else {
        return LangPref::System;
    };
    let Some(raw) = read_bounded_utf8_file(&path, MAX_CONFIG_BYTES) else {
        return LangPref::System;
    };
    serde_json::from_str::<LegacyLangOnly>(&raw).map_or(LangPref::System, |cfg| cfg.lang)
}

#[must_use]
pub fn detect_system_locale() -> Locale {
    // macOS 直读 NSLocale.preferredLanguages(), 不受 Karabiner/launchd 无 env 影响
    if let Some(os_tag) = crate::pal::system_preferred_language()
        && let Some(loc) = Locale::parse_tag(&os_tag)
    {
        return loc;
    }
    for key in ["LC_ALL", "LC_MESSAGES", "LANG", "AppleLocale"] {
        if let Ok(val) = env::var(key) {
            let trimmed = val.trim();
            if trimmed.is_empty() {
                continue;
            }
            let lower = trimmed.to_ascii_lowercase();
            if lower == "c" || lower == "posix" || lower.starts_with("c.") {
                return Locale::En;
            }
            if let Some(loc) = Locale::parse_tag(trimmed) {
                return loc;
            }
            return Locale::En;
        }
    }
    Locale::En
}

/// 按优先级解析运行语言: `--lang` > `SNAP_LANG` > `CLIS_LANG` > 已保存配置 > 系统语言.
#[must_use]
pub fn resolve_locale(cli_lang: Option<LangPref>) -> Locale {
    let pref = cli_lang
        .or_else(|| env::var("SNAP_LANG").ok().and_then(|v| LangPref::parse(&v)))
        .or_else(|| env::var("CLIS_LANG").ok().and_then(|v| LangPref::parse(&v)))
        .unwrap_or_else(read_saved_lang_pref);
    match pref {
        LangPref::Fixed(loc) => loc,
        LangPref::System => detect_system_locale(),
    }
}

/// 界面全量多语词条 (覆盖工具栏、Tooltip、马赛克、放大镜与设置面板).
#[derive(Debug, Clone, Copy)]
pub struct UiStrings {
    pub arrow: &'static str,
    pub mosaic: &'static str,
    pub loupe: &'static str,
    pub pin: &'static str,
    pub undo: &'static str,
    pub redo: &'static str,
    pub save: &'static str,
    pub cancel: &'static str,
    pub copy: &'static str,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub settings: &'static str,
    pub mosaic_box: &'static str,
    pub mosaic_brush: &'static str,
    pub mosaic_box_tip: &'static str,
    pub mosaic_brush_tip: &'static str,
    pub mosaic_free: &'static str,
    #[allow(dead_code)]
    pub loupe_tip: &'static str,
    pub hover_settings_chip: &'static str,
    pub settings_title: &'static str,
    pub settings_lang_label: &'static str,
    pub settings_lang_system: &'static str,
    pub settings_format_label: &'static str,
    pub settings_retina_label: &'static str,
    pub settings_png_label: &'static str,
    pub settings_preset_label: &'static str,
    pub settings_plugins_label: &'static str,
    pub settings_hint_label: &'static str,
    #[cfg_attr(target_os = "macos", allow(dead_code))]
    pub settings_shortcuts_note: &'static str,
    pub settings_nonresident_badge: &'static str,
    pub png_balanced: &'static str,
    pub png_max: &'static str,
    pub png_off: &'static str,
    pub preset_minimal: &'static str,
    pub preset_mosaic: &'static str,
    pub preset_full: &'static str,
}

/// V3 新增工具与插件本地化文案 (聚光高亮、标注多选、多形状透明裁剪、十字准星插件).
#[derive(Debug, Clone, Copy)]
pub struct V3UiStrings {
    pub crosshair: &'static str,
    pub highlight: &'static str,
    pub select: &'static str,
    pub shape: &'static str,
    pub shape_rect: &'static str,
    pub shape_rounded: &'static str,
    pub shape_ellipse: &'static str,
    pub shape_cloud: &'static str,
    pub shape_stamp: &'static str,
    pub shape_text: &'static str,
    pub shape_text_placeholder: &'static str,
    pub highlight_soft: &'static str,
    pub highlight_medium: &'static str,
    pub highlight_deep: &'static str,
    pub highlight_rounded: &'static str,
    pub highlight_sharp: &'static str,
    pub highlight_outline: &'static str,
    pub highlight_tip: &'static str,
    pub select_tip: &'static str,
    pub shape_tip: &'static str,
}

impl V3UiStrings {
    #[must_use]
    pub const fn for_locale(locale: Locale) -> Self {
        match locale {
            Locale::ZhCn => Self {
                crosshair: "十字准星",
                highlight: "高亮",
                select: "选择",
                shape: "形状",
                shape_rect: "矩形",
                shape_rounded: "圆角",
                shape_ellipse: "椭圆",
                shape_cloud: "云朵",
                shape_stamp: "邮票",
                shape_text: "文字",
                shape_text_placeholder: "输入裁剪文字...",
                highlight_soft: "柔",
                highlight_medium: "中",
                highlight_deep: "深",
                highlight_rounded: "圆角",
                highlight_sharp: "直角",
                highlight_outline: "描边",
                highlight_tip: "框选区域保持原亮度, 其余调暗 (H)",
                select_tip: "点击/框选标注多选拖拽编辑 (V)",
                shape_tip: "选区形状与透明 PNG 裁剪 (1-6, 空格移动)",
            },
            Locale::ZhHk | Locale::ZhMo => Self {
                crosshair: "十字準星",
                highlight: "高亮",
                select: "選取",
                shape: "形狀",
                shape_rect: "矩形",
                shape_rounded: "圓角",
                shape_ellipse: "橢圓",
                shape_cloud: "雲朵",
                shape_stamp: "郵票",
                shape_text: "文字",
                shape_text_placeholder: "輸入裁剪文字...",
                highlight_soft: "柔",
                highlight_medium: "中",
                highlight_deep: "深",
                highlight_rounded: "圓角",
                highlight_sharp: "直角",
                highlight_outline: "邊框",
                highlight_tip: "框選區域保持原亮度, 其餘調暗 (H)",
                select_tip: "點擊/框選標註多選拖曳編輯 (V)",
                shape_tip: "選區形狀與透明 PNG 裁剪 (1-6, 空白鍵移動)",
            },
            Locale::Fr => Self {
                crosshair: "Réticule",
                highlight: "Lumière",
                select: "Sélect.",
                shape: "Forme",
                shape_rect: "Rect",
                shape_rounded: "Arrondi",
                shape_ellipse: "Ellipse",
                shape_cloud: "Nuage",
                shape_stamp: "Timbre",
                shape_text: "Texte",
                shape_text_placeholder: "Texte...",
                highlight_soft: "Doux",
                highlight_medium: "Moyen",
                highlight_deep: "Fort",
                highlight_rounded: "Arrondi",
                highlight_sharp: "Droit",
                highlight_outline: "Contour",
                highlight_tip: "Éclairer la zone, assombrir le reste (H)",
                select_tip: "Cliquer/glisser pour éditer les annotations (V)",
                shape_tip: "Forme de découpe PNG transparent (1-6, Espace)",
            },
            Locale::Ru => Self {
                crosshair: "Перекрестие",
                highlight: "Акцент",
                select: "Выбор",
                shape: "Форма",
                shape_rect: "Прямоуг.",
                shape_rounded: "Скругл.",
                shape_ellipse: "Эллипс",
                shape_cloud: "Облако",
                shape_stamp: "Марка",
                shape_text: "Текст",
                shape_text_placeholder: "Текст...",
                highlight_soft: "Мягк",
                highlight_medium: "Сред",
                highlight_deep: "Глуб",
                highlight_rounded: "Скругл.",
                highlight_sharp: "Угол",
                highlight_outline: "Контур",
                highlight_tip: "Оставить область яркой, остальное затемнить (H)",
                select_tip: "Выделение и правка аннотаций (V)",
                shape_tip: "Форма прозрачного PNG (1-6, Пробел двигает)",
            },
            Locale::Ja => Self {
                crosshair: "クロスヘア",
                highlight: "強調",
                select: "選択",
                shape: "形状",
                shape_rect: "矩形",
                shape_rounded: "角丸",
                shape_ellipse: "楕円",
                shape_cloud: "雲形",
                shape_stamp: "切手",
                shape_text: "文字",
                shape_text_placeholder: "文字を入力...",
                highlight_soft: "弱",
                highlight_medium: "中",
                highlight_deep: "強",
                highlight_rounded: "角丸",
                highlight_sharp: "直角",
                highlight_outline: "枠線",
                highlight_tip: "選択範囲を元の明るさに保ち周囲を暗く (H)",
                select_tip: "クリック/ドラッグで複数選択・移動 (V)",
                shape_tip: "透過PNG切り抜き形状 (1-6, Spaceで移動)",
            },
            Locale::Ko | Locale::KoKp => Self {
                crosshair: "십자선",
                highlight: "강조",
                select: "선택",
                shape: "모양",
                shape_rect: "사각형",
                shape_rounded: "둥근",
                shape_ellipse: "타원",
                shape_cloud: "구름",
                shape_stamp: "우표",
                shape_text: "텍스트",
                shape_text_placeholder: "텍스트 입력...",
                highlight_soft: "약함",
                highlight_medium: "보통",
                highlight_deep: "진함",
                highlight_rounded: "둥근",
                highlight_sharp: "직각",
                highlight_outline: "윤곽선",
                highlight_tip: "선택 영역은 밝게 유지하고 주변을 어둡게 (H)",
                select_tip: "주석 클릭/드래그 다중 선택 및 이동 (V)",
                shape_tip: "투명 PNG 자르기 모양 (1-6, Space로 이동)",
            },
            Locale::Ar => Self {
                crosshair: "متقاطع",
                highlight: "إبراز",
                select: "تحديد",
                shape: "شكل",
                shape_rect: "مستطيل",
                shape_rounded: "مدور",
                shape_ellipse: "بيضاوي",
                shape_cloud: "سحابة",
                shape_stamp: "طابع",
                shape_text: "نص",
                shape_text_placeholder: "أدخل النص...",
                highlight_soft: "خفيف",
                highlight_medium: "متوسط",
                highlight_deep: "داكن",
                highlight_rounded: "مدور",
                highlight_sharp: "حاد",
                highlight_outline: "إطار",
                highlight_tip: "إبقاء المنطقة ساطعة وتعتيم الباقي (H)",
                select_tip: "تحديد متعدد وتحريك التعليقات (V)",
                shape_tip: "شكل القص الشفاف PNG (1-6, Space للتحريك)",
            },
            Locale::Fa => Self {
                crosshair: "خط متقاطع",
                highlight: "برجسته‌سازی",
                select: "انتخاب",
                shape: "شکل",
                shape_rect: "مستطیل",
                shape_rounded: "گرد",
                shape_ellipse: "بیضی",
                shape_cloud: "ابر",
                shape_stamp: "تمبر",
                shape_text: "متن",
                shape_text_placeholder: "متن...",
                highlight_soft: "ملایم",
                highlight_medium: "متوسط",
                highlight_deep: "تیره",
                highlight_rounded: "گرد",
                highlight_sharp: "تیز",
                highlight_outline: "حاشیه",
                highlight_tip: "ناحیه انتخاب روشن بماند (H)",
                select_tip: "انتخاب و جابجایی حاشیه‌ها (V)",
                shape_tip: "برش PNG شفاف (1-6, Space)",
            },
            Locale::He => Self {
                crosshair: "כוונת",
                highlight: "הדגשה",
                select: "בחירה",
                shape: "צורה",
                shape_rect: "מלבן",
                shape_rounded: "מעוגל",
                shape_ellipse: "אליפסה",
                shape_cloud: "ענן",
                shape_stamp: "בול",
                shape_text: "טקסט",
                shape_text_placeholder: "הקלד טקסט...",
                highlight_soft: "רך",
                highlight_medium: "בינוני",
                highlight_deep: "כהה",
                highlight_rounded: "מעוגל",
                highlight_sharp: "חד",
                highlight_outline: "מתאר",
                highlight_tip: "האר אזור נבחר והחשך סביבו (H)",
                select_tip: "בחר והזז הערות (V)",
                shape_tip: "צורת חיתוך שקופה (1-6, Space)",
            },
            Locale::Tr => Self {
                crosshair: "Artı İmleci",
                highlight: "Vurgula",
                select: "Seç",
                shape: "Şekil",
                shape_rect: "Dikdörtgen",
                shape_rounded: "Yuvarlak",
                shape_ellipse: "Elips",
                shape_cloud: "Bulut",
                shape_stamp: "Pul",
                shape_text: "Metin",
                shape_text_placeholder: "Metin...",
                highlight_soft: "Hafif",
                highlight_medium: "Orta",
                highlight_deep: "Koyu",
                highlight_rounded: "Yuvarlak",
                highlight_sharp: "Keskin",
                highlight_outline: "Çerçeve",
                highlight_tip: "Seçili alanı parlak tut, çevreyi karart (H)",
                select_tip: "Ek açıklamaları seç ve taşı (V)",
                shape_tip: "Şeffaf PNG kesim şekli (1-6, Space)",
            },
            Locale::En => Self {
                crosshair: "Crosshair",
                highlight: "Highlight",
                select: "Select",
                shape: "Shape",
                shape_rect: "Rect",
                shape_rounded: "Rounded",
                shape_ellipse: "Ellipse",
                shape_cloud: "Cloud",
                shape_stamp: "Stamp",
                shape_text: "Text",
                shape_text_placeholder: "Type text...",
                highlight_soft: "Soft",
                highlight_medium: "Medium",
                highlight_deep: "Deep",
                highlight_rounded: "Rounded",
                highlight_sharp: "Sharp",
                highlight_outline: "Outline",
                highlight_tip: "Keep region bright, dim surroundings (H)",
                select_tip: "Click/drag to select & edit annotations (V)",
                shape_tip: "Transparent PNG cutout shape (1-6, Space moves)",
            },
        }
    }
}

/// V4 新增手绘贴纸、文字/形状/贴纸插件、直线/双箭头及放大镜 2.0 本地化文案.
#[derive(Debug, Clone, Copy)]
pub struct V4UiStrings {
    pub shape_annotate: &'static str,
    pub text_annotate: &'static str,
    pub sticker_annotate: &'static str,
    pub emoji_annotate: &'static str,
    pub arrow_single: &'static str,
    pub arrow_double: &'static str,
    pub arrow_line: &'static str,
    pub shape_box_rect: &'static str,
    pub shape_box_ellipse: &'static str,
    pub loupe_mode_lens: &'static str,
    pub loupe_mode_content: &'static str,
    pub loupe_border: &'static str,
    pub text_placeholder: &'static str,
    pub text_tip: &'static str,
    pub text_style_badge: &'static str,
    pub text_style_sticker: &'static str,
    pub shape_box_tip: &'static str,
    pub sticker_tip: &'static str,
    pub emoji_tip: &'static str,
    pub emoji_search_hint: &'static str,
    pub arrow_tip: &'static str,
    pub loupe_tip: &'static str,
    pub highlight_radius_tip: &'static str,
    pub sticker_pointer_tip: &'static str,
    pub ocr_label: &'static str,
    pub ocr_tip: &'static str,
    pub scroll_label: &'static str,
    pub scroll_tip: &'static str,
}

impl V4UiStrings {
    #[must_use]
    pub const fn for_locale(locale: Locale) -> Self {
        match locale {
            Locale::ZhCn => Self {
                shape_annotate: "框选标注",
                text_annotate: "文字",
                sticker_annotate: "贴纸",
                emoji_annotate: "Emoji",
                arrow_single: "单箭头",
                arrow_double: "双向",
                arrow_line: "直线",
                shape_box_rect: "矩形",
                shape_box_ellipse: "圆形/椭圆",
                loupe_mode_lens: "移镜",
                loupe_mode_content: "移内容",
                loupe_border: "边框",
                text_placeholder: "输入标注文字...",
                text_tip: "圆角标签/贴纸文字标注 · 支持多语言输入法 (T · Tab切换 · ⌘Enter完成)",
                text_style_badge: "标签底板",
                text_style_sticker: "贴纸描边",
                shape_box_tip: "手绘贴纸矩形与圆形/椭圆框选 (B · Tab切换)",
                sticker_tip: "指示贴纸与徽章 (K · 拖拽指向 · 选中可拖角旋转)",
                emoji_tip: "全部 Unicode 彩色 Emoji 选择器 (E · 点击打开面板)",
                emoji_search_hint: "搜索全部 Emoji (支持中文/英文)...",
                arrow_tip: "手绘贴纸箭头/双向/直线 (A · Tab切换)",
                loupe_tip: "放大镜 (Z · Alt拖拽移内容 · 滚轮缩放/⌥调边框)",
                highlight_radius_tip: "圆角大小滑块 (拖动或滚轮连续调节)",
                sticker_pointer_tip: "切换方向指针贴纸 / 纯圆徽章",
                ocr_label: "文字识别",
                ocr_tip: "本地离线 OCR 取字 (O · 绝不上传网络)",
                scroll_label: "长截图",
                scroll_tip: "滚动截长图 (L · 自动/手动滚动拼接)",
            },
            Locale::ZhHk | Locale::ZhMo => Self {
                shape_annotate: "框選標註",
                text_annotate: "文字",
                sticker_annotate: "貼紙",
                emoji_annotate: "Emoji",
                arrow_single: "單箭頭",
                arrow_double: "雙向",
                arrow_line: "直線",
                shape_box_rect: "矩形",
                shape_box_ellipse: "圓形/橢圓",
                loupe_mode_lens: "移鏡",
                loupe_mode_content: "移內容",
                loupe_border: "邊框",
                text_placeholder: "輸入標註文字...",
                text_tip: "圓角標籤/貼紙文字標註 · 支援多語言輸入法 (T · Tab切換 · ⌘Enter完成)",
                text_style_badge: "標籤底板",
                text_style_sticker: "貼紙描邊",
                shape_box_tip: "手繪貼紙矩形與圓形/橢圓框選 (B · Tab切換)",
                sticker_tip: "指示貼紙與徽章 (K · 拖曳指向)",
                emoji_tip: "全部 Unicode 彩色 Emoji 選擇器 (E)",
                emoji_search_hint: "搜尋全部 Emoji (中文/English)...",
                arrow_tip: "手繪貼紙箭頭/雙向/直線 (A · Tab切換)",
                loupe_tip: "放大鏡 (Z · Alt拖曳移內容 · 滾輪縮放/⌥調邊框)",
                highlight_radius_tip: "圓角半徑滑桿 (拖曳或滾輪調節)",
                sticker_pointer_tip: "切換方向指標貼紙 / 純圓徽章",
                ocr_label: "文字辨識",
                ocr_tip: "本機離線 OCR 取字 (O · 絕不上傳網路)",
                scroll_label: "捲動長圖",
                scroll_tip: "捲動截長圖 (L · 自動/手動捲動拼接)",
            },
            Locale::Ja => Self {
                shape_annotate: "図形",
                text_annotate: "文字",
                sticker_annotate: "スタンプ",
                emoji_annotate: "絵文字",
                arrow_single: "矢印",
                arrow_double: "両矢印",
                arrow_line: "直線",
                shape_box_rect: "矩形",
                shape_box_ellipse: "楕円/丸",
                loupe_mode_lens: "枠移動",
                loupe_mode_content: "中身移動",
                loupe_border: "枠線",
                text_placeholder: "テキストを入力...",
                text_tip: "バッジ/ステッカー文字注釈・多言語IME対応 (T · Tab切替 · ⌘Enter)",
                text_style_badge: "バッジ",
                text_style_sticker: "ステッカー",
                shape_box_tip: "手書き風矩形・楕円注釈 (B · Tab切替)",
                sticker_tip: "矢印付き・バッジスタンプ (K)",
                emoji_tip: "全 Unicode カラー絵文字ピッカー (E)",
                emoji_search_hint: "絵文字を検索...",
                arrow_tip: "手書き風矢印/両矢印/直線 (A · Tab切替)",
                loupe_tip: "ルーペ (Z · Altドラッグ中身移動 · ホイール倍率/⌥枠線)",
                highlight_radius_tip: "角丸半径スライダー",
                sticker_pointer_tip: "方向ポインタ切替",
                ocr_label: "文字認識",
                ocr_tip: "ローカルオフライン OCR (O · 外部送信なし)",
                scroll_label: "縦長撮影",
                scroll_tip: "スクロール長尺キャプチャ (L)",
            },
            Locale::Ko | Locale::KoKp => Self {
                shape_annotate: "도형",
                text_annotate: "텍스트",
                sticker_annotate: "스티커",
                emoji_annotate: "이모지",
                arrow_single: "화살표",
                arrow_double: "양방향",
                arrow_line: "직선",
                shape_box_rect: "사각형",
                shape_box_ellipse: "원/타원",
                loupe_mode_lens: "렌즈",
                loupe_mode_content: "내용",
                loupe_border: "테두리",
                text_placeholder: "텍스트 입력...",
                text_tip: "배지/스티커 텍스트 주석 · 다국어 입력기 지원 (T · Tab · ⌘Enter)",
                text_style_badge: "배지",
                text_style_sticker: "스티커",
                shape_box_tip: "손그림 스타일 사각형·원/타원 (B · Tab)",
                sticker_tip: "포인터/배지 스티커 (K)",
                emoji_tip: "전체 유니코드 컬러 이모지 선택기 (E)",
                emoji_search_hint: "이모지 검색...",
                arrow_tip: "손그림 화살표/양방향/직선 (A · Tab)",
                loupe_tip: "돋보기 (Z · Alt 드래그 내용 이동 · 휠 배율/⌥ 테두리)",
                highlight_radius_tip: "모서리 둥글기 슬라이더",
                sticker_pointer_tip: "포인터 화살표 전환",
                ocr_label: "텍스트 인식",
                ocr_tip: "오프라인 로컬 OCR (O · 외부 전송 없음)",
                scroll_label: "스크롤 캡처",
                scroll_tip: "길게 스크롤 캡처 (L)",
            },
            Locale::Fr => Self {
                shape_annotate: "Formes",
                text_annotate: "Texte",
                sticker_annotate: "Sticker",
                emoji_annotate: "Emoji",
                arrow_single: "Flèche",
                arrow_double: "Double",
                arrow_line: "Ligne",
                shape_box_rect: "Rect",
                shape_box_ellipse: "Cercle",
                loupe_mode_lens: "Loupe",
                loupe_mode_content: "Contenu",
                loupe_border: "Bord",
                text_placeholder: "Saisir le texte...",
                text_tip: "Badge / sticker texte · IME multilingue (T · Tab · ⌘Enter)",
                text_style_badge: "Badge",
                text_style_sticker: "Sticker",
                shape_box_tip: "Rectangle et ellipse dessinés main (B)",
                sticker_tip: "Autocollants pointe / badge (K)",
                emoji_tip: "Sélecteur complet d'Emoji Apple (E)",
                emoji_search_hint: "Rechercher un emoji...",
                arrow_tip: "Flèche, double flèche & ligne (A · Tab)",
                loupe_tip: "Loupe (Z · Alt déplacer contenu · Molette)",
                highlight_radius_tip: "Curseur d'arrondi",
                sticker_pointer_tip: "Pointe directionnelle / badge",
                ocr_label: "OCR local",
                ocr_tip: "OCR local hors ligne (O · aucun envoi réseau)",
                scroll_label: "Défilement",
                scroll_tip: "Capture longue par défilement (L)",
            },
            Locale::Ru => Self {
                shape_annotate: "Фигуры",
                text_annotate: "Текст",
                sticker_annotate: "Стикер",
                emoji_annotate: "Эмодзи",
                arrow_single: "Стрелка",
                arrow_double: "Двойная",
                arrow_line: "Линия",
                shape_box_rect: "Прямоуг.",
                shape_box_ellipse: "Эллипс",
                loupe_mode_lens: "Лупа",
                loupe_mode_content: "Область",
                loupe_border: "Рамка",
                text_placeholder: "Введите текст...",
                text_tip: "Плашка / стикер · Поддержка IME (T · Tab · ⌘Enter)",
                text_style_badge: "Плашка",
                text_style_sticker: "Стикер",
                shape_box_tip: "Прямоугольник и овал от руки (B · Tab)",
                sticker_tip: "Указатели и значки (K)",
                emoji_tip: "Полная палитра эмодзи Unicode (E)",
                emoji_search_hint: "Поиск эмодзи...",
                arrow_tip: "Стрелка / двойная / линия (A · Tab)",
                loupe_tip: "Лупа (Z · Alt сдвиг области · Колесо)",
                highlight_radius_tip: "Ползунок скругления углов",
                sticker_pointer_tip: "Указатель / значок",
                ocr_label: "Текст OCR",
                ocr_tip: "Локальный оффлайн OCR (O · без сети)",
                scroll_label: "Длинный снимок",
                scroll_tip: "Снимок с прокруткой (L)",
            },
            Locale::Ar => Self {
                shape_annotate: "أشكال",
                text_annotate: "نص",
                sticker_annotate: "ملصق",
                emoji_annotate: "إيموجي",
                arrow_single: "سهم",
                arrow_double: "مزدوج",
                arrow_line: "خط",
                shape_box_rect: "مستطيل",
                shape_box_ellipse: "بيضاوي",
                loupe_mode_lens: "عدسة",
                loupe_mode_content: "محتوى",
                loupe_border: "حد",
                text_placeholder: "اكتب النص...",
                text_tip: "شارة / ملصق نصي · دعم اللغات (T · Tab · ⌘Enter)",
                text_style_badge: "شارة",
                text_style_sticker: "ملصق",
                shape_box_tip: "مستطيل ودائرة يدوية (B · Tab)",
                sticker_tip: "ملصقات الإشارة والشارات !/?/✓/★ (K)",
                emoji_tip: "منتقي جميع رموز الإيموجي (E)",
                emoji_search_hint: "ابحث عن إيموجي...",
                arrow_tip: "سهم أو خط (A · Tab)",
                loupe_tip: "عدسة مكبرة (Z · Alt لتحريك المحتوى)",
                highlight_radius_tip: "شريط استدارة الزوايا",
                sticker_pointer_tip: "ملصق بمؤشر / شارة",
                ocr_label: "التعرف على النص",
                ocr_tip: "التعرف المحلي على النص (O · دون إنترنت)",
                scroll_label: "التمرير",
                scroll_tip: "لقطة طويلة بالتمرير (L)",
            },
            Locale::Fa => Self {
                shape_annotate: "شکل",
                text_annotate: "متن",
                sticker_annotate: "برچسب",
                emoji_annotate: "ایموجی",
                arrow_single: "فلش",
                arrow_double: "دوسویه",
                arrow_line: "خط",
                shape_box_rect: "مستطیل",
                shape_box_ellipse: "بیضی",
                loupe_mode_lens: "ذره‌بین",
                loupe_mode_content: "محتوا",
                loupe_border: "کادر",
                text_placeholder: "متن را بنویسید...",
                text_tip: "نشان / برچسب متنی · پشتیبانی از زبان‌ها (T · Tab)",
                text_style_badge: "نشان",
                text_style_sticker: "برچسب",
                shape_box_tip: "مستطیل و دایره دست‌نویس (B)",
                sticker_tip: "نشان‌های اشاره‌گر !/?/✓/★ (K)",
                emoji_tip: "انتخابگر کامل ایموجی (E)",
                emoji_search_hint: "جستجوی ایموجی...",
                arrow_tip: "فلش یا خط (A · Tab)",
                loupe_tip: "ذره‌بین (Z · Alt جابجایی محتوا)",
                highlight_radius_tip: "لغزنده گردی گوشه‌ها",
                sticker_pointer_tip: "نشانگر فلش‌دار / ساده",
                ocr_label: "استخراج متن",
                ocr_tip: "OCR محلی آفلاین (O · بدون ارسال)",
                scroll_label: "اسکرول",
                scroll_tip: "اسکرین‌شات اسکرول طولانی (L)",
            },
            Locale::He => Self {
                shape_annotate: "צורות",
                text_annotate: "טקסט",
                sticker_annotate: "מדבקה",
                emoji_annotate: "אימוג׳י",
                arrow_single: "חץ",
                arrow_double: "דו־צדדי",
                arrow_line: "קו",
                shape_box_rect: "מלבן",
                shape_box_ellipse: "אליפסה",
                loupe_mode_lens: "זכוכית",
                loupe_mode_content: "תוכן",
                loupe_border: "מסגרת",
                text_placeholder: "הקלד טקסט...",
                text_tip: "תגית / מדבקת טקסט · תמיכת שפות (T · Tab)",
                text_style_badge: "תגית",
                text_style_sticker: "מדבקה",
                shape_box_tip: "מלבן ועיגול ידניים (B)",
                sticker_tip: "תגי הצבעה וסמלים !/?/✓/★ (K)",
                emoji_tip: "בוחר אימוג׳י מלא (E)",
                emoji_search_hint: "חיפוש אימוג׳י...",
                arrow_tip: "חץ או קו (A · Tab)",
                loupe_tip: "זכוכית מגדלת (Z · Alt הזזת תוכן)",
                highlight_radius_tip: "מחוון פינות מעוגלות",
                sticker_pointer_tip: "מצביע כיוון / תג",
                ocr_label: "זיהוי טקסט",
                ocr_tip: "זיהוי טקסט מקומי (O · ללא רשת)",
                scroll_label: "גלילה",
                scroll_tip: "צילום גלילה ארוך (L)",
            },
            Locale::Tr => Self {
                shape_annotate: "Şekil",
                text_annotate: "Metin",
                sticker_annotate: "Çıkartma",
                emoji_annotate: "Emoji",
                arrow_single: "Ok",
                arrow_double: "Çift Ok",
                arrow_line: "Çizgi",
                shape_box_rect: "Kutu",
                shape_box_ellipse: "Elips",
                loupe_mode_lens: "Mercek",
                loupe_mode_content: "İçerik",
                loupe_border: "Kenar",
                text_placeholder: "Metin yazın...",
                text_tip: "Rozet / çıkartma metin · Çoklu dil IME (T · Tab · ⌘Enter)",
                text_style_badge: "Rozet",
                text_style_sticker: "Çıkartma",
                shape_box_tip: "El çizimi kutu ve elips (B · Tab)",
                sticker_tip: "Yön işaretçi ve rozetler (K)",
                emoji_tip: "Tam Unicode Emoji seçici (E)",
                emoji_search_hint: "Emoji ara...",
                arrow_tip: "Ok, çift ok ve çizgi (A · Tab)",
                loupe_tip: "Büyüteç (Z · Alt ile içerik kaydır)",
                highlight_radius_tip: "Köşe yarıçapı kaydırıcısı",
                sticker_pointer_tip: "Yön oku / rozet",
                ocr_label: "Yerel OCR",
                ocr_tip: "Çevrimdışı yerel OCR (O · ağa göndermez)",
                scroll_label: "Uzun Ekran",
                scroll_tip: "Kaydırarak uzun görüntü al (L)",
            },
            Locale::En => Self {
                shape_annotate: "Shapes",
                text_annotate: "Text",
                sticker_annotate: "Stickers",
                emoji_annotate: "Emoji",
                arrow_single: "Arrow",
                arrow_double: "Double",
                arrow_line: "Line",
                shape_box_rect: "Rect",
                shape_box_ellipse: "Circle",
                loupe_mode_lens: "Lens",
                loupe_mode_content: "Content",
                loupe_border: "Border",
                text_placeholder: "Type annotation...",
                text_tip: "Pill badge / sticker text · Multi-language IME (T · Tab cycles · ⌘Enter finishes)",
                text_style_badge: "Badge",
                text_style_sticker: "Sticker",
                shape_box_tip: "Hand-drawn sticker box & circle (B · Tab flips)",
                sticker_tip: "Pointer callout & badge stamps (K · Drag to aim)",
                emoji_tip: "Full Unicode Apple Color Emoji picker (E)",
                emoji_search_hint: "Search all emoji...",
                arrow_tip: "Sketch arrow / double / line (A · Tab cycles)",
                loupe_tip: "Loupe (Z · Alt-drag pans content · Wheel zoom/⌥ border)",
                highlight_radius_tip: "Corner radius slider (drag or scroll)",
                sticker_pointer_tip: "Toggle directional pointer vs plain badge",
                ocr_label: "Local OCR",
                ocr_tip: "On-device offline OCR text extract (O · zero network)",
                scroll_label: "Scroll",
                scroll_tip: "Scrolling long capture (L)",
            },
        }
    }
}

/// V6 闭环交互与设置面板本地化文案 (涵盖 13 门语言: 马克笔 / 数字贴纸 / 背景美化 / 像素贴边 / 纵横比 / 快速模式 / 捕捉后行为 / 历史 / 关于 / 滚动权限引导).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, Copy)]
pub struct V6UiStrings {
    pub marker_label: &'static str,
    pub marker_tip: &'static str,
    pub marker_text_snap_tip: &'static str,
    pub marker_style_highlight: &'static str,
    pub marker_style_wave: &'static str,
    pub marker_style_underline: &'static str,
    pub highlight_outline_color_tip: &'static str,
    pub highlight_outline_width_tip: &'static str,
    pub optimize_label: &'static str,
    pub save_optimized_tip: &'static str,
    pub counter_label: &'static str,
    pub counter_tip: &'static str,
    pub backdrop_label: &'static str,
    pub backdrop_tip: &'static str,
    pub backdrop_none: &'static str,
    pub backdrop_blur: &'static str,
    pub backdrop_padding: &'static str,
    pub pixel_snap_label: &'static str,
    pub pixel_snap_tip: &'static str,
    pub aspect_label: &'static str,
    pub aspect_tip: &'static str,
    pub aspect_swap_tip: &'static str,
    pub aspect_freeform: &'static str,
    pub shape_outline_tip: &'static str,
    pub shape_filled_tip: &'static str,
    pub quick_mode_label: &'static str,
    pub border_1px_label: &'static str,
    pub window_bg_label: &'static str,
    pub window_bg_transparent: &'static str,
    pub window_bg_wallpaper: &'static str,
    pub after_capture_tab: &'static str,
    pub after_open_editor: &'static str,
    pub after_copy: &'static str,
    pub after_save: &'static str,
    pub after_pin: &'static str,
    pub after_save_dir: &'static str,
    pub history_tab: &'static str,
    pub history_toggle_label: &'static str,
    pub history_open_btn: &'static str,
    pub history_title: &'static str,
    pub history_empty: &'static str,
    pub history_clear_btn: &'static str,
    pub history_copy: &'static str,
    pub history_pin: &'static str,
    pub history_reveal: &'static str,
    pub history_delete: &'static str,
    pub about_tab: &'static str,
    pub about_tagline: &'static str,
    pub about_version: &'static str,
    pub about_arch: &'static str,
    pub about_perm_screen: &'static str,
    pub about_perm_access: &'static str,
    pub about_perm_granted: &'static str,
    pub about_perm_missing: &'static str,
    pub about_isolation_note: &'static str,
    pub scroll_guide_title: &'static str,
    pub scroll_guide_steps: &'static str,
    pub scroll_guide_perm_missing: &'static str,
    pub scroll_guide_open_perm: &'static str,
    pub scroll_guide_dismiss: &'static str,
    pub pin_copy_tip: &'static str,
    pub pin_copied: &'static str,
    pub pin_close_tip: &'static str,
    pub pin_esc_hint: &'static str,
}

impl V6UiStrings {
    #[must_use]
    pub const fn for_locale(locale: Locale) -> Self {
        match locale {
            Locale::ZhCn => Self {
                marker_label: "马克笔",
                marker_tip: "荧光马克笔高亮笔刷 (D · 按住 Shift 拉直)",
                marker_text_snap_tip: "文字行吸附 (开启时单击整行高亮 / 拖选词组 · 按住 Option 自由手绘)",
                marker_style_highlight: "马克笔涂色",
                marker_style_wave: "波浪下划线",
                marker_style_underline: "手绘下划线",
                highlight_outline_color_tip: "描边颜色",
                highlight_outline_width_tip: "描边粗细 (2~6pt)",
                optimize_label: "无损压缩",
                save_optimized_tip: "无损压缩保存 (Shift+S · 按住 Option 无损压缩并复制)",
                counter_label: "序号",
                counter_tip: "序号步骤贴纸 (N · 点击自动递增 · 滚轮/数字键改数)",
                backdrop_label: "背景",
                backdrop_tip: "截图背景美化与高斯虚化背衬 (W)",
                backdrop_none: "无背景",
                backdrop_blur: "虚化原图",
                backdrop_padding: "边距",
                pixel_snap_label: "贴边吸附",
                pixel_snap_tip: "自动识别图标/主体轮廓并收紧选区至边缘像素 (F)",
                aspect_label: "比例尺",
                aspect_tip: "直接编辑宽高或选择固定纵横比预设",
                aspect_swap_tip: "互换宽度与高度",
                aspect_freeform: "自由比例",
                shape_outline_tip: "空心边框模式",
                shape_filled_tip: "实心填色贴纸模式",
                quick_mode_label: "快速截图 (跳过编辑直出)",
                border_1px_label: "给截屏添加 1px 自适应对比边框",
                window_bg_label: "窗口捕获背景",
                window_bg_transparent: "透明背景 (默认剔除桌面)",
                window_bg_wallpaper: "包含壁纸阴影",
                after_capture_tab: "捕捉后",
                after_open_editor: "打开截图编辑器 (关闭即为快速模式)",
                after_copy: "自动复制到剪贴板",
                after_save: "自动保存到默认目录",
                after_pin: "自动置顶贴图",
                after_save_dir: "保存位置",
                history_tab: "历史",
                history_toggle_label: "保留最近截屏历史 (默认关闭)",
                history_open_btn: "打开历史记录 (⌘H)",
                history_title: "Snap 截屏历史",
                history_empty: "暂无截屏历史记录",
                history_clear_btn: "清空历史",
                history_copy: "复制",
                history_pin: "置顶贴图",
                history_reveal: "在访达中显示",
                history_delete: "删除",
                about_tab: "关于",
                about_tagline: "轻量跨端截图与标注工具",
                about_version: "版本",
                about_arch: "CPU 架构",
                about_perm_screen: "屏幕录制权限",
                about_perm_access: "辅助功能权限",
                about_perm_granted: "已授权",
                about_perm_missing: "未授权",
                about_isolation_note: "按需运行 · 未启用插件零加载",
                scroll_guide_title: "滚动截长图引导",
                scroll_guide_steps: "1. 在目标窗口内匀速上/下/左/右滚动   2. 或选方向点自动滚动   3. 按 Enter / 点击完成保存",
                scroll_guide_perm_missing: "缺少「屏幕录制」或「辅助功能」权限，请先授权以获得完整长截图体验",
                scroll_guide_open_perm: "前往系统设置授权",
                scroll_guide_dismiss: "不再提示",
                pin_copy_tip: "复制当前贴图 (保持置顶)",
                pin_copied: "已复制",
                pin_close_tip: "关闭此贴图 (Esc 关闭全部贴图)",
                pin_esc_hint: "Esc 全部关闭",
            },
            Locale::ZhHk | Locale::ZhMo => Self {
                marker_label: "螢光筆",
                marker_tip: "螢光馬克筆刷 (D · 按住 Shift 拉直)",
                marker_text_snap_tip: "文字行智慧吸附 (開啟時單擊整行高亮 / 拖選片語 · 按住 Option 自由手繪)",
                marker_style_highlight: "螢光筆塗色",
                marker_style_wave: "波浪底線",
                marker_style_underline: "手繪底線",
                highlight_outline_color_tip: "邊框顏色",
                highlight_outline_width_tip: "邊框粗細 (2~6pt)",
                optimize_label: "無損壓縮",
                save_optimized_tip: "無損壓縮儲存 (Shift+S · 按住 Option 無損壓縮並複製)",
                counter_label: "序號",
                counter_tip: "序號步驟貼紙 (N · 自動遞增 · 滾輪/數字鍵改數)",
                backdrop_label: "背景",
                backdrop_tip: "截圖背景美化與高斯虛化背襯 (W)",
                backdrop_none: "無背景",
                backdrop_blur: "虛化原圖",
                backdrop_padding: "邊距",
                pixel_snap_label: "貼邊吸附",
                pixel_snap_tip: "自動貼緊圖示與主體邊緣像素 (F)",
                aspect_label: "比例尺",
                aspect_tip: "調整選區寬高或選擇固定縱橫比",
                aspect_swap_tip: "互換寬高",
                aspect_freeform: "自由比例",
                shape_outline_tip: "空心線框",
                shape_filled_tip: "實心填色貼紙",
                quick_mode_label: "快速截圖 (跳過編輯直出)",
                border_1px_label: "為截圖加上 1px 自適應對比邊框",
                window_bg_label: "視窗擷取背景",
                window_bg_transparent: "透明背景 (預設剔除桌面)",
                window_bg_wallpaper: "保留桌面背景",
                after_capture_tab: "擷取後",
                after_open_editor: "開啟標註編輯器 (關閉即快速模式)",
                after_copy: "自動複製到剪貼簿",
                after_save: "自動儲存至預設資料夾",
                after_pin: "自動釘選置頂螢幕",
                after_save_dir: "儲存路徑",
                history_tab: "歷史",
                history_toggle_label: "保留截圖歷史 (預設關閉)",
                history_open_btn: "開啟歷史視窗 (⌘H)",
                history_title: "Snap 截圖歷史",
                history_empty: "尚無截圖歷史",
                history_clear_btn: "清空",
                history_copy: "複製",
                history_pin: "釘選",
                history_reveal: "在 Finder 顯示",
                history_delete: "刪除",
                about_tab: "關於",
                about_tagline: "極輕零常駐跨端截圖、標註與流轉工具",
                about_version: "版本",
                about_arch: "CPU 架構",
                about_perm_screen: "螢幕錄製權限",
                about_perm_access: "輔助使用權限",
                about_perm_granted: "已授權",
                about_perm_missing: "未授權",
                about_isolation_note: "零背景常駐 · 核心與外掛嚴格隔離按需載入",
                scroll_guide_title: "捲動截長圖引導",
                scroll_guide_steps: "1. 在目標視窗內勻速上/下/左/右捲動   2. 或選方向點自動捲動   3. 按 Enter 完成儲存",
                scroll_guide_perm_missing: "尚未授予「螢幕錄製」或「輔助使用」權限",
                scroll_guide_open_perm: "前往系統設定授權",
                scroll_guide_dismiss: "不再顯示",
                pin_copy_tip: "複製圖片 (保持釘選)",
                pin_copied: "已複製",
                pin_close_tip: "關閉此釘選 (Esc 關閉全部)",
                pin_esc_hint: "Esc 關閉全部",
            },
            Locale::Ja => Self {
                marker_label: "マーカー",
                marker_tip: "蛍光マーカー (D · Shift で直線)",
                marker_text_snap_tip: "テキスト行スナップ (クリックで行全体 / ドラッグで語句 · Option で自由描画)",
                marker_style_highlight: "マーカー塗り",
                marker_style_wave: "波線アンダーライン",
                marker_style_underline: "手書き下線",
                highlight_outline_color_tip: "枠線の色",
                highlight_outline_width_tip: "枠線の太さ (2~6pt)",
                optimize_label: "可逆圧縮",
                save_optimized_tip: "可逆圧縮して保存 (Shift+S · Option+クリックで圧縮コピー)",
                counter_label: "番号",
                counter_tip: "連番スタンプ (N · 自動加算 · ホイール/数字で変更)",
                backdrop_label: "背景",
                backdrop_tip: "背景ぼかし・グラデーション装飾 (W)",
                backdrop_none: "なし",
                backdrop_blur: "ぼかし",
                backdrop_padding: "余白",
                pixel_snap_label: "エッジ吸着",
                pixel_snap_tip: "アイコンや要素の外枠ピクセルに自動吸着 (F)",
                aspect_label: "比率",
                aspect_tip: "幅・高さの直接入力とアスペクト比プリセット",
                aspect_swap_tip: "幅と高さを入れ替え",
                aspect_freeform: "フリー",
                shape_outline_tip: "枠線のみ",
                shape_filled_tip: "塗りつぶしステッカー",
                quick_mode_label: "クイック撮影 (編集せず即出力)",
                border_1px_label: "スクリーンショットに 1px 枠線を付与",
                window_bg_label: "ウィンドウ背景",
                window_bg_transparent: "透過背景 (既定)",
                window_bg_wallpaper: "壁紙を含める",
                after_capture_tab: "撮影後",
                after_open_editor: "エディタを開く (オフでクイック撮影)",
                after_copy: "クリップボードへコピー",
                after_save: "フォルダへ自動保存",
                after_pin: "画面にピン留め",
                after_save_dir: "保存先",
                history_tab: "履歴",
                history_toggle_label: "撮影履歴を保存 (既定オフ)",
                history_open_btn: "履歴を開く (⌘H)",
                history_title: "Snap 履歴",
                history_empty: "履歴はありません",
                history_clear_btn: "すべて消去",
                history_copy: "コピー",
                history_pin: "ピン",
                history_reveal: "Finder で表示",
                history_delete: "削除",
                about_tab: "情報",
                about_tagline: "常駐ゼロの軽量スクリーンショットツール",
                about_version: "バージョン",
                about_arch: "アーキテクチャ",
                about_perm_screen: "画面収録の権限",
                about_perm_access: "アクセシビリティ権限",
                about_perm_granted: "許可済み",
                about_perm_missing: "未許可",
                about_isolation_note: "ゼロ常駐 · カーネル/プラグイン厳格分離",
                scroll_guide_title: "スクロール撮影ガイド",
                scroll_guide_steps: "1. 対象ウィンドウをゆっくり下にスクロール   2. Enter で結合保存",
                scroll_guide_perm_missing: "「画面収録」または「アクセシビリティ」権限が必要です",
                scroll_guide_open_perm: "システム設定で許可",
                scroll_guide_dismiss: "今後表示しない",
                pin_copy_tip: "コピー (ピンを維持)",
                pin_copied: "コピー済",
                pin_close_tip: "このピンを閉じる (Esc で全閉)",
                pin_esc_hint: "Esc すべて閉じる",
            },
            Locale::Ko => Self {
                marker_label: "형광펜",
                marker_tip: "형광 마커 브러시 (D · Shift 직선)",
                marker_text_snap_tip: "텍스트 줄 자동 맞춤 (클릭으로 한 줄 / 드래그로 구절 · Option 자유 그리기)",
                marker_style_highlight: "형광펜 칠하기",
                marker_style_wave: "물결 밑줄",
                marker_style_underline: "손그림 밑줄",
                highlight_outline_color_tip: "윤곽선 색상",
                highlight_outline_width_tip: "윤곽선 두께 (2~6pt)",
                optimize_label: "무손실 압축",
                save_optimized_tip: "무손실 압축 저장 (Shift+S · Option+클릭으로 압축 복사)",
                counter_label: "번호",
                counter_tip: "순번 배지 (N · 자동 증가 · 휠/숫자 변경)",
                backdrop_label: "배경",
                backdrop_tip: "배경 블러 및 그라데이션 편집 (W)",
                backdrop_none: "없음",
                backdrop_blur: "배경 흐림",
                backdrop_padding: "여백",
                pixel_snap_label: "픽셀 흡착",
                pixel_snap_tip: "아이콘 윤곽선 픽셀에 영역 자동 밀착 (F)",
                aspect_label: "비율",
                aspect_tip: "가로·세로 입력 및 화면 비율 선택",
                aspect_swap_tip: "가로/세로 전환",
                aspect_freeform: "자유 비율",
                shape_outline_tip: "외곽선 모드",
                shape_filled_tip: "채우기 스티커 모드",
                quick_mode_label: "빠른 캡처 (편집 건너뛰기)",
                border_1px_label: "캡처 외곽에 1px 테두리 추가",
                window_bg_label: "창 캡처 배경",
                window_bg_transparent: "투명 배경 (기본)",
                window_bg_wallpaper: "바탕화면 포함",
                after_capture_tab: "캡처 후",
                after_open_editor: "편집기 열기 (끄면 빠른 모드)",
                after_copy: "클립보드에 복사",
                after_save: "디스크에 저장",
                after_pin: "화면에 고정",
                after_save_dir: "저장 위치",
                history_tab: "기록",
                history_toggle_label: "캡처 기록 저장 (기본 꺼짐)",
                history_open_btn: "기록 보기 (⌘H)",
                history_title: "Snap 기록",
                history_empty: "캡처 기록이 없습니다",
                history_clear_btn: "비우기",
                history_copy: "복사",
                history_pin: "고정",
                history_reveal: "Finder에서 보기",
                history_delete: "삭제",
                about_tab: "정보",
                about_tagline: "상주 없는 초경량 스크린샷·주석 도구",
                about_version: "버전",
                about_arch: "아키텍처",
                about_perm_screen: "화면 기록 권한",
                about_perm_access: "손쉬운 사용 권한",
                about_perm_granted: "허용됨",
                about_perm_missing: "필요함",
                about_isolation_note: "무상주 · 커널/플러그인 엄격 격리",
                scroll_guide_title: "스크롤 캡처 안내",
                scroll_guide_steps: "1. 창 내부를 천천히 아래로 스크롤   2. Enter 로 완료 저장",
                scroll_guide_perm_missing: "화면 기록 또는 손쉬운 사용 권한이 필요합니다",
                scroll_guide_open_perm: "시스템 설정에서 허용",
                scroll_guide_dismiss: "다시 보지 않기",
                pin_copy_tip: "복사 (고정 유지)",
                pin_copied: "복사됨",
                pin_close_tip: "이 핀 닫기 (Esc 모두 닫기)",
                pin_esc_hint: "Esc 모두 닫기",
            },
            Locale::KoKp => Self {
                marker_label: "형광붓",
                marker_tip: "형광 마커붓 (D · Shift 직선)",
                marker_text_snap_tip: "글줄 자동 맞춤 (눌러서 한 줄 / 끌어 선택 · Option 자유 그리기)",
                marker_style_highlight: "형광펜 칠",
                marker_style_wave: "물결 밑줄",
                marker_style_underline: "손그림 밑줄",
                highlight_outline_color_tip: "외곽선 색",
                highlight_outline_width_tip: "외곽선 굵기 (2~6pt)",
                optimize_label: "무손실 압축",
                save_optimized_tip: "무손실 압축 저장 (Shift+S · Option+눌러 압축 복사)",
                counter_label: "번호",
                counter_tip: "번호 표식 (N · 자동 증가)",
                backdrop_label: "배경",
                backdrop_tip: "배경 흐림 및 그라데이션 (W)",
                backdrop_none: "없음",
                backdrop_blur: "흐린 배경",
                backdrop_padding: "여백",
                pixel_snap_label: "모서리 맞춤",
                pixel_snap_tip: "아이콘 테두리 화소에 맞추기 (F)",
                aspect_label: "비율",
                aspect_tip: "너비와 높이 및 비율 설정",
                aspect_swap_tip: "너비/높이 바꿈",
                aspect_freeform: "자유 비율",
                shape_outline_tip: "테두리",
                shape_filled_tip: "채우기",
                quick_mode_label: "즉시 갈무리 (편집 생략)",
                border_1px_label: "1px 테두리 추가",
                window_bg_label: "창 갈무리 배경",
                window_bg_transparent: "투명 배경 (기본)",
                window_bg_wallpaper: "바탕화면 포함",
                after_capture_tab: "갈무리 후",
                after_open_editor: "편집기 열기",
                after_copy: "복사판에 복사",
                after_save: "디스크에 보존",
                after_pin: "화면에 고정",
                after_save_dir: "보존 경로",
                history_tab: "리력",
                history_toggle_label: "갈무리 리력 보관 (기본 끔)",
                history_open_btn: "리력 열기 (⌘H)",
                history_title: "Snap 리력",
                history_empty: "보관된 리력이 없습니다",
                history_clear_btn: "비우기",
                history_copy: "복사",
                history_pin: "고정",
                history_reveal: "위치 열기",
                history_delete: "삭제",
                about_tab: "정보",
                about_tagline: "상주 없는 경량 화면 갈무리 도구",
                about_version: "판본",
                about_arch: "구조",
                about_perm_screen: "화면 기록 권한",
                about_perm_access: "보조 기능 권한",
                about_perm_granted: "승인됨",
                about_perm_missing: "미승인",
                about_isolation_note: "비상주 · 플러그인 엄격 격리",
                scroll_guide_title: "길게 갈무리 안내",
                scroll_guide_steps: "1. 아래로 천천히 이동   2. Enter 로 완료",
                scroll_guide_perm_missing: "화면 기록 또는 보조 기능 권한이 필요합니다",
                scroll_guide_open_perm: "설정 열기",
                scroll_guide_dismiss: "숨기기",
                pin_copy_tip: "복사 (고정 유지)",
                pin_copied: "복사됨",
                pin_close_tip: "이 핀 닫기 (Esc 전부 닫기)",
                pin_esc_hint: "Esc 전부 닫기",
            },
            Locale::Fr => Self {
                marker_label: "Surligneur",
                marker_tip: "Marqueur fluorescent (D · Maj = ligne droite)",
                marker_text_snap_tip: "Alignement sur le texte (Clic = ligne · Glisser = groupe · Option = libre)",
                marker_style_highlight: "Surligneur",
                marker_style_wave: "Ondulé",
                marker_style_underline: "Souligné main",
                highlight_outline_color_tip: "Couleur du contour",
                highlight_outline_width_tip: "Épaisseur du contour (2–6pt)",
                optimize_label: "Compression sans perte",
                save_optimized_tip: "Compression sans perte et enregistrer (Maj+S · Option+clic = copier)",
                counter_label: "Numéro",
                counter_tip: "Pastilles numérotées auto-incrémentées (N)",
                backdrop_label: "Fond",
                backdrop_tip: "Arrière-plan flouté ou dégradé (W)",
                backdrop_none: "Aucun",
                backdrop_blur: "Flou",
                backdrop_padding: "Marge",
                pixel_snap_label: "Ajuster",
                pixel_snap_tip: "Ajuster aux bords d'icône (F)",
                aspect_label: "Ratio",
                aspect_tip: "Dimensions et ratio d'aspect",
                aspect_swap_tip: "Inverser L × H",
                aspect_freeform: "Libre",
                shape_outline_tip: "Contour",
                shape_filled_tip: "Rempli",
                quick_mode_label: "Capture rapide (sans éditeur)",
                border_1px_label: "Ajouter une bordure 1px",
                window_bg_label: "Fond de fenêtre",
                window_bg_transparent: "Transparent (défaut)",
                window_bg_wallpaper: "Avec fond d'écran",
                after_capture_tab: "Après capture",
                after_open_editor: "Ouvrir l'éditeur",
                after_copy: "Copier dans le presse-papiers",
                after_save: "Enregistrer sur le disque",
                after_pin: "Épingler à l'écran",
                after_save_dir: "Dossier",
                history_tab: "Historique",
                history_toggle_label: "Conserver l'historique (désactivé par défaut)",
                history_open_btn: "Ouvrir l'historique (⌘H)",
                history_title: "Historique Snap",
                history_empty: "Aucune capture enregistrée",
                history_clear_btn: "Effacer",
                history_copy: "Copier",
                history_pin: "Épingler",
                history_reveal: "Afficher",
                history_delete: "Supprimer",
                about_tab: "À propos",
                about_tagline: "Outil de capture léger sans processus résident",
                about_version: "Version",
                about_arch: "Architecture",
                about_perm_screen: "Enregistrement de l'écran",
                about_perm_access: "Accessibilité",
                about_perm_granted: "Autorisé",
                about_perm_missing: "Requis",
                about_isolation_note: "Zéro résident · Isolation stricte des plugins",
                scroll_guide_title: "Guide capture défilante",
                scroll_guide_steps: "1. Faites défiler vers le bas   2. Appuyez sur Entrée",
                scroll_guide_perm_missing: "Autorisations d'écran ou d'accessibilité manquantes",
                scroll_guide_open_perm: "Ouvrir Réglages",
                scroll_guide_dismiss: "Ne plus afficher",
                pin_copy_tip: "Copier (garder l'épingle)",
                pin_copied: "Copié",
                pin_close_tip: "Fermer cet onglet (Esc ferme tout)",
                pin_esc_hint: "Esc Tout fermer",
            },
            Locale::Ru => Self {
                marker_label: "Маркер",
                marker_tip: "Маркер выделения (D · Shift — прямая)",
                marker_text_snap_tip: "Привязка к строкам текста (клик — строка · перетаск. — фраза · Alt — вручную)",
                marker_style_highlight: "Маркер",
                marker_style_wave: "Волнистое подчёркивание",
                marker_style_underline: "Рукописное подчёркивание",
                highlight_outline_color_tip: "Цвет контура",
                highlight_outline_width_tip: "Толщина контура (2–6pt)",
                optimize_label: "Сжатие без потерь",
                save_optimized_tip: "Сжать без потерь и сохранить (Shift+S · Alt+клик — копировать)",
                counter_label: "Шаги",
                counter_tip: "Нумерация шагов 1..999 (N · колесо/цифры)",
                backdrop_label: "Фон",
                backdrop_tip: "Размытие или градиент фона (W)",
                backdrop_none: "Нет",
                backdrop_blur: "Размытие",
                backdrop_padding: "Отступ",
                pixel_snap_label: "Края",
                pixel_snap_tip: "Привязать выделение к краям объекта (F)",
                aspect_label: "Пропорции",
                aspect_tip: "Размер и соотношение сторон",
                aspect_swap_tip: "Поменять Ш × В",
                aspect_freeform: "Свободно",
                shape_outline_tip: "Контур",
                shape_filled_tip: "Заливка",
                quick_mode_label: "Быстрый захват (без редактора)",
                border_1px_label: "Добавить рамку 1px",
                window_bg_label: "Фон окна",
                window_bg_transparent: "Прозрачный (по умолч.)",
                window_bg_wallpaper: "С обоями",
                after_capture_tab: "После захвата",
                after_open_editor: "Открывать редактор",
                after_copy: "Копировать в буфер",
                after_save: "Сохранять на диск",
                after_pin: "Закреплять на экране",
                after_save_dir: "Папка",
                history_tab: "История",
                history_toggle_label: "Сохранять историю снимков (выкл. по умолч.)",
                history_open_btn: "Открыть историю (⌘H)",
                history_title: "История Snap",
                history_empty: "История пуста",
                history_clear_btn: "Очистить",
                history_copy: "Копировать",
                history_pin: "Закрепить",
                history_reveal: "Показать",
                history_delete: "Удалить",
                about_tab: "О Snap",
                about_tagline: "Лёгкий кроссплатформенный инструмент без фона",
                about_version: "Версия",
                about_arch: "Архитектура",
                about_perm_screen: "Запись экрана",
                about_perm_access: "Универсальный доступ",
                about_perm_granted: "Разрешено",
                about_perm_missing: "Требуется",
                about_isolation_note: "Без демона · Изоляция ядра и плагинов",
                scroll_guide_title: "Подсказка прокрутки",
                scroll_guide_steps: "1. Плавно прокрутите вниз   2. Нажмите Enter",
                scroll_guide_perm_missing: "Нет прав «Запись экрана» или «Универсальный доступ»",
                scroll_guide_open_perm: "Открыть Настройки",
                scroll_guide_dismiss: "Больше не показывать",
                pin_copy_tip: "Копировать (не закрывать)",
                pin_copied: "Скопировано",
                pin_close_tip: "Закрыть этот пин (Esc закрывает все)",
                pin_esc_hint: "Esc Закрыть все",
            },
            Locale::Ar => Self {
                marker_label: "تحديد",
                marker_tip: "قلم تمييز شفاف (D · Shift خط مستقيم)",
                marker_text_snap_tip: "محاذاة ذكية لسطور النص (نقر = سطر كامل · سحب = عبارة · Option = حر)",
                marker_style_highlight: "تظليل ماركر",
                marker_style_wave: "تسطير مموج",
                marker_style_underline: "تسطير يدوي",
                highlight_outline_color_tip: "لون الإطار",
                highlight_outline_width_tip: "سمك الإطار (2–6pt)",
                optimize_label: "ضغط بدون فقدان",
                save_optimized_tip: "ضغط وحفظ بدون فقدان (Shift+S · Option+نقر للضغط والنسخ)",
                counter_label: "أرقام",
                counter_tip: "شارات ترقيم تلقائي (N)",
                backdrop_label: "خلفية",
                backdrop_tip: "خلفية ضبابية وتدرجات (W)",
                backdrop_none: "بدون",
                backdrop_blur: "ضبابي",
                backdrop_padding: "هامش",
                pixel_snap_label: "التصاق",
                pixel_snap_tip: "تقليص التحديد لحواف الأيقونة (F)",
                aspect_label: "نسبة",
                aspect_tip: "تحرير الأبعاد ونسبة العرض للارتفاع",
                aspect_swap_tip: "تبديل العرض والارتفاع",
                aspect_freeform: "حر",
                shape_outline_tip: "إطار",
                shape_filled_tip: "مملوء",
                quick_mode_label: "التقاط سريع (بدون محرر)",
                border_1px_label: "إضافة حدود 1px",
                window_bg_label: "خلفية النافذة",
                window_bg_transparent: "شفاف (افتراضي)",
                window_bg_wallpaper: "مع الخلفية",
                after_capture_tab: "بعد الالتقاط",
                after_open_editor: "فتح المحرر",
                after_copy: "نسخ للحافظة",
                after_save: "حفظ تلقائي",
                after_pin: "تثبيت على الشاشة",
                after_save_dir: "المجلد",
                history_tab: "السجل",
                history_toggle_label: "حفظ سجل اللقطات (معطل افتراضياً)",
                history_open_btn: "فتح السجل (⌘H)",
                history_title: "سجل Snap",
                history_empty: "لا يوجد سجل",
                history_clear_btn: "مسح",
                history_copy: "نسخ",
                history_pin: "تثبيت",
                history_reveal: "إظهار",
                history_delete: "حذف",
                about_tab: "حول",
                about_tagline: "أداة لقطات خفيفة بدون عمل بالخلفية",
                about_version: "الإصدار",
                about_arch: "المعمارية",
                about_perm_screen: "تسجيل الشاشة",
                about_perm_access: "تسهيلات الاستخدام",
                about_perm_granted: "ممنوح",
                about_perm_missing: "مطلوب",
                about_isolation_note: "بدون خلفية · عزل كامل للإضافات",
                scroll_guide_title: "دليل الالتقاط الطويل",
                scroll_guide_steps: "1. مرر للأسفل ببطء   2. اضغط Enter للحفظ",
                scroll_guide_perm_missing: "صلاحية تسجيل الشاشة أو تسهيلات الاستخدام مفقودة",
                scroll_guide_open_perm: "فتح الإعدادات",
                scroll_guide_dismiss: "عدم الإظهار",
                pin_copy_tip: "نسخ (إبقاء التثبيت)",
                pin_copied: "تم النسخ",
                pin_close_tip: "إغلاق هذا التثبيت (Esc لإغلاق الكل)",
                pin_esc_hint: "Esc إغلاق الكل",
            },
            Locale::Fa => Self {
                marker_label: "هایلایت",
                marker_tip: "ماژیک نیمه‌شفاف (D · Shift خط صاف)",
                marker_text_snap_tip: "چسبندگی هوشمند به سطر متن (کلیک = کل سطر · کشیدن = عبارت · Option = آزاد)",
                marker_style_highlight: "هایلایت ماژیک",
                marker_style_wave: "زیرخط موج‌دار",
                marker_style_underline: "زیرخط دست‌نویس",
                highlight_outline_color_tip: "رنگ حاشیه",
                highlight_outline_width_tip: "ضخامت حاشیه (2–6pt)",
                optimize_label: "فشرده‌سازی بدون افت",
                save_optimized_tip: "فشرده‌سازی و ذخیره بدون افت (Shift+S · Option+کلیک برای کپی)",
                counter_label: "شماره",
                counter_tip: "نشان شمارنده خودکار (N)",
                backdrop_label: "پس‌زمینه",
                backdrop_tip: "پس‌زمینه مات و گرادیانت (W)",
                backdrop_none: "هیچ",
                backdrop_blur: "مات",
                backdrop_padding: "حاشیه",
                pixel_snap_label: "لبه‌یابی",
                pixel_snap_tip: "تنظیم خودکار کادر به لبه آیکون (F)",
                aspect_label: "نسبت",
                aspect_tip: "اندازه و نسبت تصویر",
                aspect_swap_tip: "جابجایی عرض و ارتفاع",
                aspect_freeform: "آزاد",
                shape_outline_tip: "خط دور",
                shape_filled_tip: "پر شده",
                quick_mode_label: "اسکرین‌شات سریع",
                border_1px_label: "افزودن حاشیه 1px",
                window_bg_label: "پس‌زمینه پنجره",
                window_bg_transparent: "شفاف (پیش‌فرض)",
                window_bg_wallpaper: "با تصویر زمینه",
                after_capture_tab: "پس از ثبت",
                after_open_editor: "باز کردن ویرایشگر",
                after_copy: "کپی در کلیپ‌بورد",
                after_save: "ذخیره خودکار",
                after_pin: "سنجاق روی صفحه",
                after_save_dir: "مسیر ذخیره",
                history_tab: "تاریخچه",
                history_toggle_label: "نگهداری تاریخچه (پیش‌فرض خاموش)",
                history_open_btn: "باز کردن تاریخچه (⌘H)",
                history_title: "تاریخچه Snap",
                history_empty: "تاریخچه خالی است",
                history_clear_btn: "پاک کردن",
                history_copy: "کپی",
                history_pin: "سنجاق",
                history_reveal: "نمایش",
                history_delete: "حذف",
                about_tab: "درباره",
                about_tagline: "ابزار سبک بدون سرویس پس‌زمینه",
                about_version: "نسخه",
                about_arch: "معماری",
                about_perm_screen: "ضبط صفحه",
                about_perm_access: "دسترسی‌پذیری",
                about_perm_granted: "تأیید شده",
                about_perm_missing: "نیاز است",
                about_isolation_note: "بدون اجرای پس‌زمینه · جداسازی افزونه‌ها",
                scroll_guide_title: "راهنمای اسکرول",
                scroll_guide_steps: "1. به آرامی به پایین اسکرول کنید   2. کلید Enter را بزنید",
                scroll_guide_perm_missing: "مجوز ضبط صفحه یا دسترسی‌پذیری نیاز است",
                scroll_guide_open_perm: "باز کردن تنظیمات",
                scroll_guide_dismiss: "عدم نمایش",
                pin_copy_tip: "کپی (حفظ سنجاق)",
                pin_copied: "کپی شد",
                pin_close_tip: "بستن این سنجاق (Esc بستن همه)",
                pin_esc_hint: "Esc بستن همه",
            },
            Locale::He => Self {
                marker_label: "מרקר",
                marker_tip: "טוש הדגשה שקוף (D · Shift לקו ישר)",
                marker_text_snap_tip: "הצמדה חכמה לשורות טקסט (לחיצה = שורה · גרירה = מקטע · Option = חופשי)",
                marker_style_highlight: "הדגשת מרקר",
                marker_style_wave: "קו גלי",
                marker_style_underline: "קו ידני",
                highlight_outline_color_tip: "צבע מתאר",
                highlight_outline_width_tip: "עובי מתאר (2–6pt)",
                optimize_label: "דחיסה ללא אובדן",
                save_optimized_tip: "דחיסה ושמירה ללא אובדן (Shift+S · Option+לחיצה להעתקה)",
                counter_label: "מספור",
                counter_tip: "תגיות מספור אוטומטי (N)",
                backdrop_label: "רקע",
                backdrop_tip: "רקע מטושטש ומדורג (W)",
                backdrop_none: "ללא",
                backdrop_blur: "טשטוש",
                backdrop_padding: "שוליים",
                pixel_snap_label: "הצמדה",
                pixel_snap_tip: "הידוק אוטומטי לקצוות האייקון (F)",
                aspect_label: "יחס",
                aspect_tip: "עריכת מידות ויחס תמונה",
                aspect_swap_tip: "החלף רוחב וגובה",
                aspect_freeform: "חופשי",
                shape_outline_tip: "מסגרת",
                shape_filled_tip: "מלא",
                quick_mode_label: "לכידה מהירה",
                border_1px_label: "הוסף גבול 1px",
                window_bg_label: "רקע חלון",
                window_bg_transparent: "שקוף (ברירת מחדל)",
                window_bg_wallpaper: "עם רקע שולחן עבודה",
                after_capture_tab: "אחרי לכידה",
                after_open_editor: "פתח עורך",
                after_copy: "העתק ללוח",
                after_save: "שמור אוטומטית",
                after_pin: "הצמד למסך",
                after_save_dir: "תיקיית שמירה",
                history_tab: "היסטוריה",
                history_toggle_label: "שמור היסטוריה (כבוי כברירת מחדל)",
                history_open_btn: "פתח היסטוריה (⌘H)",
                history_title: "היסטוריית Snap",
                history_empty: "היסטוריה ריקה",
                history_clear_btn: "נקה",
                history_copy: "העתק",
                history_pin: "הצמד",
                history_reveal: "הצג",
                history_delete: "מחק",
                about_tab: "אודות",
                about_tagline: "כלי צילום קל ללא תהליך רקע",
                about_version: "גרסה",
                about_arch: "ארכיטקטורה",
                about_perm_screen: "הקלטת מסך",
                about_perm_access: "נגישות",
                about_perm_granted: "מאושר",
                about_perm_missing: "חסר",
                about_isolation_note: "ללא רקע · הפרדת ליבה ותוספים",
                scroll_guide_title: "מדריך לכידה בגלילה",
                scroll_guide_steps: "1. גלול לאט מטה   2. לחץ Enter לסיום",
                scroll_guide_perm_missing: "חסרה הרשאת הקלטת מסך או נגישות",
                scroll_guide_open_perm: "פתח הגדרות",
                scroll_guide_dismiss: "אל תציג שוב",
                pin_copy_tip: "העתק (השאר מוצמד)",
                pin_copied: "הועתק",
                pin_close_tip: "סגור הצמדה זו (Esc סוגר הכל)",
                pin_esc_hint: "Esc סגור הכל",
            },
            Locale::Tr => Self {
                marker_label: "Fosforlu",
                marker_tip: "Yarı saydam vurgulayıcı fırça (D · Shift = düz)",
                marker_text_snap_tip: "Akıllı metin satır hizalama (Tıkla = satır · Sürükle = ifade · Option = serbest)",
                marker_style_highlight: "Fosforlu vurgu",
                marker_style_wave: "Dalgalı alt çizgi",
                marker_style_underline: "El çizimi alt çizgi",
                highlight_outline_color_tip: "Çerçeve rengi",
                highlight_outline_width_tip: "Çerçeve kalınlığı (2–6pt)",
                optimize_label: "Kayıpsız Sıkıştırma",
                save_optimized_tip: "Kayıpsız sıkıştır ve kaydet (Shift+S · Option+tıkla kopyala)",
                counter_label: "Adım",
                counter_tip: "Otomatik artan adım numaraları (N)",
                backdrop_label: "Arka Plan",
                backdrop_tip: "Bulanık veya gradyan arka plan (W)",
                backdrop_none: "Yok",
                backdrop_blur: "Bulanık",
                backdrop_padding: "Boşluk",
                pixel_snap_label: "Kenar",
                pixel_snap_tip: "Seçimi simge piksel kenarlarına daralt (F)",
                aspect_label: "Oran",
                aspect_tip: "Genişlik × Yükseklik ve en boy oranı",
                aspect_swap_tip: "Genişlik ve yüksekliği değiştir",
                aspect_freeform: "Serbest",
                shape_outline_tip: "Dış Çizgi",
                shape_filled_tip: "Dolu",
                quick_mode_label: "Hızlı Yakalama (düzenleyicisiz)",
                border_1px_label: "1px kontrast kenarlık ekle",
                window_bg_label: "Pencere Arka Planı",
                window_bg_transparent: "Şeffaf (varsayılan)",
                window_bg_wallpaper: "Duvar kağıdı ile",
                after_capture_tab: "Sonrası",
                after_open_editor: "Düzenleyiciyi aç",
                after_copy: "Panoya kopyala",
                after_save: "Diske kaydet",
                after_pin: "Ekrana sabitle",
                after_save_dir: "Klasör",
                history_tab: "Geçmiş",
                history_toggle_label: "Ekran görüntüsü geçmişini tut (varsayılan kapalı)",
                history_open_btn: "Geçmişi Aç (⌘H)",
                history_title: "Snap Geçmişi",
                history_empty: "Kayıtlı geçmiş yok",
                history_clear_btn: "Temizle",
                history_copy: "Kopyala",
                history_pin: "Sabitle",
                history_reveal: "Göster",
                history_delete: "Sil",
                about_tab: "Hakkında",
                about_tagline: "Arka planda beklemeyen hafif ekran görüntüsü aracı",
                about_version: "Sürüm",
                about_arch: "Mimari",
                about_perm_screen: "Ekran Kaydı İzni",
                about_perm_access: "Erişilebilirlik İzni",
                about_perm_granted: "Verildi",
                about_perm_missing: "Eksik",
                about_isolation_note: "Sıfır arka plan · Katı eklenti izolasyonu",
                scroll_guide_title: "Kaydırma Rehberi",
                scroll_guide_steps: "1. Pencerede yavaşça aşağı kaydırın   2. Kaydetmek için Enter'a basın",
                scroll_guide_perm_missing: "Ekran Kaydı veya Erişilebilirlik izni eksik",
                scroll_guide_open_perm: "Ayarları Aç",
                scroll_guide_dismiss: "Tekrar gösterme",
                pin_copy_tip: "Kopyala (sabiti kapatmadan)",
                pin_copied: "Kopyalandı",
                pin_close_tip: "Bu sabiti kapat (Esc hepsini kapatır)",
                pin_esc_hint: "Esc Tümünü Kapat",
            },
            Locale::En => Self {
                marker_label: "Marker",
                marker_tip: "Translucent highlighter brush (D · Hold Shift for straight)",
                marker_text_snap_tip: "Smart text-line snap (Click = full line · Drag = phrase · Hold Option for freehand)",
                marker_style_highlight: "Marker highlight",
                marker_style_wave: "Wavy underline",
                marker_style_underline: "Sketch underline",
                highlight_outline_color_tip: "Outline color",
                highlight_outline_width_tip: "Outline thickness (2–6pt)",
                optimize_label: "Lossless Compress",
                save_optimized_tip: "Lossless compress & save (Shift+S · Option+Click to compress & copy)",
                counter_label: "Counter",
                counter_tip: "Auto-increment step badges (N · Scroll or digits to edit)",
                backdrop_label: "Backdrop",
                backdrop_tip: "Blur or gradient backdrop editor (W)",
                backdrop_none: "None",
                backdrop_blur: "Self Blur",
                backdrop_padding: "Padding",
                pixel_snap_label: "Pixel Snap",
                pixel_snap_tip: "Tighten selection to icon/subject pixel edges (F)",
                aspect_label: "Aspect",
                aspect_tip: "Edit width × height or pick aspect preset",
                aspect_swap_tip: "Swap width and height",
                aspect_freeform: "Freeform",
                shape_outline_tip: "Outline stroke",
                shape_filled_tip: "Filled sticker",
                quick_mode_label: "Quick Capture (skip editor)",
                border_1px_label: "Add 1px adaptive border",
                window_bg_label: "Window Background",
                window_bg_transparent: "Transparent (Default)",
                window_bg_wallpaper: "With Wallpaper",
                after_capture_tab: "After Capture",
                after_open_editor: "Open Editor (off = Quick Capture)",
                after_copy: "Copy to Clipboard",
                after_save: "Save to Disk",
                after_pin: "Pin to Screen",
                after_save_dir: "Save Folder",
                history_tab: "History",
                history_toggle_label: "Keep Capture History (default off)",
                history_open_btn: "Open History (⌘H)",
                history_title: "Snap Capture History",
                history_empty: "No capture history recorded",
                history_clear_btn: "Clear",
                history_copy: "Copy",
                history_pin: "Pin",
                history_reveal: "Reveal in Finder",
                history_delete: "Delete",
                about_tab: "About",
                about_tagline: "Ultra-light zero-resident screenshot & annotation workflow",
                about_version: "Version",
                about_arch: "Architecture",
                about_perm_screen: "Screen Recording",
                about_perm_access: "Accessibility",
                about_perm_granted: "Granted",
                about_perm_missing: "Not Granted",
                about_isolation_note: "Zero resident daemon · Strict kernel/plugin isolation",
                scroll_guide_title: "Scrolling Capture Guide",
                scroll_guide_steps: "1. Scroll smoothly up/down/left/right or pick a direction   2. Press Enter or Save to stitch",
                scroll_guide_perm_missing: "Missing Screen Recording or Accessibility permission for best results",
                scroll_guide_open_perm: "Open System Settings",
                scroll_guide_dismiss: "Don't show again",
                pin_copy_tip: "Copy to Clipboard (keep pin open)",
                pin_copied: "Copied",
                pin_close_tip: "Close this Pin (Esc closes all Pins)",
                pin_esc_hint: "Esc Close All",
            },
        }
    }
}

/// 生成滚动长截图权限提示文案 (区分必需的「屏幕录制」与仅影响自动滚动的「辅助功能」, 并明确指明宿主 `.app` 名称).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[must_use]
pub fn format_scroll_perm_hint(
    locale: Locale,
    screen_ok: bool,
    ax_ok: bool,
    host_app: Option<&str>,
) -> String {
    let host = host_app.map(str::trim).filter(|s| !s.is_empty());
    if !screen_ok {
        return match (locale, host) {
            (Locale::ZhCn, Some(app)) => {
                format!("缺少「屏幕录制」权限：请在系统设置中开启「{app}」（而非 Snap）后重试")
            }
            (Locale::ZhCn, None) => {
                "缺少「屏幕录制」权限：请前往系统设置授予权限后重新开始长截图".to_string()
            }
            (Locale::ZhHk | Locale::ZhMo, Some(app)) => {
                format!("尚未授予「螢幕錄製」權限：請在系統設定中開啟「{app}」後重試")
            }
            (Locale::ZhHk | Locale::ZhMo, None) => {
                "尚未授予「螢幕錄製」權限：請前往系統設定授權後重試".to_string()
            }
            (Locale::Ja, Some(app)) => {
                format!("「画面収録」が未許可です：システム設定で「{app}」をオンにしてください")
            }
            (Locale::Ko | Locale::KoKp, Some(app)) => {
                format!("화면 기록 권한이 없습니다: 시스템 설정에서 '{app}'을(를) 허용하세요")
            }
            (_, Some(app)) => {
                format!("Screen Recording required: enable \"{app}\" (not Snap) in System Settings")
            }
            (_, None) => V6UiStrings::for_locale(locale)
                .scroll_guide_perm_missing
                .to_string(),
        };
    }

    if !ax_ok {
        return match (locale, host) {
            (Locale::ZhCn, Some(app)) => format!(
                "手动滚动已可用；如需「自动滚动」，请在「辅助功能 / 设备控制和数据访问」中开启「{app}」"
            ),
            (Locale::ZhCn, None) => {
                "手动滚动已可用；如需「自动滚动」，请前往系统设置授予「辅助功能」权限".to_string()
            }
            (Locale::ZhHk | Locale::ZhMo, Some(app)) => format!(
                "手動捲動已可用；如需「自動捲動」，請在「輔助使用 / 裝置控制和資料存取」中開啟「{app}」"
            ),
            (Locale::ZhHk | Locale::ZhMo, None) => {
                "手動捲動已可用；如需「自動捲動」，請前往系統設定授予「輔助使用」權限".to_string()
            }
            (Locale::Ja, Some(app)) => {
                format!("手動スクロールは利用可能。自動スクロールには設定で「{app}」を許可")
            }
            (Locale::Ko | Locale::KoKp, Some(app)) => {
                format!("수동 스크롤 가능 · 자동 스크롤은 설정에서 '{app}' 허용 필요")
            }
            (_, Some(app)) => format!(
                "Manual scroll works now; enable \"{app}\" in Accessibility / Device Control for Auto-Scroll"
            ),
            (_, None) => "Manual scroll works now; grant Accessibility permission for Auto-Scroll"
                .to_string(),
        };
    }

    String::new()
}

/// 悬停辅助快捷键浮动提示卡本地化文案.
#[derive(Debug, Clone, Copy)]
pub struct ShortcutHudStrings {
    pub nudge_1px: &'static str,
    pub toggle_detect: &'static str,
    pub select_fullscreen: &'static str,
    pub repeat_last: &'static str,
    pub history_nav: &'static str,
    pub toggle_cursor: &'static str,
    pub freeze_live: &'static str,
    pub mode_window: &'static str,
    pub mode_element: &'static str,
    pub mode_element_need_ax: &'static str,
    pub history_prefix: &'static str,
    pub cursor_on_tag: &'static str,
}

impl ShortcutHudStrings {
    #[must_use]
    pub const fn for_locale(locale: Locale) -> Self {
        match locale {
            Locale::ZhCn => Self {
                nudge_1px: "将鼠标指针移动 1 像素",
                toggle_detect: "切换检测窗口/检测界面元素",
                select_fullscreen: "设置截屏区域为当前屏幕/全屏",
                repeat_last: "使用上一次截屏的区域",
                history_nav: "回溯截屏历史",
                toggle_cursor: "显示/隐藏捕获的鼠标指针",
                freeze_live: "立即冻帧 (当前为实时透视)",
                mode_window: "窗口",
                mode_element: "元素",
                mode_element_need_ax: "元素 (需辅助功能)",
                history_prefix: "历史",
                cursor_on_tag: "指针已显示",
            },
            Locale::ZhHk | Locale::ZhMo => Self {
                nudge_1px: "將滑鼠游標移動 1 像素",
                toggle_detect: "切換偵測視窗/偵測介面元素",
                select_fullscreen: "設定截圖區域為目前螢幕/全螢幕",
                repeat_last: "使用上一次截圖的區域",
                history_nav: "回溯截圖歷史",
                toggle_cursor: "顯示/隱藏擷取的滑鼠游標",
                freeze_live: "立即凍影格 (目前為即時透視)",
                mode_window: "視窗",
                mode_element: "元素",
                mode_element_need_ax: "元素 (需輔助使用)",
                history_prefix: "歷史",
                cursor_on_tag: "游標已顯示",
            },
            Locale::Fr => Self {
                nudge_1px: "Déplacer le curseur d'1 pixel",
                toggle_detect: "Basculer Fenêtre / Élément UI",
                select_fullscreen: "Sélectionner l'écran entier",
                repeat_last: "Réutiliser la dernière zone",
                history_nav: "Parcourir l'historique",
                toggle_cursor: "Afficher/masquer le curseur capturé",
                freeze_live: "Figer l'image (aperçu en direct)",
                mode_window: "Fenêtre",
                mode_element: "Élément",
                mode_element_need_ax: "Élément (AX requis)",
                history_prefix: "Hist.",
                cursor_on_tag: "Curseur ON",
            },
            Locale::Ru => Self {
                nudge_1px: "Сдвиг курсора на 1 пиксель",
                toggle_detect: "Окно / Элемент интерфейса",
                select_fullscreen: "Выбрать весь экран целиком",
                repeat_last: "Повторить последнюю область",
                history_nav: "История областей захвата",
                toggle_cursor: "Показать/скрыть курсор снимка",
                freeze_live: "Заморозить кадр (живой режим)",
                mode_window: "Окно",
                mode_element: "Элемент",
                mode_element_need_ax: "Элемент (нужен AX)",
                history_prefix: "История",
                cursor_on_tag: "Курсор вкл",
            },
            Locale::Ja => Self {
                nudge_1px: "カーソルを1pxずつ移動",
                toggle_detect: "ウィンドウ / UI要素検出を切替",
                select_fullscreen: "現在の画面・全画面を選択",
                repeat_last: "前回のキャプチャ範囲を再利用",
                history_nav: "キャプチャ履歴を遡る",
                toggle_cursor: "取得したカーソルの表示/非表示",
                freeze_live: "今すぐ静止 (ライブ表示中)",
                mode_window: "ウィンドウ",
                mode_element: "要素",
                mode_element_need_ax: "要素 (AX権限)",
                history_prefix: "履歴",
                cursor_on_tag: "カーソル表示",
            },
            Locale::Ko | Locale::KoKp => Self {
                nudge_1px: "커서를 1픽셀씩 이동",
                toggle_detect: "창 / UI 요소 감지 전환",
                select_fullscreen: "현재 화면 / 전체 화면 선택",
                repeat_last: "이전 캡처 영역 다시 사용",
                history_nav: "캡처 기록 탐색",
                toggle_cursor: "캡처된 커서 표시/숨기기",
                freeze_live: "즉시 정지 (실시간 미리보기)",
                mode_window: "창",
                mode_element: "요소",
                mode_element_need_ax: "요소 (손쉬운 사용)",
                history_prefix: "기록",
                cursor_on_tag: "커서 표시",
            },
            Locale::Ar => Self {
                nudge_1px: "تحريك المؤشر بمقدار 1 بكسل",
                toggle_detect: "تبديل اكتشاف النافذة / عنصر الواجهة",
                select_fullscreen: "تحديد كامل الشاشة الحالية",
                repeat_last: "استخدام آخر منطقة التقطت",
                history_nav: "تصفح سجل اللقطات",
                toggle_cursor: "إظهار/إخفاء المؤشر الملتقط",
                freeze_live: "تجميد الإطار الآن (بث مباشر)",
                mode_window: "نافذة",
                mode_element: "عنصر",
                mode_element_need_ax: "عنصر (يتطلب AX)",
                history_prefix: "السجل",
                cursor_on_tag: "المؤشر مفعل",
            },
            _ => Self {
                nudge_1px: "Move cursor by 1 pixel",
                toggle_detect: "Switch Window / UI Element detect",
                select_fullscreen: "Select current screen / fullscreen",
                repeat_last: "Use last capture region",
                history_nav: "Browse capture history",
                toggle_cursor: "Show/hide captured cursor",
                freeze_live: "Freeze frame now (live preview)",
                mode_window: "Window",
                mode_element: "Element",
                mode_element_need_ax: "Element (needs AX)",
                history_prefix: "History",
                cursor_on_tag: "Cursor ON",
            },
        }
    }
}

impl UiStrings {
    #[must_use]
    pub fn for_locale(locale: Locale) -> Self {
        match locale {
            Locale::ZhCn => Self {
                arrow: "箭头",
                mosaic: "马赛克",
                loupe: "放大镜",
                pin: "置顶贴图",
                undo: "撤销",
                redo: "重做",
                save: "保存",
                cancel: "取消",
                copy: "复制",
                settings: "设置",
                mosaic_box: "框选",
                mosaic_brush: "涂抹",
                mosaic_box_tip: "框选马赛克",
                mosaic_brush_tip: "涂抹马赛克",
                mosaic_free: "自由",
                loupe_tip: "拖拽放大 · 滚轮缩放",
                hover_settings_chip: "⌘, 设置",
                settings_title: "Snap 设置",
                settings_lang_label: "界面语言",
                settings_lang_system: "跟随系统",
                settings_format_label: "导出图像格式",
                settings_retina_label: "将 Retina 2x 图自动缩为 1x",
                settings_png_label: "无损优化强度",
                settings_preset_label: "预设配置",
                settings_plugins_label: "启用插件",
                settings_hint_label: "悬停角落显示 ⌘, 设置提示",
                settings_shortcuts_note: "Cmd+Shift+6 极简 · 7 马赛克 · 8 全能",
                settings_nonresident_badge: "零常驻 · 关闭即退出",
                png_balanced: "均衡无损",
                png_max: "最高压缩",
                png_off: "关闭",
                preset_minimal: "极简",
                preset_mosaic: "马赛克",
                preset_full: "全功能",
            },
            Locale::ZhHk | Locale::ZhMo => Self {
                arrow: "箭頭",
                mosaic: "馬賽克",
                loupe: "放大鏡",
                pin: "釘選貼圖",
                undo: "復原",
                redo: "重做",
                save: "儲存",
                cancel: "取消",
                copy: "複製",
                settings: "設定",
                mosaic_box: "框選",
                mosaic_brush: "塗抹",
                mosaic_box_tip: "框選馬賽克",
                mosaic_brush_tip: "塗抹馬賽克",
                mosaic_free: "自由",
                loupe_tip: "拖曳放大 · 滾輪縮放",
                hover_settings_chip: "⌘, 設定",
                settings_title: "Snap 設定",
                settings_lang_label: "介面語言",
                settings_lang_system: "跟隨系統",
                settings_format_label: "匯出影像格式",
                settings_retina_label: "將 Retina 2x 圖自動縮為 1x",
                settings_png_label: "無損最佳化強度",
                settings_preset_label: "預設組合",
                settings_plugins_label: "已啟用外掛",
                settings_hint_label: "懸停角落顯示 ⌘, 設定提示",
                settings_shortcuts_note: "Cmd+Shift+6 極簡 · 7 馬賽克 · 8 全能",
                settings_nonresident_badge: "零常駐 · 關閉即退出",
                png_balanced: "均衡無損",
                png_max: "極限無損",
                png_off: "關閉",
                preset_minimal: "極簡",
                preset_mosaic: "馬賽克",
                preset_full: "全功能",
            },
            Locale::Fr => Self {
                arrow: "Flèche",
                mosaic: "Mosaïque",
                loupe: "Loupe",
                pin: "Épingler",
                undo: "Annuler",
                redo: "Rétablir",
                save: "Enregistrer",
                cancel: "Fermer",
                copy: "Copier",
                settings: "Réglages",
                mosaic_box: "Cadre",
                mosaic_brush: "Pinceau",
                mosaic_box_tip: "Mosaïque cadre",
                mosaic_brush_tip: "Mosaïque pinceau",
                mosaic_free: "Libre",
                loupe_tip: "Loupe · Molette zoom",
                hover_settings_chip: "⌘, Réglages",
                settings_title: "Réglages Snap",
                settings_lang_label: "Langue",
                settings_lang_system: "Système",
                settings_format_label: "Format d'image",
                settings_retina_label: "Réduire Retina 2x en 1x",
                settings_png_label: "Compression sans perte",
                settings_preset_label: "Préréglages",
                settings_plugins_label: "Extensions",
                settings_hint_label: "Afficher l'indice ⌘, au survol",
                settings_shortcuts_note: "Cmd+Shift+6 Minimal · 7 Mosaïque · 8 Complet",
                settings_nonresident_badge: "Sans résident · Quitte à la fermeture",
                png_balanced: "Équilibré",
                png_max: "Maximum",
                png_off: "Désactivé",
                preset_minimal: "Minimal",
                preset_mosaic: "Mosaïque",
                preset_full: "Complet",
            },
            Locale::Ru => Self {
                arrow: "Стрелка",
                mosaic: "Мозаика",
                loupe: "Лупа",
                pin: "Закрепить",
                undo: "Отменить",
                redo: "Повтор",
                save: "Сохранить",
                cancel: "Отмена",
                copy: "Копировать",
                settings: "Настройки",
                mosaic_box: "Рамка",
                mosaic_brush: "Кисть",
                mosaic_box_tip: "Мозаика рамкой",
                mosaic_brush_tip: "Мозаика кистью",
                mosaic_free: "Своб.",
                loupe_tip: "Лупа · Колесо масштаб",
                hover_settings_chip: "⌘, Настройки",
                settings_title: "Настройки Snap",
                settings_lang_label: "Язык",
                settings_lang_system: "Системный",
                settings_format_label: "Формат вывода",
                settings_retina_label: "Уменьшать Retina 2x до 1x",
                settings_png_label: "Сжатие без потерь",
                settings_preset_label: "Пресеты",
                settings_plugins_label: "Плагины",
                settings_hint_label: "Подсказка ⌘, в углу экрана",
                settings_shortcuts_note: "Cmd+Shift+6 Миним. · 7 Мозаика · 8 Полный",
                settings_nonresident_badge: "Без демона · Закрытие = выход",
                png_balanced: "Баланс",
                png_max: "Макс.",
                png_off: "Выкл.",
                preset_minimal: "Миним.",
                preset_mosaic: "Мозаика",
                preset_full: "Полный",
            },
            Locale::Ja => Self {
                arrow: "矢印",
                mosaic: "モザイク",
                loupe: "ルーペ",
                pin: "ピン留め",
                undo: "戻す",
                redo: "やり直す",
                save: "保存",
                cancel: "キャンセル",
                copy: "コピー",
                settings: "設定",
                mosaic_box: "範囲",
                mosaic_brush: "ブラシ",
                mosaic_box_tip: "範囲モザイク",
                mosaic_brush_tip: "ブラシモザイク",
                mosaic_free: "自由",
                loupe_tip: "拡大鏡 · ホイール拡大縮小",
                hover_settings_chip: "⌘, 設定",
                settings_title: "Snap 設定",
                settings_lang_label: "言語",
                settings_lang_system: "システム準拠",
                settings_format_label: "出力フォーマット",
                settings_retina_label: "Retina 2x を 1x に自動縮小",
                settings_png_label: "可逆圧縮レベル",
                settings_preset_label: "プリセット",
                settings_plugins_label: "プラグイン",
                settings_hint_label: "ホバー時に右上の ⌘, ヒント表示",
                settings_shortcuts_note: "Cmd+Shift+6 最小 · 7 モザイク · 8 すべて",
                settings_nonresident_badge: "非常駐 · 閉じると終了",
                png_balanced: "バランス",
                png_max: "最大",
                png_off: "オフ",
                preset_minimal: "最小",
                preset_mosaic: "モザイク",
                preset_full: "フル",
            },
            Locale::Ko | Locale::KoKp => Self {
                arrow: "화살표",
                mosaic: "모자이크",
                loupe: "돋보기",
                pin: "고정",
                undo: "실행 취소",
                redo: "다시 실행",
                save: "저장",
                cancel: "취소",
                copy: "복사",
                settings: "설정",
                mosaic_box: "사각",
                mosaic_brush: "브러시",
                mosaic_box_tip: "사각 모자이크",
                mosaic_brush_tip: "브러시 모자이크",
                mosaic_free: "자유",
                loupe_tip: "돋보기 · 휠 확대/축소",
                hover_settings_chip: "⌘, 설정",
                settings_title: "Snap 설정",
                settings_lang_label: "언어",
                settings_lang_system: "시스템 따라가기",
                settings_format_label: "출력 포맷",
                settings_retina_label: "Retina 2x 이미지를 1x로 자동 축소",
                settings_png_label: "무손실 압축 수준",
                settings_preset_label: "프리셋",
                settings_plugins_label: "플러그인",
                settings_hint_label: "호버 시 ⌘, 설정 힌트 표시",
                settings_shortcuts_note: "Cmd+Shift+6 최소 · 7 모자이크 · 8 전체",
                settings_nonresident_badge: "비상주 · 닫으면 종료",
                png_balanced: "균형",
                png_max: "최대",
                png_off: "끄기",
                preset_minimal: "최소",
                preset_mosaic: "모자이크",
                preset_full: "전체",
            },
            Locale::Ar => Self {
                arrow: "سهم",
                mosaic: "فسيفساء",
                loupe: "عدسة",
                pin: "تثبيت",
                undo: "تراجع",
                redo: "إعادة",
                save: "حفظ",
                cancel: "إلغاء",
                copy: "نسخ",
                settings: "الإعدادات",
                mosaic_box: "مربع",
                mosaic_brush: "فرشاة",
                mosaic_box_tip: "فسيفساء مربع",
                mosaic_brush_tip: "فسيفساء فرشاة",
                mosaic_free: "حر",
                loupe_tip: "عدسة مكبرة · التمرير للتكبير",
                hover_settings_chip: "⌘, إعدادات",
                settings_title: "إعدادات Snap",
                settings_lang_label: "اللغة",
                settings_lang_system: "لغة النظام",
                settings_format_label: "تنسيق الحفظ",
                settings_retina_label: "تصغير Retina 2x إلى 1x تلقائيًا",
                settings_png_label: "ضغط دون فقدان",
                settings_preset_label: "الإعدادات المسبقة",
                settings_plugins_label: "الإضافات",
                settings_hint_label: "عرض تلميح ⌘, عند التمرير",
                settings_shortcuts_note: "Cmd+Shift+6 مبسط · 7 فسيفساء · 8 كامل",
                settings_nonresident_badge: "دون بقاء بالخلفية",
                png_balanced: "متوازن",
                png_max: "أقصى",
                png_off: "إيقاف",
                preset_minimal: "مبسط",
                preset_mosaic: "فسيفساء",
                preset_full: "كامل",
            },
            Locale::Fa => Self {
                arrow: "فلش",
                mosaic: "موزاییک",
                loupe: "ذره‌بین",
                pin: "سنجاق",
                undo: "واگرد",
                redo: "از نو",
                save: "ذخیره",
                cancel: "لغو",
                copy: "کپی",
                settings: "تنظیمات",
                mosaic_box: "کادر",
                mosaic_brush: "قلم‌مو",
                mosaic_box_tip: "موزاییک کادری",
                mosaic_brush_tip: "موزاییک قلم‌مو",
                mosaic_free: "آزاد",
                loupe_tip: "ذره‌بین · اسکرول بزرگنمایی",
                hover_settings_chip: "⌘, تنظیمات",
                settings_title: "تنظیمات Snap",
                settings_lang_label: "زبان",
                settings_lang_system: "زبان سیستم",
                settings_format_label: "فرمت خروجی",
                settings_retina_label: "کوچک‌سازی خودکار Retina 2x به 1x",
                settings_png_label: "فشرده‌سازی بی‌افت",
                settings_preset_label: "پیش‌تنظیم‌ها",
                settings_plugins_label: "افزونه‌ها",
                settings_hint_label: "نمایش راهنمای ⌘,",
                settings_shortcuts_note: "Cmd+Shift+6 ساده · 7 موزاییک · 8 کامل",
                settings_nonresident_badge: "بدون اجرای پس‌زمینه",
                png_balanced: "متعادل",
                png_max: "حداکثر",
                png_off: "خاموش",
                preset_minimal: "ساده",
                preset_mosaic: "موزاییک",
                preset_full: "کامل",
            },
            Locale::He => Self {
                arrow: "חץ",
                mosaic: "פסיפס",
                loupe: "זכוכית מגדלת",
                pin: "הצמדה",
                undo: "בטל",
                redo: "בצע שוב",
                save: "שמור",
                cancel: "ביטול",
                copy: "העתק",
                settings: "הגדרות",
                mosaic_box: "תיבה",
                mosaic_brush: "מברשת",
                mosaic_box_tip: "פסיפס תיבה",
                mosaic_brush_tip: "פסיפס מברשת",
                mosaic_free: "חופשי",
                loupe_tip: "גרור והגדל עם גלגלת",
                hover_settings_chip: "⌘, הגדרות",
                settings_title: "הגדרות Snap",
                settings_lang_label: "שפה",
                settings_lang_system: "שפת מערכת",
                settings_format_label: "פורמט פלט",
                settings_retina_label: "הקטנת Retina 2x ל-1x אוטומטית",
                settings_png_label: "דחיסה ללא אובדן",
                settings_preset_label: "תצורות קיצור",
                settings_plugins_label: "תוספים",
                settings_hint_label: "הצג רמז ⌘, בריחוף",
                settings_shortcuts_note: "Cmd+Shift+6 מינימלי · 7 פסיפס · 8 מלא",
                settings_nonresident_badge: "ללא שירות רקע",
                png_balanced: "מאוזן",
                png_max: "מקסימום",
                png_off: "כבוי",
                preset_minimal: "מינימלי",
                preset_mosaic: "פסיפס",
                preset_full: "מלא",
            },
            Locale::Tr => Self {
                arrow: "Ok",
                mosaic: "Mozaik",
                loupe: "Büyüteç",
                pin: "Sabitle",
                undo: "Geri Al",
                redo: "Yinele",
                save: "Kaydet",
                cancel: "İptal",
                copy: "Kopyala",
                settings: "Ayarlar",
                mosaic_box: "Kutu",
                mosaic_brush: "Fırça",
                mosaic_box_tip: "Kutu Mozaik",
                mosaic_brush_tip: "Fırça Mozaik",
                mosaic_free: "Serbest",
                loupe_tip: "Büyüteç · Tekerlek yakınlaştır",
                hover_settings_chip: "⌘, Ayarlar",
                settings_title: "Snap Ayarları",
                settings_lang_label: "Dil",
                settings_lang_system: "Sistem",
                settings_format_label: "Çıktı biçimi",
                settings_retina_label: "Retina 2x görseli 1x'e küçült",
                settings_png_label: "Kayıpsız sıkıştırma",
                settings_preset_label: "Ön Ayarlar",
                settings_plugins_label: "Eklentiler",
                settings_hint_label: "Üzerine gelince ⌘, ipucu göster",
                settings_shortcuts_note: "Cmd+Shift+6 Minimal · 7 Mozaik · 8 Tam",
                settings_nonresident_badge: "Arka plansız · Kapatınca çıkar",
                png_balanced: "Dengeli",
                png_max: "Maks",
                png_off: "Kapalı",
                preset_minimal: "Minimal",
                preset_mosaic: "Mozaik",
                preset_full: "Tam",
            },
            Locale::En => Self {
                arrow: "Arrow",
                mosaic: "Mosaic",
                loupe: "Loupe",
                pin: "Pin",
                undo: "Undo",
                redo: "Redo",
                save: "Save",
                cancel: "Cancel",
                copy: "Copy",
                settings: "Settings",
                mosaic_box: "Box",
                mosaic_brush: "Brush",
                mosaic_box_tip: "Box Mosaic",
                mosaic_brush_tip: "Brush Mosaic",
                mosaic_free: "Free",
                loupe_tip: "Spotlight Loupe · Scroll zoom",
                hover_settings_chip: "⌘, Settings",
                settings_title: "Snap Settings",
                settings_lang_label: "Language",
                settings_lang_system: "Follow System",
                settings_format_label: "Output Format",
                settings_retina_label: "Downscale Retina 2x images to 1x",
                settings_png_label: "Lossless Compression",
                settings_preset_label: "Presets",
                settings_plugins_label: "Plugins",
                settings_hint_label: "Show ⌘, corner hint while hovering",
                settings_shortcuts_note: "Cmd+Shift+6 Minimal · 7 Mosaic · 8 Full",
                settings_nonresident_badge: "Zero daemon · Close to exit",
                png_balanced: "Balanced",
                png_max: "Max",
                png_off: "Off",
                preset_minimal: "Minimal",
                preset_mosaic: "Mosaic",
                preset_full: "Full",
            },
        }
    }
}

/// 判断标准输出是否允许 ANSI 颜色 (`NO_COLOR` / `TERM=dumb` / TTY 检查).
#[must_use]
pub fn stdout_allows_color() -> bool {
    if env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()) {
        return false;
    }
    if env::var("TERM").is_ok_and(|t| t == "dumb") {
        return false;
    }
    std::io::stdout().is_terminal()
}

/// 东亚终端显示列宽估算 (与 `scripts/lint-cli-contracts.ts` 对齐).
#[must_use]
pub fn display_width(text: &str) -> usize {
    let mut width = 0;
    for ch in text.chars() {
        let code = ch as u32;
        if code < 32 || (0x7f..=0x9f).contains(&code) {
            continue;
        }
        let full = code == 0x3000
            || (0x1100..=0x115f).contains(&code)
            || (0x2329..=0x232a).contains(&code)
            || (0x2e80..=0xa4cf).contains(&code)
            || (0xac00..=0xd7a3).contains(&code)
            || (0xf900..=0xfaff).contains(&code)
            || (0xfe10..=0xfe19).contains(&code)
            || (0xfe30..=0xfe6f).contains(&code)
            || (0xff01..=0xff60).contains(&code)
            || (0xffe0..=0xffe6).contains(&code)
            || (0x1f300..=0x1faff).contains(&code)
            || (0x20000..=0x2fffd).contains(&code)
            || (0x30000..=0x3fffd).contains(&code);
        width += if full { 2 } else { 1 };
    }
    width
}

const HELP_RULE: &str =
    "────────────────────────────────────────────────────────────────────────────";

fn pad_row(left: &str, right: &str, desc_col: usize) -> String {
    let lw = display_width(left);
    let pad = desc_col.saturating_sub(lw).max(2);
    format!("  {left}{}{right}", " ".repeat(pad))
}

/// 渲染严格控制在 80 显示列内的帮助页.
#[must_use]
pub fn render_help(locale: Locale, version: &str, use_color: bool) -> String {
    let (accent, bold, dim, reset) = if use_color {
        ("\x1b[36;1m", "\x1b[1m", "\x1b[2m", "\x1b[0m")
    } else {
        ("", "", "", "")
    };

    let (subtitle, cmds, opts, exits, docs_title, sec_cmd, sec_opt, sec_exit) = match locale {
        Locale::ZhCn | Locale::ZhHk | Locale::ZhMo => (
            "轻量跨平台原生截图与可插拔标注 CLI",
            vec![
                ("snap", "启动交互式实时透视框选 (默认; --freeze 冻结)"),
                ("snap settings", "打开独立图形化偏好设置窗口"),
                ("snap history", "打开独立毛玻璃截屏历史窗口"),
                ("snap preset list|set <name>", "管理多预设插件集合"),
                ("snap plugin list|inspect", "管理内置及外部 Toolbar 插件"),
                ("snap perf [show|clear]", "查看或清理本地性能统计数据"),
                ("snap doctor", "诊断录屏权限、显示器与配置"),
                ("snap lang [tag|system]", "查看或切换界面语言偏好"),
            ],
            vec![
                ("--preset <name>", "按预设启动 (minimal/mosaic/full)"),
                ("--plugins <csv|none>", "覆盖启用的插件列表"),
                ("--no-plugins", "禁用全部插件, 极简纯框选"),
                ("-q, --quick", "跳过编辑器按捕捉后动作直接导出"),
                ("--live", "实时透视启动, 点击/框选瞬间再锁帧"),
                ("--freeze", "启动即冻结桌面 (保留右键菜单/Tooltip)"),
                ("--fullscreen", "无头截取主屏或指定显示器"),
                ("--region x,y,w,h", "无头截取指定逻辑矩形区域"),
                ("--window <id>", "无头截取指定窗口 ID"),
                ("-c, --clipboard", "无损图像写入系统剪贴板"),
                ("-o, --output <path>", "无损图像保存到指定文件"),
                ("--format <png|avif|webp>", "导出无损格式 (默认 png)"),
                ("--display <index>", "指定目标显示器索引"),
                ("--lang <tag|system>", "覆盖本次运行界面语言"),
                ("--json", "输出结构化 JSON 信封"),
                ("-V, --version", "打印版本号"),
                ("-h, --help", "显示本帮助信息"),
            ],
            vec![
                ("0", "截取、导出或查询成功"),
                ("1", "运行期错误 (无录屏权限 / 导出失败)"),
                ("2", "命令行参数或坐标格式非法"),
                ("130", "用户在交互中按 Esc 或 SIGINT 取消"),
            ],
            "文档与源码",
            "命令",
            "选项",
            "退出码",
        ),
        _ => (
            "Lightweight native screenshot CLI with presets & plugins",
            vec![
                ("snap", "Launch interactive capture (default)"),
                ("snap settings", "Open standalone preferences window"),
                ("snap history", "Open standalone capture history dock"),
                ("snap preset list|set <name>", "Manage named plugin presets"),
                (
                    "snap plugin list|inspect",
                    "Manage builtin & external plugins",
                ),
                (
                    "snap perf [show|clear]",
                    "Inspect or clear local perf metrics",
                ),
                ("snap doctor", "Inspect permissions, displays & setup"),
                ("snap lang [tag|system]", "Get or set display language"),
            ],
            vec![
                ("--preset <name>", "Launch preset (minimal/mosaic/full)"),
                ("--plugins <csv|none>", "Override enabled plugin IDs"),
                ("--no-plugins", "Pure region capture with zero plugins"),
                ("-q, --quick", "Skip editor and run after-capture flow"),
                ("--live", "Start live overlay; lock frame on click"),
                ("--freeze", "Freeze screen immediately on launch"),
                ("--fullscreen", "Headless full-display capture"),
                ("--region x,y,w,h", "Headless capture of logical rect"),
                ("--window <id>", "Headless capture of window by ID"),
                ("-c, --clipboard", "Copy lossless image to clipboard"),
                ("-o, --output <path>", "Save lossless image file to disk"),
                ("--format <png|avif|webp>", "Export format (default png)"),
                ("--display <index>", "Target display index for headless"),
                ("--lang <tag|system>", "Override locale for this run"),
                ("--json", "Emit JSON output"),
                ("-V, --version", "Print version number"),
                ("-h, --help", "Show this help message"),
            ],
            vec![
                ("0", "Capture, export, or query succeeded"),
                ("1", "Runtime failure (permission or I/O)"),
                ("2", "Invalid CLI argument or syntax"),
                ("130", "Cancelled via Esc or SIGINT"),
            ],
            "Docs & Source",
            "Commands",
            "Options",
            "Exit Codes",
        ),
    };

    let desc_col = cmds
        .iter()
        .chain(opts.iter())
        .chain(exits.iter())
        .map(|(l, _)| display_width(l))
        .max()
        .unwrap_or(24)
        + 2;

    let mut lines = Vec::new();
    lines.push(format!(
        "{accent}▌ snap{reset} {dim}v{version}{reset}  {subtitle}"
    ));
    lines.push(format!("{dim}{HELP_RULE}{reset}"));
    lines.push(String::new());

    lines.push(format!("{bold}{sec_cmd}{reset}"));
    for (l, r) in cmds {
        lines.push(pad_row(l, r, desc_col));
    }
    lines.push(String::new());

    lines.push(format!("{bold}{sec_opt}{reset}"));
    for (l, r) in opts {
        lines.push(pad_row(l, r, desc_col));
    }
    lines.push(String::new());

    lines.push(format!("{bold}{sec_exit}{reset}"));
    for (l, r) in exits {
        lines.push(pad_row(l, r, desc_col));
    }
    lines.push(String::new());

    lines.push(format!("{bold}{docs_title}{reset}"));
    lines.push("  https://github.com/iyowei/clis/tree/main/packages/snap#readme".to_string());
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn has_cjk(s: &str) -> bool {
        s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
    }

    #[test]
    fn help_respects_80_cols_and_english_has_zero_cjk() {
        for &locale in &Locale::ALL {
            let text = render_help(locale, "0.1.0", false);
            assert!(
                !text.contains('\x1b'),
                "no ANSI allowed when color is false"
            );
            assert!(text.contains("--json"), "must document --json");
            assert!(text.contains("snap history"), "must document snap history");
            assert!(text.contains("snap perf"), "must document snap perf");
            assert!(text.contains("--quick"), "must document --quick");
            if locale == Locale::En {
                assert!(!has_cjk(&text), "English help leaked CJK:\n{text}");
            }
            for line in text.lines() {
                if line.trim_start().starts_with("https://") {
                    continue;
                }
                let w = display_width(line);
                assert!(w <= 80, "line exceeds 80 display cols ({w}): {line}");
            }
        }
    }

    #[test]
    fn parses_curated_bcp47_tags() {
        assert_eq!(Locale::parse_tag("zh-Hans-CN"), Some(Locale::ZhCn));
        assert_eq!(Locale::parse_tag("zh-HK"), Some(Locale::ZhHk));
        assert_eq!(Locale::parse_tag("zh_MO.UTF-8"), Some(Locale::ZhMo));
        assert_eq!(Locale::parse_tag("zh-Hant-TW"), Some(Locale::ZhHk));
        assert_eq!(Locale::parse_tag("en-US"), Some(Locale::En));
        assert_eq!(Locale::parse_tag("fr-FR"), Some(Locale::Fr));
        assert_eq!(Locale::parse_tag("ru_RU"), Some(Locale::Ru));
        assert_eq!(Locale::parse_tag("ja-JP"), Some(Locale::Ja));
        assert_eq!(Locale::parse_tag("ko-KR"), Some(Locale::Ko));
        assert_eq!(Locale::parse_tag("ko-KP"), Some(Locale::KoKp));
        assert_eq!(Locale::parse_tag("ar-SA"), Some(Locale::Ar));
        assert_eq!(Locale::parse_tag("fa-IR"), Some(Locale::Fa));
        assert_eq!(Locale::parse_tag("he-IL"), Some(Locale::He));
        assert_eq!(Locale::parse_tag("tr-TR"), Some(Locale::Tr));
    }

    #[test]
    fn all_curated_locales_have_ui_strings() {
        assert_eq!(Locale::ALL.len(), 13);
        for &locale in &Locale::ALL {
            let s = UiStrings::for_locale(locale);
            let v3 = V3UiStrings::for_locale(locale);
            let v4 = V4UiStrings::for_locale(locale);
            let v6 = V6UiStrings::for_locale(locale);
            assert!(!s.copy.is_empty());
            assert!(!s.save.is_empty());
            assert!(!s.cancel.is_empty());
            assert!(
                s.settings_title.contains("Snap"),
                "settings title should capitalize Snap: {}",
                s.settings_title
            );
            assert!(!v3.crosshair.is_empty());
            assert!(!v4.shape_annotate.is_empty());
            assert!(!v4.text_annotate.is_empty());
            assert!(!v4.text_style_badge.is_empty());
            assert!(!v4.text_style_sticker.is_empty());
            assert!(!v4.sticker_annotate.is_empty());
            assert!(!v4.emoji_annotate.is_empty());
            assert!(!v4.emoji_search_hint.is_empty());
            assert!(!v6.marker_label.is_empty());
            assert!(!v6.counter_label.is_empty());
            assert!(!v6.backdrop_label.is_empty());
            assert!(!v6.pixel_snap_label.is_empty());
            assert!(!v6.about_tab.is_empty());
            assert!(!v6.history_tab.is_empty());

            let sr_hint = format_scroll_perm_hint(locale, false, true, Some("Ghostty.app"));
            assert!(!sr_hint.is_empty());
            let ax_hint = format_scroll_perm_hint(
                locale,
                true,
                false,
                Some("Karabiner-Console-User-Server.app"),
            );
            assert!(ax_hint.contains("Karabiner-Console-User-Server.app"));
            if locale == Locale::En {
                assert!(!has_cjk(&sr_hint), "English sr_hint leaked CJK: {sr_hint}");
                assert!(!has_cjk(&ax_hint), "English ax_hint leaked CJK: {ax_hint}");
            }
        }
    }
}
