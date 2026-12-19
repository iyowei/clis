# `@iyowei/rim` 架构、桥接与 API 面设计

> 文档类型: 产品设计
> 所属主包: `@iyowei/rim` (见 [主包文档入口](../README.md))

## 1. 设计目标与两层能力边界

1. **装即能用, 零额外全局工具 (第一层: 开箱内置)**: 安装 `@iyowei/rim-cli` 后, 随包精确锁定 `"lighthouse": "13.7.0"` 与 `"axe-core": "4.14.1"` (0 生命周期脚本, 0 增量下载), 并内置原生 `node:tls` 协议/证书体检、原生 `node:http2` 多路复用 + HTTP/1.1 Keep-Alive 压测以及 SSRF 钉选全量链接/外链/跨页锚点扫描 (见 [ADR 0033](../adrs/0033-bundled-programmatic-lighthouse-and-bun-first-bridges.md) 与 [ADR 0036](../adrs/0036-zero-extra-install-builtin-probes-and-bundled-axe.md))。
2. **可选外部工具增强 (第二层: 显式覆盖, 缺失零影响)**: `testssl.sh`、`h2load`、`oha`、`lychee`、`axe` 仅作为显式可选覆盖位存在, 未安装时由第一层内置引擎全量承接, `--preset full` 默认零缺失工具 `SKIP`。
3. **Bun 第一优先, Node 仅作回退**: 启动器与运行时原语一律优先走 Bun (`Bun.serve`、`Bun.file`、`Bun.write`、`Bun.sleep`), 无 Bun 时平滑回退到 Node.js (`>= 22.18.0`, `node:http` / `node:fs/promises` / 原生全局 `WebSocket`), 共享单源 TypeScript 实现 (对齐 [ADR 0006](../../../../docs/adrs/0006-dual-runtime-bun-first.md))。
4. **性能第一优先的热路径设计**:
   - **懒加载 Lighthouse 与 `axe-core`**: 仅当启用对应探针时动态加载并缓存; `--version`、`--help`、`doctor`、`init`、`baseline` 与 `--preset quick` 零解析开销 (Bun 冷启动 ~20ms)。
   - **并发重叠与零冗余复用**: 在无头 Chrome 冷启动窗口 (`--remote-debugging-port=0` 零端口竞争直出) 并发推进 `proto` 网络探针与 Lighthouse ESM 预热; `sec` 与 `quality` 直接复用 `proto` 已采集的响应头与 HTML, `axe-core` 复用冒烟 Chrome 会话避免二次拉起。
   - **低分配解析热路径**: CSP3 字符扫描解析器 (`parseCsp`)、预解析基准 URL 的单趟 HTML 资源扫描器 (`scanHtmlResources`)、零 `split` JSONL 基线扫描 (`parseBaselineJsonl`) 与零替换干净文本快路径 (`sanitizeLine` / `escapeHtml`), 均配 `packages/rim/bench/` 双运行时基准回归。

## 2. 桥接与本地服务体系 (`bridge.ts` / `bridge-command.ts` / `static-server.ts`)

按优先级自动判定目标来源:

1. **`url` (直连远端目标)**: 位置参数 `http(s)://...` 或 `--url` (未传 `--local`), 仅校验 `http:` / `https:` 协议, 跳过本地拉起。
2. **`local` / `module` (进程内模块桥接)**: `.rim.json` `bridge.type = "module"` 或 `--bridge <file>`; 先校验 `local.requireFiles` / `bridge.requireFiles` (缺失按 `requireFilesHint` 明确报错) 与项目根目录边界, 再经进程内 `Bun.serve` (Node 回退 `node:http`) 挂载至 `127.0.0.1:0` (默认探测 `startRimServer` / `fetch` / `handleRequest` / `default`)。
3. **`local` / `command` (外部命令桥接)**: `.rim.json` `local.startCommand` / `bridge.type = "command"` / `--start`; 分配空闲端口 (支持 `port: "auto"` 与 `{port}` 占位符), 净化子进程环境并零 shell 绝对 PATH 启动, 轮询 `healthPath` 并挂载 LIFO 退出清理。
4. **`static` (零配置静态桥接)**: `--serve-dir <dir>`、`bridge.type = "static"` 或按序自动探测 `dist/web` / `dist` / `storybook-static` / `.vitepress/dist` / `docs/.vitepress/dist` / `build` / `out` / `_site` / `site` / `public` / `.`; 内置预压缩静态服务器 (`127.0.0.1:0`, `.br`/`.gz` 协商、`ETag`/`304`、`basePath` 前缀、可选 SPA 回退与 `realpath` 越界拒收)。

## 3. 五大统一 `Probe` 探针模型 (ADR 0035 / ADR 0036)

所有探针统一返回 `ProbeResult` (`id / status(PASS|WARN|FAIL|WAIVED|SKIP) / durationMs / metrics / findings[] / evidence`), 按 `--preset` 编排 (`quick`: `proto+sec`; `ci`: `proto+sec+perf` 及已配置冒烟; `full`: 全量五探针), 并可通过 `--only` / `--skip` 精确裁剪。

### 第一层: 开箱内置检测引擎

- **`proto` (`probe-proto.ts` + `probe-h2h3.ts`)**:
  - `raw` / `gzip` / `br` 三编码真实 `GET` 精确线缆字节对比 (兼容 chunked 响应);
  - `Vary: Accept-Encoding`、`ETag`、`Last-Modified`、`Cache-Control` (拦截 HTML `immutable`) 与实发 `If-None-Match` 的 `304 Not Modified` 验证;
  - 首包预算校验 (QUIC `12 KB` / TCP IW10 `14.6 KB` + `budgets.htmlBrBytes` / `budgets.totalCriticalBrBytes` 硬门禁) 及 HTML `<link rel="preload">` / HTTP `Link` 预加载体积汇总;
  - 附加路由 (`http.routes[]`) 逐路由核验状态码、`TTFB`、压缩编码与响应头, 配置 `maxWireBytes` 时按真实线缆字节 (含 `gzip`/`br` 压缩体积) 校验单路由流量预算;
  - 原生 Chrome CDP HTTP/2 (`--disable-quic`) vs HTTP/3 QUIC (`--enable-quic --origin-to-force-quic-on`) 路径 MTU 黑洞探针 (HTTPS 自动启用, HTTP 或无浏览器优雅 `SKIP`)。
- **`sec` (`probe-sec.ts` + `probe-sec-csp.ts` + `probe-sec-tls.ts`)**:
  - 严格 CSP3 解析 (支持逗号分隔多策略交集, 独立校验 `script-src`/`script-src-elem`/`script-src-attr` 与 `style-src`/`style-src-elem`/`style-src-attr`, 拦截裸 `'unsafe-inline'` 与 JS `'unsafe-eval'`, 放行 `'wasm-unsafe-eval'`; 当 `script-src` 已零裸 `'unsafe-inline'`/零 `'unsafe-eval'` 且 `style-src-elem` 已收敛, 仅保留 `style-src-attr 'unsafe-inline'` 时不再误报宽泛 `sec:csp-style-unsafe-inline`; 审计 `frame-ancestors` / `base-uri` / `object-src`);
  - 审计 `HSTS` (仅 HTTPS)、`X-Content-Type-Options`、`X-Frame-Options`、`Referrer-Policy`、`COOP`、`Permissions-Policy` 与 `Server` / `X-Powered-By` 指纹头泄漏; `waivers[]` 对 `WARN` 与 `FAIL` 规则统一置 `WAIVED` 并从 `sec.metrics.warnings` / `secWarnings` 扣除;
  - 内置原生 `node:tls` 体检 (`full` 档位或 `sec.checkTls: true` 自动运行): SSRF IP 钉选 + SNI, 并发探测 TLS `1.3`/`1.2`/`1.1`/`1.0` 协议矩阵、证书链与主机名校验、过期倒计时 (`< 7d` FAIL / `< 30d` WARN)、公钥强度 (`RSA >= 2048` / `EC >= 224`)、弱套件与 ALPN。
- **`perf` (`probe-perf.ts` + `lighthouse-gate.ts` + `lighthouse-diagnostics.ts`)**:
  - 随包懒加载可编程 `lighthouse@13.7.0`, 支持 `--device mobile|desktop|both`、多路由、分端阈值覆盖 (`perf.mobile` / `perf.desktop`)、显式站点画像 `siteProfile` (`landing` 默认最严 | `app` | `docs-spa`, 仅显式声明生效并写入 `report.siteProfile` 与 `report.runtime.profile`, 无障碍/最佳实践/SEO/安全/协议零降级)、`--cold-gpu` (macOS 自动启用 Metal ANGLE)、`--cpu-slowdown`、四维评分 + 六大指标 (FCP/LCP/TBT/CLS/SI/TTFB) + 主线程长任务 (`>50ms`) + 主线程拆解 Top 6 + 脚本启动耗时 Top 5 + AI 根因诊断 (`lcpElement` / `opportunities` Top 5 / `deprecations` / `consoleErrors`) + `waivers[]` (`WAIVED`) + HTML/JSON 报告落盘;
  - 内置噪声指标边缘稳定器 (`perf-stabilize.ts`, `--noise-retries <0-5>`, 默认 `1`): 按各设备生效阈值对 `performance` 分数、`long-tasks`、`tbt`、`cls` 阈值附近边缘失败触发严格串行重跑 (`noiseRetries >= 2` 要求严格多数通过), 透明落盘每次样本与收敛状态, 绝不对无障碍/SEO/崩溃/远超阈值退化重试;
  - 预留 `PerfRunnerAdapter` 扩展接口 (`deps.perfAdapter`) 以对接 `sitespeed.io` / `Browsertime`。
- **`quality` (`probe-quality.ts` + `probe-quality-axe.ts` + `probe-quality-links.ts` + `smoke-gate.ts`)**:
  - 原生 Chrome CDP 运行时冒烟 (0 未捕获异常、0 `console.error`、0 同源失败请求) 与声明式 `smoke.steps[]` E2E;
  - 内置全标签链接与锚点扫描 (同源 `<a>`/`<img>`/`<script>`/`<link>`/`srcset`/媒体/`<iframe>`、>2 跳重定向链、页内与跨页 `#anchor`), `full` 档位 (或 `quality.checkExternalLinks: true`) 自动启用跨源外链扫描 (强制 `allowLoopback: false` SSRF 钉选、单域名限并发 2、反爬 `403`/`429` 分类);
  - 随包 `axe-core@4.14.1` 经原生 Chrome CDP 注入无障碍审计 (`full` 档位或 `quality.checkAxe: true`, 复用冒烟会话 ~85ms, 穿透严格 CSP, 接入 `waivers[]`)。
- **`load` (`probe-load.ts` + `probe-load-builtin.ts` + `probe-load-h2.ts`)**:
  - 仅显式开启 (`--only load` 或 `--preset full`), 按真实 DNS 解析 IP 对非回环公网目标强制要求 `--allow-load`;
  - 硬编码安全上限: 并发 `<= 20`、时长 `<= 15s`、总请求数 `<= 500`、禁跟重定向;
  - 默认内置引擎经 TLS ALPN 自动协商池化 `node:http2` 多路复用流 (`builtin-h2`) 或 `http.Agent`/`https.Agent` Keep-Alive 连接池 (`builtin-h1`), 输出 RPS、吞吐率与 TTFB/总延迟 `p50`/`p95`/`p99`。

### 第二层: 可选外部工具覆盖

外部 CLI 均仅在配置显式开启时调用, 未安装时不影响第一层全量体检:

- `testssl.sh` (`sec.runTestssl: true`): 深度历史 TLS CVE / 合规扫描。
- `oha` / `h2load` (`load.runner: "oha" | "h2load"`): 外部原生并发压测引擎。
- `lychee` (`quality.runLychee: true`): 海量链接高并发外部扫描器。
- `axe` (`quality.runAxe: true`): 外部独立版 `@axe-core/cli`。

## 4. 裁定、豁免、基线与 HTML 摘要报告

- **裁定与 `--strict` 防假绿 (`verdict.ts`, ADR 0034)**: 六态离散裁定 (`pass` / `warn` / `fail` / `waived` / `skip` / `disabled`), 命中 `waivers[]` 的规则显式展示 `WAIVED` 与理由且不阻断门禁; `--strict` 将任一 `fail`、未豁免 `skip` (`SKIP_IN_STRICT_MODE`) 或零检查 (`NO_CHECKS_EXECUTED`) 判红。
- **单条靶向复测与 AI 友好反馈 (`rules.ts` / `feedback.ts`)**: 支持 `--rule <id>` 自动推导最小探针与子阶段裁剪 (跳过无关重型探针与浏览器, 严禁对未适用或拼写错误规则造假绿, 并在报告根显式标明 `rules[]`); 所有发现与非禁用裁定项统一携带 `owner` (`app-code` | `edge-config` | `infra-tls` | `third-party` | `test-env`) 与最小可复制 `repro` 复测命令。跨领域协议与路线图见 [外部验证器统一协议 v1 与路线图](verifier-protocol-and-roadmap.md)。
- **域名基线水位线 (`baseline.ts`)**: 存档于 `~/.cache/rim/<safe-host-slug>/history.jsonl` (附零子进程纯文件系统解析的 `gitCommit` 与 `runtime` 指纹), 支持 `--save-baseline`、`--diff` 及 `baseline list|diff|prune`。
- **自包含 HTML 摘要报告 (`html-report.ts`)**: `--html <path>` 输出零外链单文件报告, 内置严格 `<meta http-equiv="Content-Security-Policy">` 并对全部动态值执行 `escapeHtml`。

## 5. 配置契约 (`.rim.json`)

- **发现顺序**: `--config` > `RIM_CONFIG` > `.rim.json` > `rim.config.json` > `.rimrc.json` > `package.json#rim`。
- **核心字段**: `name`、`baseUrl` / `url`、`routes[]`、`preset`、`siteProfile` (`landing` | `app` | `docs-spa`)、`devices[]`、`outDir`、`noiseRetries`、`local` (`requireFiles[]` / `requireFilesHint` / `startCommand[]` / `port` / `healthPath` / `startupTimeoutMs` / `env`)、`bridge`、`budgets` (`htmlBrBytes` / `totalCriticalBrBytes` / `lighthouse`)、`waivers[]` (`{ ruleId, reason, probe? }`)、`proto`、`sec`、`perf` (`enabled` / `noiseRetries` / `mobile` / `desktop`)、`quality`、`load`、`http` (`enabled` / `maxTtfbMs` / `requireEncoding` / `requireSecurityHeaders` / `warnSecurityHeaders` / `routes[]`: `path` / `method` / `expectStatus` / `expectEncoding` / `requireHeaders` / `maxTtfbMs` / `maxWireBytes`)、`smoke`。

## 6. 安全信任边界 (`security.ts`)

1. **SSRF 深度防护与 DNS IP 钉选**: 拦截 IPv4/IPv6 loopback、RFC1918 私网、link-local/云元数据 (`169.254.169.254`)、CGNAT (`100.64.0.0/10`)、IPv4-mapped IPv6、NAT64 (`64:ff9b::/96`)、6to4 与 Teredo, 通过自定义 `lookup` 钉选已校验 IP 并手动逐跳校验重定向。
2. **子进程环境净化与零 shell**: 所有派生进程经 `buildSanitizedChildEnv` 剥离 `BUN_OPTIONS` / `NODE_OPTIONS` / `LD_PRELOAD` / `DYLD_*` / `npm_config_*`, 且全部使用绝对 PATH 解析与 `shell: false`。
3. **配置原型污染与嵌套深度拦截**: 拒绝 `__proto__` / `constructor` / `prototype` 键及超过 16 层的恶意嵌套 JSON。
4. **路径隔离与输出净化**: 静态服务、模块桥接、`requireFiles` 与基线缓存目录均经 `realpathSync` + `isPathWithinRoot` 校验; 终端输出剥离 7-bit ESC (CSI/OSC/DCS/APC/PM/SOS)、8-bit C1 与 Bidi 覆写符 (`sanitizeLine`); HTML 报告严格转义防 XSS (`escapeHtml`)。
5. **LIFO 清理与收尾冻结**: `LifecycleGuard` 在退出与 `SIGINT`/`SIGTERM` 时冻结新启子进程并逆序清理本地桥接与临时 Chrome profile。

## 7. 公开可编程 API (`packages/rim/src/index.ts`)

- `runRim(options?, deps?)` / `diagnoseRim(options?, deps?)`: 主编排与只读环境/内置引擎/可选工具体检;
- `runProtoProbe` / `runH2H3MtuProbe` / `runSecProbe` / `runPerfProbe` / `runQualityProbe` / `runLoadProbe`: 五大独立可组合探针与纯函数解析器 (`parseCsp` / `auditSecurityHeaders` / `scanHtmlResources` / `parseLinkPreloadHeader` / `computeLatencyPercentiles`);
- `saveBaselineEntry` / `loadBaselineHistory` / `computeBaselineDiff` / `listBaselineHosts` / `pruneBaselineHistory` / `renderHtmlReport`: 基线水位线与自包含 HTML 报告引擎;
- `classifyIpAddress` / `resolveAndPinHost` / `isLoopbackTarget` / `ssrfHttpRequest` / `buildSanitizedChildEnv` / `LifecycleGuard` / `toSafeHostSlug` / `escapeHtml`: 安全原语;
- `classifyFindingOwner` / `buildFindingReproCommand` / `normalizeRuleFilters` / `matchesRulePattern` / `assessBorderlinePerfFailure` / `runWithPerfStabilization` / `resolveGitHeadCommit`: AI 反馈归属、单条靶向规则匹配、噪声边缘稳定与零子进程 Git 提交归因;
- `loadRimConfig` / `validateRimConfig` / `createStaticSiteServer` / `resolveChromePath` / `launchChrome` / `CdpClient` / `evaluateGateVerdict` / `RimError`: 配置、桥接、浏览器与裁定引擎。
