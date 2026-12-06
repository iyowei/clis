/**
 * `@iyowei/site-gate` 基准总编排入口 (`packages/site-gate/bench/run.ts`):
 * 同时支持 Bun 与 Node.js (>= 22.18.0) 运行, 驱动 `core.bench.ts` 并输出人类摘要或 JSON 载荷。
 * 用法: `bun bench/run.ts [--quick] [--json] [--label r1] [--case <name>]`
 *       `node --experimental-strip-types packages/site-gate/bench/run.ts --quick --json`
 */
import { appendFile, mkdir } from 'node:fs/promises';
import { dirname } from 'node:path';

import { RESULTS_FILE, runCoreBench } from './core.bench.ts';

const argv = process.argv.slice(2);
const jsonMode = argv.includes('--json');
const quickMode = argv.includes('--quick');
const labelIdx = argv.indexOf('--label');
const label = labelIdx >= 0 ? (argv[labelIdx + 1] ?? 'unlabeled') : 'unlabeled';
const caseIdx = argv.indexOf('--case');
const caseFilter = caseIdx >= 0 ? argv[caseIdx + 1] : undefined;

const samples = runCoreBench({ quick: quickMode, caseFilter });
const isBun = typeof (globalThis as { Bun?: unknown }).Bun !== 'undefined';
const runtime = isBun ? 'bun' : 'node';
const runtimeVersion = isBun
  ? (process.versions.bun ?? 'unknown')
  : process.version.replace(/^v/, '');

if (jsonMode) {
  process.stdout.write(
    `${JSON.stringify({
      schemaVersion: 1,
      package: '@iyowei/site-gate',
      runtime,
      runtimeVersion,
      suite: quickMode ? 'quick' : 'full',
      label,
      cases: samples,
    })}\n`,
  );
} else {
  console.log(
    `\n=== @iyowei/site-gate Bench (${runtime} ${runtimeVersion}) ===`,
  );
  for (const s of samples) {
    console.log(
      `${s.case.padEnd(16)} ${s.name.padEnd(24)} min=${s.minMs.toFixed(2)}ms  median=${s.medianMs.toFixed(2)}ms  p95=${s.p95Ms.toFixed(2)}ms  ops/s=${s.opsPerSec}`,
    );
  }
  await mkdir(dirname(RESULTS_FILE), { recursive: true });
  for (const s of samples) {
    await appendFile(
      RESULTS_FILE,
      `${JSON.stringify({ ts: Date.now(), runtime, runtimeVersion, label, ...s })}\n`,
    );
  }
  console.log(`\nArchived ${samples.length} sample(s) -> ${RESULTS_FILE}`);
}
