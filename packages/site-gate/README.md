# `@iyowei/site-gate`

**English** | [中文](https://github.com/iyowei/clis/blob/main/packages/site-gate/README.zh-CN.md)

Bun-first programmable site quality gate API (Node.js `>= 22.18.0` fallback) combining bundled programmatic Lighthouse, concurrent HTTP & security-header verification, zero-dependency native Chrome CDP runtime smoke / declarative E2E steps, default auto-detected static server & optional module/command bridges, and strict anti-false-green `SKIP` enforcement.

## Features

- **Zero global `lighthouse` setup**: ships pinned programmatic `lighthouse@13.7.0` lazy-loaded in-process on demand (0ms overhead for non-audit calls).
- **Bun-first, Node fallback**: uses `Bun.serve`, `Bun.file`, `Bun.write`, and `Bun.sleep` on Bun with clean `node:http` / `node:fs` fallback on Node.js `>= 22.18.0`.
- **Default & optional bridges**: auto-serves `dist/web` / `dist` / `build` / `out` / `public` with `.br`/`.gz` negotiation, or mounts in-process module bridges (`fetch` / `factory` / `server`) and zero-shell command bridges.
- **Anti-false-green `--strict`**: treats unexpected `skip`, missing Lighthouse category scores (`null`), `runtimeError`, and zero executed checks as gate failures.
- **Native bilingual (`zh` / `en`)**: pass `locale: 'en'` or `'zh'` directly on API calls.

## Programmatic Usage

```ts
import { diagnoseSiteGate, runSiteGate } from '@iyowei/site-gate';

const doctor = diagnoseSiteGate({ locale: 'en' });
console.log(doctor.runtime, doctor.lighthouse.version, doctor.chrome.path);

const report = await runSiteGate({
  url: 'https://example.com',
  presets: ['mobile'],
  only: ['http', 'lighthouse'],
  strict: true,
  writeReports: false,
  locale: 'en',
});
console.log(report.passed, report.verdict.executedCount);
```

## Documentation

- CLI wrapper: [`@iyowei/site-gate-cli`](https://github.com/iyowei/clis/tree/main/packages/site-gate-cli#readme)
- Product design & ADRs (`0033-0034`): [packages/site-gate/docs](https://github.com/iyowei/clis/tree/main/packages/site-gate/docs/README.md)
