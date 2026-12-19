# `@iyowei/rim`

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/rim)](https://www.npmjs.com/package/@iyowei/rim)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/rim)](https://www.npmjs.com/package/@iyowei/rim)
![node](https://img.shields.io/node/v/%40iyowei%2Frim)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

[English](https://github.com/iyowei/clis/blob/main/packages/rim/README.md) | **中文**

`@iyowei/rim` 是 `rim` 网站体检与上线门禁的核心可编程 API 主包 (Bun 优先, 支持 Node.js `>= 22.18.0` 平滑回退, 零副作用导出 `sideEffects: false`)。

如果你只需要命令行体验, 直接看 CLI 包 [`@iyowei/rim-cli`](https://github.com/iyowei/clis/blob/main/packages/rim-cli/README.zh-CN.md)。

## 安装

```shell
bun add @iyowei/rim
npm install @iyowei/rim
```

## 分层能力设计

### 第一层: 开箱内置引擎 (随包就绪, 零额外全局工具)

调用 `runRim()` 即可统一驱动五大探针 (各自返回标准 `ProbeResult`), 全部内置能力装完即用:

- **`proto` (协议、压缩与首包预算)**: `raw` / `gzip` / `br` 真实线缆字节对比、`http.routes[].maxWireBytes` 单路由线缆字节预算、`Vary: Accept-Encoding` / `ETag` / `304` 验证、QUIC (`12 KB`) / TCP IW10 (`14.6 KB`) 与自定义首包预算、预加载发现、以及原生 Chrome CDP HTTP/2 vs HTTP/3 (QUIC) 路径 MTU 探测。
- **`sec` (安全头、CSP3 与原生 TLS)**: 严格 CSP3 策略审计 (独立校验 `script-src`/`script-src-elem`/`script-src-attr` 与 `style-src`/`style-src-elem`/`style-src-attr`, 拦截裸 `'unsafe-inline'` 与 JS `'unsafe-eval'`, 放行 `'wasm-unsafe-eval'`; 当脚本与 `style-src-elem` 已收敛且仅保留 `style-src-attr 'unsafe-inline'` 时不再误报宽泛 `sec:csp-style-unsafe-inline`), `waivers[]` 对 WARN/FAIL 统一置 `WAIVED` 并从 `secWarnings` 扣除, 核心安全响应头与指纹头检查, 以及内置原生 `node:tls` 协议矩阵 (TLS 1.0-1.3)、证书链/有效期、弱密钥/弱套件与 ALPN 体检。
- **`perf` (Lighthouse 性能)**: 随包锁定并按需懒加载 `lighthouse@13.7.0`, 支持多设备、多路由、分端阈值覆盖 (`perf.mobile` / `perf.desktop`)、显式可选 `siteProfile` (`landing` 缺省最严 | `app` | `docs-spa`, 绝不自动降标并写入 `report.siteProfile` 与 `report.runtime.profile`)、`--cold-gpu`、长任务、主线程拆解、面向 AI 的结构化根因诊断 (`lcpElement`、Top 5 `opportunities`、`deprecations`、`consoleErrors`)、规则豁免 (`WAIVED`) 与自定义 `PerfRunnerAdapter`。
- **`quality` (冒烟、全链扫描与无障碍)**: 原生 Chrome CDP 运行时冒烟与声明式 E2E 步骤、内置同源/外链/`srcset`/媒体/重定向链/跨页 `#anchor` 扫描, 以及随包 `axe-core@4.14.1` 经 CDP 注入的 WCAG 无障碍审计 (穿透严格 CSP)。
- **`load` (受控并发压测)**: 内置自动协商 ALPN 的 `node:http2` 多路复用流 + HTTP/1.1 Keep-Alive 连接池压测, 内置硬编码上限 (并发 `<= 20`、时长 `<= 15s`、总请求 `<= 500`, 禁跟重定向, 公网目标强制 `allowLoad: true`)。

### 第二层: 可选外部工具覆盖 (缺失零影响)

当需要更深度的专项扫描或替换默认引擎时, 才按需在配置里显式开启外部工具, 未安装时对默认全量体检无任何影响:

- `testssl.sh` (`sec.runTestssl: true`): 深度历史 TLS CVE 与合规扫描。
- `oha` / `h2load` (`load.runner: "oha" | "h2load"`): 外部原生压测引擎。
- `lychee` (`quality.runLychee: true`): 大规模站点外链并发扫描。
- `axe` (`quality.runAxe: true`): 外部独立版 `@axe-core/cli`。

## 工程底座与安全护栏

- **SSRF 与重定向防线**: DNS 解析后 IP 钉选 (阻断回环、私网、云元数据、CGNAT、NAT64 等保留段) + 手动逐跳重定向校验 + 4 MiB 解压防炸弹上限。
- **`strict` 防假绿**: 拦截阈值不达标、缺失分数 (`null`)、意外 `SKIP`、`runtimeError` 与零检查空跑, 支持显式 `waivers[]` 豁免。
- **AI 友好反馈与快速复测**: 每条发现与裁定自带结构化 `owner` 归属与最小可复制 `repro` 命令; `rules` (`--rule <id>`) 自动裁剪最小探针与子阶段实现秒级靶向复测; `noiseRetries` (`--noise-retries <0-5>`) 仅对性能边缘噪声触发严格串行稳定重跑, 绝不掩盖确定性失败。
- **确定性运行治理**: 子进程环境净化 (`buildSanitizedChildEnv`)、LIFO 清理栈 (`LifecycleGuard`)、按域名历史水位线 (附 `gitCommit` 与 `runtime` 归因, `~/.cache/rim/<host>/history.jsonl`) 与严格 XSS 转义单文件 HTML 摘要报告 (`renderHtmlReport`)。

## 可编程调用

```ts
import { diagnoseRim, runRim } from '@iyowei/rim';

const doctor = diagnoseRim({ locale: 'zh' });
console.log(doctor.runtime, doctor.lighthouse.version, doctor.builtins);

const report = await runRim({
  url: 'https://example.com',
  preset: 'ci',
  devices: ['mobile'],
  only: ['proto', 'sec', 'perf'],
  strict: true,
  writeReports: false,
  locale: 'zh',
});
console.log(
  report.passed,
  report.probes.map((p) => `${p.id}:${p.status}`),
);
```

## 文档

- 命令行工具包: [`@iyowei/rim-cli`](https://github.com/iyowei/clis/blob/main/packages/rim-cli/README.zh-CN.md)
- 产品架构设计与决策记录 (ADR 0033-0036): [packages/rim/docs](https://github.com/iyowei/clis/tree/main/packages/rim/docs/README.md)
- 外部验证器 JSON 协议 v1 与多领域路线图 (ROADMAP): [verifier-protocol-and-roadmap.md](https://github.com/iyowei/clis/blob/main/packages/rim/docs/designs/verifier-protocol-and-roadmap.md)
