import { afterEach, describe, expect, test } from 'bun:test';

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

import {
  PACKAGE_ROOT,
  buildManifest,
  judgePackFiles,
  judgeRelease,
  readDistState,
  readPackExpectation,
  readPackFiles,
} from './release-artifact.ts';
import { syncReddCliAssets } from './sync-assets.ts';
import { verifyRelease } from './verify-release.ts';

const tmpDirs: string[] = [];
const makeTmp = (prefix = 'redd-release-test-'): string => {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  tmpDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 15_000);

describe('@iyowei/redd-cli release verification', () => {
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
            cliSha256: sha,
            commit,
            dirty: false,
            builtAt: '2026-12-07T00:00:00.000Z',
          },
          manifestIssue: null,
        },
        pack,
      },
      expectation,
    );
    expect(verdict.ok).toBe(true);
  }, 30_000);

  test('release-artifact helpers and verifyRelease handle valid and mismatch verdicts', () => {
    const dir = makeTmp();
    const distDir = join(dir, 'dist');
    mkdirSync(distDir, { recursive: true });
    writeFileSync(join(distDir, 'cli.js'), 'console.log(1);\n');
    const manifest = buildManifest({
      cliSha256: 'c'.repeat(64),
      git: { commit: 'd'.repeat(40), dirty: false },
      builtAt: '2026-12-07T00:00:00.000Z',
    });
    expect(manifest.schemaVersion).toBe(1);
    writeFileSync(join(distDir, 'manifest.json'), JSON.stringify(manifest));

    const state = readDistState(distDir);
    expect(state.entryExists).toBe(true);
    expect(state.manifestExists).toBe(true);
    expect(state.manifestIssue).toBeNull();

    expect(judgePackFiles(['a', 'b'], ['b', 'a']).ok).toBe(true);
    expect(judgePackFiles(['a'], ['a', 'b']).ok).toBe(false);

    const out: string[] = [];
    const err: string[] = [];
    const code = verifyRelease(
      dir,
      { out: (line) => out.push(line), err: (line) => err.push(line) },
      { files: ['dist/cli.js'], issue: null },
      { files: ['dist/cli.js', 'dist/manifest.json'], issue: null },
    );
    expect(code).toBe(1);
    expect(err.length).toBeGreaterThan(0);
  });
});

describe('syncReddCliAssets', () => {
  const setupPair = (manifestBody: string) => {
    const root = makeTmp('redd-sync-');
    const cli = join(root, 'cli');
    const api = join(root, 'api');
    mkdirSync(join(cli, 'assets/template'), { recursive: true });
    writeFileSync(join(cli, 'assets/template/keep.txt'), 'keep');
    mkdirSync(join(api, 'assets/template/sub'), { recursive: true });
    writeFileSync(join(api, 'assets/manifest.json'), manifestBody);
    return { root, cli, api };
  };

  test('syncs valid nested files and copies manifest cleanly', () => {
    const { cli, api } = setupPair(
      JSON.stringify({ schemaVersion: 1, files: ['sub/demo.tmpl'] }),
    );
    writeFileSync(join(api, 'assets/template/sub/demo.tmpl'), 'hello');
    const synced = syncReddCliAssets(cli, api);
    expect(synced).toEqual(['sub/demo.tmpl']);
    expect(
      readFileSync(join(cli, 'assets/template/sub/demo.tmpl'), 'utf8'),
    ).toBe('hello');
    expect(existsSync(join(cli, 'assets/template/keep.txt'))).toBe(false);
  });

  test('rejects corrupt JSON, bad paths, directories, duplicates, and symlinks without wiping existing assets', () => {
    const corrupt = setupPair('{broken');
    expect(() => syncReddCliAssets(corrupt.cli, corrupt.api)).toThrow(
      /不是合法 JSON/,
    );
    expect(existsSync(join(corrupt.cli, 'assets/template/keep.txt'))).toBe(
      true,
    );

    const nullJson = setupPair('null');
    expect(() => syncReddCliAssets(nullJson.cli, nullJson.api)).toThrow(
      /形状不合法/,
    );
    expect(existsSync(join(nullJson.cli, 'assets/template/keep.txt'))).toBe(
      true,
    );

    const traversal = setupPair(
      JSON.stringify({ schemaVersion: 1, files: ['../escape.txt'] }),
    );
    expect(() => syncReddCliAssets(traversal.cli, traversal.api)).toThrow(
      /越界或空路径段/,
    );
    expect(existsSync(join(traversal.cli, 'assets/template/keep.txt'))).toBe(
      true,
    );

    const winDrive = setupPair(
      JSON.stringify({ schemaVersion: 1, files: ['C:foo.txt'] }),
    );
    expect(() => syncReddCliAssets(winDrive.cli, winDrive.api)).toThrow(
      /非法相对路径/,
    );
    expect(existsSync(join(winDrive.cli, 'assets/template/keep.txt'))).toBe(
      true,
    );

    const dirAsFile = setupPair(
      JSON.stringify({ schemaVersion: 1, files: ['sub'] }),
    );
    expect(() => syncReddCliAssets(dirAsFile.cli, dirAsFile.api)).toThrow(
      /不是普通文件/,
    );
    expect(existsSync(join(dirAsFile.cli, 'assets/template/keep.txt'))).toBe(
      true,
    );

    const dup = setupPair(
      JSON.stringify({ schemaVersion: 1, files: ['sub/a.txt', 'sub/a.txt'] }),
    );
    writeFileSync(join(dup.api, 'assets/template/sub/a.txt'), 'ok');
    expect(() => syncReddCliAssets(dup.cli, dup.api)).toThrow(/重复路径/);
    expect(existsSync(join(dup.cli, 'assets/template/keep.txt'))).toBe(true);

    if (process.platform !== 'win32') {
      const symSrc = setupPair(
        JSON.stringify({ schemaVersion: 1, files: ['sub/link.txt'] }),
      );
      const outside = join(symSrc.root, 'outside.txt');
      writeFileSync(outside, 'secret');
      symlinkSync(outside, join(symSrc.api, 'assets/template/sub/link.txt'));
      expect(() => syncReddCliAssets(symSrc.cli, symSrc.api)).toThrow(
        /禁止为符号链接/,
      );
      expect(existsSync(join(symSrc.cli, 'assets/template/keep.txt'))).toBe(
        true,
      );

      const symDst = setupPair(
        JSON.stringify({ schemaVersion: 1, files: ['sub/ok.txt'] }),
      );
      writeFileSync(join(symDst.api, 'assets/template/sub/ok.txt'), 'ok');
      rmSync(join(symDst.cli, 'assets'), { recursive: true, force: true });
      const externalDir = join(symDst.root, 'ext-assets');
      mkdirSync(externalDir, { recursive: true });
      symlinkSync(externalDir, join(symDst.cli, 'assets'));
      expect(() => syncReddCliAssets(symDst.cli, symDst.api)).toThrow(
        /目标资产目录禁止为符号链接/,
      );
    }
  });

  test('executes custom apiPkgRoot build-assets.ts and surfaces non-zero exit', () => {
    const root = makeTmp('redd-sync-build-');
    const cli = join(root, 'cli');
    const api = join(root, 'api');
    mkdirSync(join(api, 'scripts'), { recursive: true });
    writeFileSync(join(api, 'scripts/build-assets.ts'), 'process.exit(2);\n');
    expect(() => syncReddCliAssets(cli, api)).toThrow(/退出码 2/);
  }, 20_000);
});
