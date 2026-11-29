import { afterAll, describe, expect, test } from 'bun:test';

import { mkdirSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';

import {
  assertInsideRepo,
  expandWorkspaceDirs,
  walkPackageSourceFiles,
} from './fs-utils.ts';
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
