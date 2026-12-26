#![cfg_attr(target_os = "macos", allow(unsafe_code))]

use std::collections::HashMap;
#[cfg(not(target_os = "macos"))]
use std::fs;
use std::sync::{Mutex, OnceLock};

#[cfg(not(target_os = "macos"))]
use fontdue::{Font, FontSettings, Metrics};
use tiny_skia::{Color, Paint, PixmapMut, Transform};

use crate::i18n::Locale;
#[cfg(not(target_os = "macos"))]
use crate::theme::PlatformTheme;

#[cfg(not(target_os = "macos"))]
const GLYPH_CACHE_CAP: usize = 256;
#[cfg(target_os = "macos")]
const STATIC_LINE_CACHE_CAP: usize = 128;
#[cfg(target_os = "macos")]
const DYNAMIC_LINE_CACHE_CAP: usize = 64;
#[cfg(not(target_os = "macos"))]
type GlyphKey = (u8, u16, u32);
#[cfg(not(target_os = "macos"))]
type GlyphEntry = (Metrics, Box<[u8]>);
#[cfg(target_os = "macos")]
struct ComplexLineMetrics {
    width: u32,
    height: u32,
    optical_center: Option<(f32, f32)>,
}

#[cfg(target_os = "macos")]
struct ComplexLineVariant {
    size_key: u32,
    mono: bool,
    bold: bool,
    width: u32,
    height: u32,
    alpha: Box<[u8]>,
    optical_center: Option<(f32, f32)>,
    stamp: u64,
}
#[cfg(target_os = "macos")]
struct MacComplexLineCache {
    static_entries: HashMap<String, Vec<ComplexLineVariant>>,
    dynamic_entries: HashMap<String, Vec<ComplexLineVariant>>,
    clock: u64,
}

#[cfg(target_os = "macos")]
impl MacComplexLineCache {
    fn new() -> Self {
        Self {
            static_entries: HashMap::with_capacity(48),
            dynamic_entries: HashMap::with_capacity(32),
            clock: 0,
        }
    }

    /// 识别拖拽期高频变动的纯数值/尺寸/坐标/色值标签 (如 `"1920 × 1080"`, `"#1E2430"`, `"2.0×"`),
    /// 将其隔离至独立动态槽位, 防止 120Hz 拖拽刷满缓存时驱逐静态工具栏/HUD 标签.
    fn is_dynamic_metric_label(text: &str) -> bool {
        let mut has_digit = false;
        for ch in text.chars() {
            if ch.is_ascii_digit() {
                has_digit = true;
            } else if matches!(
                ch,
                ' ' | '×'
                    | 'x'
                    | 'X'
                    | '·'
                    | '/'
                    | ':'
                    | ','
                    | '.'
                    | '#'
                    | '%'
                    | '+'
                    | '-'
                    | '('
                    | ')'
                    | 'p'
                    | 'A'..='F'
                    | 'a'..='f'
            ) {
                continue;
            } else {
                return false;
            }
        }
        has_digit
    }

    fn get(
        &self,
        text: &str,
        size_key: u32,
        mono: bool,
        bold: bool,
    ) -> Option<&ComplexLineVariant> {
        let map = if Self::is_dynamic_metric_label(text) {
            &self.dynamic_entries
        } else {
            &self.static_entries
        };
        map.get(text)?
            .iter()
            .find(|v| v.size_key == size_key && v.mono == mono && v.bold == bold)
    }

    #[allow(clippy::too_many_arguments)]
    fn insert(
        &mut self,
        text: &str,
        size_key: u32,
        mono: bool,
        bold: bool,
        width: u32,
        height: u32,
        alpha: Box<[u8]>,
    ) {
        self.clock = self.clock.wrapping_add(1);
        let stamp = self.clock;
        let (map, cap) = if Self::is_dynamic_metric_label(text) {
            (&mut self.dynamic_entries, DYNAMIC_LINE_CACHE_CAP)
        } else {
            (&mut self.static_entries, STATIC_LINE_CACHE_CAP)
        };
        if !map.contains_key(text) && map.len() >= cap {
            // 平滑 LRU 淘汰最老的 25% 槽位, 消除 120Hz 拖拽标签整表清空引起的周期性抖动
            let evict_n = (cap / 4).max(1);
            let mut ages: Vec<(u64, String)> = map
                .iter()
                .map(|(k, vs)| {
                    let latest = vs.iter().map(|v| v.stamp).max().unwrap_or(0);
                    (latest, k.clone())
                })
                .collect();
            ages.sort_unstable_by_key(|(st, _)| *st);
            for (_, old_k) in ages.into_iter().take(evict_n) {
                map.remove(&old_k);
            }
        }
        let optical_center = alpha_optical_center(&alpha, width, height);
        let variants = map.entry(text.to_string()).or_default();
        if let Some(existing) = variants
            .iter_mut()
            .find(|v| v.size_key == size_key && v.mono == mono && v.bold == bold)
        {
            existing.width = width;
            existing.height = height;
            existing.alpha = alpha;
            existing.optical_center = optical_center;
            existing.stamp = stamp;
        } else {
            variants.push(ComplexLineVariant {
                size_key,
                mono,
                bold,
                width,
                height,
                alpha,
                optical_center,
                stamp,
            });
        }
    }
}

#[cfg(not(target_os = "macos"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScriptKind {
    Cjk = 2,
    Korean = 3,
    Arabic = 4,
    Hebrew = 5,
    Fallback = 6,
}

#[cfg(not(target_os = "macos"))]
impl ScriptKind {
    fn index(self) -> usize {
        (self as usize) - 2
    }

    fn font_paths(self) -> &'static [&'static str] {
        #[cfg(target_os = "windows")]
        {
            match self {
                Self::Cjk => &[
                    "C:\\Windows\\Fonts\\msyh.ttc",
                    "C:\\Windows\\Fonts\\simhei.ttf",
                ],
                Self::Korean => &["C:\\Windows\\Fonts\\malgun.ttf"],
                Self::Arabic => &["C:\\Windows\\Fonts\\segoeui.ttf"],
                _ => &[
                    "C:\\Windows\\Fonts\\Nirmala.ttf",
                    "C:\\Windows\\Fonts\\segoeui.ttf",
                ],
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            match self {
                Self::Cjk => &[
                    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
                    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
                ],
                _ => &["/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf"],
            }
        }
    }

    fn from_char(ch: char) -> Self {
        let code = ch as u32;
        if (0xac00..=0xd7ff).contains(&code)
            || (0x1100..=0x11ff).contains(&code)
            || (0x3130..=0x318f).contains(&code)
            || (0xa960..=0xa97f).contains(&code)
        {
            Self::Korean
        } else if (0x0600..=0x06ff).contains(&code)
            || (0x0750..=0x077f).contains(&code)
            || (0x08a0..=0x08ff).contains(&code)
            || (0xfb50..=0xfdff).contains(&code)
            || (0xfe70..=0xfeff).contains(&code)
        {
            Self::Arabic
        } else if (0x0590..=0x05ff).contains(&code) || (0xfb1d..=0xfb4f).contains(&code) {
            Self::Hebrew
        } else if (0x2e80..=0x9fff).contains(&code)
            || (0x3400..=0x4dbf).contains(&code)
            || (0xf900..=0xfaff).contains(&code)
            || (0xff00..=0xffef).contains(&code)
            || (0x20000..=0x2a6df).contains(&code)
        {
            Self::Cjk
        } else {
            Self::Fallback
        }
    }

    fn primary_for_locale(locale: Locale) -> Option<Self> {
        match locale {
            Locale::ZhCn | Locale::ZhHk | Locale::ZhMo | Locale::Ja => Some(Self::Cjk),
            Locale::Ko | Locale::KoKp => Some(Self::Korean),
            Locale::Ar | Locale::Fa => Some(Self::Arabic),
            Locale::He => Some(Self::Hebrew),
            Locale::En | Locale::Fr | Locale::Ru | Locale::Tr => None,
        }
    }
}

/// 按需加载字体槽位: `is_initialized()` 使用无锁原子读 (`OnceLock::get()`),
/// 供首帧主线程在后台预热字库期间即时判断, 绝不阻塞首帧;
/// 同时 `preload()` / `get_or_load()` 保证同一字库全进程仅解析一次且显式调用返回时必已就绪.
#[cfg(not(target_os = "macos"))]
struct FontSlot {
    value: OnceLock<Option<Font>>,
}

#[cfg(not(target_os = "macos"))]
impl FontSlot {
    const fn new() -> Self {
        Self {
            value: OnceLock::new(),
        }
    }

    #[cfg(test)]
    fn is_initialized(&self) -> bool {
        self.value.get().is_some()
    }

    fn preload(&self, loader: impl FnOnce() -> Option<Font>) {
        let _ = self.value.get_or_init(loader);
    }

    fn get_or_load(&self, loader: impl FnOnce() -> Option<Font>) -> Option<&Font> {
        self.value.get_or_init(loader).as_ref()
    }
}

/// 按语种按需加载的原生多文字字体渲染引擎 (macOS 走系统 CoreText/AppKit 零堆内存光栅化, 其余平台后台无锁预热).
pub struct TextEngine {
    #[cfg(not(target_os = "macos"))]
    ui: FontSlot,
    #[cfg(not(target_os = "macos"))]
    mono: FontSlot,
    #[cfg(not(target_os = "macos"))]
    scripts: [FontSlot; 5],
    #[cfg(not(target_os = "macos"))]
    glyph_cache: Mutex<HashMap<GlyphKey, GlyphEntry>>,
    #[cfg(target_os = "macos")]
    complex_cache: Mutex<MacComplexLineCache>,
}

static TEXT_ENGINE: OnceLock<TextEngine> = OnceLock::new();

#[cfg(not(target_os = "macos"))]
fn load_first_font(paths: &[&str]) -> Option<Font> {
    let settings = FontSettings {
        collection_index: 0,
        scale: 40.0,
        ..FontSettings::default()
    };
    for p in paths {
        if let Ok(bytes) = fs::read(p)
            && let Ok(font) = Font::from_bytes(bytes, settings)
        {
            return Some(font);
        }
    }
    None
}

#[cfg(not(target_os = "macos"))]
fn load_script_font(kind: ScriptKind) -> Option<Font> {
    load_first_font(kind.font_paths())
}

impl TextEngine {
    #[must_use]
    pub fn global() -> &'static Self {
        TEXT_ENGINE.get_or_init(|| Self {
            #[cfg(not(target_os = "macos"))]
            ui: FontSlot::new(),
            #[cfg(not(target_os = "macos"))]
            mono: FontSlot::new(),
            #[cfg(not(target_os = "macos"))]
            scripts: std::array::from_fn(|_| FontSlot::new()),
            #[cfg(not(target_os = "macos"))]
            glyph_cache: Mutex::new(HashMap::with_capacity(128)),
            #[cfg(target_os = "macos")]
            complex_cache: Mutex::new(MacComplexLineCache::new()),
        })
    }

    /// 仅清理会话期间产生的动态坐标/色值徽章缓存, 保留静态 HUD/工具栏标签字形以加速热待机下次首帧唤醒.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub fn clear_dynamic_cache(&self) {
        #[cfg(target_os = "macos")]
        {
            let mut guard = self
                .complex_cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.dynamic_entries.clear();
        }
    }

    /// 预加载 UI 主字体、等宽字体及当前会话语种的主力字库.
    /// macOS 全文字统一走原生 CoreText/AppKit 共享字库缓存 (`<0.3ms`, ~0 MB 堆内存), 绝不将 75 MB `PingFang.ttc` / `SFNS.ttf` 展开为 500 MB `fontdue` 常驻堆.
    pub fn preload_for_locale(locale: Locale) {
        #[cfg(target_os = "macos")]
        {
            let _ = locale;
        }
        #[cfg(not(target_os = "macos"))]
        {
            let engine = Self::global();
            engine
                .mono
                .preload(|| load_first_font(PlatformTheme::native().mono_font_paths));
            engine
                .ui
                .preload(|| load_first_font(PlatformTheme::native().ui_font_paths));
            if let Some(script) = ScriptKind::primary_for_locale(locale) {
                engine.scripts[script.index()].preload(|| load_script_font(script));
            }
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn ui_font(&self) -> Option<&Font> {
        self.ui
            .get_or_load(|| load_first_font(PlatformTheme::native().ui_font_paths))
    }

    #[cfg(not(target_os = "macos"))]
    fn mono_font(&self) -> Option<&Font> {
        self.mono
            .get_or_load(|| load_first_font(PlatformTheme::native().mono_font_paths))
    }

    #[cfg(not(target_os = "macos"))]
    fn script_font(&self, kind: ScriptKind) -> Option<&Font> {
        self.scripts[kind.index()].get_or_load(|| load_script_font(kind))
    }

    #[cfg(target_os = "macos")]
    fn should_use_macos_native_line(text: &str) -> bool {
        // macOS 原生 `NSFont` + `NSStringDrawing` 复用系统共享字库映射缓存, 覆蓋全部 13 语种与符号且零 500 MB fontdue 堆膨胀
        !text.is_empty()
    }

    #[cfg(not(target_os = "macos"))]
    fn pick_font_slot_gid(&self, ch: char, mono: bool) -> Option<(u8, &Font, u16)> {
        let ui = self.ui_font();
        let mo = self.mono_font();
        let (p_slot, primary) = if mono {
            (mo.map(|f| (1_u8, f))).or_else(|| ui.map(|f| (0_u8, f)))
        } else {
            (ui.map(|f| (0_u8, f))).or_else(|| mo.map(|f| (1_u8, f)))
        }?;

        let gid = primary.lookup_glyph_index(ch);
        if gid != 0 {
            return Some((p_slot, primary, gid));
        }

        let target_script = ScriptKind::from_char(ch);
        if let Some(sf) = self.script_font(target_script) {
            let sgid = sf.lookup_glyph_index(ch);
            if sgid != 0 {
                return Some((target_script as u8, sf, sgid));
            }
        }
        if target_script != ScriptKind::Fallback
            && let Some(fb) = self.script_font(ScriptKind::Fallback)
        {
            let fgid = fb.lookup_glyph_index(ch);
            if fgid != 0 {
                return Some((ScriptKind::Fallback as u8, fb, fgid));
            }
        }
        // 全字库兜底搜索 (确保全角标点、特殊符号与跨语种混排不会退化为缺字方块)
        for cand in [
            ScriptKind::Cjk,
            ScriptKind::Korean,
            ScriptKind::Arabic,
            ScriptKind::Hebrew,
        ] {
            if cand != target_script
                && let Some(sf) = self.script_font(cand)
            {
                let cgid = sf.lookup_glyph_index(ch);
                if cgid != 0 {
                    return Some((cand as u8, sf, cgid));
                }
            }
        }
        Some((p_slot, primary, 0))
    }

    #[cfg(target_os = "macos")]
    fn rasterize_complex_line_cached(
        &self,
        text: &str,
        size_px: f32,
        mono: bool,
        bold: bool,
    ) -> Option<ComplexLineMetrics> {
        let size_key = (size_px * 10.0).round().max(10.0) as u32;
        {
            let guard = self
                .complex_cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if let Some(v) = guard.get(text, size_key, mono, bold) {
                return Some(ComplexLineMetrics {
                    width: v.width,
                    height: v.height,
                    optical_center: v.optical_center,
                });
            }
        }
        let (w, h, alpha) = rasterize_complex_line_macos(text, size_px, mono, bold)?;
        let optical_center = alpha_optical_center(&alpha, w, h);
        let mut guard = self
            .complex_cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.insert(text, size_key, mono, bold, w, h, alpha);
        Some(ComplexLineMetrics {
            width: w,
            height: h,
            optical_center,
        })
    }

    /// 计算用于单行/多行底板标签垂直光学居中的参考偏移量 (行中心减去返回值即得绘制 `y`).
    #[must_use]
    pub fn line_optical_center_y(&self, size_px: f32, mono: bool, bold: bool) -> f32 {
        #[cfg(target_os = "macos")]
        {
            if let Some(m) = self.rasterize_complex_line_cached("已H", size_px, mono, bold) {
                return m.optical_center.map_or(m.height as f32 * 0.5, |(_, cy)| cy);
            }
            size_px * 0.5
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (mono, bold);
            let ascent = self
                .ui_font()
                .or_else(|| self.mono_font())
                .and_then(|f| f.horizontal_line_metrics(size_px))
                .map_or(size_px * 0.82, |m| m.ascent);
            ascent * 0.62
        }
    }

    /// 测量渲染文本所需像素宽高 `(width, height)`.
    #[must_use]
    pub fn measure(&self, text: &str, size_px: f32, mono: bool) -> (f32, f32) {
        self.measure_styled(text, size_px, mono, false)
    }

    /// 按指定字重测量渲染文本所需像素宽高 `(width, height)` (`bold` 在 macOS 使用 `NSFontWeightSemibold`).
    #[must_use]
    pub fn measure_styled(&self, text: &str, size_px: f32, mono: bool, bold: bool) -> (f32, f32) {
        #[cfg(target_os = "macos")]
        {
            if text.is_empty() {
                return (0.0, size_px * 1.15);
            }
            if Self::should_use_macos_native_line(text)
                && let Some(m) = self.rasterize_complex_line_cached(text, size_px, mono, bold)
            {
                return (m.width as f32, m.height as f32);
            }
            let px = (size_px / 8.0).max(1.0);
            let w = (text.chars().count() as f32) * 6.0 * px;
            (w.max(0.0), 7.0 * px)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = bold;
            if self.ui_font().is_none() && self.mono_font().is_none() {
                let px = (size_px / 8.0).max(1.0);
                let w = (text.chars().count() as f32) * 6.0 * px;
                return (w.max(0.0), 7.0 * px);
            }
            let mut width = 0.0_f32;
            for ch in text.chars() {
                if let Some((_, font, gid)) = self.pick_font_slot_gid(ch, mono) {
                    let metrics = font.metrics_indexed(gid, size_px);
                    width += metrics.advance_width;
                } else {
                    width += size_px * 0.55;
                }
            }
            (width, size_px * 1.15)
        }
    }

    /// 按通用「光学视觉中心」(`alpha_optical_center`, 融合不透明度加权质心与紧凑墨迹外框中心)
    /// 将单行文本精准居中到 `(cx, cy)`, 自动消除 `"1"`/`"4"`/`"7"`/`"▶"` 等非对称字形的视觉偏心.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_centered_ink(
        &self,
        pm: &mut PixmapMut<'_>,
        text: &str,
        cx: f32,
        cy: f32,
        size_px: f32,
        color: [u8; 4],
        mono: bool,
        bold: bool,
    ) {
        if text.is_empty() {
            return;
        }
        #[cfg(target_os = "macos")]
        {
            if Self::should_use_macos_native_line(text) {
                let size_key = (size_px * 10.0).round().max(10.0) as u32;
                let blit_centered =
                    |pm: &mut PixmapMut<'_>,
                     alpha: &[u8],
                     bw: u32,
                     bh: u32,
                     cached_center: Option<(f32, f32)>| {
                        let (opt_cx, opt_cy) = cached_center
                            .or_else(|| alpha_optical_center(alpha, bw, bh))
                            .unwrap_or((bw as f32 * 0.5, bh as f32 * 0.5));
                        let x0 = (cx - opt_cx).round() as i32;
                        let y0 = (cy - opt_cy).round() as i32;
                        blit_alpha_mask(pm, alpha, bw, bh, x0, y0, color);
                    };
                {
                    let guard = self
                        .complex_cache
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Some(v) = guard.get(text, size_key, mono, bold) {
                        blit_centered(pm, &v.alpha, v.width, v.height, v.optical_center);
                        return;
                    }
                }
                if let Some((bw, bh, alpha)) =
                    rasterize_complex_line_macos(text, size_px, mono, bold)
                {
                    let center = alpha_optical_center(&alpha, bw, bh);
                    blit_centered(pm, &alpha, bw, bh, center);
                    let mut guard = self
                        .complex_cache
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.insert(text, size_key, mono, bold, bw, bh, alpha);
                    return;
                }
            }
            let (tw, th) = self.measure(text, size_px, mono);
            self.draw(pm, text, cx - tw * 0.5, cy - th * 0.5, size_px, color, mono);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = bold;
            if self.ui_font().is_none() && self.mono_font().is_none() {
                let (tw, th) = self.measure(text, size_px, mono);
                self.draw(pm, text, cx - tw * 0.5, cy - th * 0.5, size_px, color, mono);
                return;
            }
            let ascent = self
                .ui_font()
                .or_else(|| self.mono_font())
                .and_then(|f| f.horizontal_line_metrics(size_px))
                .map_or(size_px * 0.82, |m| m.ascent);
            let mut min_x = f32::INFINITY;
            let mut max_x = f32::NEG_INFINITY;
            let mut min_y = f32::INFINITY;
            let mut max_y = f32::NEG_INFINITY;
            let mut sum_w = 0.0_f64;
            let mut sum_wx = 0.0_f64;
            let mut sum_wy = 0.0_f64;
            let mut pen_x = 0.0_f32;
            for ch in text.chars() {
                if let Some((_, font, gid)) = self.pick_font_slot_gid(ch, mono) {
                    let (m, bitmap) = font.rasterize_indexed(gid, size_px);
                    if m.width > 0 && m.height > 0 {
                        let gx0 = pen_x + m.xmin as f32;
                        let gy0 = ascent - (m.height as f32) - (m.ymin as f32);
                        for row in 0..m.height {
                            for col in 0..m.width {
                                let cov = bitmap[row * m.width + col];
                                if cov >= 16 {
                                    let px = gx0 + col as f32;
                                    let py = gy0 + row as f32;
                                    min_x = min_x.min(px);
                                    max_x = max_x.max(px + 1.0);
                                    min_y = min_y.min(py);
                                    max_y = max_y.max(py + 1.0);
                                    let w = f64::from(cov);
                                    sum_w += w;
                                    sum_wx += w * (f64::from(px) + 0.5);
                                    sum_wy += w * (f64::from(py) + 0.5);
                                }
                            }
                        }
                    }
                    pen_x += m.advance_width;
                } else {
                    pen_x += size_px * 0.55;
                }
            }
            if min_x < max_x && min_y < max_y && sum_w > 0.0 {
                let bbox_cx = (min_x + max_x) * 0.5;
                let bbox_cy = (min_y + max_y) * 0.5;
                let mass_cx = (sum_wx / sum_w) as f32;
                let mass_cy = (sum_wy / sum_w) as f32;
                let opt_cx = mass_cx * 0.72 + bbox_cx * 0.28;
                let opt_cy = mass_cy * 0.35 + bbox_cy * 0.65;
                self.draw(pm, text, cx - opt_cx, cy - opt_cy, size_px, color, mono);
            } else {
                let (tw, th) = self.measure(text, size_px, mono);
                self.draw(pm, text, cx - tw * 0.5, cy - th * 0.5, size_px, color, mono);
            }
        }
    }

    /// 以左上角 `(x, y)` 为锚点绘制抗锯齿文本至预乘 RGBA `PixmapMut`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        pm: &mut PixmapMut<'_>,
        text: &str,
        x: f32,
        y: f32,
        size_px: f32,
        color: [u8; 4],
        mono: bool,
    ) {
        self.draw_styled(pm, text, x, y, size_px, color, mono, false);
    }

    /// 按指定字重绘制抗锯齿文本至预乘 RGBA `PixmapMut` (`bold` 在 macOS 使用 `NSFontWeightSemibold`).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_styled(
        &self,
        pm: &mut PixmapMut<'_>,
        text: &str,
        x: f32,
        y: f32,
        size_px: f32,
        color: [u8; 4],
        mono: bool,
        bold: bool,
    ) {
        #[cfg(target_os = "macos")]
        {
            if text.is_empty() {
                return;
            }
            if Self::should_use_macos_native_line(text) {
                let size_key = (size_px * 10.0).round().max(10.0) as u32;
                let x0 = x.round() as i32;
                let y0 = y.round() as i32;
                {
                    let guard = self
                        .complex_cache
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Some(v) = guard.get(text, size_key, mono, bold) {
                        blit_alpha_mask(pm, &v.alpha, v.width, v.height, x0, y0, color);
                        return;
                    }
                }
                if let Some((bw, bh, alpha)) =
                    rasterize_complex_line_macos(text, size_px, mono, bold)
                {
                    blit_alpha_mask(pm, &alpha, bw, bh, x0, y0, color);
                    let mut guard = self
                        .complex_cache
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    guard.insert(text, size_key, mono, bold, bw, bh, alpha);
                    return;
                }
            }
            let px = (size_px / 8.0).max(1.0);
            draw_bitmap_fallback(pm, text, x, y, px, color);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = bold;
            if self.ui_font().is_none() && self.mono_font().is_none() {
                let px = (size_px / 8.0).max(1.0);
                draw_bitmap_fallback(pm, text, x, y, px, color);
                return;
            }

            let ascent = self
                .ui_font()
                .or_else(|| self.mono_font())
                .and_then(|f| f.horizontal_line_metrics(size_px))
                .map_or(size_px * 0.82, |m| m.ascent);

            let baseline_y = y + ascent;
            let pm_w = pm.width() as i32;
            let pm_h = pm.height() as i32;
            let fg_a = f32::from(color[3]) / 255.0;
            let size_key = (size_px * 10.0).round() as u32;
            let pixels = pm.data_mut();

            let mut cache = self
                .glyph_cache
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut pen_x = x;
            for ch in text.chars() {
                let Some((slot, font, gid)) = self.pick_font_slot_gid(ch, mono) else {
                    pen_x += size_px * 0.55;
                    continue;
                };
                let key = (slot, gid, size_key);
                if !cache.contains_key(&key) {
                    if cache.len() >= GLYPH_CACHE_CAP {
                        cache.clear();
                    }
                    let (m, b) = font.rasterize_indexed(gid, size_px);
                    cache.insert(key, (m, b.into_boxed_slice()));
                }
                let (metrics, bitmap) = &cache[&key];
                let gx0 = (pen_x + metrics.xmin as f32).round() as i32;
                let gy0 =
                    (baseline_y - (metrics.height as f32) - (metrics.ymin as f32)).round() as i32;

                for row in 0..metrics.height {
                    let dy = gy0 + row as i32;
                    if dy < 0 || dy >= pm_h {
                        continue;
                    }
                    for col in 0..metrics.width {
                        let dx = gx0 + col as i32;
                        if dx < 0 || dx >= pm_w {
                            continue;
                        }
                        let cov = bitmap[row * metrics.width + col];
                        if cov == 0 {
                            continue;
                        }
                        let sa = if color[3] == 255 {
                            u16::from(cov)
                        } else {
                            ((f32::from(cov) / 255.0) * fg_a * 255.0).round() as u16
                        };
                        if sa == 0 {
                            continue;
                        }
                        let sr = (u16::from(color[0]) * sa) / 255;
                        let sg = (u16::from(color[1]) * sa) / 255;
                        let sb = (u16::from(color[2]) * sa) / 255;
                        let inv = 255 - sa;

                        let idx = ((dy as usize) * (pm_w as usize) + (dx as usize)) * 4;
                        pixels[idx] = (sr + ((u16::from(pixels[idx]) * inv) / 255)).min(255) as u8;
                        pixels[idx + 1] =
                            (sg + ((u16::from(pixels[idx + 1]) * inv) / 255)).min(255) as u8;
                        pixels[idx + 2] =
                            (sb + ((u16::from(pixels[idx + 2]) * inv) / 255)).min(255) as u8;
                        pixels[idx + 3] =
                            (sa + ((u16::from(pixels[idx + 3]) * inv) / 255)).min(255) as u8;
                    }
                }
                pen_x += metrics.advance_width;
            }
        }
    }
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch {
        '0' => [
            0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
        ],
        '1' => [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        '2' => [
            0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
        ],
        '3' => [
            0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        '4' => [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        '5' => [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        '6' => [
            0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        '7' => [
            0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
        ],
        '8' => [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        '9' => [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
        ],
        'x' | 'X' | '×' => [
            0b00000, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b00000,
        ],
        'S' => [
            0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110,
        ],
        'M' => [
            0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001,
        ],
        'L' => [
            0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b10000, 0b11111,
        ],
        _ => [0; 7],
    }
}

fn draw_bitmap_fallback(
    pm: &mut PixmapMut<'_>,
    text: &str,
    x: f32,
    y: f32,
    px: f32,
    color: [u8; 4],
) {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(color[0], color[1], color[2], color[3]));
    let mut cur_x = x;
    for ch in text.chars() {
        let rows = glyph_5x7(ch);
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..5_usize {
                if (bits & (1 << (4 - rx))) != 0
                    && let Some(rect) = tiny_skia::Rect::from_xywh(
                        cur_x + (rx as f32) * px,
                        y + (ry as f32) * px,
                        px,
                        px,
                    )
                {
                    pm.fill_rect(rect, &paint, Transform::identity(), None);
                }
            }
        }
        cur_x += 6.0 * px;
    }
}

/// 计算光栅化字形 alpha 掩码的通用「光学视觉中心」`(optical_cx, optical_cy)`:
/// 融合不透明度加权质心 (`mass_cx/cy`) 与紧凑墨迹外框中心 (`bbox_cx/cy`),
/// 既保持对称字形 (`0`/`8`/`28`) 严格居中, 又自动补偿 `"1"`/`"4"`/`"7"`/`"▶"` 等非对称字形的视觉重心偏移.
#[cfg(target_os = "macos")]
fn alpha_optical_center(mask: &[u8], bw: u32, bh: u32) -> Option<(f32, f32)> {
    let bw_usize = bw as usize;
    let bh_usize = bh as usize;
    if bw_usize == 0 || bh_usize == 0 || mask.len() < bw_usize.saturating_mul(bh_usize) {
        return None;
    }
    let mut min_x = usize::MAX;
    let mut max_x = 0_usize;
    let mut min_y = usize::MAX;
    let mut max_y = 0_usize;
    let mut sum_w = 0.0_f64;
    let mut sum_wx = 0.0_f64;
    let mut sum_wy = 0.0_f64;
    for row in 0..bh_usize {
        let row_slice = &mask[row * bw_usize..(row + 1) * bw_usize];
        let y_mid = row as f64 + 0.5;
        for (col, &cov) in row_slice.iter().enumerate() {
            if cov >= 16 {
                min_x = min_x.min(col);
                max_x = max_x.max(col);
                min_y = min_y.min(row);
                max_y = max_y.max(row);
                let w = f64::from(cov);
                sum_w += w;
                sum_wx += w * (col as f64 + 0.5);
                sum_wy += w * y_mid;
            }
        }
    }
    if min_x > max_x || min_y > max_y || sum_w <= 0.0 {
        return None;
    }
    let bbox_cx = (min_x as f32 + max_x as f32 + 1.0) * 0.5;
    let bbox_cy = (min_y as f32 + max_y as f32 + 1.0) * 0.5;
    let mass_cx = (sum_wx / sum_w) as f32;
    let mass_cy = (sum_wy / sum_w) as f32;
    Some((
        mass_cx * 0.72 + bbox_cx * 0.28,
        mass_cy * 0.35 + bbox_cy * 0.65,
    ))
}

#[cfg(target_os = "macos")]
#[inline]
fn div255_u16(x: u16) -> u16 {
    (x + 1 + (x >> 8)) >> 8
}

#[cfg(target_os = "macos")]
fn blit_alpha_mask(
    pm: &mut PixmapMut<'_>,
    mask: &[u8],
    bw: u32,
    bh: u32,
    x0: i32,
    y0: i32,
    color: [u8; 4],
) {
    let pm_w = pm.width() as i32;
    let pm_h = pm.height() as i32;
    let r_start = (-y0).max(0) as usize;
    let r_end = (bh as i32).min(pm_h - y0).max(0) as usize;
    let c_start = (-x0).max(0) as usize;
    let c_end = (bw as i32).min(pm_w - x0).max(0) as usize;
    if r_start >= r_end || c_start >= c_end {
        return;
    }
    let pixels = pm.data_mut();
    let bw_usize = bw as usize;
    let pm_w_usize = pm_w as usize;
    let fg_a = u16::from(color[3]);
    let fg_r = u16::from(color[0]);
    let fg_g = u16::from(color[1]);
    let fg_b = u16::from(color[2]);

    for row in r_start..r_end {
        let dy = (y0 + row as i32) as usize;
        let mask_slice = &mask[row * bw_usize + c_start..row * bw_usize + c_end];
        let dst_start = (dy * pm_w_usize + (x0 + c_start as i32) as usize) * 4;
        let dst_end = dst_start + (c_end - c_start) * 4;
        let dst_slice = &mut pixels[dst_start..dst_end];
        let (dst_chunks, _) = dst_slice.as_chunks_mut::<4>();
        for (&cov, px) in mask_slice.iter().zip(dst_chunks) {
            if cov == 0 {
                continue;
            }
            let sa = if fg_a == 255 {
                u16::from(cov)
            } else {
                div255_u16(u16::from(cov) * fg_a)
            };
            if sa == 0 {
                continue;
            }
            let sr = div255_u16(fg_r * sa);
            let sg = div255_u16(fg_g * sa);
            let sb = div255_u16(fg_b * sa);
            let inv = 255 - sa;
            px[0] = (sr + div255_u16(u16::from(px[0]) * inv)).min(255) as u8;
            px[1] = (sg + div255_u16(u16::from(px[1]) * inv)).min(255) as u8;
            px[2] = (sb + div255_u16(u16::from(px[2]) * inv)).min(255) as u8;
            px[3] = (sa + div255_u16(u16::from(px[3]) * inv)).min(255) as u8;
        }
    }
}

#[cfg(target_os = "macos")]
fn rasterize_complex_line_macos(
    text: &str,
    size_px: f32,
    mono: bool,
    bold: bool,
) -> Option<(u32, u32, Box<[u8]>)> {
    use objc2::AnyThread;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{
        NSBitmapFormat, NSBitmapImageRep, NSCalibratedRGBColorSpace, NSColor, NSFont,
        NSFontAttributeName, NSFontWeightSemibold, NSForegroundColorAttributeName,
        NSGraphicsContext, NSStringDrawing,
    };
    use objc2_core_foundation::CGPoint;
    use objc2_foundation::{NSDictionary, NSString};

    // AppKit `NSStringDrawing` 内部共享布局器状态, 并发工作线程调用须串行化并在独立 autoreleasepool 内及时释放离屏对象
    static APPKIT_TEXT_LOCK: Mutex<()> = Mutex::new(());
    let _appkit_guard = APPKIT_TEXT_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);

    autoreleasepool(|_| {
        let font_pt = f64::from(size_px.max(8.0));
        let font = if mono {
            NSFont::userFixedPitchFontOfSize(font_pt)
                .unwrap_or_else(|| NSFont::monospacedSystemFontOfSize_weight(font_pt, 0.0))
        } else if bold {
            // SAFETY: `NSFontWeightSemibold` 为 AppKit 静态常量.
            NSFont::systemFontOfSize_weight(font_pt, unsafe { NSFontWeightSemibold })
        } else {
            NSFont::systemFontOfSize(font_pt)
        };
        let white = NSColor::whiteColor();
        // SAFETY: `NSFont` 与 `NSColor` 继承自 `AnyObject`, 属性键均为系统静态 `&NSString`.
        let attrs: Retained<NSDictionary<NSString, AnyObject>> = unsafe {
            let font_obj: &AnyObject = (&*font as &objc2::runtime::NSObject).as_ref();
            let color_obj: &AnyObject = (&*white as &objc2::runtime::NSObject).as_ref();
            NSDictionary::from_slices(
                &[NSFontAttributeName, NSForegroundColorAttributeName],
                &[font_obj, color_obj],
            )
        };

        let ns_str = NSString::from_str(text);
        // SAFETY: `sizeWithAttributes` 读取标准 Foundation 字符串与有效字典属性.
        let measured = unsafe { ns_str.sizeWithAttributes(Some(&attrs)) };
        let bw = (measured.width.ceil() as i32).clamp(1, 4096) as u32;
        let bh = (measured.height.ceil() as i32 + 4).clamp(1, 512) as u32;
        let w_isize = bw as isize;
        let h_isize = bh as isize;
        let bpr = w_isize * 4;

        // SAFETY: `planes = null_mut()` 由 Cocoa 分配 `bw * bh * 4` 预乘 RGBA 位图缓冲.
        let rep: Retained<NSBitmapImageRep> = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bitmapFormat_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(),
                std::ptr::null_mut(),
                w_isize,
                h_isize,
                8,
                4,
                true,
                false,
                NSCalibratedRGBColorSpace,
                NSBitmapFormat::empty(),
                bpr,
                32,
            )?
        };
        let ctx = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&ctx));
        // SAFETY: 已在当前线程绑定离屏位图 `NSGraphicsContext`; `drawAtPoint_withAttributes` 严禁自动换行截断单行 CJK/标点.
        unsafe {
            ns_str.drawAtPoint_withAttributes(CGPoint::new(0.0, 2.0), Some(&attrs));
        }
        ctx.flushGraphics();
        NSGraphicsContext::restoreGraphicsState_class();

        let ptr = rep.bitmapData();
        if ptr.is_null() || rep.pixelsWide() < w_isize || rep.pixelsHigh() < h_isize {
            return None;
        }
        let actual_bpr = rep.bytesPerRow();
        if actual_bpr < bpr {
            return None;
        }
        let stride = actual_bpr as usize;
        let total_bytes = stride.checked_mul(bh as usize)?;
        // SAFETY: 上行已校验 `ptr` 非空、`pixelsWide/High` 与 `bytesPerRow` 不小于读取跨度.
        let src = unsafe { std::slice::from_raw_parts(ptr, total_bytes) };
        let mut alpha = Vec::with_capacity((bw as usize) * (bh as usize));
        for row in 0..(bh as usize) {
            let row_slice = &src[row * stride..row * stride + (bw as usize) * 4];
            for px in row_slice.as_chunks::<4>().0 {
                alpha.push(px[3]);
            }
        }
        Some((bw, bh, alpha.into_boxed_slice()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn measures_non_empty_text() {
        TextEngine::preload_for_locale(Locale::ZhCn);
        let engine = TextEngine::global();
        let (w, h) = engine.measure("1920 × 1080", 22.0, true);
        assert!(w > 40.0 && h >= 14.0, "unexpected text box: {w}x{h}");
        let (w_ja, _) = engine.measure("モザイク", 22.0, false);
        assert!(w_ja > 20.0);
    }

    #[test]
    fn all_thirteen_locales_render_non_empty_glyphs() {
        let samples = [
            ("zh-CN", "中文截图测试，。！", Locale::ZhCn),
            ("zh-HK", "香港繁體測試。", Locale::ZhHk),
            ("zh-MO", "澳門繁體測試。", Locale::ZhMo),
            ("en", "Snap English Test", Locale::En),
            ("fr", "Capture d'écran Français", Locale::Fr),
            ("ru", "Снимок экрана тест", Locale::Ru),
            ("ja", "日本語テスト、。", Locale::Ja),
            ("ko-KR", "한국어 스크린샷 테스트", Locale::Ko),
            ("ko-KP", "조선말 화면갈무리 시험", Locale::KoKp),
            ("ar", "اختبار لقطة الشاشة", Locale::Ar),
            ("fa", "آزمایش اسکرین‌شات فارسی", Locale::Fa),
            ("he", "בדיקת צילום מסך", Locale::He),
            ("tr", "Türkçe Ekran Görüntüsü", Locale::Tr),
        ];
        for (tag, sample, locale) in samples {
            TextEngine::preload_for_locale(locale);
            let eng = TextEngine::global();
            let (w, h) = eng.measure(sample, 24.0, false);
            assert!(
                w > 24.0 && h > 12.0,
                "locale {tag} measured too small: {w}x{h}"
            );
            let mut pm = tiny_skia::Pixmap::new(512, 96).expect("pixmap");
            eng.draw(
                &mut pm.as_mut(),
                sample,
                4.0,
                4.0,
                24.0,
                [255, 255, 255, 255],
                false,
            );
            let painted = pm
                .data()
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px[3] > 20)
                .count();
            assert!(
                painted > 40,
                "locale {tag} rendered almost no pixels ({painted})"
            );
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn dynamic_drag_badges_never_evict_static_labels() {
        let mut cache = MacComplexLineCache::new();
        cache.insert(
            "⌘, 设置",
            220,
            false,
            false,
            80,
            24,
            vec![255; 80 * 24].into_boxed_slice(),
        );
        cache.insert(
            "保存",
            220,
            false,
            false,
            48,
            24,
            vec![255; 48 * 24].into_boxed_slice(),
        );
        assert!(!MacComplexLineCache::is_dynamic_metric_label("⌘, 设置"));
        assert!(!MacComplexLineCache::is_dynamic_metric_label("保存"));
        assert!(MacComplexLineCache::is_dynamic_metric_label("1920 × 1080"));
        assert!(MacComplexLineCache::is_dynamic_metric_label("#1E2430"));

        for i in 0..500_u32 {
            let label = format!("{} × {}", 400 + i, 300 + (i % 97));
            cache.insert(
                &label,
                220,
                true,
                false,
                100,
                24,
                vec![128; 100 * 24].into_boxed_slice(),
            );
        }
        assert!(
            cache.get("⌘, 设置", 220, false, false).is_some(),
            "static settings pill label must survive 500 dynamic drag badges"
        );
        assert!(
            cache.get("保存", 220, false, false).is_some(),
            "static toolbar label must survive 500 dynamic drag badges"
        );
        assert!(cache.dynamic_entries.len() <= DYNAMIC_LINE_CACHE_CAP);
        cache.dynamic_entries.clear();
        assert!(cache.dynamic_entries.is_empty());
        assert!(!cache.static_entries.is_empty());
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn font_slot_is_initialized_never_blocks_during_preload_and_runs_once() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

        let slot = Arc::new(FontSlot::new());
        let calls = Arc::new(AtomicUsize::new(0));
        let entered = Arc::new(AtomicBool::new(false));
        let release = Arc::new(AtomicBool::new(false));

        let slot_bg = Arc::clone(&slot);
        let calls_bg = Arc::clone(&calls);
        let entered_bg = Arc::clone(&entered);
        let release_bg = Arc::clone(&release);
        let handle = std::thread::spawn(move || {
            slot_bg.preload(|| {
                calls_bg.fetch_add(1, Ordering::SeqCst);
                entered_bg.store(true, Ordering::Release);
                while !release_bg.load(Ordering::Acquire) {
                    std::thread::yield_now();
                }
                None
            });
        });

        while !entered.load(Ordering::Acquire) {
            std::thread::yield_now();
        }

        // 后台线程正在解析字体期间, `is_initialized()` 通过无锁原子读立即返回 false, 绝不阻塞首帧
        assert!(!slot.is_initialized());

        release.store(true, Ordering::Release);
        handle.join().expect("join preload thread");
        assert!(slot.is_initialized());
        slot.preload(|| {
            calls.fetch_add(1, Ordering::SeqCst);
            None
        });
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
