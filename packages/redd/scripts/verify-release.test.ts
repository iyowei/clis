import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { buildReddAssets, parseBuildAssetsArgs } from './build-assets.ts';
import { pruneInternalDts, rewriteDtsSpecifiers } from './build.ts';
import {
  PACKAGE_ROOT,
  findDtsPrivateSpecifiers,
  findDtsTsSpecifiers,
  judgePackFiles,
  judgeRelease,
  readDistState,
  readPackExpectation,
  readPackFiles,
} from './release-artifact.ts';
import { verifyRelease } from './verify-release.ts';

const tmpDirs: string[] = [];
const makeTmp = (): string => {
  const dir = mkdtempSync(join(tmpdir(), 'redd-verify-'));
  tmpDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 15_000);

describe('@iyowei/redd release verification', () => {
  test('readPackExpectation matches npm pack output without dotfiles or missing assets', () => {
    const expectation = readPackExpectation(PACKAGE_ROOT);
    expect(expectation.issue).toBeNull();
    expect(expectation.files?.length).toBeGreaterThan(20);
    if (process.env.CI_SKIP_PACK_TEST === '1') return;

    const pack = readPackFiles(PACKAGE_ROOT);
    expect(pack.issue).toBeNull();
    const sha = 'b'.repeat(64);
    const commit = 'a'.repeat(40);
    const verdict = judgeRelease(
      {
        gitStatus: '',
        gitHead: commit,
        dist: {
          entryExists: true,
          entrySize: 1024,
          entrySha256: sha,
          manifestExists: true,
          manifest: {
            schemaVersion: 1,
            entry: 'index.js',
            entrySha256: sha,
            commit,
            dirty: false,
            builtAt: '2026-12-07T00:00:00.000Z',
          },
          manifestIssue: null,
        },
        dtsTsSpecifierHits: [],
        pack,
      },
      expectation,
    );
    expect(verdict.ok).toBe(true);
  }, 30_000);

  test('findDtsTsSpecifiers, judgePackFiles, judgeRelease, and verifyRelease detect regressions', () => {
    const base = makeTmp();
    const dist = join(base, 'dist');
    mkdirSync(join(dist, 'sub'), { recursive: true });
    writeFileSync(join(dist, 'index.d.ts'), "export * from './types.ts';\n");
    writeFileSync(
      join(dist, 'sub/nested.d.ts'),
      "export type X = import('../locale.ts').ReddLocale;\n",
    );
    writeFileSync(join(dist, 'clean.d.ts'), "export * from './clean.js';\n");
    writeFileSync(join(dist, 'acl.d.ts'), 'export const internal = 1;\n');

    expect(findDtsTsSpecifiers(dist)).toEqual([
      'index.d.ts',
      'sub/nested.d.ts',
    ]);
    expect(findDtsTsSpecifiers(join(base, 'missing'))).toEqual([]);

    expect(pruneInternalDts(dist)).toEqual([]);
    expect(existsSync(join(dist, 'acl.d.ts'))).toBe(false);
    expect(rewriteDtsSpecifiers(dist)).toBe(2);
    expect(findDtsTsSpecifiers(dist)).toEqual([]);
    expect(findDtsPrivateSpecifiers(dist)).toEqual([]);

    writeFileSync(
      join(dist, 'clean.d.ts'),
      "import type { InstanceLockV2 } from '@iyowei/db-state';\nexport type X = InstanceLockV2;\n",
    );
    expect(pruneInternalDts(dist)).toEqual(['clean.d.ts -> @iyowei/db-state']);
    expect(findDtsPrivateSpecifiers(dist)).toEqual([
      'clean.d.ts -> @iyowei/db-state',
    ]);
    writeFileSync(join(dist, 'clean.d.ts'), "export * from './clean.js';\n");
    expect(readDistState(dist).entryExists).toBe(false);

    const packCheck = judgePackFiles(['LICENSE'], ['LICENSE', 'README.md']);
    expect(packCheck.ok).toBe(false);

    const sha = 'c'.repeat(64);
    const commit = 'd'.repeat(40);
    const baseFacts = {
      gitStatus: '',
      gitHead: commit,
      dist: {
        entryExists: true,
        entrySize: 128,
        entrySha256: sha,
        manifestExists: true,
        manifest: {
          schemaVersion: 1,
          entry: 'index.js',
          entrySha256: sha,
          commit,
          dirty: false,
          builtAt: '2026-12-07T00:00:00.000Z',
        },
        manifestIssue: null,
      },
      dtsTsSpecifierHits: ['index.d.ts'],
      pack: { files: ['LICENSE'], issue: null },
    };
    const badDts = judgeRelease(baseFacts, { files: ['LICENSE'], issue: null });
    expect(badDts.ok).toBe(false);
    if (!badDts.ok) expect(badDts.reason).toContain('index.d.ts');

    const badPriv = judgeRelease(
      {
        ...baseFacts,
        dtsTsSpecifierHits: [],
        dtsPrivateSpecifierHits: ['types.d.ts -> @iyowei/db-state'],
      },
      { files: ['LICENSE'], issue: null },
    );
    expect(badPriv.ok).toBe(false);
    if (!badPriv.ok) expect(badPriv.reason).toContain('@iyowei/db-state');

    const outLines: string[] = [];
    const errLines: string[] = [];
    const failCode = verifyRelease(
      base,
      {
        out: (l) => outLines.push(l),
        err: (l) => errLines.push(l),
      },
      baseFacts,
      { files: ['LICENSE'], issue: null },
    );
    expect(failCode).toBe(1);
    expect(errLines.length).toBeGreaterThanOrEqual(2);

    const okCode = verifyRelease(
      base,
      {
        out: (l) => outLines.push(l),
        err: (l) => errLines.push(l),
      },
      { ...baseFacts, dtsTsSpecifierHits: [] },
      { files: ['LICENSE'], issue: null },
    );
    expect(okCode).toBe(0);
    expect(outLines.length).toBe(1);
  });

  test('build-assets rejects unknown CLI args, hidden subdirectories, and template symlinks', () => {
    expect(parseBuildAssetsArgs([])).toEqual({ action: 'build' });
    expect(parseBuildAssetsArgs(['--help'])).toEqual({ action: 'help' });
    expect(parseBuildAssetsArgs(['-h'])).toEqual({ action: 'help' });
    expect(parseBuildAssetsArgs(['--unknown']).action).toBe('error');

    const isolatedHome = makeTmp();
    const env = {
      ...process.env,
      HOME: isolatedHome,
      USERPROFILE: isolatedHome,
      XDG_CONFIG_HOME: join(isolatedHome, '.config'),
      APPDATA: join(isolatedHome, 'AppData', 'Roaming'),
      LOCALAPPDATA: join(isolatedHome, 'AppData', 'Local'),
    };
    const badFlag = spawnSync(
      process.execPath,
      [join(PACKAGE_ROOT, 'scripts/build-assets.ts'), '--unknown-flag'],
      {
        encoding: 'utf8',
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      },
    );
    expect(badFlag.status).toBe(2);

    const helpRun = spawnSync(
      process.execPath,
      [join(PACKAGE_ROOT, 'scripts/build-assets.ts'), '--help'],
      {
        encoding: 'utf8',
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      },
    );
    expect(helpRun.status).toBe(0);

    const hiddenPkg = makeTmp();
    mkdirSync(join(hiddenPkg, 'template/.secret'), { recursive: true });
    writeFileSync(join(hiddenPkg, 'template/.secret/a.txt'), 'nope');
    expect(() => buildReddAssets(hiddenPkg)).toThrow(/隐藏点文件或目录/);

    const goodPkg = makeTmp();
    mkdirSync(join(goodPkg, 'template/podman'), { recursive: true });
    writeFileSync(join(goodPkg, 'template/podman/.env.tmpl'), 'PORT=1\n');
    const emitted = buildReddAssets(goodPkg);
    expect(emitted).toEqual(['podman/env.tmpl']);
    expect(
      readFileSync(join(goodPkg, 'assets/template/podman/env.tmpl'), 'utf8'),
    ).toBe('PORT=1\n');

    if (process.platform !== 'win32') {
      const symPkg = makeTmp();
      const outside = join(symPkg, 'outside.txt');
      writeFileSync(outside, 'outside');
      mkdirSync(join(symPkg, 'template'), { recursive: true });
      symlinkSync(outside, join(symPkg, 'template/link.tmpl'));
      expect(() => buildReddAssets(symPkg)).toThrow(/符号链接/);
    }
  }, 30_000);
});
