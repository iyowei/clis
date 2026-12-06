# `@iyowei/site-gate`

[English](https://github.com/iyowei/clis/blob/main/packages/site-gate/README.md) | **中文**

面向个人站长、独立开发者与 AI Agent 的全链路黑盒站点体检与上线门禁可编程 API 主包 (Bun 第一优先, 支持 Node.js `>= 22.18.0` 平滑回退), 基于五大统一探针 (`proto` / `sec` / `perf` / `quality` / `load`)、随包锁定的可编程 Lighthouse、原生 Chrome CDP H2/H3 MTU 与冒烟引擎、DNS IP 钉选防 SSRF 客户端、规则豁免 (`WAIVED`)、按域名基线水位线与自包含 HTML 摘要报告构建。

## 核心能力

- **五大统一探针 (零额外工具安装)**: `proto` (raw/gzip/br 三编码、304、QUIC/IW10 与显式首包预算、预加载、H2 vs H3 路径 MTU 黑洞)、`sec` (CSP3 规则、安全响应头、指纹头泄漏、内置原生 `node:tls` 协议/证书/弱套件体检与可选 `testssl.sh`)、`perf` (内置 `lighthouse@13.7.0`、`--cold-gpu`、长任务、规则豁免与 `PerfRunnerAdapter`)、`quality` (CDP 冒烟与声明式 E2E、内置同源/外链/`srcset`/跨页锚点扫描、随包 `axe-core@4.14.1` 原生 CDP 无障碍审计与可选 `lychee`/`axe`)、`load` (内置 `node:http2` 多路复用 + HTTP/1.1 Keep-Alive 受控压测与可选 `oha`/`h2load`)。
- **零全局额外工具前置安装**: 随包精确锁定 `lighthouse@13.7.0` 与 `axe-core@4.14.1` 并在需要时懒加载复用, 搭配内置 `node:tls` / `node:http2` 引擎, 非审计调用零解析开销。
- **Bun 第一优先, Node 回退**: Bun 下走原生 `Bun.serve` / `Bun.file` / `Bun.write`, Node `>= 22.18.0` 下平滑降级 `node:http` 与原生全局 `WebSocket`。
- **深度安全边界**: DNS IP 钉选防 SSRF 与 DNS Rebinding、手动逐跳重定向校验、子进程环境净化、原型污染与嵌套深度拦截、8-bit C1/ANSI 终端净化与严格 HTML XSS 转义。
- **`--strict` 防假绿与源头原生双语 (`zh` / `en`)**: 拦截缺失得分 (`null`)、意外 `skip`、`runtimeError` 与零检查空跑, 支持透明的 `WAIVED` 规则豁免。

## 可编程调用

```ts
import { diagnoseSiteGate, runSiteGate } from '@iyowei/site-gate';

const doctor = diagnoseSiteGate({ locale: 'zh' });
console.log(doctor.runtime, doctor.lighthouse.version, doctor.adapters);

const report = await runSiteGate({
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

- 命令行工具包: [`@iyowei/site-gate-cli`](https://github.com/iyowei/clis/tree/main/packages/site-gate-cli#readme)
- 产品架构设计与 ADR (`0033-0036`): [packages/site-gate/docs](https://github.com/iyowei/clis/tree/main/packages/site-gate/docs/README.md)
