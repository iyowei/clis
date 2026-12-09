# @iyowei/rig

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

[English](https://github.com/iyowei/clis/blob/main/packages/rig/README.md) | **中文**

服务端工程与容器就绪度门禁 (12-Factor / 容器 / 编排 / 技术栈)。

本包是**纯可编程 API 库** (不含 `bin` 命令行入口)。如需 `rig` 命令行工具, 请见 [`@iyowei/rig-cli`](https://github.com/iyowei/clis/tree/main/packages/rig-cli#readme)。

> **发布状态**: 当前 `0.1.0` (`private: true` 仓内开发态, 尚未发布至公开 npm)。请通过克隆仓库或工作区依赖使用。

## 运行要求

- **双运行时**: Bun 或 Node.js (`>= 22.18.0`, 与 `engines.node` 对齐)。
- 零第三方运行时依赖, 随包附带完整 TypeScript 类型声明。

## 用法

```ts
import { diagnoseRig, runRig } from '@iyowei/rig';

const doctor = diagnoseRig({ targetDir: '.', locale: 'zh' });
const report = await runRig({
  targetDir: '.',
  preset: 'ci',
  strict: true,
  locale: 'zh',
});
console.log(
  doctor.target.detectedStacks,
  report.passed,
  report.verdict.failures.length,
);
```

## 开发与文档

- [开发指南](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [伴生 CLI (`@iyowei/rig-cli`)](https://github.com/iyowei/clis/blob/main/packages/rig-cli/README.zh-CN.md)
- [仓库级工程技术文档总索引](https://github.com/iyowei/clis/blob/main/docs/README.md)

## 许可协议

MIT
