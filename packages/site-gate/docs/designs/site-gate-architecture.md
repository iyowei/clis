# `@iyowei/site-gate` 架构、桥接与 API 面设计

> 文档类型: 产品设计
> 所属主包: `@iyowei/site-gate` (见 [主包文档入口](../README.md))

## 1. 设计目标与性能第一选型

1. **装即能用, 零额外前置工具**: 用户只需安装 `@iyowei/site-gate-cli` (经 `bun add -g`、`npm install -g`、`bunx` 或仓内一键安装脚本 `install.sh` / `install.ps1`), 包体通过精确锁定依赖 `"lighthouse": "13.7.0"` 自动携带可编程 Lighthouse 引擎, 彻底告别手动全局安装 `lighthouse` CLI (见 [ADR 0033](../adrs/0033-bundled-programmatic-lighthouse-and-bun-first-bridges.md))。
2. **Bun 第一优先, Node 仅作回退**: 启动器与运行时原语一律优先走 Bun (`Bun.serve`、`Bun.file`、`Bun.write`、`Bun.sleep`), 在无 Bun 环境下平滑降级到 Node.js (`>= 22.18.0`, `node:http` / `node:fs/promises` / 原生全局 `WebSocket`), 共享同一份 TypeScript 单源实现 (对齐 [ADR 0006](../../../../docs/adrs/0006-dual-runtime-bun-first.md))。
3. **性能第一优先的热路径设计**:
   - **懒加载 Lighthouse**: 仅当实际执行 Lighthouse 闸门时才动态 `import('lighthouse')` 并缓存模块实例; `--version`、`--help`、`doctor`、`init`、`http` 与 `smoke` 零解析开销 (Bun 冷启动维持 ~30ms), 多档位 (`mobile` + `desktop`) 共享单次加载免重复解析 (~107ms 仅付一次) 且免除每次重起外部 CLI 进程开销。
   - **HTTP 探针与 Chrome/Lighthouse 冷启动重叠**: 在无头 Chrome 启动 (`--remote-debugging-port=0` 零端口竞争直出就绪端口) 窗口内并发执行 HTTP/安全头/压缩探测并预热可编程 `lighthouse` ESM 模块, 使 HTTP 门禁与模块解析净增耗时趋近 `0ms`。
   - **零端口竞争直出 + 自适应退避回退**: 无头 Chrome 使用 `--remote-debugging-port=0` 经 stderr `DevTools listening on ...` 与 `DevToolsActivePort` 秒获就绪端口并竞态捕获进程早退; 独立端口探测辅助 `waitForDevToolsReady` 采用有界单次超时的步进退避 (`15ms -> 25ms -> 50ms`)。
   - **零外部依赖原生 Chrome + CDP 客户端**: 直接复用 Bun / Node 22+ 原生全局 `WebSocket` 驱动 CDP (`Page` / `Runtime` / `Network` / `Emulation`), 不引入重型浏览器驱动框架。
   - **零分配静态路由热路径**: 内置静态桥接复用零正则 `indexOf` 路径/编码解析与预压缩 `.br`/`.gz` 协商直出, 响应头部表常驻内存。
   - **单趟 LHR 摘要提取**: 直接读取 `lhr.categories` 与 `lhr.audits` 关键字段生成紧凑 `LighthousePresetSummary`, 不深拷贝数 MB 级原始报告对象。
4. **用户使用极简, 默认桥接开箱即用**:
   - 传 URL (`site-gate https://example.com`) 直接审线上或已运行服务;
   - 在项目目录零参数执行 (`site-gate` / `site-gate --strict`) 自动发现 `site-gate.config.json` 或自动探测构建目录 (`dist/web`、`dist`、`build`、`out`、`public`、`.`) 挂载内置默认静态服务桥接;
   - 需要生产等效边缘服务时, 可零脚手架声明进程内 `module` 桥接 (如 `blank` 的 `createBlankApp`、`fdm` 的 `handleRequest` + `clearServerCaches`) 或任意语言通吃的 `command` 外部命令桥接。

## 2. 桥接体系 (`bridge.ts` / `static-server.ts`)

桥接解析严格按确定性优先级收口:

| 优先级 | 桥接模式                   | 触发方式                                                                                                                                           | 运行机制                                                                                                                                                                                             | 适用场景                                                   |
| ------ | -------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------- |
| 1      | `url` (直连目标)           | 位置参数 `http(s)://...` 或 `--url`                                                                                                                | 仅校验 `http:` / `https:` 协议, 不启动本地服务                                                                                                                                                       | 线上域名、预发环境、已启动服务                             |
| 2      | `module` (进程内模块桥接)  | `--bridge <file>` 或配置 `bridge.type = "module"`                                                                                                  | 校验模块位于项目根目录内与 `requireFiles` 存在 -> 动态 `import` -> 可选调 `beforeStart` -> 取 `fetch` / 工厂返回值 `.fetch` / `start()` -> 挂载至 `127.0.0.1:0` (`Bun.serve` 优先, `node:http` 回退) | `blank`、`fdm` 等 Bun/Node 生产等效边缘服务 (0 额外子进程) |
| 3      | `command` (子进程命令桥接) | `--start <cmd>` 或配置 `bridge.type = "command"`                                                                                                   | 分配空闲端口并注入 `PORT` / `HOST=127.0.0.1` -> 无 shell 绝对路径解析派生进程 -> 轮询 `readyPath` 直到 HTTP 就绪 -> `finally` 与 `SIGINT` 回收进程                                                   | Rust/Go/Python/Vite Preview 等任意技术栈服务               |
| 4      | `static` (默认静态桥接)    | `--serve-dir <dir>`、配置 `bridge.type = "static"` 或零配置自动探测 (`dist/web`, `dist`, `build`, `out`, `public`, `.` 首个含 `index.html` 的目录) | 启动内置预压缩静态服务器 (`127.0.0.1:0`), 支持 `.br` / `.gz` 内容协商 (`q=0` 排除)、`ETag`/`304`、`basePath` 前缀裁剪、可选 SPA 回退 (静态资源缺失严格 404 不兜底 HTML) 与 `realpath` 越界拒绝       | 任意静态站点、Vite/Astro/Next 静态导出零配置开箱即用       |

## 3. 三段式门禁流水线 (`gate.ts`)

单次 `runSiteGate` 执行统一编排三条闸门 (可通过 `only` / `skip` 精确裁剪):

1. **HTTP 与安全头闸门 (`http-gate.ts`, 默认开启)**:
   - 探测入口 URL 及可选附加路由 `http.routes[]` (含自定义方法、期望状态码、期望 `Content-Encoding` 与必须存在的响应头)。
   - 核验状态码、`TTFB` 上限 (`maxTtfbMs`)、压缩协商 (`Accept-Encoding: br, gzip`) 以及安全头基线 (`X-Content-Type-Options: nosniff`、`Content-Security-Policy` 等, 按配置区分为失败或告警)。
2. **Lighthouse 审计闸门 (`lighthouse-gate.ts`, 默认开启 `mobile` + `desktop`)**:
   - 独立隔离无头 Chrome 会话 (临时 `mkdtemp` 配置目录, macOS 自动启用 Metal ANGLE, 支持 `--cold-gpu` 禁用着色器磁盘缓存)。
   - 进程内调用懒加载 `lighthouse` 执行 `performance` / `accessibility` / `best-practices` / `seo` 四维审计。
   - 提取四维得分 (缺失保留 `null` 绝不伪造满分)、六大 Core Web Vitals (`FCP`/`LCP`/`TBT`/`CLS`/`SI`/`TTFB`)、主线程长任务 (`>50ms`)、主线程耗时拆解 Top 6、脚本启动耗时 Top 5 与按得分升序排列的可执行扣分项 `findings`, 并按需写出 `report-<preset>.html` 与 `report-<preset>.json`。
3. **CDP 运行时冒烟与声明式 E2E 闸门 (`smoke-gate.ts`, 默认开启基础零配置冒烟)**:
   - 零配置默认检查: 打开目标页面待 `document.readyState === 'complete'`, 校验零未捕获页面异常 (`Runtime.exceptionThrown`)、零控制台错误 (`console.error`) 与零同源失败网络请求 (`status >= 400`, 可按路径豁免如 `/favicon.ico`)。
   - 声明式步骤 DSL (`smoke.steps[]`): 支持 `viewport`、`navigate`、`waitUntil`、`click`、`setValue` (派发 `input`/`change`) 与 `assert` (表达式真值 / 精确匹配 / 子串包含), 让复杂交互回归无需重复手写数百行 CDP 样板脚本。
   - 可选外部命令桥接 (`smoke.argv`): 兼容项目既有自定义 E2E 脚本 (无 shell 绝对路径解析, 自动处理 Windows `.cmd`/`.bat` 批处理安全调用与超时分级清理)。

## 4. 裁定引擎与 `--strict` 防假绿策略 (`verdict.ts`)

详见 [ADR 0034](../adrs/0034-strict-anti-false-green-skip-and-lang-lock.md)。每条检查项统一归入五种离散状态: `pass`、`warn`、`fail`、`skip`、`disabled`。

- **建议模式 (`strict: false`)**: 完整输出各维报告与诊断信息, 仅致命执行错误 (目标不可达、配置损坏、Chrome 缺失等) 抛错退 `1`。
- **严格门禁模式 (`strict: true`)**:
  - 任意 `fail` (分数低于阈值、长任务超限、HTTP/Smoke 断言失败) 立即判红;
  - 任意未列入 `strictAllowSkip` 的 `skip` (含 Lighthouse 类别得分为 `null`、`lhr.runtimeError` 或运行期前置缺席导致的跳过) 一律升级为 `SKIP_IN_STRICT_MODE` 判红;
  - 实际执行检查数为 `0` 时以 `NO_CHECKS_EXECUTED` 判红, 彻底杜绝假绿。

## 5. 配置契约 (`site-gate.config.json`)

- **发现顺序**: 显式 `--config` > `SITE_GATE_CONFIG` 环境变量 > 工作目录依次查找 `site-gate.config.json`、`.site-gaterc.json`、`package.json` 的 `siteGate` 字段。
- **优先级**: CLI 旗标 > 环境变量 (`SITE_GATE_CONFIG` / `SITE_GATE_CHROME_PATH` / `CHROME_PATH` / `SITE_GATE_LANG` / `CLIS_LANG`) > 配置文件 > 内置默认值。
- **核心字段**:
  - `url` / `path`: 远端地址或本地初始访问路径 (默认 `/`)
  - `bridge`: `{ type: 'auto' | 'static' | 'module' | 'command', dir?, basePath?, spaFallback?, entry?, export?, beforeStart?, requireFiles?, argv?, command?, readyPath?, readyTimeoutMs? }`
  - `presets`: `('mobile' | 'desktop')[]` (默认 `['mobile', 'desktop']`)
  - `thresholds`: `{ performance, accessibility, bestPractices, seo, maxLongTasks, maxTbtMs?, maxCls? }` (默认 `90/90/90/90/0`, 各项目按需收紧如 `fdm` `100/100/100/100/0`、`blank` `98/92/100/100/0`)
  - `http`: `{ enabled?, routes?, requireEncoding?, requireSecurityHeaders?, maxTtfbMs? }`
  - `smoke`: `{ enabled?, viewport?, failOnConsoleError?, failOnPageError?, failOnRequestError?, ignoreRequestPaths?, steps?, argv? }`
  - `outDir` / `writeReports` / `coldGpu` / `cpuSlowdown` / `strict` / `strictAllowSkip` / `timeoutMs`

## 6. 安全信任边界

1. **URL 协议白名单**: 仅允许 `http:` 与 `https:`, 严拒 `file:`、`javascript:`、`data:` 等非 HTTP 协议。
2. **静态服务路径隔离**: 拒绝控制字符 (`\x00-\x1f`/`\x7f`)、路径穿越 `..` 及经 `realpathSync` 校验逃出根目录的符号链接。
3. **模块桥接越界拦截**: `bridge.entry` 必须落在 `projectRoot` 内 (防止配置指向任意系统文件执行代码), 并禁用原型污染键 (`__proto__`/`constructor`/`prototype`)。
4. **子进程零 shell 注入**: Chrome 与命令桥接均采用绝对路径解析 + `execFile`/`spawn` 参数数组直接调用 (遵循 `lint:platform` `win32-bare-exec-cwd`), 不拼接 shell 命令串。
5. **报告输出目录 containment**: 默认及相对 `outDir` 经规范化校验禁止控制字符与 NUL, 临时浏览器 profile 目录以 `0o700` 隔离并于 `finally` 清理。
6. **终端与 JSON 输出净化**: 所有外部错误文本与页面日志输出前剥离 ANSI 控制序列与不可见控制字符, 防终端转义注入。

## 7. 公开可编程 API (`packages/site-gate/src/index.ts`)

- `runSiteGate(options?, deps?)`: 端到端编排目标桥接、HTTP/Lighthouse/CDP 冒烟与严格门禁裁定, 支持 `locale?: SiteGateLocale` 原生双语与 `signal?: AbortSignal` 优雅取消。
- `diagnoseSiteGate(options?, deps?)`: 严格只读环境与配置体检 (运行时、Lighthouse 包版本、Chrome 路径、配置有效性与默认桥接探测)。
- `loadSiteGateConfig` / `resolveSiteGateConfigPath` / `validateSiteGateConfig`: 配置发现与确定性校验。
- `createStaticSiteServer` / `extractPathname` / `acceptsEncoding` / `normalizeStaticPath`: 高性能预压缩静态服务桥接与零分配解析原语。
- `resolveChromePath` / `launchChrome` / `CdpClient`: 跨平台 Chrome 发现、生命周期管理与原生 WebSocket CDP 客户端。
- `extractLighthouseSummary` / `buildLighthouseConfig` / `evaluateGateVerdict`: 纯函数 LHR 提取与防假绿门禁裁定引擎。
- `SiteGateError` / `isSiteGateError` / `sanitizeLine` / `SiteGateLocale`: 结构化错误与源头原生双语原语 (对齐 [ADR 0031](../../../../docs/adrs/0031-native-library-locale-and-sigint-contract.md))。
