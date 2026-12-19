# @iyowei/taut

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/taut/README.zh-CN.md)

Code & runtime hygiene gate (zero dead code, memory, zero-copy, artifacts).

This package is a **pure programmable library** (no `bin` command). For the `taut` CLI command, see [`@iyowei/taut-cli`](https://github.com/iyowei/clis/tree/main/packages/taut-cli#readme).

> **Release status**: Currently `0.1.0` (`private: true` in-repo workspace package, pending first public npm release). Use from a repository clone or workspace dependency.

## Requirements

- **Dual runtime**: Bun or Node.js (`>= 22.18.0`, matching `engines.node`).
- Zero third-party runtime dependencies with full TypeScript declarations.

## Usage

```ts
import { diagnoseTaut, runTaut } from '@iyowei/taut';

console.log(diagnoseTaut({ locale: 'en' }));

// Static dimensions default to ['dead', 'copy', 'artifact'].
// Passing runtime options auto-selects all dimensions, including steady-state sampling.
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

## Development & Documentation

- [Development guide](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [Companion CLI (`@iyowei/taut-cli`)](https://github.com/iyowei/clis/blob/main/packages/taut-cli/README.md)
- [Repository documentation index](https://github.com/iyowei/clis/blob/main/docs/README.md)

## License

MIT
