# `@iyowei/rim`

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/rim)](https://www.npmjs.com/package/@iyowei/rim)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/rim)](https://www.npmjs.com/package/@iyowei/rim)
![node](https://img.shields.io/node/v/%40iyowei%2Frim)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/rim/README.zh-CN.md)

`@iyowei/rim` is the core programmable API behind `rim`, an all-in-one black-box website audit and release gate engine (Bun-first, clean Node.js `>= 22.18.0` fallback, `sideEffects: false`).

If you want the command-line tool directly, see [`@iyowei/rim-cli`](https://github.com/iyowei/clis/blob/main/packages/rim-cli/README.md).

## Installation

```shell
bun add @iyowei/rim
npm install @iyowei/rim
```

## Layered Capabilities

### Layer 1: Built-in & Bundled Engines (Zero Extra Global Tools)

`runRim()` orchestrates five unified probes (each returning a typed `ProbeResult`), all working out of the box with no extra CLI installs:

- **`proto` (Protocol, Compression & First-Packet Budgets)**: exact wire-byte comparison across `raw` / `gzip` / `br`, per-route wire budgets via `http.routes[].maxWireBytes`, `Vary: Accept-Encoding` / `ETag` / `304` revalidation, QUIC (`12 KB`) / TCP IW10 (`14.6 KB`) and custom first-packet budgets, preload asset discovery, and native Chrome CDP HTTP/2 vs HTTP/3 (QUIC) path MTU probing.
- **`sec` (Security Headers, CSP3 & Native TLS)**: strict CSP3 auditing (checks `script-src`/`script-src-elem`/`script-src-attr` and `style-src`/`style-src-elem`/`style-src-attr` independently, blocks bare `'unsafe-inline'` and JS `'unsafe-eval'`, allows `'wasm-unsafe-eval'`, avoids false-positive `sec:csp-style-unsafe-inline` when scripts and `style-src-elem` are converged and only `style-src-attr 'unsafe-inline'` remains), WARN/FAIL `waivers[]` that deduct from `secWarnings`, core security headers & fingerprint leak checks, and built-in native `node:tls` protocol matrix (`TLS 1.0-1.3`), cert chain/expiry, weak key/cipher, and ALPN checks.
- **`perf` (Lighthouse Performance)**: ships pinned `lighthouse@13.7.0` lazy-loaded on demand; supports multi-device, multi-route, per-device thresholds (`perf.mobile` / `perf.desktop`), explicit opt-in `siteProfile` (`landing` default strictest | `app` | `docs-spa`, recorded in `report.siteProfile` and `report.runtime.profile`, never auto-downgraded), `--cold-gpu`, long tasks, main-thread breakdowns, structured AI root-cause diagnostics (`lcpElement`, Top 5 `opportunities`, `deprecations`, `consoleErrors`), `waivers[]`, and custom `PerfRunnerAdapter` injection.
- **`quality` (Smoke, Links & Accessibility)**: native Chrome CDP runtime smoke + declarative E2E steps, built-in same-origin/external/`srcset`/media/redirect-chain/cross-page `#anchor` scanner, and bundled `axe-core@4.14.1` injected over CDP (CSP-safe).
- **`load` (Bounded Load Testing)**: built-in ALPN-negotiated pooled `node:http2` multiplexed streams + HTTP/1.1 keep-alive runner with hardcoded caps (concurrency `<= 20`, duration `<= 15s`, requests `<= 500`, redirects disabled, explicit `allowLoad: true` required for non-loopback hosts).

### Layer 2: Optional External Overrides (Zero Impact When Missing)

Only install and enable an external tool when you specifically want its specialized depth; missing optional tools never degrade default built-in audits:

- `testssl.sh` (`sec.runTestssl: true`): exhaustive historical TLS CVE and compliance scanning.
- `oha` / `h2load` (`load.runner: "oha" | "h2load"`): external native load generators.
- `lychee` (`quality.runLychee: true`): high-concurrency external link checking for very large sites.
- `axe` (`quality.runAxe: true`): external standalone `@axe-core/cli`.

## Safety & Engineering Guardrails

- **SSRF & redirect protection**: DNS IP pinning (blocking loopback, private ranges, cloud metadata, CGNAT, NAT64, etc.), manual hop-by-hop redirect validation, and a 4 MiB decompression cap.
- **Anti-false-green `strict` verdict**: fails on threshold misses, missing (`null`) scores, unexpected `SKIP`, `runtimeError`, or zero executed checks, while supporting transparent `waivers[]`.
- **AI-ready feedback & fast replay**: every finding and verdict check carries structured `owner` (`app-code` | `edge-config` | `infra-tls` | `third-party` | `test-env`) and a minimal copyable `repro` command; `rules` (`--rule <id>`) narrows probes and sub-stages for seconds-fast replay, and `noiseRetries` (`--noise-retries <0-5>`) sequentially stabilizes borderline Lighthouse jitter without masking deterministic failures.
- **Deterministic lifecycle & reporting**: scrubbed child process environments (`buildSanitizedChildEnv`), LIFO cleanup (`LifecycleGuard`), per-host baselines with zero-subprocess `gitCommit` attribution (`~/.cache/rim/<host>/history.jsonl`), and strict XSS-escaped single-file HTML summaries (`renderHtmlReport`).

## Programmatic Usage

```ts
import { diagnoseRim, runRim } from '@iyowei/rim';

const doctor = diagnoseRim({ locale: 'en' });
console.log(doctor.runtime, doctor.lighthouse.version, doctor.builtins);

const report = await runRim({
  url: 'https://example.com',
  preset: 'ci',
  devices: ['mobile'],
  only: ['proto', 'sec', 'perf'],
  strict: true,
  writeReports: false,
  locale: 'en',
});
console.log(
  report.passed,
  report.probes.map((p) => `${p.id}:${p.status}`),
);
```

## Documentation

- CLI wrapper: [`@iyowei/rim-cli`](https://github.com/iyowei/clis/blob/main/packages/rim-cli/README.md)
- Product architecture & ADRs (`0033-0036`): [packages/rim/docs](https://github.com/iyowei/clis/tree/main/packages/rim/docs/README.md)
- External Verifier JSON Protocol v1 & Roadmap: [verifier-protocol-and-roadmap.md](https://github.com/iyowei/clis/blob/main/packages/rim/docs/designs/verifier-protocol-and-roadmap.md)
