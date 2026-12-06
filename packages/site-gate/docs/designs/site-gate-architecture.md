# `@iyowei/site-gate` 架构、桥接与 API 面设计

> 文档类型: 产品设计
> 所属主包: `@iyowei/site-gate` (见 [主包文档入口](../README.md))

## 1. 设计目标与性能第一选型

1. **装即能用, 零额外前置工具**: 用户只需安装 `@iyowei/site-gate-cli`, 包体精确锁定 `"lighthouse": "13.7.0"` 与 `"axe-core": "4.14.1"` (0 生命周期脚本, 0 增量下载), 并内置原生 `node:tls` 协议/证书体检、原生 `node:http2` 多路复用 + HTTP/1.1 Keep-Alive 压测以及 SSRF 钉选全量链接/外链/跨页锚点扫描 (见 [ADR 0033](../adrs/0033-bundled-programmatic-lighthouse-and-bun-first-bridges.md) 与 [ADR 0036](../adrs/0036-zero-extra-install-builtin-probes-and-bundled-axe.md)); 外部 CLI (`testssl.sh`、`h2load`、`oha`、`lychee`、`axe`) 仅保留为显式可选覆盖位, `--preset full` 默认零缺失工具 `SKIP`。
2. **Bun 第一优先, Node 仅作回退**: 启动器与运行时原语一律优先走 Bun (`Bun.serve`、`Bun.file`、`Bun.write`、`Bun.sleep`), 无 Bun 时平滑回退到 Node.js (`>= 22.18.0`, `node:http` / `node:fs/promises` / 原生全局 `WebSocket`), 共享单源 TypeScript 实现 (对齐 [ADR 0006](../../../../docs/adrs/0006-dual-runtime-bun-first.md))。
3. **性能第一优先的热路径设计**:
   - **懒加载 Lighthouse**: 仅当启用 `perf` 探针时动态 `import('lighthouse')` 并缓存; `--version`、`--help`、`doctor`、`init`、`baseline` 与 `--preset quick` 零解析开销 (Bun 冷启动 ~20ms)。
   - **并发重叠与零冗余复用**: 在无头 Chrome 冷启动窗口 (`--remote-debugging-port=0` 零端口竞争直出) 并发推进 `proto` 网络探针与 Lighthouse ESM 预热; `sec` 与 `quality` 直接复用 `proto` 已采集的响应头与 HTML, 避免重复往返。
   - **零正则/低分配解析热路径**: CSP3 字符扫描解析器 (`parseCsp`)、预解析基准 URL 的单趟 HTML 资源扫描器 (`scanHtmlResources`)、零 `split` JSONL 基线扫描 (`parseBaselineJsonl`) 与零替换干净文本快路径 (`sanitizeLine` / `escapeHtml`), 均配 `packages/site-gate/bench/` 双运行时基准回归。

## 2. 桥接与本地服务体系 (`bridge.ts` / `bridge-command.ts` / `static-server.ts`)

| 优先级 | 桥接模式                   | 触发方式                                                                        | 运行机制                                                                                                                                          |
| ------ | -------------------------- | ------------------------------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------- |
| 1      | `url` (直连目标)           | 位置参数 `http(s)://...` 或 `--url` (未传 `--local`)                            | 仅校验 `http:` / `https:` 协议, 跳过本地拉起                                                                                                      |
| 2      | `local` / `module` (模块)  | `.site-gate.json` `bridge.type = "module"` 或 `--bridge <file>`                 | 先校验 `local.requireFiles` / `bridge.requireFiles` (缺失按 `requireFilesHint` 明确报错) -> 校验根目录内 -> 进程内 `Bun.serve` 挂载 `127.0.0.1:0` |
| 3      | `local` / `command` (命令) | `.site-gate.json` `local.startCommand` / `bridge.type = "command"` / `--start`  | 分配空闲端口 (支持 `port: "auto"` 与 `{port}` 占位符) + 净化子进程环境 + 无 shell 绝对 PATH 启动 + 轮询 `healthPath` + LIFO 退出清理              |
| 4      | `static` (默认静态桥接)    | `--serve-dir <dir>`、`bridge.type = "static"` 或零配置探测 `dist/web`/`dist` 等 | 内置预压缩静态服务器 (`127.0.0.1:0`, `.br`/`.gz` 协商、`ETag`/`304`、`basePath` 前缀、可选 SPA 回退与 `realpath` 越界拒收)                        |

## 3. 五大统一 `Probe` 探针模型 (ADR 0035)

所有探针统一返回 `ProbeResult` (`id / status(PASS|WARN|FAIL|WAIVED|SKIP) / durationMs / metrics / findings[] / evidence`), 按 `--preset` 编排 (`quick`: `proto+sec`; `ci`: `proto+sec+perf` 及已配置冒烟; `full`: 全量五探针), 并可通过 `--only` / `--skip` 精确裁剪:

1. **`proto` (`probe-proto.ts` + `probe-h2h3.ts`, 100% 零外依)**:
   - `raw` / `gzip` / `br` 三编码真实 `GET` 精确线缆字节对比 (支持 chunked 响应);
   - `Vary: Accept-Encoding`、`ETag`、`Last-Modified` 及带 `If-None-Match` 的 `304 Not Modified` 验证;
   - 首包预算校验 (QUIC `12 KB` / TCP IW10 `14.6 KB` + `budgets.htmlBrBytes` / `budgets.totalCriticalBrBytes` 硬门禁);
   - HTML `<link rel="preload">` 与 HTTP `Link` 预加载发现 (正确解析 `./` 与 `../`), HTML `no-cache` vs 指纹静态资产 `immutable`, `Alt-Svc` 与边缘缓存头采集;
   - 原生 Chrome CDP HTTP/2 (`--disable-quic`) vs HTTP/3 QUIC (`--enable-quic --origin-to-force-quic-on`) 路径 MTU 黑洞探针 (HTTPS 自动启用, HTTP 或无浏览器优雅 `SKIP`)。
2. **`sec` (`probe-sec.ts` + `probe-sec-tls.ts`, 100% 开箱即用 + 可选 `testssl.sh` 覆盖)**:
   - 严格 CSP3 解析 (`script-src` / `script-src-elem` 拦截裸 `'unsafe-inline'` 与 JS `'unsafe-eval'`, 放行 `'wasm-unsafe-eval'`, 区分 `style-src 'unsafe-inline'`, 审计 `frame-ancestors` / `base-uri` / `object-src` 与 `default-src` 回退);
   - 审计 `HSTS` (仅 HTTPS)、`X-Content-Type-Options`、`X-Frame-Options`、`Referrer-Policy`、`COOP`、`Permissions-Policy` 与 `Server` / `X-Powered-By` 指纹头泄漏;
   - `full` 档位 (或 `sec.checkTls: true`) 自动运行内置原生 `node:tls` 体检 (SSRF IP 钉选 + SNI, 并发探测 TLS 1.3/1.2/1.1/1.0 协议矩阵、证书链可信与剩余天数、公钥强度、弱套件与 ALPN); 显式设置 `sec.runTestssl: true` 时可额外桥接本机 `testssl.sh`。
3. **`perf` (`probe-perf.ts` + `lighthouse-gate.ts`)**:
   - 随包内置可编程 `lighthouse@13.7.0`, 支持 `--device mobile|desktop|both`、多路由、`--cold-gpu` (macOS 自动附加 Metal ANGLE)、`--cpu-slowdown`、四维评分 + 六大指标 (FCP/LCP/TBT/CLS/SI/TTFB) + 主线程长任务 (`>50ms`) + 主线程耗时拆解 Top 6 + 脚本启动耗时 Top 5 + 扣分项与 `waivers[]` (`WAIVED`) + HTML/JSON 报告落盘;
   - 预留 `PerfRunnerAdapter` 扩展接口 (`deps.perfAdapter`) 以对接 `sitespeed.io` / `Browsertime`。
4. **`quality` (`probe-quality.ts` + `probe-quality-axe.ts` + `probe-quality-links.ts` + `smoke-gate.ts`)**:
   - 默认内置零外依 Chrome CDP 运行时冒烟 & 声明式 `smoke.steps[]` E2E + HTML 同源死链 / `srcset` 与媒体标签 / 重定向链 (>2 跳) / 页内与跨页 `#anchor` 扫描;
   - `full` 档位 (或 `quality.checkExternalLinks: true` / `quality.checkAxe: true`) 自动启用内置 SSRF 钉选跨源外链扫描 (每域名限并发 2, 区分反爬 `403`/`429`) 与随包 `axe-core@4.14.1` 经原生 Chrome CDP 注入无障碍审计 (复用冒烟会话 ~85ms, 穿透严格 CSP, 支持 `waivers[]`); 外部 `lychee` / `axe` CLI 保留为显式可选覆盖。
5. **`load` (`probe-load.ts` + `probe-load-builtin.ts` + `probe-load-h2.ts`)**:
   - 仅显式开启 (`--only load` 或 `--preset full`), 按真实 DNS 解析 IP 对非回环公网目标强制要求 `--allow-load`;
   - 硬编码并发 (`<= 20`)、时长 (`<= 15s`)、总请求数 (`<= 500`) 上限且禁跟重定向; 默认内置引擎自动经 TLS ALPN 协商池化 `node:http2` 多路复用流 (`builtin-h2`) 或 `http.Agent`/`https.Agent` Keep-Alive 连接池 (`builtin-h1`), 产出 RPS、吞吐率与 TTFB/总延迟 p50/p95/p99, 保留 `oha` / `h2load` 显式覆盖。

## 4. 裁定、豁免、基线与 HTML 摘要报告

- **裁定与 `--strict` 防假绿 (`verdict.ts`, ADR 0034)**: 六态离散裁定 (`pass` / `warn` / `fail` / `waived` / `skip` / `disabled`), 命中 `waivers[]` 的规则显式展示 `WAIVED` 与理由且不阻断门禁; `--strict` 将任一 `fail`、未豁免 `skip` (`SKIP_IN_STRICT_MODE`) 或零检查 (`NO_CHECKS_EXECUTED`) 判红。
- **域名基线水位线 (`baseline.ts`)**: 存档于 `~/.cache/site-gate/<safe-host-slug>/history.jsonl`, 支持 `--save-baseline`、`--diff` 及 `baseline list|diff|prune`。
- **自包含 HTML 摘要报告 (`html-report.ts`)**: `--html <path>` 输出零外链单文件报告, 内置严格 `<meta http-equiv="Content-Security-Policy">` 并对全部动态值执行 `escapeHtml`。

## 5. 配置契约 (`.site-gate.json`)

- **发现顺序**: `--config` > `SITE_GATE_CONFIG` > `.site-gate.json` > `site-gate.config.json` > `.site-gaterc.json` > `package.json#siteGate`。
- **核心字段**: `name`、`baseUrl` / `url`、`routes[]`、`preset`、`devices[]`、`outDir`、`local` (`requireFiles[]` / `requireFilesHint` / `startCommand[]` / `port` / `healthPath` / `startupTimeoutMs` / `env`)、`bridge`、`budgets` (`htmlBrBytes` / `totalCriticalBrBytes` / `lighthouse`)、`waivers[]` (`{ ruleId, reason, probe? }`)、`proto`、`sec`、`quality`、`load`、`http`、`smoke`。

## 6. 安全信任边界 (`security.ts`)

1. **SSRF 深度防护与 DNS IP 钉选**: 拦截 IPv4/IPv6 loopback、RFC1918 私网、link-local/云元数据 (`169.254.169.254`)、CGNAT (`100.64.0.0/10`)、IPv4-mapped IPv6、NAT64 (`64:ff9b::/96`)、6to4 与 Teredo, 通过自定义 `lookup` 钉选已校验 IP 并手动逐跳校验重定向。
2. **子进程环境净化与零 shell**: 所有派生进程经 `buildSanitizedChildEnv` 剥离 `BUN_OPTIONS` / `NODE_OPTIONS` / `LD_PRELOAD` / `DYLD_*` / `npm_config_*`, 且全部使用绝对 PATH 解析与 `shell: false`。
3. **配置原型污染与嵌套深度拦截**: 拒绝 `__proto__` / `constructor` / `prototype` 键及超过 16 层的恶意嵌套 JSON。
4. **路径隔离与输出净化**: 静态服务、模块桥接、`requireFiles` 与基线缓存目录均经 `realpathSync` + `isPathWithinRoot` 校验; 终端输出剥离 7-bit ESC (CSI/OSC/DCS/APC/PM/SOS)、8-bit C1 与 Bidi 覆写符 (`sanitizeLine`); HTML 报告严格转义防 XSS (`escapeHtml`)。
5. **LIFO 清理与收尾冻结**: `LifecycleGuard` 在退出与 `SIGINT`/`SIGTERM` 时冻结新启子进程并逆序清理本地桥接与临时 Chrome profile。

## 7. 公开可编程 API (`packages/site-gate/src/index.ts`)

- `runSiteGate(options?, deps?)` / `diagnoseSiteGate(options?, deps?)`: 主编排与全量 7 类工具只读体检;
- `runProtoProbe` / `runH2H3MtuProbe` / `runSecProbe` / `runPerfProbe` / `runQualityProbe` / `runLoadProbe`: 五大独立可组合探针与纯函数解析器 (`parseCsp` / `auditSecurityHeaders` / `scanHtmlResources` / `parseLinkPreloadHeader` / `computeLatencyPercentiles`);
- `saveBaselineEntry` / `loadBaselineHistory` / `computeBaselineDiff` / `listBaselineHosts` / `pruneBaselineHistory` / `renderHtmlReport`: 基线水位线与自包含 HTML 报告引擎;
- `classifyIpAddress` / `resolveAndPinHost` / `isLoopbackTarget` / `ssrfHttpRequest` / `buildSanitizedChildEnv` / `LifecycleGuard` / `toSafeHostSlug` / `escapeHtml`: 安全原语;
- `loadSiteGateConfig` / `validateSiteGateConfig` / `createStaticSiteServer` / `resolveChromePath` / `launchChrome` / `CdpClient` / `evaluateGateVerdict` / `SiteGateError`: 配置、桥接、浏览器与裁定引擎。
