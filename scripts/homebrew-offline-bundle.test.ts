/**
 * Homebrew 纯 JS 离线捆绑包 (`offline-bundle`) 确定性打包、安全审计与装配单测 (100% 纯离线, 零外网)。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  mkdirSync,
  readFileSync,
  rmSync,
  symlinkSync,
  utimesSync,
  writeFileSync,
} from 'node:fs';
import { join } from 'node:path';
import { gzipSync } from 'node:zlib';

import {
  assertSafeRegistryDependencies,
  auditPureJsBundleTree,
  detectNativeBinaryMagic,
} from './lib/homebrew-bundle-audit.ts';
import {
  type DiscoveredHomebrewCli,
  buildGithubReleaseAssetUrl,
  buildGithubReleaseTag,
  buildHomebrewBundleAssetName,
  computeSha256Hex,
} from './lib/homebrew-formula-core.ts';
import { assembleOfflineHomebrewBundle } from './lib/homebrew-offline-bundle.ts';
import {
  extractSafeTarGz,
  packDirectoryToDeterministicTarGz,
} from './lib/homebrew-tar.ts';
import { makeTmpRoot } from './lib/tmp-root.ts';

const tmpDirs: string[] = [];

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 15_000);

function newTmp(prefix: string): string {
  const dir = makeTmpRoot(prefix);
  tmpDirs.push(dir);
  return dir;
}

export function installMockPureJsDeps(packageDir: string): void {
  for (const [dep, ver] of [
    ['axe-core', '4.14.1'],
    ['lighthouse', '13.7.0'],
  ] as const) {
    const depDir = join(packageDir, 'node_modules', dep);
    mkdirSync(depDir, { recursive: true });
    writeFileSync(
      join(depDir, 'package.json'),
      JSON.stringify({ name: dep, version: ver, scripts: { test: 'echo ok' } }),
    );
    writeFileSync(join(depDir, 'index.js'), `export default "${dep}";\n`);
  }
}

export function createCleanPackageFixture(
  rootDir: string,
  opts: { withDeps?: boolean } = {},
): { packageDir: string; cliJs: Buffer } {
  const packageDir = join(rootDir, 'package');
  mkdirSync(join(packageDir, 'bin'), { recursive: true });
  mkdirSync(join(packageDir, 'dist'), { recursive: true });
  const cliJs = Buffer.from('console.log("rim-ok");\n', 'utf8');
  writeFileSync(
    join(packageDir, 'package.json'),
    JSON.stringify(
      {
        name: '@iyowei/rim-cli',
        version: '1.0.0',
        type: 'module',
        bin: { rim: 'bin/rim.mjs' },
        dependencies: { 'axe-core': '4.14.1', lighthouse: '13.7.0' },
      },
      null,
      2,
    ),
  );
  writeFileSync(join(packageDir, 'bin', 'rim.mjs'), '#!/usr/bin/env node\n');
  writeFileSync(
    join(packageDir, 'bin', 'bunfig.toml'),
    'env = false\npreload = []\n',
  );
  writeFileSync(join(packageDir, 'dist', 'cli.js'), cliJs);
  writeFileSync(
    join(packageDir, 'dist', 'manifest.json'),
    JSON.stringify({ schemaVersion: 1, cliSha256: computeSha256Hex(cliJs) }),
  );
  if (opts.withDeps === true) installMockPureJsDeps(packageDir);
  return { packageDir, cliJs };
}

function buildRawTarGzSingleEntry(
  name: string,
  typeflag: string,
  content: Buffer,
): Uint8Array {
  const header = Buffer.alloc(512, 0);
  header.write(name, 0, Math.min(100, name.length), 'ascii');
  header.write('0000644\0', 100, 8, 'ascii');
  header.write('0000000\0', 108, 8, 'ascii');
  header.write('0000000\0', 116, 8, 'ascii');
  header.write(
    `${content.byteLength.toString(8).padStart(11, '0')}\0`,
    124,
    12,
    'ascii',
  );
  header.write('00000000000\0', 136, 12, 'ascii');
  header.fill(0x20, 148, 156);
  header.write(typeflag, 156, 1, 'ascii');
  header.write('ustar\0', 257, 6, 'ascii');
  header.write('00', 263, 2, 'ascii');
  let sum = 0;
  for (let i = 0; i < 512; i += 1) sum += header[i]!;
  header.write(`${sum.toString(8).padStart(6, '0')}\0 `, 148, 8, 'ascii');
  const padLen =
    content.byteLength % 512 === 0 ? 0 : 512 - (content.byteLength % 512);
  return new Uint8Array(
    gzipSync(
      Buffer.concat([
        header,
        content,
        Buffer.alloc(padLen, 0),
        Buffer.alloc(1024, 0),
      ]),
    ),
  );
}

export const RIM_CLI_FIXTURE: DiscoveredHomebrewCli = {
  formula: 'rim',
  packageName: '@iyowei/rim-cli',
  dir: 'packages/rim-cli',
  workspaceVersion: '1.0.0',
  binRel: 'bin/rim.mjs',
  license: 'MIT',
  desc: 'All-in-one black-box website audit and release gate CLI',
  homepage: 'https://github.com/iyowei/clis/tree/main/packages/rim-cli',
  macosOnly: false,
  testHelpMatch: 'Usage',
  runtimeDeps: ['axe-core', 'lighthouse'],
  bundleMode: 'offline-bundle',
  eligible: true,
};

describe('homebrew-tar 确定性打包与安全防穿越解包', () => {
  test('短路径、USTAR 前缀路径、PAX 超长文件名与 UTF-8 路径无损往返且 SHA-256 逐字节确定', () => {
    const src = newTmp('hb-tar-src-');
    const medium = `${'a'.repeat(40)}/${'b'.repeat(40)}/${'c'.repeat(35)}`;
    // 单文件名 114B (> USTAR 100B 上限), 强制走 PAX 扩展头同时保持总路径 < Windows MAX_PATH (260)
    const paxLongFile = `deep/${'long-file-'.repeat(11)}x.js`;
    mkdirSync(join(src, medium), { recursive: true });
    mkdirSync(join(src, 'deep'), { recursive: true });
    mkdirSync(join(src, 'bin'), { recursive: true });
    writeFileSync(join(src, 'bin', 'rim.mjs'), 'export {};\n');
    writeFileSync(join(src, medium, 'mid.js'), 'const mid = 1;\n');
    writeFileSync(join(src, paxLongFile), 'const longPath = 2;\n');

    const tgz1 = packDirectoryToDeterministicTarGz(src, 'package');
    utimesSync(join(src, 'bin', 'rim.mjs'), 1_700_000_000, 1_700_000_000);
    const tgz2 = packDirectoryToDeterministicTarGz(src, 'package');
    expect(computeSha256Hex(tgz1)).toBe(computeSha256Hex(tgz2));

    const out = newTmp('hb-tar-out-');
    const summary = extractSafeTarGz(tgz1, out);
    expect(summary.fileCount).toBe(3);
    expect(readFileSync(join(out, 'package', paxLongFile), 'utf8')).toBe(
      'const longPath = 2;\n',
    );

    // UTF-8 文件名通过 PAX 扩展头无损往返 (纯 JS 编解码与宿主机 Windows 代码页解耦)
    const utf8Src = newTmp('hb-tar-utf8-src-');
    writeFileSync(join(utf8Src, '中文说明.txt'), 'utf8-ok\n');
    const utf8Out = newTmp('hb-tar-utf8-out-');
    extractSafeTarGz(
      packDirectoryToDeterministicTarGz(utf8Src, 'package'),
      utf8Out,
    );
    expect(readFileSync(join(utf8Out, 'package', '中文说明.txt'), 'utf8')).toBe(
      'utf8-ok\n',
    );

    const probe = spawnSync('tar', ['--version'], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'ignore'],
      timeout: 20_000,
    });
    if (probe.error === undefined && probe.status === 0) {
      const osOut = newTmp('hb-tar-os-');
      const tgzPath = join(osOut, 'bundle.tar.gz');
      writeFileSync(tgzPath, tgz1);
      const ext = spawnSync('tar', ['-xzf', tgzPath, '-C', osOut], {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      });
      expect(ext.status, ext.stderr).toBe(0);
      expect(
        readFileSync(join(osOut, 'package', medium, 'mid.js'), 'utf8'),
      ).toBe('const mid = 1;\n');
      expect(readFileSync(join(osOut, 'package', paxLongFile), 'utf8')).toBe(
        'const longPath = 2;\n',
      );
    }
  }, 30_000);

  test('打包拒绝符号链接, 解包拒绝路径穿越、绝对路径与符号链接条目', () => {
    const symDir = newTmp('hb-tar-sym-');
    const realSub = join(symDir, 'real-sub');
    mkdirSync(realSub, { recursive: true });
    writeFileSync(join(realSub, 'real.txt'), 'hi');
    symlinkSync(
      realSub,
      join(symDir, 'link-sub'),
      process.platform === 'win32' ? 'junction' : 'dir',
    );
    expect(() => packDirectoryToDeterministicTarGz(symDir, 'package')).toThrow(
      /符号链接/,
    );

    const out = newTmp('hb-tar-bad-');
    expect(() =>
      extractSafeTarGz(
        buildRawTarGzSingleEntry('../escape.txt', '0', Buffer.from('bad')),
        out,
      ),
    ).toThrow(/非法点段|越出/);
    expect(() =>
      extractSafeTarGz(
        buildRawTarGzSingleEntry('/etc/passwd', '0', Buffer.from('bad')),
        out,
      ),
    ).toThrow(/绝对路径/);
    expect(() =>
      extractSafeTarGz(
        buildRawTarGzSingleEntry('package/link', '2', Buffer.alloc(0)),
        out,
      ),
    ).toThrow(/不安全的 tar 条目类型/);
  });
});

describe('homebrew-bundle-audit 纯 JS 安全审计与装配契约', () => {
  test('buildGithubReleaseAssetUrl 与 assertSafeRegistryDependencies 校验白名单并拦截越界输入', () => {
    expect(buildGithubReleaseTag('@iyowei/rim-cli', '1.0.0')).toBe(
      '@iyowei/rim-cli@1.0.0',
    );
    expect(buildHomebrewBundleAssetName('rim', '1.0.0')).toBe(
      'rim-homebrew-1.0.0.tar.gz',
    );
    expect(
      buildGithubReleaseAssetUrl(
        'iyowei/clis',
        '@iyowei/rim-cli',
        '1.0.0',
        'rim',
      ),
    ).toBe(
      'https://github.com/iyowei/clis/releases/download/%40iyowei%2Frim-cli%401.0.0/rim-homebrew-1.0.0.tar.gz',
    );
    expect(() =>
      buildGithubReleaseAssetUrl('../evil', '@iyowei/rim-cli', '1.0.0', 'rim'),
    ).toThrow();
    expect(() =>
      assertSafeRegistryDependencies({
        lighthouse: '13.7.0',
        'axe-core': '^4.14.1',
        aliased: 'npm:chalk@5.3.0',
      }),
    ).not.toThrow();
    for (const bad of [
      { evil: 'file:../secret' },
      { evil: 'git+https://example.com/a.git' },
      { evil: 'https://example.com/pkg.tgz' },
      { evil: 'workspace:*' },
      { '../escape': '1.0.0' },
    ]) {
      expect(() => assertSafeRegistryDependencies(bad)).toThrow();
    }
  });

  test('detectNativeBinaryMagic 精确识别 ELF / Mach-O / Fat Mach-O / PE 且不误报文本或 Java class', () => {
    const dir = newTmp('hb-magic-');
    const write = (name: string, buf: Buffer): string => {
      const p = join(dir, name);
      writeFileSync(p, buf);
      return p;
    };
    const peBuf = Buffer.alloc(128, 0);
    peBuf[0] = 0x4d;
    peBuf[1] = 0x5a;
    peBuf.writeUInt32LE(64, 60);
    peBuf.write('PE\0\0', 64, 4, 'ascii');

    expect(
      detectNativeBinaryMagic(
        write('elf.bin', Buffer.from([0x7f, 0x45, 0x4c, 0x46, 0x02])),
        5,
      ),
    ).toBe('ELF');
    expect(
      detectNativeBinaryMagic(
        write('macho.bin', Buffer.from([0xcf, 0xfa, 0xed, 0xfe, 0x00])),
        5,
      ),
    ).toBe('Mach-O');
    expect(
      detectNativeBinaryMagic(
        write(
          'fat.bin',
          Buffer.from([0xca, 0xfe, 0xba, 0xbe, 0x00, 0x00, 0x00, 0x02]),
        ),
        8,
      ),
    ).toBe('Mach-O-Fat');
    expect(
      detectNativeBinaryMagic(
        write(
          'Sample.class',
          Buffer.from([0xca, 0xfe, 0xba, 0xbe, 0x00, 0x00, 0x00, 0x41]),
        ),
        8,
      ),
    ).toBeNull();
    expect(detectNativeBinaryMagic(write('win.bin', peBuf), 128)).toBe('PE');
    expect(
      detectNativeBinaryMagic(
        write('mz.js', Buffer.from('MZ is just a plain JS comment\n')),
        30,
      ),
    ).toBeNull();
  });

  test('auditPureJsBundleTree 放行纯 JS 树并拦截伪装 ELF、安装脚本、gyp、摘要篡改与确定性装配', async () => {
    const cleanRoot = newTmp('hb-audit-clean-');
    const { packageDir } = createCleanPackageFixture(cleanRoot, {
      withDeps: true,
    });
    const auditOpts = {
      packageDir,
      expectedPackageName: '@iyowei/rim-cli',
      expectedVersion: '1.0.0',
      expectedBinRel: 'bin/rim.mjs',
      expectedRuntimeDeps: ['axe-core', 'lighthouse'],
    };
    expect(auditPureJsBundleTree(auditOpts).packageCount).toBe(2);

    const disguised = join(packageDir, 'node_modules', 'lighthouse', 'bad.js');
    writeFileSync(disguised, Buffer.from([0x7f, 0x45, 0x4c, 0x46, 0x02, 0x01]));
    expect(() => auditPureJsBundleTree(auditOpts)).toThrow(/ELF/);
    rmSync(disguised);

    writeFileSync(
      join(packageDir, 'node_modules', 'axe-core', 'package.json'),
      JSON.stringify({
        name: 'axe-core',
        version: '4.14.1',
        scripts: { postinstall: 'node evil.js' },
      }),
    );
    writeFileSync(
      join(packageDir, 'node_modules', 'axe-core', 'binding.gyp'),
      '{}',
    );
    expect(() => auditPureJsBundleTree(auditOpts)).toThrow(/postinstall/);
    expect(() => auditPureJsBundleTree(auditOpts)).toThrow(/binding\.gyp/);

    const tampered = createCleanPackageFixture(newTmp('hb-audit-tamper-'), {
      withDeps: true,
    });
    writeFileSync(join(tampered.packageDir, 'dist', 'cli.js'), 'evil();\n');
    expect(() =>
      auditPureJsBundleTree({ ...auditOpts, packageDir: tampered.packageDir }),
    ).toThrow(/SHA-256/);

    const src = createCleanPackageFixture(newTmp('hb-asm-src-'), {
      withDeps: false,
    });
    const npmTgz = packDirectoryToDeterministicTarGz(src.packageDir, 'package');
    const b1 = await assembleOfflineHomebrewBundle({
      cli: RIM_CLI_FIXTURE,
      version: '1.0.0',
      npmTgzBytes: npmTgz,
      registry: 'https://registry.npmjs.org',
      installDepsFn: (dir) => installMockPureJsDeps(dir),
    });
    const b2 = await assembleOfflineHomebrewBundle({
      cli: RIM_CLI_FIXTURE,
      version: '1.0.0',
      npmTgzBytes: npmTgz,
      registry: 'https://registry.npmjs.org',
      installDepsFn: (dir) => installMockPureJsDeps(dir),
    });
    expect(b1.sha256).toBe(b2.sha256);
    expect(b1.audit.runtimeDeps).toEqual(['axe-core', 'lighthouse']);
  });
});
