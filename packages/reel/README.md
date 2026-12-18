# @iyowei/reel

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/reel/README.zh-CN.md)

HD terminal demo video & GIF renderer (VHS, 1080p, centered frame).

This package is a **pure programmable library** (no `bin` command). For the `reel` CLI command, see [`@iyowei/reel-cli`](https://github.com/iyowei/clis/tree/main/packages/reel-cli#readme).

> **Release status**: Currently `0.1.0` (`private: true` in-repo workspace package, pending first public npm release). Use from a repository clone or workspace dependency.

## Requirements

- **Dual runtime**: Bun or Node.js (`>= 22.18.0`, matching `engines.node`).
- **Host encoders**: `vhs` and `ffmpeg` on `PATH` (optional `ffprobe` for output metadata inspection).
- Zero third-party npm runtime dependencies with full TypeScript declarations.

## Usage

```ts
import { diagnoseReel, renderReel } from '@iyowei/reel';

const doctor = diagnoseReel({ locale: 'en' });
const result = renderReel({
  tapeFile: 'demo.tape',
  outputs: ['demo.mp4'],
  resolution: '1080p',
  fps: 30,
  demoLocale: 'system',
  dryRun: true,
  locale: 'en',
});
console.log(doctor.ok, result.plan.layout.canvasWidth, result.plan.fps);
```

## Development & Documentation

- [Development guide](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [Companion CLI (`@iyowei/reel-cli`)](https://github.com/iyowei/clis/blob/main/packages/reel-cli/README.md)
- [Repository documentation index](https://github.com/iyowei/clis/blob/main/docs/README.md)

## License

MIT
