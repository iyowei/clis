/**
 * `@iyowei/rig` 运行态资源预算与 OCI HEALTHCHECK 规则回归测试。
 */
import { afterEach, beforeEach, describe, expect, it } from 'bun:test';

import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  parseContainerStatsOutput,
  parseDockerSizeBytes,
  runRig,
} from './index.ts';

function writeTree(root: string, files: Record<string, string>): void {
  for (const [rel, content] of Object.entries(files)) {
    const abs = join(root, rel);
    mkdirSync(join(abs, '..'), { recursive: true });
    writeFileSync(abs, content, 'utf8');
  }
}

describe('@iyowei/rig runtime budgets & OCI healthcheck', () => {
  let tmpRoot = '';

  beforeEach(() => {
    tmpRoot = mkdtempSync(join(tmpdir(), 'rig-runtime-budget-test-'));
  });

  afterEach(() => {
    if (tmpRoot) rmSync(tmpRoot, { recursive: true, force: true });
  });

  it('warns when Containerfile HEALTHCHECK would be dropped by OCI format', async () => {
    writeTree(tmpRoot, {
      'package.json': '{"name":"hc"}',
      'bun.lock': '{}\n',
      '.gitignore': '.env*\n',
      'src/index.ts': 'process.once("SIGTERM", () => {});',
      Containerfile: [
        'FROM docker.io/oven/bun:1.4.5-alpine',
        'WORKDIR /app',
        'USER bun',
        'HEALTHCHECK --interval=30s CMD bun -e "fetch(\'http://127.0.0.1:9292/health\')"',
        'CMD ["bun", "./src/index.ts"]',
      ].join('\n'),
    });
    const report = await runRig({
      targetDir: tmpRoot,
      only: ['container'],
      locale: 'en',
    });
    const check = report.verdict.checks.find(
      (c) => c.id === 'container:oci-healthcheck',
    );
    expect(check?.status).toBe('warn');
    expect(check?.detail).toContain('HEALTHCHECK');
  });

  it('parses container stats sizes and enforces runtime memory/growth/cpu budgets', async () => {
    expect(parseDockerSizeBytes('3.5MB')).toBeCloseTo(3_500_000, 0);
    expect(parseDockerSizeBytes('2MiB')).toBe(2 * 1024 * 1024);
    expect(parseDockerSizeBytes('bogus')).toBeNull();
    expect(parseContainerStatsOutput('3.5MB / 192MB|0.4%\n')).toEqual({
      memoryBytes: 3_500_000,
      cpuPct: 0.4,
    });
    expect(parseContainerStatsOutput('--|--\n')).toBeNull();

    writeTree(tmpRoot, {
      'package.json': '{"name":"rt-budget"}',
      'bun.lock': '{}\n',
      '.gitignore': '.env*\n',
      'src/index.ts': 'process.once("SIGTERM", () => {});',
      '.rig.json': JSON.stringify({
        runtime: {
          enabled: true,
          image: 'demo:verify',
          startupWaitMs: 20,
          statsIntervalMs: 120,
          memoryLimitMb: 8,
          memoryGrowthLimitMb: 0.5,
          cpuLimitPct: 5,
        },
      }),
    });
    const makeDeps = (samples: readonly string[]) => {
      let statsCall = 0;
      return {
        resolveBin: (name: string) =>
          name === 'podman' ? '/usr/bin/podman' : null,
        execFile: async (_bin: string, args: readonly string[]) => {
          if (args[0] === 'inspect' && args[2] === '{{.State.Running}}') {
            return { status: 0, stdout: 'true\n', stderr: '' };
          }
          if (args[0] === 'inspect' && args[2] === '{{.State.ExitCode}}') {
            return { status: 0, stdout: '0\n', stderr: '' };
          }
          if (args[0] === 'stats') {
            const out =
              samples[Math.min(statsCall, samples.length - 1)] ?? '--|--';
            statsCall += 1;
            return { status: 0, stdout: out, stderr: '' };
          }
          if (args[0] === 'logs') {
            return {
              status: 0,
              stdout:
                '{"time":"2026-12-08T00:00:00Z","level":"info","msg":"started"}\n',
              stderr: '',
            };
          }
          return { status: 0, stdout: 'ok\n', stderr: '' };
        },
      };
    };

    const passReport = await runRig({
      targetDir: tmpRoot,
      only: ['twelve-factor'],
      strict: true,
      locale: 'en',
      deps: makeDeps(['3.5MB / 192MB|0.4%\n', '3.7MB / 192MB|0.6%\n']),
    });
    expect(passReport.passed).toBe(true);
    expect(
      passReport.verdict.checks.find(
        (c) => c.id === '12f:runtime-memory-budget',
      )?.status,
    ).toBe('pass');
    expect(
      passReport.verdict.checks.find(
        (c) => c.id === '12f:runtime-memory-growth',
      )?.status,
    ).toBe('pass');
    expect(
      passReport.verdict.checks.find((c) => c.id === '12f:runtime-cpu-budget')
        ?.status,
    ).toBe('pass');

    const failReport = await runRig({
      targetDir: tmpRoot,
      only: ['twelve-factor'],
      strict: true,
      locale: 'en',
      deps: makeDeps(['12MB / 192MB|22.5%\n', '16MB / 192MB|22.5%\n']),
    });
    expect(failReport.passed).toBe(false);
    const failedIds = new Set(failReport.verdict.failures.map((f) => f.id));
    expect(failedIds.has('12f:runtime-memory-budget')).toBe(true);
    expect(failedIds.has('12f:runtime-memory-growth')).toBe(true);
    expect(failedIds.has('12f:runtime-cpu-budget')).toBe(true);
  });
});
