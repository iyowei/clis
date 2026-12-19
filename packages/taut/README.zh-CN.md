# @iyowei/taut

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

[English](https://github.com/iyowei/clis/blob/main/packages/taut/README.md) | **中文**

代码与运行态极客体检门禁 (0 死代码 / 内存稳态 / 0 拷贝 / 产物纯净)。

本包是**纯可编程 API 库** (不含 `bin` 命令行入口)。如需 `taut` 命令行工具, 请见 [`@iyowei/taut-cli`](https://github.com/iyowei/clis/tree/main/packages/taut-cli#readme)。

> **发布状态**: 当前 `0.1.0` (`private: true` 仓内开发态, 尚未发布至公开 npm)。请通过克隆仓库或工作区依赖使用。

## 运行要求

- **双运行时**: Bun 或 Node.js (`>= 22.18.0`, 与 `engines.node` 对齐)。
- 零第三方运行时依赖, 随包附带完整 TypeScript 类型声明。

## 用法

```ts
import { diagnoseTaut, runTaut } from '@iyowei/taut';

console.log(diagnoseTaut({ locale: 'zh' }));

// 未提供运行态目标时默认维度为 ['dead', 'copy', 'artifact'];
// 传入 runtime 选项后自动纳入 runtime 稳态采样维度
const report = runTaut({
  targetDir: '.',
  runtime: {
    command: 'my-server',
    args: ['--port', '0'],
    sampleWindowMs: 5000,
    maxRssMb: 64,
    maxGrowthMb: 8,
  },
});
console.log(report.summary);
```

## 开发与文档

- [开发指南](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [伴生 CLI (`@iyowei/taut-cli`)](https://github.com/iyowei/clis/blob/main/packages/taut-cli/README.zh-CN.md)
- [仓库级工程技术文档总索引](https://github.com/iyowei/clis/blob/main/docs/README.md)

## 许可协议

MIT
