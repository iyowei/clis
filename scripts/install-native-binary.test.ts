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
