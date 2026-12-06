# `doze` CLI 命令面与输出契约

> 文档类型: CLI 薄壳包契约
> 所属包: `@iyowei/doze-cli` (见[CLI 包文档入口](../README.md))

## 1. 命令面

- `doze` / `doze <target>`: 免配置优先, 先查可选 `~/.config/doze/config.json` (或 `%APPDATA%\doze\config.json`), 未命中别名时直接把 `<target>` 作为 `~/.ssh/config` Host 别名或 `user@host` 触发远程休眠并默认轮询确认下线; 省略 `<target>` 时优先取 `defaultTarget`, 未设 `defaultTarget` 且仅配置了 1 个目标时自动选中该唯一目标。若目标名与保留子命令同名, 使用 `-- <target>` 消歧。
- `doze list`: 只读展示可选配置文件中已保存的目标与 `defaultTarget`。
- `doze init`: TTY 交互引导或 `--name <alias> [--ssh <target>] [--os <os>]` 非交互保存目标配置 (兼容位置参数 `doze init <alias>`, `--ssh` 缺省复用目标别名)。
- `doze doctor [<target>]`: 严格只读诊断本机 `ssh`、端点解析、TCP 连通、免密 SSH、远端 OS/休眠特权及活跃睡眠阻塞项 (`powercfg /requests` / `systemd-inhibit` `block` 项 / `pmset -g assertions`), 绝不触发休眠; 遇到损坏配置文件时将错误信息写入报告的 `configError` 字段并返回退出码 `0`。
- `doze lang [system|en|zh]`: 查看或独立持久化 `doze` 界面语言偏好 (POSIX `~/.config/doze/lang.json` / Windows `%APPDATA%\doze\lang.json`)。
- `doze update` / `doze uninstall`: 委托 `@iyowei/cli-updater` 执行跨安装器自更新与自卸载 (透传子命令须作为首个子命令, 仅允许前置 `--lang`/`--json`, 拒绝 `-V`/`--version`; `uninstall` 接受 `-y`/`--yes`、`--dry-run`、`--keep-config`, 且当 `DOZE_CONFIG` 指向外部路径时明确提示不会误删)。

## 2. 选项与环境变量

- `-c, --config <path>`: 显式覆盖可选配置文件路径 (优先级高于 `DOZE_CONFIG`)。
- `-o, --os <auto|windows|linux|macos>`: 指定远端目标系统 (兼容 `win` / `win32` / `mac` / `darwin` / `osx` 简写, 缺省 `auto`)。
- `--hibernate`: 进入深度休眠 S4 (支持 Windows / Linux; macOS 显式报错拒绝)。
- `-d, --delay <sec>`: 远端脱离延迟触发秒数 (`0-600`, 缺省 `1.5`)。
- `-t, --timeout <sec>` / `--ssh-timeout <sec>`: 下线确认等待超时 (`1-300`, 缺省 `30`) 与单次 SSH 超时 (`2-60`, 缺省 `10`)。
- `-H, --host <host>` / `-p, --port <port>`: 显式覆盖下线确认的 TCP 探测端点。
- `--no-wait` / `--dry-run` / `--force`: 受理即退、仅预览执行计划、跳过离线预检 (或 `init` 下允许覆盖同名配置)。
- `--name <alias>` / `--ssh <target>` / `--default`: 专用于 `doze init`。
- `-y, --yes`: 用于 `doze init` (跳过覆盖确认) 与 `doze uninstall` (确认卸载)。
- `--json` / `--lang <system|en|zh>` / `-V, --version` / `-h, --help`: 结构化输出、语言覆盖、版本与双语分层帮助 (`<= 80` 列, `--lang en` 零 CJK)。
- 子命令旗标互斥校验即使在传入 `-h`/`--help`/`-V`/`--version` 时同样生效 (默认 `doze` 拒绝 `--name`/`--ssh`/`--default`/`-y`/`--yes`; `list` 仅接受 `--config`/`--json`; `doctor` 仅接受 `[target]`/`--os`/`--host`/`--port`/`--ssh-timeout`/`--config`/`--json`; `init` 拒绝 `--dry-run`/`--no-wait`)。
- 环境变量: `DOZE_CONFIG`、`DOZE_LANG`、`CLIS_LANG`、`XDG_CONFIG_HOME`、`NO_COLOR`、`TERM=dumb`、`DOZE_REGISTRY`、`CLIS_REGISTRY`、`NPM_CONFIG_REGISTRY`。

## 3. 退出码与 `--json` 口径

- 退出码 `0`: `asleep` / `already-offline` / `dry-run` / `dispatched` (`--no-wait` 或 `probeMethod === 'none'` 未解析出探测地址) 及 `list` / `init` (含交互式取消或拒绝覆盖) / `doctor` (含记录 `configError` 的损坏配置) / `lang` / `update` / `uninstall` (含交互式取消) / `-V` / `-h`。
- 退出码 `1`: 参数错误、非 `doctor` 领域命令遇到损坏配置文件 (`CONFIG_INVALID`/`CONFIG_READ_FAILED`)、裸 `doze` 省略 `<target>` 且配置文件缺失 (`CONFIG_ABSENT`)、权限不足 (`PERMISSION_DENIED`)、模式不支持 (`UNSUPPORTED_MODE`)、SSH 失败或下线确认超时 (`timeout`)。
- 退出码 `130`: `doze` 休眠全流程任意阶段或 `doze doctor` 诊断期间按 `Ctrl+C` (`SIGINT`) 中断 (`--json` 向 `stderr` 输出 `{ ok: false, error: { code: "CANCELLED", message } }`)。
- `--json` 输出口径:
  - **元命令与共享子命令** (`stdout` 带 `{ ok: true, ... }`): `-V --json` 输出 `{ ok: true, version }`; `-h --json` 输出 `{ ok: true, help }`; `lang --json` 委托 `@iyowei/cli-i18n` 输出 `{ ok: true, tool, locale, preference, source, envVarName, configPath, system, updated?, savedPreference? }`; `update --json` / `uninstall --json` 委托 `@iyowei/cli-updater` 输出对应结构化结果。
  - **领域子命令** (`stdout` 直接输出领域对象):
    - `doze [<target>] --json`: 输出 `DozeReport` (`{ target, ssh, os, mode, status, dispatched, delayMs, probeMethod, host?, port?, remoteCommand?, plannedCommand?, warnings, elapsedMs }`); 当 `status === "timeout"` 时仍仅向 `stdout` 输出完整 `DozeReport` (`stderr` 为空) 并以退出码 `1` 结束。
    - `doze doctor [<target>] --json`: 输出 `DozeDoctorReport` (`{ configPath, configExists, configError?, targetName?, targetFromConfig?, ssh?, sshBinAvailable, sshBin?, endpoint?, tcpReachable?, tcpLatencyMs?, sshReachable?, remoteOs?, canSleep?, hibernateAllowed?, suspendAllowed?, sleepCommand?, blockers, blockersNote?, warnings, error? }`)。
    - `doze list --json`: 输出 `{ configPath, defaultTarget, targets }`。
    - `doze init --json`: 输出 `{ configPath, savedTarget, defaultTarget, target }`。
  - **报错载荷 (`stderr`)**: 除上述 `timeout` 报告落 `stdout` 外, 参数错误与领域失败均向 `stderr` 输出 `{ ok: false, error: { code, message } }`; `doze update --json` 运行期失败则输出包含 `error` 及诊断字段 (`checkOnly`, `packageName`, `currentVersion`, `origin`, `packageManager`, `registry`, `messages`, `errors`) 的超集 JSON。
