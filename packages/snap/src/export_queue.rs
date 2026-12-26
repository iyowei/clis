#![cfg_attr(any(unix, test), allow(unsafe_code))]

use std::collections::{HashMap, HashSet, VecDeque};
use std::env;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command as ProcessCommand, Stdio};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::config::{clamp_max_concurrent_exports, load_config};
use crate::export::{OutputFormat, downscale_retina_if_enabled, encode_fast_png};
use crate::i18n::{LangPref, Locale};
use crate::pal;
use crate::plugin::optimize::{LosslessLevel, OptimizePlugin};

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const MAX_VISIBLE_HUD_CARDS: usize = 6;
const COORDINATOR_POLL_INTERVAL: Duration = Duration::from_millis(80);
const IDLE_SHUTDOWN_GRACE: Duration = Duration::from_millis(400);
const DONE_CARD_LINGER: Duration = Duration::from_millis(1400);
const ERROR_CARD_LINGER: Duration = Duration::from_millis(3000);

static JOB_SEQ: AtomicU64 = AtomicU64::new(1);

/// 交互叠加层投递到后台无损压缩队列的单次导出请求.
#[derive(Debug, Clone)]
pub struct ExportJobRequest {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub scale_factor: f64,
    pub downscale_retina_2x: bool,
    pub format: OutputFormat,
    pub lossless_level: LosslessLevel,
    pub explicit_optimize_action: bool,
    pub save_to_disk: bool,
    pub output_path: Option<PathBuf>,
    pub copy_to_clipboard: bool,
    pub save_capture_history: bool,
    pub locale: Locale,
    pub lang_override: Option<LangPref>,
}

/// 落盘在 spool 目录内的单任务清单 (`<id>.job.json`, 原子 rename 写入).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueuedJobManifest {
    pub id: String,
    pub created_at_ms: u64,
    pub width: u32,
    pub height: u32,
    pub scale_factor: f64,
    pub downscale_retina_2x: bool,
    pub format: OutputFormat,
    pub lossless_level: LosslessLevel,
    pub explicit_optimize_action: bool,
    pub save_to_disk: bool,
    pub output_path: Option<PathBuf>,
    pub copy_to_clipboard: bool,
    pub save_capture_history: bool,
    pub rgba_path: PathBuf,
    pub thumb_path: PathBuf,
    pub locale: String,
}

/// C-ABI 任务状态枚举 (`CExportHudJob.status`).
#[cfg(any(target_os = "macos", test))]
pub const HUD_STATUS_QUEUED: u8 = 0;
#[cfg(any(target_os = "macos", test))]
pub const HUD_STATUS_RUNNING: u8 = 1;
#[cfg(any(target_os = "macos", test))]
pub const HUD_STATUS_DONE: u8 = 2;
#[cfg(any(target_os = "macos", test))]
pub const HUD_STATUS_ERROR: u8 = 3;

/// `state_version` 高位标记: 当前快照含进行中任务 (Swift 侧据此刷新平滑进度条, 无进行中任务时直接按版本号短路跳过).
#[cfg(any(target_os = "macos", test))]
const HUD_VERSION_RUNNING_BIT: u64 = 1_u64 << 63;

/// 暴露给原生 SwiftUI 角落进度悬浮窗 (`SnapExportHudUI.swift`) 的零分配 `#[repr(C)]` 单任务结构体 (64B, align 8).
#[cfg(any(target_os = "macos", test))]
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct CExportHudJob {
    pub id: *const std::ffi::c_char,
    pub title: *const std::ffi::c_char,
    pub subtitle: *const std::ffi::c_char,
    pub status_text: *const std::ffi::c_char,
    pub thumb_path: *const std::ffi::c_char,
    pub output_path: *const std::ffi::c_char,
    pub progress: f64,
    pub status: u8,
    pub _pad: [u8; 7],
}

/// 暴露给原生 SwiftUI 角落进度悬浮窗 (`SnapExportHudUI.swift`) 的零分配 `#[repr(C)]` 快照结构体 (40B, align 8).
#[cfg(any(target_os = "macos", test))]
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct CExportHudSnapshot {
    pub state_version: u64,
    pub queued_more_label: *const std::ffi::c_char,
    pub jobs: *const CExportHudJob,
    pub jobs_len: usize,
    pub should_close: u8,
    pub _pad: [u8; 7],
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, Copy)]
struct CJobStringOffsets {
    id: usize,
    title: usize,
    subtitle: usize,
    status_text: usize,
    thumb_path: usize,
    output_path: usize,
    progress: f64,
    status: u8,
}

/// 复用式 C 字符串 arena + `CExportHudJob` 缓冲: 稳态轮询 0 次 `malloc`/`free`、0 JSON 序列化.
#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Default)]
struct HudSnapshotScratch {
    arena: Vec<u8>,
    job_offsets: Vec<CJobStringOffsets>,
    c_jobs: Vec<CExportHudJob>,
}

#[cfg(any(target_os = "macos", test))]
impl HudSnapshotScratch {
    fn push_cstr(&mut self, text: &str) -> usize {
        let start = self.arena.len();
        self.arena.reserve(text.len() + 1);
        for &b in text.as_bytes() {
            self.arena.push(if b == 0 { b' ' } else { b });
        }
        self.arena.push(0);
        start
    }

    fn build_and_deliver<F>(&mut self, state: &QueueHudState, now: Instant, deliver: F)
    where
        F: FnOnce(&CExportHudSnapshot),
    {
        self.arena.clear();
        self.job_offsets.clear();
        self.c_jobs.clear();

        let mut active_or_finished: Vec<&TrackedHudJob> = Vec::new();
        let mut queued: Vec<&TrackedHudJob> = Vec::new();
        for job in &state.jobs {
            if matches!(job.phase, JobPhase::Queued) {
                queued.push(job);
            } else {
                active_or_finished.push(job);
            }
        }

        let mut visible: Vec<&TrackedHudJob> = Vec::with_capacity(MAX_VISIBLE_HUD_CARDS);
        for j in active_or_finished.into_iter().take(MAX_VISIBLE_HUD_CARDS) {
            visible.push(j);
        }
        let remaining_slots = MAX_VISIBLE_HUD_CARDS.saturating_sub(visible.len());
        let mut shown_queued = 0_usize;
        for j in queued.iter().take(remaining_slots) {
            visible.push(j);
            shown_queued += 1;
        }
        let hidden_queued = queued.len().saturating_sub(shown_queued);
        let queued_more_offset = if hidden_queued > 0 {
            let label = format_queued_more_label(state.locale, hidden_queued);
            self.push_cstr(&label)
        } else {
            self.push_cstr("")
        };

        let mut has_running = false;
        for job in visible {
            let (status, progress, status_text_owned, out_path) = match &job.phase {
                JobPhase::Queued => (
                    HUD_STATUS_QUEUED,
                    -1.0,
                    localized_queued_status(job.locale).to_string(),
                    job.output_path.as_ref(),
                ),
                JobPhase::Running { started_at } => {
                    has_running = true;
                    let elapsed = now.saturating_duration_since(*started_at).as_secs_f64();
                    let p = estimate_running_progress(
                        elapsed,
                        job.width,
                        job.height,
                        job.format,
                        job.effective_level,
                    );
                    (
                        HUD_STATUS_RUNNING,
                        p,
                        format!("{}%", (p * 100.0).round() as u32),
                        job.output_path.as_ref(),
                    )
                }
                JobPhase::Done {
                    detail,
                    output_path,
                    ..
                } => (
                    HUD_STATUS_DONE,
                    1.0,
                    detail.clone(),
                    output_path.as_ref().or(job.output_path.as_ref()),
                ),
                JobPhase::Error { .. } => (
                    HUD_STATUS_ERROR,
                    0.0,
                    localized_error_status(job.locale).to_string(),
                    job.output_path.as_ref(),
                ),
            };

            let id = self.push_cstr(&job.id);
            let title = self.push_cstr(&job.title);
            let subtitle = self.push_cstr(&job.subtitle);
            let status_text = self.push_cstr(&status_text_owned);
            let thumb_path = match job.thumb_path.as_ref() {
                Some(p) => {
                    let s = p.to_string_lossy();
                    self.push_cstr(&s)
                }
                None => self.push_cstr(""),
            };
            let output_path = match out_path {
                Some(p) => {
                    let s = p.to_string_lossy();
                    self.push_cstr(&s)
                }
                None => self.push_cstr(""),
            };

            self.job_offsets.push(CJobStringOffsets {
                id,
                title,
                subtitle,
                status_text,
                thumb_path,
                output_path,
                progress,
                status,
            });
        }

        // 所有字符串已推入 `self.arena`, 此后直至 `deliver` 返回不再扩容, 指针 100% 稳定有效.
        let base = self.arena.as_ptr().cast::<std::ffi::c_char>();
        for off in &self.job_offsets {
            // SAFETY: 每个偏移量均来自 `push_cstr` 返回的 `self.arena` 有效边界内索引, 且以 `\0` 结尾.
            self.c_jobs.push(unsafe {
                CExportHudJob {
                    id: base.add(off.id),
                    title: base.add(off.title),
                    subtitle: base.add(off.subtitle),
                    status_text: base.add(off.status_text),
                    thumb_path: base.add(off.thumb_path),
                    output_path: base.add(off.output_path),
                    progress: off.progress,
                    status: off.status,
                    _pad: [0; 7],
                }
            });
        }

        let effective_version = if has_running {
            state.state_version | HUD_VERSION_RUNNING_BIT
        } else {
            state.state_version
        };
        // SAFETY: `queued_more_offset` 位于 `self.arena` 边界内且以 `\0` 结尾.
        let queued_more_ptr = unsafe { base.add(queued_more_offset) };
        let jobs_ptr = if self.c_jobs.is_empty() {
            std::ptr::null()
        } else {
            self.c_jobs.as_ptr()
        };

        let snapshot = CExportHudSnapshot {
            state_version: effective_version,
            queued_more_label: queued_more_ptr,
            jobs: jobs_ptr,
            jobs_len: self.c_jobs.len(),
            should_close: u8::from(state.should_close),
            _pad: [0; 7],
        };
        deliver(&snapshot);
    }
}

#[derive(Debug, Clone)]
struct ExecutedExportInfo {
    output_path: Option<PathBuf>,
    encoded_bytes: usize,
    saved_pct: Option<u32>,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
enum JobPhase {
    Queued,
    Running {
        started_at: Instant,
    },
    Done {
        finished_at: Instant,
        detail: String,
        output_path: Option<PathBuf>,
    },
    Error {
        finished_at: Instant,
    },
}

#[derive(Debug, Clone, Copy)]
struct QueueTiming {
    poll_interval: Duration,
    idle_grace: Duration,
    done_linger: Duration,
    error_linger: Duration,
}

#[derive(Debug, Clone)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct TrackedHudJob {
    id: String,
    title: String,
    subtitle: String,
    thumb_path: Option<PathBuf>,
    output_path: Option<PathBuf>,
    width: u32,
    height: u32,
    format: OutputFormat,
    effective_level: LosslessLevel,
    save_to_disk: bool,
    locale: Locale,
    phase: JobPhase,
}

#[derive(Debug)]
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct QueueHudState {
    locale: Locale,
    should_close: bool,
    state_version: u64,
    jobs: Vec<TrackedHudJob>,
    recent_completed_paths: HashMap<String, PathBuf>,
}

impl QueueHudState {
    fn new(locale: Locale) -> Self {
        Self {
            locale,
            should_close: false,
            state_version: 1,
            jobs: Vec::new(),
            recent_completed_paths: HashMap::new(),
        }
    }

    fn bump_version(&mut self) {
        self.state_version = self.state_version.wrapping_add(1) & !0x8000_0000_0000_0000;
        if self.state_version == 0 {
            self.state_version = 1;
        }
    }

    #[cfg(any(target_os = "macos", test))]
    fn has_running_jobs(&self) -> bool {
        self.jobs
            .iter()
            .any(|job| matches!(job.phase, JobPhase::Running { .. }))
    }

    #[cfg(target_os = "macos")]
    fn lookup_completed_path(&self, job_id: &str) -> Option<PathBuf> {
        if let Some(job) = self.jobs.iter().find(|j| j.id == job_id)
            && let JobPhase::Done { output_path, .. } = &job.phase
        {
            return output_path.clone().or_else(|| job.output_path.clone());
        }
        self.recent_completed_paths.get(job_id).cloned()
    }
}

/// 返回按当前用户隔离的导出队列 spool 目录 (`$TMPDIR/snap-export-queue-<uid>`).
#[must_use]
pub fn default_spool_dir() -> PathBuf {
    #[cfg(unix)]
    {
        // SAFETY: POSIX `geteuid()` 为纯只读系统调用.
        let uid = unsafe { libc::geteuid() };
        env::temp_dir().join(format!("snap-export-queue-{uid}"))
    }
    #[cfg(not(unix))]
    {
        env::temp_dir().join("snap-export-queue")
    }
}

const ORPHAN_STARTUP_GRACE: Duration = Duration::from_secs(10);
const ORPHAN_EXIT_GRACE: Duration = Duration::from_secs(1);
/// 单张 spool 原始 RGBA 文件读取上限 (256 MiB, 对齐 `pin.rs`, 防止恶意或异常超大文件触发 OOM).
const MAX_SPOOL_RGBA_BYTES: usize = 256 * 1024 * 1024;

fn verify_owned_real_dir(dir: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(dir)
        .map_err(|e| format!("failed to stat spool dir {}: {e}", dir.display()))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!(
            "refusing non-directory or symlink spool dir {}",
            dir.display()
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // SAFETY: POSIX `geteuid()` 为纯只读系统调用.
        let uid = unsafe { libc::geteuid() };
        if meta.uid() != uid {
            return Err(format!(
                "refusing spool dir {} owned by uid {} (expected {uid})",
                dir.display(),
                meta.uid()
            ));
        }
    }
    Ok(())
}

fn ensure_spool_dir(dir: &Path) -> Result<(), String> {
    match fs::symlink_metadata(dir) {
        Ok(_) => verify_owned_real_dir(dir)?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            fs::create_dir_all(dir)
                .map_err(|err| format!("failed to create spool dir {}: {err}", dir.display()))?;
            verify_owned_real_dir(dir)?;
        }
        Err(e) => {
            return Err(format!("failed to stat spool dir {}: {e}", dir.display()));
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o700));
    }
    Ok(())
}

/// 严格校验 spool 产物词法与目录封闭性: 必须位于规范化 `spool_dir` 直属单层、非隐藏且后缀匹配.
fn resolve_confined_spool_path(
    spool_dir: &Path,
    candidate: &Path,
    expected_suffix: &str,
) -> Result<PathBuf, String> {
    let canonical_spool = fs::canonicalize(spool_dir).map_err(|e| {
        format!(
            "failed to canonicalize spool dir {}: {e}",
            spool_dir.display()
        )
    })?;
    let file_name = candidate
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| format!("invalid spool artifact filename: {}", candidate.display()))?;
    if file_name.is_empty() || file_name.starts_with('.') || !file_name.ends_with(expected_suffix) {
        return Err(format!(
            "unexpected spool artifact name '{file_name}' (expected '*{expected_suffix}')"
        ));
    }
    let mut name_comps = Path::new(file_name).components();
    match (name_comps.next(), name_comps.next()) {
        (Some(Component::Normal(_)), None) => {}
        _ => {
            return Err(format!(
                "multi-component spool artifact filename rejected: {file_name}"
            ));
        }
    }
    let parent = candidate
        .parent()
        .ok_or_else(|| format!("spool artifact missing parent: {}", candidate.display()))?;
    let canonical_parent = fs::canonicalize(parent).map_err(|e| {
        format!(
            "failed to canonicalize spool artifact parent {}: {e}",
            parent.display()
        )
    })?;
    if canonical_parent != canonical_spool {
        return Err(format!(
            "spool artifact escapes spool dir: {}",
            candidate.display()
        ));
    }
    Ok(canonical_spool.join(file_name))
}

/// 严格校验必需存在的 spool 产物路径: 目录封闭、后缀匹配且为非符号链接普通文件.
fn safe_spool_artifact_path(
    spool_dir: &Path,
    candidate: &Path,
    expected_suffix: &str,
) -> Result<PathBuf, String> {
    let safe_path = resolve_confined_spool_path(spool_dir, candidate, expected_suffix)?;
    let meta = fs::symlink_metadata(&safe_path)
        .map_err(|e| format!("failed to stat spool artifact {}: {e}", safe_path.display()))?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(format!(
            "refusing symlink or non-file spool artifact {}",
            safe_path.display()
        ));
    }
    Ok(safe_path)
}

/// 严格校验可选缩略图路径: 越界/非法后缀/符号链接仍一律拒绝, 但若仅文件缺失 (`NotFound`) 则优雅降级为 `Ok(None)`.
fn safe_optional_spool_thumb_path(
    spool_dir: &Path,
    candidate: &Path,
) -> Result<Option<PathBuf>, String> {
    let safe_path = resolve_confined_spool_path(spool_dir, candidate, ".thumb.png")?;
    match fs::symlink_metadata(&safe_path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.file_type().is_file() {
                return Err(format!(
                    "refusing symlink or non-file spool thumbnail {}",
                    safe_path.display()
                ));
            }
            Ok(Some(safe_path))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!(
            "failed to stat spool thumbnail {}: {e}",
            safe_path.display()
        )),
    }
}

fn read_regular_file_nofollow(path: &Path, max_bytes: usize) -> Result<Vec<u8>, String> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let file = opts
        .open(path)
        .map_err(|e| format!("failed to open {}: {e}", path.display()))?;
    let mut buf = Vec::new();
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|e| format!("failed to read {}: {e}", path.display()))?;
    if buf.len() > max_bytes {
        return Err(format!(
            "spool file {} exceeds maximum allowed size ({max_bytes} bytes)",
            path.display()
        ));
    }
    Ok(buf)
}

/// 清理崩溃/强杀残留的无主 `.rgba` / `.thumb.png` / `.*.tmp` 文件, 防止未加密 4K 截屏滞留 `$TMPDIR`.
fn sweep_orphaned_spool_artifacts(
    spool_dir: &Path,
    active_job_ids: &HashSet<String>,
    min_age: Duration,
) {
    if verify_owned_real_dir(spool_dir).is_err() {
        return;
    }
    let Ok(entries) = fs::read_dir(spool_dir) else {
        return;
    };
    let mut all_paths: Vec<(String, PathBuf)> = Vec::new();
    let mut live_ids: HashSet<String> = active_job_ids.clone();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if let Some(job_id) = name.strip_suffix(".job.json")
            && !job_id.starts_with('.')
        {
            live_ids.insert(job_id.to_string());
            continue;
        }
        all_paths.push((name.to_string(), path));
    }

    let now = SystemTime::now();
    for (name, path) in all_paths {
        if name == "queue.lock" {
            continue;
        }
        let is_orphan = if let Some(id) = name.strip_suffix(".rgba") {
            !live_ids.contains(id)
        } else if let Some(id) = name.strip_suffix(".thumb.png") {
            !live_ids.contains(id)
        } else {
            name.starts_with('.') && name.ends_with(".tmp")
        };
        if !is_orphan {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_dir() {
            continue;
        }
        if !min_age.is_zero() {
            let Ok(modified) = meta.modified() else {
                continue;
            };
            let age = now.duration_since(modified).unwrap_or(Duration::ZERO);
            if age < min_age {
                continue;
            }
        }
        let _ = fs::remove_file(&path);
    }
}

#[cfg(unix)]
fn open_private_lock(path: &Path) -> Result<File, String> {
    let mut opts = OpenOptions::new();
    opts.create(true).read(true).write(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    opts.open(path)
        .map_err(|e| format!("failed to open queue lock {}: {e}", path.display()))
}

struct QueueWorkerLock {
    _file: File,
    #[cfg(not(unix))]
    path: PathBuf,
}

#[cfg(not(unix))]
impl Drop for QueueWorkerLock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

impl QueueWorkerLock {
    fn try_acquire(spool_dir: &Path) -> Result<Option<Self>, String> {
        ensure_spool_dir(spool_dir)?;
        let lock_path = spool_dir.join("queue.lock");

        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let file = open_private_lock(&lock_path)?;
            // SAFETY: `file.as_raw_fd()` 是有效已打开文件描述符, `flock` 非阻塞排他锁探针.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc != 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
                    return Ok(None);
                }
                return Err(format!("queue flock failed: {err}"));
            }
            Ok(Some(Self { _file: file }))
        }

        #[cfg(not(unix))]
        {
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            match opts.open(&lock_path) {
                Ok(file) => Ok(Some(Self {
                    _file: file,
                    path: lock_path,
                })),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(None),
                Err(e) => Err(format!("failed to create queue lock: {e}")),
            }
        }
    }

    fn is_worker_running(spool_dir: &Path) -> bool {
        match Self::try_acquire(spool_dir) {
            Ok(Some(_guard)) => false,
            Ok(None) => true,
            Err(_) => false,
        }
    }
}

fn write_private_file_atomic(target: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create parent {}: {e}", parent.display()))?;
    }
    let seq = JOB_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(
        ".{}.{}.{}.tmp",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("snap"),
        std::process::id(),
        seq
    );
    let tmp_path = target.with_file_name(tmp_name);
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = opts
        .open(&tmp_path)
        .map_err(|e| format!("failed to create temp file {}: {e}", tmp_path.display()))?;
    if let Err(e) = file.write_all(bytes).and_then(|()| file.flush()) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "failed to write temp file {}: {e}",
            tmp_path.display()
        ));
    }
    drop(file);
    fs::rename(&tmp_path, target).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!(
            "failed to rename {} -> {}: {e}",
            tmp_path.display(),
            target.display()
        )
    })
}

fn write_output_file_atomic(target: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create output dir {}: {e}", parent.display()))?;
    }
    let seq = JOB_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(
        ".{}.{}.{}.tmp",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("snap"),
        std::process::id(),
        seq
    );
    let tmp_path = target.with_file_name(tmp_name);
    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    let mut file = opts
        .open(&tmp_path)
        .map_err(|e| format!("failed to create temp export {}: {e}", tmp_path.display()))?;
    if let Err(e) = file.write_all(bytes).and_then(|()| file.flush()) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "failed to write temp export {}: {e}",
            tmp_path.display()
        ));
    }
    drop(file);
    fs::rename(&tmp_path, target).map_err(|e| {
        let _ = fs::remove_file(&tmp_path);
        format!("failed to finalize {}: {e}", target.display())
    })
}

fn generate_thumbnail_rgba(
    width: u32,
    height: u32,
    rgba: &[u8],
    max_w: u32,
    max_h: u32,
) -> (u32, u32, Vec<u8>) {
    if width == 0 || height == 0 {
        return (1, 1, vec![0, 0, 0, 255]);
    }
    let scale = (f64::from(max_w) / f64::from(width))
        .min(f64::from(max_h) / f64::from(height))
        .min(1.0);
    let tw = ((f64::from(width) * scale).round() as u32).clamp(1, max_w);
    let th = ((f64::from(height) * scale).round() as u32).clamp(1, max_h);
    let expected = (width as usize)
        .saturating_mul(height as usize)
        .saturating_mul(4);
    if rgba.len() != expected {
        return (1, 1, vec![0, 0, 0, 255]);
    }

    let mut out = vec![0_u8; (tw as usize) * (th as usize) * 4];
    for dy in 0..th {
        let sy = (((u64::from(dy) * u64::from(height)) / u64::from(th)) as u32).min(height - 1);
        let src_row = (sy as usize) * (width as usize);
        let dst_row = (dy as usize) * (tw as usize);
        for dx in 0..tw {
            let sx = (((u64::from(dx) * u64::from(width)) / u64::from(tw)) as u32).min(width - 1);
            let si = (src_row + (sx as usize)) * 4;
            let di = (dst_row + (dx as usize)) * 4;
            out[di..di + 4].copy_from_slice(&rgba[si..si + 4]);
        }
    }
    (tw, th, out)
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn next_job_id() -> String {
    let ms = now_millis();
    let seq = JOB_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{ms:016}-{}-{seq:04}", std::process::id())
}

fn spool_job_into_dir(
    spool_dir: &Path,
    req: &ExportJobRequest,
) -> Result<QueuedJobManifest, String> {
    ensure_spool_dir(spool_dir)?;
    let id = next_job_id();
    let rgba_path = spool_dir.join(format!("{id}.rgba"));
    let thumb_path = spool_dir.join(format!("{id}.thumb.png"));
    let job_path = spool_dir.join(format!("{id}.job.json"));

    let (tw, th, thumb_rgba) = generate_thumbnail_rgba(req.width, req.height, &req.rgba, 160, 120);
    let thumb_png = encode_fast_png(tw, th, &thumb_rgba)?;
    write_private_file_atomic(&thumb_path, &thumb_png)?;

    if let Err(err) = write_private_file_atomic(&rgba_path, &req.rgba) {
        let _ = fs::remove_file(&thumb_path);
        return Err(err);
    }

    let manifest = QueuedJobManifest {
        id,
        created_at_ms: now_millis(),
        width: req.width,
        height: req.height,
        scale_factor: req.scale_factor,
        downscale_retina_2x: req.downscale_retina_2x,
        format: req.format,
        lossless_level: req.lossless_level,
        explicit_optimize_action: req.explicit_optimize_action,
        save_to_disk: req.save_to_disk,
        output_path: req.output_path.clone(),
        copy_to_clipboard: req.copy_to_clipboard,
        save_capture_history: req.save_capture_history,
        rgba_path,
        thumb_path,
        locale: req.locale.as_str().to_string(),
    };

    let json = serde_json::to_vec(&manifest)
        .map_err(|e| format!("failed to serialize export job manifest: {e}"))?;
    if let Err(err) = write_private_file_atomic(&job_path, &json) {
        let _ = fs::remove_file(&manifest.rgba_path);
        let _ = fs::remove_file(&manifest.thumb_path);
        return Err(err);
    }

    Ok(manifest)
}

/// 后台零轮询异步回收脱离式子进程, 防止 `snap _warm` / `snap settings` / `snap history` 等长驻进程残留 POSIX `<defunct>` 僵尸进程
/// (绝不修改全局 `SIGCHLD`, 避免影响外部插件同步 `child.wait()`).
pub(crate) fn reap_detached_child(mut child: std::process::Child) {
    let _ = std::thread::Builder::new()
        .name("snap-reaper".into())
        .spawn(move || {
            let _ = child.wait();
        });
}

fn spawn_detached_export_worker(lang_override: Option<LangPref>) -> Result<(), String> {
    let exe = env::current_exe().map_err(|e| format!("unable to locate snap binary: {e}"))?;
    let mut cmd = ProcessCommand::new(exe);
    cmd.arg("_export-queue");
    if let Some(pref) = lang_override {
        cmd.args(["--lang", pref.as_str()]);
    }
    pal::forward_tcc_host_env(&mut cmd);
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = cmd
        .spawn()
        .map_err(|e| format!("failed to spawn _export-queue worker: {e}"))?;
    reap_detached_child(child);
    Ok(())
}

/// 将单次重度无损压缩导出任务异步投递到本地队列, 并按需拉起独立 `_export-queue` 进程 (零常驻守护, ~15–30ms 即返回).
pub fn enqueue_export_job(req: ExportJobRequest) -> Result<(), String> {
    let spool_dir = default_spool_dir();
    let _manifest = spool_job_into_dir(&spool_dir, &req)?;
    if !QueueWorkerLock::is_worker_running(&spool_dir) {
        spawn_detached_export_worker(req.lang_override)?;
    }
    Ok(())
}

fn list_pending_job_files(spool_dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(spool_dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|name| name.ends_with(".job.json") && !name.starts_with('.'))
        })
        .collect();
    files.sort();
    files
}

fn parse_manifest_locale(raw: &str, fallback: Locale) -> Locale {
    match LangPref::parse(raw) {
        Some(LangPref::Fixed(loc)) => loc,
        _ => fallback,
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn estimate_running_progress(
    elapsed_secs: f64,
    width: u32,
    height: u32,
    format: OutputFormat,
    level: LosslessLevel,
) -> f64 {
    let mp = (f64::from(width) * f64::from(height)) / 1_000_000.0;
    let tau = match (format, level) {
        (OutputFormat::Avif, LosslessLevel::Max) => (2.4 * mp).clamp(2.5, 22.0),
        (OutputFormat::Avif, _) => (1.0 * mp).clamp(1.2, 8.0),
        (OutputFormat::Png, LosslessLevel::Max) => (1.3 * mp).clamp(1.5, 12.0),
        (OutputFormat::Png, _) | (OutputFormat::Webp, _) => (0.7 * mp).clamp(0.8, 5.0),
    };
    let raw = 0.08 + 0.84 * (1.0 - (-elapsed_secs.max(0.0) / tau).exp());
    raw.clamp(0.08, 0.92)
}

fn format_bytes_human(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else if bytes >= 1024 {
        format!("{} KB", (bytes + 512) / 1024)
    } else {
        format!("{bytes} B")
    }
}

fn localized_clipboard_title(locale: Locale) -> &'static str {
    match locale {
        Locale::ZhCn => "剪贴板图像",
        Locale::ZhHk | Locale::ZhMo => "剪貼板影像",
        Locale::Ja => "クリップボード画像",
        Locale::Ko | Locale::KoKp => "클립보드 이미지",
        _ => "Clipboard Image",
    }
}

fn localized_subtitle(locale: Locale, format: OutputFormat, level: LosslessLevel) -> String {
    let fmt_tag = match format {
        OutputFormat::Png => "PNG",
        OutputFormat::Avif => "AVIF",
        OutputFormat::Webp => "WebP",
    };
    let lvl_tag = match (locale, level) {
        (Locale::ZhCn, LosslessLevel::Max) => "极限无损",
        (Locale::ZhCn, LosslessLevel::Balanced) => "均衡无损",
        (Locale::ZhCn, LosslessLevel::Off) => "快速导出",
        (Locale::ZhHk | Locale::ZhMo, LosslessLevel::Max) => "極限無損",
        (Locale::ZhHk | Locale::ZhMo, LosslessLevel::Balanced) => "均衡無損",
        (Locale::ZhHk | Locale::ZhMo, LosslessLevel::Off) => "快速匯出",
        (Locale::Ja, LosslessLevel::Max) => "最大可逆圧縮",
        (Locale::Ja, LosslessLevel::Balanced) => "バランス可逆",
        (Locale::Ja, LosslessLevel::Off) => "高速保存",
        (Locale::Ko | Locale::KoKp, LosslessLevel::Max) => "최대 무손실",
        (Locale::Ko | Locale::KoKp, LosslessLevel::Balanced) => "균형 무손실",
        (Locale::Ko | Locale::KoKp, LosslessLevel::Off) => "빠른 저장",
        (_, LosslessLevel::Max) => "Max Lossless",
        (_, LosslessLevel::Balanced) => "Balanced Lossless",
        (_, LosslessLevel::Off) => "Fast Export",
    };
    format!("{fmt_tag} · {lvl_tag}")
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn localized_queued_status(locale: Locale) -> &'static str {
    match locale {
        Locale::ZhCn => "排队中",
        Locale::ZhHk | Locale::ZhMo => "排隊中",
        Locale::Ja => "待機中",
        Locale::Ko | Locale::KoKp => "대기 중",
        _ => "Queued",
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn localized_error_status(locale: Locale) -> &'static str {
    match locale {
        Locale::ZhCn => "导出失败",
        Locale::ZhHk | Locale::ZhMo => "匯出失敗",
        Locale::Ja => "失敗",
        Locale::Ko | Locale::KoKp => "실패",
        _ => "Failed",
    }
}

fn localized_done_detail(locale: Locale, save_to_disk: bool, info: &ExecutedExportInfo) -> String {
    let size = format_bytes_human(info.encoded_bytes);
    let body = match info.saved_pct {
        Some(pct) if pct > 0 => format!("{size} (-{pct}%)"),
        _ => size,
    };
    if save_to_disk {
        body
    } else {
        match locale {
            Locale::ZhCn => format!("已复制 · {body}"),
            Locale::ZhHk | Locale::ZhMo => format!("已複製 · {body}"),
            Locale::Ja => format!("コピー済 · {body}"),
            Locale::Ko | Locale::KoKp => format!("복사됨 · {body}"),
            _ => format!("Copied · {body}"),
        }
    }
}

#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn format_queued_more_label(locale: Locale, count: usize) -> String {
    match locale {
        Locale::ZhCn => format!("+{count} 项排队中"),
        Locale::ZhHk | Locale::ZhMo => format!("+{count} 項排隊中"),
        Locale::Ja => format!("他 {count} 件待機中"),
        Locale::Ko | Locale::KoKp => format!("+{count}개 대기 중"),
        _ => format!("+{count} more queued"),
    }
}

fn job_display_title(manifest: &QueuedJobManifest, locale: Locale) -> String {
    if let Some(ref path) = manifest.output_path
        && let Some(name) = path.file_name().and_then(|n| n.to_str())
        && !name.is_empty()
    {
        return name.to_string();
    }
    localized_clipboard_title(locale).to_string()
}

fn effective_job_level(manifest: &QueuedJobManifest) -> LosslessLevel {
    let plugin = OptimizePlugin::new(manifest.lossless_level);
    if manifest.explicit_optimize_action {
        plugin.explicit_action_level()
    } else {
        plugin.level
    }
}

fn compute_export_queue_wait_ms(created_at_ms: u64) -> Option<u64> {
    if created_at_ms == 0 {
        return None;
    }
    let delta = crate::telemetry::unix_timestamp_ms().checked_sub(created_at_ms)?;
    (delta <= 3_600_000).then_some(delta)
}

fn execute_export_job(
    spool_dir: &Path,
    manifest: &QueuedJobManifest,
    threads_per_job: usize,
) -> Result<ExecutedExportInfo, String> {
    let job_started = Instant::now();
    let queue_wait_ms = compute_export_queue_wait_ms(manifest.created_at_ms);
    let threads = u64::try_from(threads_per_job).ok();
    let res = execute_export_job_inner(spool_dir, manifest, threads_per_job);
    match &res {
        Ok(info) => {
            crate::telemetry::track(crate::telemetry::TelemetryEvent::ExportJobCompleted {
                format: manifest.format.as_str(),
                lossless: manifest.lossless_level.as_str(),
                saved_pct: i64::from(info.saved_pct.unwrap_or(0)),
                queue_wait_ms,
                threads,
                duration_ms: u64::try_from(job_started.elapsed().as_millis()).unwrap_or(u64::MAX),
                footprint_kb: crate::perf::current_phys_footprint_kb(),
                ok: true,
            });
        }
        Err(_) => {
            crate::telemetry::track(crate::telemetry::TelemetryEvent::ExportJobCompleted {
                format: manifest.format.as_str(),
                lossless: manifest.lossless_level.as_str(),
                saved_pct: 0,
                queue_wait_ms,
                threads,
                duration_ms: u64::try_from(job_started.elapsed().as_millis()).unwrap_or(u64::MAX),
                footprint_kb: crate::perf::current_phys_footprint_kb(),
                ok: false,
            });
        }
    }
    crate::telemetry::flush();
    res
}

fn execute_export_job_inner(
    spool_dir: &Path,
    manifest: &QueuedJobManifest,
    threads_per_job: usize,
) -> Result<ExecutedExportInfo, String> {
    let safe_rgba = safe_spool_artifact_path(spool_dir, &manifest.rgba_path, ".rgba")?;
    let raw_rgba = read_regular_file_nofollow(&safe_rgba, MAX_SPOOL_RGBA_BYTES)?;
    let (w, h, rgba) = downscale_retina_if_enabled(
        manifest.width,
        manifest.height,
        raw_rgba,
        manifest.scale_factor,
        manifest.downscale_retina_2x,
    );

    let baseline_len = encode_fast_png(w, h, &rgba).ok().map(|b| b.len());
    let plugin = OptimizePlugin::new(manifest.lossless_level);
    let encoded_bytes = if manifest.explicit_optimize_action {
        plugin.encode_explicit_action_with_threads(
            &rgba,
            w,
            h,
            manifest.format,
            Some(threads_per_job),
        )?
    } else {
        plugin.encode_optimized_with_threads(&rgba, w, h, manifest.format, Some(threads_per_job))?
    };

    let mut written_path = None;
    if manifest.save_to_disk || manifest.output_path.is_some() {
        let target = manifest
            .output_path
            .clone()
            .ok_or_else(|| "missing target output_path for disk export".to_string())?;
        write_output_file_atomic(&target, &encoded_bytes)?;
        written_path = Some(target);
    }

    if manifest.copy_to_clipboard {
        pal::copy_image_to_clipboard(w, h, &rgba, &encoded_bytes, manifest.format)?;
    }

    if manifest.save_capture_history {
        crate::history::record_capture(true, w, h, &rgba, &encoded_bytes, manifest.format);
    }

    let saved_pct = baseline_len.and_then(|base| {
        let encoded_len = encoded_bytes.len();
        if base > encoded_len && base > 0 {
            let saved = base - encoded_len;
            Some(
                ((saved as f64 / base as f64) * 100.0)
                    .round()
                    .clamp(1.0, 99.0) as u32,
            )
        } else {
            None
        }
    });

    Ok(ExecutedExportInfo {
        output_path: written_path,
        encoded_bytes: encoded_bytes.len(),
        saved_pct,
    })
}

fn run_queue_coordinator<F>(
    spool_dir: PathBuf,
    state: Arc<Mutex<QueueHudState>>,
    max_concurrent_provider: Arc<dyn Fn() -> usize + Send + Sync>,
    executor: Arc<F>,
    timing: QueueTiming,
) where
    F: Fn(&QueuedJobManifest, usize) -> Result<ExecutedExportInfo, String> + Send + Sync + 'static,
{
    let active_count = Arc::new(AtomicUsize::new(0));
    let wakeup = Arc::new((Mutex::new(0_u64), Condvar::new()));
    let mut seen_ids: HashSet<String> = HashSet::new();
    let mut pending: VecDeque<(PathBuf, QueuedJobManifest)> = VecDeque::new();
    let mut idle_since: Option<Instant> = None;

    let cpus = std::thread::available_parallelism()
        .map(std::num::NonZeroUsize::get)
        .unwrap_or(4);

    // 启动清扫上次崩溃/SIGKILL 遗留的未加密无主截屏与临时文件 (10s 宽限避免误删并发入队中的新任务)
    sweep_orphaned_spool_artifacts(&spool_dir, &HashSet::new(), ORPHAN_STARTUP_GRACE);

    loop {
        // 1. 扫描 spool 目录新投递的 `.job.json` (按零填充毫秒时间戳自然 FIFO 排序)
        for job_path in list_pending_job_files(&spool_dir) {
            let Ok(raw_bytes) =
                read_regular_file_nofollow(&job_path, crate::i18n::MAX_CONFIG_BYTES)
            else {
                continue;
            };
            let Ok(raw) = String::from_utf8(raw_bytes) else {
                continue;
            };
            match serde_json::from_str::<QueuedJobManifest>(&raw) {
                Ok(mut manifest) => {
                    if !seen_ids.insert(manifest.id.clone()) {
                        continue;
                    }
                    let (Ok(safe_rgba), Ok(safe_thumb)) = (
                        safe_spool_artifact_path(&spool_dir, &manifest.rgba_path, ".rgba"),
                        safe_optional_spool_thumb_path(&spool_dir, &manifest.thumb_path),
                    ) else {
                        // 拒绝越界、非法后缀或符号链接清单路径, 仅删除该 `.job.json` 本身
                        let _ = fs::remove_file(&job_path);
                        continue;
                    };
                    manifest.rgba_path = safe_rgba;
                    if let Some(ref thumb) = safe_thumb {
                        manifest.thumb_path = thumb.clone();
                    }

                    let eff_level = effective_job_level(&manifest);
                    let mut guard = state
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let job_locale = parse_manifest_locale(&manifest.locale, guard.locale);
                    let title = job_display_title(&manifest, job_locale);
                    let subtitle = localized_subtitle(job_locale, manifest.format, eff_level);
                    guard.jobs.push(TrackedHudJob {
                        id: manifest.id.clone(),
                        title,
                        subtitle,
                        thumb_path: safe_thumb,
                        output_path: manifest.output_path.clone(),
                        width: manifest.width,
                        height: manifest.height,
                        format: manifest.format,
                        effective_level: eff_level,
                        save_to_disk: manifest.save_to_disk || manifest.output_path.is_some(),
                        locale: job_locale,
                        phase: JobPhase::Queued,
                    });
                    guard.bump_version();
                    drop(guard);
                    pending.push_back((job_path, manifest));
                }
                Err(_) => {
                    // 清理损坏清单文件, 防止队列卡死
                    let _ = fs::remove_file(&job_path);
                }
            }
        }

        // 2. 动态读取偏好设置并发度 (`1..=6`), 按槽位派发压缩工作线程
        let max_concurrent = clamp_max_concurrent_exports(max_concurrent_provider());
        let threads_per_job = (cpus / max_concurrent).max(1);

        while active_count.load(Ordering::Acquire) < max_concurrent {
            let Some((job_path, manifest)) = pending.pop_front() else {
                break;
            };
            {
                let mut guard = state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(tracked) = guard.jobs.iter_mut().find(|j| j.id == manifest.id) {
                    tracked.phase = JobPhase::Running {
                        started_at: Instant::now(),
                    };
                    guard.bump_version();
                }
            }
            active_count.fetch_add(1, Ordering::AcqRel);
            let active_ref = Arc::clone(&active_count);
            let state_ref = Arc::clone(&state);
            let exec_ref = Arc::clone(&executor);
            let wake_ref = Arc::clone(&wakeup);
            let err_job_path = job_path.clone();
            let err_rgba_path = manifest.rgba_path.clone();
            let err_job_id = manifest.id.clone();
            let worker_spool = spool_dir.clone();

            let spawned = std::thread::Builder::new()
                .name("snap-export-worker".to_string())
                .spawn(move || {
                    let result = exec_ref(&manifest, threads_per_job);
                    let _ = fs::remove_file(&job_path);
                    if let Ok(safe_rgba) =
                        safe_spool_artifact_path(&worker_spool, &manifest.rgba_path, ".rgba")
                    {
                        let _ = fs::remove_file(safe_rgba);
                    }

                    {
                        let mut guard = state_ref
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        let mut completed_entry: Option<(String, PathBuf)> = None;
                        if let Some(tracked) = guard.jobs.iter_mut().find(|j| j.id == manifest.id) {
                            match result {
                                Ok(info) => {
                                    let detail = localized_done_detail(
                                        tracked.locale,
                                        tracked.save_to_disk,
                                        &info,
                                    );
                                    if let Some(ref p) = info.output_path {
                                        completed_entry = Some((manifest.id.clone(), p.clone()));
                                    }
                                    tracked.phase = JobPhase::Done {
                                        finished_at: Instant::now(),
                                        detail,
                                        output_path: info.output_path,
                                    };
                                }
                                Err(_) => {
                                    tracked.phase = JobPhase::Error {
                                        finished_at: Instant::now(),
                                    };
                                }
                            }
                        }
                        if let Some((id, path)) = completed_entry {
                            guard.recent_completed_paths.insert(id, path);
                        }
                        guard.bump_version();
                    }

                    active_ref.fetch_sub(1, Ordering::AcqRel);
                    let (lock, cvar) = &*wake_ref;
                    let mut seq = lock
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    *seq = seq.wrapping_add(1);
                    cvar.notify_all();
                });

            if spawned.is_err() {
                active_count.fetch_sub(1, Ordering::AcqRel);
                let _ = fs::remove_file(&err_job_path);
                if let Ok(safe_rgba) = safe_spool_artifact_path(&spool_dir, &err_rgba_path, ".rgba")
                {
                    let _ = fs::remove_file(safe_rgba);
                }
                let mut guard = state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if let Some(tracked) = guard.jobs.iter_mut().find(|j| j.id == err_job_id) {
                    tracked.phase = JobPhase::Error {
                        finished_at: Instant::now(),
                    };
                    guard.bump_version();
                }
            }
        }

        // 3. 清理已过展示停留期的完成/失败卡片及其缩略图文件
        let now = Instant::now();
        let jobs_empty = {
            let mut guard = state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut expired_thumbs: Vec<PathBuf> = Vec::new();
            let prev_len = guard.jobs.len();
            guard.jobs.retain(|job| {
                let expired = match &job.phase {
                    JobPhase::Done { finished_at, .. } => {
                        now.saturating_duration_since(*finished_at) >= timing.done_linger
                    }
                    JobPhase::Error { finished_at } => {
                        now.saturating_duration_since(*finished_at) >= timing.error_linger
                    }
                    JobPhase::Queued | JobPhase::Running { .. } => false,
                };
                if expired && let Some(ref thumb) = job.thumb_path {
                    expired_thumbs.push(thumb.clone());
                }
                !expired
            });
            if guard.jobs.len() != prev_len {
                guard.bump_version();
            }
            let empty = guard.jobs.is_empty();
            drop(guard);
            for thumb in expired_thumbs {
                if let Ok(safe_thumb) = safe_spool_artifact_path(&spool_dir, &thumb, ".thumb.png") {
                    let _ = fs::remove_file(safe_thumb);
                }
            }
            empty
        };

        // 4. 零常驻退出判定: 全部任务与卡片清空且 spool 持续空闲 >= idle_grace
        let is_idle = active_count.load(Ordering::Acquire) == 0
            && pending.is_empty()
            && jobs_empty
            && list_pending_job_files(&spool_dir).is_empty();

        if is_idle {
            let started = *idle_since.get_or_insert(now);
            if now.saturating_duration_since(started) >= timing.idle_grace {
                sweep_orphaned_spool_artifacts(&spool_dir, &HashSet::new(), ORPHAN_EXIT_GRACE);
                let mut guard = state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.should_close = true;
                guard.bump_version();
                break;
            }
        } else {
            idle_since = None;
        }

        let (lock, cvar) = &*wakeup;
        let guard = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _ = cvar.wait_timeout(guard, timing.poll_interval);
    }
}

#[cfg(target_os = "macos")]
mod macos_hud {
    use std::ffi::{CStr, c_char, c_void};
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use super::{CExportHudSnapshot, HudSnapshotScratch, QueueHudState};

    type DeliverSnapshotFn = unsafe extern "C" fn(*mut c_void, *const CExportHudSnapshot);
    type PollStateFn = unsafe extern "C" fn(*mut c_void, u64, DeliverSnapshotFn, *mut c_void);
    type CardClickFn = unsafe extern "C" fn(*mut c_void, *const c_char);

    unsafe extern "C" {
        fn snap_export_hud_run(
            poll_state: PollStateFn,
            on_card_click: CardClickFn,
            ctx: *mut c_void,
        ) -> i32;
    }

    struct HudFfiCtx {
        state: Arc<Mutex<QueueHudState>>,
        scratch: Mutex<HudSnapshotScratch>,
    }

    unsafe extern "C" fn poll_state_cb(
        ctx: *mut c_void,
        last_seen_version: u64,
        deliver: DeliverSnapshotFn,
        deliver_ctx: *mut c_void,
    ) {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            if ctx.is_null() {
                return;
            }
            // SAFETY: `ctx` 指向 `run_macos_hud` 栈上存活的 `HudFfiCtx`, 在 `snap_export_hud_run` 返回前始终有效.
            let hud_ctx = unsafe { &*(ctx.cast::<HudFfiCtx>()) };
            let state_guard = hud_ctx
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);

            // 空闲/静态态快速短路: 无进行中任务且版本号未变时零拷贝、零回调直接返回 (~20ns).
            if !state_guard.has_running_jobs() && state_guard.state_version == last_seen_version {
                return;
            }

            let mut scratch = hud_ctx
                .scratch
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            scratch.build_and_deliver(&state_guard, Instant::now(), |snapshot| {
                // SAFETY: `snapshot` 及其内部所有 C 字符串/数组指针在 `deliver` 同步返回前均借用自存活的 `scratch`.
                unsafe {
                    deliver(deliver_ctx, snapshot);
                }
            });
        }));
    }

    unsafe extern "C" fn on_card_click_cb(ctx: *mut c_void, job_id_ptr: *const c_char) {
        let _ = catch_unwind(AssertUnwindSafe(|| {
            if ctx.is_null() || job_id_ptr.is_null() {
                return;
            }
            // SAFETY: `ctx` 为有效 `HudFfiCtx`, `job_id_ptr` 为 Swift 传入的以 NUL 结尾的 UTF-8 C 字符串.
            let (hud_ctx, job_id) = unsafe {
                let c = &*(ctx.cast::<HudFfiCtx>());
                let s = CStr::from_ptr(job_id_ptr).to_string_lossy().into_owned();
                (c, s)
            };
            let target = {
                let guard = hud_ctx
                    .state
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                guard.lookup_completed_path(&job_id)
            };
            if let Some(path) = target {
                crate::pal::macos::reveal_in_finder(&path);
            }
        }));
    }

    /// 启动原生 Apple SwiftUI 角落缩略图进度悬浮窗; 返回 `true` 表示由 HUD 正常跑完退出, 返回 `false` 表示需回退至无头等待.
    pub(super) fn run_macos_hud(state: Arc<Mutex<QueueHudState>>) -> bool {
        let mut ctx = HudFfiCtx {
            state,
            scratch: Mutex::new(HudSnapshotScratch::default()),
        };
        // SAFETY: 所有回调均为有效 `extern "C"` 函数指针, `ctx` 在整个调用期间有效.
        let rc = unsafe {
            snap_export_hud_run(
                poll_state_cb,
                on_card_click_cb,
                (&raw mut ctx).cast::<c_void>(),
            )
        };
        rc == 0
    }
}

/// 隐藏子命令 `_export-queue` 入口: 获取队列单实例锁, 并发压缩 spool 内任务并在 macOS 桌面角落展示原生进度缩略图, 全部完成后自动退出零常驻.
pub fn run_export_queue_worker(locale: Locale) -> Result<(), String> {
    let spool_dir = default_spool_dir();
    let Some(worker_lock) = QueueWorkerLock::try_acquire(&spool_dir)? else {
        return Ok(());
    };

    let state = Arc::new(Mutex::new(QueueHudState::new(locale)));
    let coord_state = Arc::clone(&state);
    let coord_spool = spool_dir.clone();
    let max_concurrent_provider: Arc<dyn Fn() -> usize + Send + Sync> = Arc::new(|| {
        let cfg = load_config();
        crate::telemetry::set_local_perf_enabled(cfg.record_perf_metrics);
        cfg.max_concurrent_exports
    });
    let exec_spool = spool_dir.clone();
    let executor = Arc::new(move |manifest: &QueuedJobManifest, threads: usize| {
        execute_export_job(&exec_spool, manifest, threads)
    });

    let coord_handle = std::thread::Builder::new()
        .name("snap-export-coordinator".to_string())
        .spawn(move || {
            run_queue_coordinator(
                coord_spool,
                coord_state,
                max_concurrent_provider,
                executor,
                QueueTiming {
                    poll_interval: COORDINATOR_POLL_INTERVAL,
                    idle_grace: IDLE_SHUTDOWN_GRACE,
                    done_linger: DONE_CARD_LINGER,
                    error_linger: ERROR_CARD_LINGER,
                },
            );
        })
        .map_err(|e| format!("failed to spawn export queue coordinator: {e}"))?;

    #[cfg(target_os = "macos")]
    {
        let _hud_ok = macos_hud::run_macos_hud(Arc::clone(&state));
    }

    let _ = coord_handle.join();
    drop(worker_lock);

    // 消除退出瞬间新任务写入的极短竞态窗口: 若释放锁后 spool 仍有新任务, 立即拉起接班 worker
    if !list_pending_job_files(&spool_dir).is_empty()
        && !QueueWorkerLock::is_worker_running(&spool_dir)
    {
        let _ = spawn_detached_export_worker(Some(LangPref::Fixed(locale)));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_test_rgba(w: u32, h: u32, seed: u8) -> Vec<u8> {
        let mut rgba = vec![0_u8; (w as usize) * (h as usize) * 4];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 4) as usize;
                rgba[idx] = ((x * 5 + u32::from(seed) * 19) % 256) as u8;
                rgba[idx + 1] = ((y * 7 + u32::from(seed) * 31) % 256) as u8;
                rgba[idx + 2] = 140_u8.wrapping_add(seed.wrapping_mul(11));
                rgba[idx + 3] = 255;
            }
        }
        rgba
    }

    #[test]
    fn c_export_hud_abi_layout_and_delivery_match_swift_offsets() {
        // 严格断言 64-bit LP64 C-ABI 布局与 `SnapExportHudUI.swift::CExportHudLayout` 字节偏移完全一致.
        #[cfg(target_pointer_width = "64")]
        {
            assert_eq!(std::mem::size_of::<CExportHudSnapshot>(), 40);
            assert_eq!(std::mem::align_of::<CExportHudSnapshot>(), 8);
            assert_eq!(std::mem::offset_of!(CExportHudSnapshot, state_version), 0);
            assert_eq!(
                std::mem::offset_of!(CExportHudSnapshot, queued_more_label),
                8
            );
            assert_eq!(std::mem::offset_of!(CExportHudSnapshot, jobs), 16);
            assert_eq!(std::mem::offset_of!(CExportHudSnapshot, jobs_len), 24);
            assert_eq!(std::mem::offset_of!(CExportHudSnapshot, should_close), 32);

            assert_eq!(std::mem::size_of::<CExportHudJob>(), 64);
            assert_eq!(std::mem::align_of::<CExportHudJob>(), 8);
            assert_eq!(std::mem::offset_of!(CExportHudJob, id), 0);
            assert_eq!(std::mem::offset_of!(CExportHudJob, title), 8);
            assert_eq!(std::mem::offset_of!(CExportHudJob, subtitle), 16);
            assert_eq!(std::mem::offset_of!(CExportHudJob, status_text), 24);
            assert_eq!(std::mem::offset_of!(CExportHudJob, thumb_path), 32);
            assert_eq!(std::mem::offset_of!(CExportHudJob, output_path), 40);
            assert_eq!(std::mem::offset_of!(CExportHudJob, progress), 48);
            assert_eq!(std::mem::offset_of!(CExportHudJob, status), 56);
        }

        let mut state = QueueHudState::new(Locale::En);
        let now = Instant::now();
        state.jobs.push(TrackedHudJob {
            id: "0001-123-0001".to_string(),
            title: "snap-abc1234.avif".to_string(),
            subtitle: "AVIF · Max Lossless".to_string(),
            thumb_path: Some(PathBuf::from("/tmp/thumb.png")),
            output_path: Some(PathBuf::from("/Users/demo/Pictures/snap-abc1234.avif")),
            width: 1200,
            height: 800,
            format: OutputFormat::Avif,
            effective_level: LosslessLevel::Max,
            save_to_disk: true,
            locale: Locale::En,
            phase: JobPhase::Running { started_at: now },
        });
        for idx in 0..7 {
            state.jobs.push(TrackedHudJob {
                id: format!("queued-{idx}"),
                title: format!("shot-{idx}.png"),
                subtitle: "PNG · Balanced Lossless".to_string(),
                thumb_path: Some(PathBuf::from("/tmp/q.png")),
                output_path: None,
                width: 640,
                height: 480,
                format: OutputFormat::Png,
                effective_level: LosslessLevel::Balanced,
                save_to_disk: false,
                locale: Locale::En,
                phase: JobPhase::Queued,
            });
        }
        state.bump_version();

        let mut scratch = HudSnapshotScratch::default();
        let mut delivered = false;
        scratch.build_and_deliver(&state, now + Duration::from_secs(1), |snap| {
            delivered = true;
            assert_eq!(snap.should_close, 0);
            assert_eq!(
                snap.state_version,
                state.state_version | HUD_VERSION_RUNNING_BIT
            );
            assert_eq!(snap.jobs_len, MAX_VISIBLE_HUD_CARDS);
            assert!(!snap.jobs.is_null());

            // SAFETY: `snap` 由 `build_and_deliver` 在本闭包内同步借用, 所有指针均为 NUL 结尾有效 UTF-8.
            let (more_label, first_id, first_title, first_status, first_progress) = unsafe {
                let more = std::ffi::CStr::from_ptr(snap.queued_more_label)
                    .to_str()
                    .expect("utf8 more");
                let first = &*snap.jobs;
                let id = std::ffi::CStr::from_ptr(first.id)
                    .to_str()
                    .expect("utf8 id");
                let title = std::ffi::CStr::from_ptr(first.title)
                    .to_str()
                    .expect("utf8 title");
                (
                    more.to_string(),
                    id.to_string(),
                    title.to_string(),
                    first.status,
                    first.progress,
                )
            };
            assert_eq!(more_label, "+2 more queued");
            assert_eq!(first_id, "0001-123-0001");
            assert_eq!(first_title, "snap-abc1234.avif");
            assert_eq!(first_status, HUD_STATUS_RUNNING);
            assert!((0.08..=0.92).contains(&first_progress));
        });
        assert!(delivered);

        // 全部改为 Done 后 `has_running_jobs() == false` 且 `state_version` 不含 `HUD_VERSION_RUNNING_BIT`, 支持零回调短路跳过.
        for job in &mut state.jobs {
            job.phase = JobPhase::Done {
                finished_at: now,
                detail: "64 KB (-44%)".to_string(),
                output_path: None,
            };
        }
        state.bump_version();
        assert!(!state.has_running_jobs());
        scratch.build_and_deliver(&state, now, |snap| {
            assert_eq!(snap.state_version, state.state_version);
            assert_eq!(snap.state_version & HUD_VERSION_RUNNING_BIT, 0);
        });
    }

    #[test]
    fn bounded_concurrency_queue_respects_limit_produces_valid_pngs_and_cleans_spool() {
        let base = env::temp_dir().join(format!(
            "snap-export-queue-test-{}-{}",
            std::process::id(),
            now_millis()
        ));
        let spool_dir = base.join("spool");
        let out_dir = base.join("out");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&out_dir).expect("create out dir");

        let (w, h) = (64_u32, 48_u32);
        let mut expected_outputs: Vec<(PathBuf, Vec<u8>)> = Vec::new();
        for i in 0..6_u8 {
            let rgba = make_test_rgba(w, h, i + 1);
            let out_path = out_dir.join(format!("shot-{i}.png"));
            let req = ExportJobRequest {
                width: w,
                height: h,
                rgba: rgba.clone(),
                scale_factor: 1.0,
                downscale_retina_2x: false,
                format: OutputFormat::Png,
                lossless_level: LosslessLevel::Balanced,
                explicit_optimize_action: false,
                save_to_disk: true,
                output_path: Some(out_path.clone()),
                copy_to_clipboard: false,
                save_capture_history: false,
                locale: Locale::En,
                lang_override: None,
            };
            let manifest = spool_job_into_dir(&spool_dir, &req).expect("spool job");
            assert!(manifest.thumb_path.is_file());
            assert!(manifest.rgba_path.is_file());
            expected_outputs.push((out_path, rgba));
        }

        let active_now = Arc::new(AtomicUsize::new(0));
        let peak_active = Arc::new(AtomicUsize::new(0));
        let active_exec = Arc::clone(&active_now);
        let peak_exec = Arc::clone(&peak_active);
        let exec_spool = spool_dir.clone();

        let executor = Arc::new(
            move |manifest: &QueuedJobManifest,
                  threads: usize|
                  -> Result<ExecutedExportInfo, String> {
                let cur = active_exec.fetch_add(1, Ordering::AcqRel) + 1;
                peak_exec.fetch_max(cur, Ordering::AcqRel);
                std::thread::sleep(Duration::from_millis(45));
                let res = execute_export_job(&exec_spool, manifest, threads);
                active_exec.fetch_sub(1, Ordering::AcqRel);
                res
            },
        );

        let state = Arc::new(Mutex::new(QueueHudState::new(Locale::En)));
        run_queue_coordinator(
            spool_dir.clone(),
            Arc::clone(&state),
            Arc::new(|| 3),
            executor,
            QueueTiming {
                poll_interval: Duration::from_millis(15),
                idle_grace: Duration::from_millis(60),
                done_linger: Duration::from_millis(30),
                error_linger: Duration::from_millis(30),
            },
        );

        let peak = peak_active.load(Ordering::Acquire);
        assert!(
            (2..=3).contains(&peak),
            "expected bounded concurrency in 2..=3, got peak={peak}"
        );
        assert!(
            state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .should_close
        );

        for (out_path, expected_rgba) in &expected_outputs {
            let bytes = fs::read(out_path).expect("read exported png");
            let decoded = image::load_from_memory(&bytes)
                .expect("decode exported png")
                .to_rgba8();
            assert_eq!(decoded.dimensions(), (w, h));
            assert_eq!(decoded.as_raw().as_slice(), expected_rgba.as_slice());
        }

        // 确认 spool 目录内全部 .job.json / .rgba / .thumb.png 均已清理干净
        let leftovers: Vec<PathBuf> = fs::read_dir(&spool_dir)
            .expect("read spool dir")
            .flatten()
            .map(|e| e.path())
            .collect();
        assert!(
            leftovers.is_empty(),
            "expected empty spool dir, found leftovers: {leftovers:?}"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn localized_hud_strings_have_zero_cjk_in_english() {
        let samples = [
            localized_clipboard_title(Locale::En).to_string(),
            localized_subtitle(Locale::En, OutputFormat::Avif, LosslessLevel::Max),
            localized_subtitle(Locale::En, OutputFormat::Png, LosslessLevel::Balanced),
            localized_subtitle(Locale::En, OutputFormat::Webp, LosslessLevel::Off),
            localized_queued_status(Locale::En).to_string(),
            localized_error_status(Locale::En).to_string(),
            format_queued_more_label(Locale::En, 4),
            localized_done_detail(
                Locale::En,
                false,
                &ExecutedExportInfo {
                    output_path: None,
                    encoded_bytes: 65_536,
                    saved_pct: Some(44),
                },
            ),
        ];
        for s in samples {
            assert!(
                !s.chars().any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c)),
                "unexpected CJK in English HUD string: {s}"
            );
        }
    }

    #[test]
    fn safe_spool_artifact_path_rejects_traversal_wrong_dir_and_symlinks() {
        let base = env::temp_dir().join(format!(
            "snap-spool-safe-test-{}-{}",
            std::process::id(),
            now_millis()
        ));
        let spool = base.join("spool");
        let outside = base.join("outside");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&spool).expect("create spool");
        fs::create_dir_all(&outside).expect("create outside");

        let ok_rgba = spool.join("job1.rgba");
        let ok_thumb = spool.join("job1.thumb.png");
        let secret = outside.join("secret.rgba");
        fs::write(&ok_rgba, b"rgba").expect("write ok_rgba");
        fs::write(&ok_thumb, b"png").expect("write ok_thumb");
        fs::write(&secret, b"secret").expect("write secret");

        assert!(safe_spool_artifact_path(&spool, &ok_rgba, ".rgba").is_ok());
        assert!(safe_spool_artifact_path(&spool, &ok_thumb, ".thumb.png").is_ok());
        // Wrong suffix rejected
        assert!(safe_spool_artifact_path(&spool, &ok_rgba, ".thumb.png").is_err());
        // Outside directory & `../` traversal rejected
        assert!(safe_spool_artifact_path(&spool, &secret, ".rgba").is_err());
        let traversal = spool.join("..").join("outside").join("secret.rgba");
        assert!(safe_spool_artifact_path(&spool, &traversal, ".rgba").is_err());

        #[cfg(unix)]
        {
            let link_in_spool = spool.join("evil.rgba");
            std::os::unix::fs::symlink(&secret, &link_in_spool).expect("create symlink");
            assert!(safe_spool_artifact_path(&spool, &link_in_spool, ".rgba").is_err());

            let symlink_dir = base.join("spool-link");
            std::os::unix::fs::symlink(&outside, &symlink_dir).expect("create dir symlink");
            assert!(ensure_spool_dir(&symlink_dir).is_err());
        }

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn sweep_orphaned_spool_artifacts_cleans_unreferenced_files_and_preserves_active_jobs() {
        let base = env::temp_dir().join(format!(
            "snap-spool-sweep-test-{}-{}",
            std::process::id(),
            now_millis()
        ));
        let spool = base.join("spool");
        let _ = fs::remove_dir_all(&base);
        ensure_spool_dir(&spool).expect("ensure spool");

        // 1. Live queued job (has .job.json)
        let queued_job = spool.join("live-1.job.json");
        let queued_rgba = spool.join("live-1.rgba");
        let queued_thumb = spool.join("live-1.thumb.png");
        fs::write(&queued_job, b"{}").expect("write job");
        fs::write(&queued_rgba, b"rgba").expect("write rgba");
        fs::write(&queued_thumb, b"png").expect("write thumb");

        // 2. Actively lingering HUD job (no .job.json, listed in active_job_ids)
        let active_thumb = spool.join("lingering-2.thumb.png");
        fs::write(&active_thumb, b"png").expect("write active thumb");

        // 3. Orphaned artifacts from crashed worker
        let orphan_rgba = spool.join("crashed-3.rgba");
        let orphan_thumb = spool.join("crashed-3.thumb.png");
        let orphan_tmp = spool.join(".stale.999.1.tmp");
        let lock_file = spool.join("queue.lock");
        fs::write(&orphan_rgba, b"leak").expect("write orphan rgba");
        fs::write(&orphan_thumb, b"leak").expect("write orphan thumb");
        fs::write(&orphan_tmp, b"tmp").expect("write orphan tmp");
        fs::write(&lock_file, b"").expect("write lock");

        let mut active_ids = HashSet::new();
        active_ids.insert("lingering-2".to_string());
        sweep_orphaned_spool_artifacts(&spool, &active_ids, Duration::ZERO);

        assert!(!orphan_rgba.exists(), "orphan .rgba must be swept");
        assert!(!orphan_thumb.exists(), "orphan .thumb.png must be swept");
        assert!(!orphan_tmp.exists(), "orphan .tmp must be swept");
        assert!(queued_job.exists(), "live .job.json must remain");
        assert!(queued_rgba.exists(), "live .rgba must remain");
        assert!(queued_thumb.exists(), "live .thumb.png must remain");
        assert!(
            active_thumb.exists(),
            "active lingering .thumb.png must remain"
        );
        assert!(lock_file.exists(), "queue.lock must remain");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn read_regular_file_nofollow_enforces_size_cap() {
        let base = env::temp_dir().join(format!(
            "snap-spool-cap-test-{}-{}",
            std::process::id(),
            now_millis()
        ));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).expect("create temp dir");

        let exact = base.join("exact.bin");
        let oversize = base.join("oversize.bin");
        fs::write(&exact, vec![0xAB_u8; 64]).expect("write exact");
        fs::write(&oversize, vec![0xCD_u8; 65]).expect("write oversize");

        let ok = read_regular_file_nofollow(&exact, 64).expect("exact limit must succeed");
        assert_eq!(ok.len(), 64);

        let err = read_regular_file_nofollow(&oversize, 64)
            .expect_err("oversized spool file must be rejected");
        assert!(err.contains("exceeds maximum allowed size"));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn optional_thumb_path_degrades_on_missing_but_rejects_escape_and_symlinks() {
        let base = env::temp_dir().join(format!(
            "snap-spool-opt-thumb-test-{}-{}",
            std::process::id(),
            now_millis()
        ));
        let spool = base.join("spool");
        let out_dir = base.join("out");
        let outside = base.join("outside");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&spool).expect("create spool");
        fs::create_dir_all(&out_dir).expect("create out");
        fs::create_dir_all(&outside).expect("create outside");

        let missing_thumb = spool.join("absent.thumb.png");
        assert_eq!(
            safe_optional_spool_thumb_path(&spool, &missing_thumb)
                .expect("missing confined thumb must degrade to Ok(None)"),
            None
        );

        // Traversal, wrong dir, and wrong suffix must still error even if missing.
        assert!(
            safe_optional_spool_thumb_path(
                &spool,
                &spool.join("..").join("outside").join("x.thumb.png")
            )
            .is_err()
        );
        assert!(safe_optional_spool_thumb_path(&spool, &outside.join("x.thumb.png")).is_err());
        assert!(safe_optional_spool_thumb_path(&spool, &spool.join("bad.png")).is_err());

        #[cfg(unix)]
        {
            let target = outside.join("secret.thumb.png");
            fs::write(&target, b"secret").expect("write secret");
            let evil_link = spool.join("evil.thumb.png");
            std::os::unix::fs::symlink(&target, &evil_link).expect("create symlink");
            assert!(safe_optional_spool_thumb_path(&spool, &evil_link).is_err());
        }

        // End-to-end: deleting `.thumb.png` before coordinator pickup still exports cleanly.
        let (w, h) = (32_u32, 24_u32);
        let rgba = make_test_rgba(w, h, 9);
        let out_path = out_dir.join("no-thumb.png");
        let req = ExportJobRequest {
            width: w,
            height: h,
            rgba: rgba.clone(),
            scale_factor: 1.0,
            downscale_retina_2x: false,
            format: OutputFormat::Png,
            lossless_level: LosslessLevel::Balanced,
            explicit_optimize_action: false,
            save_to_disk: true,
            output_path: Some(out_path.clone()),
            copy_to_clipboard: false,
            save_capture_history: false,
            locale: Locale::En,
            lang_override: None,
        };
        let manifest = spool_job_into_dir(&spool, &req).expect("spool job");
        fs::remove_file(&manifest.thumb_path).expect("delete thumb before pickup");

        let exec_spool = spool.clone();
        let executor = Arc::new(move |m: &QueuedJobManifest, threads: usize| {
            execute_export_job(&exec_spool, m, threads)
        });
        let state = Arc::new(Mutex::new(QueueHudState::new(Locale::En)));
        run_queue_coordinator(
            spool.clone(),
            Arc::clone(&state),
            Arc::new(|| 1),
            executor,
            QueueTiming {
                poll_interval: Duration::from_millis(10),
                idle_grace: Duration::from_millis(30),
                done_linger: Duration::from_millis(15),
                error_linger: Duration::from_millis(15),
            },
        );
        let decoded = image::load_from_memory(&fs::read(&out_path).expect("read exported png"))
            .expect("decode png")
            .to_rgba8();
        assert_eq!(decoded.as_raw().as_slice(), rgba.as_slice());

        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(unix)]
    #[test]
    fn reap_detached_child_reaps_short_lived_process_without_zombie() {
        let child = std::process::Command::new("/bin/sh")
            .args(["-c", "exit 0"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn short-lived sh child");
        let pid = child.id() as libc::pid_t;
        reap_detached_child(child);

        // POSIX: `kill(pid, 0)` 对 `<defunct>` 僵尸仍返回 0, 仅当父进程 `wait` 彻底回收后才返回 -1 + `ESRCH`.
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut reaped = false;
        while Instant::now() < deadline {
            // SAFETY: signal 0 仅探测进程表项是否存在, 不投递信号.
            let rc = unsafe { libc::kill(pid, 0) };
            if rc == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
                reaped = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            reaped,
            "detached child pid {pid} was not reaped cleanly within 2s"
        );
    }
}
