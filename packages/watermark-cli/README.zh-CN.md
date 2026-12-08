# @iyowei/watermark-cli

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/watermark-cli)](https://www.npmjs.com/package/@iyowei/watermark-cli)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/watermark-cli)](https://www.npmjs.com/package/@iyowei/watermark-cli)
![node](https://img.shields.io/node/v/%40iyowei%2Fwatermark-cli)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

> 基于 libvips ([sharp](https://sharp.pixelplumbing.com/)) 的高性能命令行图片水印工具: 一条命令给任意图片贴水印, 运行时 Bun 优先, 其次 Node.js LTS。

[English](https://github.com/iyowei/clis/blob/main/packages/watermark-cli/README.md) · [可编程 API (`@iyowei/watermark`)](https://github.com/iyowei/clis/tree/main/packages/watermark)

## 运行要求

- **双运行时**: 有 Bun 时优先使用, 否则使用 Node.js (`>= 22.18.0`), 输出完全一致 (Bun 启动更快)。
- **原生图像引擎**: [sharp](https://sharp.pixelplumbing.com/) (libvips), 为 macOS / Linux (glibc / musl) / Windows 提供预编译二进制, 安装时自动从 npm 注册表获取, 无需本机编译器。
- **跨平台**: macOS、Linux 与 Windows。

## 安装

> **发布状态**: 当前为 `0.1.0` (仓内工作区包, `private: true`, 待首发 npm)。下列渠道随首个正式版本开通; 在此之前请从仓库克隆运行: `bun install && bun run build && ./packages/watermark-cli/bin/watermark --help`。

### 1. Homebrew (macOS / Linux)

从官方 Tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) 安装, 使用 Homebrew 的 `bun` 运行时, 原生图像引擎 (`sharp` 及其预编译 libvips 二进制) 已离线捆绑, 无需额外安装:

```shell
brew install iyowei/tap/watermark
```

### 2. 一键脚本 (macOS / Linux / Windows, 无需预装 Node / Bun)

自动选用已有的 `bun` 或 `node >= 22.18.0`, 或安装隔离的私有 Bun 运行时:

```shell
# macOS / Linux
curl -fsSL https://raw.githubusercontent.com/iyowei/clis/main/packages/watermark-cli/install.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/iyowei/clis/main/packages/watermark-cli/install.ps1 | iex
```

### 3. 包管理器或免安装运行

```shell
bun install -g @iyowei/watermark-cli
npm install -g @iyowei/watermark-cli
bunx @iyowei/watermark-cli --help
```

## 快速开始

```shell
# 默认: 右下角, 留边 8 像素
watermark mark.png paper.png

# 缩放到 30%, 透明度 80%, 居中, 输出到 ./out/ 目录
watermark mark.png paper.png --scale 0.3 --opacity 0.8 --position center --out out/

# 精确像素位置, 输出质量 85 的 JPEG
watermark logo.png photo.jpg -p 40,20 -o stamped.jpg -q 85

# 也支持远程图片
watermark https://example.com/logo.png https://example.com/photo.jpg -o out.webp

# 供脚本 / AI Agent 解析的结构化结果
watermark mark.png paper.png --json
```

## 选项

- `<mark>` `<paper>`: 水印图片与被贴图的画布图片, 本地路径或 `http(s)` URL; 支持输入 PNG / JPEG / WebP / GIF (首帧) / TIFF / AVIF / SVG / BMP。
- `-o, --out <path>`: 输出**目录** (已存在的目录或以 `/` 结尾) 或输出**文件**, 文件后缀决定输出格式 (`png` / `jpg` / `webp` / `avif` / `tiff` / `gif` / `bmp`); 默认 `./output.<画布后缀>`; 缺失目录自动创建, 写入原子完成。
- `-s, --scale <n>`: 水印缩放比例, `> 0` (默认 `1`)。
- `-O, --opacity <n>`: 水印透明度, `0 ~ 1` (默认 `1`)。
- `-p, --position <pos>`: `center`、`top-left` / `left-top`、`top-right` / `right-top`、`bottom-left` / `left-bottom`、`bottom-right` / `right-bottom` (默认), 或精确的 `x,y` 像素 (可为负, 越界部分自动裁切)。
- `-g, --gap <px>`: 四角位置距画布边缘的像素 (默认 `8`, 对 `center` 与 `x,y` 无效)。
- `-q, --quality <n>`: JPEG / WebP / AVIF / TIFF 有损质量 `1 ~ 100` (默认 `92`)。
- `--json`、`--lang <system|en|zh>`、`-V, --version`、`-h, --help`。
- 子命令: `watermark lang`、`watermark update`、`watermark uninstall` (全部 `clis` 工具共用)。子命令名后若还跟着图片参数则按文件名处理, 需要明确时写 `./lang` 或把文件放在 `--` 之后。

两张图的 EXIF 方向会先于摆放被应用, 位置始终以肉眼所见为准。水印部分越出画布时被裁切; 完全落在画布外则原样输出画布并给出提示 (JSON 中 `placement.visible: false`)。

## JSON 契约

成功 (`stdout`):

```json
{
  "ok": true,
  "output": "/abs/path/out.png",
  "format": "png",
  "width": 888,
  "height": 188,
  "bytes": 8941,
  "placement": {
    "x": 374,
    "y": 67,
    "width": 140,
    "height": 55,
    "visible": true
  },
  "elapsedMs": 24.5
}
```

失败 (`stderr`, 退出码 `1`): `{ "ok": false, "error": { "code": "...", "message": "..." } }`, 其中 `code` 为 `INVALID_ARGUMENT`、`INPUT_NOT_FOUND`、`INPUT_READ_FAILED`、`INPUT_TOO_LARGE`、`FETCH_FAILED`、`UNSUPPORTED_FORMAT`、`DECODE_FAILED`、`ENCODE_FAILED`、`WRITE_FAILED`、`CANCELLED` 之一。

## 退出码

- `0`: 图片已写出, 或帮助 / 版本 / 管理子命令成功。
- `1`: 参数非法或运行期错误 (文件缺失、图片无法解码、输出不可写)。

## 性能

在 24 MP (6000×4000) JPEG 画布、1200×500 半透明 PNG 水印缩放到 25% 的场景下实测: Bun 下约 0.23 s, Node.js 下约 0.25 s, 峰值内存约 0.4 GiB; 小图冷启动 Bun 约 40 ms, Node.js 约 70 ms。重采样、alpha 混合与编码全部在同一条流式 libvips 管线内完成。

## 许可

MIT © iTonyYo
