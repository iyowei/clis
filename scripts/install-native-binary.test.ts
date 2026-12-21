/**
 * 原生二进制 Rust CLI (`runtime: "native-binary"`, 如 `m3f`) 的跨平台安装脚本静态契约与零 JS 运行时 E2E 测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  chmodSync,
  existsSync,
  mkdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { join, resolve } from 'node:path';

import {
  buildHermeticPosixBin,
  runAsync,
} from './lib/install-test-fixtures.ts';
import { makeTmpRoot } from './lib/tmp-root.ts';
import { isNativeBinaryTool, loadToolsManifest } from './lib/tools-manifest.ts';

const ROOT = resolve(import.meta.dir, '..');
const tempDirs: string[] = [];

afterEach(() => {
  while (tempDirs.length > 0) {
    rmSync(tempDirs.pop()!, { recursive: true, force: true });
  }
}, 20_000);

describe('native-binary 工具一键安装脚本静态契约与零 JS 运行时 E2E', () => {
  test('全部 native-binary 工具具备独立 install.sh / install.ps1 且根安装器声明原生二进制通道', () => {
    const manifest = loadToolsManifest(ROOT);
    const nativeTools = manifest.tools.filter((t) => isNativeBinaryTool(t));
    expect(nativeTools.length).toBeGreaterThanOrEqual(1);

    const rootSh = readFileSync(join(ROOT, 'install.sh'), 'utf8');
    const rootPs1 = readFileSync(join(ROOT, 'install.ps1'), 'utf8');
    expect(rootSh).toContain('TOOL_RUNTIME="native-binary"');
    expect(rootSh).toContain('install_native_binary_tool');
    expect(rootPs1).toContain("Runtime = 'native-binary'");
    expect(rootPs1).toContain('aarch64-pc-windows-msvc');

    for (const tool of nativeTools) {
      const shPath = join(ROOT, tool.cliDir, 'install.sh');
      const ps1Path = join(ROOT, tool.cliDir, 'install.ps1');
      expect(existsSync(shPath), `缺少 ${tool.cliDir}/install.sh`).toBe(true);
      expect(existsSync(ps1Path), `缺少 ${tool.cliDir}/install.ps1`).toBe(true);
      expect(readFileSync(shPath, 'utf8')).toContain(`TOOL='${tool.bin}'`);
      const ps1Raw = readFileSync(ps1Path);
      expect(
        ps1Raw.subarray(0, 3).equals(Buffer.from([0xef, 0xbb, 0xbf])),
        `${tool.cliDir}/install.ps1 须带 UTF-8 BOM 以兼容 Windows PowerShell 5.1`,
      ).toBe(true);
      expect(ps1Raw.toString('utf8')).toContain(`$Tool = '${tool.bin}'`);
      if (process.platform !== 'win32') {
        const chk = spawnSync('sh', ['-n', shPath], { encoding: 'utf8' });
        expect(chk.status, chk.stderr).toBe(0);
      }
    }
  }, 30_000);

  if (process.platform !== 'win32') {
    test('m3f 在零 Bun/零 Node 隔离环境中可通过 --from-tarball 强校验安装、运行并干净卸载', async () => {
      const root = makeTmpRoot('clis-e2e-m3f-native-');
      tempDirs.push(root);
      const home = join(root, 'home');
      const pkgStage = join(root, 'pkg-stage');
      const dataDir = join(root, 'data');
      const binDir = join(root, 'bin');
      mkdirSync(home, { recursive: true });
      mkdirSync(pkgStage, { recursive: true });

      const fakeBin = join(pkgStage, 'm3f');
      writeFileSync(
        fakeBin,
        '#!/bin/sh\nif [ "${1:-}" = "--version" ]; then\n  echo "m3f 0.1.0"\n  exit 0\nfi\necho "m3f-native-ok"\n',
        'utf8',
      );
      chmodSync(fakeBin, 0o755);

      const tgzPath = join(root, 'm3f-0.1.0-native.tar.gz');
      const packRes = spawnSync(
        'tar',
        ['-czf', tgzPath, '-C', pkgStage, 'm3f'],
        { encoding: 'utf8' },
      );
      expect(packRes.status, packRes.stderr).toBe(0);
      const tgzSha256 = createHash('sha256')
        .update(readFileSync(tgzPath))
        .digest('hex');

      const zeroJsBin = buildHermeticPosixBin(root, {});
      const baseEnv = {
        HOME: home,
        PATH: zeroJsBin,
        M3F_INSTALL_HOME: dataDir,
        M3F_BIN_DIR: binDir,
        CLIS_NON_INTERACTIVE: '1',
      };

      const badRes = await runAsync(
        'sh',
        [
          join(ROOT, 'packages', 'm3f', 'install.sh'),
          '--from-tarball',
          tgzPath,
          '--tarball-sha256',
          '0'.repeat(64),
          '--no-path',
        ],
        { timeoutMs: 30_000, env: baseEnv },
      );
      expect(badRes.status).not.toBe(0);
      expect(existsSync(join(binDir, 'm3f'))).toBe(false);

      const okRes = await runAsync(
        'sh',
        [
          join(ROOT, 'packages', 'm3f', 'install.sh'),
          '--from-tarball',
          tgzPath,
          '--tarball-sha256',
          tgzSha256,
          '--no-path',
        ],
        { timeoutMs: 30_000, env: baseEnv },
      );
      expect(okRes.status, okRes.stderr).toBe(0);
      expect(existsSync(join(dataDir, 'runtime', 'bun'))).toBe(false);

      const marker = JSON.parse(
        readFileSync(
          join(dataDir, 'apps', 'm3f', '.clis-install.json'),
          'utf8',
        ),
      ) as { runtime: string; version: string; tool: string };
      expect(marker.runtime).toBe('native-binary');
      expect(marker.tool).toBe('m3f');
      expect(marker.version).toBe('0.1.0');

      const runRes = await runAsync(join(binDir, 'm3f'), ['--version'], {
        timeoutMs: 10_000,
        env: { HOME: home, PATH: zeroJsBin },
      });
      expect(runRes.status).toBe(0);
      expect(runRes.stdout.trim()).toBe('m3f 0.1.0');

      const unRes = await runAsync(
        'sh',
        [join(ROOT, 'packages', 'm3f', 'install.sh'), '--uninstall'],
        { timeoutMs: 20_000, env: baseEnv },
      );
      expect(unRes.status, unRes.stderr).toBe(0);
      expect(existsSync(join(binDir, 'm3f'))).toBe(false);
      expect(existsSync(join(dataDir, 'apps', 'm3f'))).toBe(false);
    }, 30_000);
  }
});

describe('native-binary 在线 GitHub Releases 发现与校验闭环 E2E', () => {
  if (process.platform !== 'win32') {
    test('m3f 在线 GitHub Releases 发现: 跳过 draft/prerelease、强校验 SHA256SUMS、空列表零反引号执行', async () => {
      const rootSh = readFileSync(join(ROOT, 'install.sh'), 'utf8');
      const nativeFnIdx = rootSh.indexOf('install_native_binary_tool()');
      expect(nativeFnIdx).toBeGreaterThan(0);
      const nativeBody = rootSh.slice(
        nativeFnIdx,
        rootSh.indexOf('\nmain()', nativeFnIdx),
      );
      expect(nativeBody).not.toContain('`');

      const root = makeTmpRoot('clis-e2e-m3f-online-');
      tempDirs.push(root);
      const home = join(root, 'home');
      const pkgStage = join(root, 'pkg-stage');
      const dataDir = join(root, 'data');
      const binDir = join(root, 'bin');
      mkdirSync(home, { recursive: true });
      mkdirSync(pkgStage, { recursive: true });

      const fakeBin = join(pkgStage, 'm3f');
      writeFileSync(
        fakeBin,
        '#!/bin/sh\nif [ "${1:-}" = "--version" ]; then\n  echo "0.1.0"\n  exit 0\nfi\necho "m3f-online-ok"\n',
        'utf8',
      );
      chmodSync(fakeBin, 0o755);

      const arch = process.arch === 'arm64' ? 'aarch64' : 'x86_64';
      const triple =
        process.platform === 'darwin'
          ? `${arch}-apple-darwin`
          : `${arch}-unknown-linux-gnu`;
      const assetName = `m3f-0.1.0-${triple}.tar.gz`;
      const tgzPath = join(root, assetName);
      const packRes = spawnSync(
        'tar',
        ['-czf', tgzPath, '-C', pkgStage, 'm3f'],
        {
          encoding: 'utf8',
        },
      );
      expect(packRes.status, packRes.stderr).toBe(0);
      const tgzBytes = readFileSync(tgzPath);
      const tgzSha = createHash('sha256').update(tgzBytes).digest('hex');

      let mode: 'empty' | 'tampered' | 'ok' = 'empty';
      const server = Bun.serve({
        port: 0,
        hostname: '127.0.0.1',
        fetch(req) {
          const url = new URL(req.url);
          if (url.pathname === '/releases') {
            if (mode === 'empty') {
              return new Response('[]', {
                headers: { 'content-type': 'application/json' },
              });
            }
            const releases = [
              {
                tag_name: 'm3f@v9.9.9',
                draft: true,
                prerelease: false,
                assets: [],
              },
              {
                tag_name: 'm3f@v0.2.0-rc.1',
                draft: false,
                prerelease: true,
                assets: [],
              },
              {
                tag_name: 'other@v1.0.0',
                draft: false,
                prerelease: false,
                assets: [],
              },
              {
                body: 'contains tricky string "draft": true and "prerelease": true inside body',
                draft: false,
                prerelease: false,
                tag_name: 'm3f@v0.1.0',
                assets: [{ name: assetName }],
              },
            ];
            return new Response(JSON.stringify(releases), {
              headers: { 'content-type': 'application/json' },
            });
          }
          if (url.pathname === '/download/m3f@v0.1.0/SHA256SUMS') {
            const sum = mode === 'tampered' ? 'f'.repeat(64) : tgzSha;
            return new Response(`${sum}  ${assetName}\n`, {
              headers: { 'content-type': 'text/plain' },
            });
          }
          if (url.pathname === `/download/m3f@v0.1.0/${assetName}`) {
            return new Response(tgzBytes, {
              headers: { 'content-type': 'application/octet-stream' },
            });
          }
          return new Response('not found', { status: 404 });
        },
      });

      try {
        const zeroJsBin = buildHermeticPosixBin(root, {});
        const baseEnv = {
          HOME: home,
          USERPROFILE: home,
          XDG_CONFIG_HOME: join(home, '.config'),
          PATH: zeroJsBin,
          M3F_INSTALL_HOME: dataDir,
          M3F_BIN_DIR: binDir,
          CLIS_NON_INTERACTIVE: '1',
          CLIS_NATIVE_RELEASES_API_URL: `http://127.0.0.1:${server.port}/releases`,
          CLIS_NATIVE_RELEASE_DOWNLOAD_BASE: `http://127.0.0.1:${server.port}/download`,
        };

        // 1. Empty releases: fails cleanly with advice, never executes `brew`
        mode = 'empty';
        const emptyRes = await runAsync(
          'sh',
          [
            join(ROOT, 'packages', 'm3f', 'install.sh'),
            '--lang',
            'en',
            '--no-path',
          ],
          { timeoutMs: 20_000, env: baseEnv },
        );
        expect(emptyRes.status).not.toBe(0);
        expect(emptyRes.stderr).toContain('brew install iyowei/tap/m3f');
        expect(emptyRes.stderr).not.toContain('command not found');

        // 2. Tampered SHA256SUMS: fails closed before installing binary
        mode = 'tampered';
        const badSumRes = await runAsync(
          'sh',
          [
            join(ROOT, 'packages', 'm3f', 'install.sh'),
            '--lang',
            'en',
            '--no-path',
          ],
          { timeoutMs: 20_000, env: baseEnv },
        );
        expect(badSumRes.status).not.toBe(0);
        expect(existsSync(join(binDir, 'm3f'))).toBe(false);

        // 3. Valid releases with draft + prerelease ahead of stable m3f@v0.1.0
        mode = 'ok';
        const okRes = await runAsync(
          'sh',
          [
            join(ROOT, 'packages', 'm3f', 'install.sh'),
            '--lang',
            'en',
            '--no-path',
          ],
          { timeoutMs: 20_000, env: baseEnv },
        );
        expect(okRes.status, okRes.stderr).toBe(0);
        expect(okRes.stdout).toContain('Installed: m3f@0.1.0');
        expect(existsSync(join(binDir, 'm3f'))).toBe(true);

        const verRes = await runAsync(join(binDir, 'm3f'), ['--version'], {
          timeoutMs: 10_000,
          env: {
            HOME: home,
            USERPROFILE: home,
            XDG_CONFIG_HOME: join(home, '.config'),
            PATH: zeroJsBin,
          },
        });
        expect(verRes.status).toBe(0);
        expect(verRes.stdout.trim()).toBe('0.1.0');

        const unRes = await runAsync(
          'sh',
          [join(ROOT, 'packages', 'm3f', 'install.sh'), '--uninstall'],
          { timeoutMs: 20_000, env: baseEnv },
        );
        expect(unRes.status, unRes.stderr).toBe(0);
        expect(existsSync(join(binDir, 'm3f'))).toBe(false);
      } finally {
        server.stop(true);
      }
    }, 30_000);
  }
});
