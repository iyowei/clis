#![allow(unsafe_code)]

use std::ffi::{CStr, CString, c_char, c_void};
use std::path::PathBuf;
use std::time::SystemTime;

use objc2::{MainThreadMarker, MainThreadOnly, sel};
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSMenu, NSMenuItem};
use objc2_foundation::NSString;
use serde::{Deserialize, Serialize};

use crate::config::{
    ALL_BUILTIN_PLUGINS, BUILTIN_ARROW, BUILTIN_ASPECT, BUILTIN_BACKDROP, BUILTIN_COUNTER,
    BUILTIN_CROSSHAIR, BUILTIN_EMOJI, BUILTIN_HIGHLIGHT, BUILTIN_LOUPE, BUILTIN_MARKER,
    BUILTIN_MOSAIC, BUILTIN_OCR, BUILTIN_OPTIMIZE, BUILTIN_PIN, BUILTIN_PIXEL_SNAP, BUILTIN_SCROLL,
    BUILTIN_SHAPE, BUILTIN_STICKER, BUILTIN_TEXT, CaptureMode, ExternalPluginManifest, SnapConfig,
    WindowBackgroundMode, is_builtin_preset_name, load_config, main_config_mtime, save_config,
    scan_external_plugins,
};
use crate::export::OutputFormat;
use crate::i18n::{
    LangPref, Locale, UiStrings, V3UiStrings, V4UiStrings, V6UiStrings, detect_system_locale,
    resolve_locale,
};
use crate::pal::TccHostApp;
use crate::plugin::optimize::LosslessLevel;

type SnapSettingsActionFn = unsafe extern "C" fn(*mut c_void, *const c_char) -> *mut c_char;
type SnapSettingsFreeFn = unsafe extern "C" fn(*mut c_char);

unsafe extern "C" {
    fn snap_settings_ui_run(
        initial_state_json: *const c_char,
        on_action: SnapSettingsActionFn,
        free_str: SnapSettingsFreeFn,
        ctx: *mut c_void,
    ) -> i32;
}

// MARK: - JSON Snapshot & Action DTOs (aligned 1:1 with macos/SnapSettingsUI.swift)

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsSnapshot {
    window_title: String,
    app_name: String,
    app_subtitle: String,
    config_path: String,
    version: String,
    architecture: String,
    active_locale: String,
    active_locale_native: String,
    copy: SettingsCopy,
    general: GeneralState,
    after_capture: AfterCaptureState,
    optimize: OptimizeState,
    builtin_plugins: Vec<PluginItem>,
    external_plugins: Vec<PluginItem>,
    presets: Vec<PresetItem>,
    language: LanguageState,
    permissions: PermissionsState,
    preset_create_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SettingsCopy {
    tab_general: &'static str,
    tab_after_capture: &'static str,
    tab_plugins: &'static str,
    tab_presets: &'static str,
    tab_language: &'static str,
    tab_about: &'static str,
    nav_back_help: &'static str,
    nav_forward_help: &'static str,

    sec_output: &'static str,
    format_label: &'static str,
    format_desc: &'static str,
    retina_label: &'static str,
    retina_desc: &'static str,
    #[serde(rename = "border1pxLabel")]
    border_1px_label: &'static str,
    #[serde(rename = "border1pxDesc")]
    border_1px_desc: &'static str,
    save_dir_title: &'static str,
    save_dir_desc: &'static str,
    save_dir_value: &'static str,

    sec_window_bg: &'static str,
    window_bg_transparent: &'static str,
    window_bg_wallpaper: &'static str,

    sec_history: &'static str,
    history_toggle_label: &'static str,
    history_toggle_desc: &'static str,
    history_open_label: &'static str,
    history_open_btn: &'static str,

    sec_interaction: &'static str,
    capture_mode_label: &'static str,
    capture_mode_desc: &'static str,
    capture_mode_live: &'static str,
    capture_mode_freeze: &'static str,
    hint_label: &'static str,
    hint_desc: &'static str,
    shortcuts_title: &'static str,
    shortcuts_desc: &'static str,

    sec_architecture: &'static str,
    warm_standby_label: &'static str,
    warm_standby_desc: &'static str,
    arch_title: &'static str,
    arch_desc: &'static str,

    after_open_editor: &'static str,
    after_open_editor_desc: &'static str,
    after_copy: &'static str,
    after_save: &'static str,
    after_save_desc: String,
    after_pin: &'static str,
    cli_quick_title: &'static str,
    cli_quick_desc: &'static str,

    plugins_intro: &'static str,
    sec_optimize_plugin: &'static str,
    lossless_label: &'static str,
    lossless_desc: &'static str,
    lossless_balanced: &'static str,
    lossless_max: &'static str,
    lossless_off: &'static str,
    lossless_inactive_hint: &'static str,
    concurrent_exports_label: &'static str,
    concurrent_exports_desc: &'static str,
    sec_builtin_plugins: &'static str,
    sec_external_plugins: &'static str,
    external_empty: &'static str,

    presets_intro: &'static str,
    new_preset_btn: &'static str,
    new_preset_title: &'static str,
    preset_name_label: &'static str,
    preset_name_placeholder: &'static str,
    preset_name_hint: &'static str,
    preset_plugins_header: &'static str,
    create_btn: &'static str,
    cancel_btn: &'static str,
    default_badge: &'static str,
    set_default_btn: &'static str,
    delete_btn: &'static str,
    included_header: &'static str,
    empty_preset_msg: &'static str,
    available_header: &'static str,
    remove_btn: &'static str,
    add_btn: &'static str,
    preset_cli_prefix: &'static str,
    plugins_count_unit: &'static str,

    sec_system_default: &'static str,
    follow_system_label: &'static str,
    current_label: &'static str,
    sec_languages: &'static str,

    about_tagline: &'static str,
    about_isolation_note: &'static str,
    sec_about_info: &'static str,
    about_version_label: &'static str,
    about_arch_label: &'static str,

    sec_permissions: &'static str,
    perm_screen_title: &'static str,
    perm_screen_desc: &'static str,
    perm_screen_restart_note: &'static str,
    perm_access_title: &'static str,
    perm_access_desc: &'static str,
    perm_granted: &'static str,
    perm_missing: &'static str,
    perm_authorize_btn: &'static str,
    perm_open_settings_btn: &'static str,
    perm_reveal_host_btn: &'static str,
    perm_copy_path_btn: &'static str,
    perm_copied_feedback: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct GeneralState {
    output_format: &'static str,
    #[serde(rename = "downscaleRetina2x")]
    downscale_retina_2x: bool,
    #[serde(rename = "add1pxBorder")]
    add_1px_border: bool,
    window_background: &'static str,
    capture_mode: &'static str,
    save_capture_history: bool,
    show_hover_settings_hint: bool,
    warm_standby: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AfterCaptureState {
    open_editor: bool,
    copy_to_clipboard: bool,
    save_to_disk: bool,
    pin_to_screen: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OptimizeState {
    lossless_level: &'static str,
    enabled_in_default_preset: bool,
    max_concurrent_exports: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PluginItem {
    id: String,
    title: String,
    desc: String,
    symbol: &'static str,
    color: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PresetItem {
    name: String,
    display_title: String,
    is_builtin: bool,
    is_default: bool,
    plugins: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LocaleItem {
    code: &'static str,
    native_name: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct LanguageState {
    follow_system: bool,
    fixed_locale: Option<&'static str>,
    locales: Vec<LocaleItem>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct PermissionsState {
    screen_recording_granted: bool,
    accessibility_granted: bool,
    host_app_name: Option<String>,
    host_app_path: Option<String>,
    binary_path: Option<String>,
    host_guidance: Option<String>,
    reveal_target_label: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SettingsAction {
    #[serde(rename = "type")]
    kind: String,
    value: Option<serde_json::Value>,
    flag: Option<bool>,
    name: Option<String>,
    preset: Option<String>,
    plugin_id: Option<String>,
    plugins: Option<Vec<String>>,
    code: Option<String>,
}

#[derive(Debug, Clone)]
struct PermissionsProbe {
    screen_recording_granted: bool,
    accessibility_granted: bool,
    host_app: Option<TccHostApp>,
    binary_path: PathBuf,
}

impl PermissionsProbe {
    fn live() -> Self {
        Self {
            screen_recording_granted: crate::pal::macos::has_screen_recording_permission(),
            accessibility_granted: crate::pal::macos::has_accessibility_permission(),
            host_app: crate::pal::macos::detect_tcc_host_app(),
            binary_path: crate::pal::macos::canonical_binary_path(),
        }
    }

    /// 仅刷新两个布尔权限位, 复用已缓存的宿主进程路径与二进制路径, 消除每次点击/聚焦时重复遍历父进程与 `canonicalize`.
    fn refresh_flags(&mut self) -> bool {
        let next_screen = crate::pal::macos::has_screen_recording_permission();
        let next_ax = crate::pal::macos::has_accessibility_permission();
        let changed =
            next_screen != self.screen_recording_granted || next_ax != self.accessibility_granted;
        self.screen_recording_granted = next_screen;
        self.accessibility_granted = next_ax;
        changed
    }

    fn target_path(&self) -> PathBuf {
        self.host_app
            .as_ref()
            .map(|h| h.bundle_path.clone())
            .unwrap_or_else(|| self.binary_path.clone())
    }
}

// MARK: - Localized Copy Builders

struct PluginDescriptions {
    crosshair: &'static str,
    arrow: &'static str,
    shape: &'static str,
    text: &'static str,
    sticker: &'static str,
    emoji: &'static str,
    mosaic: &'static str,
    highlight: &'static str,
    loupe: &'static str,
    pin: &'static str,
    ocr: &'static str,
    scroll: &'static str,
}

impl PluginDescriptions {
    const fn for_locale(locale: Locale) -> Self {
        match locale {
            Locale::ZhCn => Self {
                crosshair: "全屏悬停十字准星辅助线 (默认关闭, 仅按预设启用)",
                arrow: "手绘贴纸风箭头/直线/双向箭头, 支持滚轮无级粗细 (A)",
                shape: "手绘贴纸风矩形与圆形/椭圆框选标注 (B)",
                text: "模切贴纸风屏幕文字标注, 支持全语种输入法 (T)",
                sticker: "指示贴纸与徽章 (!/?/✓/★) (K)",
                emoji: "全部 Unicode 苹果彩色 Emoji 选择器与自由贴纸 (E)",
                mosaic: "框选与自由画笔马赛克打码, 实时像素采样 (M)",
                highlight: "聚光高亮选定区域, 其余画面柔和压暗突出重点 (H)",
                loupe: "独立局域放大镜, 自由摆放并随滚轮调节倍率 (Z)",
                pin: "按真实形状生成置顶贴图浮窗, 滚轮缩放与调透明 (P)",
                ocr: "本地 Apple Vision 离线识别文字并复制 (O)",
                scroll: "手动或自动滚动拼接长图, 自动去除固定顶底栏 (L)",
            },
            Locale::ZhHk | Locale::ZhMo => Self {
                crosshair: "全螢幕懸停十字準星輔助線 (預設關閉, 僅依預設啟用)",
                arrow: "手繪貼紙風箭頭/直線/雙向箭頭, 支援滾輪粗細 (A)",
                shape: "手繪貼紙風矩形與圓形/橢圓框選標註 (B)",
                text: "模切貼紙風文字標註, 支援多語言輸入法 (T)",
                sticker: "指示貼紙與徽章 (!/?/✓/★) (K)",
                emoji: "全部 Unicode 蘋果彩色 Emoji 選擇器與貼紙 (E)",
                mosaic: "框選與畫筆馬賽克遮蔽, 即時像素採樣 (M)",
                highlight: "聚光高亮選定區域, 其餘畫面柔和調暗 (H)",
                loupe: "獨立局域放大鏡, 自由擺放並隨滾輪調整倍率 (Z)",
                pin: "依真實形狀生成釘選貼圖浮窗, 滾輪縮放與透明 (P)",
                ocr: "本機 Apple Vision 離線辨識文字並複製 (O)",
                scroll: "手動或自動捲動拼接長圖, 自動去除固定頂底欄 (L)",
            },
            _ => Self {
                crosshair: "Fullscreen hover crosshair lines (off by default unless enabled)",
                arrow: "Sketch sticker arrow, double-arrow & line with wheel sizing (A)",
                shape: "Sketch sticker rectangle & ellipse/circle callout boxes (B)",
                text: "Die-cut sticker text annotations with multi-language IME (T)",
                sticker: "Pointer callout & badge stickers (!/?/✓/★) (K)",
                emoji: "Full Unicode Apple Color Emoji picker & stamps (E)",
                mosaic: "Box and freehand brush mosaic redaction (M)",
                highlight: "Spotlight selection while dimming surroundings (H)",
                loupe: "Draggable local magnifier with scroll zoom (Z)",
                pin: "True-shape always-on-top Pin floating preview with wheel zoom/opacity (P)",
                ocr: "Offline Apple Vision text recognition and copy (O)",
                scroll: "Manual/auto scrolling long screenshot stitcher (L)",
            },
        }
    }
}

fn new_preset_invalid_error(locale: Locale) -> &'static str {
    match locale {
        Locale::ZhCn => "请输入非空预设名称，且不能与现有预设重名",
        Locale::ZhHk | Locale::ZhMo => "請輸入非空預設名稱，且不可與現有預設重複",
        Locale::Ja => "重複しない空でないプリセット名を入力してください",
        Locale::Ko | Locale::KoKp => "중복되지 않는 비어 있지 않은 프리셋 이름을 입력하세요",
        _ => "Enter a unique, non-empty preset name",
    }
}

impl SettingsCopy {
    fn for_locale(locale: Locale, ui: &UiStrings, v6: &V6UiStrings) -> Self {
        let after_save_desc = format!("{}: ~/Pictures", v6.after_save_dir);
        match locale {
            Locale::ZhCn => Self {
                tab_general: "通用",
                tab_after_capture: v6.after_capture_tab,
                tab_plugins: "插件",
                tab_presets: "预设",
                tab_language: "语言",
                tab_about: v6.about_tab,
                nav_back_help: "后退",
                nav_forward_help: "前进",

                sec_output: "图像输出",
                format_label: ui.settings_format_label,
                format_desc: "PNG / AVIF / WebP 均为无损输出",
                retina_label: ui.settings_retina_label,
                retina_desc: "导出时将 2x 高分屏截图缩回 1x 逻辑尺寸",
                border_1px_label: v6.border_1px_label,
                border_1px_desc: "PNG / AVIF / WebP / Pin",
                save_dir_title: "默认保存位置",
                save_dir_desc: "Enter 复制剪贴板 · Shift+Enter 保存原图 (短 ID)",
                save_dir_value: "~/Pictures",

                sec_window_bg: v6.window_bg_label,
                window_bg_transparent: v6.window_bg_transparent,
                window_bg_wallpaper: v6.window_bg_wallpaper,

                sec_history: v6.history_tab,
                history_toggle_label: v6.history_toggle_label,
                history_toggle_desc: "~/.config/snap/history/ (30 FIFO)",
                history_open_label: v6.history_open_btn,
                history_open_btn: "打开 (⌘H)",

                sec_interaction: "交互与快捷键",
                capture_mode_label: "默认捕获模式",
                capture_mode_desc: "实时透视不遮挡播放中的视频，点击或框选瞬间锁帧；冻结模式启动即静止以保留右键菜单",
                capture_mode_live: "实时透视",
                capture_mode_freeze: "启动即冻结",
                hint_label: ui.settings_hint_label,
                hint_desc: "极简预设默认隐藏，可随时按 ⌘, 打开设置",
                shortcuts_title: "辅助快捷键",
                shortcuts_desc: "Enter 锁帧进编辑 · F 原地冻帧 · Tab 窗口/元素 · WASD 1px 微调 · ⌘A 全屏 · R 重选 · ? 面板",

                sec_architecture: "运行方式",
                warm_standby_label: "热待机快速唤醒",
                warm_standby_desc: "闲置时保持隐藏预热窗口（0% CPU），30 分钟无操作自动退出；关闭后每次按需冷启动",
                arch_title: "按需启动",
                arch_desc: "关闭热待机后零后台驻留；未启用插件不加载",

                after_open_editor: v6.after_open_editor,
                after_open_editor_desc: v6.quick_mode_label,
                after_copy: v6.after_copy,
                after_save: v6.after_save,
                after_save_desc,
                after_pin: v6.after_pin,
                cli_quick_title: "命令行快速模式",
                cli_quick_desc: "snap --quick",

                plugins_intro: "以下为 Snap 全部内置与外部扩展能力。未纳入预设的功能不会在运行时加载。",
                sec_optimize_plugin: "无损压缩插件 (builtin.optimize)",
                lossless_label: ui.settings_png_label,
                lossless_desc: "均衡: 快速无损 · 最高: 多引擎择优 · 关闭: 直接标准编码",
                lossless_balanced: ui.png_balanced,
                lossless_max: ui.png_max,
                lossless_off: ui.png_off,
                lossless_inactive_hint: "当前默认预设未启用 builtin.optimize，导出将直接使用标准编码。",
                concurrent_exports_label: "后台并发压缩队列",
                concurrent_exports_desc: "同时压缩张数上限，编辑器关闭后在桌面角落展示缩略图进度且不阻塞继续截图",
                sec_builtin_plugins: "内置插件",
                sec_external_plugins: "外部扩展插件",
                external_empty: "目录 ~/.config/snap/plugins/ 暂无外部插件",

                presets_intro: "将快捷键或 CLI 绑定到预设名称；点开任一预设仅展示并管理它包含的功能。",
                new_preset_btn: "新建预设",
                new_preset_title: "新建预设",
                preset_name_label: "预设名称",
                preset_name_placeholder: "例如: work 或 review",
                preset_name_hint: "用于 --preset <名称> 或快捷键单独拉起",
                preset_plugins_header: "包含的插件功能 (未勾选则零加载)",
                create_btn: "创建",
                cancel_btn: "取消",
                default_badge: "默认",
                set_default_btn: "设为默认",
                delete_btn: "删除预设",
                included_header: "此预设包含的功能",
                empty_preset_msg: "此预设未包含任何插件 — 纯框选极简模式，运行时零插件加载",
                available_header: "可添加的插件",
                remove_btn: "移除",
                add_btn: "添加",
                preset_cli_prefix: "触发命令",
                plugins_count_unit: "个插件",

                sec_system_default: "系统默认",
                follow_system_label: ui.settings_lang_system,
                current_label: "当前生效",
                sec_languages: ui.settings_lang_label,

                about_tagline: v6.about_tagline,
                about_isolation_note: v6.about_isolation_note,
                sec_about_info: "应用信息",
                about_version_label: v6.about_version,
                about_arch_label: v6.about_arch,

                sec_permissions: "系统权限",
                perm_screen_title: v6.about_perm_screen,
                perm_screen_desc: "必需 · 截取屏幕、窗口与长截图画面",
                perm_screen_restart_note: "授权后下次截图或重开设置即生效",
                perm_access_title: v6.about_perm_access,
                perm_access_desc: "可选 · 仅用于 Tab 吸附界面元素与长截图自动滚动",
                perm_granted: v6.about_perm_granted,
                perm_missing: v6.about_perm_missing,
                perm_authorize_btn: "授权…",
                perm_open_settings_btn: "系统设置",
                perm_reveal_host_btn: "在访达中显示",
                perm_copy_path_btn: "复制路径",
                perm_copied_feedback: "已复制",
            },
            Locale::ZhHk | Locale::ZhMo => Self {
                tab_general: "一般",
                tab_after_capture: v6.after_capture_tab,
                tab_plugins: "外掛",
                tab_presets: "預設",
                tab_language: "語言",
                tab_about: v6.about_tab,
                nav_back_help: "返回",
                nav_forward_help: "前進",

                sec_output: "影像輸出",
                format_label: ui.settings_format_label,
                format_desc: "PNG / AVIF / WebP 均採用無損輸出",
                retina_label: ui.settings_retina_label,
                retina_desc: "將高分螢幕 2x 截圖匯出時自動縮回 1x 邏輯尺寸",
                border_1px_label: v6.border_1px_label,
                border_1px_desc: "PNG / AVIF / WebP / Pin",
                save_dir_title: "預設儲存位置",
                save_dir_desc: "Enter 複製剪貼簿 · Shift+Enter 儲存原圖 (短 ID)",
                save_dir_value: "~/Pictures",

                sec_window_bg: v6.window_bg_label,
                window_bg_transparent: v6.window_bg_transparent,
                window_bg_wallpaper: v6.window_bg_wallpaper,

                sec_history: v6.history_tab,
                history_toggle_label: v6.history_toggle_label,
                history_toggle_desc: "~/.config/snap/history/ (30 FIFO)",
                history_open_label: v6.history_open_btn,
                history_open_btn: "開啟 (⌘H)",

                sec_interaction: "互動與快捷鍵",
                capture_mode_label: "預設擷取模式",
                capture_mode_desc: "即時透視不遮擋播放中的影片，點擊或框選瞬間鎖影格；凍結模式啟動即靜止以保留右鍵選單",
                capture_mode_live: "即時透視",
                capture_mode_freeze: "啟動即凍結",
                hint_label: ui.settings_hint_label,
                hint_desc: "極簡預設預設隱藏，可隨時按 ⌘, 開啟設定",
                shortcuts_title: "輔助快捷鍵",
                shortcuts_desc: "Enter 鎖影格進編輯 · F 原地凍影格 · Tab 視窗/元素 · WASD 1px 微調 · ⌘A 全螢幕 · R 重選",

                sec_architecture: "執行方式",
                warm_standby_label: "熱待命快速喚醒",
                warm_standby_desc: "閒置時保持隱藏預熱視窗（0% CPU），30 分鐘無操作自動結束；關閉後每次按需冷啟動",
                arch_title: "按需啟動",
                arch_desc: "關閉熱待命後零背景駐留；未啟用外掛不載入",

                after_open_editor: v6.after_open_editor,
                after_open_editor_desc: v6.quick_mode_label,
                after_copy: v6.after_copy,
                after_save: v6.after_save,
                after_save_desc,
                after_pin: v6.after_pin,
                cli_quick_title: "指令列快速模式",
                cli_quick_desc: "snap --quick",

                plugins_intro: "以下為 Snap 全部內建與外部擴充能力。未納入預設的功能不會在執行期載入。",
                sec_optimize_plugin: "無損壓縮外掛 (builtin.optimize)",
                lossless_label: ui.settings_png_label,
                lossless_desc: "均衡: 快速無損 · 最高: 多引擎擇優 · 關閉: 直接標準編碼",
                lossless_balanced: ui.png_balanced,
                lossless_max: ui.png_max,
                lossless_off: ui.png_off,
                lossless_inactive_hint: "目前預設未啟用 builtin.optimize，匯出將直接使用標準編碼。",
                concurrent_exports_label: "背景並行壓縮佇列",
                concurrent_exports_desc: "同時壓縮張數上限，關閉編輯器後於桌面角落顯示縮圖進度且不阻塞下次截圖",
                sec_builtin_plugins: "內建外掛",
                sec_external_plugins: "外部擴充外掛",
                external_empty: "目錄 ~/.config/snap/plugins/ 暫無外部外掛",

                presets_intro: "將快捷鍵或 CLI 綁定到預設名稱；點開預設只顯示它包含的功能。",
                new_preset_btn: "新增預設",
                new_preset_title: "新增預設",
                preset_name_label: "預設名稱",
                preset_name_placeholder: "例如: work",
                preset_name_hint: "用於 --preset <名稱> 或快捷鍵獨立喚起",
                preset_plugins_header: "包含的外掛功能 (未勾選即零載入)",
                create_btn: "建立",
                cancel_btn: "取消",
                default_badge: "預設",
                set_default_btn: "設為預設",
                delete_btn: "刪除預設",
                included_header: "此預設包含的功能",
                empty_preset_msg: "此預設未包含任何外掛 — 純框選極簡模式，執行期零外掛載入",
                available_header: "可加入的外掛",
                remove_btn: "移除",
                add_btn: "加入",
                preset_cli_prefix: "呼叫指令",
                plugins_count_unit: "個外掛",

                sec_system_default: "系統預設",
                follow_system_label: ui.settings_lang_system,
                current_label: "目前使用",
                sec_languages: ui.settings_lang_label,

                about_tagline: v6.about_tagline,
                about_isolation_note: v6.about_isolation_note,
                sec_about_info: "應用程式資訊",
                about_version_label: v6.about_version,
                about_arch_label: v6.about_arch,

                sec_permissions: "系統權限",
                perm_screen_title: v6.about_perm_screen,
                perm_screen_desc: "必需 · 擷取螢幕、視窗與長截圖畫面",
                perm_screen_restart_note: "授權後下次截圖或重開設定即生效",
                perm_access_title: v6.about_perm_access,
                perm_access_desc: "選用 · 僅用於 Tab 吸附介面元素與長截圖自動捲動",
                perm_granted: v6.about_perm_granted,
                perm_missing: v6.about_perm_missing,
                perm_authorize_btn: "授權…",
                perm_open_settings_btn: "系統設定",
                perm_reveal_host_btn: "於 Finder 顯示",
                perm_copy_path_btn: "複製路徑",
                perm_copied_feedback: "已複製",
            },
            _ => Self {
                tab_general: match locale {
                    Locale::Ja => "一般",
                    Locale::Ko | Locale::KoKp => "일반",
                    Locale::Fr => "Général",
                    Locale::Ru => "Основные",
                    _ => "General",
                },
                tab_after_capture: v6.after_capture_tab,
                tab_plugins: ui.settings_plugins_label,
                tab_presets: ui.settings_preset_label,
                tab_language: ui.settings_lang_label,
                tab_about: v6.about_tab,
                nav_back_help: "Back",
                nav_forward_help: "Forward",

                sec_output: "Output",
                format_label: ui.settings_format_label,
                format_desc: "Lossless export for PNG, AVIF, and WebP",
                retina_label: ui.settings_retina_label,
                retina_desc: "Automatically scale Retina 2x screenshots down to 1x on export",
                border_1px_label: v6.border_1px_label,
                border_1px_desc: "PNG / AVIF / WebP / Pin",
                save_dir_title: "Default Save Location",
                save_dir_desc: "Enter copies · Shift+Enter saves original image (short ID)",
                save_dir_value: "~/Pictures",

                sec_window_bg: v6.window_bg_label,
                window_bg_transparent: v6.window_bg_transparent,
                window_bg_wallpaper: v6.window_bg_wallpaper,

                sec_history: v6.history_tab,
                history_toggle_label: v6.history_toggle_label,
                history_toggle_desc: "~/.config/snap/history/ (30 FIFO)",
                history_open_label: v6.history_open_btn,
                history_open_btn: "Open (⌘H)",

                sec_interaction: "Interaction & Shortcuts",
                capture_mode_label: "Default Capture Mode",
                capture_mode_desc: "Live lets playing videos keep running until you click or drag to lock; Freeze snapshots immediately to preserve context menus",
                capture_mode_live: "Live",
                capture_mode_freeze: "Freeze",
                hint_label: ui.settings_hint_label,
                hint_desc: "Hidden in Minimal preset; press ⌘, anytime",
                shortcuts_title: "Capture Shortcuts",
                shortcuts_desc: "Enter lock frame · F freeze · Tab element · WASD 1px · Cmd+A full · R history · ? HUD",

                sec_architecture: "Lifecycle",
                warm_standby_label: "Warm Standby",
                warm_standby_desc: "Keep a hidden prewarmed window (0% idle CPU) that auto-exits after 30 min idle; off uses cold start",
                arch_title: "On-Demand Execution",
                arch_desc: "Zero background process when Warm Standby is off; inactive plugins stay unloaded",

                after_open_editor: v6.after_open_editor,
                after_open_editor_desc: v6.quick_mode_label,
                after_copy: v6.after_copy,
                after_save: v6.after_save,
                after_save_desc,
                after_pin: v6.after_pin,
                cli_quick_title: "CLI Quick Mode",
                cli_quick_desc: "snap --quick",

                plugins_intro: "All built-in and external Snap capabilities. Unactivated plugins load zero runtime state.",
                sec_optimize_plugin: "Lossless Compression Plugin (builtin.optimize)",
                lossless_label: ui.settings_png_label,
                lossless_desc: "Balanced: fast lossless · Max: smallest file · Off: standard encode",
                lossless_balanced: ui.png_balanced,
                lossless_max: ui.png_max,
                lossless_off: ui.png_off,
                lossless_inactive_hint: "builtin.optimize is off in the active default preset; exports use standard encoding.",
                concurrent_exports_label: "Concurrent Compression Queue",
                concurrent_exports_desc: "Max images compressed simultaneously in background; shows corner thumbnail progress without blocking new captures",
                sec_builtin_plugins: "Built-in Plugins",
                sec_external_plugins: "External Plugins",
                external_empty: "No external plugins found in ~/.config/snap/plugins/",

                presets_intro: "Bind hotkeys or CLI commands to preset names. Opening a preset manages only the plugins inside it.",
                new_preset_btn: "New Preset",
                new_preset_title: "New Preset",
                preset_name_label: "Preset Name",
                preset_name_placeholder: "e.g. work",
                preset_name_hint: "Passed via --preset <name> or hotkey trigger",
                preset_plugins_header: "Plugins to Include (unchecked = zero load)",
                create_btn: "Create",
                cancel_btn: "Cancel",
                default_badge: "Default",
                set_default_btn: "Set Default",
                delete_btn: "Delete",
                included_header: "Included in This Preset",
                empty_preset_msg: "No plugins in this preset — pure region capture with zero plugins loaded",
                available_header: "Available Plugins to Add",
                remove_btn: "Remove",
                add_btn: "Add",
                preset_cli_prefix: "CLI Command",
                plugins_count_unit: "plugins",

                sec_system_default: "System Default",
                follow_system_label: ui.settings_lang_system,
                current_label: "Active",
                sec_languages: ui.settings_lang_label,

                about_tagline: v6.about_tagline,
                about_isolation_note: v6.about_isolation_note,
                sec_about_info: "Application Info",
                about_version_label: v6.about_version,
                about_arch_label: v6.about_arch,

                sec_permissions: "System Permissions",
                perm_screen_title: v6.about_perm_screen,
                perm_screen_desc: "Required · Capture screen, windows, and scrolling frames",
                perm_screen_restart_note: "Takes effect on next capture or Settings reopen",
                perm_access_title: v6.about_perm_access,
                perm_access_desc: "Optional · Only for Tab UI-element snap & auto-scroll",
                perm_granted: v6.about_perm_granted,
                perm_missing: v6.about_perm_missing,
                perm_authorize_btn: "Authorize…",
                perm_open_settings_btn: "Settings",
                perm_reveal_host_btn: "Reveal in Finder",
                perm_copy_path_btn: "Copy Path",
                perm_copied_feedback: "Copied",
            },
        }
    }
}

fn format_permissions_state(locale: Locale, probe: &PermissionsProbe) -> PermissionsState {
    let bin_str = probe.binary_path.to_string_lossy().into_owned();
    let (host_app_name, host_app_path, host_guidance, reveal_target_label) = match &probe.host_app {
        Some(host) if host.is_self_bundle => (
            Some(host.display_name.clone()),
            Some(host.bundle_path.to_string_lossy().into_owned()),
            None,
            None,
        ),
        Some(host) => {
            let name = &host.display_name;
            let guidance = match locale {
                Locale::ZhCn => format!(
                    "Snap 以轻量 CLI 方式由「{name}」启动，系统设置中不会显示 Snap。请在「辅助功能 / 设备控制和数据访问」中开启「{name}」（若同时通过终端与快捷键工具启动，两者均需开启）。"
                ),
                Locale::ZhHk | Locale::ZhMo => format!(
                    "Snap 以輕量 CLI 方式由「{name}」啟動，系統設定中不會顯示 Snap。請於「輔助使用 / 裝置控制與資料存取」中開啟「{name}」（若同時透過終端機與快捷鍵工具啟動，兩者皆須開啟）。"
                ),
                Locale::Ja => format!(
                    "Snap は軽量 CLI として「{name}」から起動されるため、システム設定に Snap は表示されません。「アクセシビリティ / デバイス制御とデータアクセス」で「{name}」を有効にしてください。"
                ),
                Locale::Ko | Locale::KoKp => format!(
                    "Snap은 경량 CLI로 \"{name}\"에서 실행되므로 시스템 설정에 Snap이 표시되지 않습니다. 손쉬운 사용 / 기기 제어 및 데이터 접근에서 \"{name}\"을(를) 켜 주세요."
                ),
                _ => format!(
                    "Snap runs as a lightweight CLI via \"{name}\", so macOS lists \"{name}\" instead of Snap. Enable \"{name}\" in Accessibility / Device Control & Data Access (enable each terminal or hotkey app you launch Snap from)."
                ),
            };
            let reveal_label = match locale {
                Locale::ZhCn => format!("在访达中显示 {name}"),
                Locale::ZhHk | Locale::ZhMo => format!("於 Finder 顯示 {name}"),
                Locale::Ja => format!("Finder で {name} を表示"),
                Locale::Ko | Locale::KoKp => format!("Finder에서 {name} 보기"),
                _ => format!("Reveal {name} in Finder"),
            };
            (
                Some(host.display_name.clone()),
                Some(host.bundle_path.to_string_lossy().into_owned()),
                Some(guidance),
                Some(reveal_label),
            )
        }
        None => {
            let guidance = match locale {
                Locale::ZhCn => format!(
                    "Snap 以独立 CLI 二进制运行（{bin_str}），系统设置中不会自动出现 Snap。请开启启动 Snap 的终端或快捷键应用，或点击「+」添加此路径。"
                ),
                Locale::ZhHk | Locale::ZhMo => format!(
                    "Snap 以獨立 CLI 二進位檔執行（{bin_str}），系統設定中不會自動出現 Snap。請開啟啟動 Snap 的終端機或快捷鍵 App，或點按「+」加入此路徑。"
                ),
                Locale::Ja => format!(
                    "Snap は単独 CLI バイナリ（{bin_str}）として実行されるため、システム設定に Snap は表示されません。Snap を起動するターミナルやランチャーを有効にするか、「+」からこのパスを追加してください。"
                ),
                Locale::Ko | Locale::KoKp => format!(
                    "Snap은 독립 CLI 바이너리({bin_str})로 실행되므로 시스템 설정에 Snap이 표시되지 않습니다. Snap을 실행하는 터미널/런처 앱을 켜거나 '+'로 이 경로를 추가하세요."
                ),
                _ => format!(
                    "Snap is running as a standalone CLI binary ({bin_str}), so macOS does not list Snap automatically. Enable the terminal or hotkey app that launches Snap, or click '+' to add this path."
                ),
            };
            let reveal_label = match locale {
                Locale::ZhCn => "在访达中显示 snap".to_string(),
                Locale::ZhHk | Locale::ZhMo => "於 Finder 顯示 snap".to_string(),
                Locale::Ja => "Finder で snap を表示".to_string(),
                Locale::Ko | Locale::KoKp => "Finder에서 snap 보기".to_string(),
                _ => "Reveal snap in Finder".to_string(),
            };
            (None, None, Some(guidance), Some(reveal_label))
        }
    };

    PermissionsState {
        screen_recording_granted: probe.screen_recording_granted,
        accessibility_granted: probe.accessibility_granted,
        host_app_name,
        host_app_path,
        binary_path: Some(bin_str),
        host_guidance,
        reveal_target_label,
    }
}

fn build_builtin_plugin_items(
    locale: Locale,
    ui: &UiStrings,
    v3: &V3UiStrings,
    v4: &V4UiStrings,
    v6: &V6UiStrings,
) -> Vec<PluginItem> {
    let desc = PluginDescriptions::for_locale(locale);
    ALL_BUILTIN_PLUGINS
        .iter()
        .map(|&id| match id {
            BUILTIN_CROSSHAIR => PluginItem {
                id: id.to_string(),
                title: v3.crosshair.to_string(),
                desc: desc.crosshair.to_string(),
                symbol: "scope",
                color: "cyan",
            },
            BUILTIN_ARROW => PluginItem {
                id: id.to_string(),
                title: ui.arrow.to_string(),
                desc: desc.arrow.to_string(),
                symbol: "arrow.up.right",
                color: "red",
            },
            BUILTIN_SHAPE => PluginItem {
                id: id.to_string(),
                title: v4.shape_annotate.to_string(),
                desc: desc.shape.to_string(),
                symbol: "rectangle.and.pencil.and.ellipsis",
                color: "orange",
            },
            BUILTIN_MARKER => PluginItem {
                id: id.to_string(),
                title: v6.marker_label.to_string(),
                desc: v6.marker_tip.to_string(),
                symbol: "paintbrush.pointed.fill",
                color: "yellow",
            },
            BUILTIN_COUNTER => PluginItem {
                id: id.to_string(),
                title: v6.counter_label.to_string(),
                desc: v6.counter_tip.to_string(),
                symbol: "number.circle.fill",
                color: "orange",
            },
            BUILTIN_TEXT => PluginItem {
                id: id.to_string(),
                title: v4.text_annotate.to_string(),
                desc: desc.text.to_string(),
                symbol: "textformat.alt",
                color: "pink",
            },
            BUILTIN_STICKER => PluginItem {
                id: id.to_string(),
                title: v4.sticker_annotate.to_string(),
                desc: desc.sticker.to_string(),
                symbol: "exclamationmark.bubble.fill",
                color: "orange",
            },
            BUILTIN_EMOJI => PluginItem {
                id: id.to_string(),
                title: v4.emoji_annotate.to_string(),
                desc: desc.emoji.to_string(),
                symbol: "face.smiling.inverse",
                color: "yellow",
            },
            BUILTIN_MOSAIC => PluginItem {
                id: id.to_string(),
                title: ui.mosaic.to_string(),
                desc: desc.mosaic.to_string(),
                symbol: "squareshape.split.3x3",
                color: "purple",
            },
            BUILTIN_HIGHLIGHT => PluginItem {
                id: id.to_string(),
                title: v3.highlight.to_string(),
                desc: desc.highlight.to_string(),
                symbol: "sun.max.fill",
                color: "yellow",
            },
            BUILTIN_LOUPE => PluginItem {
                id: id.to_string(),
                title: ui.loupe.to_string(),
                desc: desc.loupe.to_string(),
                symbol: "magnifyingglass",
                color: "blue",
            },
            BUILTIN_BACKDROP => PluginItem {
                id: id.to_string(),
                title: v6.backdrop_label.to_string(),
                desc: v6.backdrop_tip.to_string(),
                symbol: "photo.on.rectangle.angled",
                color: "indigo",
            },
            BUILTIN_ASPECT => PluginItem {
                id: id.to_string(),
                title: v6.aspect_label.to_string(),
                desc: v6.aspect_tip.to_string(),
                symbol: "aspectratio.fill",
                color: "blue",
            },
            BUILTIN_PIXEL_SNAP => PluginItem {
                id: id.to_string(),
                title: v6.pixel_snap_label.to_string(),
                desc: v6.pixel_snap_tip.to_string(),
                symbol: "viewfinder",
                color: "teal",
            },
            BUILTIN_OCR => PluginItem {
                id: id.to_string(),
                title: v4.ocr_label.to_string(),
                desc: desc.ocr.to_string(),
                symbol: "text.viewfinder",
                color: "cyan",
            },
            BUILTIN_SCROLL => PluginItem {
                id: id.to_string(),
                title: v4.scroll_label.to_string(),
                desc: desc.scroll.to_string(),
                symbol: "arrow.up.and.down.text.horizontal",
                color: "indigo",
            },
            BUILTIN_PIN => PluginItem {
                id: id.to_string(),
                title: ui.pin.to_string(),
                desc: desc.pin.to_string(),
                symbol: "pin.fill",
                color: "green",
            },
            BUILTIN_OPTIMIZE => PluginItem {
                id: id.to_string(),
                title: v6.optimize_label.to_string(),
                desc: v6.save_optimized_tip.to_string(),
                symbol: "arrow.down.right.and.arrow.up.left",
                color: "mint",
            },
            _ => PluginItem {
                id: id.to_string(),
                title: id.to_string(),
                desc: String::new(),
                symbol: "puzzlepiece.extension.fill",
                color: "indigo",
            },
        })
        .collect()
}

fn preset_display_title(name: &str, ui: &UiStrings) -> String {
    match name {
        "minimal" => format!("{} (minimal)", ui.preset_minimal),
        "mosaic" => format!("{} (mosaic)", ui.preset_mosaic),
        "full" => format!("{} (full)", ui.preset_full),
        other => other.to_string(),
    }
}

fn output_format_as_str(fmt: OutputFormat) -> &'static str {
    match fmt {
        OutputFormat::Png => "png",
        OutputFormat::Avif => "avif",
        OutputFormat::Webp => "webp",
    }
}

fn parse_output_format(raw: &str) -> Option<OutputFormat> {
    match raw {
        "png" => Some(OutputFormat::Png),
        "avif" => Some(OutputFormat::Avif),
        "webp" => Some(OutputFormat::Webp),
        _ => None,
    }
}

fn window_bg_as_str(mode: WindowBackgroundMode) -> &'static str {
    match mode {
        WindowBackgroundMode::Transparent => "transparent",
        WindowBackgroundMode::WithWallpaper => "with_wallpaper",
    }
}

fn parse_window_bg(raw: &str) -> Option<WindowBackgroundMode> {
    match raw {
        "transparent" => Some(WindowBackgroundMode::Transparent),
        "with_wallpaper" => Some(WindowBackgroundMode::WithWallpaper),
        _ => None,
    }
}

// MARK: - Stateful Bridge Context

struct SettingsBridgeState {
    cfg: SnapConfig,
    config_mtime: Option<SystemTime>,
    external_plugins: Vec<ExternalPluginManifest>,
    active_locale: Locale,
    preset_create_error: Option<String>,
    persist_to_disk: bool,
    cached_perms: Option<PermissionsProbe>,
}

impl SettingsBridgeState {
    fn new(
        cfg: SnapConfig,
        config_mtime: Option<SystemTime>,
        external_plugins: Vec<ExternalPluginManifest>,
        active_locale: Locale,
        persist_to_disk: bool,
    ) -> Self {
        Self {
            cfg,
            config_mtime,
            external_plugins,
            active_locale,
            preset_create_error: None,
            persist_to_disk,
            cached_perms: None,
        }
    }

    fn perms_mut(&mut self) -> &mut PermissionsProbe {
        self.cached_perms.get_or_insert_with(PermissionsProbe::live)
    }

    fn effective_locale(&self) -> Locale {
        match self.cfg.lang {
            LangPref::Fixed(loc) => loc,
            LangPref::System => detect_system_locale(),
        }
    }

    fn persist(&mut self) {
        if self.persist_to_disk {
            let _ = save_config(&self.cfg);
            self.config_mtime = main_config_mtime();
        }
        self.active_locale = self.effective_locale();
    }

    fn build_snapshot(&self, perms: &PermissionsProbe) -> SettingsSnapshot {
        let loc = self.active_locale;
        let ui = UiStrings::for_locale(loc);
        let v3 = V3UiStrings::for_locale(loc);
        let v4 = V4UiStrings::for_locale(loc);
        let v6 = V6UiStrings::for_locale(loc);
        let copy = SettingsCopy::for_locale(loc, &ui, &v6);

        let builtin_plugins = build_builtin_plugin_items(loc, &ui, &v3, &v4, &v6);
        let external_plugins: Vec<PluginItem> = self
            .external_plugins
            .iter()
            .map(|ext| PluginItem {
                id: ext.id.clone(),
                title: ext.localized_name(loc).to_string(),
                desc: ext.command.clone(),
                symbol: "puzzlepiece.extension.fill",
                color: "indigo",
            })
            .collect();

        let mut ordered_names: Vec<String> = Vec::with_capacity(self.cfg.presets.len());
        for builtin in ["minimal", "mosaic", "full"] {
            if self.cfg.presets.contains_key(builtin) {
                ordered_names.push(builtin.to_string());
            }
        }
        let mut custom_names: Vec<String> = self
            .cfg
            .presets
            .keys()
            .filter(|k| !is_builtin_preset_name(k))
            .cloned()
            .collect();
        custom_names.sort();
        ordered_names.extend(custom_names);

        let presets: Vec<PresetItem> = ordered_names
            .into_iter()
            .filter_map(|name| {
                let p = self.cfg.presets.get(&name)?;
                Some(PresetItem {
                    display_title: preset_display_title(&name, &ui),
                    is_builtin: is_builtin_preset_name(&name),
                    is_default: self.cfg.default_preset == name,
                    plugins: p.plugins.clone(),
                    name,
                })
            })
            .collect();

        let enabled_in_default_preset = self
            .cfg
            .presets
            .get(&self.cfg.default_preset)
            .is_some_and(|p| p.plugins.iter().any(|id| id == BUILTIN_OPTIMIZE));

        let (follow_system, fixed_locale) = match self.cfg.lang {
            LangPref::System => (true, None),
            LangPref::Fixed(fixed) => (false, Some(fixed.as_str())),
        };

        let locales = Locale::ALL
            .iter()
            .map(|&l| LocaleItem {
                code: l.as_str(),
                native_name: l.native_name(),
            })
            .collect();

        SettingsSnapshot {
            window_title: ui.settings_title.to_string(),
            app_name: "Snap".to_string(),
            app_subtitle: ui.settings_nonresident_badge.to_string(),
            config_path: "~/.config/snap/config.json".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            architecture: format!("{} ({})", std::env::consts::ARCH, std::env::consts::OS),
            active_locale: loc.as_str().to_string(),
            active_locale_native: loc.native_name().to_string(),
            copy,
            general: GeneralState {
                output_format: output_format_as_str(self.cfg.output_format),
                downscale_retina_2x: self.cfg.downscale_retina_2x,
                add_1px_border: self.cfg.add_1px_border,
                window_background: window_bg_as_str(self.cfg.window_background),
                capture_mode: self.cfg.capture_mode.as_str(),
                save_capture_history: self.cfg.save_capture_history,
                show_hover_settings_hint: self.cfg.show_hover_settings_hint,
                warm_standby: self.cfg.warm_standby,
            },
            after_capture: AfterCaptureState {
                open_editor: self.cfg.after_capture.open_editor,
                copy_to_clipboard: self.cfg.after_capture.copy_to_clipboard,
                save_to_disk: self.cfg.after_capture.save_to_disk,
                pin_to_screen: self.cfg.after_capture.pin_to_screen,
            },
            optimize: OptimizeState {
                lossless_level: self.cfg.lossless_png.as_str(),
                enabled_in_default_preset,
                max_concurrent_exports: self.cfg.max_concurrent_exports.clamp(1, 6),
            },
            builtin_plugins,
            external_plugins,
            presets,
            language: LanguageState {
                follow_system,
                fixed_locale,
                locales,
            },
            permissions: format_permissions_state(loc, perms),
            preset_create_error: self.preset_create_error.clone(),
        }
    }

    fn apply_action(&mut self, action: SettingsAction, allow_side_effects: bool) {
        self.preset_create_error = None;
        let static_action = match action.kind.as_str() {
            "set_output_format" => Some("set_output_format"),
            "set_retina_downscale" => Some("set_retina_downscale"),
            "set_border_1px" => Some("set_border_1px"),
            "set_window_background" => Some("set_window_background"),
            "set_capture_mode" => Some("set_capture_mode"),
            "set_save_history" => Some("set_save_history"),
            "open_history" => Some("open_history"),
            "set_hover_hint" => Some("set_hover_hint"),
            "set_warm_standby" => Some("set_warm_standby"),
            "set_after_open_editor" => Some("set_after_open_editor"),
            "set_after_copy" => Some("set_after_copy"),
            "set_after_save" => Some("set_after_save"),
            "set_after_pin" => Some("set_after_pin"),
            "set_lossless_level" => Some("set_lossless_level"),
            "set_max_concurrent_exports" => Some("set_max_concurrent_exports"),
            "set_language" => Some("set_language"),
            "set_default_preset" => Some("set_default_preset"),
            "create_preset" => Some("create_preset"),
            "delete_preset" => Some("delete_preset"),
            "toggle_preset_plugin" => Some("toggle_preset_plugin"),
            "open_permission_settings" => Some("open_permission_settings"),
            _ => None,
        };
        if let Some(name) = static_action {
            crate::telemetry::track(crate::telemetry::TelemetryEvent::SettingsChanged {
                action: name,
            });
        }
        match action.kind.as_str() {
            "set_output_format" => {
                if let Some(raw) = action.value.as_ref().and_then(serde_json::Value::as_str)
                    && let Some(fmt) = parse_output_format(raw)
                {
                    self.cfg.output_format = fmt;
                    self.persist();
                }
            }
            "set_retina_downscale" => {
                if let Some(v) = action.flag {
                    self.cfg.downscale_retina_2x = v;
                    self.persist();
                }
            }
            "set_border_1px" => {
                if let Some(v) = action.flag {
                    self.cfg.add_1px_border = v;
                    self.persist();
                }
            }
            "set_window_background" => {
                if let Some(raw) = action.value.as_ref().and_then(serde_json::Value::as_str)
                    && let Some(mode) = parse_window_bg(raw)
                {
                    self.cfg.window_background = mode;
                    self.persist();
                }
            }
            "set_capture_mode" => {
                if let Some(raw) = action.value.as_ref().and_then(serde_json::Value::as_str)
                    && let Some(mode) = CaptureMode::parse(raw)
                {
                    self.cfg.capture_mode = mode;
                    self.persist();
                }
            }
            "set_save_history" => {
                if let Some(v) = action.flag {
                    self.cfg.save_capture_history = v;
                    self.persist();
                }
            }
            "open_history" => {
                if allow_side_effects
                    && let Ok(exe) = std::env::current_exe()
                    && let Ok(child) = std::process::Command::new(exe).arg("history").spawn()
                {
                    crate::export_queue::reap_detached_child(child);
                }
            }
            "set_hover_hint" => {
                if let Some(v) = action.flag {
                    self.cfg.show_hover_settings_hint = v;
                    self.persist();
                }
            }
            "set_warm_standby" => {
                let enabled = action
                    .flag
                    .or_else(|| action.value.as_ref().and_then(serde_json::Value::as_bool));
                if let Some(v) = enabled {
                    self.cfg.warm_standby = v;
                    self.persist();
                    if allow_side_effects {
                        if v {
                            crate::warm::spawn_warm_standby_detached();
                        } else {
                            crate::warm::shutdown_warm_standby();
                        }
                    }
                }
            }
            "set_after_open_editor" => {
                if let Some(v) = action.flag {
                    self.cfg.after_capture.open_editor = v;
                    self.persist();
                }
            }
            "set_after_copy" => {
                if let Some(v) = action.flag {
                    self.cfg.after_capture.copy_to_clipboard = v;
                    self.persist();
                }
            }
            "set_after_save" => {
                if let Some(v) = action.flag {
                    self.cfg.after_capture.save_to_disk = v;
                    self.persist();
                }
            }
            "set_after_pin" => {
                if let Some(v) = action.flag {
                    self.cfg.after_capture.pin_to_screen = v;
                    self.persist();
                }
            }
            "set_lossless_level" => {
                if let Some(raw) = action.value.as_ref().and_then(serde_json::Value::as_str)
                    && let Some(lvl) = LosslessLevel::parse(raw)
                {
                    self.cfg.lossless_png = lvl;
                    self.persist();
                }
            }
            "set_max_concurrent_exports" => {
                let parsed = action.value.as_ref().and_then(|v| {
                    v.as_u64()
                        .and_then(|n| usize::try_from(n).ok())
                        .or_else(|| v.as_str().and_then(|s| s.trim().parse::<usize>().ok()))
                });
                if let Some(n) = parsed {
                    self.cfg.max_concurrent_exports = n.clamp(1, 6);
                    self.persist();
                }
            }
            "create_preset" => {
                let name = action.name.unwrap_or_default();
                let plugins = action.plugins.unwrap_or_default();
                match self.cfg.create_preset(&name, plugins) {
                    Ok(_) => self.persist(),
                    Err(_) => {
                        self.preset_create_error =
                            Some(new_preset_invalid_error(self.active_locale).to_string());
                    }
                }
            }
            "set_default_preset" => {
                if let Some(name) = action.name
                    && self.cfg.presets.contains_key(&name)
                {
                    self.cfg.default_preset = name;
                    self.persist();
                }
            }
            "delete_preset" => {
                if let Some(name) = action.name
                    && self.cfg.delete_preset(&name)
                {
                    self.persist();
                }
            }
            "add_preset_plugin" => {
                if let (Some(preset), Some(plugin_id)) = (action.preset, action.plugin_id)
                    && self.cfg.add_plugin_to_preset(&preset, &plugin_id)
                {
                    self.persist();
                }
            }
            "remove_preset_plugin" => {
                if let (Some(preset), Some(plugin_id)) = (action.preset, action.plugin_id)
                    && self.cfg.remove_plugin_from_preset(&preset, &plugin_id)
                {
                    self.persist();
                }
            }
            "set_lang_system" => {
                if let Some(follow) = action.flag {
                    self.cfg.lang = if follow {
                        LangPref::System
                    } else {
                        LangPref::Fixed(self.effective_locale())
                    };
                    self.persist();
                }
            }
            "set_locale" => {
                if let Some(code) = action.code.as_deref()
                    && let Some(loc) = Locale::parse_tag(code)
                {
                    self.cfg.lang = LangPref::Fixed(loc);
                    self.persist();
                }
            }
            "request_screen_recording" => {
                if allow_side_effects {
                    let _ = crate::pal::macos::open_screen_recording_permission_flow();
                }
            }
            "request_accessibility" => {
                if allow_side_effects {
                    let _ = crate::pal::macos::open_accessibility_permission_flow();
                }
            }
            "reveal_permission_target" => {
                if allow_side_effects {
                    let target = self.perms_mut().target_path();
                    crate::pal::macos::reveal_in_finder(&target);
                }
            }
            "copy_permission_path" => {
                if allow_side_effects {
                    let target = self.perms_mut().target_path();
                    let _ = crate::pal::copy_text_to_clipboard(&target.to_string_lossy());
                }
            }
            "refresh_state" => {
                if allow_side_effects {
                    let disk_mtime = main_config_mtime();
                    if disk_mtime != self.config_mtime {
                        self.cfg = load_config();
                        self.config_mtime = disk_mtime;
                        self.active_locale = self.effective_locale();
                        self.external_plugins = scan_external_plugins();
                    }
                }
            }
            "window_will_close" => {
                self.persist();
            }
            _ => {}
        }
    }
}

unsafe extern "C" fn on_swift_action(ctx: *mut c_void, action_json: *const c_char) -> *mut c_char {
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if ctx.is_null() || action_json.is_null() {
            return std::ptr::null_mut();
        }
        // SAFETY: `ctx` points to `SettingsBridgeState` alive for the entire duration of
        // `snap_settings_ui_run`, invoked synchronously on the macOS main thread.
        let state = unsafe { &mut *(ctx.cast::<SettingsBridgeState>()) };
        // SAFETY: `action_json` is a valid NUL-terminated UTF-8 C string from Swift's `withCString`.
        let raw = unsafe { CStr::from_ptr(action_json) };
        let mut kind_str = String::new();
        let prev_mtime = state.config_mtime;
        if let Ok(text) = raw.to_str()
            && let Ok(action) = serde_json::from_str::<SettingsAction>(text)
        {
            kind_str.clone_from(&action.kind);
            state.apply_action(action, true);
        }

        // 仅在显式刷新或权限按钮触发时查询 TCC 布尔位, 常规配置切换零进程树遍历与零冗余权限查询
        let perms_changed = match kind_str.as_str() {
            "refresh_state" | "request_screen_recording" | "request_accessibility" => {
                state.perms_mut().refresh_flags()
            }
            "window_will_close"
            | "open_history"
            | "reveal_permission_target"
            | "copy_permission_path" => return std::ptr::null_mut(),
            _ => false,
        };
        if kind_str == "refresh_state" && !perms_changed && state.config_mtime == prev_mtime {
            return std::ptr::null_mut();
        }

        let perms = state.perms_mut().clone();
        let snapshot = state.build_snapshot(&perms);
        let Ok(json) = serde_json::to_string(&snapshot) else {
            return std::ptr::null_mut();
        };
        match CString::new(json) {
            Ok(cstr) => cstr.into_raw(),
            Err(_) => std::ptr::null_mut(),
        }
    }));
    res.unwrap_or(std::ptr::null_mut())
}

unsafe extern "C" fn free_rust_cstring(ptr: *mut c_char) {
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if ptr.is_null() {
            return;
        }
        // SAFETY: `ptr` was allocated by `CString::into_raw` in `on_swift_action`.
        let _ = unsafe { CString::from_raw(ptr) };
    }));
}

fn install_settings_menu(mtm: MainThreadMarker, app: &NSApplication, locale: Locale) {
    let main_menu = NSMenu::new(mtm);
    let (close_t, quit_t, edit_t, undo_t, cut_t, copy_t, paste_t, select_all_t) = if locale.is_zh()
    {
        (
            "关闭窗口",
            "退出 Snap 设置",
            "编辑",
            "撤销",
            "剪切",
            "拷贝",
            "粘贴",
            "全选",
        )
    } else {
        (
            "Close Window",
            "Quit Snap Settings",
            "Edit",
            "Undo",
            "Cut",
            "Copy",
            "Paste",
            "Select All",
        )
    };

    let app_menu_item = NSMenuItem::new(mtm);
    let app_menu = NSMenu::new(mtm);
    // SAFETY: Standard AppKit responder-chain selectors. `Cmd+Q` 统一走 `performClose:` 确保落盘与清理钩子执行.
    unsafe {
        let close_item = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(close_t),
            Some(sel!(performClose:)),
            &NSString::from_str("w"),
        );
        app_menu.addItem(&close_item);
        let quit_item = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(quit_t),
            Some(sel!(performClose:)),
            &NSString::from_str("q"),
        );
        app_menu.addItem(&quit_item);
    }
    app_menu_item.setSubmenu(Some(&app_menu));
    main_menu.addItem(&app_menu_item);

    let edit_menu_item = NSMenuItem::new(mtm);
    let edit_menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(edit_t));
    // SAFETY: Standard AppKit responder-chain selectors for TextField Cut/Copy/Paste/Undo/Select All.
    unsafe {
        for (title, action, key) in [
            (undo_t, sel!(undo:), "z"),
            (cut_t, sel!(cut:), "x"),
            (copy_t, sel!(copy:), "c"),
            (paste_t, sel!(paste:), "v"),
            (select_all_t, sel!(selectAll:), "a"),
        ] {
            let item = NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(title),
                Some(action),
                &NSString::from_str(key),
            );
            edit_menu.addItem(&item);
        }
    }
    edit_menu_item.setSubmenu(Some(&edit_menu));
    main_menu.addItem(&edit_menu_item);

    app.setMainMenu(Some(&main_menu));
}

/// 启动原生 macOS Apple SwiftUI 偏好设置窗口 (`NavigationSplitView` + `.formStyle(.grouped)` + 原生 `.toolbar`, 关闭即退出).
pub fn run_settings_window_macos(initial_locale: Locale) -> Result<(), String> {
    let mtm = MainThreadMarker::new()
        .ok_or_else(|| "Snap settings must run on macOS main thread".to_string())?;
    let cfg = load_config();
    let effective = resolve_locale(None);
    let loc = if initial_locale == effective {
        effective
    } else {
        initial_locale
    };

    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    crate::pal::macos::install_macos_app_icon(mtm);
    install_settings_menu(mtm, &app, loc);

    let mut state =
        SettingsBridgeState::new(cfg, main_config_mtime(), scan_external_plugins(), loc, true);
    let initial_perms = state.perms_mut().clone();
    let initial_snapshot = state.build_snapshot(&initial_perms);
    let initial_json = serde_json::to_string(&initial_snapshot)
        .map_err(|e| format!("failed to serialize settings snapshot: {e}"))?;
    let initial_cstr = CString::new(initial_json)
        .map_err(|e| format!("settings snapshot contains NUL byte: {e}"))?;

    // SAFETY: `initial_cstr` and `state` live on the stack for the entire synchronous call
    // to `snap_settings_ui_run`, which runs on the macOS main thread.
    let rc = unsafe {
        snap_settings_ui_run(
            initial_cstr.as_ptr(),
            on_swift_action,
            free_rust_cstring,
            (&raw mut state).cast::<c_void>(),
        )
    };
    match rc {
        0 => Ok(()),
        1 => Err("Snap native macOS Settings requires macOS 14.0 or later".to_string()),
        code => Err(format!(
            "Snap native macOS Settings UI failed to initialize (code {code})"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_probe(host: Option<TccHostApp>) -> PermissionsProbe {
        PermissionsProbe {
            screen_recording_granted: true,
            accessibility_granted: false,
            host_app: host,
            binary_path: PathBuf::from("/usr/local/bin/snap"),
        }
    }

    fn has_cjk(s: &str) -> bool {
        s.chars()
            .any(|ch| matches!(ch as u32, 0x3000..=0x30FF | 0x3400..=0x9FFF | 0xF900..=0xFAFF | 0xAC00..=0xD7AF))
    }

    #[test]
    fn snapshot_includes_all_18_builtin_plugins_and_expected_camel_case_keys() {
        let cfg = SnapConfig {
            lang: LangPref::Fixed(Locale::En),
            ..SnapConfig::default()
        };
        let state = SettingsBridgeState::new(cfg, None, Vec::new(), Locale::En, false);
        let probe = sample_probe(Some(TccHostApp {
            display_name: "Ghostty.app".to_string(),
            bundle_path: PathBuf::from("/Applications/Ghostty.app"),
            is_self_bundle: false,
        }));
        let snap = state.build_snapshot(&probe);
        assert_eq!(snap.builtin_plugins.len(), ALL_BUILTIN_PLUGINS.len());
        assert!(
            snap.builtin_plugins
                .iter()
                .any(|p| p.id == BUILTIN_OPTIMIZE),
            "builtin.optimize must appear in builtinPlugins"
        );
        assert!(
            !snap.optimize.enabled_in_default_preset,
            "default minimal preset intentionally excludes builtin.optimize"
        );

        let val = serde_json::to_value(&snap).expect("serialize snapshot");
        assert!(val["general"]["downscaleRetina2x"].is_boolean());
        assert!(val["general"]["add1pxBorder"].is_boolean());
        assert_eq!(val["general"]["warmStandby"], true);
        assert!(val["copy"]["border1pxLabel"].is_string());
        assert!(val["copy"]["border1pxDesc"].is_string());
        assert_eq!(val["optimize"]["losslessLevel"], "balanced");
        assert_eq!(val["optimize"]["maxConcurrentExports"], 3);
        assert_eq!(val["permissions"]["hostAppName"], "Ghostty.app");

        // English snapshot copy & permissions guidance must contain zero CJK characters
        // (exclude `language.locales` native names which intentionally list each language in its native script).
        let copy_json = serde_json::to_string(&snap.copy).expect("serialize copy");
        assert!(
            !has_cjk(&copy_json),
            "English SettingsCopy must contain zero CJK: {copy_json}"
        );
        let perm_json = serde_json::to_string(&snap.permissions).expect("serialize permissions");
        assert!(
            !has_cjk(&perm_json),
            "English PermissionsState must contain zero CJK: {perm_json}"
        );
        assert!(
            snap.permissions
                .host_guidance
                .as_deref()
                .is_some_and(|g| g.contains("Ghostty.app"))
        );
    }

    #[test]
    fn zh_cn_permissions_guidance_names_detected_host_app_and_handles_standalone_fallback() {
        let with_host = format_permissions_state(
            Locale::ZhCn,
            &sample_probe(Some(TccHostApp {
                display_name: "Karabiner-Console-User-Server.app".to_string(),
                bundle_path: PathBuf::from(
                    "/Library/Application Support/org.pqrs/Karabiner-Elements/Karabiner-Console-User-Server.app",
                ),
                is_self_bundle: false,
            })),
        );
        let guidance = with_host.host_guidance.expect("guidance for host app");
        assert!(guidance.contains("Karabiner-Console-User-Server.app"));
        assert!(guidance.contains("设备控制和数据访问"));
        assert_eq!(
            with_host.reveal_target_label.as_deref(),
            Some("在访达中显示 Karabiner-Console-User-Server.app")
        );

        let standalone = format_permissions_state(Locale::ZhCn, &sample_probe(None));
        let fallback_guidance = standalone.host_guidance.expect("guidance for standalone");
        assert!(fallback_guidance.contains("/usr/local/bin/snap"));
    }

    #[test]
    fn action_dispatch_mutates_lossless_format_presets_and_language() {
        let cfg = SnapConfig {
            lang: LangPref::Fixed(Locale::En),
            ..SnapConfig::default()
        };
        let mut state = SettingsBridgeState::new(cfg, None, Vec::new(), Locale::En, false);

        state.apply_action(
            serde_json::from_str(r#"{"type":"set_lossless_level","value":"max"}"#).unwrap(),
            false,
        );
        assert_eq!(state.cfg.lossless_png, LosslessLevel::Max);

        state.apply_action(
            serde_json::from_str(r#"{"type":"set_max_concurrent_exports","value":6}"#).unwrap(),
            false,
        );
        assert_eq!(state.cfg.max_concurrent_exports, 6);
        let snap_6 = state.build_snapshot(&sample_probe(None));
        assert_eq!(snap_6.optimize.max_concurrent_exports, 6);

        // Out-of-range values clamp cleanly into 1..=6.
        state.apply_action(
            serde_json::from_str(r#"{"type":"set_max_concurrent_exports","value":0}"#).unwrap(),
            false,
        );
        assert_eq!(state.cfg.max_concurrent_exports, 1);
        state.apply_action(
            serde_json::from_str(r#"{"type":"set_max_concurrent_exports","value":99}"#).unwrap(),
            false,
        );
        assert_eq!(state.cfg.max_concurrent_exports, 6);

        state.apply_action(
            serde_json::from_str(r#"{"type":"set_output_format","value":"avif"}"#).unwrap(),
            false,
        );
        assert_eq!(state.cfg.output_format, OutputFormat::Avif);

        state.apply_action(
            serde_json::from_str(r#"{"type":"set_window_background","value":"with_wallpaper"}"#)
                .unwrap(),
            false,
        );
        assert_eq!(
            state.cfg.window_background,
            WindowBackgroundMode::WithWallpaper
        );
        state.apply_action(
            serde_json::from_str(r#"{"type":"set_capture_mode","value":"freeze"}"#).unwrap(),
            false,
        );
        assert_eq!(state.cfg.capture_mode, CaptureMode::Freeze);
        state.apply_action(
            serde_json::from_str(r#"{"type":"set_capture_mode","value":"live"}"#).unwrap(),
            false,
        );
        assert_eq!(state.cfg.capture_mode, CaptureMode::Live);

        state.apply_action(
            serde_json::from_str(r#"{"type":"set_warm_standby","flag":false}"#).unwrap(),
            false,
        );
        assert!(!state.cfg.warm_standby);
        state.apply_action(
            serde_json::from_str(r#"{"type":"set_warm_standby","value":true}"#).unwrap(),
            false,
        );
        assert!(state.cfg.warm_standby);

        state.apply_action(
            serde_json::from_str(
                r#"{"type":"create_preset","name":"work","plugins":["builtin.optimize"]}"#,
            )
            .unwrap(),
            false,
        );
        assert!(state.preset_create_error.is_none());
        assert!(state.cfg.presets.contains_key("work"));

        // Duplicate preset name surfaces inline validation error.
        state.apply_action(
            serde_json::from_str(r#"{"type":"create_preset","name":"work","plugins":[]}"#).unwrap(),
            false,
        );
        assert!(state.preset_create_error.is_some());

        // Switching default preset to full enables optimize; switching back to minimal disables it.
        state.apply_action(
            serde_json::from_str(r#"{"type":"set_default_preset","name":"full"}"#).unwrap(),
            false,
        );
        let snap_full = state.build_snapshot(&sample_probe(None));
        assert!(snap_full.optimize.enabled_in_default_preset);

        state.apply_action(
            serde_json::from_str(r#"{"type":"set_default_preset","name":"minimal"}"#).unwrap(),
            false,
        );
        let snap_min = state.build_snapshot(&sample_probe(None));
        assert!(!snap_min.optimize.enabled_in_default_preset);
    }
}
