# @iyowei/slim

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/slim/README.zh-CN.md)

Lossless-first image compressor (PNG, JPEG, AVIF, WebP).

This package is a **pure programmable library** (no `bin` command). For the `slim` CLI command, see [`@iyowei/slim-cli`](https://github.com/iyowei/clis/tree/main/packages/slim-cli#readme).

> **Release status**: Currently `0.1.0` (`private: true` in-repo workspace package, pending first public npm release). Use from a repository clone or workspace dependency.

## Requirements

- **Dual runtime**: Bun or Node.js (`>= 22.18.0`, matching `engines.node`).
- Powered by native `sharp` (`libvips`) and `@napi-rs/image` (`oxipng` / `mozjpeg`) with full TypeScript declarations.

## Highlights

- **Lossless by default**:
  - **PNG**: races `sharp` (`libpng` adaptive filtering + `zlib-ng` L9) against native Rust `oxipng` (`@napi-rs/image` all 5 row filters + bit-depth/color-type/palette/grayscale reductions + `libdeflater`), preserving wide-gamut ICC profiles automatically.
  - **JPEG**: zero-requantization progressive DCT transcoding via `mozjpeg` (`optimizeScans: true`), stripping EXIF/IPTC bloat while re-splicing original `APP2` ICC profiles and non-default EXIF orientation.
  - **WebP / AVIF**: lossless recompression by default, only replacing output when strictly smaller.
- **3-tier progressive variants (`variants: true`)**: for PNG sources in default lossless mode, `.webp` and `.avif` variants are also forced `lossless: true` with strict size gates so every served tier stays 100% bit-exact.
- **Optional pixel verification (`verify: true`)**: asserts bit-for-bit decoded pixel equality for lossless outputs.

## Usage

```ts
import {
  optimizeLosslessJpeg,
  optimizeLosslessPng,
  slim,
  slimBuffer,
} from '@iyowei/slim';

// Batch lossless compression with pixel verification and 3-tier variants
const report = await slim('./assets', {
  out: './dist/assets',
  variants: true,
  verify: true,
});
console.log(report.summary);

// Buffer-level APIs
const pngOut = await optimizeLosslessPng(rawPngBuffer);
const jpgOut = await optimizeLosslessJpeg(rawJpgBuffer);
const bufRes = await slimBuffer(rawPngBuffer, { verify: true });
console.log(pngOut.length, jpgOut.length, bufRes.savedBytes);
```

## Development & Documentation

- [Development guide](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [Companion CLI (`@iyowei/slim-cli`)](https://github.com/iyowei/clis/blob/main/packages/slim-cli/README.md)
- [Repository documentation index](https://github.com/iyowei/clis/blob/main/docs/README.md)

## License

MIT
