/**
 * `@iyowei/rim` 噪声指标边缘重跑稳定器 (`--noise-retries`) 与基线 `gitCommit` 归因测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  assessBorderlinePerfFailure,
  computeBaselineDiff,
  extractBaselineEntry,
  extractLighthouseSummary,
  renderHtmlReport,
  resolveGitHeadCommit,
  runRim,
  runWithPerfStabilization,
  validateRimConfig,
} from './index.ts';
import type { LighthousePresetSummary, LighthouseThresholds } from './types.ts';

const tmpDirs: string[] = [];
function makeTmpDir(prefix: string): string {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tmpDirs.push(dir);
  return dir;
}

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 20_000);

function makeLhr(
  opts: {
    perf?: number | null;
    a11y?: number | null;
    bp?: number | null;
    seo?: number | null;
    longTasks?: Array<{ url: string; startTime: number; duration: number }>;
    tbtMs?: number;
    cls?: number;
    runtimeError?: { code: string; message: string };
  } = {},
): Record<string, unknown> {
  return {
    categories: {
      performance: { score: opts.perf === undefined ? 0.99 : opts.perf },
      accessibility: { score: opts.a11y === undefined ? 1 : opts.a11y },
      'best-practices': { score: opts.bp === undefined ? 1 : opts.bp },
      seo: { score: opts.seo === undefined ? 1 : opts.seo },
    },
    audits: {
      'first-contentful-paint': { displayValue: '0.4 s', score: 1 },
      'largest-contentful-paint': { displayValue: '0.6 s', score: 1 },
      'total-blocking-time': {
        displayValue: `${opts.tbtMs ?? 0} ms`,
        numericValue: opts.tbtMs ?? 0,
        score: (opts.tbtMs ?? 0) <= 200 ? 1 : 0.5,
      },
      'cumulative-layout-shift': {
        displayValue: String(opts.cls ?? 0),
        numericValue: opts.cls ?? 0,
        score: (opts.cls ?? 0) <= 0.1 ? 1 : 0.5,
      },
      'speed-index': { displayValue: '0.5 s', score: 1 },
      'server-response-time': {
        displayValue: '12 ms',
        numericValue: 12,
        score: 1,
      },
      'long-tasks': {
        score: 1,
        scoreDisplayMode: 'informative',
        details: { items: opts.longTasks ?? [] },
      },
    },
    ...(opts.runtimeError !== undefined
      ? { runtimeError: opts.runtimeError }
      : {}),
  };
}

describe('噪声指标边缘重跑稳定器 (--noise-retries)', () => {
  const baseThresholds: LighthouseThresholds = {
    performance: 98,
    accessibility: 100,
    bestPractices: 100,
    seo: 100,
    maxLongTasks: 0,
    maxTbtMs: 100,
    maxCls: 0.05,
  };

  const makeSummary = (
    opts: Parameters<typeof makeLhr>[0],
  ): LighthousePresetSummary =>
    extractLighthouseSummary({
      lhr: makeLhr(opts),
      preset: 'mobile',
      elapsedMs: 400,
    });

  test('assessBorderlinePerfFailure 仅放行边缘噪声指标, 绝不重试确定性失败', () => {
    const borderlinePerf = assessBorderlinePerfFailure(
      makeSummary({ perf: 0.96 }),
      baseThresholds,
    );
    expect(borderlinePerf.retryable).toBe(true);
    expect(borderlinePerf.borderlineRules).toEqual(['perf:mobile:performance']);

    const severePerf = assessBorderlinePerfFailure(
      makeSummary({ perf: 0.85 }),
      baseThresholds,
    );
    expect(severePerf.retryable).toBe(false);
    expect(severePerf.nonBorderlineRules).toEqual(['perf:mobile:performance']);

    const detA11y = assessBorderlinePerfFailure(
      makeSummary({ perf: 0.96, a11y: 0.95 }),
      baseThresholds,
    );
    expect(detA11y.retryable).toBe(false);
    expect(detA11y.deterministicFailures).toContain(
      'perf:mobile:accessibility',
    );

    const detRuntime = assessBorderlinePerfFailure(
      makeSummary({
        perf: 0.96,
        runtimeError: { code: 'ERR', message: 'boom' },
      }),
      baseThresholds,
    );
    expect(detRuntime.retryable).toBe(false);

    const borderlineLongTask = assessBorderlinePerfFailure(
      makeSummary({
        perf: 0.99,
        longTasks: [{ url: 'app.js', startTime: 10, duration: 58 }],
      }),
      baseThresholds,
    );
    expect(borderlineLongTask.retryable).toBe(true);
    expect(borderlineLongTask.borderlineRules).toEqual([
      'perf:mobile:long-tasks',
    ]);
  });

  test('严格串行重跑: 边缘波动在 noiseRetries=1 下收敛, noiseRetries=2 要求严格多数 2/3', async () => {
    const events: string[] = [];
    let calls = 0;
    const dir = makeTmpDir('rim-noise-seq-');
    mkdirSync(join(dir, 'dist'), { recursive: true });
    writeFileSync(join(dir, 'dist', 'index.html'), '<h1>hi</h1>');

    const report = await runRim(
      {
        cwd: dir,
        only: ['perf'],
        devices: ['mobile'],
        minPerf: 98,
        noiseRetries: 1,
        strict: true,
        writeReports: false,
        locale: 'en',
      },
      {
        resolveChrome: () => ({ path: '/mock/chrome', source: 'standard' }),
        launchChromeFn: async () => {
          const id = calls + 1;
          events.push(`launch:${id}`);
          return {
            port: 19220 + id,
            chromePath: '/mock/chrome',
            cleanup: async () => {
              events.push(`cleanup:${id}`);
            },
          };
        },
        lighthouseRunner: async () => {
          calls += 1;
          events.push(`run:${calls}`);
          return { lhr: makeLhr({ perf: calls === 1 ? 0.96 : 0.99 }) };
        },
      },
    );

    expect(calls).toBe(2);
    expect(events).toEqual([
      'launch:1',
      'run:1',
      'cleanup:1',
      'launch:2',
      'run:2',
      'cleanup:2',
    ]);
    expect(report.passed).toBe(true);
    const st = report.lighthouse.summaries[0]?.stabilization;
    expect(st?.retried).toBe(true);
    expect(st?.stabilized).toBe(true);
    expect(st?.attempts).toBe(2);
    expect(st?.samples.map((s) => s.performance)).toEqual([96, 99]);

    const seqScores = [0.96, 0.99, 0.96];
    let idx = 0;
    const majorityFail = await runWithPerfStabilization({
      noiseRetries: 2,
      thresholds: baseThresholds,
      runAttempt: async () => {
        const score = seqScores[idx]!;
        idx += 1;
        return makeSummary({ perf: score });
      },
    });
    expect(majorityFail.stabilization?.stabilized).toBe(false);
    expect(majorityFail.stabilization?.attempts).toBe(3);

    let earlyCalls = 0;
    const earlyStop = await runWithPerfStabilization({
      noiseRetries: 2,
      thresholds: baseThresholds,
      runAttempt: async () => {
        earlyCalls += 1;
        return makeSummary({ perf: 0.96 });
      },
    });
    expect(earlyCalls).toBe(2);
    expect(earlyStop.stabilization?.stabilized).toBe(false);
  });

  test('validateRimConfig 校验 perf.noiseRetries 与顶层 noiseRetries 边界', () => {
    expect(
      validateRimConfig({ perf: { enabled: true, noiseRetries: 2 } }, 'en').perf
        ?.noiseRetries,
    ).toBe(2);
    expect(validateRimConfig({ noiseRetries: 0 }, 'en').noiseRetries).toBe(0);
    expect(() =>
      validateRimConfig({ perf: { noiseRetries: 6 } }, 'en'),
    ).toThrow();
    expect(() => validateRimConfig({ noiseRetries: -1 }, 'en')).toThrow();
    expect(() =>
      validateRimConfig({ perf: { noiseRetries: 1.9 } }, 'en'),
    ).toThrow();
    expect(() => validateRimConfig({ noiseRetries: 1.5 }, 'en')).toThrow();
  });

  test('靶向 --rule perf:mobile:performance 在无关类别失分时仍允许边缘噪声重跑', async () => {
    const dir = makeTmpDir('rim-noise-targeted-');
    mkdirSync(join(dir, 'dist'), { recursive: true });
    writeFileSync(join(dir, 'dist', 'index.html'), '<h1>hi</h1>');

    let calls = 0;
    const report = await runRim(
      {
        cwd: dir,
        only: ['perf'],
        devices: ['mobile'],
        rules: ['perf:mobile:performance'],
        minPerf: 98,
        noiseRetries: 1,
        strict: true,
        writeReports: false,
        locale: 'en',
      },
      {
        resolveChrome: () => ({ path: '/mock/chrome', source: 'standard' }),
        launchChromeFn: async () => ({
          port: 19222,
          chromePath: '/mock/chrome',
          cleanup: async () => {},
        }),
        lighthouseRunner: async () => {
          calls += 1;
          return {
            lhr: makeLhr({ perf: calls === 1 ? 0.96 : 0.99, a11y: 0.5 }),
          };
        },
      },
    );
    expect(calls).toBe(2);
    expect(report.passed).toBe(true);
    expect(report.lighthouse.summaries[0]?.stabilization?.stabilized).toBe(
      true,
    );
  });
});

describe('基线 gitCommit 归因与 HTML 报告安全渲染', () => {
  test('resolveGitHeadCommit 支持标准仓、detached HEAD、worktree 与 packed-refs', () => {
    const repoSha = resolveGitHeadCommit(process.cwd());
    expect(repoSha).toMatch(/^[0-9a-f]{40}$/);

    const nonGit = makeTmpDir('rim-nogit-');
    expect(resolveGitHeadCommit(nonGit)).toBeNull();

    const detached = makeTmpDir('rim-detached-');
    mkdirSync(join(detached, '.git'), { recursive: true });
    const shaA = 'a'.repeat(40);
    writeFileSync(join(detached, '.git', 'HEAD'), `${shaA}\n`);
    expect(resolveGitHeadCommit(detached)).toBe(shaA);

    const mainGit = makeTmpDir('rim-packed-');
    const shaB = 'b'.repeat(40);
    mkdirSync(join(mainGit, 'worktrees', 'wt1'), { recursive: true });
    writeFileSync(
      join(mainGit, 'packed-refs'),
      `# comment\n${shaB} refs/heads/feature/test\n`,
    );
    writeFileSync(join(mainGit, 'worktrees', 'wt1', 'commondir'), '../..\n');
    writeFileSync(
      join(mainGit, 'worktrees', 'wt1', 'HEAD'),
      'ref: refs/heads/feature/test\n',
    );
    const wtDir = makeTmpDir('rim-wt-');
    writeFileSync(
      join(wtDir, '.git'),
      `gitdir: ${join(mainGit, 'worktrees', 'wt1')}\n`,
    );
    expect(resolveGitHeadCommit(wtDir)).toBe(shaB);
  });

  test('基线条目记录 gitCommit 与 runtime, diff 与 HTML 报告正确呈现', async () => {
    const dir = makeTmpDir('rim-base-commit-');
    mkdirSync(join(dir, 'dist'), { recursive: true });
    writeFileSync(join(dir, 'dist', 'index.html'), '<h1>ok</h1>');
    const report = await runRim({ cwd: dir, preset: 'quick', locale: 'en' });

    const sha1 = '1'.repeat(40);
    const sha2 = '2'.repeat(40);
    const e1 = extractBaselineEntry(
      report,
      '2026-12-06T00:00:00.000Z',
      'local-demo',
      sha1,
    );
    const e2 = extractBaselineEntry(
      report,
      '2026-12-06T01:00:00.000Z',
      'local-demo',
      sha2,
    );
    expect(e1.gitCommit).toBe(sha1);
    expect(e1.runtime?.name).toBeDefined();

    const diff = computeBaselineDiff(e1, e2);
    expect(diff.previousGitCommit).toBe(sha1);
    expect(diff.currentGitCommit).toBe(sha2);

    const html = renderHtmlReport({ ...report, baselineDiff: diff }, 'en');
    expect(html).toContain('1111111');
    expect(html).toContain('2222222');
    expect(html).toContain('repro:');
  });
});
