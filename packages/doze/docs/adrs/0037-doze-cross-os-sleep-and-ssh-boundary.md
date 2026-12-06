# ADR 0037: `doze` 与 `wake` 正交拆分、Windows P/Invoke 脱离休眠与免配置 SSH 边界

- **状态**: 已采纳
- **日期**: 2026-12-06
- **所属包**: [`@iyowei/doze`](../../README.md) (仓库索引: [docs/adrs/README.md](../../../../docs/adrs/README.md))

## 背景

在跨平台远程主机运维中, 已有 `@iyowei/wake` 专注局域网 Wake-on-LAN 与 SSH 中继开机, 但日常同样需要让远程 Windows 工作站 (以及 Linux / macOS 主机) 安全进入睡眠。早期评估过将 `wake` 扩写成大一统主机遥控器, 但同时面对三类问题:

1. **职责边界与破坏成本**: `@iyowei/wake` 已公开发布且边界极简稳定, 强行混入远程关机/休眠/模式控制会扩大命令面并打破单点清晰性;
2. **Windows OpenSSH 远程休眠深坑**: 常见 `rundll32 powrprof.dll,SetSuspendState 0,1,0` 无法传递 Win32 `BOOLEAN`, 开启休眠文件时会误入 S4 深度休眠导致 WoL 失效; `powrprof.dll` 的 1 字节 `BOOLEAN` 若按 C# 默认 4 字节 `bool` 封送易受 64 位寄存器高位脏位误判; 远端默认 Shell 可能是 `cmd.exe`/`powershell.exe`/`pwsh`/Git Bash; 简体中文 Windows PowerShell 5.1 默认输出 CP936/GBK 会破坏 UTF-8 JSON, 且在无 PTY 管道 (`ssh -T`) 下赋值 `[Console]::OutputEncoding` 会触发 `SetConsoleOutputCP` 抛出 `ERROR_INVALID_HANDLE`; Session 0 下 `SeShutdownPrivilege` 默认未启用; Win32-OpenSSH 的 `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE` 会随父进程退出误杀普通 `Start-Process` 子进程, 而同步休眠则会立即切断 TCP 令本机 SSH 挂死后报退出码 `255`;
3. **配置重复维护负担**: 与 `wake` 必须保存网卡 MAC 与广播网段不同, SSH 休眠天然可直接复用用户既有的 `~/.ssh/config` 主机别名。

## 决策

1. **保持 `wake` 纯净, 新增正交对偶双包 `@iyowei/doze` + `@iyowei/doze-cli`**:
   - 两套工具各自单点锋利 (`wake` 管唤醒, `doze` 管休眠), 日后若有综合遥控器场景可直接组合两个可编程 API 包。
2. **免配置优先 + 可选 `config.json`**:
   - 传入的目标先查可选 `config.json` 别名表, 未命中或配置不存在时直接视作 SSH 目标 (`~/.ssh/config` 别名或 `user@host`), 通过本地离线 `ssh -G` 推导探测端点并识别 `ProxyJump` / `ProxyCommand`, 全部远端 SSH 调用锁定 `BatchMode=yes`、`ControlMaster=no` 与 `ControlPath=none`。
3. **Windows 一等公民脱离休眠载荷与三端统一只读唤醒锁诊断**:
   - Windows 统一采用 `powershell.exe -NoProfile -NonInteractive -EncodedCommand <UTF-16LE Base64>` 调用紧凑 C# P/Invoke (`Pack=4`, `AdjustTokenPrivileges` 启用 `SeShutdownPrivilege`, 1 字节 `byte` 封送 `PowrProf.dll::SetSuspendState(0|1, 0, 0)`), 前台先验特权与 S4 开关, 单引号拼接子脚本防 `$` 展开, 优先经 WMI/CIM `Win32_Process::Create` 脱离 Win32-OpenSSH Job Object 延迟触发 (不可用时回退 `Start-Process`), 并通过 `[Console]::OpenStandardOutput()` 直接吐出无 BOM UTF-8 `DOZE_JSON:` 回执, 命令总长严格控制在 `cmd.exe` 8,191 字符上限之下;
   - Linux (`systemctl` / `loginctl`) 前台校验 root / 最小权限 `sudo -n -l` / `busctl` logind 权限 (区分 `na` 硬件不支持与 `no`/`challenge` 权限受阻), macOS (`pmset sleepnow`) 同步校验 `/usr/bin/pmset` 并显式拒绝 `--hibernate`, 均使用零单引号/零反斜杠/零感叹号的 `sh -c '...'` 脱离触发载荷;
   - `doze doctor` 物理剥离 `SetSuspendState`, 严格只读排查本机 `ssh`、连通性、休眠特权及三端唤醒锁 (`powercfg /requests` 兼容中英 Windows 含简中 `执行:` 与 `无。`、`systemd-inhibit` 仅筛 `block` 项、`pmset -g assertions`)。

## 后果

- **正面**: `doze win` 零配置即用且可靠进入 S3 / Modern Standby 保留 WoL 能力, SSH 干净退 `0` 并由本机轮询确认下线, 睡不下去时一条 `doze doctor win` 即可定位权限或唤醒锁。
- **代价**: 依赖目标主机开启免密 SSH (`BatchMode=yes`), Windows 侧需要系统内置桌面版 PowerShell 5.1 (`powershell.exe`) 与账户休眠特权; 深度诊断 `powercfg /requests` 在非管理员账户下降级为跳过并提示。
