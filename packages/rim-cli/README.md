# `@iyowei/rim-cli`

[![CI & Release](https://github.com/iyowei/clis/actions/workflows/release.yml/badge.svg)](https://github.com/iyowei/clis/actions/workflows/release.yml)
[![npm version](https://img.shields.io/npm/v/@iyowei/rim-cli)](https://www.npmjs.com/package/@iyowei/rim-cli)
[![npm downloads](https://img.shields.io/npm/dm/@iyowei/rim-cli)](https://www.npmjs.com/package/@iyowei/rim-cli)
![node](https://img.shields.io/node/v/%40iyowei%2Frim-cli)
![bun](https://img.shields.io/badge/dynamic/json?url=https%3A%2F%2Fraw.githubusercontent.com%2Fiyowei%2Fclis%2Fmain%2Fpackage.json&query=%24.packageManager&label=bun)

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/rim-cli/README.zh-CN.md)

`rim` is an all-in-one black-box website audit and release gate CLI (Bun-first, with clean Node.js `>= 22.18.0` fallback).

Install `rim` once and every probe works out of the box: protocol & compression, security headers & TLS, Lighthouse performance, runtime smoke, link/anchor scanning, WCAG accessibility, and bounded load testing — no extra global CLI tools required (browser-based probes simply reuse your local Chrome / Chromium / Edge). For programmatic use in scripts or pipelines, see [`@iyowei/rim`](https://github.com/iyowei/clis/blob/main/packages/rim/README.md).

## Installation

### 1. Homebrew (macOS / Linux)

Installs from the official tap ([`iyowei/homebrew-tap`](https://github.com/iyowei/homebrew-tap)) using Homebrew's `bun` runtime with pre-bundled offline `lighthouse` and `axe-core` dependencies (zero extra installs):

```shell
brew install iyowei/tap/rim
```

### 2. One-click script (macOS / Linux / Windows, no Node / Bun required)

```shell
# macOS / Linux
curl -fsSL https://raw.githubusercontent.com/iyowei/clis/main/packages/rim-cli/install.sh | sh
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/iyowei/clis/main/packages/rim-cli/install.ps1 | iex
```

### 3. Package manager or zero-install run

```shell
bun install -g @iyowei/rim-cli
npm install -g @iyowei/rim-cli
bunx @iyowei/rim-cli --help
```

## Quick Start

```shell
# 1. Run in a project folder: auto-detect .rim.json or local build output (ci preset)
rim

# 2. Fast zero-browser audit against a live site (protocol, compression, cache, headers, CSP3)
rim https://example.com --preset quick

# 3. CI strict gate (exits 1 on failed budgets/thresholds, unexpected SKIP, or zero checks)
rim --preset ci --strict

# 4. Full 5-probe audit (mobile only, skip Lighthouse report files, explicit --allow-load)
rim https://example.com --preset full --allow-load --device mobile --no-report

# 5. Save a host baseline, show metric diffs, and write a single-file HTML summary
rim https://example.com --preset quick --save-baseline --diff --html report.html

# 6. Read-only check of runtime, browser, built-in engines, and optional external tools
rim doctor

# 7. Generate a starter .rim.json in the current directory
rim init --yes
```

## Choosing a Preset (`--preset`)

- **`quick`**: zero-browser fast check running `proto` + `sec` (finishes in seconds; great right after deploy).
- **`ci`** (default): pre-release gate running `proto` + `sec` + `perf`, plus `quality` when smoke is configured.
- **`full`**: deep end-to-end audit enabling all five probes (including built-in TLS matrix, external links, bundled `axe-core`, and guarded load).

Use `--only <list>` or `--skip <list>` to pick individual probes (`proto,sec,perf,quality,load`), or `--rule <id>` (repeatable / comma-separated) to replay a single rule in seconds without launching unrelated probes. Browser device profiles are controlled separately via `--device <mobile|desktop|both>`.

## Layer 1: Built-in Checks (Install `rim` Only, Zero Extra Setup)

Every check below ships directly inside `rim` and runs with no extra global CLI installs.

### 1. `proto` (Protocol, Compression, Caching & First-Packet Budgets)

- **Status & TTFB**: verifies HTTP `200` on entry routes and optional `TTFB` ceilings.
- **Exact 3-encoding wire bytes**: issues real `identity`, `gzip`, and `br` GET requests and measures exact compressed bytes on the wire (works accurately even for chunked responses); warns when compression or Brotli is missing.
- **Caching & revalidation**: checks `Vary: Accept-Encoding`, `ETag` / `Last-Modified`, and `Cache-Control` (warns if HTML is marked `immutable` or missing `Cache-Control`), and sends `If-None-Match` to verify `304 Not Modified`.
- **First-packet budgets & preloads**: checks against QUIC (`12 KB`) / TCP IW10 (`14.6 KB`) guidelines plus custom hard limits (`htmlBrBytes`, `totalCriticalBrBytes`) across HTML and preloaded assets (`<link rel="preload">` and HTTP `Link` headers).
- **Per-route wire budgets**: `http.routes[].maxWireBytes` enforces an exact wire-byte ceiling on API/SSE-hydration endpoints (e.g. `/api/summary`, `/api/history?range=14d&format=col2`) including compressed responses.
- **HTTP/2 vs HTTP/3 (QUIC) path MTU probe**: on HTTPS targets in `ci`/`full`, compares H2 and H3 loads in headless Chrome to catch QUIC path MTU blackholes and silent protocol fallbacks.

### 2. `sec` (Security Headers, CSP3 & Native TLS)

- **CSP3 policy audit**: parses single or comma-separated `Content-Security-Policy` headers, checks `script-src`/`script-src-elem`/`script-src-attr` and `style-src`/`style-src-elem`/`style-src-attr` independently, blocks bare `'unsafe-inline'` and JS `'unsafe-eval'`, allows `'wasm-unsafe-eval'`, avoids false-positive `sec:csp-style-unsafe-inline` warnings when scripts are strictly locked down and `style-src-elem` is converged (leaving only `style-src-attr 'unsafe-inline'` for inline `style="..."` attributes), and audits `frame-ancestors`, `base-uri`, and `object-src 'none'`. WARN rules matched by `waivers[]` become `WAIVED` and are deducted from `secWarnings`.
- **Core security headers**: checks `HSTS` (HTTPS only, warns under 180 days), `X-Content-Type-Options: nosniff`, `X-Frame-Options`, `Referrer-Policy`, `COOP`, and `Permissions-Policy`.
- **Server fingerprint leak checks**: flags exposed `Server` / `X-Powered-By` headers (extensible via `forbidHeaders`).
- **Built-in native TLS audit (`node:tls`)**: automatic in `full` (or `sec.checkTls: true`); concurrently probes TLS `1.3` / `1.2` / `1.1` / `1.0` (fails if deprecated 1.0/1.1 is offered), validates trust chain and hostname, checks certificate expiry (`< 7d` fail, `< 30d` warn), public key strength (`RSA >= 2048`, `EC >= 224`), weak ciphers, and ALPN (`h2` / `http/1.1`).

### 3. `perf` (Lighthouse Performance & Web Vitals)

- **Bundled `lighthouse@13.7.0`**: lazy-loaded in-process only when `perf` runs (zero startup cost otherwise); supports `mobile`, `desktop`, or `both` across multiple `--path` routes.
- **Category scores, per-device budgets & explicit `siteProfile`**: enforces thresholds on Performance, Accessibility, Best Practices, and SEO, and reports FCP, LCP, TBT, CLS, SI, and TTFB. Supports per-device overrides (`perf.mobile` / `perf.desktop` in `.rim.json` or `--mobile-min-perf` / `--desktop-min-perf` / `--mobile-max-long-tasks` / `--desktop-max-long-tasks`) and optional explicit `--site-profile` (`landing` strictest default | `app` | `docs-spa`, recorded in `report.siteProfile` and `report.runtime.profile`, never auto-downgraded).
- **Main-thread & AI root-cause diagnostics**: reports main-thread long tasks (`> 50ms`), main-thread breakdown, top script bootup timings, plus direct JSON root-cause summaries (`lcpElement` with DOM selector/nodeLabel/TTFB/renderDelay, Top 5 `opportunities` across `unminified-javascript`/`unused-javascript`/`cache-insight`/`render-blocking-insight`, and `deprecations` / `consoleErrors` with API name and `sourceCodeLocation`); supports `--cold-gpu`, `--cpu-slowdown`, and `--noise-retries <0-5>` (default `1`) to sequentially stabilize borderline performance jitter while never retrying deterministic failures.
- **Transparent waivers**: rules matched by `waivers[]` appear explicitly as `WAIVED` with their reason instead of failing the gate.

### 4. `quality` (Runtime Smoke, Links & Accessibility)

- **Chrome CDP runtime smoke**: fails on uncaught page exceptions, `console.error`, or failed same-origin requests; supports declarative E2E steps (`viewport`, `navigate`, `waitUntil`, `click`, `setValue`, `assert`).
- **Built-in link & anchor scanner**: checks same-origin `<a>`, `<img>`, `<script>`, `<link>`, `srcset`, media, and `<iframe>` targets for broken links, redirect chains (`> 2` hops), and broken in-page or cross-page `#anchor` targets; in `full` (or `quality.checkExternalLinks: true`), also verifies external links with per-host concurrency caps (`2`), anti-bot `403`/`429` classification, and strict SSRF pinning.
- **Bundled `axe-core@4.14.1` accessibility audit**: automatic in `full` (or `quality.checkAxe: true`); injects `axe-core` over native Chrome CDP (works under strict CSP and reuses the smoke browser session) and integrates with `waivers[]`.

### 5. `load` (Bounded Concurrency Load Test)

- **Opt-in with public-host guard**: only runs with `--only load` or `--preset full`, and refuses to hit non-loopback public targets unless `--allow-load` is explicitly passed.
- **Built-in `node:http2` + keep-alive runner**: negotiates TLS ALPN automatically to use pooled HTTP/2 multiplexed streams (`h2`) or HTTP/1.1 keep-alive pooling, reporting RPS, throughput, status counts, and TTFB / total latency `p50` / `p95` / `p99`.
- **Hardcoded safety caps**: concurrency `<= 20`, duration `<= 15s`, total requests `<= 500`, and redirects disabled so a stray run cannot overwhelm production.

## Layer 2: Optional External Enhancements (Zero Impact When Missing)

You do not need any of these tools for daily development or CI — Layer 1 already covers every probe natively. Only install one if you want its specialized depth and enable it explicitly in config (run `rim doctor` anytime to see status and install hints):

- **`testssl.sh`** (`sec.runTestssl: true`): exhaustive historical TLS CVE and compliance scanning beyond the built-in TLS matrix & certificate checks.
- **`oha` / `h2load`** (`load.runner: "oha" | "h2load"`): native Rust/C load generators when you want to swap or cross-check against the built-in `node:http2` runner.
- **`lychee`** (`quality.runLychee: true`): high-concurrency external link checking for very large multi-hundred-link sites.
- **`axe` (`@axe-core/cli`)** (`quality.runAxe: true`): external axe CLI runner when your pipeline pins a separate external version.

## Targets & Local Bridges

- **Live URL**: pass `http(s)://...` directly (e.g. `rim https://example.com`) to skip local server startup.
- **Config discovery**: `--config` > `RIM_CONFIG` > `.rim.json` > `rim.config.json` > `.rimrc.json` > `package.json#rim`.
- **Zero-config static server & smart `rim init`**: if no config exists, `rim` looks for `index.html` in `dist/web`, `dist`, `storybook-static`, `.vitepress/dist`, `docs/.vitepress/dist`, `build`, `out`, `_site`, `site`, `public`, or `.` and serves it on `127.0.0.1:0` with `.br`/`.gz` negotiation and `304` support (override via `--serve-dir`). When `rim init` detects `package.json#scripts.serve` or `scripts.preview` without a static output dir or alongside custom server/header signals (such as `serve.ts` or `_headers`), it prefers generating `bridge.type: "command"` so audits test your real response headers and CSP.
- **App bridges**: mount an in-process JS/TS module (`--bridge` / `bridge.type = "module"`) or run any command (`--start` / `bridge.type = "command"`), with automatic LIFO cleanup on exit or `Ctrl+C`.

## Baselines, Reports & CLI Contract

- **Host baselines**: stored in `~/.cache/rim/<host>/history.jsonl` with optional `gitCommit` & `runtime` attribution via `--save-baseline`, `--diff`, and `rim baseline list|diff|prune`.
- **AI-friendly feedback**: every finding and verdict check includes structured `owner` (`app-code` | `edge-config` | `infra-tls` | `third-party` | `test-env`) and a minimal copyable `repro` command (`rim ... --only <probe> --rule <id>`).
- **Single-file summary report**: pass `--html <path>` for a self-contained, XSS-escaped HTML summary.
- **Environment variables**: `RIM_CONFIG` (config path), `RIM_CHROME_PATH` / `CHROME_PATH` (browser path), `RIM_LANG` / `CLIS_LANG` (display language), `RIM_NO_COLOR` / `NO_COLOR` (disable ANSI color).
- **Language & JSON contract**: language flag is locked to `--lang <system|en|zh>` (`--locale` is rejected); every command supports `--json` with deterministic `{ ok: true, ... }` / `{ ok: false, error: { code, message } }` envelopes.
- **Built-in maintenance commands**: `rim lang [system|en|zh]`, `rim update [--check]`, and `rim uninstall [--dry-run]`.

## Documentation

- CLI command surface & JSON payloads: [packages/rim-cli/docs](https://github.com/iyowei/clis/tree/main/packages/rim-cli/docs/README.md)
- Programmable API & ADRs (`0033-0036`): [`@iyowei/rim`](https://github.com/iyowei/clis/blob/main/packages/rim/README.md)
- External Verifier JSON Protocol v1 & Roadmap (Web boundary + future Native App / Embedded HIL sibling CLIs): [verifier-protocol-and-roadmap.md](https://github.com/iyowei/clis/blob/main/packages/rim/docs/designs/verifier-protocol-and-roadmap.md)
