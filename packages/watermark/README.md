# @iyowei/watermark

> Programmable image watermarking API powered by libvips (via [sharp](https://sharp.pixelplumbing.com/)): decode, scale, fade, clip and composite a watermark onto an image in a single streaming pipeline. Bun first, Node.js LTS second.

[中文文档](https://github.com/iyowei/clis/blob/main/packages/watermark/README.zh-CN.md) · [CLI (`@iyowei/watermark-cli`)](https://github.com/iyowei/clis/tree/main/packages/watermark-cli)

## Installation

> **Release status**: Currently `0.1.0` (`private: true` in-repo workspace package, pending first public npm release). Consume it from a repository clone through the workspace.

Requires Bun or Node.js >= 22.18.0. The only runtime dependency is `sharp` (prebuilt binaries, no compiler needed).

```shell
bun add @iyowei/watermark
npm install @iyowei/watermark
```

## Usage

```ts
import { watermark } from '@iyowei/watermark';

const result = await watermark('./mark.png', './paper.png', {
  gap: 10,
  mark: { position: 'center', scale: 0.2, opacity: 0.8 },
  output: { path: './out', filename: 'result.webp', quality: 90 },
});

console.log(result.output, result.placement);
```

Work purely in memory with bytes in, bytes out:

```ts
import { watermarkToBuffer } from '@iyowei/watermark';

const { data, format } = await watermarkToBuffer(markBytes, paperBytes, {
  mark: { position: { x: 12, y: 12 } },
  output: { filename: 'x.jpg', quality: 85 },
});
```

## API

- `watermark(mark, paper, options?)` → `Promise<WatermarkResult>`: composite and atomically write the file (temporary file + rename; the target may be the paper itself).
- `watermarkToBuffer(mark, paper, options?)` → `Promise<WatermarkBufferResult>`: composite and return the encoded bytes.
- `mark` / `paper`: local path, `http(s)` URL string, `URL`, or `Uint8Array`.
- `options.gap`: padding in pixels for corner positions (default `8`).
- `options.mark.opacity` (`0 ~ 1`, default `1`), `options.mark.scale` (`> 0`, default `1`), `options.mark.position` (`center`, `top-left` / `left-top`, `top-right` / `right-top`, `bottom-left` / `left-bottom`, `bottom-right` / `right-bottom` (default), or `{ x, y }`).
- `options.output.path` (default `process.cwd()`, created when missing), `options.output.filename` (extension picks the format: `png` / `jpg` / `webp` / `avif` / `tiff` / `gif` / `bmp`; default `output` + the paper extension), `options.output.quality` (`1 ~ 100`, default `92`).
- `options.locale` (`zh` default / `en`) for error messages, `options.signal` (`AbortSignal`), `options.fetchTimeoutMs` (default `30000`), `options.allowRemote` (default `true`; set `false` when handling untrusted input on a server — remote fetching follows redirects and does no private-address filtering, so fetch yourself and pass bytes).
- `output.filename` must not contain path separators; writing preserves the mode of an existing file and writes through symbolic links.
- Result: `{ ok, format, width, height, bytes, placement: { x, y, width, height, visible }, elapsedMs }` plus `output` (file) or `data` (buffer).
- Errors are always `WatermarkError` with a stable `code`: `INVALID_ARGUMENT`, `INPUT_NOT_FOUND`, `INPUT_READ_FAILED`, `INPUT_TOO_LARGE`, `FETCH_FAILED`, `UNSUPPORTED_FORMAT`, `DECODE_FAILED`, `ENCODE_FAILED`, `WRITE_FAILED`, `CANCELLED` (`isWatermarkError()` narrows unknown values).
- Pure helpers for custom layouts: `normalizeOptions`, `normalizePosition`, `scaledSize`, `resolveOrigin`, `clipToPaper`, `planPlacement`. BMP codec: `decodeBmp` / `encodeBmp` / `isBmp`.

## Design Notes

- **Engine**: libvips through `sharp` — the fastest option available on both Bun and Node.js for decode / resample / encode (about 0.23 s and 0.4 GiB peak for a 24 MP photo). `Bun.Image` has no compositing yet, so it cannot replace it today.
- **Single lazy pipeline**: only the visible part of the scaled watermark is ever materialized (scale → clip → opacity → raw pixels), then composited into the paper stream. Memory scales with the paper, not with an oversized watermark.
- **Correct alpha**: resampling runs in premultiplied space, opacity multiplies only the alpha channel, compositing is straight-alpha source-over. Verified pixel-by-pixel against an independent reference blender.
- **Orientation and color**: EXIF orientation is applied to both images; CMYK / grayscale / palette / 16-bit sources are normalized to sRGB before blending; opaque papers stay opaque (RGB output) and transparent papers are flattened onto white for JPEG.
- **BMP**: libvips has no BMP codec, so a small dependency-free codec (1 / 4 / 8 / 16 / 24 / 32-bit, bitfields, top-down; no RLE) covers the one common format sharp lacks.
- **SVG** marks are rasterized by librsvg with external resource loading disabled.

## License

MIT © iTonyYo
