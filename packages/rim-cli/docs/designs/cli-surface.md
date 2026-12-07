# `rim` CLI 命令面与输出契约

> 文档类型: CLI 薄壳包契约
> 所属包: `@iyowei/rim-cli` (见 [CLI 包文档入口](../README.md))

## 1. 命令面

- `rim [url] [options]` / `rim audit [url] [options]`: 运行五大统一探针 (`proto` / `sec` / `perf` / `quality` / `load`)。传 `http(s)://...` 直接审计目标地址 (跳过本地拉起); 不传地址或附加 `--local` 时自动读取 `.rim.json` / `rim.config.json` / `.rimrc.json` / `package.json#rim` 或探测本地构建目录启动生产等效服务。
- `rim doctor [options]`: 严格只读探测运行时 (Bun/Node)、随包 `lighthouse` 与 `axe-core`、四大开箱内置引擎 (`tls` / `load` / `links` / `axe`)、Chrome/Chromium 以及 5 类可选外部覆盖工具 (`testssl.sh` / `h2load` / `oha` / `lychee` / `axe`) 的状态。
- `rim init [options]`: 在当前目录生成极简 `.rim.json` (`--json` 或无 TTY 须显式传 `--yes`, 覆盖既有配置须传 `--force`); 自动探测静态构建目录 (含 `storybook-static` / `.vitepress/dist` 等), 并在检测到 `package.json#scripts.serve`/`preview` 且无静态目录或存在自定义服务/安全头信号 (如 `serve.ts`、`_headers`) 时优先生成 `bridge.type: "command"` 配置建议。
- `rim baseline list|diff|prune [host] [options]`: 管理 `~/.cache/rim/<host>/history.jsonl` 历史水位线并执行回归 delta 对比或裁剪 (`--keep <n>`)。
- `rim lang [system|en|zh]` / `rim update` / `rim uninstall`: 仓内标准共享子命令。

## 2. 选项

- `-c, --config <path>`: 指定配置文件路径 (高于 `RIM_CONFIG` 与自动发现)。
- `--url <url>` / `--local`: 指定目标 URL 或强制启动本地桥接服务。
- `--path <route>`: 指定待测子路径 (可重复传入多次, 如 `--path / --path /en`)。
- `--serve-dir <dir>` / `--bridge <file>` / `--start <cmd>`: 临时覆盖静态/模块/外部命令桥接。
- `--preset <quick|ci|full>`: 探针预设档位 (`quick` = 零浏览器 `proto+sec`, `ci` = 默认 `proto+sec+perf` 及已配置冒烟, `full` = 全量五探针)。
- `--site-profile <landing|app|docs-spa>`: 显式站点画像 (默认 `landing` 最严; 绝不自动降标; 生效值写入报告 `siteProfile` 与 `runtime.profile`)。
- `--device <mobile|desktop|both>`: 浏览器/Lighthouse 设备档位 (默认 `both`, 不与 `--preset` 混用)。
- `--only <list>` / `--skip <list>`: 精确筛选或禁用探针 (`proto,sec,perf,quality,load`)。
- `--rule <id>`: 单条靶向复测 (可重复或逗号分隔, 如 `--rule sec:hsts` 或 `--rule perf:mobile:long-tasks`), 自动收敛最小探针、单端设备与子阶段并跳过无关重型检查; 报告根显式携带 `rules[]`。
- `--strict`: CI 严格门禁模式 (任一 `FAIL`、未豁免 `SKIP` 或零检查均退 `1`)。
- `--min-perf <n>` / `--min-a11y <n>` / `--min-bp <n>` / `--min-seo <n>` / `--max-long-tasks <n>`: 覆盖全局 Lighthouse 阈值; `--mobile-min-perf <n>` / `--desktop-min-perf <n>` / `--mobile-max-long-tasks <n>` / `--desktop-max-long-tasks <n>` 支持分端阈值覆盖。
- `--cpu-slowdown <n>` / `--cold-gpu` / `--noise-retries <0-5>`: 自定义 CPU 节流倍率、冷 GPU 着色器缓存复现与性能噪声边缘失败串行重跑次数 (默认 `1`, `0` 禁用)。
- `--out-dir <dir>` / `--no-report` / `--html <path>`: Lighthouse 报告输出目录 (`report-mobile.{html,json}` / `report-desktop.{html,json}`)、禁用落盘、或输出自包含单文件 HTML 摘要报告。
- `--save-baseline` / `--diff` / `--keep <n>`: 保存当前水位线、对比上一次基线 delta 与裁剪保留条数。
- `--allow-load`: 显式授权对非回环公网目标执行受控短时并发压测。
- `--chrome-path <path>` / `--timeout <sec>` / `-y, --yes` / `--force`。
- `--json` / `--lang <system|en|zh>` / `-V, --version` / `-h, --help`: 确定性 JSON 信封、唯一锁定语言参数 (严拒 `--locale`, 见 [ADR 0034](../../../rim/docs/adrs/0034-strict-anti-false-green-skip-and-lang-lock.md))、版本与 80 列分层帮助。

## 3. 环境变量

- `RIM_CONFIG`: 默认配置文件路径 (优先级低于 `--config`)。
- `RIM_CHROME_PATH` / `CHROME_PATH`: 指定浏览器绝对路径 (`RIM_CHROME_PATH` 优先于 `CHROME_PATH`, 低于 `--chrome-path`)。
- `RIM_LANG` / `CLIS_LANG`: 覆盖显示语言 (优先级: `--lang` > `RIM_LANG` > `CLIS_LANG` > `~/.config/rim/lang.json` > OS 语言)。
- `RIM_NO_COLOR` / `NO_COLOR`: 非空时禁用 ANSI 颜色输出。

## 4. 退出码与渲染降级

- 退出码 `0`: 门禁通过 (或非 `--strict` 模式下无致命执行故障), 以及 `doctor` / `init` / `baseline` / `lang` / `update` / `uninstall` / `-V` / `-h` 成功。
- 退出码 `1`: 参数非法 (含传入 `--locale` 或误传 `--preset mobile`)、配置错误、缺前置构建产物、SSRF 拦截、浏览器/桥接失败或 `--strict` 门禁未通过。
- 退出码 `130`: 执行期间收到 `SIGINT` / `SIGTERM`, 经 LIFO 清理栈清理所有子进程与临时目录并退出 `130`。
- 当 `RIM_NO_COLOR` / `NO_COLOR` 非空、`TERM=dumb`、传入 `--json` 或输出流非 TTY 时, 自动剥离 ANSI 转义。

## 5. `--json` 统一信封契约

遵循 [ADR 0028](../../../../docs/adrs/0028-cross-cli-contract-and-json-envelope.md):

- **元命令与共享子命令 (`stdout`)**: `--version --json` 返回 `{ ok: true, version }`; `--help --json` 返回 `{ ok: true, help }`; `lang` / `update` / `uninstall` 返回 `{ ok: true, ... }`。
- **`rim [url] --json` (`stdout`)**: 通过返回 `{ ok: true, report }` (包含 `siteProfile`、`runtime.profile`、`deviceThresholds.{mobile,desktop}`、`probes[]` 五大统一 `ProbeResult`、`disabledProbes[]`、`rules[]?`、`lighthouse` (含边缘重跑 `stabilization?` 及 AI 诊断字段 `lcpElement?` / `opportunities[]` / `deprecations[]` / `consoleErrors[]`, 同时同步在 `perf` 探针 `evidence.diagnostics[]`)、`smoke`、`verdict` (每条发现与裁定均带 `owner` 与最小可复制 `repro`)、`baselineDiff?` (含 `previousGitCommit`/`currentGitCommit`)、`baselineSavedPath?`、`htmlReportPath?` 等); `--strict` 未通过时向 `stdout` 输出 `{ ok: false, code: "GATE_FAILED", report }` 并退出 `1`。
- **`rim doctor --json` (`stdout`)**: 返回 `{ ok: true, doctor }` (含 `runtime`、`lighthouse`、`axeCore`、`builtins.{tls,load,links,axe}`、`chrome`、`adapters.{testssl,h2load,oha,lychee,axe}`、`config`、`defaultBridge`)。
- **`rim init --json` / `rim baseline <action> --json` (`stdout`)**: 返回 `{ ok: true, ... }`。
- **参数/运行期错误与取消 (`stderr`, `stdout` 为空)**: 单行无 ANSI `{ ok: false, error: { code, message } }`, 退出 `1` (取消为 `CANCELLED` 退 `130`)。
