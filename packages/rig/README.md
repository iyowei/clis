# @iyowei/rig

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/rig/README.zh-CN.md)

Server engineering & container readiness gate (12-Factor, container, compose, stack).

This package is a **pure programmable library** (no `bin` command). For the `rig` CLI command, see [`@iyowei/rig-cli`](https://github.com/iyowei/clis/tree/main/packages/rig-cli#readme).

> **Release status**: Currently `0.1.0` (`private: true` in-repo workspace package, pending first public npm release). Use from a repository clone or workspace dependency.

## Requirements

- **Dual runtime**: Bun or Node.js (`>= 22.18.0`, matching `engines.node`).
- Zero third-party runtime dependencies with full TypeScript declarations.

## Usage

```ts
import { diagnoseRig, runRig } from '@iyowei/rig';

const doctor = diagnoseRig({ targetDir: '.', locale: 'en' });
const report = await runRig({
  targetDir: '.',
  preset: 'ci',
  strict: true,
  locale: 'en',
});
console.log(
  doctor.target.detectedStacks,
  report.passed,
  report.verdict.failures.length,
);
```

## Development & Documentation

- [Development guide](https://github.com/iyowei/clis/blob/main/docs/development.md)
- [Companion CLI (`@iyowei/rig-cli`)](https://github.com/iyowei/clis/blob/main/packages/rig-cli/README.md)
- [Repository documentation index](https://github.com/iyowei/clis/blob/main/docs/README.md)

## License

MIT
