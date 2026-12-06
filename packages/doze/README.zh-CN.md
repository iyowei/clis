# @iyowei/doze

> 零依赖、双运行时的跨平台 SSH 远程休眠与睡眠锁诊断可编程 API (Windows / Linux / macOS)。

[English](https://github.com/iyowei/clis/blob/main/packages/doze/README.md) · [CLI (`@iyowei/doze-cli`)](https://github.com/iyowei/clis/tree/main/packages/doze-cli) · [API 设计文档](https://github.com/iyowei/clis/blob/main/packages/doze/docs/designs/doze-api.md)

> **发布状态**: 当前版本 `0.1.0` (`package.json` 暂标 `private: true` 待首发, 尚未公开发布至 npm), 请通过克隆仓库或工作区依赖使用。

## 核心能力

- **免配置优先**: 直接传入 `~/.ssh/config` 主机别名 (如 `win`) 或 `user@host` 即可休眠, 也可按需使用可选配置 `~/.config/doze/config.json` (`%APPDATA%\doze\config.json`) 保存默认主机与偏好。
- **Windows 睡眠与深度休眠专项避坑**: 经 `powershell.exe -NoProfile -NonInteractive -EncodedCommand` 以 1 字节 `byte` 精确 P/Invoke `PowrProf.dll::SetSuspendState(0, 0, 0)` 并主动启用 `SeShutdownPrivilege`, 避免 `rundll32` 误入 S4 深度休眠并保留 WoL 唤醒事件; 显式传 `hibernate: true` 时校验 `IsPwrHibernateAllowed()` 并进入 S4 深度休眠。
- **跨 OS 自动识别**: 支持 `windows`、`linux` (`systemctl` / `loginctl`, 兼容 root、最小权限 `sudo -n -l` 与 logind/Polkit 权限校验) 与 `macos` (`pmset sleepnow`, 显式拒绝 `hibernate: true`), 可通过 `os` 字段自动探测或显式指定。
- **脱离延迟防断链 + 下线确认**: 前台同步校验各平台前提条件 (Windows 查 `SeShutdownPrivilege` 与 S4 开关、Linux 查命令与休眠权限、macOS 查 `/usr/bin/pmset`), 再脱离 SSH 进程树延迟触发 (`delayMs` 默认 `1_500` ms) 让 SSH 正常返回, 随后轮询 TCP (或 `ProxyJump` / `ProxyCommand` 下改用 SSH) 确认主机真正离线。
- **严格只读睡眠锁诊断**: `diagnoseDoze()` 排查本机 `ssh`、免密连通性、休眠权限与活跃唤醒锁 (`powercfg /requests`、`systemd-inhibit` `block` 项、`pmset -g assertions`), 绝不触发休眠。
- **双运行时零依赖**: 原生兼容 Bun 与 Node.js (`>= 22.18.0`), 内置中英双语文案 (`'zh' | 'en'`) 与 `AbortSignal` 取消支持。

## 可编程调用

```ts
import { diagnoseDoze, dozeTarget } from '@iyowei/doze';

const report = await dozeTarget({
  target: 'win',
  os: 'auto',
  wait: true,
  locale: 'zh',
});

console.log(report.status, report.os, report.elapsedMs);

const diag = await diagnoseDoze({ target: 'win', locale: 'zh' });
console.log(diag.canSleep, diag.blockers);
```

## License

MIT © iTonyYo
