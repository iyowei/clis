# `@iyowei/doze` API 面与跨 OS 休眠传输设计

> 文档类型: 产品设计
> 所属主包: `@iyowei/doze` (见[主包文档入口](../README.md))

## 1. 设计目标

1. 在 Bun 与 Node.js (`>= 22.18.0`) 下提供零第三方运行时依赖的跨平台 SSH 远程休眠 API, 与 `@iyowei/wake` 构成正交对偶原语。
2. **免配置优先**: 直接接收 `~/.ssh/config` 主机别名或 `user@host`, 经离线 `ssh -G` 解析端点; 同时支持可选 `config.json` v1 持久化默认目标与每台主机偏好。
3. 解决 Windows OpenSSH 远程休眠常见故障: `rundll32` 误入 S4 深度休眠、Win32 1 字节 `BOOLEAN` P/Invoke 封送错位、默认 Shell 碎片化 (`cmd.exe`/`powershell.exe`/`pwsh`/Git Bash)、简中 Windows CP936/GBK 编码断层、Session 0 未启用 `SeShutdownPrivilege` 及同步休眠掐断 SSH 连接。
4. 全链路支持依赖注入 (`DozeDeps`: `network` / `ssh` / `clock`)、`AbortSignal` 即时取消与原生双语 (`'zh' | 'en'`)。

## 2. 配置契约 (`config.json` v1, 可选)

- 路径解析优先级: 显式 `configPath` > 环境变量 `DOZE_CONFIG` > POSIX `$XDG_CONFIG_HOME/doze/config.json` 或 `~/.config/doze/config.json` / Windows `%APPDATA%\doze\config.json` (回退 `%USERPROFILE%\AppData\Roaming\doze\config.json`)。
- 读写前校验原始未折叠祖先链无符号链接 (`collectRawPathChain`)、拒绝 Win32 盘符相对路径与设备命名空间前缀 (`\\.\` / `\\?\`), POSIX 落盘锁定 `0o600`。
- 顶层结构 (`DozeConfig`): `{ version: 1, defaultTarget?: string, targets: Record<string, DozeTargetConfig> }`。
- 目标条目 (`DozeTargetConfig`):
  - `ssh`: 必填安全 SSH 目标 (`~/.ssh/config` Host 或 `user@host`, 最长 255, 至多一个 `@`, 任意段不得以 `-` 开头, 禁止控制字符与 shell 元字符);
  - `os`: 可选 `'auto' | 'windows' | 'linux' | 'macos'` (缺省 `'auto'`, `validateOsPreference` 兼容 `win` / `win32` / `mac` / `darwin` / `osx`);
  - `host` / `port`: 可选显式下线确认探测端点 (`host` 最长 253, `port` `1..65535`, 覆盖 `ssh -G`);
  - `hibernate`: 可选默认进入深度休眠 S4 (缺省 `false`);
  - `delayMs`: 远端脱离触发延迟毫秒数 (`0..600_000`, 缺省 `DEFAULT_DELAY_MS = 1_500`);
  - `waitTimeoutMs` / `sshTimeoutMs`: 下线等待 (`1_000..300_000`, 缺省 `DEFAULT_WAIT_TIMEOUT_MS = 30_000`) 与单次 SSH 超时 (`2_000..60_000`, 缺省 `DEFAULT_SSH_TIMEOUT_MS = 10_000`);
  - `note`: 可选人工备注。

## 3. 公开 API、常量与类型

- **主流程与诊断**:
  - `dozeTarget(options?, deps?)`: 目标解析 -> `dryRun` 短路 / 在线预检 (非 `.local` 的 `ENOTFOUND`/`EAI_NONAME` 不误判为已离线, 转入 SSH 显式报错) -> OS 识别 -> 脱离延迟休眠下发 -> 下线确认轮询, 返回 `DozeReport` (`status`: `'already-offline' | 'dry-run' | 'dispatched' | 'asleep' | 'timeout'`)。
    - `DozeTargetOptions`: `target`、`os`、`host`、`port`、`hibernate`、`delayMs`、`wait` (默认 `true`)、`waitTimeoutMs`、`sshTimeoutMs`、`pollIntervalMs` (`100..60_000`, 默认 TCP `1_000` / SSH `2_500`)、`dryRun`、`force`、`locale`、`onProgress` (`DozeProgressEvent`)、`signal` (`AbortSignal`) 及 `DozePathContext` (`configPath`/`platform`/`homedir`/`env`)。
  - `diagnoseDoze(options?, deps?)`: 严格只读诊断配置、本机 `ssh`、端点解析、TCP 连通、免密 SSH、远端 OS/休眠特权及活跃睡眠阻塞项 (`powercfg /requests` / `systemd-inhibit` `block` / `pmset -g assertions`), 绝不触发休眠, 返回 `DozeDoctorReport`。
    - `DiagnoseDozeOptions`: 继承 `DozePathContext` (`configPath`/`platform`/`homedir`/`env`), 并接受 `target`、`os`、`host`、`port`、`sshTimeoutMs` (`2_000..60_000`, 默认取目标配置或 `DEFAULT_SSH_TIMEOUT_MS`)、`signal` (`AbortSignal`)、`locale`。
- **配置与默认常量**:
  - `DEFAULT_DELAY_MS` (`1_500`)、`DEFAULT_WAIT_TIMEOUT_MS` (`30_000`)、`DEFAULT_SSH_TIMEOUT_MS` (`10_000`);
  - `resolveDozeConfigPath` / `resolveDefaultDozeConfigPath` / `validateDozeConfig` / `resolveTargetFromConfig` / `loadDozeConfig` / `tryLoadDozeConfig` / `saveDozeConfig` / `upsertDozeTarget` / `removeDozeTarget`。
- **校验、网络与错误原语**:
  - `validateTargetName` (`/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,63}$/`) / `validateSafeSshTarget` / `validateSafeHost` / `validatePort` / `validateOsPreference` / `validateDelayMs`;
  - `probeTcpPort` / `sanitizeLine` / `DozeError` / `isDozeError` / `DozeLocale`;
  - **全部 18 个错误码 (`DozeErrorCode`)**: `CONFIG_ABSENT`、`CONFIG_READ_FAILED`、`CONFIG_INVALID`、`CONFIG_WRITE_FAILED`、`TARGET_NOT_FOUND`、`INVALID_TARGET`、`INVALID_SSH_TARGET`、`INVALID_HOST`、`INVALID_PORT`、`INVALID_OS`、`INVALID_DELAY`、`SSH_UNAVAILABLE`、`SSH_FAILED`、`OS_DETECT_FAILED`、`PERMISSION_DENIED`、`UNSUPPORTED_MODE`、`COMMAND_UNAVAILABLE`、`CANCELLED`;
  - **全部 3 个告警码 (`DozeWarning['code']`)**: `PROBE_HOST_UNRESOLVED`、`PROXY_JUMP_SSH_PROBE`、`BLOCKERS_UNAVAILABLE`。
- **其余公开类型**: `DozeOs`、`DozeOsPreference`、`DozeMode`、`DozeProbeMethod`、`DozeTargetConfig`、`DozeConfig`、`LoadedDozeConfig`、`DozePathContext`、`SshEndpointInfo`、`TcpProbeResult`、`SleepBlocker`、`DozeWarning`、`DozeProgressEvent`、`DozeTargetOptions`、`DiagnoseDozeOptions`、`DozeReport`、`RemoteDoctorInspectResult`、`DozeDoctorReport`、`DozeNetworkDeps`、`DozeSshDeps`、`DozeClockDeps`、`DozeDeps`。

## 4. 跨 OS 载荷与零 shell 注入边界 (内部模块 `payloads.ts` / `parsers.ts` / `doctor-parsers.ts` / `plan.ts` / `ssh.ts`)

内部传输与载荷构造模块严禁经 `index.ts` 公开暴露, 且其 `.d.ts` 在 `scripts/build.ts` 中被剔除:

1. **固定 `ssh` 绝对路径与无 shell 调用**: `resolveSshBinary()` 仅从系统标准路径或绝对 `PATH` 目录解析 `ssh`, 禁止裸名调用; 远端传输统一经 `execFile(sshBin, ['-T', '-n', '-o', 'BatchMode=yes', '-o', 'ClearAllForwardings=yes', '-o', 'ForwardAgent=no', '-o', 'ControlMaster=no', '-o', 'ControlPath=none', ..., '--', safeTarget, ...], { shell: false })` 启动, 防止现有 `ControlPersist` 复用通道绕过超时与非交互约束; 离线端点解析经 `execFile(sshBin, ['-G', '--', safeTarget], { shell: false })` 完成。
2. **Windows 专项载荷 (`-EncodedCommand`)**: 将紧凑 C# P/Invoke (`Pack=4` 对齐 `winnt.h` 与 ARM64, `Advapi32.dll` 启用 `SeShutdownPrivilege` + 1 字节 `byte` 封送 `PowrProf.dll::SetSuspendState(0|1, 0, 0)`) 编码为纯 ASCII UTF-16LE Base64 (整条命令行严格 `< 7_000` 字符, 远低于 `cmd.exe` 8,191 上限)。
   - 休眠载荷前台同步校验 `SeShutdownPrivilege` (并在 `mode === 'hibernate'` 时校验 `IsPwrHibernateAllowed()`; 默认 `sleep` 模式不硬拦截 `IsPwrSuspendAllowed()` 以兼容 Modern Standby S0ix 设备), 使用单引号拼接子脚本与整数 `0`/`1` 杜绝双引号 `$` 展开, 优先经 WMI/CIM `Win32_Process::Create` 在 `WmiPrvSE.exe` 侧脱离 Win32-OpenSSH Job Object 延迟触发 (不可用时回退隐藏窗口 `Start-Process`), 并通过 `[Console]::OpenStandardOutput()` 直接输出无 BOM UTF-8 `DOZE_JSON:{...}` 回执 (避免 Windows PowerShell 5.1 在无 PTY `ssh -T` 下赋值 `[Console]::OutputEncoding` 抛 `ERROR_INVALID_HANDLE`);
   - 只读 `doctor` 载荷物理剥离 `SetSuspendState`, 以原控制台 OEM 代码页采集 `powercfg.exe /requests` 解码中文/英文输出 (含简中 `执行:` 与 `无。`), 再经 `[Console]::OpenStandardOutput()` 输出无 BOM UTF-8 `DOZE_JSON:{...}`。
3. **Linux / macOS 载荷**: 仅由闭合枚举与有限数值延迟拼装 `sh -c '...'`, 脚本体内禁止单引号、反斜杠、感叹号与换行符, 兼容 `sh`/`bash`/`zsh`/`dash`/`fish`/`csh`。Linux 前台依次校验 `systemctl`/`loginctl` 存在性及 root、最小权限 `sudo -n -l <bin> <verb>` 或 `busctl` `org.freedesktop.login1` (`CanSuspend`/`CanHibernate`: `na` 报 `UNSUPPORTED_MODE`, `no`/`challenge` 报 `PERMISSION_DENIED`) 权限, 缺失权限立即返回而不假阳性发包; macOS 同步校验 `/usr/bin/pmset` 可执行性并显式拒绝 `hibernate: true` (`UNSUPPORTED_MODE`)。
4. **`ProxyJump` 感知下线确认与尾轮防误判**: 当 `ssh -G` 存在非 `none` 的 `proxyjump`/`proxycommand` 且未显式指定 `host` 时, 自动跳过不可直达的内网 TCP 预检, 改为按 `sshTimeoutMs` 预算执行保守间隔的 SSH 连通性下线探测并发出 `PROXY_JUMP_SSH_PROBE` 告警; 下线轮询尾轮若剩余等待预算被截断而探针超时, 一律诚实返回 `'timeout'` 而不误判为 `'asleep'`。
