# @iyowei/watermark-cli

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/watermark-cli)](https://www.npmjs.com/package/@iyowei/watermark-cli)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/watermark-cli)](https://www.npmjs.com/package/@iyowei/watermark-cli)
![node](https://img.shields.io/node/v/%40iyowei%2Fwatermark-cli)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

> High-performance image watermarking CLI powered by libvips (via [sharp](https://sharp.pixelplumbing.com/)). Stamp a logo onto any image from the command line — Bun first, Node.js LTS second.

[中文文档](https://github.com/iyowei/clis/blob/main/packages/watermark-cli/README.zh-CN.md) · [Programmable API (`@iyowei/watermark`)](https://github.com/iyowei/clis/tree/main/packages/watermark)

## Requirements

- **Dual runtime**: Bun when available, Node.js (`>= 22.18.0`) otherwise (identical output; Bun starts faster).
- **Native image engine**: [sharp](https://sharp.pixelplumbing.com/) (libvips) with prebuilt binaries for macOS, Linux (glibc / musl) and Windows, installed automatically from the npm registry — no compiler needed.
- **Cross-platform**: macOS, Linux, and Windows.

## Installation

> **Release status**: Currently `0.1.0` (`private: true` in-repo workspace package, pending first public npm release). The channels below go live with the first release; until then run from a repository clone: `bun install && bun run build && ./packages/watermark-cli/bin/watermark --help`.

### 1. Homebrew (macOS / Linux)

Installs from the official tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) using Homebrew's `bun` runtime with the native image engine (`sharp` and its prebuilt libvips binaries) bundled for offline use (zero extra installs):

```shell
brew install iyowei/tap/watermark
```

### 2. One-click script (macOS / Linux / Windows, no Node / Bun required)

Automatically picks existing `bun` or `node >= 22.18.0`, or installs an isolated private Bun runtime:

```shell
# macOS / Linux
curl -fsSL https://raw.githubusercontent.com/iyowei/clis/main/packages/watermark-cli/install.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/iyowei/clis/main/packages/watermark-cli/install.ps1 | iex
```

### 3. Package manager or zero-install run

```shell
bun install -g @iyowei/watermark-cli
npm install -g @iyowei/watermark-cli
bunx @iyowei/watermark-cli --help
```

## Quick Start

```shell
# Bottom-right, 8px padding (defaults)
watermark mark.png paper.png

# 30% size, 80% opacity, centered, written into ./out/
watermark mark.png paper.png --scale 0.3 --opacity 0.8 --position center --out out/

# Exact pixel position, JPEG output at quality 85
watermark logo.png photo.jpg -p 40,20 -o stamped.jpg -q 85

# Remote images work too
watermark https://example.com/logo.png https://example.com/photo.jpg -o out.webp

# Machine-readable result for scripts / AI agents
watermark mark.png paper.png --json
```

## Options

- `<mark>` `<paper>`: watermark image and the canvas image to stamp. Local path or `http(s)` URL. Formats in: PNG, JPEG, WebP, GIF (first frame), TIFF, AVIF, SVG and BMP.
- `-o, --out <path>`: output **directory** (existing directory or trailing `/`) or output **file**. The file extension picks the output format (`png` / `jpg` / `webp` / `avif` / `tiff` / `gif` / `bmp`). Default `./output.<paper extension>`. Missing directories are created; the write is atomic.
- `-s, --scale <n>`: watermark scale, `> 0` (default `1`).
- `-O, --opacity <n>`: watermark opacity, `0 ~ 1` (default `1`).
- `-p, --position <pos>`: `center`, `top-left` / `left-top`, `top-right` / `right-top`, `bottom-left` / `left-bottom`, `bottom-right` / `right-bottom` (default), or an exact `x,y` pixel (may be negative; overflow is clipped).
- `-g, --gap <px>`: edge padding in pixels for corner positions (default `8`; ignored by `center` and `x,y`).
- `-q, --quality <n>`: lossy quality `1 ~ 100` for JPEG / WebP / AVIF / TIFF (default `92`).
- `--json`, `--lang <system|en|zh>`, `-V, --version`, `-h, --help`.
- Subcommands: `watermark lang`, `watermark update`, `watermark uninstall` (shared with every `clis` tool). A subcommand name followed by another image argument is treated as a file name; write `./lang` (or put the files after `--`) to be explicit.

EXIF orientation of both images is applied before placement, so positions always refer to what you see. A watermark partially outside the canvas is clipped; one entirely outside leaves the canvas unchanged and prints a warning (`placement.visible: false` in JSON).

## JSON Contract

Success (`stdout`):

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

Failure (`stderr`, exit `1`): `{ "ok": false, "error": { "code": "...", "message": "..." } }` where `code` is one of `INVALID_ARGUMENT`, `INPUT_NOT_FOUND`, `INPUT_READ_FAILED`, `INPUT_TOO_LARGE`, `FETCH_FAILED`, `UNSUPPORTED_FORMAT`, `DECODE_FAILED`, `ENCODE_FAILED`, `WRITE_FAILED`, `CANCELLED`.

## Exit Codes

- `0`: Image written, or help / version / management commands succeeded.
- `1`: Invalid arguments or a runtime error (missing file, undecodable image, unwritable output).

## Performance

Measured on a 24 MP (6000×4000) JPEG canvas with a 1200×500 translucent PNG mark scaled to 25 %: about 0.23 s on Bun and 0.25 s on Node.js, ~0.4 GiB peak memory. Cold start for small images is ~40 ms on Bun and ~70 ms on Node.js. Resampling, alpha blending and encoding all run inside one streaming libvips pipeline.

## License

MIT © iTonyYo
