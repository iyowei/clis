# `@iyowei/site-gate-cli`

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/site-gate-cli/README.zh-CN.md)

Full-stack black-box website audit and release gate CLI (`site-gate`, Bun-first with Node.js `>= 22.18.0` fallback). Ships pinned programmatic Lighthouse (`13.7.0`), bundled `axe-core` (`4.14.1`), built-in `node:tls` TLS auditing, built-in `node:http2` + keep-alive load testing, and built-in SSRF-pinned link/anchor scanning out of the box — zero extra global CLI installs required.

## Quick Start

```sh
# Auto-detect .site-gate.json or local build output and run the CI preset
site-gate

# CI strict mode (proto + sec + perf, fails on thresholds, long tasks, or unexpected SKIP)
site-gate --preset ci --strict

# Zero-browser fast proto + sec audit against a remote URL
site-gate https://example.com --preset quick --save-baseline --diff

# Audit a single device profile without writing Lighthouse report files
site-gate https://example.com --device mobile --no-report

# Run CDP runtime smoke, dead-link & anchor checks only
site-gate --only quality --strict

# Inspect runtime, bundled Lighthouse, Chrome, and all optional adapters
site-gate doctor --json

# Manage per-host baseline history
site-gate baseline list --json

# Generate a starter .site-gate.json non-interactively
site-gate init --yes
```

## Language & JSON Contract

- Language flag is locked to `--lang <system|en|zh>` (legacy `--locale` is intentionally rejected).
- Every command supports `--json` with deterministic `{ ok: true, ... }` / `{ ok: false, error: { code, message } }` envelopes.

## Documentation

- CLI contract & JSON payloads: [packages/site-gate-cli/docs](https://github.com/iyowei/clis/tree/main/packages/site-gate-cli/docs/README.md)
- Programmable API & ADRs (`0033-0036`): [`@iyowei/site-gate`](https://github.com/iyowei/clis/tree/main/packages/site-gate#readme)
