# ADR 0036: 零额外安装内置/随包全量探针引擎 (TLS / HTTP/2 压测 / 全链扫描 / 随包 axe-core)

> **状态**: 已接受 (Accepted)
> **日期**: 2026-12-06
> **决策者**: 沈委
> **标签**: [产品, 架构, 性能, 安全]
> **影响范围**: [packages/site-gate, packages/site-gate-cli]

## 上下文与问题

在 [ADR 0033](0033-bundled-programmatic-lighthouse-and-bun-first-bridges.md) 与 [ADR 0035](0035-five-probe-unified-model-and-ssrf-pinning.md) 落地后, `lighthouse` 已实现「装完 `site-gate` 即用, 零额外全局安装」, 但 `full` 档位下仍有四项能力依赖外部命令行工具:

1. **深度 TLS 体检依赖 `testssl.sh`**: 外部 bash 脚本需手动安装且单次执行耗时 15–45 秒, 在 Windows 上支持极差, 缺失时仅返回 `SKIP`。
2. **HTTP/2 并发压测依赖 `h2load` / `oha`**: 原内置 `runBuiltinLoad` 每次请求新建独立 HTTP/1.1 短连接, 无法复用 TCP/TLS 连接池或发起真实 HTTP/2 多路复用流。
3. **跨源外链与全标签扫描依赖 `lychee`**: 原内置链接扫描仅覆盖同源 `<a>`/`<link>`/`<img>`/`<script>`, 不扫描 `srcset`/媒体/跨页 `#anchor` 与跨源外链。
4. **独立 WCAG 无障碍审计依赖 `@axe-core/cli` (`axe`)**: 需用户额外全局安装 `@axe-core/cli` 与对应版本 `chromedriver`, 耗时且极易因浏览器版本漂移报错。

用户明确提出: 如果终端用户装完 `site-gate` 还要各自手工装 `testssl.sh`、`h2load`、`lychee`、`axe`, 使用门槛会极高; 应当像内置可编程 `lighthouse` 一样做到全能力开箱即用。

## 放弃掉的替代方案

**[方案 A: 仅保留外部二进制适配器, 在 `doctor` 中提供安装指引并在缺失时 `SKIP`]**

放弃理由: 终端用户在 macOS / Linux / Windows 上需跨 Homebrew / Scoop / Cargo / npm 安装四五个异构工具, 与「安装 `site-gate` 即享完整站点质量门禁」的产品定位相悖; `--preset full` 在默认机器上产出大量 `SKIP`, 体验割裂。

**[方案 B: 在 `postinstall` 钩子自动下载外部原生二进制]**

放弃理由: 仓内 `install.sh` / `install.ps1` 与 `smoke:install` 严守 `--ignore-scripts` 沙箱安全策略 (见 [ADR 0029](../../../../docs/adrs/0029-unified-installer-and-homebrew-distribution.md)), 禁止生命周期脚本与安装期外网下载, 且增加跨平台供应链与杀软误报风险。

**[方案 C: 额外引入 `puppeteer`、`playwright`、`autocannon` 等大型第三方依赖]**

放弃理由: `site-gate` 已具备零外依原生 WebSocket `CdpClient`、`node:tls`、`node:http2` 与 `ssrfHttpRequest` 底座, 引入重型封装库只会膨胀依赖树与冷启动开销, 违背性能第一原则。

## 决策与理由

按「运行时原生能力优先 + 零增量随包依赖」原则, 将四项能力全部升级为开箱即用的内置/随包主引擎, 外部 CLI 退居显式可选覆盖位:

1. **内置原生 `node:tls` TLS 协议矩阵与证书体检引擎 (`probe-sec-tls.ts` + `probe-sec-tls-eval.ts`)**:
   - 经 `resolveAndPinHost` 钉选已校验 IP 并透传 SNI (消除 DNS Rebinding TOCTOU), 并发探测主握手 + `TLSv1.3` / `TLSv1.2` / `TLSv1.1` / `TLSv1` 协议矩阵 (在 Node OpenSSL 3 遇 `ERR_SSL_NO_PROTOCOLS_AVAILABLE` 时自动以 `DEFAULT@SECLEVEL=0` 重试旧协议握手, 准确区分服务端拒收与客户端禁用)。
   - 完整审计证书链可信度、主机名匹配 (`ERR_TLS_CERT_ALTNAME_INVALID`)、生效/过期天数 (`< 7` 天 `FAIL`, `< 30` 天 `WARN`)、公钥强度 (RSA `< 2048` / EC `< 224`)、弱加密套件与 ALPN (`h2` / `http/1.1`), 典型耗时 ~150–400ms (比 `testssl.sh` 快 ~50x), 0 外部依赖, 三端一致。
2. **内置原生 `node:http2` 多路复用 + HTTP/1.1 Keep-Alive 连接池压测引擎 (`probe-load-h2.ts` + `probe-load-builtin.ts`)**:
   - 对 HTTPS 目标先经 SSRF IP 钉选 TLS ALPN 探测, 协商 `h2` 时启用池化 `node:http2` 并发多路复用流 (`builtin-h2`); HTTP 或仅支持 HTTP/1.1 目标启用带钉选 `lookup` 的 `http.Agent` / `https.Agent` keep-alive 连接池 (`builtin-h1`), 并在 `finally` 彻底销毁连接防事件循环泄漏。
   - 保持硬编码上限 (并发 `<= 20`、时长 `<= 15s`、总请求 `<= 500`、禁跟重定向、`--allow-load` 公网护栏), 额外产出 `protocol`、`ttfbP50Ms` / `ttfbP95Ms`、`totalBytes` 与 `throughputBytesPerSec`。
3. **内置全标签/跨页锚点/SSRF 外链扫描引擎 (`html-scan.ts` + `probe-quality-links.ts` + `probe-quality-link-eval.ts`)**:
   - 扩展 `html-scan.ts` 支持 `parseSrcsetUrls` (兼容 URL 内逗号与 `1x`/`800w` 描述符)、`<source>`、`<video src/poster>`、`<audio>`、`<iframe>`、`<area>` 与 `<link rel="icon|manifest|canonical">` (保持非资源标签零对象分配快路径)。
   - `probe-quality-links.ts` 新增跨页同源 `#anchor` 校验与 `full` 档位跨源外链扫描: 外链强制 `allowLoopback: false` SSRF 钉选 (即便主站为本地 `127.0.0.1` 也严禁外链探测内网/云元数据)、单域名并发上限 2、将反爬/限流状态码 (`403`/`429`/`999`) 明确归类为 `rateLimited` 防误报红灯。
4. **随包精确锁定 `axe-core@4.14.1` 经原生 Chrome CDP 注入审计 (`probe-quality-axe.ts`)**:
   - `lighthouse@13.7.0` 已依赖 `axe-core@4.14.1` (0 生命周期脚本, 0 传递依赖)。在 `@iyowei/site-gate` 与 `@iyowei/site-gate-cli` 显式声明 `"axe-core": "4.14.1"` 并以 `--external axe-core` 保持包体轻盈, 磁盘增量 **0 字节**。
   - 懒读取并内存缓存 `axe-core/axe.min.js`, 经 `CdpClient` `Runtime.evaluate` 注入执行 (实测天然穿透严格 `script-src 'self'` CSP); 在 `quality` 同时启用 CDP 冒烟时通过 `afterSmokeHook` 复用同一已就绪 Chrome 会话执行 (额外耗时 ~85ms, 零二次启动浏览器), 违规规则直接以规则 ID 接入 `waivers[]`。
5. **外部 CLI 保持显式可选覆盖与透明 `doctor` 体检**:
   - `site-gate doctor` 同时展示 `axeCore` 与 `builtins.{tls,load,links,axe}` 就绪状态, 并在可选外部适配器 (`testssl` / `h2load` / `oha` / `lychee` / `axe`) 旁标明已由对应内置/随包引擎兜底; 外部工具仅在用户显式配置 (`sec.runTestssl`、`quality.runLychee`、`load.runner`) 时调用, `--preset full` 默认零缺失工具 `SKIP`。

## 后果与权衡取舍

**正面收益**:

- 终端用户只需安装 `site-gate` 单一工具, 无需手工安装任何外部 CLI 即可在 macOS / Linux / Windows 全三端直接运行完整 `--preset full` (含 TLS 协议与证书、HTTP/2 压测、跨页锚点与外链、WCAG `axe-core` 无障碍、Lighthouse 与 H2/H3 MTU);
- 零额外 npm 安装体积与 0 生命周期脚本, 100% 兼容仓内 `--ignore-scripts` 沙箱装包与 `smoke:install` 冒烟;
- 内置 `node:tls` (~200ms) 与同会话 CDP `axe-core` (~85ms) 较外部 `testssl.sh` / `@axe-core/cli` 提速一个数量级以上, 且全部统一纳入 SSRF IP 钉选与 `LifecycleGuard` 清理边界。

**代价与边界**:

- 内置 `node:tls` 聚焦生产最关键的协议矩阵 (TLS 1.0–1.3)、证书链/域名/有效期、公钥强度、弱加密套件与 ALPN, 不试图复刻 `testssl.sh` 上百项历史 CVE 专项探测 (重度合规穿透需求仍可经 `sec.runTestssl: true` 桥接本机 `testssl.sh`);
- `axe-core` 与 `perf`/`h2h3`/`smoke` 仍依赖宿主机任意可用的 Chrome / Chromium / Edge 浏览器。

## 关联引用

- 内置可编程 Lighthouse 与 Bun 优先桥接: [ADR 0033](0033-bundled-programmatic-lighthouse-and-bun-first-bridges.md)
- strict 防假绿 SKIP 策略与 `--lang` 锁定: [ADR 0034](0034-strict-anti-false-green-skip-and-lang-lock.md)
- 五大统一探针模型与 DNS IP 钉选防 SSRF: [ADR 0035](0035-five-probe-unified-model-and-ssrf-pinning.md)
- `site-gate` 架构与 API 面设计: [架构、桥接与 API 面设计](../designs/site-gate-architecture.md)
