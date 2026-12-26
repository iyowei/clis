//! 本地有界性能指标采集、存储与聚合报表模块 (零网络请求、零用户隐私数据)。
//!
//! 设计要点:
//! - **零热路径开销**: 交互会话期仅在内存中缓冲少量定长指标记录 (`enqueue_event`) 与
//!   512 槽定容帧耗时采样 (`FramePerfAccumulator`), 在会话收尾或进程退出时统一一次追加写盘。
//! - **严格有界与隐私隔离**: JSONL 落在 `<config_dir>/perf/events.jsonl` (`0o700` 目录 /
//!   `0o600` 文件 / `O_NOFOLLOW` 防软链 / 属主 UID 校验); 单文件上限 `1 MiB` + 1 份备份
//!   (`events.prev.jsonl`), 磁盘总占用硬顶 `<= 2 MiB`; 读取端按上限窗口加载并跳过损坏行。
//! - **零 PII**: 仅保存 [`TelemetryEvent`] 产生的静态枚举标签、粗粒度尺寸区间与数值指标,
//!   绝不写入截图内容、路径、OCR 文本、窗口标题或自定义预设名。

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::i18n::{Locale, config_dir, display_width};
use crate::telemetry::TelemetryEvent;

/// 当前性能记录 JSONL 结构版本号。
pub const PERF_SCHEMA_VERSION: u8 = 1;
/// 活跃 JSONL 文件大小上限 (`1 MiB`), 叠加单份 `.prev` 备份后磁盘硬顶 `<= 2 MiB`。
pub const MAX_PERF_FILE_BYTES: u64 = 1024 * 1024;
/// 聚合分析时最多加载的最近记录条数。
pub const MAX_PERF_RECORDS: usize = 2000;
/// 读取单个 JSONL 文件时容忍并发超写的安全上界 (`1 MiB + 64 KiB`)。
const MAX_PERF_READ_BYTES: usize = (MAX_PERF_FILE_BYTES as usize) + 65_536;
/// 进程内待刷盘队列硬上限, 防止异常死循环无界占内存。
const MAX_PENDING_RECORDS: usize = 256;
/// 单次交互会话帧耗时定容采样槽位 (2 KiB 栈/结构体内存, 120Hz 零堆分配)。
const FRAME_SAMPLE_CAP: usize = 512;
/// 120Hz 单帧预算 (`8.333 ms`)。
const SLOW_FRAME_8MS_US: u64 = 8_333;
/// 60Hz 单帧预算 (`16.667 ms`)。
const SLOW_FRAME_16MS_US: u64 = 16_667;
/// `snap perf` 默认展示的最近样本条数。
pub const DEFAULT_RECENT_LIMIT: usize = 10;

const HELP_RULE: &str =
    "────────────────────────────────────────────────────────────────────────────";

static PERF_IO_LOCK: Mutex<()> = Mutex::new(());

fn pending_queue() -> &'static Mutex<Vec<PerfRecord>> {
    static PENDING: OnceLock<Mutex<Vec<PerfRecord>>> = OnceLock::new();
    PENDING.get_or_init(|| Mutex::new(Vec::new()))
}

/// 采样当前进程物理内存足迹 (KiB); macOS 直读 `proc_pid_rusage(RUSAGE_INFO_V2)`。
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
#[must_use]
pub fn current_phys_footprint_kb() -> Option<u64> {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v2>::zeroed();
    // SAFETY: `libc::getpid()` 返回当前有效进程 ID, `info` 已按 `rusage_info_v2` 尺寸零初始化且对齐合法,
    // `RUSAGE_INFO_V2` 与 `rusage_info_v2` ABI 严格对应。
    let rc = unsafe {
        libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V2,
            info.as_mut_ptr().cast::<libc::rusage_info_t>(),
        )
    };
    if rc == 0 {
        // SAFETY: 返回 0 表示内核已完整写入 `rusage_info_v2`。
        let info = unsafe { info.assume_init() };
        return Some(info.ri_phys_footprint / 1024);
    }
    None
}

#[cfg(not(target_os = "macos"))]
#[must_use]
pub const fn current_phys_footprint_kb() -> Option<u64> {
    None
}

/// 单次交互会话 Accessibility (`Tab` 元素吸附) 查询耗时累加器 (零堆分配).
#[derive(Debug, Clone)]
pub struct AxPerfAccumulator {
    samples: [u32; 128],
    sample_count: usize,
    queries: u64,
    hits: u64,
    total_us: u64,
    max_us: u64,
}

impl Default for AxPerfAccumulator {
    fn default() -> Self {
        Self::new()
    }
}

impl AxPerfAccumulator {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            samples: [0; 128],
            sample_count: 0,
            queries: 0,
            hits: 0,
            total_us: 0,
            max_us: 0,
        }
    }

    pub fn record(&mut self, elapsed_us: u64, hit: bool) {
        self.queries = self.queries.saturating_add(1);
        if hit {
            self.hits = self.hits.saturating_add(1);
        }
        self.total_us = self.total_us.saturating_add(elapsed_us);
        self.max_us = self.max_us.max(elapsed_us);
        let v = u32::try_from(elapsed_us).unwrap_or(u32::MAX);
        if self.sample_count < self.samples.len() {
            self.samples[self.sample_count] = v;
            self.sample_count += 1;
        } else {
            let idx = (self.queries as usize) % self.samples.len();
            self.samples[idx] = v;
        }
    }

    #[must_use]
    pub fn snapshot(&self) -> Option<TelemetryEvent> {
        if self.queries == 0 {
            return None;
        }
        let mut sorted: Vec<u64> = self.samples[..self.sample_count]
            .iter()
            .map(|&v| u64::from(v))
            .collect();
        sorted.sort_unstable();
        Some(TelemetryEvent::AxSnapStats {
            queries: self.queries,
            hits: self.hits,
            avg_us: self.total_us / self.queries,
            p95_us: percentile_u64(&sorted, 95),
            max_us: self.max_us,
        })
    }

    pub fn clear(&mut self) {
        *self = Self::new();
    }
}

/// 单次交互会话 120Hz 帧渲染耗时累加器 (零堆分配, Vitter Algorithm R 水塘采样)。
#[derive(Debug, Clone)]
pub struct FramePerfAccumulator {
    samples: [u32; FRAME_SAMPLE_CAP],
    cpu_samples: [u32; FRAME_SAMPLE_CAP],
    present_samples: [u32; FRAME_SAMPLE_CAP],
    sample_count: usize,
    total_frames: u64,
    incremental_frames: u64,
    full_frames: u64,
    slow_8ms: u64,
    slow_16ms: u64,
    total_us: u64,
    total_cpu_us: u64,
    total_present_us: u64,
    total_upload_bytes: u64,
    max_us: u64,
    rng_state: u64,
}

impl Default for FramePerfAccumulator {
    fn default() -> Self {
        Self::new()
    }
}

impl FramePerfAccumulator {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            samples: [0; FRAME_SAMPLE_CAP],
            cpu_samples: [0; FRAME_SAMPLE_CAP],
            present_samples: [0; FRAME_SAMPLE_CAP],
            sample_count: 0,
            total_frames: 0,
            incremental_frames: 0,
            full_frames: 0,
            slow_8ms: 0,
            slow_16ms: 0,
            total_us: 0,
            total_cpu_us: 0,
            total_present_us: 0,
            total_upload_bytes: 0,
            max_us: 0,
            rng_state: 0x9E37_79B9_7F4A_7C15,
        }
    }

    pub fn record(
        &mut self,
        elapsed_us: u64,
        cpu_us: u64,
        present_us: u64,
        upload_bytes: u64,
        incremental: bool,
    ) {
        self.total_frames = self.total_frames.saturating_add(1);
        if incremental {
            self.incremental_frames = self.incremental_frames.saturating_add(1);
        } else {
            self.full_frames = self.full_frames.saturating_add(1);
        }
        if elapsed_us > SLOW_FRAME_8MS_US {
            self.slow_8ms = self.slow_8ms.saturating_add(1);
        }
        if elapsed_us > SLOW_FRAME_16MS_US {
            self.slow_16ms = self.slow_16ms.saturating_add(1);
        }
        self.total_us = self.total_us.saturating_add(elapsed_us);
        self.total_cpu_us = self.total_cpu_us.saturating_add(cpu_us);
        self.total_present_us = self.total_present_us.saturating_add(present_us);
        self.total_upload_bytes = self.total_upload_bytes.saturating_add(upload_bytes);
        if elapsed_us > self.max_us {
            self.max_us = elapsed_us;
        }

        let sample_u32 = u32::try_from(elapsed_us).unwrap_or(u32::MAX);
        let cpu_u32 = u32::try_from(cpu_us).unwrap_or(u32::MAX);
        let present_u32 = u32::try_from(present_us).unwrap_or(u32::MAX);
        if self.sample_count < FRAME_SAMPLE_CAP {
            self.samples[self.sample_count] = sample_u32;
            self.cpu_samples[self.sample_count] = cpu_u32;
            self.present_samples[self.sample_count] = present_u32;
            self.sample_count += 1;
        } else {
            // 确定性 xorshift64 水塘替换, 避免长会话只保留头部冷帧而失真。
            let mut x = self.rng_state ^ self.total_frames;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.rng_state = x;
            let idx = (x % self.total_frames) as usize;
            if idx < FRAME_SAMPLE_CAP {
                self.samples[idx] = sample_u32;
                self.cpu_samples[idx] = cpu_u32;
                self.present_samples[idx] = present_u32;
            }
        }
    }

    /// 导出本次会话聚合后的 `FrameStats` 事件; 无帧渲染时返回 `None`。
    #[must_use]
    pub fn snapshot(
        &self,
        launch_mode: &'static str,
        footprint_kb: Option<u64>,
    ) -> Option<TelemetryEvent> {
        if self.total_frames == 0 {
            return None;
        }
        let mut sorted: Vec<u64> = self.samples[..self.sample_count]
            .iter()
            .map(|&v| u64::from(v))
            .collect();
        sorted.sort_unstable();
        let mut cpu_sorted: Vec<u64> = self.cpu_samples[..self.sample_count]
            .iter()
            .map(|&v| u64::from(v))
            .collect();
        cpu_sorted.sort_unstable();
        let mut present_sorted: Vec<u64> = self.present_samples[..self.sample_count]
            .iter()
            .map(|&v| u64::from(v))
            .collect();
        present_sorted.sort_unstable();
        let avg_us = self.total_us / self.total_frames;
        let cpu_avg_us = self.total_cpu_us / self.total_frames;
        let present_avg_us = self.total_present_us / self.total_frames;
        let p50_us = percentile_u64(&sorted, 50);
        let p95_us = percentile_u64(&sorted, 95);
        let cpu_p95_us = percentile_u64(&cpu_sorted, 95);
        let present_p95_us = percentile_u64(&present_sorted, 95);
        let incremental_pct = self
            .incremental_frames
            .saturating_mul(100)
            .checked_div(self.total_frames)
            .unwrap_or(0);
        Some(TelemetryEvent::FrameStats {
            launch_mode,
            frames: self.total_frames,
            avg_us,
            p50_us,
            p95_us,
            max_us: self.max_us,
            cpu_avg_us: Some(cpu_avg_us),
            cpu_p95_us: Some(cpu_p95_us),
            present_avg_us: Some(present_avg_us),
            present_p95_us: Some(present_p95_us),
            upload_avg_kb: Some((self.total_upload_bytes / self.total_frames) / 1024),
            slow_8ms: self.slow_8ms,
            slow_16ms: self.slow_16ms,
            incremental_pct,
            footprint_kb,
        })
    }

    pub fn clear(&mut self) {
        *self = Self::new();
    }
}

/// 持久化到 `<config_dir>/perf/events.jsonl` 的单条性能记录。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PerfRecord {
    pub v: u8,
    pub ts: u64,
    pub event: String,
    pub ver: String,
    pub os: String,
    pub arch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ok: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lossless: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_bucket: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_bucket: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipc_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub freeze_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prep_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_wait_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redraw_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compose_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub encode_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_pct: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitors: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub annotations: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chars: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_avg_us: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_p50_us: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_p95_us: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_max_us: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_avg_us: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_p95_us: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub present_avg_us: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub present_p95_us: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload_avg_kb: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slow_8ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slow_16ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incremental_pct: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queries: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hits: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tiled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub threads: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames_captured: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames_stitched: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capture_avg_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footprint_kb: Option<u64>,
}

impl PerfRecord {
    fn base(event: &'static str, ts: u64) -> Self {
        Self {
            v: PERF_SCHEMA_VERSION,
            ts,
            event: event.to_string(),
            ver: env!("CARGO_PKG_VERSION").to_string(),
            os: std::env::consts::OS.to_string(),
            arch: std::env::consts::ARCH.to_string(),
            ok: None,
            mode: None,
            action: None,
            format: None,
            lossless: None,
            width_bucket: None,
            height_bucket: None,
            duration_ms: None,
            wake_ms: None,
            ipc_ms: None,
            capture_ms: None,
            freeze_ms: None,
            prep_ms: None,
            queue_wait_ms: None,
            surface_ms: None,
            redraw_ms: None,
            compose_ms: None,
            encode_ms: None,
            bytes: None,
            saved_pct: None,
            monitors: None,
            annotations: None,
            chars: None,
            lines: None,
            frames: None,
            frame_avg_us: None,
            frame_p50_us: None,
            frame_p95_us: None,
            frame_max_us: None,
            cpu_avg_us: None,
            cpu_p95_us: None,
            present_avg_us: None,
            present_p95_us: None,
            upload_avg_kb: None,
            slow_8ms: None,
            slow_16ms: None,
            incremental_pct: None,
            queries: None,
            hits: None,
            tiled: None,
            threads: None,
            frames_captured: None,
            frames_stitched: None,
            capture_avg_ms: None,
            footprint_kb: None,
        }
    }

    /// 仅转换性能相关事件; 控制面/错误/客户端快路径事件返回 `None`, 避免污染磁盘日志。
    #[must_use]
    pub fn from_event(event: TelemetryEvent, ts: u64) -> Option<Self> {
        let name = event.name();
        let mut rec = Self::base(name, ts);
        match event {
            TelemetryEvent::SessionOpened {
                launch_mode,
                wake_ms,
                ipc_ms,
                capture_ms,
                freeze_ms,
                prep_ms,
                queue_wait_ms,
                surface_ms,
                redraw_ms,
                monitor_count,
                footprint_kb,
            } => {
                rec.mode = Some(launch_mode.to_string());
                rec.wake_ms = Some(wake_ms);
                rec.ipc_ms = ipc_ms;
                rec.capture_ms = capture_ms;
                rec.freeze_ms = freeze_ms;
                rec.prep_ms = prep_ms;
                rec.queue_wait_ms = queue_wait_ms;
                rec.surface_ms = surface_ms;
                rec.redraw_ms = redraw_ms;
                rec.monitors = Some(monitor_count);
                rec.footprint_kb = footprint_kb;
            }
            TelemetryEvent::FrameStats {
                launch_mode,
                frames,
                avg_us,
                p50_us,
                p95_us,
                max_us,
                cpu_avg_us,
                cpu_p95_us,
                present_avg_us,
                present_p95_us,
                upload_avg_kb,
                slow_8ms,
                slow_16ms,
                incremental_pct,
                footprint_kb,
            } => {
                rec.mode = Some(launch_mode.to_string());
                rec.frames = Some(frames);
                rec.frame_avg_us = Some(avg_us);
                rec.frame_p50_us = Some(p50_us);
                rec.frame_p95_us = Some(p95_us);
                rec.frame_max_us = Some(max_us);
                rec.cpu_avg_us = cpu_avg_us;
                rec.cpu_p95_us = cpu_p95_us;
                rec.present_avg_us = present_avg_us;
                rec.present_p95_us = present_p95_us;
                rec.upload_avg_kb = upload_avg_kb;
                rec.slow_8ms = Some(slow_8ms);
                rec.slow_16ms = Some(slow_16ms);
                rec.incremental_pct = Some(incremental_pct);
                rec.footprint_kb = footprint_kb;
            }
            TelemetryEvent::AxSnapStats {
                queries,
                hits,
                avg_us,
                p95_us,
                max_us,
            } => {
                rec.queries = Some(queries);
                rec.hits = Some(hits);
                rec.frame_avg_us = Some(avg_us);
                rec.frame_p95_us = Some(p95_us);
                rec.frame_max_us = Some(max_us);
                rec.duration_ms = Some(p95_us / 1000);
            }
            TelemetryEvent::MarkerOcrCompleted {
                lines,
                tiled,
                duration_ms,
                ok,
            } => {
                rec.lines = Some(lines);
                rec.tiled = Some(tiled);
                rec.duration_ms = Some(duration_ms);
                rec.ok = Some(ok);
            }
            TelemetryEvent::IsolatedWindowCaptured { duration_ms, ok }
            | TelemetryEvent::HistoryIoCompleted { duration_ms, ok }
            | TelemetryEvent::ExternalPluginCompleted { duration_ms, ok } => {
                rec.duration_ms = Some(duration_ms);
                rec.ok = Some(ok);
            }
            TelemetryEvent::HeadlessCapture {
                mode,
                format,
                bytes,
                capture_ms,
                compose_ms,
                encode_ms,
                duration_ms,
                footprint_kb,
                ok,
            } => {
                rec.mode = Some(mode.to_string());
                rec.format = Some(format.to_string());
                rec.bytes = Some(bytes);
                rec.capture_ms = capture_ms;
                rec.compose_ms = compose_ms;
                rec.encode_ms = encode_ms;
                rec.duration_ms = Some(duration_ms);
                rec.footprint_kb = footprint_kb;
                rec.ok = Some(ok);
            }
            TelemetryEvent::SessionExported {
                action,
                format,
                lossless,
                width_px,
                height_px,
                annotations,
                shape: _,
                has_backdrop: _,
                border_1px: _,
                compose_ms,
                encode_ms,
                duration_ms,
                footprint_kb,
            } => {
                rec.action = Some(action.to_string());
                rec.format = Some(format.to_string());
                rec.lossless = Some(lossless.to_string());
                rec.width_bucket = Some(dim_bucket_label(width_px).to_string());
                rec.height_bucket = Some(dim_bucket_label(height_px).to_string());
                rec.annotations = Some(annotations);
                rec.compose_ms = compose_ms;
                rec.encode_ms = encode_ms;
                rec.duration_ms = Some(duration_ms);
                rec.footprint_kb = footprint_kb;
                rec.ok = Some(true);
            }
            TelemetryEvent::QuickCaptured {
                copied,
                saved,
                pinned,
                format,
                compose_ms,
                encode_ms,
                duration_ms,
                footprint_kb,
            } => {
                rec.action = Some(quick_action_label(copied, saved, pinned).to_string());
                rec.format = Some(format.to_string());
                rec.compose_ms = compose_ms;
                rec.encode_ms = encode_ms;
                rec.duration_ms = Some(duration_ms);
                rec.footprint_kb = footprint_kb;
                rec.ok = Some(true);
            }
            TelemetryEvent::SessionCancelled { stage, duration_ms } => {
                rec.action = Some(stage.to_string());
                rec.duration_ms = Some(duration_ms);
            }
            TelemetryEvent::OcrCompleted {
                chars,
                lines,
                duration_ms,
                ok,
            } => {
                rec.chars = Some(chars);
                rec.lines = Some(lines);
                rec.duration_ms = Some(duration_ms);
                rec.ok = Some(ok);
            }
            TelemetryEvent::ScrollFinished {
                action,
                height_px,
                auto_scroll: _,
                frames_captured,
                frames_stitched,
                capture_avg_ms,
                duration_ms,
            } => {
                rec.action = Some(action.to_string());
                rec.height_bucket = Some(dim_bucket_label(height_px).to_string());
                rec.frames_captured = frames_captured;
                rec.frames_stitched = frames_stitched;
                rec.capture_avg_ms = capture_avg_ms;
                rec.duration_ms = Some(duration_ms);
                rec.ok = Some(true);
            }
            TelemetryEvent::ExportJobCompleted {
                format,
                lossless,
                saved_pct,
                queue_wait_ms,
                threads,
                duration_ms,
                footprint_kb,
                ok,
            } => {
                rec.format = Some(format.to_string());
                rec.lossless = Some(lossless.to_string());
                rec.saved_pct = Some(saved_pct);
                rec.queue_wait_ms = queue_wait_ms;
                rec.threads = threads;
                rec.duration_ms = Some(duration_ms);
                rec.footprint_kb = footprint_kb;
                rec.ok = Some(ok);
            }
            TelemetryEvent::PinLifecycle {
                action,
                lifetime_ms,
            } => {
                rec.action = Some(action.to_string());
                rec.duration_ms = Some(lifetime_ms);
            }
            TelemetryEvent::CliInvoked { .. }
            | TelemetryEvent::WarmDispatch { .. }
            | TelemetryEvent::ToolCommitted { .. }
            | TelemetryEvent::SettingsChanged { .. }
            | TelemetryEvent::ErrorOccurred { .. } => return None,
        }
        Some(rec)
    }
}

const fn dim_bucket_label(px: u64) -> &'static str {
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

const fn quick_action_label(copied: bool, saved: bool, pinned: bool) -> &'static str {
    match (copied, saved, pinned) {
        (true, true, true) => "copy+save+pin",
        (true, true, false) => "copy+save",
        (true, false, true) => "copy+pin",
        (false, true, true) => "save+pin",
        (true, false, false) => "copy",
        (false, true, false) => "save",
        (false, false, true) => "pin",
        (false, false, false) => "none",
    }
}

/// 返回本地性能日志目录 (`<config_dir>/perf`)。
#[must_use]
pub fn perf_root_dir() -> Option<PathBuf> {
    config_dir().map(|d| d.join("perf"))
}

#[must_use]
pub fn perf_log_path(root: &Path) -> PathBuf {
    root.join("events.jsonl")
}

#[must_use]
pub fn perf_prev_log_path(root: &Path) -> PathBuf {
    root.join("events.prev.jsonl")
}

/// 将单条性能事件写入进程内有界缓冲队列 (零磁盘 I/O)。
pub fn enqueue_event(event: TelemetryEvent, ts_ms: u64) {
    let Some(rec) = PerfRecord::from_event(event, ts_ms) else {
        return;
    };
    let mut guard = pending_queue()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if guard.len() >= MAX_PENDING_RECORDS {
        let drop_count = guard.len() - MAX_PENDING_RECORDS + 1;
        guard.drain(0..drop_count);
    }
    guard.push(rec);
}

/// 将进程内待写缓冲批量原子追加到 `<config_dir>/perf/events.jsonl`。
pub fn flush_pending() {
    let batch: Vec<PerfRecord> = {
        let mut guard = pending_queue()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if guard.is_empty() {
            return;
        }
        std::mem::take(&mut *guard)
    };
    let Some(root) = perf_root_dir() else {
        return;
    };
    let _ = append_records_to_dir(&root, &batch);
}

fn ensure_private_dir(dir: &Path) -> Option<()> {
    if let Ok(pre_meta) = fs::symlink_metadata(dir)
        && (pre_meta.file_type().is_symlink() || !pre_meta.is_dir())
    {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true).mode(0o700);
        builder.create(dir).ok()?;
        let meta = fs::symlink_metadata(dir).ok()?;
        // SAFETY: POSIX `geteuid()` 为纯只读系统调用。
        let uid = unsafe { libc::geteuid() };
        if meta.file_type().is_symlink() || !meta.is_dir() || meta.uid() != uid {
            return None;
        }
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(dir).ok()?;
        let meta = fs::symlink_metadata(dir).ok()?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return None;
        }
    }
    Some(())
}

fn validate_regular_owned_file(path: &Path) -> Result<Option<u64>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!(
            "refusing symlink or non-regular perf file: {}",
            path.display()
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: POSIX `geteuid()` 为纯只读系统调用。
        let uid = unsafe { libc::geteuid() };
        if meta.uid() != uid {
            return Err(format!(
                "refusing perf file not owned by current user: {}",
                path.display()
            ));
        }
    }
    Ok(Some(meta.len()))
}

pub fn append_records_to_dir(root: &Path, records: &[PerfRecord]) -> Result<(), String> {
    if records.is_empty() {
        return Ok(());
    }
    let mut payload = Vec::with_capacity(records.len().saturating_mul(180));
    for rec in records {
        let line = serde_json::to_vec(rec).map_err(|e| e.to_string())?;
        payload.extend_from_slice(&line);
        payload.push(b'\n');
    }

    let _io_guard = PERF_IO_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    ensure_private_dir(root).ok_or_else(|| "failed to prepare perf directory".to_string())?;

    let active = perf_log_path(root);
    let prev = perf_prev_log_path(root);
    if let Some(cur_len) = validate_regular_owned_file(&active)?
        && cur_len.saturating_add(payload.len() as u64) > MAX_PERF_FILE_BYTES
    {
        if validate_regular_owned_file(&prev).is_ok() {
            let _ = fs::rename(&active, &prev);
        } else {
            // 若旧备份被外部替换为软链, 直接删除活跃文件再重建而不覆盖异常路径。
            let _ = fs::remove_file(&active);
        }
    }

    let mut opts = fs::OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut f = opts.open(&active).map_err(|e| e.to_string())?;
    f.write_all(&payload).map_err(|e| e.to_string())?;
    let _ = f.flush();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn read_bounded_jsonl_file(path: &Path, max_bytes: usize) -> (Vec<PerfRecord>, u64) {
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let Ok(file) = opts.open(path) else {
        return (Vec::new(), 0);
    };
    let Ok(meta) = file.metadata() else {
        return (Vec::new(), 0);
    };
    if !meta.is_file() {
        return (Vec::new(), 0);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: POSIX `geteuid()` 为纯只读系统调用。
        let uid = unsafe { libc::geteuid() };
        if meta.uid() != uid {
            return (Vec::new(), 0);
        }
    }
    let file_len = meta.len();
    if file_len > max_bytes as u64 {
        return (Vec::new(), file_len);
    }
    let mut raw = Vec::new();
    if file
        .take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut raw)
        .is_err()
        || raw.len() > max_bytes
    {
        return (Vec::new(), file_len);
    }
    let text = String::from_utf8_lossy(&raw);
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Ok(rec) = serde_json::from_str::<PerfRecord>(trimmed) {
            out.push(rec);
        }
    }
    (out, file_len)
}

/// 按时间从旧到新读取最近最多 [`MAX_PERF_RECORDS`] 条记录, 并返回磁盘总字节占用。
#[must_use]
pub fn load_records_from_dir(root: &Path) -> (Vec<PerfRecord>, u64) {
    let (mut prev_records, prev_bytes) =
        read_bounded_jsonl_file(&perf_prev_log_path(root), MAX_PERF_READ_BYTES);
    let (active_records, active_bytes) =
        read_bounded_jsonl_file(&perf_log_path(root), MAX_PERF_READ_BYTES);
    prev_records.extend(active_records);
    if prev_records.len() > MAX_PERF_RECORDS {
        let keep_from = prev_records.len() - MAX_PERF_RECORDS;
        prev_records.drain(0..keep_from);
    }
    (prev_records, prev_bytes.saturating_add(active_bytes))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerfClearResult {
    pub path: String,
    pub removed_bytes: u64,
    pub removed_records: usize,
}

/// 安全清空本地性能日志 (拒绝符号链接)。
pub fn clear_dir(root: &Path) -> Result<PerfClearResult, String> {
    let _io_guard = PERF_IO_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let (records, _) = load_records_from_dir(root);
    let mut removed_bytes = 0_u64;
    for path in [perf_log_path(root), perf_prev_log_path(root)] {
        if let Some(len) = validate_regular_owned_file(&path)? {
            fs::remove_file(&path).map_err(|e| e.to_string())?;
            removed_bytes = removed_bytes.saturating_add(len);
        }
    }
    Ok(PerfClearResult {
        path: perf_log_path(root).display().to_string(),
        removed_bytes,
        removed_records: records.len(),
    })
}

/// 解析 `--since` 持续时间参数 (如 `30s`, `15m`, `2h`, `7d`, `500ms`) 为毫秒。
#[must_use]
pub fn parse_duration_ms(raw: &str) -> Option<u64> {
    let s = raw.trim().to_ascii_lowercase();
    if s.is_empty() {
        return None;
    }
    let (num_part, mul_ms) = if let Some(v) = s.strip_suffix("ms") {
        (v, 1_u64)
    } else if let Some(v) = s.strip_suffix('s') {
        (v, 1_000_u64)
    } else if let Some(v) = s.strip_suffix('m') {
        (v, 60_000_u64)
    } else if let Some(v) = s.strip_suffix('h') {
        (v, 3_600_000_u64)
    } else {
        let v = s.strip_suffix('d')?;
        (v, 86_400_000_u64)
    };
    let n = num_part.trim().parse::<u64>().ok()?;
    if n == 0 {
        return None;
    }
    n.checked_mul(mul_ms)
}

#[must_use]
pub fn matches_event_filter(rec: &PerfRecord, filter: &str) -> bool {
    let f = filter.trim().to_ascii_lowercase();
    if f.is_empty() {
        return true;
    }
    match f.as_str() {
        "wake" => rec.event == "snap.session.opened",
        "warm" => {
            (rec.event == "snap.session.opened" || rec.event == "snap.frame.stats")
                && rec.mode.as_deref() == Some("warm")
        }
        "cold" => {
            (rec.event == "snap.session.opened" || rec.event == "snap.frame.stats")
                && rec.mode.as_deref() == Some("cold")
        }
        "frame" | "frames" => rec.event == "snap.frame.stats",
        "headless" => rec.event == "snap.headless.capture",
        "export" => rec.event == "snap.session.exported",
        "quick" => rec.event == "snap.session.quick_captured",
        "cancel" | "cancelled" => rec.event == "snap.session.cancelled",
        "ocr" => rec.event == "snap.ocr.completed" || rec.event == "snap.marker_ocr.completed",
        "marker" => rec.event == "snap.marker_ocr.completed",
        "ax" => rec.event == "snap.ax_snap.stats",
        "isolated" => rec.event == "snap.isolated_window.captured",
        "history" => rec.event == "snap.history_io.completed",
        "plugin" => rec.event == "snap.external_plugin.completed",
        "scroll" => rec.event == "snap.scroll.finished",
        "queue" | "optimize" => rec.event == "snap.export_job.completed",
        "pin" => rec.event == "snap.pin.lifecycle",
        _ => rec.event.to_ascii_lowercase().contains(&f),
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PerfQuery {
    pub limit: usize,
    pub since_ms: Option<u64>,
    pub event_filter: Option<String>,
}

impl Default for PerfQuery {
    fn default() -> Self {
        Self {
            limit: DEFAULT_RECENT_LIMIT,
            since_ms: None,
            event_filter: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LatencyStats {
    pub count: usize,
    pub ok: usize,
    pub failed: usize,
    pub avg_ms: f64,
    pub p50_ms: u64,
    pub p95_ms: u64,
    pub max_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WakePhaseStats {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ipc: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub freeze: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prep: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue_wait: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub redraw: Option<LatencyStats>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerfInsight {
    pub severity: &'static str,
    pub code: &'static str,
    pub metric: String,
    pub actual: String,
    pub budget: String,
    pub suggestion: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HeadlessPhaseStats {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capture: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compose: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encode: Option<LatencyStats>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameSummary {
    pub sessions: usize,
    pub total_frames: u64,
    pub avg_us: u64,
    pub p50_us: u64,
    pub p95_us: u64,
    pub max_us: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_avg_us: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_p95_us: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub present_avg_us: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub present_p95_us: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upload_avg_kb: Option<u64>,
    pub slow_8ms: u64,
    pub slow_16ms: u64,
    pub incremental_pct: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemoryStats {
    pub samples: usize,
    pub latest_mb: f64,
    pub p50_mb: f64,
    pub max_mb: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FormatBreakdown {
    pub format: String,
    pub count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub encode: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queue: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avg_saved_pct: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerfSummary {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wake_warm: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wake_warm_phases: Option<WakePhaseStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wake_cold: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wake_cold_capture: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frames: Option<FrameSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headless: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub headless_phases: Option<HeadlessPhaseStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub export_compose: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub export_encode: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub export_session: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quick_compose: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quick_total: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancelled: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub export_queue: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub export_queue_avg_saved_pct: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub export_queue_wait: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ocr: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub marker_ocr: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ax_snap: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub isolated_window: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub history_io: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_plugin: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scroll_capture_avg: Option<LatencyStats>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pin_lifetime: Option<LatencyStats>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerfReport {
    pub ok: bool,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled_reason: Option<String>,
    pub path: String,
    pub storage_bytes: u64,
    pub max_bytes: u64,
    pub max_records: usize,
    pub total_records: usize,
    pub matched_records: usize,
    pub summary: PerfSummary,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<MemoryStats>,
    pub breakdown_by_format: Vec<FormatBreakdown>,
    pub insights: Vec<PerfInsight>,
    pub recent: Vec<PerfRecord>,
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

fn percentile_u64(sorted: &[u64], pct: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let idx = (sorted.len().saturating_mul(pct))
        .div_ceil(100)
        .saturating_sub(1);
    sorted[idx.min(sorted.len() - 1)]
}

fn build_latency_stats(values: &mut [u64], ok: usize, failed: usize) -> Option<LatencyStats> {
    if values.is_empty() {
        return None;
    }
    values.sort_unstable();
    let sum: u128 = values.iter().map(|&v| u128::from(v)).sum();
    let avg_ms = round1(sum as f64 / values.len() as f64);
    Some(LatencyStats {
        count: values.len(),
        ok,
        failed,
        avg_ms,
        p50_ms: percentile_u64(values, 50),
        p95_ms: percentile_u64(values, 95),
        max_ms: *values.last().unwrap_or(&0),
    })
}

fn build_simple_latency(values: &mut [u64]) -> Option<LatencyStats> {
    build_latency_stats(values, values.len(), 0)
}

fn ok_fail_counters(rec: &PerfRecord, ok: &mut usize, failed: &mut usize) {
    if rec.ok == Some(false) {
        *failed += 1;
    } else {
        *ok += 1;
    }
}

/// 根据加载的性能记录与查询条件生成结构化聚合报表。
#[must_use]
pub fn build_report(
    records: Vec<PerfRecord>,
    storage_bytes: u64,
    path: String,
    enabled: bool,
    disabled_reason: Option<String>,
    query: &PerfQuery,
    now_ms: u64,
) -> PerfReport {
    let total_records = records.len();
    let cutoff = query.since_ms.map(|d| now_ms.saturating_sub(d));
    let matched: Vec<PerfRecord> = records
        .into_iter()
        .filter(|r| cutoff.is_none_or(|c| r.ts >= c))
        .filter(|r| {
            query
                .event_filter
                .as_deref()
                .is_none_or(|f| matches_event_filter(r, f))
        })
        .collect();
    let matched_records = matched.len();

    let mut warm_wake = Vec::new();
    let mut warm_ipc = Vec::new();
    let mut warm_cap = Vec::new();
    let mut warm_freeze = Vec::new();
    let mut warm_prep = Vec::new();
    let mut warm_queue_wait = Vec::new();
    let mut warm_surface = Vec::new();
    let mut warm_redraw = Vec::new();
    let mut cold_wake = Vec::new();
    let mut cold_cap = Vec::new();

    let mut frame_sessions = 0_usize;
    let mut frame_total = 0_u64;
    let mut frame_weighted_us = 0_u128;
    let mut frame_weighted_inc = 0_u128;
    let mut frame_cpu_weighted_us = 0_u128;
    let mut frame_cpu_frames = 0_u64;
    let mut frame_present_weighted_us = 0_u128;
    let mut frame_present_frames = 0_u64;
    let mut frame_upload_weighted_kb = 0_u128;
    let mut frame_upload_frames = 0_u64;
    let mut frame_p50s = Vec::new();
    let mut frame_p95s = Vec::new();
    let mut frame_cpu_p95s = Vec::new();
    let mut frame_present_p95s = Vec::new();
    let mut frame_max = 0_u64;
    let mut frame_slow8 = 0_u64;
    let mut frame_slow16 = 0_u64;

    let mut headless_total = Vec::new();
    let mut headless_ok = 0_usize;
    let mut headless_fail = 0_usize;
    let mut headless_cap = Vec::new();
    let mut headless_compose = Vec::new();
    let mut headless_encode = Vec::new();

    let mut export_compose = Vec::new();
    let mut export_encode = Vec::new();
    let mut export_session = Vec::new();

    let mut quick_compose = Vec::new();
    let mut quick_total = Vec::new();

    let mut cancelled = Vec::new();

    let mut queue_vals = Vec::new();
    let mut queue_wait_vals = Vec::new();
    let mut queue_ok = 0_usize;
    let mut queue_fail = 0_usize;
    let mut queue_saved_sum = 0_i128;
    let mut queue_saved_cnt = 0_usize;

    let mut ocr_vals = Vec::new();
    let mut ocr_ok = 0_usize;
    let mut ocr_fail = 0_usize;

    let mut marker_ocr_vals = Vec::new();
    let mut marker_ocr_ok = 0_usize;
    let mut marker_ocr_fail = 0_usize;

    let mut ax_vals = Vec::new();
    let mut isolated_vals = Vec::new();
    let mut isolated_ok = 0_usize;
    let mut isolated_fail = 0_usize;
    let mut history_vals = Vec::new();
    let mut history_ok = 0_usize;
    let mut history_fail = 0_usize;
    let mut plugin_vals = Vec::new();
    let mut plugin_ok = 0_usize;
    let mut plugin_fail = 0_usize;

    let mut scroll_vals = Vec::new();
    let mut scroll_cap_vals = Vec::new();
    let mut pin_vals = Vec::new();

    let mut footprint_kbs = Vec::new();
    let mut latest_footprint_kb: Option<u64> = None;

    let mut fmt_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut fmt_encode: BTreeMap<String, Vec<u64>> = BTreeMap::new();
    let mut fmt_queue: BTreeMap<String, (Vec<u64>, usize, usize, i128, usize)> = BTreeMap::new();

    for rec in &matched {
        if let Some(kb) = rec.footprint_kb
            && kb > 0
        {
            footprint_kbs.push(kb);
            latest_footprint_kb = Some(kb);
        }

        match rec.event.as_str() {
            "snap.session.opened" => {
                if rec.mode.as_deref() == Some("warm") {
                    if let Some(v) = rec.wake_ms {
                        warm_wake.push(v);
                    }
                    if let Some(v) = rec.ipc_ms {
                        warm_ipc.push(v);
                    }
                    if let Some(v) = rec.capture_ms {
                        warm_cap.push(v);
                    }
                    if let Some(v) = rec.freeze_ms {
                        warm_freeze.push(v);
                    }
                    if let Some(v) = rec.prep_ms {
                        warm_prep.push(v);
                    }
                    if let Some(v) = rec.queue_wait_ms {
                        warm_queue_wait.push(v);
                    }
                    if let Some(v) = rec.surface_ms {
                        warm_surface.push(v);
                    }
                    if let Some(v) = rec.redraw_ms {
                        warm_redraw.push(v);
                    }
                } else {
                    if let Some(v) = rec.wake_ms {
                        cold_wake.push(v);
                    }
                    if let Some(v) = rec.capture_ms {
                        cold_cap.push(v);
                    }
                }
            }
            "snap.frame.stats" => {
                if let Some(frames) = rec.frames
                    && frames > 0
                {
                    frame_sessions += 1;
                    frame_total = frame_total.saturating_add(frames);
                    frame_weighted_us = frame_weighted_us.saturating_add(
                        u128::from(rec.frame_avg_us.unwrap_or(0)) * u128::from(frames),
                    );
                    frame_weighted_inc = frame_weighted_inc.saturating_add(
                        u128::from(rec.incremental_pct.unwrap_or(0)) * u128::from(frames),
                    );
                    if let Some(p50) = rec.frame_p50_us {
                        frame_p50s.push(p50);
                    }
                    if let Some(p95) = rec.frame_p95_us {
                        frame_p95s.push(p95);
                    }
                    if let Some(cpu_avg) = rec.cpu_avg_us {
                        frame_cpu_weighted_us = frame_cpu_weighted_us
                            .saturating_add(u128::from(cpu_avg) * u128::from(frames));
                        frame_cpu_frames = frame_cpu_frames.saturating_add(frames);
                    }
                    if let Some(cpu_p95) = rec.cpu_p95_us {
                        frame_cpu_p95s.push(cpu_p95);
                    }
                    if let Some(pres_avg) = rec.present_avg_us {
                        frame_present_weighted_us = frame_present_weighted_us
                            .saturating_add(u128::from(pres_avg) * u128::from(frames));
                        frame_present_frames = frame_present_frames.saturating_add(frames);
                    }
                    if let Some(pres_p95) = rec.present_p95_us {
                        frame_present_p95s.push(pres_p95);
                    }
                    if let Some(up_kb) = rec.upload_avg_kb {
                        frame_upload_weighted_kb = frame_upload_weighted_kb
                            .saturating_add(u128::from(up_kb) * u128::from(frames));
                        frame_upload_frames = frame_upload_frames.saturating_add(frames);
                    }
                    frame_max = frame_max.max(rec.frame_max_us.unwrap_or(0));
                    frame_slow8 = frame_slow8.saturating_add(rec.slow_8ms.unwrap_or(0));
                    frame_slow16 = frame_slow16.saturating_add(rec.slow_16ms.unwrap_or(0));
                }
            }
            "snap.headless.capture" => {
                ok_fail_counters(rec, &mut headless_ok, &mut headless_fail);
                if let Some(v) = rec.duration_ms {
                    headless_total.push(v);
                }
                if let Some(v) = rec.capture_ms {
                    headless_cap.push(v);
                }
                if let Some(v) = rec.compose_ms {
                    headless_compose.push(v);
                }
                if let Some(v) = rec.encode_ms {
                    headless_encode.push(v);
                }
                if let Some(fmt) = rec.format.as_deref() {
                    *fmt_counts.entry(fmt.to_string()).or_insert(0) += 1;
                    if let Some(enc) = rec.encode_ms {
                        fmt_encode.entry(fmt.to_string()).or_default().push(enc);
                    }
                }
            }
            "snap.session.exported" => {
                if let Some(v) = rec.compose_ms {
                    export_compose.push(v);
                }
                if let Some(v) = rec.encode_ms {
                    export_encode.push(v);
                }
                if let Some(v) = rec.duration_ms {
                    export_session.push(v);
                }
                if let Some(fmt) = rec.format.as_deref() {
                    *fmt_counts.entry(fmt.to_string()).or_insert(0) += 1;
                    if let Some(enc) = rec.encode_ms {
                        fmt_encode.entry(fmt.to_string()).or_default().push(enc);
                    }
                }
            }
            "snap.session.quick_captured" => {
                if let Some(v) = rec.compose_ms {
                    quick_compose.push(v);
                }
                if let Some(v) = rec.duration_ms {
                    quick_total.push(v);
                }
                if let Some(fmt) = rec.format.as_deref() {
                    *fmt_counts.entry(fmt.to_string()).or_insert(0) += 1;
                    if let Some(enc) = rec.encode_ms {
                        fmt_encode.entry(fmt.to_string()).or_default().push(enc);
                    }
                }
            }
            "snap.session.cancelled" => {
                if let Some(v) = rec.duration_ms {
                    cancelled.push(v);
                }
            }
            "snap.export_job.completed" => {
                ok_fail_counters(rec, &mut queue_ok, &mut queue_fail);
                if let Some(v) = rec.duration_ms {
                    queue_vals.push(v);
                }
                if let Some(v) = rec.queue_wait_ms {
                    queue_wait_vals.push(v);
                }
                if rec.ok != Some(false)
                    && let Some(pct) = rec.saved_pct
                {
                    queue_saved_sum += i128::from(pct);
                    queue_saved_cnt += 1;
                }
                if let Some(fmt) = rec.format.as_deref() {
                    *fmt_counts.entry(fmt.to_string()).or_insert(0) += 1;
                    let entry = fmt_queue
                        .entry(fmt.to_string())
                        .or_insert_with(|| (Vec::new(), 0, 0, 0, 0));
                    if let Some(v) = rec.duration_ms {
                        entry.0.push(v);
                    }
                    ok_fail_counters(rec, &mut entry.1, &mut entry.2);
                    if rec.ok != Some(false)
                        && let Some(pct) = rec.saved_pct
                    {
                        entry.3 += i128::from(pct);
                        entry.4 += 1;
                    }
                }
            }
            "snap.ocr.completed" => {
                ok_fail_counters(rec, &mut ocr_ok, &mut ocr_fail);
                if let Some(v) = rec.duration_ms {
                    ocr_vals.push(v);
                }
            }
            "snap.marker_ocr.completed" => {
                ok_fail_counters(rec, &mut marker_ocr_ok, &mut marker_ocr_fail);
                if let Some(v) = rec.duration_ms {
                    marker_ocr_vals.push(v);
                }
            }
            "snap.ax_snap.stats" => {
                if let Some(v) = rec.duration_ms {
                    ax_vals.push(v);
                }
            }
            "snap.isolated_window.captured" => {
                ok_fail_counters(rec, &mut isolated_ok, &mut isolated_fail);
                if let Some(v) = rec.duration_ms {
                    isolated_vals.push(v);
                }
            }
            "snap.history_io.completed" => {
                ok_fail_counters(rec, &mut history_ok, &mut history_fail);
                if let Some(v) = rec.duration_ms {
                    history_vals.push(v);
                }
            }
            "snap.external_plugin.completed" => {
                ok_fail_counters(rec, &mut plugin_ok, &mut plugin_fail);
                if let Some(v) = rec.duration_ms {
                    plugin_vals.push(v);
                }
            }
            "snap.scroll.finished" => {
                if let Some(v) = rec.duration_ms {
                    scroll_vals.push(v);
                }
                if let Some(v) = rec.capture_avg_ms {
                    scroll_cap_vals.push(v);
                }
            }
            "snap.pin.lifecycle" => {
                if rec.action.as_deref() != Some("open")
                    && let Some(v) = rec.duration_ms
                {
                    pin_vals.push(v);
                }
            }
            _ => {}
        }
    }

    let warm_phases = if !warm_ipc.is_empty()
        || !warm_cap.is_empty()
        || !warm_freeze.is_empty()
        || !warm_prep.is_empty()
        || !warm_queue_wait.is_empty()
        || !warm_surface.is_empty()
        || !warm_redraw.is_empty()
    {
        Some(WakePhaseStats {
            ipc: build_simple_latency(&mut warm_ipc),
            capture: build_simple_latency(&mut warm_cap),
            freeze: build_simple_latency(&mut warm_freeze),
            prep: build_simple_latency(&mut warm_prep),
            queue_wait: build_simple_latency(&mut warm_queue_wait),
            surface: build_simple_latency(&mut warm_surface),
            redraw: build_simple_latency(&mut warm_redraw),
        })
    } else {
        None
    };

    let headless_phases = if !headless_cap.is_empty()
        || !headless_compose.is_empty()
        || !headless_encode.is_empty()
    {
        Some(HeadlessPhaseStats {
            capture: build_simple_latency(&mut headless_cap),
            compose: build_simple_latency(&mut headless_compose),
            encode: build_simple_latency(&mut headless_encode),
        })
    } else {
        None
    };

    let frames = if frame_sessions > 0 && frame_total > 0 {
        frame_p50s.sort_unstable();
        frame_p95s.sort_unstable();
        frame_cpu_p95s.sort_unstable();
        frame_present_p95s.sort_unstable();
        Some(FrameSummary {
            sessions: frame_sessions,
            total_frames: frame_total,
            avg_us: (frame_weighted_us / u128::from(frame_total)) as u64,
            p50_us: percentile_u64(&frame_p50s, 50),
            p95_us: percentile_u64(&frame_p95s, 95),
            max_us: frame_max,
            cpu_avg_us: (frame_cpu_frames > 0)
                .then(|| (frame_cpu_weighted_us / u128::from(frame_cpu_frames)) as u64),
            cpu_p95_us: (!frame_cpu_p95s.is_empty()).then(|| percentile_u64(&frame_cpu_p95s, 95)),
            present_avg_us: (frame_present_frames > 0)
                .then(|| (frame_present_weighted_us / u128::from(frame_present_frames)) as u64),
            present_p95_us: (!frame_present_p95s.is_empty())
                .then(|| percentile_u64(&frame_present_p95s, 95)),
            upload_avg_kb: (frame_upload_frames > 0)
                .then(|| (frame_upload_weighted_kb / u128::from(frame_upload_frames)) as u64),
            slow_8ms: frame_slow8,
            slow_16ms: frame_slow16,
            incremental_pct: (frame_weighted_inc / u128::from(frame_total)) as u64,
        })
    } else {
        None
    };

    let memory = if let Some(latest_kb) = latest_footprint_kb
        && !footprint_kbs.is_empty()
    {
        footprint_kbs.sort_unstable();
        let p50_kb = percentile_u64(&footprint_kbs, 50);
        let max_kb = *footprint_kbs.last().unwrap_or(&latest_kb);
        Some(MemoryStats {
            samples: footprint_kbs.len(),
            latest_mb: round1(latest_kb as f64 / 1024.0),
            p50_mb: round1(p50_kb as f64 / 1024.0),
            max_mb: round1(max_kb as f64 / 1024.0),
        })
    } else {
        None
    };

    let mut breakdown_by_format = Vec::with_capacity(fmt_counts.len());
    for (fmt, count) in fmt_counts {
        let encode = fmt_encode
            .get_mut(&fmt)
            .and_then(|v| build_simple_latency(v));
        let (queue, avg_saved_pct) = match fmt_queue.get_mut(&fmt) {
            Some((vals, ok, fail, sum, cnt)) => (
                build_latency_stats(vals, *ok, *fail),
                (*cnt > 0).then(|| round1(*sum as f64 / *cnt as f64)),
            ),
            None => (None, None),
        };
        breakdown_by_format.push(FormatBreakdown {
            format: fmt,
            count,
            encode,
            queue,
            avg_saved_pct,
        });
    }

    let recent: Vec<PerfRecord> = if query.limit == 0 {
        Vec::new()
    } else {
        matched.into_iter().rev().take(query.limit).collect()
    };

    let summary = PerfSummary {
        wake_warm: build_simple_latency(&mut warm_wake),
        wake_warm_phases: warm_phases,
        wake_cold: build_simple_latency(&mut cold_wake),
        wake_cold_capture: build_simple_latency(&mut cold_cap),
        frames,
        headless: build_latency_stats(&mut headless_total, headless_ok, headless_fail),
        headless_phases,
        export_compose: build_simple_latency(&mut export_compose),
        export_encode: build_simple_latency(&mut export_encode),
        export_session: build_simple_latency(&mut export_session),
        quick_compose: build_simple_latency(&mut quick_compose),
        quick_total: build_simple_latency(&mut quick_total),
        cancelled: build_simple_latency(&mut cancelled),
        export_queue: build_latency_stats(&mut queue_vals, queue_ok, queue_fail),
        export_queue_avg_saved_pct: (queue_saved_cnt > 0)
            .then(|| round1(queue_saved_sum as f64 / queue_saved_cnt as f64)),
        export_queue_wait: build_simple_latency(&mut queue_wait_vals),
        ocr: build_latency_stats(&mut ocr_vals, ocr_ok, ocr_fail),
        marker_ocr: build_latency_stats(&mut marker_ocr_vals, marker_ocr_ok, marker_ocr_fail),
        ax_snap: build_simple_latency(&mut ax_vals),
        isolated_window: build_latency_stats(&mut isolated_vals, isolated_ok, isolated_fail),
        history_io: build_latency_stats(&mut history_vals, history_ok, history_fail),
        external_plugin: build_latency_stats(&mut plugin_vals, plugin_ok, plugin_fail),
        scroll: build_simple_latency(&mut scroll_vals),
        scroll_capture_avg: build_simple_latency(&mut scroll_cap_vals),
        pin_lifetime: build_simple_latency(&mut pin_vals),
    };
    let insights = build_insights(&summary, memory.as_ref());

    PerfReport {
        ok: true,
        enabled,
        disabled_reason,
        path,
        storage_bytes,
        max_bytes: MAX_PERF_FILE_BYTES.saturating_mul(2),
        max_records: MAX_PERF_RECORDS,
        total_records,
        matched_records,
        summary,
        memory,
        breakdown_by_format,
        insights,
        recent,
    }
}

/// 基于实测汇总自动诊断预算越线、主瓶颈阶段与未计量空洞, 让性能数据反向驱动后续优化。
fn build_insights(summary: &PerfSummary, memory: Option<&MemoryStats>) -> Vec<PerfInsight> {
    let mut out = Vec::new();
    const WARM_WAKE_BUDGET_MS: u64 = 36;
    const FRAME_120HZ_BUDGET_US: u64 = 8_333;
    const FRAME_60HZ_BUDGET_US: u64 = 16_667;
    const ACTIVE_MEM_BUDGET_MB: f64 = 220.0;

    if let Some(wake) = &summary.wake_warm {
        let total = wake.p50_ms;
        let mut accounted = 0_u64;
        let mut dominant: (&str, u64) = ("unknown", 0);
        if let Some(ph) = &summary.wake_warm_phases {
            for (name, st_opt) in [
                ("capture", ph.capture.as_ref()),
                ("freeze", ph.freeze.as_ref()),
                ("prep", ph.prep.as_ref()),
                ("queue_wait", ph.queue_wait.as_ref()),
                ("surface", ph.surface.as_ref()),
                ("redraw", ph.redraw.as_ref()),
            ] {
                if let Some(st) = st_opt {
                    accounted = accounted.saturating_add(st.p50_ms);
                    if st.p50_ms > dominant.1 {
                        dominant = (name, st.p50_ms);
                    }
                }
            }
        }
        let unaccounted = total.saturating_sub(accounted);
        if total >= 20 && unaccounted >= 10 && unaccounted.saturating_mul(100) / total >= 20 {
            out.push(PerfInsight {
                severity: "warn",
                code: "WARM_WAKE_UNACCOUNTED_GAP",
                metric: "wake.warm.unaccounted".to_string(),
                actual: format!("{unaccounted}ms / {total}ms"),
                budget: "<20% gap".to_string(),
                suggestion:
                    "Add timing probes between warm trigger, prep dispatch, and first redraw"
                        .to_string(),
            });
        }
        if total > WARM_WAKE_BUDGET_MS {
            let pct = dominant
                .1
                .saturating_mul(100)
                .checked_div(total)
                .unwrap_or(0);
            let hint = match dominant.0 {
                "capture" => {
                    "Cache SCShareableContent/SCContentFilter or warm up ScreenCaptureKit after standby start"
                }
                "surface" => {
                    "Reuse MTLDevice/pipeline state across warm sessions instead of recreating per wake"
                }
                "redraw" => {
                    "Reduce first-frame page faults or defer full-frame upload until reveal"
                }
                "prep" => "Trim config reload or parallel BGRA copy overhead in warm prep worker",
                "queue_wait" => "Unblock warm main-thread event loop before PrepReady delivery",
                _ => "Inspect warm wakeup phase breakdown with `snap perf --event warm`",
            };
            out.push(PerfInsight {
                severity: "warn",
                code: "WARM_WAKE_OVER_BUDGET",
                metric: "wake.warm.p50".to_string(),
                actual: format!("{total}ms ({}={}ms, {pct}%)", dominant.0, dominant.1),
                budget: format!("<={WARM_WAKE_BUDGET_MS}ms"),
                suggestion: hint.to_string(),
            });
        }
    }

    if let Some(fr) = &summary.frames {
        let attribution = match (fr.cpu_p95_us, fr.present_p95_us) {
            (Some(cpu), Some(pres)) if pres > cpu.saturating_mul(2) => {
                format!("present-bound (cpu={cpu}us, present={pres}us)")
            }
            (Some(cpu), Some(pres)) if cpu > pres.saturating_mul(2) => {
                format!("cpu-bound (cpu={cpu}us, present={pres}us)")
            }
            (Some(cpu), Some(pres)) => format!("mixed (cpu={cpu}us, present={pres}us)"),
            _ => "unsplit (enable newer binary for cpu/present split)".to_string(),
        };
        if fr.p95_us > FRAME_60HZ_BUDGET_US {
            out.push(PerfInsight {
                severity: "warn",
                code: "FRAME_OVER_60HZ_BUDGET",
                metric: "frames.p95".to_string(),
                actual: format!("{}us; {attribution}", fr.p95_us),
                budget: format!("<={FRAME_60HZ_BUDGET_US}us (60Hz)"),
                suggestion:
                    "Check drawable sync wait and full-frame replaceRegion uploads on hover/drag"
                        .to_string(),
            });
        } else if fr.p95_us > FRAME_120HZ_BUDGET_US {
            out.push(PerfInsight {
                severity: "info",
                code: "FRAME_OVER_120HZ_BUDGET",
                metric: "frames.p95".to_string(),
                actual: format!("{}us; {attribution}", fr.p95_us),
                budget: format!("<={FRAME_120HZ_BUDGET_US}us (120Hz)"),
                suggestion: "Tighten dirty-rect uploads or reduce VSync stall for 120Hz smoothness"
                    .to_string(),
            });
        }
        if fr.total_frames >= 20 && fr.incremental_pct < 70 {
            out.push(PerfInsight {
                severity: "info",
                code: "LOW_INCREMENTAL_RATIO",
                metric: "frames.incrementalPct".to_string(),
                actual: format!("{}% ({} frames)", fr.incremental_pct, fr.total_frames),
                budget: ">=70%".to_string(),
                suggestion:
                    "Reduce full-frame fallbacks (hover / large dirty union / popover transitions)"
                        .to_string(),
            });
        }
    }

    if let Some(mem) = memory
        && mem.max_mb > ACTIVE_MEM_BUDGET_MB
    {
        out.push(PerfInsight {
            severity: "warn",
            code: "HIGH_ACTIVE_MEMORY",
            metric: "memory.maxMb".to_string(),
            actual: format!("{:.1} MB", mem.max_mb),
            budget: format!("<={ACTIVE_MEM_BUDGET_MB:.0} MB"),
            suggestion: "Check duplicate 4K pixel buffers or heap retention; verify idle `footprint -p` separately".to_string(),
        });
    }

    if let Some(q) = &summary.export_queue
        && q.failed > 0
    {
        out.push(PerfInsight {
            severity: "warn",
            code: "EXPORT_QUEUE_FAILURE",
            metric: "exportQueue.failed".to_string(),
            actual: format!("{} / {}", q.failed, q.count),
            budget: "0 failures".to_string(),
            suggestion: "Inspect spool permissions and codec failures in export queue".to_string(),
        });
    }
    if let Some(o) = &summary.ocr
        && o.failed > 0
    {
        out.push(PerfInsight {
            severity: "warn",
            code: "OCR_FAILURE",
            metric: "ocr.failed".to_string(),
            actual: format!("{} / {}", o.failed, o.count),
            budget: "0 failures".to_string(),
            suggestion: "Verify Vision runtime availability and input tile bounds".to_string(),
        });
    }
    if let Some(ax) = &summary.ax_snap
        && ax.p95_ms >= 50
    {
        out.push(PerfInsight {
            severity: "info",
            code: "AX_SNAP_SLOW",
            metric: "axSnap.p95".to_string(),
            actual: format!("{}ms", ax.p95_ms),
            budget: "<50ms".to_string(),
            suggestion:
                "Accessibility IPC stalled on target app; cache element hits or tighten timeout"
                    .to_string(),
        });
    }
    if let Some(mo) = &summary.marker_ocr
        && mo.p95_ms >= 400
    {
        out.push(PerfInsight {
            severity: "info",
            code: "MARKER_OCR_SLOW",
            metric: "markerOcr.p95".to_string(),
            actual: format!("{}ms", mo.p95_ms),
            budget: "<400ms".to_string(),
            suggestion: "Consider smaller tile budget or earlier cancellation for large crops"
                .to_string(),
        });
    }
    out
}

fn format_bytes(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MiB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{bytes} B")
    }
}

fn pad_col(text: &str, width: usize) -> String {
    let cur = display_width(text);
    if cur >= width {
        text.to_string()
    } else {
        format!("{text}{}", " ".repeat(width - cur))
    }
}

/// 无外部依赖的 UTC 日期时间格式化 (`MM-DD HH:MM:SSZ`, Howard Hinnant civil-from-days 算法)。
fn format_utc_compact(ts_ms: u64) -> String {
    let secs = ts_ms / 1000;
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    format!("{month:02}-{day:02} {hour:02}:{min:02}:{sec:02}Z")
}

fn format_recent_detail(rec: &PerfRecord) -> String {
    match rec.event.as_str() {
        "snap.session.opened" => {
            let mode = rec.mode.as_deref().unwrap_or("-");
            let wake = rec.wake_ms.unwrap_or(0);
            let mut parts = vec![format!("mode={mode}"), format!("wake={wake}ms")];
            if let Some(v) = rec.capture_ms {
                parts.push(format!("cap={v}ms"));
            }
            if let Some(v) = rec.freeze_ms {
                parts.push(format!("frz={v}ms"));
            }
            if let Some(v) = rec.prep_ms {
                parts.push(format!("prep={v}ms"));
            }
            if let Some(v) = rec.queue_wait_ms {
                parts.push(format!("q={v}ms"));
            }
            if let Some(v) = rec.surface_ms {
                parts.push(format!("surf={v}ms"));
            }
            if let Some(v) = rec.redraw_ms {
                parts.push(format!("draw={v}ms"));
            }
            if let Some(kb) = rec.footprint_kb {
                parts.push(format!("mem={:.1}MB", kb as f64 / 1024.0));
            }
            parts.join(" ")
        }
        "snap.frame.stats" => {
            let mode = rec.mode.as_deref().unwrap_or("-");
            let mut line = format!(
                "mode={mode} frames={} p50={}us p95={}us max={}us inc={}%",
                rec.frames.unwrap_or(0),
                rec.frame_p50_us.unwrap_or(0),
                rec.frame_p95_us.unwrap_or(0),
                rec.frame_max_us.unwrap_or(0),
                rec.incremental_pct.unwrap_or(0),
            );
            if let (Some(cpu), Some(pres)) = (rec.cpu_p95_us, rec.present_p95_us) {
                line.push_str(&format!(" cpu95={cpu}us pres95={pres}us"));
            }
            if let Some(up_kb) = rec.upload_avg_kb {
                line.push_str(&format!(" up={up_kb}KB"));
            }
            line
        }
        "snap.marker_ocr.completed" => format!(
            "{} {}ms lines={} tiled={}",
            if rec.ok == Some(false) { "err" } else { "ok" },
            rec.duration_ms.unwrap_or(0),
            rec.lines.unwrap_or(0),
            rec.tiled.unwrap_or(false),
        ),
        "snap.ax_snap.stats" => format!(
            "q={} hits={} p95={}us max={}us",
            rec.queries.unwrap_or(0),
            rec.hits.unwrap_or(0),
            rec.frame_p95_us.unwrap_or(0),
            rec.frame_max_us.unwrap_or(0),
        ),
        "snap.isolated_window.captured"
        | "snap.history_io.completed"
        | "snap.external_plugin.completed" => format!(
            "{} {}ms",
            if rec.ok == Some(false) { "err" } else { "ok" },
            rec.duration_ms.unwrap_or(0),
        ),
        "snap.headless.capture" => {
            let mode = rec.mode.as_deref().unwrap_or("-");
            let fmt = rec.format.as_deref().unwrap_or("-");
            let mut parts = vec![
                format!("mode={mode}"),
                format!("fmt={fmt}"),
                format!("total={}ms", rec.duration_ms.unwrap_or(0)),
            ];
            if let Some(v) = rec.capture_ms {
                parts.push(format!("cap={v}ms"));
            }
            if let Some(v) = rec.compose_ms {
                parts.push(format!("cmp={v}ms"));
            }
            if let Some(v) = rec.encode_ms {
                parts.push(format!("enc={v}ms"));
            }
            if let Some(b) = rec.bytes {
                parts.push(format_bytes(b));
            }
            parts.join(" ")
        }
        "snap.session.exported" | "snap.session.quick_captured" => {
            let act = rec.action.as_deref().unwrap_or("-");
            let fmt = rec.format.as_deref().unwrap_or("-");
            let mut parts = vec![format!("act={act}"), format!("fmt={fmt}")];
            if let Some(v) = rec.compose_ms {
                parts.push(format!("cmp={v}ms"));
            }
            if let Some(v) = rec.encode_ms {
                parts.push(format!("enc={v}ms"));
            }
            if let Some(v) = rec.duration_ms {
                parts.push(format!("dur={v}ms"));
            }
            parts.join(" ")
        }
        "snap.export_job.completed" => {
            let fmt = rec.format.as_deref().unwrap_or("-");
            let status = if rec.ok == Some(false) { "err" } else { "ok" };
            format!(
                "{status} fmt={fmt} {}ms saved={}%",
                rec.duration_ms.unwrap_or(0),
                rec.saved_pct.unwrap_or(0),
            )
        }
        "snap.ocr.completed" => {
            let status = if rec.ok == Some(false) { "err" } else { "ok" };
            format!(
                "{status} {}ms chars={} lines={}",
                rec.duration_ms.unwrap_or(0),
                rec.chars.unwrap_or(0),
                rec.lines.unwrap_or(0),
            )
        }
        "snap.scroll.finished" => format!(
            "act={} {}ms h={}",
            rec.action.as_deref().unwrap_or("-"),
            rec.duration_ms.unwrap_or(0),
            rec.height_bucket.as_deref().unwrap_or("-"),
        ),
        "snap.pin.lifecycle" => format!(
            "act={} {}ms",
            rec.action.as_deref().unwrap_or("-"),
            rec.duration_ms.unwrap_or(0),
        ),
        "snap.session.cancelled" => format!(
            "stage={} {}ms",
            rec.action.as_deref().unwrap_or("-"),
            rec.duration_ms.unwrap_or(0),
        ),
        _ => format!("{}ms", rec.duration_ms.unwrap_or(0)),
    }
}

fn push_latency_row(lines: &mut Vec<String>, label: &str, stats: &LatencyStats) {
    let cnt = if stats.failed > 0 {
        format!("{} ({} err)", stats.count, stats.failed)
    } else {
        stats.count.to_string()
    };
    lines.push(format!(
        "  {}  {}  {:>6}  {:>6}  {:>6}  {:>6.1}",
        pad_col(label, 22),
        pad_col(&cnt, 9),
        stats.p50_ms,
        stats.p95_ms,
        stats.max_ms,
        stats.avg_ms,
    ));
}

/// 渲染面向人类的高可读性能报表 (支持中英双语, 严格遵循 `NO_COLOR`)。
#[must_use]
pub fn render_perf_report(report: &PerfReport, locale: Locale, use_color: bool) -> String {
    let (accent, bold, dim, reset, green, yellow) = if use_color {
        (
            "\x1b[36;1m",
            "\x1b[1m",
            "\x1b[2m",
            "\x1b[0m",
            "\x1b[32m",
            "\x1b[33m",
        )
    } else {
        ("", "", "", "", "", "")
    };
    let zh = locale.is_zh();

    let status_text = if report.enabled {
        let label = if zh { "已开启" } else { "enabled" };
        format!("{green}{label}{reset}")
    } else {
        let reason = report.disabled_reason.as_deref().unwrap_or("disabled");
        let label = if zh {
            format!("已停用 ({reason})")
        } else {
            format!("disabled ({reason})")
        };
        format!("{yellow}{label}{reset}")
    };

    let mut lines = Vec::new();
    let subtitle = if zh {
        "本地性能数据与延迟统计"
    } else {
        "Local performance metrics & latency summary"
    };
    lines.push(format!("{accent}▌ snap perf{reset}  {subtitle}"));
    lines.push(format!("{dim}{HELP_RULE}{reset}"));
    if zh {
        lines.push(format!("  状态:   {status_text}"));
        lines.push(format!("  路径:   {}", report.path));
        lines.push(format!(
            "  存储:   {} / {}  (记录: {} / 上限 {}, 命中: {})",
            format_bytes(report.storage_bytes),
            format_bytes(report.max_bytes),
            report.total_records,
            report.max_records,
            report.matched_records
        ));
    } else {
        lines.push(format!("  Status:  {status_text}"));
        lines.push(format!("  Path:    {}", report.path));
        lines.push(format!(
            "  Storage: {} / {}  (records: {} / max {}, matched: {})",
            format_bytes(report.storage_bytes),
            format_bytes(report.max_bytes),
            report.total_records,
            report.max_records,
            report.matched_records
        ));
    }

    if report.matched_records == 0 {
        lines.push(String::new());
        if zh {
            lines.push("  暂无匹配的性能数据。".to_string());
            lines.push(
                "  完成截图、导出、OCR、长截图或无头捕获后会自动追加记录 (零网络、零隐私)。"
                    .to_string(),
            );
            lines.push(
                "  可使用 `snap perf disable` 或设置 `SNAP_NO_TELEMETRY=1` 关闭记录。".to_string(),
            );
        } else {
            lines.push("  No matching performance samples yet.".to_string());
            lines.push(
                "  Samples are appended locally after capture, export, OCR, scroll, or headless runs (zero network, zero PII)."
                    .to_string(),
            );
            lines.push(
                "  Use `snap perf disable` or set `SNAP_NO_TELEMETRY=1` to opt out.".to_string(),
            );
        }
        return lines.join("\n");
    }

    let s = &report.summary;
    lines.push(String::new());
    let sec_lat = if zh {
        "关键耗时 (ms)"
    } else {
        "Latency Summary (ms)"
    };
    lines.push(format!("{bold}{sec_lat}{reset}"));
    lines.push(format!(
        "  {dim}{}  {}  {:>6}  {:>6}  {:>6}  {:>6}{reset}",
        pad_col(if zh { "指标" } else { "Metric" }, 22),
        pad_col(if zh { "样本" } else { "Count" }, 9),
        "p50",
        "p95",
        "max",
        "avg",
    ));
    if let Some(st) = &s.wake_warm {
        push_latency_row(&mut lines, "wake (warm)", st);
    }
    if let Some(ph) = &s.wake_warm_phases {
        if let Some(st) = &ph.ipc {
            push_latency_row(&mut lines, "  ├─ ipc", st);
        }
        if let Some(st) = &ph.capture {
            push_latency_row(&mut lines, "  ├─ capture", st);
        }
        if let Some(st) = &ph.freeze {
            push_latency_row(&mut lines, "  ├─ freeze", st);
        }
        if let Some(st) = &ph.prep {
            push_latency_row(&mut lines, "  ├─ prep", st);
        }
        if let Some(st) = &ph.queue_wait {
            push_latency_row(&mut lines, "  ├─ queue wait", st);
        }
        if let Some(st) = &ph.surface {
            push_latency_row(&mut lines, "  ├─ surface", st);
        }
        if let Some(st) = &ph.redraw {
            push_latency_row(&mut lines, "  └─ redraw", st);
        }
    }
    if let Some(st) = &s.wake_cold {
        push_latency_row(&mut lines, "wake (cold)", st);
    }
    if let Some(st) = &s.wake_cold_capture {
        push_latency_row(&mut lines, "  └─ capture", st);
    }
    if let Some(st) = &s.headless {
        push_latency_row(&mut lines, "headless capture", st);
    }
    if let Some(ph) = &s.headless_phases {
        if let Some(st) = &ph.capture {
            push_latency_row(&mut lines, "  ├─ capture", st);
        }
        if let Some(st) = &ph.compose {
            push_latency_row(&mut lines, "  ├─ compose", st);
        }
        if let Some(st) = &ph.encode {
            push_latency_row(&mut lines, "  └─ encode", st);
        }
    }
    if let Some(st) = &s.export_compose {
        push_latency_row(&mut lines, "export compose", st);
    }
    if let Some(st) = &s.export_encode {
        push_latency_row(&mut lines, "export encode", st);
    }
    if let Some(st) = &s.export_session {
        push_latency_row(&mut lines, "export session", st);
    }
    if let Some(st) = &s.quick_compose {
        push_latency_row(&mut lines, "quick compose", st);
    }
    if let Some(st) = &s.quick_total {
        push_latency_row(&mut lines, "quick session", st);
    }
    if let Some(st) = &s.export_queue {
        let label = match s.export_queue_avg_saved_pct {
            Some(pct) => format!("export queue (-{pct:.0}%)"),
            None => "export queue".to_string(),
        };
        push_latency_row(&mut lines, &label, st);
    }
    if let Some(st) = &s.export_queue_wait {
        push_latency_row(&mut lines, "  └─ queue wait", st);
    }
    if let Some(st) = &s.ocr {
        push_latency_row(&mut lines, "ocr (local)", st);
    }
    if let Some(st) = &s.marker_ocr {
        push_latency_row(&mut lines, "marker ocr", st);
    }
    if let Some(st) = &s.ax_snap {
        push_latency_row(&mut lines, "ax snap (p95/ses)", st);
    }
    if let Some(st) = &s.isolated_window {
        push_latency_row(&mut lines, "isolated window", st);
    }
    if let Some(st) = &s.history_io {
        push_latency_row(&mut lines, "history write", st);
    }
    if let Some(st) = &s.external_plugin {
        push_latency_row(&mut lines, "external plugin", st);
    }
    if let Some(st) = &s.scroll {
        push_latency_row(&mut lines, "scroll capture", st);
    }
    if let Some(st) = &s.scroll_capture_avg {
        push_latency_row(&mut lines, "  └─ tick capture", st);
    }
    if let Some(st) = &s.pin_lifetime {
        push_latency_row(&mut lines, "pin lifetime", st);
    }
    if let Some(st) = &s.cancelled {
        push_latency_row(&mut lines, "cancelled session", st);
    }

    if let Some(fr) = &s.frames {
        lines.push(String::new());
        let title = if zh {
            "帧渲染统计 (us)"
        } else {
            "Frame Render (us)"
        };
        lines.push(format!("{bold}{title}{reset}"));
        if zh {
            lines.push(format!(
                "  会话: {}  总帧数: {}  增量占比: {}%",
                fr.sessions, fr.total_frames, fr.incremental_pct
            ));
            lines.push(format!(
                "  p50: {} us  p95: {} us  max: {} us  avg: {} us  (>8.3ms: {}, >16.7ms: {})",
                fr.p50_us, fr.p95_us, fr.max_us, fr.avg_us, fr.slow_8ms, fr.slow_16ms
            ));
        } else {
            lines.push(format!(
                "  sessions: {}  frames: {}  incremental: {}%",
                fr.sessions, fr.total_frames, fr.incremental_pct
            ));
            lines.push(format!(
                "  p50: {} us  p95: {} us  max: {} us  avg: {} us  (>8.3ms: {}, >16.7ms: {})",
                fr.p50_us, fr.p95_us, fr.max_us, fr.avg_us, fr.slow_8ms, fr.slow_16ms
            ));
        }
        if let (Some(cpu_avg), Some(cpu_p95), Some(pres_avg), Some(pres_p95)) = (
            fr.cpu_avg_us,
            fr.cpu_p95_us,
            fr.present_avg_us,
            fr.present_p95_us,
        ) {
            let up_suffix = fr
                .upload_avg_kb
                .map_or_else(String::new, |kb| format!("  |  upload: avg {kb} KB/frame"));
            if zh {
                lines.push(format!(
                    "  CPU 渲染: avg {cpu_avg} us / p95 {cpu_p95} us  |  Present/上传: avg {pres_avg} us / p95 {pres_p95} us{up_suffix}"
                ));
            } else {
                lines.push(format!(
                    "  cpu draw: avg {cpu_avg} us / p95 {cpu_p95} us  |  present/upload: avg {pres_avg} us / p95 {pres_p95} us{up_suffix}"
                ));
            }
        }
    }

    if !report.insights.is_empty() {
        lines.push(String::new());
        let title = if zh {
            "瓶颈诊断与优化建议"
        } else {
            "Diagnostics & Recommendations"
        };
        lines.push(format!("{bold}{title}{reset}"));
        for item in &report.insights {
            let tag = if item.severity == "warn" {
                format!("{yellow}!{reset}")
            } else {
                format!("{accent}i{reset}")
            };
            lines.push(format!(
                "  {tag} [{}] {}: {} (budget {})",
                item.code, item.metric, item.actual, item.budget
            ));
            lines.push(format!("      -> {}", item.suggestion));
        }
    } else if report.matched_records > 0 {
        lines.push(String::new());
        if zh {
            lines.push(format!("{green}✓{reset} 所有已采集指标均在预算内。"));
        } else {
            lines.push(format!(
                "{green}✓{reset} All measured metrics are within budget."
            ));
        }
    }

    if let Some(mem) = &report.memory {
        lines.push(String::new());
        let title = if zh {
            "物理内存足迹 (phys_footprint)"
        } else {
            "Memory Footprint (phys_footprint)"
        };
        lines.push(format!("{bold}{title}{reset}"));
        if zh {
            lines.push(format!(
                "  样本: {}  最新: {:.1} MB  p50: {:.1} MB  峰值: {:.1} MB",
                mem.samples, mem.latest_mb, mem.p50_mb, mem.max_mb
            ));
        } else {
            lines.push(format!(
                "  samples: {}  latest: {:.1} MB  p50: {:.1} MB  max: {:.1} MB",
                mem.samples, mem.latest_mb, mem.p50_mb, mem.max_mb
            ));
        }
    }

    if !report.breakdown_by_format.is_empty() {
        lines.push(String::new());
        let title = if zh { "按格式分布" } else { "By Format" };
        lines.push(format!("{bold}{title}{reset}"));
        for fb in &report.breakdown_by_format {
            let mut parts = vec![format!("{} ({})", fb.format, fb.count)];
            if let Some(enc) = &fb.encode {
                parts.push(format!("enc p50={}ms p95={}ms", enc.p50_ms, enc.p95_ms));
            }
            if let Some(q) = &fb.queue {
                parts.push(format!("queue p50={}ms p95={}ms", q.p50_ms, q.p95_ms));
            }
            if let Some(pct) = fb.avg_saved_pct {
                parts.push(format!("saved={pct:.1}%"));
            }
            lines.push(format!("  {}", parts.join("  ")));
        }
    }

    if !report.recent.is_empty() {
        lines.push(String::new());
        let title = if zh {
            format!("最近样本 ({})", report.recent.len())
        } else {
            format!("Recent Samples ({})", report.recent.len())
        };
        lines.push(format!("{bold}{title}{reset}"));
        for rec in &report.recent {
            let ts = format_utc_compact(rec.ts);
            let ev = rec.event.strip_prefix("snap.").unwrap_or(&rec.event);
            lines.push(format!(
                "  {dim}{ts}{reset}  {}  {}",
                pad_col(ev, 21),
                format_recent_detail(rec)
            ));
        }
    }

    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_perf_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "snap-perf-test-{tag}-{}-{}",
            std::process::id(),
            crate::telemetry::unix_timestamp_us()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn has_cjk(s: &str) -> bool {
        s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
    }

    #[test]
    fn frame_perf_accumulator_tracks_percentiles_and_incremental_ratio() {
        let mut acc = FramePerfAccumulator::new();
        assert!(acc.snapshot("warm", None).is_none());

        for i in 1..=100_u64 {
            let us = i * 100; // 100..=10_000 us
            acc.record(us, us / 4, us - us / 4, 2048 * 1024, i % 4 != 0);
        }
        let Some(TelemetryEvent::FrameStats {
            launch_mode,
            frames,
            avg_us,
            p50_us,
            p95_us,
            max_us,
            cpu_avg_us,
            cpu_p95_us,
            present_avg_us,
            present_p95_us,
            upload_avg_kb,
            slow_8ms,
            slow_16ms,
            incremental_pct,
            footprint_kb,
        }) = acc.snapshot("warm", Some(74_752))
        else {
            panic!("expected FrameStats");
        };
        assert_eq!(launch_mode, "warm");
        assert_eq!(frames, 100);
        assert_eq!(avg_us, 5050);
        assert_eq!(p50_us, 5000);
        assert_eq!(p95_us, 9500);
        assert_eq!(max_us, 10_000);
        assert_eq!(cpu_avg_us, Some(1262));
        assert_eq!(cpu_p95_us, Some(2375));
        assert_eq!(present_avg_us, Some(3787));
        assert_eq!(present_p95_us, Some(7125));
        assert_eq!(upload_avg_kb, Some(2048));
        assert_eq!(slow_8ms, 17); // 84..=100 => 17 frames > 8333 us
        assert_eq!(slow_16ms, 0);
        assert_eq!(incremental_pct, 75);
        assert_eq!(footprint_kb, Some(74_752));
    }

    #[test]
    fn append_load_skip_corrupt_and_clear_roundtrip() {
        let dir = temp_perf_dir("roundtrip");
        let rec1 = PerfRecord::from_event(
            TelemetryEvent::SessionOpened {
                launch_mode: "warm",
                wake_ms: 24,
                ipc_ms: Some(1),
                capture_ms: Some(10),
                freeze_ms: Some(4),
                prep_ms: Some(6),
                queue_wait_ms: Some(1),
                surface_ms: Some(2),
                redraw_ms: Some(3),
                monitor_count: 1,
                footprint_kb: Some(75_776),
            },
            1_700_000_000_000,
        )
        .unwrap();
        let rec2 = PerfRecord::from_event(
            TelemetryEvent::HeadlessCapture {
                mode: "fullscreen",
                format: "png",
                bytes: 120_000,
                capture_ms: Some(40),
                compose_ms: Some(5),
                encode_ms: Some(70),
                duration_ms: 118,
                footprint_kb: Some(81_920),
                ok: true,
            },
            1_700_000_005_000,
        )
        .unwrap();
        append_records_to_dir(&dir, &[rec1, rec2]).expect("append records");

        // Append a malformed line to ensure reader tolerates truncation/corruption.
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(perf_log_path(&dir))
            .unwrap();
        writeln!(f, "{{not-valid-json").unwrap();
        drop(f);

        let (loaded, bytes) = load_records_from_dir(&dir);
        assert_eq!(loaded.len(), 2);
        assert!(bytes > 0);
        assert_eq!(loaded[0].wake_ms, Some(24));
        assert_eq!(loaded[1].encode_ms, Some(70));

        let cleared = clear_dir(&dir).expect("clear dir");
        assert_eq!(cleared.removed_records, 2);
        assert!(cleared.removed_bytes > 0);
        let (after, after_bytes) = load_records_from_dir(&dir);
        assert!(after.is_empty());
        assert_eq!(after_bytes, 0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlink_perf_log_file() {
        let dir = temp_perf_dir("symlink");
        fs::create_dir_all(&dir).unwrap();
        let victim = dir.join("victim.txt");
        fs::write(&victim, b"untouched").unwrap();
        let log = perf_log_path(&dir);
        std::os::unix::fs::symlink(&victim, &log).unwrap();

        let rec = PerfRecord::from_event(
            TelemetryEvent::OcrCompleted {
                chars: 12,
                lines: 1,
                duration_ms: 90,
                ok: true,
            },
            1_700_000_000_000,
        )
        .unwrap();
        assert!(append_records_to_dir(&dir, &[rec]).is_err());
        assert_eq!(fs::read(&victim).unwrap(), b"untouched");
        assert!(clear_dir(&dir).is_err());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn aggregates_report_filters_and_renders_zero_cjk_in_english() {
        let now_ms = 1_700_000_100_000_u64;
        let records = vec![
            PerfRecord::from_event(
                TelemetryEvent::SessionOpened {
                    launch_mode: "warm",
                    wake_ms: 26,
                    ipc_ms: Some(1),
                    capture_ms: Some(11),
                    freeze_ms: Some(3),
                    prep_ms: Some(7),
                    queue_wait_ms: Some(1),
                    surface_ms: Some(2),
                    redraw_ms: Some(4),
                    monitor_count: 1,
                    footprint_kb: Some(74_752),
                },
                now_ms - 5_000,
            )
            .unwrap(),
            PerfRecord::from_event(
                TelemetryEvent::FrameStats {
                    launch_mode: "warm",
                    frames: 40,
                    avg_us: 1200,
                    p50_us: 1000,
                    p95_us: 2400,
                    max_us: 4500,
                    cpu_avg_us: Some(400),
                    cpu_p95_us: Some(900),
                    present_avg_us: Some(800),
                    present_p95_us: Some(1500),
                    upload_avg_kb: Some(1500),
                    slow_8ms: 0,
                    slow_16ms: 0,
                    incremental_pct: 90,
                    footprint_kb: Some(75_776),
                },
                now_ms - 2_000,
            )
            .unwrap(),
            PerfRecord::from_event(
                TelemetryEvent::ExportJobCompleted {
                    format: "png",
                    lossless: "balanced",
                    saved_pct: 32,
                    queue_wait_ms: Some(15),
                    threads: Some(4),
                    duration_ms: 420,
                    footprint_kb: None,
                    ok: true,
                },
                now_ms - 1_000,
            )
            .unwrap(),
            PerfRecord::from_event(
                TelemetryEvent::OcrCompleted {
                    chars: 50,
                    lines: 3,
                    duration_ms: 180,
                    ok: true,
                },
                now_ms - 7_200_000, // older than 1h
            )
            .unwrap(),
        ];

        let query = PerfQuery {
            limit: 5,
            since_ms: parse_duration_ms("1h"),
            event_filter: None,
        };
        let report = build_report(
            records,
            1024,
            "/tmp/perf/events.jsonl".to_string(),
            true,
            None,
            &query,
            now_ms,
        );
        assert_eq!(report.total_records, 4);
        assert_eq!(report.matched_records, 3);
        assert_eq!(report.summary.wake_warm.as_ref().unwrap().p50_ms, 26);
        assert_eq!(report.summary.ocr, None);
        assert_eq!(report.summary.frames.as_ref().unwrap().total_frames, 40);
        assert_eq!(report.summary.export_queue_avg_saved_pct, Some(32.0));
        assert_eq!(report.breakdown_by_format[0].format, "png");

        let en = render_perf_report(&report, Locale::En, false);
        assert!(!en.contains('\x1b'));
        assert!(!has_cjk(&en), "English perf output leaked CJK:\n{en}");
        assert!(en.contains("wake (warm)"));
        assert!(en.contains("Frame Render (us)"));

        let zh = render_perf_report(&report, Locale::ZhCn, false);
        assert!(zh.contains("本地性能数据"));
        assert!(zh.contains("关键耗时"));
    }

    #[test]
    fn non_perf_events_are_ignored_and_duration_parser_validates() {
        assert!(
            PerfRecord::from_event(
                TelemetryEvent::CliInvoked {
                    command: "help",
                    json: false,
                    quick: false,
                    preset_kind: "none",
                },
                1000,
            )
            .is_none()
        );
        assert!(
            PerfRecord::from_event(
                TelemetryEvent::WarmDispatch {
                    outcome: "dispatched",
                },
                1000,
            )
            .is_none()
        );
        assert_eq!(parse_duration_ms("500ms"), Some(500));
        assert_eq!(parse_duration_ms("30s"), Some(30_000));
        assert_eq!(parse_duration_ms("15m"), Some(900_000));
        assert_eq!(parse_duration_ms("2h"), Some(7_200_000));
        assert_eq!(parse_duration_ms("7d"), Some(604_800_000));
        assert_eq!(parse_duration_ms("0s"), None);
        assert_eq!(parse_duration_ms("10x"), None);
        assert_eq!(parse_duration_ms(""), None);
    }

    #[test]
    fn pin_open_excluded_from_lifetime_summary() {
        let now_ms = 1_700_000_000_000;
        let records = vec![
            PerfRecord::from_event(
                TelemetryEvent::PinLifecycle {
                    action: "open",
                    lifetime_ms: 0,
                },
                now_ms - 5000,
            )
            .unwrap(),
            PerfRecord::from_event(
                TelemetryEvent::PinLifecycle {
                    action: "close",
                    lifetime_ms: 4200,
                },
                now_ms - 800,
            )
            .unwrap(),
        ];
        let report = build_report(
            records,
            100,
            "/tmp/events.jsonl".to_string(),
            true,
            None,
            &PerfQuery::default(),
            now_ms,
        );
        let pin = report.summary.pin_lifetime.expect("pin stats");
        assert_eq!(pin.count, 1);
        assert_eq!(pin.p50_ms, 4200);
    }

    #[test]
    fn insights_flag_budget_violations_unaccounted_gap_and_cpu_vs_present() {
        let now_ms = 1_700_000_000_000;
        let records = vec![
            PerfRecord::from_event(
                TelemetryEvent::SessionOpened {
                    launch_mode: "warm",
                    wake_ms: 200,
                    ipc_ms: Some(0),
                    capture_ms: Some(100),
                    freeze_ms: Some(3),
                    prep_ms: Some(5),
                    queue_wait_ms: None,
                    surface_ms: None,
                    redraw_ms: Some(30),
                    monitor_count: 1,
                    footprint_kb: Some(250_000),
                },
                now_ms - 2_000,
            )
            .unwrap(),
            PerfRecord::from_event(
                TelemetryEvent::FrameStats {
                    launch_mode: "warm",
                    frames: 30,
                    avg_us: 14_000,
                    p50_us: 14_000,
                    p95_us: 20_000,
                    max_us: 24_000,
                    cpu_avg_us: Some(2_000),
                    cpu_p95_us: Some(3_000),
                    present_avg_us: Some(12_000),
                    present_p95_us: Some(17_000),
                    upload_avg_kb: Some(42_000),
                    slow_8ms: 25,
                    slow_16ms: 8,
                    incremental_pct: 50,
                    footprint_kb: None,
                },
                now_ms - 1_000,
            )
            .unwrap(),
        ];
        let report = build_report(
            records,
            512,
            "/tmp/events.jsonl".to_string(),
            true,
            None,
            &PerfQuery::default(),
            now_ms,
        );
        let codes: Vec<&str> = report.insights.iter().map(|i| i.code).collect();
        assert!(codes.contains(&"WARM_WAKE_UNACCOUNTED_GAP"));
        assert!(codes.contains(&"WARM_WAKE_OVER_BUDGET"));
        assert!(codes.contains(&"FRAME_OVER_60HZ_BUDGET"));
        assert!(codes.contains(&"LOW_INCREMENTAL_RATIO"));
        assert!(codes.contains(&"HIGH_ACTIVE_MEMORY"));
        let wake_ins = report
            .insights
            .iter()
            .find(|i| i.code == "WARM_WAKE_OVER_BUDGET")
            .unwrap();
        assert!(wake_ins.actual.contains("capture=100ms"));
        let frame_ins = report
            .insights
            .iter()
            .find(|i| i.code == "FRAME_OVER_60HZ_BUDGET")
            .unwrap();
        assert!(frame_ins.actual.contains("present-bound"));
    }
}
