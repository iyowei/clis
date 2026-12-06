# `@iyowei/site-gate`

[English](https://github.com/iyowei/clis/blob/main/packages/site-gate/README.md) | **中文**

Bun 优先的可编程站点质量门禁引擎 (支持 Node.js `>= 22.18.0` 平滑回退), 集成随包锁定的可编程 Lighthouse、并发 HTTP/安全头探测、零外部依赖原生 Chrome CDP 运行时冒烟与声明式 E2E 步骤、默认零配置静态服务与可选模块/命令桥接, 以及 `--strict` 防假绿 `SKIP` 裁定引擎。

## 核心能力

- **零全局 `lighthouse` 前置安装**: 随包精确锁定 `lighthouse@13.7.0` 并在运行审计时进程内懒加载复用, 非审计调用零解析开销。
- **Bun 第一优先, Node 回退**: Bun 下走原生 `Bun.serve` / `Bun.file` / `Bun.write`, Node `>= 22.18.0` 下平滑降级 `node:http` 与原生全局 `WebSocket`。
- **默认零配置桥接 + 可选扩展桥接**: 自动发现并服务 `dist/web` / `dist` / `build` / `out` / `public` (支持 `.br`/`.gz` 预压缩协商), 亦支持进程内 `module` 桥接 (`fetch`/`factory`/`server`) 与零 shell `command` 桥接。
- **`--strict` 防假绿策略**: 将缺失类别得分 (`null`)、意外 `skip`、`runtimeError` 与零检查空跑一律判红。
- **源头原生双语 (`zh` / `en`)**: 所有 API 均支持直接透传 `locale`。

## 可编程调用

```ts
import { diagnoseSiteGate, runSiteGate } from '@iyowei/site-gate';

const doctor = diagnoseSiteGate({ locale: 'zh' });
console.log(doctor.runtime, doctor.lighthouse.version, doctor.chrome.path);

const report = await runSiteGate({
  url: 'https://example.com',
  presets: ['mobile'],
  only: ['http', 'lighthouse'],
  strict: true,
  writeReports: false,
  locale: 'zh',
});
console.log(report.passed, report.verdict.executedCount);
```

## 文档

- 命令行工具包: [`@iyowei/site-gate-cli`](https://github.com/iyowei/clis/tree/main/packages/site-gate-cli#readme)
- 产品架构设计与 ADR (`0033-0034`): [packages/site-gate/docs](https://github.com/iyowei/clis/tree/main/packages/site-gate/docs/README.md)
