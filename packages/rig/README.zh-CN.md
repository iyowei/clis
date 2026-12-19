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

## 运行态资源预算实测

配合 `rig . --runtime` 与 `.rig.json` 的 `runtime` 预算, 对临时只读容器执行 `stats --no-stream` 采样并校验稳态资源上限:

```json
{
  "runtime": {
    "enabled": true,
    "memoryLimitMb": 32,
    "memoryGrowthLimitMb": 4,
    "cpuLimitPct": 5,
    "statsIntervalMs": 1000
  }
}
```

- `12f:runtime-memory-budget`: 峰值内存 (`MiB`) 不超过 `runtime.memoryLimitMb`;
- `12f:runtime-memory-growth`: 两次采样之间的内存增长不超过 `runtime.memoryGrowthLimitMb`;
- `12f:runtime-cpu-budget`: 容器 CPU 百分比不超过 `runtime.cpuLimitPct`;
- `container:oci-healthcheck`: `Containerfile` 中声明 `HEALTHCHECK` 时告警 (OCI 镜像格式会忽略该指令), 请在 `compose.yaml` 定义健康检查或改用 `docker` 格式构建。

主包同时导出纯函数 `parseDockerSizeBytes` 与 `parseContainerStatsOutput`, 便于自定义 `--runtime` 流水线复用。

## 开发与文档

- [开发指南](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [伴生 CLI (`@iyowei/rig-cli`)](https://github.com/iyowei/clis/blob/main/packages/rig-cli/README.zh-CN.md)
- [仓库级工程技术文档总索引](https://github.com/iyowei/clis/blob/main/docs/README.md)

## 许可协议

MIT
