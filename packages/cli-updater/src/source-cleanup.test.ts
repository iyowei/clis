/**
 * 本地源码软链态探测、自动选型、边界防护与卸载原语单测。
 */
import { describe, expect, test } from 'bun:test';

import {
  chmodSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { delimiter, join } from 'node:path';

import {
  cleanupPostInstallDevLinks,
  createSourceLinkOps,
  findSourceDevSymlinks,
  resolveDefaultPmForSource,
} from './source-cleanup.ts';
import { type PackageMeta, runSelfUpdate } from './update.ts';

const IS_WIN = process.platform === 'win32';
const DIR_SYMLINK_TYPE: 'junction' | undefined = IS_WIN
  ? 'junction'
  : undefined;
const BIN_EXT = IS_WIN ? '.cmd' : '';
const BUN_EXE = IS_WIN ? 'bun.exe' : 'bun';

function captureIo(): {
  io: { out: (l: string) => void; err: (l: string) => void };
  out: string[];
  err: string[];
} {
  const out: string[] = [];
  const err: string[] = [];
  return {
    io: { out: (l) => out.push(l), err: (l) => err.push(l) },
    out,
    err,
  };
}

function tryFileSymlink(target: string, linkPath: string): boolean {
  try {
    symlinkSync(target, linkPath);
    return true;
  } catch (err) {
    if (IS_WIN && (err as NodeJS.ErrnoException).code === 'EPERM') return false;
    throw err;
  }
}

function setupRepoAndLinks(): {
  root: string;
  repoPkg: string;
  localBinDir: string;
  localLink: string;
  bunHome: string;
  bunBinDir: string;
  bunPkgLink: string;
  bunBinLink: string;
  hasFileSymlinks: boolean;
  meta: PackageMeta;
} {
  const root = mkdtempSync(join(tmpdir(), 'cli-updater-src-link-'));
  const repoPkg = join(root, 'repo', 'packages', 'fan-cli');
  const localBinDir = join(root, 'local-bin');
  const bunHome = join(root, 'bun-home');
  const bunBinDir = join(bunHome, 'bin');
  const bunGlobalPkgParent = join(
    bunHome,
    'install',
    'global',
    'node_modules',
    '@iyowei',
  );

  mkdirSync(join(repoPkg, 'src'), { recursive: true });
  mkdirSync(join(repoPkg, 'bin'), { recursive: true });
  mkdirSync(localBinDir, { recursive: true });
  mkdirSync(bunBinDir, { recursive: true });
  mkdirSync(bunGlobalPkgParent, { recursive: true });

  writeFileSync(join(repoPkg, 'src', 'cli.ts'), '// entry\n');
  const repoBin = join(repoPkg, 'bin', `fan${BIN_EXT}`);
  writeFileSync(repoBin, IS_WIN ? '@echo off\n' : '#!/bin/sh\n');
  writeFileSync(
    join(repoPkg, 'package.json'),
    JSON.stringify({ name: '@iyowei/fan-cli', version: '1.5.0' }),
  );
  const bunExePath = join(bunBinDir, BUN_EXE);
  writeFileSync(bunExePath, IS_WIN ? 'stub-bun' : '#!/bin/sh\n');
  if (!IS_WIN) {
    chmodSync(repoBin, 0o755);
    chmodSync(bunExePath, 0o755);
  }

  const bunPkgLink = join(bunGlobalPkgParent, 'fan-cli');
  symlinkSync(repoPkg, bunPkgLink, DIR_SYMLINK_TYPE);

  const localLink = join(localBinDir, `fan${BIN_EXT}`);
  const bunBinLink = join(bunBinDir, `fan${BIN_EXT}`);
  const okLocal = tryFileSymlink(repoBin, localLink);
  const okBunBin = tryFileSymlink(
    IS_WIN
      ? join(bunGlobalPkgParent, 'fan-cli', 'bin', `fan${BIN_EXT}`)
      : '../install/global/node_modules/@iyowei/fan-cli/bin/fan',
    bunBinLink,
  );

  return {
    root,
    repoPkg,
    localBinDir,
    localLink,
    bunHome,
    bunBinDir,
    bunPkgLink,
    bunBinLink,
    hasFileSymlinks: okLocal && okBunBin,
    meta: {
      name: '@iyowei/fan-cli',
      version: '1.5.0',
      isPrivate: false,
      rawPackageRoot: repoPkg,
      packageRoot: repoPkg,
    },
  };
}

describe('findSourceDevSymlinks & resolveDefaultPmForSource', () => {
  test('真实文件系统识别 ~/.local/bin 与 bun link 软链并隔离 workspace node_modules/.bin 及目录别名', () => {
    const fx = setupRepoAndLinks();
    if (!fx.hasFileSymlinks) {
      rmSync(fx.root, { recursive: true, force: true });
      return;
    }
    try {
      const wsNmBin = join(fx.root, 'repo', 'node_modules', '.bin');
      const wsPkgScope = join(fx.root, 'repo', 'node_modules', '@iyowei');
      mkdirSync(wsNmBin, { recursive: true });
      mkdirSync(wsPkgScope, { recursive: true });
      symlinkSync(fx.repoPkg, join(wsPkgScope, 'fan-cli'), DIR_SYMLINK_TYPE);
      symlinkSync(
        `../@iyowei/fan-cli/bin/fan${BIN_EXT}`,
        join(wsNmBin, `fan${BIN_EXT}`),
      );

      const repoAlias = join(fx.root, 'repo-alias');
      symlinkSync(join(fx.root, 'repo'), repoAlias, DIR_SYMLINK_TYPE);
      symlinkSync(
        join(fx.repoPkg, 'bin', `fan${BIN_EXT}`),
        join(fx.repoPkg, 'bin', `fan-internal${BIN_EXT}`),
      );
      const aliasBinInPath = join(repoAlias, 'packages', 'fan-cli', 'bin');

      const localBinAlias = join(fx.root, 'local-bin-alias');
      symlinkSync(fx.localBinDir, localBinAlias, DIR_SYMLINK_TYPE);

      const env: NodeJS.ProcessEnv = {
        PATH: [
          wsNmBin,
          aliasBinInPath,
          fx.localBinDir,
          localBinAlias,
          fx.bunBinDir,
        ].join(delimiter),
        BUN_INSTALL: fx.bunHome,
      };
      const links = findSourceDevSymlinks({
        binName: 'fan',
        meta: { ...fx.meta, rawPackageRoot: join(wsPkgScope, 'fan-cli') },
        argvEntry: join(wsNmBin, `fan${BIN_EXT}`),
        platform: process.platform,
        env,
        homeDir: fx.root,
        ops: createSourceLinkOps(process.platform),
      });

      const byPath = new Map(links.map((l) => [l.path, l]));
      expect(byPath.get(fx.localLink)).toEqual({
        path: fx.localLink,
        kind: 'bin',
      });
      expect(byPath.get(fx.bunBinLink)).toEqual({
        path: fx.bunBinLink,
        kind: 'bin',
        inferredPm: 'bun',
      });
      expect(byPath.get(fx.bunPkgLink)).toEqual({
        path: fx.bunPkgLink,
        kind: 'package-dir',
        inferredPm: 'bun',
      });
      expect(links.length).toBe(3);

      expect(
        resolveDefaultPmForSource({
          devLinks: links,
          platform: process.platform,
          env,
          homeDir: fx.root,
        }),
      ).toBe('bun');
    } finally {
      rmSync(fx.root, { recursive: true, force: true });
    }
  });

  test('跳过 Yarn Berry / 探针超时, 且全局 bin 已在 PATH 的 PM 优先于仅自身命令在 PATH 的 Homebrew bun', () => {
    expect(
      resolveDefaultPmForSource({
        devLinks: [{ path: '/Users/dev/.local/bin/fan', kind: 'bin' }],
        platform: 'darwin',
        env: { PATH: '/usr/local/bin' },
        homeDir: '/Users/dev',
        isFile: (p) =>
          p === '/usr/local/bin/yarn' || p === '/usr/local/bin/npm',
        probeYarn: () => '4.3.1',
      }),
    ).toBe('npm');

    expect(
      resolveDefaultPmForSource({
        devLinks: [{ path: '/Users/dev/.local/bin/fan', kind: 'bin' }],
        platform: 'darwin',
        env: {
          PATH: '/opt/homebrew/bin:/Users/dev/.npm-global/bin',
          NPM_CONFIG_PREFIX: '/Users/dev/.npm-global',
        },
        homeDir: '/Users/dev',
        isFile: (p) =>
          p === '/opt/homebrew/bin/bun' ||
          p === '/Users/dev/.npm-global/bin/npm',
      }),
    ).toBe('npm');
  });

  test('cleanupPostInstallDevLinks 与 Windows APPDATA\\npm + 大小写不敏感清理防 TOCTOU 误删', async () => {
    const fakeOps = createSourceLinkOps('darwin', {
      isSymlink: (p) => p === '/opt/bin/still-src',
      readlink: (p) =>
        p === '/opt/bin/still-src' ? '/repo/packages/fan-cli/bin/fan' : null,
      realpath: (p) =>
        p === '/opt/bin/still-src' ? '/repo/packages/fan-cli/bin/fan' : p,
      unlink: (p) => {
        if (p === '/opt/bin/new-global-bin') {
          throw new Error('must not unlink real file');
        }
      },
    });
    const postRes = cleanupPostInstallDevLinks(
      [
        { path: '/opt/bin/new-global-bin', kind: 'bin' },
        { path: '/opt/bin/still-src', kind: 'bin' },
      ],
      fakeOps,
      (p) => fakeOps.realpath(p).startsWith('/repo/packages/fan-cli/'),
    );
    expect(postRes.unlinked).toEqual(['/opt/bin/still-src']);
    expect(postRes.failed).toEqual([]);

    const repoPkg = 'C:\\work\\clis\\packages\\fan-cli';
    const localLink = 'C:\\Users\\Dev\\.local\\bin\\fan.cmd';
    const npmPkgLink =
      'C:\\Users\\Dev\\AppData\\Roaming\\npm\\node_modules\\@iyowei\\fan-cli';
    const eq = (a: string, b: string): boolean =>
      a.toLowerCase() === b.toLowerCase();
    const removed: string[] = [];

    const { io, out } = captureIo();
    const code = await runSelfUpdate({
      binName: 'fan',
      locale: 'en',
      meta: {
        name: '@iyowei/fan-cli',
        version: '1.5.0',
        isPrivate: false,
        rawPackageRoot: repoPkg,
        packageRoot: repoPkg,
      },
      argv: [],
      io,
      deps: {
        platform: 'win32',
        homeDir: 'C:\\Users\\Dev',
        env: {
          PATH: 'c:\\users\\dev\\.local\\bin;C:\\Program Files\\nodejs',
          APPDATA: 'C:\\Users\\Dev\\AppData\\Roaming',
        },
        pathExists: (p) =>
          p.endsWith('src\\cli.ts') || p.endsWith('src/cli.ts'),
        isFile: (p) =>
          eq(p, 'C:\\Program Files\\nodejs\\npm.exe') ||
          (!removed.some((r) => eq(r, p)) && eq(p, localLink)) ||
          eq(p, 'C:\\Users\\Dev\\AppData\\Roaming\\npm\\fan.cmd'),
        isSymlink: (p) =>
          !removed.some((r) => eq(r, p)) &&
          (eq(p, localLink) || eq(p, npmPkgLink)),
        readlink: (p) =>
          eq(p, localLink) ? `${repoPkg}\\bin\\fan.cmd` : repoPkg,
        realpath: (p) => {
          if (eq(p, localLink)) return `${repoPkg}\\bin\\fan.cmd`;
          if (eq(p, npmPkgLink)) return repoPkg;
          return p;
        },
        unlink: (p) => {
          removed.push(p);
        },
        fetchLatest: async (_pkg, reg) => ({
          ok: true,
          version: '1.5.1',
          registry: reg,
        }),
        execPlan: () => ({ status: 0 }),
      },
    });

    expect(code).toBe(0);
    expect(removed.some((p) => eq(p, npmPkgLink))).toBe(true);
    expect(removed.some((p) => eq(p, localLink))).toBe(true);
    expect(out.join('\n')).toContain('local source symlink');
    expect(out.join('\n')).toContain('Unlinked source symlink(s)');
  });
});
