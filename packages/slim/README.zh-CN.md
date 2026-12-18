# @iyowei/slim

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

[English](https://github.com/iyowei/clis/blob/main/packages/slim/README.md) | **中文**

默认 100% 数学无损的图片压缩工具 (PNG / JPEG / AVIF / WebP)。

本包是**纯可编程 API 库** (不含 `bin` 命令行入口)。如需 `slim` 命令行工具, 请见 [`@iyowei/slim-cli`](https://github.com/iyowei/clis/tree/main/packages/slim-cli#readme)。

> **发布状态**: 当前 `0.1.0` (`private: true` 仓内开发态, 尚未发布至公开 npm)。请通过克隆仓库或工作区依赖使用。

## 运行要求

- **双运行时**: Bun 或 Node.js (`>= 22.18.0`, 与 `engines.node` 对齐)。
- 基于原生 `sharp` (`libvips`) 与 `@napi-rs/image` (`oxipng` / `mozjpeg`), 随包附带完整 TypeScript 类型声明。

## 核心特性

- **默认 100% 数学像素级无损**:
  - **PNG**: `sharp` (`libpng` 逐行自适应滤波 + `zlib-ng` L9) 与原生 Rust `oxipng` (`@napi-rs/image` 全 5 种行滤波器搜索 + 位深/色彩/灰度/调色板无损归约 + `libdeflater` 重压) 双引擎竞速取最小, 自动保留广色域 ICC;
  - **JPEG**: 基于 `mozjpeg` 零二次量化渐进式 DCT 转码 (重算最优霍夫曼表 + 剥离 EXIF/IPTC 冗余), 按 JFIF 规范自动回插原始 `APP2` ICC 色域与非正立 `APP1` EXIF 方向;
  - **WebP / AVIF**: 默认无损重压, 仅在严格更小时替换输出。
- **三阶渐进式衍生 (`variants: true`)**: PNG 源图在默认无损模式下, `.webp` / `.avif` 同样强制 `lossless: true` 且仅严格更小时落盘, 确保全三阶零像素失真。
- **可选像素核验 (`verify: true`)**: 对无损产物执行解码后逐比特一致性断言。

## 用法

```ts
import {
  optimizeLosslessJpeg,
  optimizeLosslessPng,
  slim,
  slimBuffer,
} from '@iyowei/slim';

// 目录批量无损压缩 + 像素逐比特核验 + 生成三阶渐进式变体
const report = await slim('./assets', {
  out: './dist/assets',
  variants: true,
  verify: true,
});
console.log(report.summary);

// 内存 Buffer 级 API
const pngOut = await optimizeLosslessPng(rawPngBuffer);
const jpgOut = await optimizeLosslessJpeg(rawJpgBuffer);
const bufRes = await slimBuffer(rawPngBuffer, { verify: true });
console.log(pngOut.length, jpgOut.length, bufRes.savedBytes);
```

## 开发与文档

- [开发指南](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [伴生 CLI (`@iyowei/slim-cli`)](https://github.com/iyowei/clis/blob/main/packages/slim-cli/README.zh-CN.md)
- [仓库级工程技术文档总索引](https://github.com/iyowei/clis/blob/main/docs/README.md)

## 许可协议

MIT
