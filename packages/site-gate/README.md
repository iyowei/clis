# `@iyowei/site-gate`

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/site-gate/README.zh-CN.md)

Full-stack black-box website audit and release gate API (Bun-first, Node.js `>= 22.18.0` fallback) built on five unified probes (`proto`, `sec`, `perf`, `quality`, `load`), bundled programmatic Lighthouse, native Chrome CDP H2/H3 MTU and smoke engines, DNS-pinned SSRF protection, waivers, per-host baselines, and self-contained HTML summary reports.

## Features

- **Five unified probes**: `proto` (3 encodings, `304`, QUIC/IW10 & explicit budgets, preloads, H2 vs H3 MTU), `sec` (CSP3, security headers, fingerprint leaks, optional `testssl.sh`), `perf` (bundled `lighthouse@13.7.0`, `--cold-gpu`, long tasks, waivers, `PerfRunnerAdapter`), `quality` (CDP smoke + E2E steps, dead-link/redirect/anchor scanner, optional `lychee`/`axe`), and `load` (guarded short-duration load with hardcoded caps & `--allow-load`).
- **Zero global `lighthouse` setup**: ships pinned programmatic `lighthouse@13.7.0` lazy-loaded in-process on demand.
- **Bun-first, Node fallback**: uses `Bun.serve`, `Bun.file`, `Bun.write`, and `Bun.sleep` on Bun with clean `node:http` / `node:fs` fallback on Node.js `>= 22.18.0`.
- **Hardened security boundaries**: DNS IP pinning against SSRF/rebinding, manual hop-by-hop redirect validation, scrubbed child process environments, prototype-pollution protection, C1/ANSI terminal sanitization, and strict HTML XSS escaping.
- **Anti-false-green `--strict` & native bilingual (`zh` / `en`)**: treats unexpected `skip`, missing scores (`null`), `runtimeError`, and zero executed checks as gate failures while supporting explicit `WAIVED` rules.

## Programmatic Usage

```ts
import { diagnoseSiteGate, runSiteGate } from '@iyowei/site-gate';

const doctor = diagnoseSiteGate({ locale: 'en' });
console.log(doctor.runtime, doctor.lighthouse.version, doctor.adapters);

const report = await runSiteGate({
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

- CLI wrapper: [`@iyowei/site-gate-cli`](https://github.com/iyowei/clis/tree/main/packages/site-gate-cli#readme)
- Product design & ADRs (`0033-0035`): [packages/site-gate/docs](https://github.com/iyowei/clis/tree/main/packages/site-gate/docs/README.md)
