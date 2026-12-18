use std::env;
use std::fs::{File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::time::{Duration, Instant};

/// 单实例交互锁 (防止连按快捷键时叠出多套全屏遮罩窗口, 支持抢占式切换预设并安全清理旧叠加层).
#[derive(Debug)]
pub struct SingleInstanceLock {
    _file: File,
    #[cfg(not(unix))]
    _path: PathBuf,
}

fn write_lock_pid(file: &mut File) {
    let _ = file.set_len(0);
    let _ = file.seek(SeekFrom::Start(0));
    let _ = writeln!(file, "{}", std::process::id());
    let _ = file.flush();
}

#[cfg(unix)]
fn read_lock_pid_u32(path: &Path) -> Option<u32> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|s| s.trim().parse::<u32>().ok())
}

#[cfg(unix)]
fn is_replaceable_snap_pid(pid: u32) -> bool {
    if pid <= 1 || pid == std::process::id() {
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        crate::pal::macos::is_snap_process(pid)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let proc_exe = format!("/proc/{pid}/exe");
        let Ok(target_path) = std::fs::read_link(proc_exe) else {
            return false;
        };
        let Some(target_name) = target_path.file_name().and_then(|s| s.to_str()) else {
            return false;
        };
        if target_name == "snap" {
            return true;
        }
        env::current_exe()
            .ok()
            .and_then(|p| p.file_name().and_then(|s| s.to_str()).map(str::to_string))
            .is_some_and(|cur| cur == target_name)
    }
}

fn lock_path_for_uid(base: &str) -> PathBuf {
    #[cfg(unix)]
    {
        // SAFETY: POSIX `geteuid()` 无副作用.
        let uid = unsafe { libc::geteuid() };
        env::temp_dir().join(format!("{base}-{uid}.lock"))
    }
    #[cfg(not(unix))]
    {
        env::temp_dir().join(format!("{base}.lock"))
    }
}

fn open_private_lock(path: &Path) -> Result<File, String> {
    let mut opts = OpenOptions::new();
    opts.create(true).read(true).write(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    opts.open(path)
        .map_err(|e| format!("failed to open lock file {}: {e}", path.display()))
}

impl SingleInstanceLock {
    /// 获取交互单实例锁; 若已有旧 `snap` 叠加层持有锁, 核验其确为 `snap` 进程后发送 `SIGTERM` 优雅取代, 避免快捷键被静默吞掉.
    pub fn try_acquire_or_replace() -> Result<Option<Self>, String> {
        let lock_path = lock_path_for_uid("snap-interactive");
        Self::try_acquire_or_replace_at(&lock_path)
    }

    pub fn try_acquire_or_replace_at(lock_path: &Path) -> Result<Option<Self>, String> {
        let mut file = open_private_lock(lock_path)?;

        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;

            let self_pid = std::process::id();
            let mut signaled_pid: Option<u32> = None;
            let deadline = Instant::now() + Duration::from_millis(200);

            loop {
                // SAFETY: `file.as_raw_fd()` 是一个有效的已打开文件描述符, `flock` 为纯 POSIX 非阻塞排他锁探针.
                let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
                if rc == 0 {
                    write_lock_pid(&mut file);
                    return Ok(Some(Self { _file: file }));
                }
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() != Some(libc::EWOULDBLOCK) {
                    return Err(format!("flock failed: {err}"));
                }
                if Instant::now() >= deadline {
                    return Ok(None);
                }

                if let Some(holder_pid) = read_lock_pid_u32(lock_path) {
                    if holder_pid <= 1 || holder_pid == self_pid {
                        return Ok(None);
                    }
                    if signaled_pid != Some(holder_pid) {
                        if !is_replaceable_snap_pid(holder_pid) {
                            return Ok(None);
                        }
                        let Ok(pid_i32) = i32::try_from(holder_pid) else {
                            return Ok(None);
                        };
                        // SAFETY: 已核验 `holder_pid > 1 && holder_pid != self_pid` 且确认为 snap 进程, 发送 `SIGTERM` 触发优雅退出.
                        unsafe {
                            libc::kill(pid_i32, libc::SIGTERM);
                        }
                        signaled_pid = Some(holder_pid);
                    }
                }

                std::thread::sleep(Duration::from_millis(5));
            }
        }

        #[cfg(not(unix))]
        {
            write_lock_pid(&mut file);
            Ok(Some(Self {
                _file: file,
                _path: lock_path.to_path_buf(),
            }))
        }
    }
}

/// 偏好设置单实例锁 (防止重复打开多个设置窗口; 重复触发时直接读取宿主 PID 并前置唤醒).
#[derive(Debug)]
pub struct SettingsInstanceLock {
    _file: File,
    #[cfg(not(unix))]
    _path: PathBuf,
}

#[derive(Debug)]
pub enum SettingsLockOutcome {
    Acquired(SettingsInstanceLock),
    #[cfg_attr(not(unix), allow(dead_code))]
    AlreadyRunning(Option<i32>),
}

impl SettingsInstanceLock {
    pub fn try_acquire() -> Result<SettingsLockOutcome, String> {
        let lock_path = lock_path_for_uid("snap-settings");
        Self::try_acquire_at(&lock_path)
    }

    pub fn try_acquire_at(lock_path: &Path) -> Result<SettingsLockOutcome, String> {
        let mut file = open_private_lock(lock_path)?;

        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            // SAFETY: `file.as_raw_fd()` 为已打开的有效描述符, 非阻塞排他锁用于单实例检测.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
            if rc != 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::EWOULDBLOCK) {
                    let pid = std::fs::read_to_string(lock_path)
                        .ok()
                        .and_then(|s| s.trim().parse::<i32>().ok())
                        .filter(|&p| p > 1);
                    return Ok(SettingsLockOutcome::AlreadyRunning(pid));
                }
                return Err(format!("settings flock failed: {err}"));
            }
        }

        write_lock_pid(&mut file);

        Ok(SettingsLockOutcome::Acquired(Self {
            _file: file,
            #[cfg(not(unix))]
            _path: lock_path.to_path_buf(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn settings_instance_lock_enforces_single_owner_and_stores_pid() {
        let path = env::temp_dir().join(format!("snap-settings-test-{}.lock", std::process::id()));
        let _ = fs::remove_file(&path);

        let first = SettingsInstanceLock::try_acquire_at(&path).expect("acquire first");
        let SettingsLockOutcome::Acquired(guard) = first else {
            panic!("expected first lock acquisition to succeed");
        };

        let recorded = fs::read_to_string(&path).expect("read settings lock pid");
        assert_eq!(recorded.trim(), std::process::id().to_string());

        #[cfg(unix)]
        {
            let second = SettingsInstanceLock::try_acquire_at(&path).expect("probe second");
            match second {
                SettingsLockOutcome::AlreadyRunning(Some(pid)) => {
                    assert_eq!(pid, std::process::id() as i32);
                }
                other => panic!("expected AlreadyRunning with PID, got {other:?}"),
            }
        }
        drop(guard);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn interactive_lock_writes_pid_and_never_kills_self_or_pid_one() {
        let path =
            env::temp_dir().join(format!("snap-interactive-test-{}.lock", std::process::id()));
        let _ = fs::remove_file(&path);

        let first = SingleInstanceLock::try_acquire_or_replace_at(&path)
            .expect("acquire interactive lock")
            .expect("first interactive lock should succeed");

        let recorded = fs::read_to_string(&path).expect("read recorded pid");
        assert_eq!(recorded.trim(), std::process::id().to_string());

        #[cfg(unix)]
        {
            assert!(!is_replaceable_snap_pid(0));
            assert!(!is_replaceable_snap_pid(1));
            assert!(!is_replaceable_snap_pid(std::process::id()));

            // Re-entrant acquire in the same process sees self PID and must return Ok(None) immediately without signaling self.
            let second = SingleInstanceLock::try_acquire_or_replace_at(&path)
                .expect("re-entrant interactive lock check");
            assert!(second.is_none());

            // Overwriting with PID 1 while still holding flock must also return Ok(None) without signaling PID 1.
            let _ = fs::write(&path, "1\n");
            let third =
                SingleInstanceLock::try_acquire_or_replace_at(&path).expect("pid-1 guard check");
            assert!(third.is_none());
        }

        drop(first);

        // Once dropped, a subsequent acquire succeeds cleanly and records the PID again.
        let fourth = SingleInstanceLock::try_acquire_or_replace_at(&path)
            .expect("re-acquire after drop")
            .expect("lock should be free after drop");
        drop(fourth);
        let _ = fs::remove_file(&path);
    }
}
