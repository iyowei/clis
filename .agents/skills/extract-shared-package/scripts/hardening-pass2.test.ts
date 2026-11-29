import { afterAll, describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { dirname, join } from 'node:path';

import { scanWorkspace } from './analyzer.ts';
import { collectSignatureArgs, resolveRepoRoot } from './cli-helpers.ts';
import {
  assertInsideRepo,
  expandWorkspaceDirs,
  walkPackageSourceFiles,
} from './fs-utils.ts';
import {
  beginRoundCheckpoint,
  resolveHomeTmpBase,
  rollbackRoundCheckpoint,
} from './ledger.ts';
import { lintExtractedPackage } from './package-lint.ts';
import { buildWorkspaceGraph, classifyPackageKind } from './workspace-graph.ts';

const tmpRoots: string[] = [];

function makeSandboxRepo(files: Record<string, unknown>): string {
  const home =
    process.env.HOME?.trim() || process.env.USERPROFILE?.trim() || '.';
  const dir = join(
    home,
    'tmp',
    `extract-harden-p2-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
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

describe('Pass 2 · Slice 2 文件底盘、软链多跳逃逸与 bin 分类加固 [R8]', () => {
  test('[R8-1] 排除 .spec.*/.test.mts 单测文件; workspaces 遇非目录文件不崩; 拦截多跳悬空软链逃逸并容忍软链环', () => {
    const outside = makeSandboxRepo({ 'secret.txt': 'x' });
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'p2-fs',
        private: true,
        workspaces: ['packages/*', 'README.md/*'],
      },
      'README.md': '# doc\n',
      'packages/a/package.json': { name: '@p2/a', bin: { a: 'bin/a.mjs' } },
      'packages/a/src/core.ts': 'export const c = 1;\n',
      'packages/a/src/core.spec.ts': 'export const s1 = 1;\n',
      'packages/a/src/view.spec.tsx': 'export const s2 = 1;\n',
      'packages/a/src/helper.test.mts': 'export const s3 = 1;\n',
    });

    // 1) .spec.* 与 .test.mts 不得被当作生产源码扫描
    expect(walkPackageSourceFiles(repo, 'packages/a')).toEqual([
      'packages/a/src/core.ts',
    ]);

    // 2) workspaces 中误写普通文件前缀 (README.md/*) 不应抛出 ENOTDIR 崩溃
    expect(expandWorkspaceDirs(repo, ['packages/*', 'README.md/*'])).toEqual([
      'packages/a',
    ]);

    // 3) 多跳悬空软链逃逸 (hop1 -> hop2 -> outside/missing) 必须拦截, 且软链环不死循环
    if (process.platform !== 'win32') {
      const hop2 = join(repo, 'packages/hop2');
      const hop1 = join(repo, 'packages/hop1');
      symlinkSync(join(outside, 'nonexistent-dir'), hop2);
      symlinkSync(hop2, hop1);
      expect(() =>
        assertInsideRepo(repo, 'packages/hop1/file.ts', '--file'),
      ).toThrow(/越界/);

      const cycA = join(repo, 'packages/cyc-a');
      const cycB = join(repo, 'packages/cyc-b');
      symlinkSync(cycB, cycA);
      symlinkSync(cycA, cycB);
      expect(() =>
        assertInsideRepo(repo, 'packages/cyc-a/x.ts', '--file'),
      ).toThrow(/越界/);
    }
  });

  test('[R8-2] package.json 空对象/空串/null bin 不被误分类为 cli', () => {
    expect(classifyPackageKind({ name: '@p2/empty-bin', bin: {} })).toBe(
      'public-lib',
    );
    expect(
      classifyPackageKind({ name: '@p2/null-bin', private: true, bin: null }),
    ).toBe('private-lib');
    expect(classifyPackageKind({ name: '@p2/blank-bin', bin: '   ' })).toBe(
      'public-lib',
    );
    expect(
      classifyPackageKind({ name: '@p2/real-cli', bin: './bin/cli.mjs' }),
    ).toBe('cli');

    const repo = makeSandboxRepo({
      'package.json': {
        name: 'p2-bin',
        private: true,
        workspaces: ['packages/*'],
      },
      'packages/lib-empty-bin/package.json': {
        name: '@p2/lib-empty-bin',
        private: true,
        clisRole: 'shared-lib',
        bin: {},
      },
    });
    const graph = buildWorkspaceGraph(repo);
    const node = graph.packages.find((p) => p.name === '@p2/lib-empty-bin')!;
    expect(node.kind).toBe('private-lib');
    expect(node.hasBin).toBe(false);
    expect(node.layer).toBe('shared-lib');
  });
});

describe('Pass 2 · Slice 3 reabsorb 直连消费方路由精度 [R9]', () => {
  test('[R9-1] 双包同域下 cli 字典序早于 api 时, reabsorb 推荐 --into 优先指向直接依赖旧库的业务包而非间接 CLI', () => {
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'p2-reabsorb-target',
        private: true,
        workspaces: ['packages/*'],
      },
      'packages/old-util/package.json': {
        name: '@p2/old-util',
        private: true,
        clisRole: 'shared-lib',
      },
      'packages/old-util/src/index.ts': 'export const old = 1;\n',
      // 注意 @p2/foo-cli 字典序早于 @p2/foo-core, 但只有 @p2/foo-core 直接依赖 @p2/old-util
      'packages/foo-core/package.json': {
        name: '@p2/foo-core',
        version: '1.0.0',
        devDependencies: { '@p2/old-util': '1.0.0' },
      },
      'packages/foo-core/src/index.ts': 'export const core = 1;\n',
      'packages/foo-cli/package.json': {
        name: '@p2/foo-cli',
        bin: { foo: 'bin/foo.mjs' },
        devDependencies: { '@p2/foo-core': '1.0.0' },
      },
      'packages/foo-cli/src/index.ts': 'export const cli = 1;\n',
    });

    const report = scanWorkspace(
      repo,
      { schemaVersion: 1, roundsExecuted: 0, records: [] },
      10,
      { cooldownDays: 0 },
    );
    expect(report.nextAction.kind).toBe('reabsorb');
    expect(report.nextAction.suggestedCommand).toContain(
      '--into "packages/foo-core/src/old-util"',
    );
  });
});

describe('Pass 2 · Slice 4 通用 monorepo tsconfig 与文档围栏防线 [R10]', () => {
  test('[R10-1] 根 tsconfig.json 未使用 paths 时不误报; docs/README.md 仅在代码块内提及包名不得算作有效登记', () => {
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'no-paths-mono',
        private: true,
        workspaces: ['packages/*'],
      },
      // 通用 monorepo 根 tsconfig.json 无 paths 字段
      'tsconfig.json': {
        compilerOptions: { strict: true, target: 'ESNext' },
      },
      'node_modules/@gen/str-pad/package.json': { name: '@gen/str-pad' },
      'packages/str-pad/package.json': {
        name: '@gen/str-pad',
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
      'packages/str-pad/tsconfig.build.json': {
        compilerOptions: { paths: {}, noEmitOnError: true },
      },
      'packages/str-pad/README.md': '# @gen/str-pad\nPad strings.\n',
      'packages/str-pad/src/index.ts':
        'export const pad = (s: string): string => s;\n',
      'packages/str-pad/src/index.test.ts': 'export {};\n',
    });

    const ok = lintExtractedPackage(
      repo,
      buildWorkspaceGraph(repo),
      'packages/str-pad',
    );
    expect(ok).toEqual({ passed: true, violations: [] });

    // docs/README.md 仅在代码块内出现包名 (即便子包有 docs/README.md 跳过链接校验) 必须仍判未登记
    mkdirSync(join(repo, 'docs'), { recursive: true });
    mkdirSync(join(repo, 'packages/str-pad/docs'), { recursive: true });
    writeFileSync(join(repo, 'packages/str-pad/docs/README.md'), '# Docs\n');
    writeFileSync(
      join(repo, 'docs/README.md'),
      '# Index\n```text\n@gen/str-pad\npackages/str-pad\n```\n',
    );
    const fencedOnly = lintExtractedPackage(
      repo,
      buildWorkspaceGraph(repo),
      'packages/str-pad',
    );
    expect(fencedOnly.passed).toBe(false);
    expect(
      fencedOnly.violations.some((v) => v.includes('docs/README.md 尚未登记')),
    ).toBe(true);
  });
});

describe('Pass 2 · Slice 5 签名箭头解析、事务原子性与 --repo 校验 [R11]', () => {
  test('[R11-1] collectSignatureArgs 不被回调箭头 => 错减括号深度, 且忽略引号内分隔符', () => {
    expect(
      collectSignatureArgs([
        '--signatures',
        'mapItems(cb: (x: number) => void, init: string); sep: ","; joinWith(d: "," | ";", xs: string[])',
      ]),
    ).toEqual([
      'mapItems(cb: (x: number) => void, init: string)',
      'sep: ","',
      'joinWith(d: "," | ";", xs: string[])',
    ]);
    expect(
      collectSignatureArgs([
        '--signatures',
        'onEvent(fn: (e: string) => boolean | undefined, flag: boolean)',
      ]),
    ).toEqual([
      'onEvent(fn: (e: string) => boolean | undefined, flag: boolean)',
    ]);
  });

  test('[R11-2] beginRoundCheckpoint 预检目录/软链无残留快照, rollbackRoundCheckpoint 快照缺失前拒不半回滚', () => {
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'p2-tx',
        private: true,
        workspaces: ['packages/*'],
      },
      'packages/old/package.json': {
        name: '@p2/old',
        private: true,
        clisRole: 'shared-lib',
      },
      'packages/old/src/index.ts': 'export const old = 1;\n',
      'packages/a/package.json': { name: '@p2/a', bin: { a: 'bin/a.mjs' } },
      'packages/a/src/f1.ts': 'export const f1 = 1;\n',
      'packages/a/src/f2.ts': 'export const f2 = 2;\n',
    });
    const ledgerPath = join(repo, '.tmp-ledger.json');
    process.env.EXTRACT_LEDGER_PATH = ledgerPath;
    try {
      // 1) --touch 含目录时必须前置失败, 不得在 ~/tmp 留下孤儿快照或 rounds/*.json
      expect(() =>
        beginRoundCheckpoint(
          repo,
          '@p2/new-lib',
          'packages/new-lib',
          ['packages/a/src/f1.ts', 'packages/a/src'],
          'extract',
        ),
      ).toThrow(/目录/);
      const roundsDir = join(resolveHomeTmpBase(repo), 'rounds');
      expect(existsSync(roundsDir) ? readdirSync(roundsDir) : []).toEqual([]);

      // 2) reabsorb --dir 指向普通文件时必须前置失败而非 ENOTDIR 裸崩
      expect(() =>
        beginRoundCheckpoint(
          repo,
          '@p2/old',
          'packages/old/src/index.ts',
          [],
          'reabsorb',
        ),
      ).toThrow(/目录/);

      // 3) reabsorb 包内存在目录软链时 collectDirFiles 跳过非普通文件不崩溃
      if (process.platform !== 'win32') {
        symlinkSync(
          join(repo, 'packages/a/src'),
          join(repo, 'packages/old/linked-dir'),
        );
      }
      const cpRe = beginRoundCheckpoint(
        repo,
        '@p2/old',
        'packages/old',
        ['packages/a/src/f1.ts', 'packages/a/src/f2.ts'],
        'reabsorb',
      );
      writeFileSync(join(repo, 'packages/a/src/f1.ts'), 'MUTATED_F1\n');
      writeFileSync(join(repo, 'packages/a/src/f2.ts'), 'MUTATED_F2\n');

      // 4) 删除 f2 快照后执行 rollback, 必须前置校验失败且不得已先改写 f1 导致半回滚
      const f2Backup = cpRe.backups.find(
        (b) => b.relPath === 'packages/a/src/f2.ts',
      )?.backupAbsPath;
      expect(f2Backup).toBeDefined();
      rmSync(f2Backup!, { force: true });
      expect(() => rollbackRoundCheckpoint(repo, cpRe.roundId)).toThrow(/快照/);
      expect(readFileSync(join(repo, 'packages/a/src/f1.ts'), 'utf8')).toBe(
        'MUTATED_F1\n',
      );
    } finally {
      delete process.env.EXTRACT_LEDGER_PATH;
    }
  });

  test('[R11-3] resolveRepoRoot 显式 --repo 指向不存在路径或文件时明确报错', () => {
    const repo = makeSandboxRepo({
      'package.json': { name: 'p2-repo-check', private: true },
    });
    expect(() =>
      resolveRepoRoot(['--repo', join(repo, 'does-not-exist')]),
    ).toThrow(/--repo/);
    expect(() =>
      resolveRepoRoot(['--repo', join(repo, 'package.json')]),
    ).toThrow(/--repo/);
    expect(resolveRepoRoot(['--repo', repo])).toBe(repo);
  });
});
