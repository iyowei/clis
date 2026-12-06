# `@iyowei/site-gate-cli`

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/site-gate-cli/README.zh-CN.md)

Fast, Bun-first site quality gate CLI (`site-gate`) with Node.js `>= 22.18.0` fallback. Ships pinned programmatic Lighthouse (`13.7.0`) out of the box (no separate global `lighthouse` install), built-in precompressed static server & optional module/command bridges, HTTP security-header probes, native Chrome CDP smoke / declarative E2E checks, and strict anti-false-green CI enforcement.

## Quick Start

```sh
# Auto-detect site-gate.config.json or local dist/web / dist and run all gates
site-gate

# CI strict mode (fails on thresholds, long tasks, unexpected SKIP, or 0 checks)
site-gate --strict

# Audit a remote URL directly
site-gate https://example.com --preset mobile --no-report

# Run Chrome CDP runtime smoke & E2E checks only
site-gate --only smoke --strict

# Inspect runtime, bundled lighthouse, Chrome binary, and default bridge
site-gate doctor --json

# Generate a starter site-gate.config.json non-interactively
site-gate init --yes
```

## Language & JSON Contract

- Language flag is locked to `--lang <system|en|zh>` (legacy `--locale` is intentionally rejected).
- Every command supports `--json` with deterministic `{ ok: true, ... }` / `{ ok: false, error: { code, message } }` envelopes.

## Documentation

- CLI contract & JSON payloads: [packages/site-gate-cli/docs](https://github.com/iyowei/clis/tree/main/packages/site-gate-cli/docs/README.md)
- Programmable API & ADRs: [`@iyowei/site-gate`](https://github.com/iyowei/clis/tree/main/packages/site-gate#readme)
