# `wake` CLI 命令面与输出契约

> 文档类型: CLI 薄壳包契约
> 所属包: `@iyowei/wake-cli` (见[CLI 包文档入口](../README.md))

## 1. 命令面

- `wake` / `wake <target>`: 读取 `~/.config/wake/config.json` (或 `%APPDATA%\wake\config.json`) 解析目标或 `defaultTarget`, 先探在线态再按中继故障转移或本机直发唤醒包并默认等待端口上线。
- `wake list`: 只读展示已配置目标清单、MAC、探测主机、中继链表与默认目标。
- `wake init`: 在 TTY 下展示品牌顶栏与统一 `?` 交互引导 (自动探测局域网 ARP 邻接表辅助预填、同名目标覆盖确认、`Ctrl+C`/`Ctrl+D` 平滑取消零栈外泄), 或凭 `--name` + `--mac` 非交互写入目标配置。`init` 是 `wake` 中唯一在无 TTY 或加 `--json` 时必须同时提供 `--name` 与 `--mac` 的命令。
- `wake doctor [<target>]`: 严格只读排查配置文件、本机物理/虚拟网卡、目标在线状态及关联 SSH 中继节点可用性 (绝不发 WoL 包)。
- `wake lang [system|en|zh]`: 查看或独立持久化 `wake` 界面语言偏好 (`~/.config/wake/lang.json`)。
- `wake update`: 委托 `@iyowei/cli-updater` 执行跨包管理器自更新 (须作首个子命令, 允许前置 `--lang` / `--json`)。
- `wake uninstall`: 委托 `@iyowei/cli-updater` 执行跨安装器自卸载 (默认彻底卸载本体并清理 `~/.config/wake` / `%APPDATA%\wake`, 若通过 `WAKE_CONFIG` 指向外部配置路径则明确提示不会误删; 支持 `--dry-run` / `--keep-config` / `-y` / `--pm` / `--verbose` / `--json`)。

## 2. 选项

- `-c, --config <path>`: 显式覆盖配置文件路径 (优先级高于 `WAKE_CONFIG`)。
- `-m, --mac <mac>` / `-H, --host <host>` / `-p, --port <port>` / `-b, --broadcast <ip>` / `-r, --relay <ssh>`: 覆盖配置或免配置直发目标参数 (`--mac` / `--broadcast` / `--relay` 可重复传值)。
- `-t, --timeout <sec>` / `--no-wait` / `--force`: 控制就绪等待超时 (`1-600s`, 缺省 `90s`)、发包即退及忽略在线短路强制重发 (`init` 下 `--force` 允许覆盖同名目标)。
- `--local-only` / `--no-local-fallback`: 强制绕过中继仅本机广播, 或中继全失败时严禁回退本机发包。
- `--name <target>` / `--default` / `-y, --yes`: 专用于 `wake init` 非交互模式配置录入。
- `--json` / `--lang <system|en|zh>` / `-V, --version` / `-h, --help`: 结构化输出 (具体 JSON 载荷见「`--json` 输出口径」)、语言覆盖、版本与双语分层帮助。

## 3. 退出码与渲染降级

- 退出码 `0`: 已在线、成功唤醒就绪、无等待发包完成 (`--no-wait`) 及 `list`/`init` (含取消或拒绝覆盖)/`doctor`/`lang`/`update`/`uninstall`/`-V`/`-h`。
- 退出码 `1`: 参数校验失败、配置缺失或损坏、全部传输路径失败或等待上线超时 (`timeout`)。
- 退出码 `130`: 等待目标上线 (`wake` 探测/轮询期间) 被用户按 `Ctrl+C` (`SIGINT`) 中断, 立即清行并输出警示取消提示; 加 `--json` 时向 `stderr` 输出 `{ ok: false, error: { code: "CANCELLED", message } }` 并退 `130` (见 [ADR 0031](../../../../docs/adrs/0031-native-library-locale-and-sigint-contract.md))。
- 当 `NO_COLOR` 为非空串、`TERM=dumb`、加 `--json` 或输出流非 TTY 时, 自动省略 ANSI 转义与 `stderr` 动态进度覆盖。

## 4. `--json` 输出口径

为了让脚本和 AI Agent 直接解析结果而不用去猜文本格式, 传入 `--json` 时 `stdout` 只吐单份结构化 JSON, 失败载荷统一落向 `stderr`。以下按命令类型分成三套载荷口径。

### 元命令与跨仓共享子命令 (`stdout` 均带 `{ ok: true, ... }` 包装)

- **`wake -V --json` / `wake --version --json`**: 输出 `{ ok: true, version }`。
- **`wake -h --json` / `wake --help --json`**: 输出 `{ ok: true, help }`, 其中 `help` 为剥离全部 ANSI 转义的纯文本帮助页。
- **`wake lang [system|en|zh] --json`**: 委托 `@iyowei/cli-i18n` 输出, 查看时返回 `{ ok: true, tool, locale, preference, source, envVarName, configPath, system }`, 切换落盘时额外附带 `updated: true` 与 `savedPreference`; 加 `--help` 返回 `{ ok: true, help }`。
- **`wake update [...] --json`**: 委托 `@iyowei/cli-updater` 输出 `{ ok: true, checkOnly, packageName, currentVersion, latestVersion?, updateAvailable?, origin, homebrewFormula?, packageManager, isSourceSymlink, registry, messages }`; 加 `--help` 返回 `{ ok: true, help }`。
- **`wake uninstall [...] --json`**: 委托 `@iyowei/cli-updater` 输出, `--dry-run --json` 返回 `{ ok: true, dryRun: true, packageName, version, binName, origin, keepConfig, packageAction, extraItems, configDir, willRemoveConfig, externalConfigNote? }`; 加 `--yes --json` 执行卸载返回 `{ ok: true, uninstalled: true, packageName, version, binName, origin, packageAction, removedPackagePaths, scheduledRemovalPaths?, removedExtra, removedConfigDir, keptConfig, remainingBinsInPath, warnings }` (Windows 独立版自卸载触发延迟回收私有运行时或 `.cmd` 入口时附带 `scheduledRemovalPaths`, 见 [ADR 0032](../../../../docs/adrs/0032-os-restricted-publishing-and-win32-delayed-uninstall.md)); 加 `--help` 返回 `{ ok: true, help }`。

### `wake` 领域子命令 (`stdout` 直接输出领域结果对象)

- **`wake --json` / `wake <target> --json`**: 直接输出 `WakeReport` (`{ target, status, method, activeRelay?, macs, host?, port?, packetsSent, destinations, relayAttempts, warnings, elapsedMs, dispatched }`)。注意等待上线超时 (`status: "timeout"`) 时仍会先把完整 `WakeReport` 输出到 `stdout`, `stderr` 不重复打印错误文本, 随后以退出码 `1` 结束。
- **`wake doctor [<target>] --json`**: 直接输出只读诊断结构 `WakeDoctorReport` (`{ configPath, configExists, configError?, targetName?, targetFound?, host?, port?, targetReachable?, targetLatencyMs?, interfaces, relays }`)。
- **`wake list --json`**: 直接输出 `{ configPath, defaultTarget, targets }` (尚未设定默认目标时 `defaultTarget` 为 `null`, 配置文件不存在时 `targets` 为 `{}`)。
- **`wake init --json`**: 非交互写盘成功后输出 `{ configPath, savedTarget, defaultTarget, target }` (`defaultTarget` 未设置时为 `null`)。`init` 是 `wake` 中唯一在无 TTY 或加 `--json` 时必须同时提供 `--name` 与 `--mac` 的命令 (源码层面 `init.ts` 对目标名也兜底兼容位置参数 `target`, 但错误提示统一要求 `--name <target>` 与 `--mac <mac>`); 若缺少任一必需参数, 直接向 `stderr` 报错 `{ ok: false, error: { code: "INVALID_ARGUMENT", message } }` 并返回退出码 `1`。

### 报错与取消结构 (`stderr`, 退出码 `1` / `130`)

- **参数与校验错误** (含 `--lang` 解析失败、未知或冲突旗标及非交互/JSON `wake init` 缺参数): 向 `stderr` 输出 `{ ok: false, error: { code: "INVALID_ARGUMENT", message } }` (退 `1`)。
- **`wake` 核心流程错误**: 捕获 `WakeError` 时输出 `{ ok: false, error: { code, message } }` (`code` 取 `WakeError.code`, 如 `CONFIG_ABSENT`、`CONFIG_WRITE_FAILED`、`RELAY_FAILED`、`NETWORK_FAILED` 等, 退 `1`; 收到 `SIGINT` 中断等待时输出 `code: "CANCELLED"` 并退 `130`), 其余未分类异常回退 `"WAKE_ERROR"`。
- **共享子命令失败 (`lang` / `update` / `uninstall`)**: 同样向 `stderr` 输出 `{ ok: false, error: { code, message } }` (如 `CONFIG_WRITE_FAILED`、`UPDATE_FAILED`、`CONFIRMATION_REQUIRED`、`UNSUPPORTED_ORIGIN`、`UNINSTALL_FAILED`), 其中 `update` 失败载荷还会附带诊断上下文字段。
