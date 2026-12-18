#![cfg_attr(target_os = "macos", allow(dead_code, unused_imports))]

use std::num::NonZeroU32;
use std::sync::Arc;

use tiny_skia::{
    Color, FillRule, LineCap, LineJoin, Paint, PathBuilder, Pixmap, PixmapMut, Stroke, Transform,
};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, KeyCode, ModifiersState, NamedKey, PhysicalKey};
use winit::window::{CursorIcon, Window, WindowAttributes, WindowId};

#[cfg(target_os = "macos")]
use winit::platform::macos::ActivationPolicy;
#[cfg(target_os = "macos")]
use winit::platform::macos::EventLoopBuilderExtMacOS;

use crate::config::{
    BUILTIN_ARROW, BUILTIN_HIGHLIGHT, BUILTIN_LOUPE, BUILTIN_MOSAIC, BUILTIN_OCR, BUILTIN_OPTIMIZE,
    BUILTIN_PIN, BUILTIN_SCROLL, ExternalPluginManifest, SnapConfig, load_config, save_config,
    scan_external_plugins,
};
use crate::export::OutputFormat;
use crate::i18n::{
    LangPref, Locale, UiStrings, V3UiStrings, V4UiStrings, V6UiStrings, resolve_locale,
};
use crate::lock::{SettingsInstanceLock, SettingsLockOutcome};
use crate::plugin::optimize::LosslessLevel;
use crate::text::TextEngine;

const WIN_W_PT: f64 = 680.0;
const WIN_H_PT: f64 = 572.0;
const SIDEBAR_W_PT: f32 = 196.0;
const LANG_VISIBLE_ROWS: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    General,
    Presets,
    Language,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SettingsHit {
    SelectTab(SettingsTab),
    ToggleLangSystem,
    LangLocale(Locale),
    OutputFormat(OutputFormat),
    ToggleRetinaDownscale,
    Lossless(LosslessLevel),
    PresetTab(String),
    TogglePlugin(String),
    ToggleHoverHint,
}

#[derive(Debug, Clone, Copy)]
struct LogicalBox {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl LogicalBox {
    fn contains(self, px: f32, py: f32) -> bool {
        px >= self.x && px <= self.x + self.w && py >= self.y && py <= self.y + self.h
    }
}

struct HigCopy {
    tab_general: &'static str,
    tab_presets: &'static str,
    tab_language: &'static str,
    subtitle_zero_res: &'static str,
    sec_output: &'static str,
    format_desc: &'static str,
    retina_desc: &'static str,
    png_desc: &'static str,
    save_dir_title: &'static str,
    save_dir_desc: &'static str,
    sec_interaction: &'static str,
    hint_desc: &'static str,
    shortcuts_title: &'static str,
    shortcuts_desc: &'static str,
    sec_arch: &'static str,
    arch_title: &'static str,
    arch_desc: &'static str,
    arch_pill: &'static str,
    footer_instant: &'static str,
    presets_desc: &'static str,
    desc_arrow: &'static str,
    desc_mosaic: &'static str,
    desc_highlight: &'static str,
    desc_loupe: &'static str,
    desc_pin: &'static str,
    desc_ocr: &'static str,
    desc_scroll: &'static str,
    desc_optimize: &'static str,
    ext_dir_ready: &'static str,
    sec_system_default: &'static str,
    current_label: &'static str,
}

impl HigCopy {
    fn for_locale(locale: Locale, ui: &UiStrings) -> Self {
        match locale {
            Locale::ZhCn => Self {
                tab_general: "通用",
                tab_presets: "预设与插件",
                tab_language: "语言",
                subtitle_zero_res: "零常驻 · 0% 待机",
                sec_output: "图像输出",
                format_desc: "三种格式均采用 100% 像素级无损优化",
                retina_desc: "将高分屏 2x 图在导出时自动缩回 1x 逻辑尺寸",
                png_desc: "均衡: 极速无损 · 极限: 多引擎择优",
                save_dir_title: "默认保存位置",
                save_dir_desc: "Enter 复制剪贴板 · Shift+Enter 保存原图 (短 ID)",
                sec_interaction: "交互与快捷键",
                hint_desc: "极简预设默认隐藏, 随时按 Command+, 打开偏好设置",
                shortcuts_title: "辅助快捷键",
                shortcuts_desc: "Tab 窗口/元素 · W/A/S/D 微调 · Ctrl/Cmd+A 全屏 · R 重选",
                sec_arch: "运行架构",
                arch_title: "即时进程生命周期",
                arch_desc: "按需唤起并完成操作, 无任何后台常驻守护进程",
                arch_pill: "零常驻",
                footer_instant: "所有偏好设置均实时生效, 关闭此窗口即完全退出进程.",
                presets_desc: "为不同快捷键单独启用所需插件, 未勾选插件零内存加载",
                desc_arrow: "贴纸风格矢量箭头, 支持 S/M/L 与滚轮无级粗细",
                desc_mosaic: "框选与自由画笔马赛克打码, 实时像素块采样",
                desc_highlight: "聚光高亮选定区域, 其余画面柔和压暗突出重点",
                desc_loupe: "独立局域放大镜, 自由摆放并随滚轮调节倍率",
                desc_pin: "以真实形状生成置顶贴图浮窗, 滚轮缩放与调透明",
                desc_ocr: "100% 本地离线文字识别并复制, 严禁联网 (O)",
                desc_scroll: "手动或自动滚动长图无缝拼接 (L)",
                desc_optimize: "PNG/AVIF/WebP 数学 100% 像素级无损压缩保存 (Shift+S)",
                ext_dir_ready: "外部扩展目录 ~/.config/snap/plugins/ 已就绪",
                sec_system_default: "系统默认",
                current_label: "当前生效",
            },
            Locale::ZhHk | Locale::ZhMo => Self {
                tab_general: "一般",
                tab_presets: "預設與外掛",
                tab_language: "語言",
                subtitle_zero_res: "零常駐 · 0% 待命",
                sec_output: "影像輸出",
                format_desc: "三種格式皆採用 100% 像素級無損最佳化",
                retina_desc: "將高分螢幕 2x 圖匯出時自動縮回 1x 邏輯尺寸",
                png_desc: "均衡: 極速無損 · 極限: 全策略多引擎擇優",
                save_dir_title: "預設儲存位置",
                save_dir_desc: "Enter 複製剪貼簿 · Shift+Enter 儲存原圖 (短 ID)",
                sec_interaction: "互動與快捷鍵",
                hint_desc: "極簡預設預設隱藏, 隨時按 Command+, 開啟偏好設定",
                shortcuts_title: "輔助快捷鍵",
                shortcuts_desc: "Tab 視窗/元素 · W/A/S/D 微調 · Ctrl/Cmd+A 全螢幕 · R 重選",
                sec_arch: "執行架構",
                arch_title: "即時程序生命週期",
                arch_desc: "按需喚起並完成操作, 無任何背景常駐行程",
                arch_pill: "零常駐",
                footer_instant: "所有偏好設定皆即時生效, 關閉視窗即完全結束程序.",
                presets_desc: "為不同快捷鍵單獨啟用所需外掛, 未勾選外掛零載入",
                desc_arrow: "貼紙風格向量箭頭, 支援 S/M/L 與滾輪無段粗細",
                desc_mosaic: "框選與畫筆馬賽克遮蔽, 即時像素塊採樣",
                desc_highlight: "聚光高亮選定區域, 其餘畫面柔和調暗突顯重點",
                desc_loupe: "獨立局域放大鏡, 自由擺放並隨滾輪調整倍率",
                desc_pin: "依真實形狀生成釘選浮窗, 滾輪縮放與透明",
                desc_ocr: "100% 本機離線文字辨識並複製, 嚴禁聯網 (O)",
                desc_scroll: "手動或自動捲動長圖無縫拼接 (L)",
                desc_optimize: "PNG/AVIF/WebP 數學 100% 像素級無損壓縮儲存 (Shift+S)",
                ext_dir_ready: "外部擴充目錄 ~/.config/snap/plugins/ 已就緒",
                sec_system_default: "系統預設",
                current_label: "目前使用",
            },
            Locale::Ja => Self {
                tab_general: "一般",
                tab_presets: "プリセット",
                tab_language: ui.settings_lang_label,
                subtitle_zero_res: "非常駐 · 0% 待機",
                sec_output: "画像出力",
                format_desc: "PNG / AVIF / WebP すべてピクセル単位で可逆最適化",
                retina_desc: "Retina 2x 画像を書き出し時に 1x 論理サイズへ縮小",
                png_desc: "バランス: 高速ロスレス · 最大: 最適戦略を選択",
                save_dir_title: "保存先フォルダ",
                save_dir_desc: "Enter コピー · Shift+Enter 保存 (短縮 ID)",
                sec_interaction: "操作とショートカット",
                hint_desc: "最小プリセットでは非表示、Command+, で設定を開きます",
                shortcuts_title: "補助ショートカット",
                shortcuts_desc: "Tab ウィンドウ/要素 · WASD 微調整 · Cmd+A 全画面 · R 再選択",
                sec_arch: "アーキテクチャ",
                arch_title: "オンデマンド実行",
                arch_desc: "バックグラウンド常駐なし、ウィンドウを閉じると終了",
                arch_pill: "非常駐",
                footer_instant: "変更は即座に保存され、ウィンドウを閉じると終了します。",
                presets_desc: "起動キーごとに有効化するプラグインを個別に設定",
                desc_arrow: "ステッカー風ベクター矢印、S/M/L およびホイール調節",
                desc_mosaic: "矩形・ブラシ両対応のピクセルモザイクマスク",
                desc_highlight: "選択領域をスポットライト強調し周囲を暗く表示",
                desc_loupe: "自由配置・ホイール倍率調整可能な拡大ルーペ",
                desc_pin: "デスクトップ最前面に半透明でピン留め表示",
                desc_ocr: "ローカル完全オフライン OCR 文字抽出 (O)",
                desc_scroll: "スクロール長尺キャプチャ自動結合 (L)",
                desc_optimize: "PNG/AVIF/WebP ピクセル単位可逆圧縮保存 (Shift+S)",
                ext_dir_ready: "拡張フォルダ ~/.config/snap/plugins/ 待機中",
                sec_system_default: "システム設定",
                current_label: "現在の言語",
            },
            Locale::Ko | Locale::KoKp => Self {
                tab_general: "일반",
                tab_presets: "프리셋 및 플러그인",
                tab_language: ui.settings_lang_label,
                subtitle_zero_res: "비상주 · 0% 유휴",
                sec_output: "이미지 출력",
                format_desc: "PNG / AVIF / WebP 모두 픽셀 단위 무손실 최적화",
                retina_desc: "Retina 2x 캡처를 내보낼 때 1x 논리 크기로 자동 축소",
                png_desc: "균형: 고속 무손실 · 최대: 다중 전략 최적 크기",
                save_dir_title: "기본 저장 위치",
                save_dir_desc: "Enter 복사 · Shift+Enter 파일 저장 (짧은 ID)",
                sec_interaction: "상호작용 및 단축키",
                hint_desc: "최소 프리셋에서 숨김, 언제든 Command+, 로 열기",
                shortcuts_title: "보조 단축키",
                shortcuts_desc: "Tab 창/요소 · WASD 미세조정 · Cmd+A 전체 · R 재선택",
                sec_arch: "아키텍처",
                arch_title: "온디맨드 수명 주기",
                arch_desc: "백그라운드 데몬 없이 즉시 실행 후 종료",
                arch_pill: "비상주",
                footer_instant: "모든 설정은 즉시 반영되며 창을 닫으면 완전히 종료됩니다.",
                presets_desc: "단축키 프리셋별로 필요한 플러그인만 선택 활성화",
                desc_arrow: "스티커 스타일 벡터 화살표, S/M/L 및 휠 크기 조절",
                desc_mosaic: "사각 및 브러시 모자이크 가림막",
                desc_highlight: "선택 영역만 밝게 유지하고 주변을 어둡게 강조",
                desc_loupe: "자유 이동 및 휠 확대 지원 돋보기",
                desc_pin: "캡처를 항상 위 플로팅 창으로 고정",
                desc_ocr: "오프라인 로컬 OCR 텍스트 추출 (O)",
                desc_scroll: "긴 화면 스크롤 자동 이어붙이기 (L)",
                desc_optimize: "PNG/AVIF/WebP 픽셀 단위 무손실 압축 저장 (Shift+S)",
                ext_dir_ready: "외부 플러그인 디렉터리 ~/.config/snap/plugins/ 준비됨",
                sec_system_default: "시스템 기본값",
                current_label: "현재 언어",
            },
            _ => Self {
                tab_general: if locale == Locale::Fr {
                    "Général"
                } else if locale == Locale::Ru {
                    "Основные"
                } else {
                    "General"
                },
                tab_presets: if locale == Locale::Fr {
                    "Préréglages"
                } else if locale == Locale::Ru {
                    "Плагины"
                } else {
                    "Presets & Plugins"
                },
                tab_language: ui.settings_lang_label,
                subtitle_zero_res: ui.settings_nonresident_badge,
                sec_output: "OUTPUT",
                format_desc: "Bit-exact lossless optimization across PNG, AVIF & WebP",
                retina_desc: "Scale Retina 2x screenshots down to 1x on export",
                png_desc: "Balanced: fast · Max: multi-engine best",
                save_dir_title: "Default Save Folder",
                save_dir_desc: "Enter copy · Shift+Enter save PNG (short ID)",
                sec_interaction: "INTERACTION & SHORTCUTS",
                hint_desc: "Hidden in minimal preset; press ⌘, anytime",
                shortcuts_title: "Quick Capture Keys",
                shortcuts_desc: "Tab element · WASD 1px · Cmd+A · R history",
                sec_arch: "LIFECYCLE",
                arch_title: "On-Demand Execution",
                arch_desc: "No background agent or tray process; exits on close",
                arch_pill: "0% Idle",
                footer_instant: "Changes apply immediately. Closing this window exits completely.",
                presets_desc: ui.settings_shortcuts_note,
                desc_arrow: "Sticker-style vector arrow with S/M/L and wheel sizing",
                desc_mosaic: "Rectangle and freehand brush mosaic redaction",
                desc_highlight: "Spotlight selection while smoothly dimming surroundings",
                desc_loupe: "Draggable local magnifier with scroll wheel zoom",
                desc_pin: "Pin capture as a floating always-on-top reference window",
                desc_ocr: "100% local offline text extract, zero network (O)",
                desc_scroll: "Manual/auto scrolling long screenshot stitcher (L)",
                desc_optimize: "Bit-exact lossless compression save for PNG/AVIF/WebP (Shift+S)",
                ext_dir_ready: "External plugins folder ~/.config/snap/plugins/ ready",
                sec_system_default: "SYSTEM DEFAULT",
                current_label: "Active",
            },
        }
    }
}

struct HigPalette {
    sidebar_bg: [u8; 4],
    content_bg: [u8; 4],
    divider_vert: [u8; 4],
    card_bg: [u8; 4],
    card_rim: [u8; 4],
    row_divider: [u8; 4],
    row_hover: [u8; 4],
    seg_track: [u8; 4],
    seg_thumb: [u8; 4],
    seg_sep: [u8; 4],
    accent: [u8; 4],
    switch_off: [u8; 4],
    pill_green_bg: [u8; 4],
    pill_green_fg: [u8; 4],
    badge_bg: [u8; 4],
    text_primary: [u8; 4],
    text_secondary: [u8; 4],
    text_muted: [u8; 4],
}

impl HigPalette {
    const fn dark() -> Self {
        Self {
            sidebar_bg: [34, 34, 38, 255],
            content_bg: [28, 28, 30, 255],
            divider_vert: [0, 0, 0, 140],
            card_bg: [40, 40, 44, 255],
            card_rim: [255, 255, 255, 18],
            row_divider: [255, 255, 255, 16],
            row_hover: [255, 255, 255, 14],
            seg_track: [24, 24, 27, 255],
            seg_thumb: [88, 88, 96, 255],
            seg_sep: [255, 255, 255, 24],
            accent: [10, 132, 255, 255],
            switch_off: [68, 68, 74, 255],
            pill_green_bg: [48, 209, 88, 32],
            pill_green_fg: [56, 214, 102, 255],
            badge_bg: [56, 56, 62, 255],
            text_primary: [245, 245, 247, 255],
            text_secondary: [152, 152, 157, 255],
            text_muted: [118, 118, 124, 255],
        }
    }
}

struct SettingsViewModel<'a> {
    cfg: &'a SnapConfig,
    external_plugins: &'a [ExternalPluginManifest],
    locale: Locale,
    active_tab: SettingsTab,
    selected_preset: &'a str,
    lang_scroll_row: usize,
    hovered: Option<&'a SettingsHit>,
}

struct SettingsApp {
    cfg: SnapConfig,
    external_plugins: Vec<ExternalPluginManifest>,
    active_locale: Locale,
    active_tab: SettingsTab,
    selected_preset: String,
    lang_scroll_row: usize,
    window: Option<Arc<Window>>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    surface_size: (u32, u32),
    hits: Vec<(LogicalBox, SettingsHit)>,
    hovered: Option<SettingsHit>,
    cursor_pt: Option<(f32, f32)>,
    modifiers: ModifiersState,
    revealed: bool,
}

impl SettingsApp {
    fn max_lang_scroll_row() -> usize {
        Locale::ALL.len().saturating_sub(LANG_VISIBLE_ROWS)
    }

    fn effective_locale(&self) -> Locale {
        match self.cfg.lang {
            LangPref::Fixed(loc) => loc,
            LangPref::System => crate::i18n::detect_system_locale(),
        }
    }

    fn persist_and_redraw(&mut self) {
        let _ = save_config(&self.cfg);
        self.active_locale = self.effective_locale();
        TextEngine::preload_for_locale(self.active_locale);
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    fn apply_hit(&mut self, hit: SettingsHit) {
        match hit {
            SettingsHit::SelectTab(tab) => {
                self.active_tab = tab;
                self.hovered = None;
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            SettingsHit::ToggleLangSystem => {
                self.cfg.lang = match self.cfg.lang {
                    LangPref::System => LangPref::Fixed(self.effective_locale()),
                    LangPref::Fixed(_) => LangPref::System,
                };
                self.persist_and_redraw();
            }
            SettingsHit::LangLocale(loc) => {
                self.cfg.lang = LangPref::Fixed(loc);
                self.persist_and_redraw();
            }
            SettingsHit::OutputFormat(fmt) => {
                self.cfg.output_format = fmt;
                self.persist_and_redraw();
            }
            SettingsHit::ToggleRetinaDownscale => {
                self.cfg.downscale_retina_2x = !self.cfg.downscale_retina_2x;
                self.persist_and_redraw();
            }
            SettingsHit::Lossless(level) => {
                self.cfg.lossless_png = level;
                self.persist_and_redraw();
            }
            SettingsHit::PresetTab(name) => {
                self.selected_preset = name;
                if let Some(w) = &self.window {
                    w.request_redraw();
                }
            }
            SettingsHit::TogglePlugin(id) => {
                if let Some(preset) = self.cfg.presets.get_mut(&self.selected_preset) {
                    if let Some(pos) = preset.plugins.iter().position(|p| p == &id) {
                        preset.plugins.remove(pos);
                    } else {
                        preset.plugins.push(id);
                    }
                    self.persist_and_redraw();
                }
            }
            SettingsHit::ToggleHoverHint => {
                self.cfg.show_hover_settings_hint = !self.cfg.show_hover_settings_hint;
                self.persist_and_redraw();
            }
        }
    }

    fn redraw(&mut self) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let phys = window.inner_size();
        let w = phys.width.max(1);
        let h = phys.height.max(1);
        let s = window.scale_factor().clamp(1.0, 3.0) as f32;

        let Some(surface) = self.surface.as_mut() else {
            return;
        };
        if self.surface_size != (w, h) {
            let (Some(nw), Some(nh)) = (NonZeroU32::new(w), NonZeroU32::new(h)) else {
                return;
            };
            if surface.resize(nw, nh).is_err() {
                return;
            }
            self.surface_size = (w, h);
        }
        let Ok(mut buf) = surface.buffer_mut() else {
            return;
        };

        let vm = SettingsViewModel {
            cfg: &self.cfg,
            external_plugins: &self.external_plugins,
            locale: self.active_locale,
            active_tab: self.active_tab,
            selected_preset: &self.selected_preset,
            lang_scroll_row: self.lang_scroll_row,
            hovered: self.hovered.as_ref(),
        };
        let Some((pm, hits)) = render_settings_frame(&vm, w, h, s) else {
            return;
        };
        self.hits = hits;

        let data = pm.data();
        for (dst, src) in buf.iter_mut().zip(data.as_chunks::<4>().0) {
            *dst = (u32::from(src[0]) << 16) | (u32::from(src[1]) << 8) | u32::from(src[2]);
        }
        let _ = buf.present();
    }
}

fn render_settings_frame(
    vm: &SettingsViewModel<'_>,
    w_px: u32,
    h_px: u32,
    s: f32,
) -> Option<(Pixmap, Vec<(LogicalBox, SettingsHit)>)> {
    let mut pm = Pixmap::new(w_px, h_px)?;
    let pal = HigPalette::dark();
    pm.fill(Color::from_rgba8(
        pal.content_bg[0],
        pal.content_bg[1],
        pal.content_bg[2],
        255,
    ));
    let mut pmut = pm.as_mut();
    let mut hits = Vec::with_capacity(24);
    let ui = UiStrings::for_locale(vm.locale);
    let copy = HigCopy::for_locale(vm.locale, &ui);
    let content_w = (WIN_W_PT as f32) - SIDEBAR_W_PT;

    draw_sidebar(&mut pmut, vm, &copy, &pal, s, &mut hits);

    // 垂直分栏分割线 (1px 深色 + 1px 微亮内缘, macOS SplitView 质感)
    fill_rect(
        &mut pmut,
        (SIDEBAR_W_PT - 0.5) * s,
        0.0,
        1.0 * s,
        (WIN_H_PT as f32) * s,
        pal.divider_vert,
    );
    fill_rect(
        &mut pmut,
        (SIDEBAR_W_PT + 0.5) * s,
        0.0,
        1.0,
        (WIN_H_PT as f32) * s,
        pal.card_rim,
    );

    // 右侧内容区标题栏 (56pt 高, 与左侧分栏横线等高对齐)
    let page_title = match vm.active_tab {
        SettingsTab::General => copy.tab_general,
        SettingsTab::Presets => copy.tab_presets,
        SettingsTab::Language => copy.tab_language,
    };
    TextEngine::global().draw(
        &mut pmut,
        page_title,
        (SIDEBAR_W_PT + 22.0) * s,
        19.0 * s,
        16.0 * s,
        pal.text_primary,
        false,
    );
    fill_rect(
        &mut pmut,
        SIDEBAR_W_PT * s,
        56.0 * s,
        content_w * s,
        1.0,
        pal.row_divider,
    );

    match vm.active_tab {
        SettingsTab::General => draw_general_tab(&mut pmut, vm, &ui, &copy, &pal, s, &mut hits),
        SettingsTab::Presets => draw_presets_tab(&mut pmut, vm, &ui, &copy, &pal, s, &mut hits),
        SettingsTab::Language => draw_language_tab(&mut pmut, vm, &ui, &copy, &pal, s, &mut hits),
    }

    Some((pm, hits))
}

fn draw_sidebar(
    pm: &mut PixmapMut<'_>,
    vm: &SettingsViewModel<'_>,
    copy: &HigCopy,
    pal: &HigPalette,
    s: f32,
    hits: &mut Vec<(LogicalBox, SettingsHit)>,
) {
    fill_rect(
        pm,
        0.0,
        0.0,
        SIDEBAR_W_PT * s,
        (WIN_H_PT as f32) * s,
        pal.sidebar_bg,
    );

    // App 头部名片 (macOS 系统设置顶部样式)
    draw_app_badge(pm, 16.0, 14.0, s, pal.accent);
    TextEngine::global().draw(
        pm,
        "snap",
        54.0 * s,
        13.0 * s,
        13.5 * s,
        pal.text_primary,
        false,
    );
    TextEngine::global().draw(
        pm,
        copy.subtitle_zero_res,
        54.0 * s,
        30.0 * s,
        10.0 * s,
        pal.text_secondary,
        false,
    );

    fill_rect(
        pm,
        14.0 * s,
        56.0 * s,
        (SIDEBAR_W_PT - 28.0) * s,
        1.0,
        pal.row_divider,
    );

    let tabs = [
        (SettingsTab::General, copy.tab_general),
        (SettingsTab::Presets, copy.tab_presets),
        (SettingsTab::Language, copy.tab_language),
    ];
    for (idx, (tab, label)) in tabs.into_iter().enumerate() {
        let row_box = LogicalBox {
            x: 10.0,
            y: 68.0 + (idx as f32) * 38.0,
            w: SIDEBAR_W_PT - 20.0,
            h: 32.0,
        };
        let hit = SettingsHit::SelectTab(tab);
        let selected = vm.active_tab == tab;
        let hovered = vm.hovered == Some(&hit);

        if selected {
            fill_rrect(
                pm,
                row_box.x * s,
                row_box.y * s,
                row_box.w * s,
                row_box.h * s,
                7.0 * s,
                pal.accent,
            );
        } else if hovered {
            fill_rrect(
                pm,
                row_box.x * s,
                row_box.y * s,
                row_box.w * s,
                row_box.h * s,
                7.0 * s,
                pal.row_hover,
            );
        }

        draw_sidebar_icon(pm, row_box.x + 8.0, row_box.y + 5.0, s, tab, selected);
        let fg = if selected {
            [255, 255, 255, 255]
        } else {
            pal.text_primary
        };
        TextEngine::global().draw(
            pm,
            label,
            (row_box.x + 38.0) * s,
            (row_box.y + 9.0) * s,
            12.5 * s,
            fg,
            false,
        );
        hits.push((row_box, hit));
    }

    // 侧边栏底部配置路径注脚
    TextEngine::global().draw(
        pm,
        "~/.config/snap/config.json",
        14.0 * s,
        ((WIN_H_PT as f32) - 24.0) * s,
        9.5 * s,
        pal.text_muted,
        true,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_general_tab(
    pm: &mut PixmapMut<'_>,
    vm: &SettingsViewModel<'_>,
    ui: &UiStrings,
    copy: &HigCopy,
    pal: &HigPalette,
    s: f32,
    hits: &mut Vec<(LogicalBox, SettingsHit)>,
) {
    let x0 = SIDEBAR_W_PT + 22.0;
    let w = (WIN_W_PT as f32) - x0 - 22.0;

    // Group 1: Output
    draw_section_header(pm, copy.sec_output, x0 + 6.0, 68.0, s, pal);
    let card1 = LogicalBox {
        x: x0,
        y: 86.0,
        w,
        h: 212.0,
    };
    draw_grouped_card(pm, card1, &[53.0, 106.0, 159.0], s, pal);

    // Row 0: Output Format (PNG | AVIF | WebP)
    draw_row_labels(
        pm,
        ui.settings_format_label,
        copy.format_desc,
        card1.x + 14.0,
        card1.y + 9.0,
        s,
        pal,
    );
    let fmt_labels = ["PNG", "AVIF", "WebP"];
    let fmt_hits = [
        SettingsHit::OutputFormat(OutputFormat::Png),
        SettingsHit::OutputFormat(OutputFormat::Avif),
        SettingsHit::OutputFormat(OutputFormat::Webp),
    ];
    let fmt_idx = match vm.cfg.output_format {
        OutputFormat::Png => 0,
        OutputFormat::Avif => 1,
        OutputFormat::Webp => 2,
    };
    let fmt_w = measure_segmented_width(&fmt_labels, s, 186.0, 224.0);
    let fmt_box = LogicalBox {
        x: card1.x + card1.w - 14.0 - fmt_w,
        y: card1.y + 13.0,
        w: fmt_w,
        h: 26.0,
    };
    draw_hig_segmented(
        pm,
        fmt_box,
        s,
        pal,
        &fmt_labels,
        &fmt_hits,
        fmt_idx,
        vm.hovered,
        hits,
    );

    // Row 1: Retina 2x -> 1x
    draw_row_labels(
        pm,
        ui.settings_retina_label,
        copy.retina_desc,
        card1.x + 14.0,
        card1.y + 53.0 + 9.0,
        s,
        pal,
    );
    let ret_box = LogicalBox {
        x: card1.x + card1.w - 14.0 - 38.0,
        y: card1.y + 53.0 + 15.0,
        w: 38.0,
        h: 22.0,
    };
    draw_hig_switch(
        pm,
        ret_box,
        s,
        pal,
        vm.cfg.downscale_retina_2x,
        vm.hovered == Some(&SettingsHit::ToggleRetinaDownscale),
    );
    hits.push((ret_box, SettingsHit::ToggleRetinaDownscale));

    // Row 2: Lossless compression
    draw_row_labels(
        pm,
        ui.settings_png_label,
        copy.png_desc,
        card1.x + 14.0,
        card1.y + 106.0 + 9.0,
        s,
        pal,
    );
    let levels = [
        (LosslessLevel::Balanced, ui.png_balanced),
        (LosslessLevel::Max, ui.png_max),
        (LosslessLevel::Off, ui.png_off),
    ];
    let seg_labels = [levels[0].1, levels[1].1, levels[2].1];
    let seg_hits = [
        SettingsHit::Lossless(LosslessLevel::Balanced),
        SettingsHit::Lossless(LosslessLevel::Max),
        SettingsHit::Lossless(LosslessLevel::Off),
    ];
    let sel_lvl_idx = match vm.cfg.lossless_png {
        LosslessLevel::Balanced => 0,
        LosslessLevel::Max => 1,
        LosslessLevel::Off => 2,
    };
    let seg_w = measure_segmented_width(&seg_labels, s, 198.0, 234.0);
    let seg_box = LogicalBox {
        x: card1.x + card1.w - 14.0 - seg_w,
        y: card1.y + 106.0 + 13.0,
        w: seg_w,
        h: 26.0,
    };
    draw_hig_segmented(
        pm,
        seg_box,
        s,
        pal,
        &seg_labels,
        &seg_hits,
        sel_lvl_idx,
        vm.hovered,
        hits,
    );

    // Row 3: Save dir
    draw_row_labels(
        pm,
        copy.save_dir_title,
        copy.save_dir_desc,
        card1.x + 14.0,
        card1.y + 159.0 + 9.0,
        s,
        pal,
    );
    draw_badge_pill(
        pm,
        "~/Pictures",
        card1.x + card1.w - 14.0 - 78.0,
        card1.y + 159.0 + 15.0,
        78.0,
        22.0,
        s,
        pal.badge_bg,
        pal.text_primary,
        true,
    );

    // Group 2: Interaction & Shortcuts
    draw_section_header(pm, copy.sec_interaction, x0 + 6.0, 314.0, s, pal);
    let card2 = LogicalBox {
        x: x0,
        y: 332.0,
        w,
        h: 104.0,
    };
    draw_grouped_card(pm, card2, &[54.0], s, pal);

    draw_row_labels(
        pm,
        ui.settings_hint_label,
        copy.hint_desc,
        card2.x + 14.0,
        card2.y + 10.0,
        s,
        pal,
    );
    let sw_box = LogicalBox {
        x: card2.x + card2.w - 14.0 - 38.0,
        y: card2.y + 16.0,
        w: 38.0,
        h: 22.0,
    };
    draw_hig_switch(
        pm,
        sw_box,
        s,
        pal,
        vm.cfg.show_hover_settings_hint,
        vm.hovered == Some(&SettingsHit::ToggleHoverHint),
    );
    hits.push((sw_box, SettingsHit::ToggleHoverHint));

    draw_row_labels(
        pm,
        copy.shortcuts_title,
        copy.shortcuts_desc,
        card2.x + 14.0,
        card2.y + 54.0 + 9.0,
        s,
        pal,
    );
    let settings_chip = format!("⌘, {}", ui.settings);
    let (scw, _) = TextEngine::global().measure(&settings_chip, 10.5 * s, false);
    let chip_w = (scw / s + 14.0).clamp(48.0, 96.0);
    draw_badge_pill(
        pm,
        "?",
        card2.x + card2.w - 14.0 - chip_w - 6.0 - 24.0,
        card2.y + 54.0 + 14.0,
        24.0,
        22.0,
        s,
        pal.badge_bg,
        pal.text_primary,
        true,
    );
    draw_badge_pill(
        pm,
        &settings_chip,
        card2.x + card2.w - 14.0 - chip_w,
        card2.y + 54.0 + 14.0,
        chip_w,
        22.0,
        s,
        pal.badge_bg,
        pal.text_primary,
        false,
    );

    // Group 3: Architecture / Zero-resident Lifecycle
    draw_section_header(pm, copy.sec_arch, x0 + 6.0, 452.0, s, pal);
    let card3 = LogicalBox {
        x: x0,
        y: 470.0,
        w,
        h: 52.0,
    };
    draw_grouped_card(pm, card3, &[], s, pal);
    draw_row_labels(
        pm,
        copy.arch_title,
        copy.arch_desc,
        card3.x + 14.0,
        card3.y + 9.0,
        s,
        pal,
    );
    let (pw, _) = TextEngine::global().measure(copy.arch_pill, 10.5 * s, false);
    let pill_w = (pw / s + 18.0).clamp(58.0, 110.0);
    draw_badge_pill(
        pm,
        copy.arch_pill,
        card3.x + card3.w - 14.0 - pill_w,
        card3.y + 15.0,
        pill_w,
        22.0,
        s,
        pal.pill_green_bg,
        pal.pill_green_fg,
        false,
    );

    TextEngine::global().draw(
        pm,
        copy.footer_instant,
        (x0 + 6.0) * s,
        536.0 * s,
        10.5 * s,
        pal.text_muted,
        false,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_presets_tab(
    pm: &mut PixmapMut<'_>,
    vm: &SettingsViewModel<'_>,
    ui: &UiStrings,
    copy: &HigCopy,
    pal: &HigPalette,
    s: f32,
    hits: &mut Vec<(LogicalBox, SettingsHit)>,
) {
    let x0 = SIDEBAR_W_PT + 22.0;
    let w = (WIN_W_PT as f32) - x0 - 22.0;

    let lbl_min = format!("{} (⇧⌘6)", ui.preset_minimal);
    let lbl_mos = format!("{} (⇧⌘7)", ui.preset_mosaic);
    let lbl_full = format!("{} (⇧⌘8)", ui.preset_full);
    let preset_labels = [lbl_min.as_str(), lbl_mos.as_str(), lbl_full.as_str()];
    let preset_hits = [
        SettingsHit::PresetTab("minimal".to_string()),
        SettingsHit::PresetTab("mosaic".to_string()),
        SettingsHit::PresetTab("full".to_string()),
    ];
    let sel_idx = match vm.selected_preset {
        "mosaic" => 1,
        "full" => 2,
        _ => 0,
    };
    draw_section_header(pm, ui.settings_preset_label, x0 + 6.0, 68.0, s, pal);
    let seg_box = LogicalBox {
        x: x0,
        y: 86.0,
        w,
        h: 28.0,
    };
    draw_hig_segmented(
        pm,
        seg_box,
        s,
        pal,
        &preset_labels,
        &preset_hits,
        sel_idx,
        vm.hovered,
        hits,
    );
    let note_txt = if copy.presets_desc == ui.settings_shortcuts_note {
        ui.settings_shortcuts_note.to_string()
    } else {
        format!("{} · {}", ui.settings_shortcuts_note, copy.presets_desc)
    };
    TextEngine::global().draw(
        pm,
        &note_txt,
        (x0 + 6.0) * s,
        122.0 * s,
        10.5 * s,
        pal.text_secondary,
        false,
    );

    draw_section_header(pm, ui.settings_plugins_label, x0 + 6.0, 148.0, s, pal);

    let enabled_list = vm
        .cfg
        .presets
        .get(vm.selected_preset)
        .map(|p| p.plugins.as_slice())
        .unwrap_or(&[]);
    let v3ui = V3UiStrings::for_locale(vm.locale);
    let v4ui = V4UiStrings::for_locale(vm.locale);
    let v6ui = V6UiStrings::for_locale(vm.locale);

    let mut rows: Vec<(String, String, &str)> = vec![
        (
            BUILTIN_ARROW.to_string(),
            ui.arrow.to_string(),
            copy.desc_arrow,
        ),
        (
            BUILTIN_MOSAIC.to_string(),
            ui.mosaic.to_string(),
            copy.desc_mosaic,
        ),
        (
            BUILTIN_HIGHLIGHT.to_string(),
            v3ui.highlight.to_string(),
            copy.desc_highlight,
        ),
        (
            BUILTIN_LOUPE.to_string(),
            ui.loupe.to_string(),
            copy.desc_loupe,
        ),
        (BUILTIN_PIN.to_string(), ui.pin.to_string(), copy.desc_pin),
        (
            BUILTIN_OCR.to_string(),
            v4ui.ocr_label.to_string(),
            copy.desc_ocr,
        ),
        (
            BUILTIN_SCROLL.to_string(),
            v4ui.scroll_label.to_string(),
            copy.desc_scroll,
        ),
        (
            BUILTIN_OPTIMIZE.to_string(),
            v6ui.optimize_label.to_string(),
            copy.desc_optimize,
        ),
    ];
    for ext in vm.external_plugins.iter().take(1) {
        rows.push((
            ext.id.clone(),
            ext.localized_name(vm.locale).to_string(),
            ext.command.as_str(),
        ));
    }

    let row_h = if rows.len() > 5 { 39.0_f32 } else { 43.0_f32 };
    let card_h = (rows.len() as f32) * row_h;
    let card = LogicalBox {
        x: x0,
        y: 166.0,
        w,
        h: card_h,
    };
    let mut div_ys = Vec::with_capacity(rows.len().saturating_sub(1));
    for i in 1..rows.len() {
        div_ys.push((i as f32) * row_h);
    }
    draw_grouped_card(pm, card, &div_ys, s, pal);

    for (idx, (id, name, desc)) in rows.into_iter().enumerate() {
        let ry = card.y + (idx as f32) * row_h;
        draw_plugin_icon(pm, card.x + 14.0, ry + (row_h - 20.0) * 0.5, s, &id, pal);
        draw_row_labels(
            pm,
            &name,
            desc,
            card.x + 42.0,
            ry + (row_h - 32.0) * 0.5,
            s,
            pal,
        );

        let on = enabled_list.iter().any(|p| p == &id);
        let hit = SettingsHit::TogglePlugin(id);
        let sw_box = LogicalBox {
            x: card.x + card.w - 14.0 - 38.0,
            y: ry + (row_h - 22.0) * 0.5,
            w: 38.0,
            h: 22.0,
        };
        draw_hig_switch(pm, sw_box, s, pal, on, vm.hovered == Some(&hit));
        hits.push((sw_box, hit));
    }

    if vm.external_plugins.is_empty() {
        TextEngine::global().draw(
            pm,
            copy.ext_dir_ready,
            (x0 + 6.0) * s,
            (card.y + card.h + 12.0) * s,
            10.5 * s,
            pal.text_muted,
            false,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_language_tab(
    pm: &mut PixmapMut<'_>,
    vm: &SettingsViewModel<'_>,
    ui: &UiStrings,
    copy: &HigCopy,
    pal: &HigPalette,
    s: f32,
    hits: &mut Vec<(LogicalBox, SettingsHit)>,
) {
    let x0 = SIDEBAR_W_PT + 22.0;
    let w = (WIN_W_PT as f32) - x0 - 22.0;

    draw_section_header(pm, copy.sec_system_default, x0 + 6.0, 68.0, s, pal);
    let card_sys = LogicalBox {
        x: x0,
        y: 86.0,
        w,
        h: 50.0,
    };
    draw_grouped_card(pm, card_sys, &[], s, pal);
    let active_desc = format!(
        "{}: {} ({})",
        copy.current_label,
        vm.locale.native_name(),
        vm.locale.as_str()
    );
    draw_row_labels(
        pm,
        ui.settings_lang_system,
        &active_desc,
        card_sys.x + 14.0,
        card_sys.y + 8.0,
        s,
        pal,
    );
    let sw_box = LogicalBox {
        x: card_sys.x + card_sys.w - 14.0 - 38.0,
        y: card_sys.y + 14.0,
        w: 38.0,
        h: 22.0,
    };
    draw_hig_switch(
        pm,
        sw_box,
        s,
        pal,
        vm.cfg.lang == LangPref::System,
        vm.hovered == Some(&SettingsHit::ToggleLangSystem),
    );
    hits.push((sw_box, SettingsHit::ToggleLangSystem));

    let list_hdr = format!("{} ({})", ui.settings_lang_label, Locale::ALL.len());
    draw_section_header(pm, &list_hdr, x0 + 6.0, 150.0, s, pal);

    let row_h = 36.0_f32;
    let list_card = LogicalBox {
        x: x0,
        y: 168.0,
        w,
        h: row_h * (LANG_VISIBLE_ROWS as f32),
    };
    let div_ys: Vec<f32> = (1..LANG_VISIBLE_ROWS).map(|i| (i as f32) * row_h).collect();
    draw_grouped_card(pm, list_card, &div_ys, s, pal);

    let max_scroll = SettingsApp::max_lang_scroll_row();
    let scroll_row = vm.lang_scroll_row.min(max_scroll);

    for row in 0..LANG_VISIBLE_ROWS {
        let Some(&loc) = Locale::ALL.get(scroll_row + row) else {
            continue;
        };
        let row_box = LogicalBox {
            x: list_card.x + 2.0,
            y: list_card.y + (row as f32) * row_h + 1.0,
            w: list_card.w - 10.0,
            h: row_h - 2.0,
        };
        let hit = SettingsHit::LangLocale(loc);
        let selected = vm.cfg.lang == LangPref::Fixed(loc);
        if vm.hovered == Some(&hit) {
            fill_rrect(
                pm,
                (row_box.x + 4.0) * s,
                (row_box.y + 2.0) * s,
                (row_box.w - 6.0) * s,
                (row_box.h - 4.0) * s,
                6.0 * s,
                pal.row_hover,
            );
        }
        TextEngine::global().draw(
            pm,
            loc.native_name(),
            (list_card.x + 14.0) * s,
            (list_card.y + (row as f32) * row_h + 10.5) * s,
            12.5 * s,
            pal.text_primary,
            false,
        );
        let code = loc.as_str();
        let (cw, _) = TextEngine::global().measure(code, 10.5 * s, true);
        let code_x = (list_card.x + list_card.w - 36.0) * s - cw;
        TextEngine::global().draw(
            pm,
            code,
            code_x,
            (list_card.y + (row as f32) * row_h + 11.5) * s,
            10.5 * s,
            pal.text_muted,
            true,
        );
        if selected {
            draw_hig_checkmark(
                pm,
                list_card.x + list_card.w - 22.0,
                list_card.y + (row as f32) * row_h + 18.0,
                s,
                pal.accent,
            );
        }
        hits.push((row_box, hit));
    }

    if Locale::ALL.len() > LANG_VISIBLE_ROWS {
        let track_h = list_card.h - 12.0;
        let thumb_h = (track_h * (LANG_VISIBLE_ROWS as f32 / Locale::ALL.len() as f32)).max(24.0);
        let ratio = if max_scroll == 0 {
            0.0
        } else {
            (scroll_row as f32) / (max_scroll as f32)
        };
        let thumb_y = list_card.y + 6.0 + ratio * (track_h - thumb_h);
        fill_rrect(
            pm,
            (list_card.x + list_card.w - 6.0) * s,
            thumb_y * s,
            3.0 * s,
            thumb_h * s,
            1.5 * s,
            [255, 255, 255, 84],
        );
    }
}

fn draw_section_header(
    pm: &mut PixmapMut<'_>,
    title: &str,
    x_pt: f32,
    y_pt: f32,
    s: f32,
    pal: &HigPalette,
) {
    TextEngine::global().draw(
        pm,
        title,
        x_pt * s,
        y_pt * s,
        11.0 * s,
        pal.text_secondary,
        false,
    );
}

fn draw_grouped_card(
    pm: &mut PixmapMut<'_>,
    card: LogicalBox,
    divider_offsets_y: &[f32],
    s: f32,
    pal: &HigPalette,
) {
    fill_rrect_chrome(pm, card, 10.0, s, pal.card_bg, pal.card_rim);
    for &dy in divider_offsets_y {
        fill_rect(
            pm,
            (card.x + 14.0) * s,
            (card.y + dy) * s,
            (card.w - 28.0) * s,
            1.0,
            pal.row_divider,
        );
    }
}

fn draw_row_labels(
    pm: &mut PixmapMut<'_>,
    title: &str,
    subtitle: &str,
    x_pt: f32,
    y_pt: f32,
    s: f32,
    pal: &HigPalette,
) {
    TextEngine::global().draw(
        pm,
        title,
        x_pt * s,
        y_pt * s,
        12.5 * s,
        pal.text_primary,
        false,
    );
    TextEngine::global().draw(
        pm,
        subtitle,
        x_pt * s,
        (y_pt + 18.0) * s,
        10.5 * s,
        pal.text_secondary,
        false,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_badge_pill(
    pm: &mut PixmapMut<'_>,
    text: &str,
    x_pt: f32,
    y_pt: f32,
    w_pt: f32,
    h_pt: f32,
    s: f32,
    bg: [u8; 4],
    fg: [u8; 4],
    mono: bool,
) {
    fill_rrect(pm, x_pt * s, y_pt * s, w_pt * s, h_pt * s, 6.0 * s, bg);
    draw_text_centered(
        pm,
        text,
        x_pt * s,
        y_pt * s,
        w_pt * s,
        h_pt * s,
        10.5 * s,
        fg,
        mono,
    );
}

fn draw_hig_switch(
    pm: &mut PixmapMut<'_>,
    box_pt: LogicalBox,
    s: f32,
    pal: &HigPalette,
    on: bool,
    hovered: bool,
) {
    let mut track = if on { pal.accent } else { pal.switch_off };
    if hovered {
        for c in &mut track[..3] {
            *c = c.saturating_add(14);
        }
    }
    fill_rrect(
        pm,
        box_pt.x * s,
        box_pt.y * s,
        box_pt.w * s,
        box_pt.h * s,
        (box_pt.h * 0.5) * s,
        track,
    );
    if !on {
        stroke_rrect(
            pm,
            box_pt.x * s + 0.5,
            box_pt.y * s + 0.5,
            box_pt.w * s - 1.0,
            box_pt.h * s - 1.0,
            (box_pt.h * 0.5) * s,
            [255, 255, 255, 26],
            1.0,
        );
    }

    let knob_d = box_pt.h - 4.0;
    let knob_x = if on {
        box_pt.x + box_pt.w - knob_d - 2.0
    } else {
        box_pt.x + 2.0
    };
    let knob_y = box_pt.y + 2.0;
    fill_rrect(
        pm,
        knob_x * s,
        (knob_y + 0.8) * s,
        knob_d * s,
        knob_d * s,
        (knob_d * 0.5) * s,
        [0, 0, 0, 56],
    );
    fill_rrect(
        pm,
        knob_x * s,
        knob_y * s,
        knob_d * s,
        knob_d * s,
        (knob_d * 0.5) * s,
        [255, 255, 255, 255],
    );
}

fn measure_segmented_width(labels: &[&str], s: f32, min_w: f32, max_w: f32) -> f32 {
    let max_lbl = labels
        .iter()
        .map(|l| TextEngine::global().measure(l, 11.5 * s, false).0 / s)
        .fold(0.0_f32, f32::max);
    let per_seg = (max_lbl + 18.0).max(58.0);
    (per_seg * (labels.len() as f32)).clamp(min_w, max_w)
}

#[allow(clippy::too_many_arguments)]
fn draw_hig_segmented(
    pm: &mut PixmapMut<'_>,
    track: LogicalBox,
    s: f32,
    pal: &HigPalette,
    labels: &[&str],
    seg_hits: &[SettingsHit],
    selected_idx: usize,
    hovered: Option<&SettingsHit>,
    hits: &mut Vec<(LogicalBox, SettingsHit)>,
) {
    fill_rrect_chrome(pm, track, 7.0, s, pal.seg_track, pal.card_rim);
    let count = labels.len().max(1);
    let seg_w = track.w / (count as f32);

    for i in 1..count {
        if i != selected_idx && i != selected_idx + 1 {
            fill_rect(
                pm,
                (track.x + (i as f32) * seg_w) * s,
                (track.y + 5.0) * s,
                1.0,
                (track.h - 10.0) * s,
                pal.seg_sep,
            );
        }
    }

    for (i, (&label, hit)) in labels.iter().zip(seg_hits.iter()).enumerate() {
        let seg_box = LogicalBox {
            x: track.x + (i as f32) * seg_w,
            y: track.y,
            w: seg_w,
            h: track.h,
        };
        let is_sel = i == selected_idx;
        let is_hov = hovered == Some(hit);

        if is_sel {
            let thumb = LogicalBox {
                x: seg_box.x + 2.0,
                y: seg_box.y + 2.0,
                w: seg_box.w - 4.0,
                h: seg_box.h - 4.0,
            };
            fill_rrect(
                pm,
                thumb.x * s,
                (thumb.y + 0.8) * s,
                thumb.w * s,
                thumb.h * s,
                5.5 * s,
                [0, 0, 0, 64],
            );
            fill_rrect_chrome(pm, thumb, 5.5, s, pal.seg_thumb, [255, 255, 255, 42]);
        } else if is_hov {
            fill_rrect(
                pm,
                (seg_box.x + 2.0) * s,
                (seg_box.y + 2.0) * s,
                (seg_box.w - 4.0) * s,
                (seg_box.h - 4.0) * s,
                5.5 * s,
                pal.row_hover,
            );
        }

        let fg = if is_sel {
            pal.text_primary
        } else {
            pal.text_secondary
        };
        draw_text_centered(
            pm,
            label,
            seg_box.x * s,
            seg_box.y * s,
            seg_box.w * s,
            seg_box.h * s,
            11.5 * s,
            fg,
            false,
        );
        hits.push((seg_box, hit.clone()));
    }
}

fn draw_hig_checkmark(pm: &mut PixmapMut<'_>, cx_pt: f32, cy_pt: f32, s: f32, color: [u8; 4]) {
    let mut pb = PathBuilder::new();
    pb.move_to((cx_pt - 5.0) * s, (cy_pt - 0.5) * s);
    pb.line_to((cx_pt - 1.5) * s, (cy_pt + 3.2) * s);
    pb.line_to((cx_pt + 5.2) * s, (cy_pt - 3.8) * s);
    if let Some(path) = pb.finish() {
        stroke_vector(pm, &path, 1.8 * s, color);
    }
}

fn draw_app_badge(pm: &mut PixmapMut<'_>, x_pt: f32, y_pt: f32, s: f32, accent: [u8; 4]) {
    let sz = 28.0_f32;
    fill_rrect_chrome(
        pm,
        LogicalBox {
            x: x_pt,
            y: y_pt,
            w: sz,
            h: sz,
        },
        7.0,
        s,
        accent,
        [255, 255, 255, 48],
    );
    let mut pb = PathBuilder::new();
    let (l, t, r, b) = (x_pt + 7.0, y_pt + 7.0, x_pt + 21.0, y_pt + 21.0);
    let arm = 4.5_f32;
    pb.move_to(l * s, (t + arm) * s);
    pb.line_to(l * s, t * s);
    pb.line_to((l + arm) * s, t * s);

    pb.move_to((r - arm) * s, t * s);
    pb.line_to(r * s, t * s);
    pb.line_to(r * s, (t + arm) * s);

    pb.move_to(r * s, (b - arm) * s);
    pb.line_to(r * s, b * s);
    pb.line_to((r - arm) * s, b * s);

    pb.move_to((l + arm) * s, b * s);
    pb.line_to(l * s, b * s);
    pb.line_to(l * s, (b - arm) * s);
    if let Some(path) = pb.finish() {
        stroke_vector(pm, &path, 1.6 * s, [255, 255, 255, 245]);
    }
}

fn draw_sidebar_icon(
    pm: &mut PixmapMut<'_>,
    x_pt: f32,
    y_pt: f32,
    s: f32,
    tab: SettingsTab,
    selected: bool,
) {
    let badge_bg = if selected {
        [255, 255, 255, 46]
    } else {
        match tab {
            SettingsTab::General => [99, 99, 104, 255],
            SettingsTab::Presets => [94, 92, 230, 255],
            SettingsTab::Language => [10, 132, 255, 255],
        }
    };
    fill_rrect(
        pm,
        x_pt * s,
        y_pt * s,
        22.0 * s,
        22.0 * s,
        5.5 * s,
        badge_bg,
    );
    let fg = [255, 255, 255, 245];

    let mut pb = PathBuilder::new();
    let cx = x_pt + 11.0;
    let cy = y_pt + 11.0;
    match tab {
        SettingsTab::General => {
            pb.move_to((cx - 5.5) * s, (cy - 3.0) * s);
            pb.line_to((cx + 5.5) * s, (cy - 3.0) * s);
            pb.move_to((cx - 5.5) * s, (cy + 3.0) * s);
            pb.line_to((cx + 5.5) * s, (cy + 3.0) * s);
        }
        SettingsTab::Presets => {
            let d = 5.2_f32;
            pb.move_to((cx - d) * s, (cy - 1.5) * s);
            pb.line_to((cx - 1.5) * s, (cy - 1.5) * s);
            pb.line_to((cx - 1.5) * s, (cy - d) * s);
            pb.line_to((cx - d) * s, (cy - d) * s);
            pb.close();

            pb.move_to((cx + 1.5) * s, (cy - 1.5) * s);
            pb.line_to((cx + d) * s, (cy - 1.5) * s);
            pb.line_to((cx + d) * s, (cy - d) * s);
            pb.line_to((cx + 1.5) * s, (cy - d) * s);
            pb.close();

            pb.move_to((cx - d) * s, (cy + d) * s);
            pb.line_to((cx - 1.5) * s, (cy + d) * s);
            pb.line_to((cx - 1.5) * s, (cy + 1.5) * s);
            pb.line_to((cx - d) * s, (cy + 1.5) * s);
            pb.close();

            pb.move_to((cx + 1.5) * s, (cy + d) * s);
            pb.line_to((cx + d) * s, (cy + d) * s);
            pb.line_to((cx + d) * s, (cy + 1.5) * s);
            pb.line_to((cx + 1.5) * s, (cy + 1.5) * s);
            pb.close();
        }
        SettingsTab::Language => {
            if let Some(oval) =
                tiny_skia::Rect::from_xywh((cx - 5.5) * s, (cy - 5.5) * s, 11.0 * s, 11.0 * s)
                && let Some(p) = PathBuilder::from_oval(oval)
            {
                stroke_vector(pm, &p, 1.2 * s, fg);
            }
            pb.move_to((cx - 5.2) * s, cy * s);
            pb.line_to((cx + 5.2) * s, cy * s);
            pb.move_to(cx * s, (cy - 5.2) * s);
            pb.line_to(cx * s, (cy + 5.2) * s);
        }
    }
    if let Some(path) = pb.finish() {
        stroke_vector(pm, &path, 1.3 * s, fg);
    }
    if tab == SettingsTab::General {
        fill_rrect(
            pm,
            (cx - 2.6) * s,
            (cy - 4.7) * s,
            3.4 * s,
            3.4 * s,
            1.7 * s,
            fg,
        );
        fill_rrect(
            pm,
            (cx + 0.4) * s,
            (cy + 1.3) * s,
            3.4 * s,
            3.4 * s,
            1.7 * s,
            fg,
        );
    }
}

fn draw_plugin_icon(
    pm: &mut PixmapMut<'_>,
    x_pt: f32,
    y_pt: f32,
    s: f32,
    id: &str,
    pal: &HigPalette,
) {
    let tint = match id {
        BUILTIN_ARROW => [255, 69, 58, 255],
        BUILTIN_MOSAIC => [191, 90, 242, 255],
        BUILTIN_HIGHLIGHT => [255, 214, 10, 255],
        BUILTIN_LOUPE => [100, 210, 255, 255],
        BUILTIN_PIN => [48, 209, 88, 255],
        BUILTIN_OCR => [48, 176, 199, 255],
        BUILTIN_SCROLL => [94, 92, 230, 255],
        BUILTIN_OPTIMIZE => [50, 198, 166, 255],
        _ => pal.accent,
    };
    fill_rrect(
        pm,
        x_pt * s,
        y_pt * s,
        20.0 * s,
        20.0 * s,
        5.0 * s,
        [tint[0], tint[1], tint[2], 36],
    );
    let cx = x_pt + 10.0;
    let cy = y_pt + 10.0;
    let mut pb = PathBuilder::new();
    match id {
        BUILTIN_ARROW => {
            pb.move_to((cx - 4.5) * s, (cy + 4.5) * s);
            pb.line_to((cx + 4.5) * s, (cy - 4.5) * s);
            pb.move_to((cx - 0.5) * s, (cy - 4.5) * s);
            pb.line_to((cx + 4.5) * s, (cy - 4.5) * s);
            pb.line_to((cx + 4.5) * s, (cy + 0.5) * s);
        }
        BUILTIN_MOSAIC => {
            for gx in [-3.2_f32, 0.8] {
                for gy in [-3.2_f32, 0.8] {
                    fill_rrect(
                        pm,
                        (cx + gx) * s,
                        (cy + gy) * s,
                        2.5 * s,
                        2.5 * s,
                        0.6 * s,
                        tint,
                    );
                }
            }
            return;
        }
        BUILTIN_HIGHLIGHT => {
            if let Some(oval) =
                tiny_skia::Rect::from_xywh((cx - 3.5) * s, (cy - 3.5) * s, 7.0 * s, 7.0 * s)
                && let Some(p) = PathBuilder::from_oval(oval)
            {
                stroke_vector(pm, &p, 1.4 * s, tint);
            }
            return;
        }
        BUILTIN_LOUPE => {
            if let Some(oval) =
                tiny_skia::Rect::from_xywh((cx - 4.5) * s, (cy - 4.5) * s, 6.5 * s, 6.5 * s)
                && let Some(p) = PathBuilder::from_oval(oval)
            {
                stroke_vector(pm, &p, 1.4 * s, tint);
            }
            pb.move_to((cx + 1.0) * s, (cy + 1.0) * s);
            pb.line_to((cx + 4.8) * s, (cy + 4.8) * s);
        }
        BUILTIN_PIN => {
            // 图钉造型: 斜置图钉帽 + 底座横杠 + 针尖
            pb.move_to((cx + 0.5) * s, (cy - 4.8) * s);
            pb.line_to((cx + 4.8) * s, (cy - 0.5) * s);
            pb.move_to((cx + 2.5) * s, (cy - 2.5) * s);
            pb.line_to((cx - 1.2) * s, (cy + 1.2) * s);
            pb.move_to((cx - 3.6) * s, (cy - 0.6) * s);
            pb.line_to((cx + 0.6) * s, (cy + 3.6) * s);
            pb.move_to((cx - 1.5) * s, (cy + 1.5) * s);
            pb.line_to((cx - 4.6) * s, (cy + 4.6) * s);
        }
        BUILTIN_OCR => {
            pb.move_to((cx - 4.4) * s, (cy - 2.0) * s);
            pb.line_to((cx - 4.4) * s, (cy - 4.4) * s);
            pb.line_to((cx - 2.0) * s, (cy - 4.4) * s);
            pb.move_to((cx + 2.0) * s, (cy - 4.4) * s);
            pb.line_to((cx + 4.4) * s, (cy - 4.4) * s);
            pb.line_to((cx + 4.4) * s, (cy - 2.0) * s);
            pb.move_to((cx - 4.4) * s, (cy + 2.0) * s);
            pb.line_to((cx - 4.4) * s, (cy + 4.4) * s);
            pb.line_to((cx - 2.0) * s, (cy + 4.4) * s);
            pb.move_to((cx + 2.0) * s, (cy + 4.4) * s);
            pb.line_to((cx + 4.4) * s, (cy + 4.4) * s);
            pb.line_to((cx + 4.4) * s, (cy + 2.0) * s);
            pb.move_to((cx - 2.0) * s, (cy - 1.6) * s);
            pb.line_to((cx + 2.0) * s, (cy - 1.6) * s);
            pb.move_to(cx * s, (cy - 1.6) * s);
            pb.line_to(cx * s, (cy + 2.4) * s);
        }
        BUILTIN_SCROLL => {
            pb.move_to((cx - 2.2) * s, (cy - 2.6) * s);
            pb.line_to(cx * s, (cy - 4.8) * s);
            pb.line_to((cx + 2.2) * s, (cy - 2.6) * s);
            pb.move_to(cx * s, (cy - 4.6) * s);
            pb.line_to(cx * s, (cy + 4.6) * s);
            pb.move_to((cx - 2.2) * s, (cy + 2.6) * s);
            pb.line_to(cx * s, (cy + 4.8) * s);
            pb.line_to((cx + 2.2) * s, (cy + 2.6) * s);
        }
        BUILTIN_OPTIMIZE => {
            pb.move_to((cx - 4.2) * s, cy * s);
            pb.line_to((cx + 4.2) * s, cy * s);
            pb.move_to(cx * s, (cy - 4.8) * s);
            pb.line_to(cx * s, (cy - 1.4) * s);
            pb.move_to((cx - 2.0) * s, (cy - 3.2) * s);
            pb.line_to(cx * s, (cy - 1.2) * s);
            pb.line_to((cx + 2.0) * s, (cy - 3.2) * s);
            pb.move_to(cx * s, (cy + 4.8) * s);
            pb.line_to(cx * s, (cy + 1.4) * s);
            pb.move_to((cx - 2.0) * s, (cy + 3.2) * s);
            pb.line_to(cx * s, (cy + 1.2) * s);
            pb.line_to((cx + 2.0) * s, (cy + 3.2) * s);
        }
        _ => {
            pb.move_to((cx - 4.0) * s, cy * s);
            pb.line_to((cx + 4.0) * s, cy * s);
            pb.move_to(cx * s, (cy - 4.0) * s);
            pb.line_to(cx * s, (cy + 4.0) * s);
        }
    }
    if let Some(path) = pb.finish() {
        stroke_vector(pm, &path, 1.5 * s, tint);
    }
}

fn stroke_vector(pm: &mut PixmapMut<'_>, path: &tiny_skia::Path, width: f32, color: [u8; 4]) {
    let mut paint = Paint::default();
    paint.set_color(Color::from_rgba8(color[0], color[1], color[2], color[3]));
    paint.anti_alias = true;
    let stroke = Stroke {
        width,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..Stroke::default()
    };
    pm.stroke_path(path, &paint, &stroke, Transform::identity(), None);
}

fn fill_rect(pm: &mut PixmapMut<'_>, x: f32, y: f32, w: f32, h: f32, color: [u8; 4]) {
    if let Some(rect) = tiny_skia::Rect::from_xywh(x, y, w, h) {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(color[0], color[1], color[2], color[3]));
        paint.anti_alias = false;
        pm.fill_rect(rect, &paint, Transform::identity(), None);
    }
}

impl ApplicationHandler for SettingsApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let title = UiStrings::for_locale(self.active_locale).settings_title;
        let attrs = WindowAttributes::default()
            .with_title(title)
            .with_resizable(false)
            .with_visible(false)
            .with_inner_size(LogicalSize::new(WIN_W_PT, WIN_H_PT));
        let Ok(win) = event_loop.create_window(attrs) else {
            event_loop.exit();
            return;
        };
        let window = Arc::new(win);
        let Ok(context) = softbuffer::Context::new(window.clone()) else {
            event_loop.exit();
            return;
        };
        let Ok(surface) = softbuffer::Surface::new(&context, window.clone()) else {
            event_loop.exit();
            return;
        };
        self.window = Some(window.clone());
        self.surface = Some(surface);
        self.redraw();
        if !self.revealed {
            window.set_visible(true);
            window.focus_window();
            self.revealed = true;
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(ControlFlow::Wait);
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        _window_id: WindowId,
        event: WindowEvent,
    ) {
        match event {
            WindowEvent::RedrawRequested | WindowEvent::Resized(_) => self.redraw(),
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::CursorMoved { position, .. } => {
                let Some(w) = &self.window else {
                    return;
                };
                let scale = w.scale_factor().clamp(1.0, 3.0) as f32;
                let lx = (position.x as f32) / scale;
                let ly = (position.y as f32) / scale;
                self.cursor_pt = Some((lx, ly));
                let next_hover = self
                    .hits
                    .iter()
                    .find(|(b, _)| b.contains(lx, ly))
                    .map(|(_, h)| h.clone());
                if next_hover != self.hovered {
                    let icon = if next_hover.is_some() {
                        CursorIcon::Pointer
                    } else {
                        CursorIcon::Default
                    };
                    w.set_cursor(icon);
                    self.hovered = next_hover;
                    w.request_redraw();
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                if let Some((lx, ly)) = self.cursor_pt
                    && let Some((_, hit)) =
                        self.hits.iter().find(|(b, _)| b.contains(lx, ly)).cloned()
                {
                    self.apply_hit(hit);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if self.active_tab != SettingsTab::Language {
                    return;
                }
                let dy = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => (p.y as f32) / 14.0,
                };
                if dy.abs() < 0.2 {
                    return;
                }
                let max_row = Self::max_lang_scroll_row();
                let next = if dy < 0.0 {
                    (self.lang_scroll_row + 1).min(max_row)
                } else {
                    self.lang_scroll_row.saturating_sub(1)
                };
                if next != self.lang_scroll_row {
                    self.lang_scroll_row = next;
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                }
            }
            WindowEvent::KeyboardInput { event: kev, .. } if kev.state == ElementState::Pressed => {
                let cmd = self.modifiers.super_key() || self.modifiers.control_key();
                if matches!(kev.logical_key, Key::Named(NamedKey::Escape)) {
                    let _ = save_config(&self.cfg);
                    event_loop.exit();
                    return;
                }
                if let PhysicalKey::Code(KeyCode::KeyW) = kev.physical_key
                    && cmd
                {
                    let _ = save_config(&self.cfg);
                    event_loop.exit();
                }
            }
            WindowEvent::CloseRequested => {
                let _ = save_config(&self.cfg);
                event_loop.exit();
            }
            _ => {}
        }
    }
}

fn fill_rrect(pm: &mut PixmapMut<'_>, x: f32, y: f32, w: f32, h: f32, radius: f32, color: [u8; 4]) {
    if let Some(path) = rrect_path(x, y, w, h, radius) {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(color[0], color[1], color[2], color[3]));
        paint.anti_alias = true;
        pm.fill_path(
            &path,
            &paint,
            FillRule::Winding,
            Transform::identity(),
            None,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn stroke_rrect(
    pm: &mut PixmapMut<'_>,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    radius: f32,
    color: [u8; 4],
    width: f32,
) {
    if let Some(path) = rrect_path(x, y, w, h, radius) {
        let mut paint = Paint::default();
        paint.set_color(Color::from_rgba8(color[0], color[1], color[2], color[3]));
        paint.anti_alias = true;
        let stroke = Stroke {
            width,
            ..Stroke::default()
        };
        pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
    }
}

fn fill_rrect_chrome(
    pm: &mut PixmapMut<'_>,
    box_pt: LogicalBox,
    radius_pt: f32,
    s: f32,
    fill: [u8; 4],
    rim: [u8; 4],
) {
    let x = box_pt.x * s;
    let y = box_pt.y * s;
    let w = box_pt.w * s;
    let h = box_pt.h * s;
    let r = radius_pt * s;
    fill_rrect(pm, x, y, w, h, r, fill);
    stroke_rrect(pm, x + 0.5, y + 0.5, w - 1.0, h - 1.0, r, rim, 1.0);
}

#[allow(clippy::too_many_arguments)]
fn draw_text_centered(
    pm: &mut PixmapMut<'_>,
    text: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    font_px: f32,
    color: [u8; 4],
    mono: bool,
) {
    let (tw, th) = TextEngine::global().measure(text, font_px, mono);
    let tx = x + (w - tw) * 0.5;
    let ty = y + (h - th) * 0.5;
    TextEngine::global().draw(pm, text, tx, ty, font_px, color, mono);
}

fn rrect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<tiny_skia::Path> {
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let rad = radius.min(w * 0.5).min(h * 0.5).max(0.0);
    let k = rad * 0.552_284_8;
    let mut pb = PathBuilder::new();
    pb.move_to(x + rad, y);
    pb.line_to(x + w - rad, y);
    pb.cubic_to(x + w - rad + k, y, x + w, y + rad - k, x + w, y + rad);
    pb.line_to(x + w, y + h - rad);
    pb.cubic_to(
        x + w,
        y + h - rad + k,
        x + w - rad + k,
        y + h,
        x + w - rad,
        y + h,
    );
    pb.line_to(x + rad, y + h);
    pb.cubic_to(x + rad - k, y + h, x, y + h - rad + k, x, y + h - rad);
    pb.line_to(x, y + rad);
    pb.cubic_to(x, y + rad - k, x + rad - k, y, x + rad, y);
    pb.close();
    pb.finish()
}

/// 启动独立零常驻偏好设置窗口 (`~/.config/snap/config.json` 实时生效, 单实例锁复用已有窗口).
pub fn run_settings_window(initial_locale: Locale) -> Result<(), String> {
    let _settings_lock = match SettingsInstanceLock::try_acquire()? {
        SettingsLockOutcome::Acquired(guard) => guard,
        SettingsLockOutcome::AlreadyRunning(pid_opt) => {
            #[cfg(target_os = "macos")]
            if let Some(pid) = pid_opt {
                #[allow(deprecated)]
                {
                    use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
                    if let Some(app) =
                        NSRunningApplication::runningApplicationWithProcessIdentifier(pid)
                    {
                        app.activateWithOptions(
                            NSApplicationActivationOptions::ActivateAllWindows
                                | NSApplicationActivationOptions::ActivateIgnoringOtherApps,
                        );
                    }
                }
            }
            let _ = pid_opt;
            return Ok(());
        }
    };

    #[cfg(target_os = "macos")]
    {
        crate::settings_macos::run_settings_window_macos(initial_locale)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let cfg = load_config();
        let effective = resolve_locale(None);
        let loc = if initial_locale == effective {
            effective
        } else {
            initial_locale
        };
        TextEngine::preload_for_locale(loc);

        let mut builder = EventLoop::builder();
        let event_loop = builder
            .build()
            .map_err(|e| format!("settings event loop error: {e}"))?;

        let selected_preset = if cfg.presets.contains_key(&cfg.default_preset) {
            cfg.default_preset.clone()
        } else {
            "full".to_string()
        };

        let mut app = SettingsApp {
            cfg,
            external_plugins: scan_external_plugins(),
            active_locale: loc,
            active_tab: SettingsTab::General,
            selected_preset,
            lang_scroll_row: 0,
            window: None,
            surface: None,
            surface_size: (0, 0),
            hits: Vec::new(),
            hovered: None,
            cursor_pt: None,
            modifiers: ModifiersState::default(),
            revealed: false,
        };
        event_loop
            .run_app(&mut app)
            .map_err(|e| format!("settings window failed: {e}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_settings_tabs_produce_non_empty_hitboxes() {
        let cfg = SnapConfig {
            lang: LangPref::Fixed(Locale::ZhCn),
            ..SnapConfig::default()
        };
        for tab in [
            SettingsTab::General,
            SettingsTab::Presets,
            SettingsTab::Language,
        ] {
            let vm = SettingsViewModel {
                cfg: &cfg,
                external_plugins: &[],
                locale: Locale::ZhCn,
                active_tab: tab,
                selected_preset: "full",
                lang_scroll_row: 0,
                hovered: None,
            };
            let (pm, hits) =
                render_settings_frame(&vm, (WIN_W_PT as u32) * 2, (WIN_H_PT as u32) * 2, 2.0)
                    .expect("render settings frame");
            assert!(pm.width() > 0 && pm.height() > 0);
            assert!(
                hits.len() >= 4,
                "tab {tab:?} should expose sidebar + interactive controls"
            );
        }
    }

    #[test]
    fn render_settings_visual_audit_when_requested() {
        if std::env::var_os("SNAP_VISUAL_AUDIT").is_none() {
            return;
        }
        TextEngine::preload_for_locale(Locale::ZhCn);
        let cfg = SnapConfig {
            lang: LangPref::Fixed(Locale::ZhCn),
            ..SnapConfig::default()
        };
        let (w, h, s) = ((WIN_W_PT as u32) * 2, (WIN_H_PT as u32) * 2, 2.0_f32);
        for (name, tab) in [
            ("general", SettingsTab::General),
            ("presets", SettingsTab::Presets),
            ("language", SettingsTab::Language),
        ] {
            let vm = SettingsViewModel {
                cfg: &cfg,
                external_plugins: &[],
                locale: Locale::ZhCn,
                active_tab: tab,
                selected_preset: "mosaic",
                lang_scroll_row: 0,
                hovered: None,
            };
            let (pm, _) = render_settings_frame(&vm, w, h, s).expect("render settings audit");
            let img = image::RgbaImage::from_raw(w, h, pm.data().to_vec()).expect("rgba image");
            img.save(format!("/tmp/snap-audit-settings-{name}.png"))
                .expect("save settings audit png");
        }
    }
}
