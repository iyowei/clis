# `@iyowei/rim-cli`

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/rim-cli)](https://www.npmjs.com/package/@iyowei/rim-cli)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/rim-cli)](https://www.npmjs.com/package/@iyowei/rim-cli)
![node](https://img.shields.io/node/v/%40iyowei%2Frim-cli)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

[English](https://github.com/iyowei/clis/blob/main/packages/rim-cli/README.md) | **中文**

`rim` 是一个开箱即用的网站黑盒体检与上线门禁命令行工具 (Bun 优先, 支持 Node.js `>= 22.18.0` 平滑回退)。

你只需要装一个 `rim`, 协议压缩、安全头与 TLS、Lighthouse 性能、运行时冒烟、死链与锚点、无障碍审计和受控并发压测就全部就绪, 无需额外全局安装其他检测工具 (浏览器类探针直接复用本机已有的 Chrome / Chromium / Edge)。如果要在代码或脚本里直接调用引擎, 请看核心 API 包 [`@iyowei/rim`](https://github.com/iyowei/clis/blob/main/packages/rim/README.zh-CN.md)。

## 安装

### 1. Homebrew (macOS / Linux)

通过官方 Tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) 安装, 自动关联 Homebrew `bun` 运行时并自带纯 JS 离线打包好的 `lighthouse` 与 `axe-core` (零额外安装):

```shell
brew install iyowei/tap/rim
```

### 2. 一键脚本安装 (macOS / Linux / Windows, 无需预装 Node / Bun)

```shell
# macOS / Linux
curl -fsSL https://raw.githubusercontent.com/iyowei/clis/main/packages/rim-cli/install.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/iyowei/clis/main/packages/rim-cli/install.ps1 | iex
```

### 3. 包管理器全局安装或免安装试跑

```shell
bun install -g @iyowei/rim-cli
npm install -g @iyowei/rim-cli
bunx @iyowei/rim-cli --help
```

## 快速上手

```shell
# 1. 在项目目录直接运行: 自动读 .rim.json 或探测本地构建目录并跑默认 ci 门禁
rim

# 2. 零浏览器极速体检公网站点 (协议、压缩、缓存、安全头与 CSP3)
rim https://example.com --preset quick

# 3. CI 严格门禁 (不达标、出现意外 SKIP 或零检查均返回退出码 1)
rim --preset ci --strict

# 4. 完整五探针体检 (单端 mobile, 不落盘 Lighthouse 报告, 公网压测须带 --allow-load)
rim https://example.com --preset full --allow-load --device mobile --no-report

# 5. 保存历史基线、对比回归变化并导出单文件 HTML 报告
rim https://example.com --preset quick --save-baseline --diff --html report.html

# 6. 只读检查运行时、本机浏览器、内置引擎与可选扩展工具状态
rim doctor

# 7. 在当前目录生成起步配置 .rim.json
rim init --yes
```

## 三档预设怎么选 (`--preset`)

- **`quick`**: 零浏览器极速体检, 只跑 `proto` + `sec` (几秒完成, 适合发版后快速复核)。
- **`ci`** (默认): 上线前常规门禁, 跑 `proto` + `sec` + `perf`, 如果配置了冒烟则一并跑 `quality`。
- **`full`**: 全链路深度体检, 五个探针全开 (包含内置 TLS 矩阵、跨源外链、随包 `axe-core` 无障碍与受控压测)。

也可以用 `--only <list>` 或 `--skip <list>` 按需组合单个探针 (`proto,sec,perf,quality,load`), 或用 `--rule <id>` (支持重复或逗号分隔) 秒级单条靶向复测单规则, 设备档位独立用 `--device <mobile|desktop|both>` 控制。

## 第一层: 开箱内置检测 (只装 `rim`, 零额外安装)

以下全部检测项在安装 `rim` 后即可直接运行, 不依赖任何第三方全局 CLI。

### 1. `proto` (协议、压缩、缓存与首包体积)

- **状态码与首字节耗时**: 核验入口 HTTP `200` 状态码与可选 `TTFB` 上限。
- **三编码真实线缆字节**: 分别发 `identity`、`gzip`、`br` 真实请求, 精确计量压缩后的线缆字节 (即使响应为 `chunked` 也能准确测量), 未开压缩或缺少 Brotli 时提醒。
- **缓存与条件验证**: 检查 `Vary: Accept-Encoding`、`ETag` / `Last-Modified`、`Cache-Control` (HTML 误设 `immutable` 或缺失 `Cache-Control` 时告警), 并实发 `If-None-Match` 验证 `304 Not Modified`。
- **首包预算与预加载**: 对照 QUIC (`12 KB`) 与 TCP IW10 (`14.6 KB`) 首包基线以及配置中的 `htmlBrBytes` / `totalCriticalBrBytes` 预算, 自动识别 HTML `<link rel="preload">` 与 HTTP `Link` 头预加载资源并汇总体积。
- **单路由线缆字节预算**: `http.routes[].maxWireBytes` 对 API/SSE 水合接口 (如 `/api/summary`、`/api/history?range=14d&format=col2`) 按真实线缆字节 (含 `gzip` / `br` 压缩体积) 设置硬上限。
- **HTTP/2 与 HTTP/3 (QUIC) 路径 MTU 探测**: 针对 HTTPS 站点在 `ci`/`full` 档位下用本机 Chrome 分别测试 H2 与 H3 加载, 捕捉 QUIC 路径 MTU 黑洞与协商回退。

### 2. `sec` (安全响应头、CSP3 与原生 TLS)

- **CSP3 策略审计**: 解析单条或多条逗号分隔的 `Content-Security-Policy`, 独立校验 `script-src`/`script-src-elem`/`script-src-attr` 与 `style-src`/`style-src-elem`/`style-src-attr`, 拦截裸 `'unsafe-inline'` 与 JS `'unsafe-eval'`, 放行 WebAssembly 所需的 `'wasm-unsafe-eval'`; 当脚本已零 `'unsafe-inline'`/零 `'unsafe-eval'` 且 `style-src-elem` 已收敛, 仅因组件内联 `style="..."` 保留 `style-src-attr 'unsafe-inline'` 时不再误报宽泛的 `sec:csp-style-unsafe-inline` 告警; 同步检查 `frame-ancestors`、`base-uri` 与 `object-src 'none'`。命中 `waivers[]` 的 WARN 规则同样置为 `WAIVED` 并从 `secWarnings` 中扣除。
- **核心安全响应头**: 检查 `HSTS` (仅 HTTPS, 低于 180 天告警)、`X-Content-Type-Options: nosniff`、`X-Frame-Options`、`Referrer-Policy`、`COOP`、`Permissions-Policy`。
- **服务端指纹头防泄漏**: 检测 `Server`、`X-Powered-By` 等冗余指纹头 (支持按需自定义 `forbidHeaders`)。
- **内置原生 TLS 体检 (`node:tls`)**: `full` 档位 (或配置 `sec.checkTls: true`) 自动启用; 并发探测 TLS `1.3` / `1.2` / `1.1` / `1.0` (仍开 1.0/1.1 直接判红), 校验信任链、域名匹配、证书剩余天数 (`< 7` 天判红, `< 30` 天告警)、公钥强度 (`RSA >= 2048` / `EC >= 224`)、弱加密套件与 ALPN (`h2` / `http/1.1`)。

### 3. `perf` (Lighthouse 性能与 Web Vitals)

- **随包内置 `lighthouse@13.7.0`**: 进程内懒加载执行 (不跑 `perf` 时零加载开销), 支持 `mobile` / `desktop` / `both` 与多路由 (`--path`)。
- **四维评分、分端门槛与显式 `siteProfile`**: 检查 Performance、Accessibility、Best Practices、SEO 分数门槛及 FCP、LCP、TBT、CLS、SI、TTFB。支持按设备拆分门槛 (`.rim.json` 中的 `perf.mobile` / `perf.desktop` 或 CLI `--mobile-min-perf` / `--desktop-min-perf` / `--mobile-max-long-tasks` / `--desktop-max-long-tasks`), 以及显式可选的 `--site-profile` (`landing` 缺省最严 | `app` | `docs-spa`, 仅显式声明生效并写入报告 `siteProfile` 与 `runtime.profile`, 绝不自动降标)。
- **主线程与 AI 友好根因诊断**: 统计主线程长任务 (`> 50ms`)、主线程耗时拆解、脚本启动耗时 Top 列表, 并在 `--json` 与终端摘要中直接提炼 `lcpElement` (DOM selector / nodeLabel / TTFB / renderDelay)、`opportunities` Top 5 (`unminified-javascript` / `unused-javascript` / `cache-insight` / `render-blocking-insight` 的 URL 与 `wastedBytes`)、以及 `deprecations` 与 `consoleErrors` 的原因、API 名称与 `sourceCodeLocation` (URL + 行列号); 支持 `--cold-gpu`、`--cpu-slowdown` 与 `--noise-retries <0-5>` (默认 `1`) 对性能噪声边缘失败做严格串行稳定重跑 (绝不掩盖确定性失败)。
- **透明规则豁免**: 命中配置中 `waivers[]` 的规则会明文标记 `WAIVED` 并附带理由, 不阻断门禁。

### 4. `quality` (运行时冒烟、全量链接与无障碍)

- **Chrome CDP 运行时冒烟**: 默认检查页面零未捕获异常、零 `console.error`、零失败同源请求; 支持在配置里声明交互步骤 (`viewport` / `navigate` / `waitUntil` / `click` / `setValue` / `assert`)。
- **内置全量链接与锚点扫描**: 扫描同源 `<a>`、`<img>`、`<script>`、`<link>`、`srcset`、音视频与 `<iframe>` 资源, 识别死链、超过 2 跳的重定向链, 以及页内与跨页 `#anchor` 失效; 在 `full` 档位 (或 `quality.checkExternalLinks: true`) 下同步探测跨源外链 (每域名限并发 2, 区分反爬 `403`/`429`, 严禁外链回打内网/回环)。
- **随包 `axe-core@4.14.1` 无障碍审计**: `full` 档位 (或 `quality.checkAxe: true`) 自动通过原生 Chrome CDP 注入执行 (穿透严格 CSP, 复用冒烟会话无二次启动), 违规规则可直接接入 `waivers[]`。

### 5. `load` (受控短时并发压测)

- **显式开启与公网护栏**: 仅在 `--only load` 或 `--preset full` 时启用; 针对非本机回环的公网目标必须显式附加 `--allow-load` 才会发压测流量。
- **内置原生 `node:http2` + Keep-Alive 引擎**: 对 HTTPS 目标自动探测 ALPN, 支持 `h2` 时启用池化 HTTP/2 多路复用流, 否则使用 HTTP/1.1 Keep-Alive 连接池, 产出 RPS、吞吐率、状态码分布以及 TTFB / 总延迟的 `p50` / `p95` / `p99`。
- **代码级硬上限**: 并发 `<= 20`、时长 `<= 15s`、总请求 `<= 500`, 禁止自动跟随重定向, 防止误操作打爆线上服务。

## 第二层: 可选外部工具增强 (不装完全不影响使用)

日常开发和 CI 完全不需要装下面这些工具, 上面第一层已经全部内置了等价能力。只有在需要更深度的专项扫描或想横向对比引擎时, 才按需安装并通过配置显式开启 (跑 `rim doctor` 可随时查看状态与安装命令):

- **`testssl.sh`** (配置 `sec.runTestssl: true`): 需要对历史 TLS CVE 和合规细节做穷举扫描时使用。
- **`oha` / `h2load`** (配置 `load.runner: "oha" | "h2load"`): 需要用独立 Rust/C 压测器对比或替代内置 `node:http2` 压测引擎时使用。
- **`lychee`** (配置 `quality.runLychee: true`): 单个站点有海量外链、需要更高并发扫描时使用。
- **`axe` (`@axe-core/cli`)** (配置 `quality.runAxe: true`): 团队流水线明确锁定外部独立版 axe CLI 时使用。

## 目标来源与本地桥接

- **审计线上地址**: 直接传 `http(s)://...` (例如 `rim https://example.com`), 跳过本地启动。
- **自动读取配置**: 按 `--config` > `RIM_CONFIG` > `.rim.json` > `rim.config.json` > `.rimrc.json` > `package.json#rim` 依次发现。
- **零配置本地静态服务与智能 `rim init`**: 无配置文件时按序自动查找 `dist/web`、`dist`、`storybook-static`、`.vitepress/dist`、`docs/.vitepress/dist`、`build`、`out`、`_site`、`site`、`public`、`.` 中的 `index.html`, 在 `127.0.0.1:0` 拉起支持 `.br`/`.gz` 和 `304` 的静态服务 (也可用 `--serve-dir` 指定)。当 `rim init` 探测到 `package.json#scripts.serve` 或 `preview` 且无静态目录或存在自定义服务/安全头信号 (如 `serve.ts`、`_headers`) 时, 优先生成 `bridge.type: "command"` 配置建议, 避免通用静态服务测出与真实服务不一致的响应头/CSP。
- **动态应用桥接**: 支持进程内模块挂载 (`--bridge` / `bridge.type = "module"`) 与任意语言启动命令 (`--start` / `bridge.type = "command"`), 退出或 `Ctrl+C` 时自动逆序清理全部子进程。

## 基线、报告与 CLI 约定

- **基线水位线**: 存档在 `~/.cache/rim/<host>/history.jsonl` (附 `gitCommit` 与 `runtime` 归因), 支持 `--save-baseline`、`--diff` 以及 `rim baseline list|diff|prune`。
- **AI 友好反馈字段**: 每条发现与裁定附带结构化 `owner` 归属 (`app-code` | `edge-config` | `infra-tls` | `third-party` | `test-env`) 与最小可复制 `repro` 复测命令 (`rim ... --only <probe> --rule <id>`)。
- **单文件摘要报告**: 传 `--html <path>` 输出零外链、严格转义的单文件 HTML 报告。
- **环境变量**: `RIM_CONFIG` (配置路径)、`RIM_CHROME_PATH` / `CHROME_PATH` (浏览器路径)、`RIM_LANG` / `CLIS_LANG` (显示语言)、`RIM_NO_COLOR` / `NO_COLOR` (禁用颜色)。
- **语言与 JSON 契约**: 语言参数唯一锁定 `--lang <system|en|zh>` (拒绝 `--locale`); 全部命令支持 `--json`, 输出确定性 `{ ok: true, ... }` 或 `{ ok: false, error: { code, message } }`。
- **内置维护命令**: 支持 `rim lang [system|en|zh]`、`rim update [--check]`、`rim uninstall [--dry-run]`。

## 延伸文档

- CLI 命令面、选项与 JSON 契约: [packages/rim-cli/docs](https://github.com/iyowei/clis/tree/main/packages/rim-cli/docs/README.md)
- 可编程 API 与架构决策 (ADR 0033-0036): [`@iyowei/rim`](https://github.com/iyowei/clis/blob/main/packages/rim/README.zh-CN.md)
- 外部验证器 JSON 协议 v1 与多领域路线图 (Web 专属边界与未来原生 App / 嵌入式 HIL 兄弟工具规划): [verifier-protocol-and-roadmap.md](https://github.com/iyowei/clis/blob/main/packages/rim/docs/designs/verifier-protocol-and-roadmap.md)
