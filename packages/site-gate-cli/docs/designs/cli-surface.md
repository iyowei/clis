# `site-gate` CLI 命令面与输出契约

> 文档类型: CLI 薄壳包契约
> 所属包: `@iyowei/site-gate-cli` (见 [CLI 包文档入口](../README.md))

## 1. 命令面

- `site-gate [url] [options]` / `site-gate audit [url] [options]`: 运行站点质量门禁 (HTTP + Lighthouse + CDP 冒烟)。传 `http(s)://...` 直接审计目标地址; 不传地址时自动读取 `site-gate.config.json` 或自动探测本地静态目录挂载默认静态服务桥接。
- `site-gate doctor [options]`: 严格只读排查当前运行时 (Bun / Node)、内置 `lighthouse` 包解析与版本、本机 Chrome / Chromium 路径、配置文件有效性与默认目标桥接。
- `site-gate init [options]`: 在当前目录生成起步 `site-gate.config.json` (自动识别静态产物目录或本地服务入口); `--json` 或无 TTY 场景需显式传 `--yes` (已存在时需加 `--force` 覆盖), 绝不阻塞挂死。
- `site-gate lang [system|en|zh]`: 查看或独立持久化 `site-gate` 界面语言偏好 (`~/.config/site-gate/lang.json`)。
- `site-gate update`: 委托 `@iyowei/cli-updater` 执行跨包管理器自更新。
- `site-gate uninstall`: 委托 `@iyowei/cli-updater` 执行跨安装器自卸载 (支持 `--dry-run` / `--keep-config` / `-y` / `--json`)。

## 2. 选项

- `-c, --config <path>`: 指定配置文件路径 (高于 `SITE_GATE_CONFIG` 与自动发现)。
- `--url <url>`: 指定审计目标 URL (等价于首个位置参数, 仅允许 `http://` / `https://`)。
- `--path <path>`: 本地桥接入口路径 (默认 `/`)。
- `--serve-dir <dir>`: 使用内置默认静态服务桥接提供指定目录。
- `--bridge <file>`: 指定进程内模块桥接文件 (导出 `fetch` / `handleRequest` / 工厂函数)。
- `--start <cmd>`: 指定外部服务启动命令桥接。
- `--preset <mobile|desktop|both>`: Lighthouse 审计档位 (默认 `both`)。
- `--only <list>` / `--skip <list>`: 精确筛选或跳过闸门 (`http` / `lighthouse` / `smoke`, 逗号分隔)。
- `--strict`: 开启 CI 严格门禁模式 (任意超标、意外 `skip` 或零检查均退 `1`)。
- `--min-perf <n>` / `--min-a11y <n>` / `--min-bp <n>` / `--min-seo <n>`: 覆盖四维最低分 (`0-100`)。
- `--max-long-tasks <n>` / `--cpu-slowdown <n>` / `--cold-gpu`: 长任务上限、CPU 节流倍率与冷 GPU 着色器缓存。
- `--out-dir <dir>` / `--no-report`: Lighthouse HTML/JSON 报告输出目录 (默认 `dist/lighthouse`) 或禁用落盘。
- `--chrome-path <path>` / `--timeout <sec>`: 显式指定 Chrome 二进制路径与单步超时秒数。
- `-y, --yes` / `--force`: 用于 `init` 非交互确认与覆盖既有配置 (`uninstall` 同支持 `-y`)。
- `--json` / `--lang <system|en|zh>` / `-V, --version` / `-h, --help`: 结构化 JSON 信封、唯一语言覆盖 (不支持 `--locale`, 见 [ADR 0034](../../../site-gate/docs/adrs/0034-strict-anti-false-green-skip-and-lang-lock.md))、版本与双语分层帮助。

## 3. 退出码与渲染降级

- 退出码 `0`: 审计与门禁通过 (或非 `--strict` 模式下无致命执行错误), 以及 `doctor`/`init`/`lang`/`update`/`uninstall`/`-V`/`-h` 成功。
- 退出码 `1`: 参数非法 (含传入废弃 `--locale`)、配置错误、Chrome 或桥接启动失败、或 `--strict` 门禁未通过 (含 `SKIP_IN_STRICT_MODE` 与 `NO_CHECKS_EXECUTED`)。
- 退出码 `130`: 执行门禁期间收到 `Ctrl+C` (`SIGINT`) 中断, 立即清理本地桥接与无头 Chrome 进程并返回 `130` (`--json` 下向 `stderr` 输出 `{ ok: false, error: { code: "CANCELLED", message } }`, 见 [ADR 0031](../../../../docs/adrs/0031-native-library-locale-and-sigint-contract.md))。
- 当 `NO_COLOR` 非空、`TERM=dumb`、传入 `--json` 或输出流非 TTY 时, 自动剥离 ANSI 转义与动态进度覆盖。

## 4. `--json` 统一信封契约

遵循 [ADR 0028](../../../../docs/adrs/0028-cross-cli-contract-and-json-envelope.md)「所有新进仓工具从第 1 天起全命令走统一信封」的纪律:

- **元命令与共享子命令 (`stdout`)**: `--version --json` 返回 `{ ok: true, version }`; `--help --json` 返回 `{ ok: true, help }`; `lang` / `update` / `uninstall` 委托共享库返回 `{ ok: true, ... }`。
- **`site-gate [url] --json` (`stdout`)**: 成功通过返回 `{ ok: true, report }` (包含 `targetUrl`, `bridge`, `configPath`, `runtime`, `strict`, `passed`, `thresholds`, `http`, `lighthouse`, `smoke`, `verdict: { passed, strict, checks, failures, warnings, skipped, disabled, executedCount }`, `elapsedMs`); 当 `--strict` 门禁未通过时, 仍先向 `stdout` 输出完整 `{ ok: false, code: "GATE_FAILED", report }` 供 CI / Agent 读取明细, 并以退出码 `1` 结束。
- **`site-gate doctor --json` (`stdout`)**: 返回 `{ ok: true, doctor }`。
- **`site-gate init --json` (`stdout`)**: 返回 `{ ok: true, configPath, created, overwritten, config }`。
- **参数/运行期错误与取消 (`stderr`, `stdout` 为空)**: 统一输出单行无 ANSI 的 `{ ok: false, error: { code, message } }`, 退出 `1` (取消为 `CANCELLED` 退 `130`)。
