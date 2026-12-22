//! 本地可编程埋点 SDK 伏笔层 (零网络请求、零磁盘写入、零用户隐私数据)。
//!
//! 设计原则:
//! - **默认空发送 (`NoopTelemetrySink`)**: 完整构建强类型事件与 SDK 请求参数
//!   [`TelemetrySdkPayload`], 仅执行本地假发送 (no-op), 严禁发起任何网络请求或写盘。
//! - **可编程替换**: 未来接入真实埋点服务时, 仅需在入口调用 [`set_sink`] 注入实现了
//!   [`TelemetrySink`] trait 的 SDK 适配器, 所有业务埋点处无需改动。
//! - **编译期零 PII 约束**: [`TelemetryValue`] 刻意不提供任意 `String` 变体, 只接受
//!   `&'static str`、布尔值与数值指标, 从类型系统杜绝截图内容、OCR 文本、路径、
//!   自定义预设名或错误正文外泄。

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::i18n::Locale;

/// 埋点属性值 (仅允许编译期静态字符串与标量数值, 杜绝动态 PII 字符串混入)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TelemetryValue {
    Str(&'static str),
    Int(i64),
    UInt(u64),
    Bool(bool),
}

/// 准备交给未来埋点 SDK 接口的标准化参数包。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelemetrySdkPayload {
    /// 事件唯一标识 (如 `"snap.session.exported"`).
    pub event: &'static str,
    /// UTC 毫秒时间戳。
    pub timestamp_ms: u64,
    /// 当前进程生命周期内的临时会话 ID (非设备指纹, 重启即重置)。
    pub session_id: String,
    /// 应用语义版本号 (`CARGO_PKG_VERSION`)。
    pub app_version: &'static str,
    /// 操作系统 (`std::env::consts::OS`)。
    pub os: &'static str,
    /// CPU 架构 (`std::env::consts::ARCH`)。
    pub arch: &'static str,
    /// 当前界面语种标签 (BCP-47)。
    pub locale: &'static str,
    /// 事件结构化属性列表。
    pub properties: Vec<(&'static str, TelemetryValue)>,
}

/// 强类型业务埋点事件定义。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TelemetryEvent {
    CliInvoked {
        command: &'static str,
        json: bool,
        quick: bool,
        preset_kind: &'static str,
    },
    WarmDispatch {
        outcome: &'static str,
    },
    HeadlessCapture {
        mode: &'static str,
        format: &'static str,
        bytes: u64,
        duration_ms: u64,
        ok: bool,
    },
    SessionOpened {
        launch_mode: &'static str,
        wake_ms: u64,
        monitor_count: u64,
    },
    SessionCancelled {
        stage: &'static str,
        duration_ms: u64,
    },
    SessionExported {
        action: &'static str,
        format: &'static str,
        lossless: &'static str,
        width_px: u64,
        height_px: u64,
        annotations: u64,
        shape: &'static str,
        has_backdrop: bool,
        border_1px: bool,
        duration_ms: u64,
    },
    QuickCaptured {
        copied: bool,
        saved: bool,
        pinned: bool,
        format: &'static str,
        duration_ms: u64,
    },
    ToolCommitted {
        tool_id: &'static str,
    },
    OcrCompleted {
        chars: u64,
        lines: u64,
        duration_ms: u64,
        ok: bool,
    },
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    PinLifecycle {
        action: &'static str,
        lifetime_ms: u64,
    },
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    ScrollFinished {
        action: &'static str,
        height_px: u64,
        auto_scroll: bool,
        duration_ms: u64,
    },
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    SettingsChanged {
        action: &'static str,
    },
    ExportJobCompleted {
        format: &'static str,
        lossless: &'static str,
        saved_pct: i64,
        duration_ms: u64,
        ok: bool,
    },
    ErrorOccurred {
        code: &'static str,
    },
}

impl TelemetryEvent {
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::CliInvoked { .. } => "snap.cli.invoked",
            Self::WarmDispatch { .. } => "snap.warm.dispatch",
            Self::HeadlessCapture { .. } => "snap.headless.capture",
            Self::SessionOpened { .. } => "snap.session.opened",
            Self::SessionCancelled { .. } => "snap.session.cancelled",
            Self::SessionExported { .. } => "snap.session.exported",
            Self::QuickCaptured { .. } => "snap.session.quick_captured",
            Self::ToolCommitted { .. } => "snap.tool.committed",
            Self::OcrCompleted { .. } => "snap.ocr.completed",
            Self::PinLifecycle { .. } => "snap.pin.lifecycle",
            Self::ScrollFinished { .. } => "snap.scroll.finished",
            Self::SettingsChanged { .. } => "snap.settings.changed",
            Self::ExportJobCompleted { .. } => "snap.export_job.completed",
            Self::ErrorOccurred { .. } => "snap.error.occurred",
        }
    }

    #[must_use]
    pub fn into_properties(self) -> Vec<(&'static str, TelemetryValue)> {
        match self {
            Self::CliInvoked {
                command,
                json,
                quick,
                preset_kind,
            } => vec![
                ("command", TelemetryValue::Str(command)),
                ("json", TelemetryValue::Bool(json)),
                ("quick", TelemetryValue::Bool(quick)),
                ("preset_kind", TelemetryValue::Str(preset_kind)),
            ],
            Self::WarmDispatch { outcome } => vec![("outcome", TelemetryValue::Str(outcome))],
            Self::HeadlessCapture {
                mode,
                format,
                bytes,
                duration_ms,
                ok,
            } => vec![
                ("mode", TelemetryValue::Str(mode)),
                ("format", TelemetryValue::Str(format)),
                ("bytes", TelemetryValue::UInt(bytes)),
                ("duration_ms", TelemetryValue::UInt(duration_ms)),
                ("ok", TelemetryValue::Bool(ok)),
            ],
            Self::SessionOpened {
                launch_mode,
                wake_ms,
                monitor_count,
            } => vec![
                ("launch_mode", TelemetryValue::Str(launch_mode)),
                ("wake_ms", TelemetryValue::UInt(wake_ms)),
                ("monitor_count", TelemetryValue::UInt(monitor_count)),
            ],
            Self::SessionCancelled { stage, duration_ms } => vec![
                ("stage", TelemetryValue::Str(stage)),
                ("duration_ms", TelemetryValue::UInt(duration_ms)),
            ],
            Self::SessionExported {
                action,
                format,
                lossless,
                width_px,
                height_px,
                annotations,
                shape,
                has_backdrop,
                border_1px,
                duration_ms,
            } => vec![
                ("action", TelemetryValue::Str(action)),
                ("format", TelemetryValue::Str(format)),
                ("lossless", TelemetryValue::Str(lossless)),
                ("width_bucket", TelemetryValue::Str(dim_bucket(width_px))),
                ("height_bucket", TelemetryValue::Str(dim_bucket(height_px))),
                ("annotations", TelemetryValue::UInt(annotations)),
                ("shape", TelemetryValue::Str(shape)),
                ("has_backdrop", TelemetryValue::Bool(has_backdrop)),
                ("border_1px", TelemetryValue::Bool(border_1px)),
                ("duration_ms", TelemetryValue::UInt(duration_ms)),
            ],
            Self::QuickCaptured {
                copied,
                saved,
                pinned,
                format,
                duration_ms,
            } => vec![
                ("copied", TelemetryValue::Bool(copied)),
                ("saved", TelemetryValue::Bool(saved)),
                ("pinned", TelemetryValue::Bool(pinned)),
                ("format", TelemetryValue::Str(format)),
                ("duration_ms", TelemetryValue::UInt(duration_ms)),
            ],
            Self::ToolCommitted { tool_id } => vec![("tool_id", TelemetryValue::Str(tool_id))],
            Self::OcrCompleted {
                chars,
                lines,
                duration_ms,
                ok,
            } => vec![
                ("chars", TelemetryValue::UInt(chars)),
                ("lines", TelemetryValue::UInt(lines)),
                ("duration_ms", TelemetryValue::UInt(duration_ms)),
                ("ok", TelemetryValue::Bool(ok)),
            ],
            Self::PinLifecycle {
                action,
                lifetime_ms,
            } => vec![
                ("action", TelemetryValue::Str(action)),
                ("lifetime_ms", TelemetryValue::UInt(lifetime_ms)),
            ],
            Self::ScrollFinished {
                action,
                height_px,
                auto_scroll,
                duration_ms,
            } => vec![
                ("action", TelemetryValue::Str(action)),
                ("height_bucket", TelemetryValue::Str(dim_bucket(height_px))),
                ("auto_scroll", TelemetryValue::Bool(auto_scroll)),
                ("duration_ms", TelemetryValue::UInt(duration_ms)),
            ],
            Self::SettingsChanged { action } => vec![("action", TelemetryValue::Str(action))],
            Self::ExportJobCompleted {
                format,
                lossless,
                saved_pct,
                duration_ms,
                ok,
            } => vec![
                ("format", TelemetryValue::Str(format)),
                ("lossless", TelemetryValue::Str(lossless)),
                ("saved_pct", TelemetryValue::Int(saved_pct)),
                ("duration_ms", TelemetryValue::UInt(duration_ms)),
                ("ok", TelemetryValue::Bool(ok)),
            ],
            Self::ErrorOccurred { code } => vec![("code", TelemetryValue::Str(code))],
        }
    }
}

/// 将像素尺寸粗粒化为区间标签, 避免暴露精确显示器分辨率或窗口几何特征。
#[must_use]
const fn dim_bucket(px: u64) -> &'static str {
    match px {
        0 => "0",
        1..=256 => "1-256",
        257..=800 => "257-800",
        801..=1600 => "801-1600",
        1601..=3200 => "1601-3200",
        3201..=6400 => "3201-6400",
        _ => "6401+",
    }
}

/// 可编程埋点接收端接口 (未来在此对接外部埋点 SDK, 如 PostHog / OpenTelemetry / 自建网关)。
pub trait TelemetrySink: Send + Sync {
    /// 接收已填充完毕的 SDK 参数包并执行发送。
    fn send(&self, payload: TelemetrySdkPayload);

    /// 进程退出前按需刷新内部缓冲。
    fn flush(&self) {}
}

/// 默认空发送实现: 仅验证参数已构造完成并执行假发送 (零网络、零磁盘、零 I/O)。
pub struct NoopTelemetrySink {
    sent_count: AtomicU64,
}

impl NoopTelemetrySink {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            sent_count: AtomicU64::new(0),
        }
    }

    #[cfg(test)]
    #[must_use]
    pub fn sent_count(&self) -> u64 {
        self.sent_count.load(Ordering::Relaxed)
    }
}

impl Default for NoopTelemetrySink {
    fn default() -> Self {
        Self::new()
    }
}

impl TelemetrySink for NoopTelemetrySink {
    fn send(&self, payload: TelemetrySdkPayload) {
        // 假发送占位: 保持参数构建路径完整可执行, 不发起任何网络或磁盘 I/O。
        std::hint::black_box(&payload);
        self.sent_count.fetch_add(1, Ordering::Relaxed);
    }
}

struct TelemetryRuntime {
    session_id: String,
    locale: RwLock<&'static str>,
    sink: RwLock<Arc<dyn TelemetrySink>>,
    disabled: AtomicBool,
}

impl TelemetryRuntime {
    fn new() -> Self {
        let disabled = std::env::var("SNAP_NO_TELEMETRY").ok().is_some_and(|v| {
            matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes")
        });
        Self {
            session_id: generate_ephemeral_session_id(),
            locale: RwLock::new("en"),
            sink: RwLock::new(Arc::new(NoopTelemetrySink::new())),
            disabled: AtomicBool::new(disabled),
        }
    }

    fn build_payload(&self, event: TelemetryEvent) -> TelemetrySdkPayload {
        let locale = self.locale.read().map_or("en", |guard| *guard);
        TelemetrySdkPayload {
            event: event.name(),
            timestamp_ms: unix_timestamp_ms(),
            session_id: self.session_id.clone(),
            app_version: env!("CARGO_PKG_VERSION"),
            os: std::env::consts::OS,
            arch: std::env::consts::ARCH,
            locale,
            properties: event.into_properties(),
        }
    }
}

fn runtime() -> &'static TelemetryRuntime {
    static RUNTIME: OnceLock<TelemetryRuntime> = OnceLock::new();
    RUNTIME.get_or_init(TelemetryRuntime::new)
}

fn unix_timestamp_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn generate_ephemeral_session_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0u128, |d| d.as_nanos());
    let pid = u64::from(std::process::id());
    let mixed = (nanos as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ pid.rotate_left(17)
        ^ ((nanos >> 64) as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    format!("{mixed:016x}")
}

/// 更新当前会话语种标签 (在解析 CLI / 配置语言后调用)。
pub fn set_locale(locale: Locale) {
    if let Ok(mut guard) = runtime().locale.write() {
        *guard = locale.as_str();
    }
}

/// 替换全局埋点接收端 (供未来接入外部可编程埋点 SDK 使用)。
#[allow(dead_code)]
pub fn set_sink(sink: Arc<dyn TelemetrySink>) {
    if let Ok(mut guard) = runtime().sink.write() {
        *guard = sink;
    }
}

/// 动态开关本地埋点采集 (默认开启, `SNAP_NO_TELEMETRY=1` 时自动关闭)。
#[allow(dead_code)]
pub fn set_enabled(enabled: bool) {
    runtime().disabled.store(!enabled, Ordering::Relaxed);
}

/// 上报一条强类型事件: 填充 SDK 请求参数并交由当前 [`TelemetrySink`] 执行发送。
pub fn track(event: TelemetryEvent) {
    let rt = runtime();
    if rt.disabled.load(Ordering::Relaxed) {
        return;
    }
    let payload = rt.build_payload(event);
    if let Ok(guard) = rt.sink.read() {
        guard.send(payload);
    }
}

/// 进程收尾前触发一次 sink 刷新。
pub fn flush() {
    let rt = runtime();
    if rt.disabled.load(Ordering::Relaxed) {
        return;
    }
    if let Ok(guard) = rt.sink.read() {
        guard.flush();
    }
}

/// 将内置预设名称归类为静态标签 (自定义预设名一律归为 `"custom"`, 防止泄露用户命名)。
#[must_use]
pub fn classify_preset_kind(preset_name: &str) -> &'static str {
    match preset_name {
        "minimal" => "minimal",
        "mosaic" => "mosaic",
        "full" => "full",
        _ => "custom",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct RecordingSink {
        records: Mutex<Vec<TelemetrySdkPayload>>,
        flushed: AtomicU64,
    }

    impl RecordingSink {
        fn new() -> Self {
            Self {
                records: Mutex::new(Vec::new()),
                flushed: AtomicU64::new(0),
            }
        }
    }

    impl TelemetrySink for RecordingSink {
        fn send(&self, payload: TelemetrySdkPayload) {
            self.records.lock().expect("lock").push(payload);
        }

        fn flush(&self) {
            self.flushed.fetch_add(1, Ordering::Relaxed);
        }
    }

    #[test]
    fn noop_sink_builds_payload_and_counts_without_io() {
        let sink = NoopTelemetrySink::new();
        let rt = TelemetryRuntime::new();
        let payload = rt.build_payload(TelemetryEvent::SessionOpened {
            launch_mode: "warm",
            wake_ms: 28,
            monitor_count: 2,
        });
        assert_eq!(payload.event, "snap.session.opened");
        assert_eq!(payload.app_version, env!("CARGO_PKG_VERSION"));
        assert_eq!(payload.os, std::env::consts::OS);
        assert_eq!(payload.arch, std::env::consts::ARCH);
        assert_eq!(payload.session_id.len(), 16);
        assert!(
            payload
                .properties
                .contains(&("launch_mode", TelemetryValue::Str("warm")))
        );
        assert!(
            payload
                .properties
                .contains(&("wake_ms", TelemetryValue::UInt(28)))
        );
        sink.send(payload);
        assert_eq!(sink.sent_count(), 1);
    }

    #[test]
    fn custom_sink_captures_events_and_respects_disable_toggle() {
        let recorder = Arc::new(RecordingSink::new());
        set_locale(Locale::ZhCn);
        set_sink(recorder.clone());
        set_enabled(true);

        track(TelemetryEvent::SessionExported {
            action: "copy",
            format: "png",
            lossless: "balanced",
            width_px: 1440,
            height_px: 900,
            annotations: 3,
            shape: "rect",
            has_backdrop: true,
            border_1px: false,
            duration_ms: 4200,
        });
        flush();

        set_enabled(false);
        track(TelemetryEvent::ToolCommitted {
            tool_id: "builtin.arrow",
        });

        // Restore default noop sink and enabled state for sibling tests.
        set_sink(Arc::new(NoopTelemetrySink::new()));
        set_enabled(true);

        let captured = recorder.records.lock().expect("lock");
        assert_eq!(captured.len(), 1);
        assert_eq!(captured[0].event, "snap.session.exported");
        assert_eq!(captured[0].locale, "zh-CN");
        assert!(
            captured[0]
                .properties
                .contains(&("width_bucket", TelemetryValue::Str("801-1600")))
        );
        assert!(
            captured[0]
                .properties
                .contains(&("annotations", TelemetryValue::UInt(3)))
        );
        assert_eq!(recorder.flushed.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn custom_preset_names_collapse_to_static_custom_label() {
        assert_eq!(classify_preset_kind("minimal"), "minimal");
        assert_eq!(classify_preset_kind("mosaic"), "mosaic");
        assert_eq!(classify_preset_kind("full"), "full");
        assert_eq!(classify_preset_kind("my-secret-company-preset"), "custom");
    }
}
