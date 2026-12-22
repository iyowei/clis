#[cfg(any(target_os = "macos", all(test, unix)))]
use std::path::PathBuf;
#[cfg(any(target_os = "macos", all(test, unix)))]
use std::sync::Arc;
#[cfg(any(target_os = "macos", all(test, unix)))]
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

/// 客户端通过 Unix Socket 发送给热待机服务端 (`snap _warm`) 的截图唤醒请求.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct WarmTriggerRequest {
    pub preset: Option<String>,
    pub plugins: Option<String>,
    pub no_plugins: bool,
    pub quick: bool,
    pub locale: Option<String>,
    pub output: Option<String>,
    pub format: Option<String>,
    pub copy: bool,
    pub save: bool,
    pub tcc_host_app: Option<String>,
    pub tcc_host_path: Option<String>,
    pub exe_mtime_ns: u128,
    pub exe_len: u64,
    pub shutdown: bool,
}

impl WarmTriggerRequest {
    /// 构造一个优雅关闭热待机服务的控制请求.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    #[must_use]
    pub fn shutdown_request() -> Self {
        let (exe_mtime_ns, exe_len) = current_exe_fingerprint();
        Self {
            preset: None,
            plugins: None,
            no_plugins: false,
            quick: false,
            locale: None,
            output: None,
            format: None,
            copy: false,
            save: false,
            tcc_host_app: None,
            tcc_host_path: None,
            exe_mtime_ns,
            exe_len,
            shutdown: true,
        }
    }
}

/// 客户端尝试走热待机极速通道的结果.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WarmTriggerResult {
    Dispatched,
    /// 热待机进程当前正处于活跃截图状态, 忽略本次重复触发 (绝不降级冷启动或打断当前截图).
    AlreadyActive,
    FallbackCold,
}

/// 热待机服务端事件循环接收到的控制指令.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
#[derive(Debug, Clone)]
pub enum WarmServerCommand {
    Trigger(Box<WarmTriggerRequest>),
    Shutdown,
}

/// 获取当前可执行文件的 `(mtime_ns, file_len)` 指纹, 用于自动识别二进制更新并淘汰旧热待机进程.
#[must_use]
pub fn current_exe_fingerprint() -> (u128, u64) {
    let Ok(exe) = std::env::current_exe() else {
        return (0, 0);
    };
    let resolved = std::fs::canonicalize(&exe).unwrap_or(exe);
    let Ok(meta) = std::fs::metadata(&resolved) else {
        return (0, 0);
    };
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    (mtime_ns, meta.len())
}

#[cfg(target_os = "macos")]
fn verified_warm_runtime_dir() -> PathBuf {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    // SAFETY: POSIX `geteuid()` 为纯只读系统调用.
    let uid = unsafe { libc::geteuid() };
    let dir = std::env::temp_dir().join(format!("snap-runtime-{uid}"));
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true).mode(0o700);
    let _ = b.create(&dir);
    if let Ok(meta) = std::fs::symlink_metadata(&dir)
        && !meta.file_type().is_symlink()
        && meta.is_dir()
        && meta.uid() == uid
    {
        let _ = std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700));
        return dir;
    }
    std::env::temp_dir()
}

#[cfg(target_os = "macos")]
fn warm_socket_path() -> PathBuf {
    verified_warm_runtime_dir().join("warm.sock")
}

#[cfg(target_os = "macos")]
fn warm_lock_path() -> PathBuf {
    verified_warm_runtime_dir().join("warm.lock")
}

#[cfg(any(target_os = "macos", all(test, unix)))]
const MAX_WARM_REQ_BYTES: usize = 16 * 1024;
#[cfg(any(target_os = "macos", all(test, unix)))]
const MAX_WARM_ACK_BYTES: usize = 1024;

#[cfg(any(target_os = "macos", all(test, unix)))]
fn read_bounded_line(stream: &std::os::unix::net::UnixStream, max_bytes: usize) -> Option<String> {
    use std::io::{BufRead, BufReader, Read};

    let mut line = String::new();
    let mut reader = BufReader::new(stream.take((max_bytes as u64).saturating_add(1)));
    let n = reader.read_line(&mut line).ok()?;
    if n == 0 || n > max_bytes || !line.ends_with('\n') {
        return None;
    }
    Some(line)
}

#[cfg(any(target_os = "macos", all(test, unix)))]
fn verify_peer_same_uid(stream: &std::os::unix::net::UnixStream) -> bool {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        let mut peer_uid: libc::uid_t = u32::MAX;
        let mut peer_gid: libc::gid_t = u32::MAX;
        // SAFETY: `stream.as_raw_fd()` 为有效 Unix 域套接字描述符, `getpeereid` 仅写入栈上 `uid_t`/`gid_t`.
        let rc =
            unsafe { libc::getpeereid(stream.as_raw_fd(), &raw mut peer_uid, &raw mut peer_gid) };
        let my_uid = unsafe { libc::geteuid() };
        rc == 0 && peer_uid == my_uid
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = stream;
        true
    }
}

#[cfg(any(target_os = "macos", all(test, unix)))]
fn open_warm_lock_file(path: &std::path::Path) -> Result<std::fs::File, String> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};

    let file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)
        .map_err(|e| format!("failed to open warm lock {}: {e}", path.display()))?;
    let meta = file
        .metadata()
        .map_err(|e| format!("failed to stat warm lock {}: {e}", path.display()))?;
    // SAFETY: POSIX `geteuid()` 为纯只读系统调用.
    let my_uid = unsafe { libc::geteuid() };
    if !meta.is_file() || meta.uid() != my_uid {
        return Err(format!("refusing untrusted warm lock {}", path.display()));
    }
    let _ = file.set_permissions(std::fs::Permissions::from_mode(0o600));
    Ok(file)
}

#[cfg(any(target_os = "macos", all(test, unix)))]
fn try_trigger_warm_standby_at(
    sock_path: &std::path::Path,
    req: &WarmTriggerRequest,
) -> WarmTriggerResult {
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    let Ok(mut stream) = UnixStream::connect(sock_path) else {
        return WarmTriggerResult::FallbackCold;
    };
    // 双向对端 UID 鉴权: 防止同机其他用户在共享临时目录抢注 Socket 窃取 CLI 参数或伪造应答
    if !verify_peer_same_uid(&stream) {
        return WarmTriggerResult::FallbackCold;
    }
    let _ = stream.set_write_timeout(Some(Duration::from_millis(50)));
    let _ = stream.set_read_timeout(Some(Duration::from_millis(350)));

    let Ok(mut line) = serde_json::to_string(req) else {
        return WarmTriggerResult::FallbackCold;
    };
    line.push('\n');
    if stream.write_all(line.as_bytes()).is_err() || stream.flush().is_err() {
        return WarmTriggerResult::FallbackCold;
    }

    let Some(ack) = read_bounded_line(&stream, MAX_WARM_ACK_BYTES) else {
        return WarmTriggerResult::FallbackCold;
    };
    match ack.trim() {
        "OK" => WarmTriggerResult::Dispatched,
        "BUSY" => WarmTriggerResult::AlreadyActive,
        _ => WarmTriggerResult::FallbackCold,
    }
}

/// 尝试将本次交互截图请求通过 Unix Socket 极速分派给热待机服务端 (`<= 30ms` 响应); 若无热待机进程或版本已变更则立即返回 `FallbackCold`.
#[must_use]
pub fn try_trigger_warm_standby(req: &WarmTriggerRequest) -> WarmTriggerResult {
    #[cfg(target_os = "macos")]
    {
        try_trigger_warm_standby_at(&warm_socket_path(), req)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = req;
        WarmTriggerResult::FallbackCold
    }
}

/// 通知当前运行中的热待机服务端优雅退出 (用于关闭设置项或清理残留进程).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn shutdown_warm_standby() {
    #[cfg(target_os = "macos")]
    {
        let req = WarmTriggerRequest::shutdown_request();
        let _ = try_trigger_warm_standby_at(&warm_socket_path(), &req);
    }
}

/// 若当前无热待机服务端运行, 在后台独立派生 `<current_exe> _warm` 进程 (仅 macOS 生效, 不阻塞调用方).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn spawn_warm_standby_detached() {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd;
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};

        let lock_path = warm_lock_path();
        if let Ok(probe_file) = open_warm_lock_file(&lock_path) {
            // SAFETY: `probe_file.as_raw_fd()` 为有效描述符, 非阻塞探针检测是否已有 `_warm` 持锁运行.
            let rc = unsafe { libc::flock(probe_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc != 0 {
                return;
            }
            drop(probe_file);
        }

        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let mut cmd = Command::new(exe);
        cmd.arg("_warm")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        crate::pal::forward_tcc_host_env(&mut cmd);
        // SAFETY: `pre_exec` 仅调用异步信号安全的 `setsid` 与 `close`, 彻底脱离 Karabiner 等快捷键宿主的会话与继承 FD.
        unsafe {
            cmd.pre_exec(|| {
                let _ = libc::setsid();
                for fd in 3..256 {
                    let _ = libc::close(fd);
                }
                Ok(())
            });
        }
        if let Ok(child) = cmd.spawn() {
            crate::export_queue::reap_detached_child(child);
        }
    }
}

#[cfg(any(target_os = "macos", all(test, unix)))]
fn start_warm_listener_at<F>(
    sock_path: PathBuf,
    lock_path: PathBuf,
    idle_timeout_secs: u64,
    expected_fingerprint: (u128, u64),
    session_active: Arc<AtomicBool>,
    on_event: F,
) -> Result<(), String>
where
    F: Fn(WarmServerCommand) + Send + 'static,
{
    use std::io::Write;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;
    use std::time::{Duration, Instant};

    let lock_file = open_warm_lock_file(&lock_path)?;
    // SAFETY: `lock_file.as_raw_fd()` 为有效文件描述符, 排他锁保证同用户仅存在单个热待机监听进程.
    let rc = unsafe { libc::flock(lock_file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc != 0 {
        return Err("warm standby server already running".to_string());
    }

    let _ = std::fs::remove_file(&sock_path);
    let listener = UnixListener::bind(&sock_path)
        .map_err(|e| format!("failed to bind warm socket {}: {e}", sock_path.display()))?;
    let _ = std::fs::set_permissions(&sock_path, std::fs::Permissions::from_mode(0o600));
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("failed to configure nonblocking warm socket: {e}"))?;

    let effective_idle_secs = std::env::var("SNAP_WARM_IDLE_SECS")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .unwrap_or(idle_timeout_secs);

    std::thread::Builder::new()
        .name("snap-warm-ipc".to_string())
        .spawn(move || {
            let _lock_guard = lock_file;
            let listen_fd = listener.as_raw_fd();
            let idle_limit =
                (effective_idle_secs > 0).then(|| Duration::from_secs(effective_idle_secs));
            let mut last_activity = Instant::now();

            loop {
                let mut pfd = libc::pollfd {
                    fd: listen_fd,
                    events: libc::POLLIN,
                    revents: 0,
                };
                // SAFETY: `pfd` 指向单个有效栈上 `pollfd`, 250ms 超时兼顾 0% 空闲 CPU 与空闲 TTL 回收.
                let poll_rc = unsafe { libc::poll(&raw mut pfd, 1, 250) };
                if poll_rc < 0 {
                    let err = std::io::Error::last_os_error();
                    if err.kind() == std::io::ErrorKind::Interrupted {
                        continue;
                    }
                    break;
                }

                if poll_rc == 0 {
                    if let Some(limit) = idle_limit
                        && last_activity.elapsed() >= limit
                    {
                        on_event(WarmServerCommand::Shutdown);
                        break;
                    }
                    continue;
                }

                loop {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            if !verify_peer_same_uid(&stream) {
                                continue;
                            }
                            let _ = stream.set_nonblocking(false);
                            let _ = stream.set_read_timeout(Some(Duration::from_millis(100)));
                            let _ = stream.set_write_timeout(Some(Duration::from_millis(50)));
                            let Some(line) = read_bounded_line(&stream, MAX_WARM_REQ_BYTES) else {
                                let _ = stream.write_all(b"ERR\n");
                                let _ = stream.flush();
                                continue;
                            };
                            let Ok(req) = serde_json::from_str::<WarmTriggerRequest>(line.trim())
                            else {
                                let _ = stream.write_all(b"ERR\n");
                                let _ = stream.flush();
                                continue;
                            };

                            if req.shutdown {
                                let _ = stream.write_all(b"OK\n");
                                let _ = stream.flush();
                                on_event(WarmServerCommand::Shutdown);
                                let _ = std::fs::remove_file(&sock_path);
                                return;
                            }

                            let fingerprint_mismatch = expected_fingerprint != (0, 0)
                                && (req.exe_mtime_ns, req.exe_len) != (0, 0)
                                && (req.exe_mtime_ns, req.exe_len) != expected_fingerprint;
                            if fingerprint_mismatch {
                                if session_active.load(Ordering::Acquire) {
                                    // 正在截图编辑中绝不因后台重编打断当前会话
                                    let _ = stream.write_all(b"BUSY\n");
                                    let _ = stream.flush();
                                    continue;
                                }
                                let _ = stream.write_all(b"STALE\n");
                                let _ = stream.flush();
                                on_event(WarmServerCommand::Shutdown);
                                let _ = std::fs::remove_file(&sock_path);
                                return;
                            }

                            if session_active.load(Ordering::Acquire) {
                                let _ = stream.write_all(b"BUSY\n");
                                let _ = stream.flush();
                                continue;
                            }

                            let _ = stream.write_all(b"OK\n");
                            let _ = stream.flush();
                            last_activity = Instant::now();
                            on_event(WarmServerCommand::Trigger(Box::new(req)));
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                        Err(_) => break,
                    }
                }
            }

            let _ = std::fs::remove_file(&sock_path);
        })
        .map_err(|e| format!("failed to spawn warm ipc thread: {e}"))?;

    Ok(())
}

/// 启动热待机 Unix Socket 监听线程 (0% 空闲 CPU, 超过空闲 TTL 或检测到二进制指纹变更时自动退出).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn start_warm_listener<F>(
    idle_timeout_secs: u64,
    #[cfg(target_os = "macos")] session_active: Arc<AtomicBool>,
    on_event: F,
) -> Result<(), String>
where
    F: Fn(WarmServerCommand) + Send + 'static,
{
    #[cfg(target_os = "macos")]
    {
        start_warm_listener_at(
            warm_socket_path(),
            warm_lock_path(),
            idle_timeout_secs,
            current_exe_fingerprint(),
            session_active,
            on_event,
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (idle_timeout_secs, on_event);
        Err("warm standby is only supported on macOS".to_string())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    fn unique_test_paths(tag: &str) -> (PathBuf, PathBuf) {
        let base = std::env::temp_dir().join(format!(
            "snap-warm-test-{tag}-{}-{}",
            std::process::id(),
            crate::overlay::short_id()
        ));
        (base.with_extension("sock"), base.with_extension("lock"))
    }

    #[test]
    fn warm_listener_roundtrip_trigger_and_shutdown() {
        let (sock, lock) = unique_test_paths("roundtrip");
        let (tx, rx) = mpsc::channel();
        let fp = (123_456_789_u128, 4096_u64);

        let active = Arc::new(AtomicBool::new(false));
        start_warm_listener_at(
            sock.clone(),
            lock.clone(),
            60,
            fp,
            active.clone(),
            move |cmd| {
                let _ = tx.send(cmd);
            },
        )
        .expect("start listener");

        let req = WarmTriggerRequest {
            preset: Some("minimal".to_string()),
            plugins: None,
            no_plugins: false,
            quick: false,
            locale: Some("zh-CN".to_string()),
            output: None,
            format: None,
            copy: false,
            save: false,
            tcc_host_app: Some("Ghostty.app".to_string()),
            tcc_host_path: Some("/Applications/Ghostty.app".to_string()),
            exe_mtime_ns: fp.0,
            exe_len: fp.1,
            shutdown: false,
        };
        assert_eq!(
            try_trigger_warm_standby_at(&sock, &req),
            WarmTriggerResult::Dispatched
        );

        let received = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("receive trigger");
        match received {
            WarmServerCommand::Trigger(got) => assert_eq!(*got, req),
            WarmServerCommand::Shutdown => panic!("expected Trigger, got Shutdown"),
        }

        // 模拟正处于活跃截图态: 重复触发应回复 BUSY -> AlreadyActive 且不向主循环投递新 Trigger
        active.store(true, Ordering::Release);
        assert_eq!(
            try_trigger_warm_standby_at(&sock, &req),
            WarmTriggerResult::AlreadyActive
        );
        assert!(rx.recv_timeout(Duration::from_millis(80)).is_err());
        active.store(false, Ordering::Release);

        let mut stop_req = WarmTriggerRequest::shutdown_request();
        stop_req.exe_mtime_ns = fp.0;
        stop_req.exe_len = fp.1;
        assert_eq!(
            try_trigger_warm_standby_at(&sock, &stop_req),
            WarmTriggerResult::Dispatched
        );
        let stop_ev = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("receive shutdown");
        assert!(matches!(stop_ev, WarmServerCommand::Shutdown));

        let _ = std::fs::remove_file(&sock);
        let _ = std::fs::remove_file(&lock);
    }

    #[test]
    fn warm_listener_rejects_stale_binary_fingerprint_and_shuts_down() {
        let (sock, lock) = unique_test_paths("stale");
        let (tx, rx) = mpsc::channel();

        start_warm_listener_at(
            sock.clone(),
            lock.clone(),
            60,
            (111, 222),
            Arc::new(AtomicBool::new(false)),
            move |cmd| {
                let _ = tx.send(cmd);
            },
        )
        .expect("start listener");

        let stale_req = WarmTriggerRequest {
            preset: Some("mosaic".to_string()),
            plugins: None,
            no_plugins: false,
            quick: false,
            locale: None,
            output: None,
            format: None,
            copy: false,
            save: false,
            tcc_host_app: None,
            tcc_host_path: None,
            exe_mtime_ns: 999,
            exe_len: 888,
            shutdown: false,
        };
        assert_eq!(
            try_trigger_warm_standby_at(&sock, &stale_req),
            WarmTriggerResult::FallbackCold
        );

        let ev = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("stale server must shut down");
        assert!(matches!(ev, WarmServerCommand::Shutdown));

        let _ = std::fs::remove_file(&sock);
        let _ = std::fs::remove_file(&lock);
    }

    #[test]
    fn warm_listener_expires_cleanly_after_idle_ttl() {
        let (sock, lock) = unique_test_paths("idle");
        let (tx, rx) = mpsc::channel();

        start_warm_listener_at(
            sock.clone(),
            lock.clone(),
            1,
            (1, 1),
            Arc::new(AtomicBool::new(false)),
            move |cmd| {
                let _ = tx.send(cmd);
            },
        )
        .expect("start listener with 1s ttl");

        let ev = rx
            .recv_timeout(Duration::from_secs(3))
            .expect("idle ttl should trigger shutdown");
        assert!(matches!(ev, WarmServerCommand::Shutdown));

        let _ = std::fs::remove_file(&sock);
        let _ = std::fs::remove_file(&lock);
    }

    #[test]
    fn warm_listener_enforces_0600_permissions_and_rejects_oversized_unterminated_lines() {
        use std::io::Write;
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::net::UnixStream;

        let (sock, lock) = unique_test_paths("hardened");
        let (tx, rx) = mpsc::channel();
        let fp = (42_u128, 8192_u64);

        start_warm_listener_at(
            sock.clone(),
            lock.clone(),
            60,
            fp,
            Arc::new(AtomicBool::new(false)),
            move |cmd| {
                let _ = tx.send(cmd);
            },
        )
        .expect("start listener");

        let sock_mode = std::fs::metadata(&sock)
            .expect("sock meta")
            .permissions()
            .mode()
            & 0o777;
        let lock_mode = std::fs::metadata(&lock)
            .expect("lock meta")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(sock_mode, 0o600);
        assert_eq!(lock_mode, 0o600);

        // Send a 32 KiB payload with NO newline -> bounded reader rejects cleanly without OOM or crash
        let mut evil = UnixStream::connect(&sock).expect("connect evil client");
        let _ = evil.set_read_timeout(Some(Duration::from_millis(300)));
        let blob = vec![b'A'; MAX_WARM_REQ_BYTES * 2];
        let _ = evil.write_all(&blob);
        let _ = evil.flush();
        let ack = read_bounded_line(&evil, MAX_WARM_ACK_BYTES);
        assert_eq!(ack.as_deref().map(str::trim), Some("ERR"));
        drop(evil);

        // Listener remains healthy and processes a subsequent valid shutdown request
        let mut stop_req = WarmTriggerRequest::shutdown_request();
        stop_req.exe_mtime_ns = fp.0;
        stop_req.exe_len = fp.1;
        assert_eq!(
            try_trigger_warm_standby_at(&sock, &stop_req),
            WarmTriggerResult::Dispatched
        );
        let ev = rx
            .recv_timeout(Duration::from_secs(2))
            .expect("listener stayed alive after oversized payload");
        assert!(matches!(ev, WarmServerCommand::Shutdown));

        let _ = std::fs::remove_file(&sock);
        let _ = std::fs::remove_file(&lock);
    }
}
