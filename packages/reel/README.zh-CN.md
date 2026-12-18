# @iyowei/reel

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

[English](https://github.com/iyowei/clis/blob/main/packages/reel/README.md) | **中文**

高清终端演示视频与 GIF 渲染器 (VHS / 1080P / 居中浮窗)。

本包是**纯可编程 API 库** (不含 `bin` 命令行入口)。如需 `reel` 命令行工具, 请见 [`@iyowei/reel-cli`](https://github.com/iyowei/clis/tree/main/packages/reel-cli#readme)。

> **发布状态**: 当前 `0.1.0` (`private: true` 仓内开发态, 尚未发布至公开 npm)。请通过克隆仓库或工作区依赖使用。

## 运行要求

- **双运行时**: Bun 或 Node.js (`>= 22.18.0`, 与 `engines.node` 对齐)。
- **宿主机录制与编码工具**: `PATH` 中具备 `vhs` 与 `ffmpeg` (可选 `ffprobe` 用于回填封装元数据)。
- 零第三方 npm 运行时依赖, 随包附带完整 TypeScript 类型声明。

## 用法

```ts
import { diagnoseReel, renderReel } from '@iyowei/reel';

const doctor = diagnoseReel({ locale: 'zh' });
const result = renderReel({
  tapeFile: 'demo.tape',
  outputs: ['demo.mp4'],
  resolution: '1080p',
  fps: 30,
  demoLocale: 'system',
  dryRun: true,
  locale: 'zh',
});
console.log(doctor.ok, result.plan.layout.canvasWidth, result.plan.fps);
```

## 开发与文档

- [开发指南](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [伴生 CLI (`@iyowei/reel-cli`)](https://github.com/iyowei/clis/blob/main/packages/reel-cli/README.zh-CN.md)
- [仓库级工程技术文档总索引](https://github.com/iyowei/clis/blob/main/docs/README.md)

## 许可协议

MIT
