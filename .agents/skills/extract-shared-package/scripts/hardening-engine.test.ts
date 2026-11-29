import { afterAll, describe, expect, test } from 'bun:test';

import { mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

import { scanWorkspace } from './analyzer.ts';
import { resolveHomeTmpBase } from './ledger.ts';
import {
  hasMarkdownLinkToPkgReadme,
  lintExtractedPackage,
} from './package-lint.ts';
import { lintReabsorbedTarget } from './reabsorb-lint.ts';
import type { ExtractLedger } from './types.ts';
import { buildWorkspaceGraph } from './workspace-graph.ts';

const tmpRoots: string[] = [];

function makeSandboxRepo(files: Record<string, unknown>): string {
  const home =
    process.env.HOME?.trim() || process.env.USERPROFILE?.trim() || '.';
  const dir = join(
    home,
    'tmp',
    `extract-harden-e-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
  );
  mkdirSync(dir, { recursive: true });
  tmpRoots.push(dir);
  for (const [rel, content] of Object.entries(files)) {
    const abs = join(dir, rel);
    mkdirSync(dirname(abs), { recursive: true });
    writeFileSync(
      abs,
      typeof content === 'string' ? content : JSON.stringify(content, null, 2),
      'utf8',
    );
  }
  return dir;
}

afterAll(() => {
  for (const dir of tmpRoots) {
    rmSync(dir, { recursive: true, force: true });
    rmSync(resolveHomeTmpBase(dir), { recursive: true, force: true });
  }
});

describe('Slice 3 聚类、路由、残余抑制与 cutCost 加固回归测试', () => {
  test('[R3-1] migrationResidues 支持 rejected 抑制防死循环; 达 maxRounds 时路由 stop; residue 指向消费包而非共享库', () => {
    const sharedCode = `
      export function formatColumns(text: string, width: number): string {
        const clean = text.trim();
        if (width <= 0) return '';
        if (clean.length <= width) return clean;
        const head = clean.slice(0, Math.max(0, width - 1));
        return head + '…';
      }
    `;
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'residue-route',
        private: true,
        workspaces: ['packages/*'],
      },
      // 注意包目录名 a-shared 按字典序排在 z-consumer 之前, 复现原 members[0] 误指共享库
      'packages/a-shared/package.json': {
        name: '@demo/a-shared',
        private: true,
        clisRole: 'shared-lib',
      },
      'packages/a-shared/src/index.ts': sharedCode,
      'packages/z-consumer/package.json': {
        name: '@demo/z-consumer',
        bin: { z: 'bin/z.mjs' },
        devDependencies: { '@demo/a-shared': '1.0.0' },
      },
      'packages/z-consumer/src/work.ts': sharedCode,
      'packages/y-consumer/package.json': {
        name: '@demo/y-consumer',
        bin: { y: 'bin/y.mjs' },
        devDependencies: { '@demo/a-shared': '1.0.0' },
      },
      'packages/y-consumer/src/index.ts': 'export const y = 1;\n',
    });

    const baseLedger: ExtractLedger = {
      schemaVersion: 1,
      roundsExecuted: 1,
      records: [
        {
          fingerprint: 'seed-extract',
          status: 'accepted',
          packageName: '@demo/a-shared',
          reason: 'extracted',
          memberDigests: {},
          distinctDomains: 2,
          recordedAt: new Date().toISOString(),
        },
      ],
    };

    const report1 = scanWorkspace(repo, baseLedger, 10, { cooldownDays: 0 });
    expect(report1.nextAction.kind).toBe('cleanup-residue');
    expect(report1.nextAction.targetDir).toBe('packages/z-consumer');
    expect(report1.nextAction.suggestedCommand).toContain(
      '--dir "packages/z-consumer"',
    );

    // 达到 maxRounds 上限时 nextAction 必须收敛为 stop, 不得继续路由 cleanup-residue
    const cappedReport = scanWorkspace(
      repo,
      { ...baseLedger, roundsExecuted: 10 },
      10,
      { cooldownDays: 0 },
    );
    expect(cappedReport.convergence.shouldStop).toBe(true);
    expect(cappedReport.nextAction.kind).toBe('stop');

    // 将误报 migrationResidue 标为 rejected 后, 下一轮扫描必须抑制且收敛为 stop
    const residue = report1.migrationResidues[0]!;
    const memberDigests: Record<string, string> = {};
    for (const m of residue.members) {
      memberDigests[`${m.file}#${m.symbolName}`] = m.rawDigest;
    }
    const rejectedLedger: ExtractLedger = {
      ...baseLedger,
      records: [
        ...baseLedger.records,
        {
          fingerprint: residue.fingerprint,
          status: 'rejected',
          reason: 'intentional standalone copy',
          memberDigests,
          distinctDomains: residue.distinctDomainCount,
          recordedAt: new Date().toISOString(),
        },
      ],
    };
    const report2 = scanWorkspace(repo, rejectedLedger, 10, {
      cooldownDays: 0,
    });
    expect(report2.migrationResidues).toHaveLength(0);
    expect(
      report2.suppressed.some((s) => s.fingerprint === residue.fingerprint),
    ).toBe(true);
    expect(report2.nextAction.kind).toBe('stop');
  });

  test('[R3-2] 同名文件聚类走紧密团拆分, 不被无关第 3/4 域稀释漏报或误拖入无关成员', () => {
    const cloneFormat = `
      export function padLabel(raw: string, width: number, padChar: string): string {
        const clean = raw.trim();
        if (clean.length >= width) return clean.slice(0, width);
        let out = clean;
        while (out.length < width) out += padChar;
        return out;
      }
      export function wrapLines(items: string[], limit: number): string[] {
        const res: string[] = [];
        for (const item of items) {
          if (item.length > 0) res.push(padLabel(item, limit, ' '));
        }
        return res;
      }
    `;
    const unrelatedC = `
      export const MATRIX_A = [1, 2, 3, 4, 5, 6, 7, 8, 9];
      export function computeChecksum(seed: number): number {
        let h = seed ^ 0x811c9dc5;
        for (let i = 0; i < 8; i += 1) h = Math.imul(h ^ i, 16777619);
        return h >>> 0;
      }
      export function xorMask(a: number, b: number): number {
        return ((a ^ b) & 0xffff) | 1;
      }
    `;
    const unrelatedD = `
      export interface Point { x: number; y: number }
      export function distanceSq(p: Point, q: Point): number {
        const dx = p.x - q.x;
        const dy = p.y - q.y;
        return dx * dx + dy * dy;
      }
      export function midpoint(p: Point, q: Point): Point {
        return { x: (p.x + q.x) / 2, y: (p.y + q.y) / 2 };
      }
    `;
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'filename-clique',
        private: true,
        workspaces: ['packages/*'],
      },
      'packages/a/package.json': { name: '@demo/a', bin: { a: 'bin/a.mjs' } },
      'packages/a/src/format.ts': cloneFormat,
      'packages/b/package.json': { name: '@demo/b', bin: { b: 'bin/b.mjs' } },
      'packages/b/src/format.ts': cloneFormat,
      'packages/c/package.json': { name: '@demo/c', bin: { c: 'bin/c.mjs' } },
      'packages/c/src/format.ts': unrelatedC,
      'packages/d/package.json': { name: '@demo/d', bin: { d: 'bin/d.mjs' } },
      'packages/d/src/format.ts': unrelatedD,
    });

    const report = scanWorkspace(repo, {
      schemaVersion: 1,
      roundsExecuted: 0,
      records: [],
    });
    const aligned = report.clusters.find((c) => c.kind === 'filename-aligned');
    expect(aligned).toBeDefined();
    const pkgs = aligned!.members.map((m) => m.pkgName).sort();
    expect(pkgs).toEqual(['@demo/a', '@demo/b']);
  });

  test('[R3-3] cutCost 不对已解析的 import type 相对模块重复计费, 且仍统计未解析 .d.ts 类型导入', () => {
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'cut-cost',
        private: true,
        workspaces: ['packages/*'],
      },
      'packages/a/package.json': { name: '@demo/a', bin: { a: 'bin/a.mjs' } },
      'packages/a/src/types.ts': 'export interface Opts { n: number }\n',
      'packages/a/src/ambient.d.ts': 'export interface Ext { k: string }\n',
      'packages/a/src/use-ts-type.ts': `
        import type { Opts } from './types.ts';
        export function runA(o: Opts): number { return o.n + 1; }
      `,
      'packages/a/src/use-dts-type.ts': `
        import type { Ext } from './ambient.d.ts';
        export function runB(e: Ext): string { return e.k; }
      `,
    });

    const report = scanWorkspace(repo, {
      schemaVersion: 1,
      roundsExecuted: 0,
      records: [],
    });
    const tsFile = report.files.find((f) => f.file.endsWith('use-ts-type.ts'))!;
    const dtsFile = report.files.find((f) =>
      f.file.endsWith('use-dts-type.ts'),
    )!;
    expect(tsFile.cutCost).toBe(1);
    expect(dtsFile.cutCost).toBe(1);
  });
});

describe('Slice 4 退化残余、package-lint 与 reabsorb-lint 加固回归测试', () => {
  test('[R4-1] package-lint 捕获损坏 JSON、全字段 semver 校验、防 docs 子串误放行与支持带标题/非 main 分支 Markdown 链接', () => {
    expect(
      hasMarkdownLinkToPkgReadme(
        'See [Width](../packages/tty-width/README.md "TTY width docs")',
        'docs/README.md',
        'packages/tty-width',
      ),
    ).toBe(true);
    expect(
      hasMarkdownLinkToPkgReadme(
        'See [Width](https://github.com/acme/repo/blob/master/packages/tty-width/README.md)',
        'docs/README.md',
        'packages/tty-width',
      ),
    ).toBe(false); // 仓库不匹配时仍应拒绝
    const ghRepo = makeSandboxRepo({
      'package.json': {
        name: 'repo',
        private: true,
        repository: 'https://github.com/acme/repo.git',
        workspaces: ['packages/*'],
      },
      'docs/README.md':
        '# Docs\n- [@acme/cli-i18n](../packages/cli-i18n/README.md)\n',
      'tsconfig.json': {
        compilerOptions: {
          paths: { '@acme/cli': ['./packages/cli/src/index.ts'] },
        },
      },
      'node_modules/@acme/cli/package.json': { name: '@acme/cli' },
      'packages/cli/package.json': {
        name: '@acme/cli',
        version: '1.0.0',
        private: true,
        clisRole: 'shared-lib',
        type: 'module',
        sideEffects: false,
        files: ['dist'],
        main: './dist/index.js',
        types: './dist/index.d.ts',
        exports: {
          '.': { types: './dist/index.d.ts', default: './dist/index.js' },
        },
        scripts: { build: 'x', typecheck: 'y', test: 'z' },
      },
      'packages/cli/tsconfig.build.json': '{ invalid json',
      'packages/cli/README.md': '# @acme/cli\nPure.\n',
      'packages/cli/src/index.ts': 'export const ok = 1;\n',
      'packages/cli/src/index.test.tsx': 'export {};\n',
      'packages/app/package.json': {
        name: '@acme/app',
        bin: { app: 'bin/a.mjs' },
        dependencies: { '@acme/cli': '1.0.0' },
        devDependencies: { '@acme/cli': '^1.0.0' },
      },
    });
    expect(
      hasMarkdownLinkToPkgReadme(
        'See [Width](https://github.com/acme/repo/blob/master/packages/tty-width/README.md)',
        'docs/README.md',
        'packages/tty-width',
        ghRepo,
      ),
    ).toBe(true);

    const lintRes = lintExtractedPackage(
      ghRepo,
      buildWorkspaceGraph(ghRepo),
      'packages/cli',
    );
    expect(lintRes.passed).toBe(false);
    expect(lintRes.violations.some((v) => v.includes('JSON 解析失败'))).toBe(
      true,
    );
    expect(
      lintRes.violations.some((v) => v.includes('docs/README.md 尚未登记')),
    ).toBe(true);
    expect(lintRes.violations.some((v) => v.includes('精确 semver'))).toBe(
      true,
    );
    expect(lintRes.violations.some((v) => v.includes('独立单元测试'))).toBe(
      false,
    );
  });

  test('[R4-2] reabsorb-lint 拦 bin/*.mjs 与 scripts/*.ts 残留导入、node_modules 残留与无尾斜杠文档残留', () => {
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'reabsorb-deep',
        private: true,
        workspaces: ['packages/*'],
      },
      'docs/README.md': '# Docs\nRef: [old](../packages/old-lib)\n',
      'node_modules/@demo/old-lib/package.json': { name: '@demo/old-lib' },
      'packages/app/package.json': {
        name: '@demo/app',
        bin: { app: 'bin/app.mjs' },
      },
      'packages/app/bin/app.mjs':
        '#!/usr/bin/env node\nimport { x } from "@demo/old-lib";\nconsole.log(x);\n',
      'packages/app/scripts/build.ts':
        'import { y } from "@demo/old-lib/sub";\nexport const b = y;\n',
      'packages/app/src/index.ts': 'export const ok = 1;\n',
    });
    const res = lintReabsorbedTarget(
      repo,
      buildWorkspaceGraph(repo),
      '@demo/old-lib',
      'packages/old-lib',
      { unused: true },
    );
    expect(res.passed).toBe(false);
    expect(res.violations.some((v) => v.includes('bin/app.mjs'))).toBe(true);
    expect(res.violations.some((v) => v.includes('scripts/build.ts'))).toBe(
      true,
    );
    expect(res.violations.some((v) => v.includes('node_modules'))).toBe(true);
    expect(res.violations.some((v) => v.includes('docs/README.md'))).toBe(true);
  });

  test('[R4-3] 多文件既有共享库 (src/<mod>.ts) 与已依赖消费方的精确克隆可被识别为 migration-residue', () => {
    const helperCode = `
      export function normalizeSlug(raw: string, maxLen: number): string {
        const trimmed = raw.trim().toLowerCase();
        const clean = trimmed.replace(/[^a-z0-9]+/g, '-');
        if (clean.length === 0) return 'item';
        const bounded = clean.slice(0, Math.max(1, maxLen));
        return bounded.replace(/^-|-$/g, '');
      }
    `;
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'multi-file-echo',
        private: true,
        workspaces: ['packages/*'],
      },
      'packages/slug-lib/package.json': {
        name: '@demo/slug-lib',
        private: true,
        clisRole: 'shared-lib',
      },
      'packages/slug-lib/src/index.ts':
        'export { normalizeSlug } from "./slug.ts";\n',
      'packages/slug-lib/src/slug.ts': helperCode,
      'packages/cli-a/package.json': {
        name: '@demo/cli-a',
        bin: { a: 'bin/a.mjs' },
        devDependencies: { '@demo/slug-lib': '1.0.0' },
      },
      'packages/cli-a/src/local.ts': helperCode,
      'packages/cli-b/package.json': {
        name: '@demo/cli-b',
        bin: { b: 'bin/b.mjs' },
        devDependencies: { '@demo/slug-lib': '1.0.0' },
      },
      'packages/cli-b/src/index.ts':
        'import { normalizeSlug } from "@demo/slug-lib"; export const s = normalizeSlug("x", 8);\n',
    });

    const report = scanWorkspace(repo, {
      schemaVersion: 1,
      roundsExecuted: 0,
      records: [],
    });
    expect(report.migrationResidues.length).toBeGreaterThan(0);
    expect(report.nextAction.kind).toBe('cleanup-residue');
    expect(report.nextAction.targetDir).toBe('packages/cli-a');
  });
});
