# @iyowei/doze-cli

> 零依赖双运行时跨平台 SSH 远程休眠与睡眠锁诊断命令行工具 (Windows / Linux / macOS)。

[English](https://github.com/iyowei/clis/blob/main/packages/doze-cli/README.md) · [可编程 API (`@iyowei/doze`)](https://github.com/iyowei/clis/tree/main/packages/doze) · [CLI 命令面契约](https://github.com/iyowei/clis/blob/main/packages/doze-cli/docs/designs/cli-surface.md)

## 安装

> **发布状态**: 当前版本 `0.1.0` (`package.json` 暂标 `private: true` 待首发, 尚未公开发布至 npm), 现阶段请从仓库克隆本地构建运行:

```shell
# 克隆 iyowei/clis 后构建本地可执行入口
bun install
bun run build
./packages/doze-cli/bin/doze --help
```

## 快速上手

**免配置优先**: 直接复用 `~/.ssh/config` 里的主机别名或 `user@host` 即可使用:

```shell
# 让 Windows / Linux / macOS 主机进入睡眠并轮询确认下线
doze win

# 进入深度休眠 S4 (Windows / Linux; macOS 显式拒绝)
doze win --hibernate

# 远端延迟 5 秒脱离触发休眠
doze linux-box --delay 5

# 仅预览解析结果与计划指令, 绝不执行休眠
doze mac --dry-run

# 严格只读排查 SSH、休眠特权与活跃唤醒锁 (Windows powercfg /requests 等)
doze doctor win
```

## 可选配置 (`doze init` / `doze list`)

如需设定默认休眠目标或固定系统类型, 可按需保存到 `~/.config/doze/config.json` (Windows: `%APPDATA%\doze\config.json`):

```shell
doze init --name win --os windows --default
doze list
doze
```

## 为什么专门适配 Windows OpenSSH

- 经 `powershell.exe -NoProfile -NonInteractive -EncodedCommand` 以 1 字节 `byte` 精确 P/Invoke `PowrProf.dll::SetSuspendState(0, 0, 0)` (带 `--hibernate` 时传 `1`) 并主动启用 `SeShutdownPrivilege`, 避免 `rundll32` 误入 S4 深度休眠导致 WoL 失灵, 同时免疫 `cmd.exe` / `powershell.exe` / `pwsh` / Git Bash 默认 Shell 差异与简体中文 CP936/GBK 编码乱码;
- 先在前台校验权限, 再优先经 WMI/CIM `Win32_Process::Create` 脱离 Win32-OpenSSH Job Object (不可用时回退 `Start-Process`) 在后台等待 `--delay` 后触发休眠, 直接向 stdout 原始流写入无 BOM UTF-8 `DOZE_JSON` 回执, 让 SSH 干净以 `0` 退出而不挂死;
- 本机随后轮询确认主机真正下线 (若存在 `ProxyJump` 自动切为 SSH 下线探测), 若超时仍在线可通过 `doze doctor win` 一眼定位 `powercfg /requests` / `systemd-inhibit` / `pmset -g assertions` 唤醒锁。

## 子命令与选项

- `doze [<target>]`: 休眠指定 SSH 主机、`user@host` 或已保存别名 (省略时优先取 `defaultTarget` 或唯一已配置目标; 若主机名与子命令同名请用 `-- <target>` 消歧)。
- `doze doctor [<target>]`: 严格只读排查本机 `ssh`、连通性、休眠权限与活跃唤醒锁 (绝不休眠)。
- `doze init` / `doze list`: 管理可选保存配置 (`--name <alias>`、`--ssh <target>`、`--default`、`-y`/`--yes`)。
- `doze lang [system|en|zh]` / `doze update` / `doze uninstall`: 跨仓统一的语言偏好、自更新与自卸载子命令 (`uninstall` 同样接受 `-y`/`--yes`、`--dry-run`、`--keep-config`)。
- 常用选项: `-c, --config <path>`、`-o, --os <auto|windows|linux|macos>` (兼容 `win`/`win32`/`mac`/`darwin`/`osx`)、`--hibernate`、`-d, --delay <sec>`、`-t, --timeout <sec>`、`--ssh-timeout <sec>`、`-H, --host <host>`、`-p, --port <port>`、`--no-wait`、`--dry-run`、`--force`、`--name <alias>`、`--ssh <target>`、`--default`、`-y, --yes`、`--json`、`--lang <system|en|zh>`、`-V, --version`、`-h, --help`。
- 环境变量: `DOZE_CONFIG`、`DOZE_LANG` / `CLIS_LANG`、`XDG_CONFIG_HOME`、`NO_COLOR`、`TERM=dumb`、`DOZE_REGISTRY` / `CLIS_REGISTRY` / `NPM_CONFIG_REGISTRY`。

## 退出码

- `0`: 已休眠 / 已离线 / 预览模式 / 已受理 (`--no-wait` 或未能解析探测地址) / 只读诊断、帮助版本与管理命令 (`list`、`init`、`lang`、`update`、`uninstall`, 含交互式 `init` 与 `uninstall` 中按 `Ctrl+C` 取消);
- `1`: 参数错误、权限不足、SSH 失败、模式不支持或等待下线超时;
- `130`: `doze` 休眠全流程任意阶段或 `doze doctor` 诊断期间按 `Ctrl+C` (`SIGINT`) 取消。

## License

MIT © iTonyYo
