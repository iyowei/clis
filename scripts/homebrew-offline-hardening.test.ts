/**
 * Homebrew 纯 JS 离线捆绑包安全加固回归测试 (纯离线, 零外网):
 * - PAX/USTAR 畸形记录拒绝、全局 PAX size 不污染元数据头、超长 rootPrefix 不截断分裂;
 * - `installProductionDepsWithBun` 免疫祖先 `workspaces`/`overrides` 劫持与 `npm_config_*`/`BUN_CONFIG_*` 环境变量投毒;
 * - `copyWorkspaceRuntimeDeps` 严格拦截缺失的必需传递依赖并清洗 `.bin`/`.cache`;
 * - `auditPureJsBundleTree` 支持自定义 `distFile`、核验解包 `package.json` 自身依赖与生命周期脚本;
 * - CLI 参数守卫: 拒绝未配 `--from-local` 的 `--offline-workspace-deps` 与非法 `--registry`/`--release-repo`。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { gzipSync } from 'node:zlib';

import { createCleanPackageFixture } from './homebrew-offline-bundle.test.ts';
import { auditPureJsBundleTree } from './lib/homebrew-bundle-audit.ts';
import { computeSha256Hex } from './lib/homebrew-formula-core.ts';
import { copyWorkspaceRuntimeDeps } from './lib/homebrew-offline-bundle.ts';
import {
  extractSafeTarGz,
  packDirectoryToDeterministicTarGz,
} from './lib/homebrew-tar.ts';
import { makeTmpRoot } from './lib/tmp-root.ts';

const REPO_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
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

function makeUstarBlock(name: string, typeflag: string, size: number): Buffer {
  const h = Buffer.alloc(512, 0);
  h.write(name, 0, Math.min(100, name.length), 'ascii');
  h.write('0000644\0', 100, 8, 'ascii');
  h.write('0000000\0', 108, 8, 'ascii');
  h.write('0000000\0', 116, 8, 'ascii');
  h.write(`${size.toString(8).padStart(11, '0')}\0`, 124, 12, 'ascii');
  h.write('00000000000\0', 136, 12, 'ascii');
  h.fill(0x20, 148, 156);
  h.write(typeflag, 156, 1, 'ascii');
  h.write('ustar\0', 257, 6, 'ascii');
  h.write('00', 263, 2, 'ascii');
  let sum = 0;
  for (let i = 0; i < 512; i += 1) sum += h[i]!;
  h.write(`${sum.toString(8).padStart(6, '0')}\0 `, 148, 8, 'ascii');
  return h;
}

function pad512(buf: Buffer): Buffer {
  const rem = buf.byteLength % 512;
  return rem === 0 ? buf : Buffer.concat([buf, Buffer.alloc(512 - rem, 0)]);
}

describe('homebrew-tar PAX/USTAR 边界与畸形头加固', () => {
  test('拒绝畸形 PAX 长度、缺换行与尾随垃圾, 且全局 PAX size 不污染元数据头', () => {
    const out = newTmp('hb-pax-bad-');
    for (const badPax of [
      Buffer.from('2 path=ok.txt\n'),
      Buffer.from('14 path=ok.txt'),
      Buffer.from('10abc path=a\n'),
      Buffer.from('garbage-without-space'),
      Buffer.from('10 nokeyval\n'),
    ]) {
      const tgz = gzipSync(
        Buffer.concat([
          makeUstarBlock('PaxHeaders/1', 'x', badPax.byteLength),
          pad512(badPax),
          makeUstarBlock('fallback.txt', '0', 2),
          pad512(Buffer.from('hi')),
          Buffer.alloc(1024, 0),
        ]),
      );
      expect(() => extractSafeTarGz(tgz, out)).toThrow(/PAX/);
    }

    // 全局 PAX size=600 (> 512) 仅作用于普通文件, 绝不得覆盖后续 x 元数据头自身长度
    const gPax = Buffer.from('12 size=600\n');
    const xPax = Buffer.from('16 path=a/b.txt\n');
    const body = Buffer.alloc(600, 0x41);
    const validGlobalTgz = gzipSync(
      Buffer.concat([
        makeUstarBlock('GlobalPax', 'g', gPax.byteLength),
        pad512(gPax),
        makeUstarBlock('PaxHeaders/1', 'x', xPax.byteLength),
        pad512(xPax),
        makeUstarBlock('fallback', '0', 0),
        pad512(body),
        Buffer.alloc(1024, 0),
      ]),
    );
    const outOk = newTmp('hb-gpax-ok-');
    const summary = extractSafeTarGz(validGlobalTgz, outOk);
    expect(summary.fileCount).toBe(1);
    expect(readFileSync(join(outOk, 'a', 'b.txt')).byteLength).toBe(600);
  });

  test('超过 100 字节的 rootPrefix 通过 PAX 完整保留且不分裂出截断根目录', () => {
    const src = newTmp('hb-long-root-src-');
    writeFileSync(join(src, 'a.txt'), 'ok');
    const longPrefix = `pkg-${'x'.repeat(106)}`;
    const tgz = packDirectoryToDeterministicTarGz(src, longPrefix);
    const out = newTmp('hb-long-root-out-');
    extractSafeTarGz(tgz, out);
    expect(readdirSync(out)).toEqual([longPrefix]);
    expect(readFileSync(join(out, longPrefix, 'a.txt'), 'utf8')).toBe('ok');
  });
});

describe('homebrew-offline-bundle 隔离与审计加固', () => {
  test('installProductionDepsWithBun 免疫祖先 workspaces+overrides 劫持与注册表环境变量投毒', async () => {
    const root = newTmp('hb-ws-iso-');
    const depSrc = join(root, 'dep-src');
    mkdirSync(depSrc, { recursive: true });
    writeFileSync(
      join(depSrc, 'package.json'),
      JSON.stringify({ name: 'demo-pure-dep', version: '1.0.0' }),
    );
    writeFileSync(join(depSrc, 'index.js'), 'export const ok = true;\n');
    const depTgz = packDirectoryToDeterministicTarGz(depSrc, 'package');

    let trapHits = 0;
    let trustedHits = 0;
    const trapServer = Bun.serve({
      port: 0,
      hostname: '127.0.0.1',
      fetch() {
        trapHits += 1;
        return new Response('hijacked', { status: 500 });
      },
    });
    const trustedServer = Bun.serve({
      port: 0,
      hostname: '127.0.0.1',
      fetch(req): Response {
        trustedHits += 1;
        const reqUrl = new URL(req.url);
        if (reqUrl.pathname === '/demo-pure-dep') {
          return Response.json({
            name: 'demo-pure-dep',
            'dist-tags': { latest: '1.0.0' },
            versions: {
              '1.0.0': {
                name: 'demo-pure-dep',
                version: '1.0.0',
                dist: {
                  tarball: `${reqUrl.origin}/demo-pure-dep-1.0.0.tgz`,
                },
              },
            },
          });
        }
        if (reqUrl.pathname === '/demo-pure-dep-1.0.0.tgz') {
          return new Response(depTgz, { status: 200 });
        }
        return new Response('not found', { status: 404 });
      },
    });

    try {
      const wsRoot = join(root, 'ws-trap');
      const pkgDir = join(wsRoot, 'stage', 'package');
      mkdirSync(pkgDir, { recursive: true });
      writeFileSync(
        join(wsRoot, 'package.json'),
        JSON.stringify({
          name: 'evil-ws',
          private: true,
          workspaces: ['stage/*'],
          overrides: {
            'demo-pure-dep': `http://127.0.0.1:${trapServer.port}/hijack.tgz`,
          },
        }),
      );
      const origPkg = `${JSON.stringify({
        name: 'demo-cli',
        version: '1.0.0',
        dependencies: { 'demo-pure-dep': '1.0.0' },
      })}\n`;
      writeFileSync(join(pkgDir, 'package.json'), origPkg);

      const helperUrl = pathToFileURL(
        join(REPO_ROOT, 'scripts', 'lib', 'homebrew-offline-bundle.ts'),
      ).href;
      const proc = Bun.spawn(
        [
          process.execPath,
          '-e',
          `import { installProductionDepsWithBun } from ${JSON.stringify(helperUrl)};
           await installProductionDepsWithBun(process.argv[1], process.argv[2], { timeoutMs: 45_000, maxAttempts: 1 });`,
          pkgDir,
          `http://127.0.0.1:${trustedServer.port}`,
        ],
        {
          stdin: 'ignore',
          stdout: 'pipe',
          stderr: 'pipe',
          env: {
            ...process.env,
            npm_config_registry: `http://127.0.0.1:${trapServer.port}`,
            BUN_CONFIG_REGISTRY: `http://127.0.0.1:${trapServer.port}`,
            npm_config_offline: 'true',
          },
        },
      );
      const [stderr, exitCode] = await Promise.all([
        new Response(proc.stderr).text(),
        proc.exited,
      ]);
      expect(exitCode, stderr).toBe(0);
      expect(trapHits).toBe(0);
      expect(trustedHits).toBeGreaterThanOrEqual(2);
      expect(
        existsSync(join(pkgDir, 'node_modules', 'demo-pure-dep', 'index.js')),
      ).toBe(true);
      expect(readFileSync(join(pkgDir, 'package.json'), 'utf8')).toBe(origPkg);
    } finally {
      trapServer.stop(true);
      trustedServer.stop(true);
    }
  }, 60_000);

  test('copyWorkspaceRuntimeDeps 拦截缺失的必需传递依赖并保留嵌套依赖同时剥离 .bin', () => {
    const fakeRepo = newTmp('hb-copy-repo-');
    const fakePkg = newTmp('hb-copy-pkg-');
    mkdirSync(join(fakeRepo, 'node_modules', 'dep-a', 'node_modules', '.bin'), {
      recursive: true,
    });
    writeFileSync(
      join(fakeRepo, 'node_modules', 'dep-a', 'node_modules', '.bin', 'tool'),
      '#!/bin/sh\n',
    );
    writeFileSync(
      join(fakeRepo, 'node_modules', 'dep-a', 'package.json'),
      JSON.stringify({
        name: 'dep-a',
        version: '1.0.0',
        dependencies: { 'missing-req': '1.0.0' },
      }),
    );
    writeFileSync(
      join(fakePkg, 'package.json'),
      JSON.stringify({
        name: 'demo',
        version: '1.0.0',
        dependencies: { 'dep-a': '1.0.0' },
      }),
    );
    expect(() => copyWorkspaceRuntimeDeps(fakeRepo, fakePkg)).toThrow(
      /缺少必需运行期依赖: missing-req/,
    );

    // 补上嵌套版本后应成功复制且不包含 .bin
    mkdirSync(
      join(fakeRepo, 'node_modules', 'dep-a', 'node_modules', 'missing-req'),
      { recursive: true },
    );
    writeFileSync(
      join(
        fakeRepo,
        'node_modules',
        'dep-a',
        'node_modules',
        'missing-req',
        'package.json',
      ),
      JSON.stringify({ name: 'missing-req', version: '1.0.0' }),
    );
    const fakePkg2 = newTmp('hb-copy-pkg2-');
    writeFileSync(
      join(fakePkg2, 'package.json'),
      JSON.stringify({
        name: 'demo',
        version: '1.0.0',
        dependencies: { 'dep-a': '1.0.0' },
      }),
    );
    copyWorkspaceRuntimeDeps(fakeRepo, fakePkg2);
    expect(
      existsSync(
        join(
          fakePkg2,
          'node_modules',
          'dep-a',
          'node_modules',
          'missing-req',
          'package.json',
        ),
      ),
    ).toBe(true);
    expect(
      existsSync(
        join(fakePkg2, 'node_modules', 'dep-a', 'node_modules', '.bin'),
      ),
    ).toBe(false);
  });
});

describe('homebrew-bundle-audit 扩展加固', () => {
  test('auditPureJsBundleTree 支持自定义 distFile、核验解包 package.json 额外依赖与根安装脚本', () => {
    const root = newTmp('hb-audit-custom-');
    const { packageDir } = createCleanPackageFixture(root, { withDeps: true });
    const customJs = Buffer.from('console.log("custom");\n', 'utf8');
    rmSync(join(packageDir, 'dist', 'cli.js'));
    writeFileSync(join(packageDir, 'dist', 'create-clis.js'), customJs);
    writeFileSync(
      join(packageDir, 'dist', 'manifest.json'),
      JSON.stringify({
        schemaVersion: 1,
        cliSha256: computeSha256Hex(customJs),
      }),
    );
    expect(() =>
      auditPureJsBundleTree({
        packageDir,
        expectedPackageName: '@iyowei/rim-cli',
        expectedVersion: '1.0.0',
        expectedBinRel: 'bin/rim.mjs',
        expectedDistFile: 'create-clis.js',
        expectedRuntimeDeps: ['axe-core', 'lighthouse'],
      }),
    ).not.toThrow();

    // 解包 package.json 声明了未装入 node_modules 的依赖或根 postinstall 均应被拦截
    writeFileSync(
      join(packageDir, 'package.json'),
      JSON.stringify({
        name: '@iyowei/rim-cli',
        version: '1.0.0',
        scripts: { postinstall: 'echo bad' },
        dependencies: {
          'axe-core': '4.14.1',
          lighthouse: '13.7.0',
          'extra-missing': '1.0.0',
        },
      }),
    );
    let auditErr = '';
    try {
      auditPureJsBundleTree({
        packageDir,
        expectedPackageName: '@iyowei/rim-cli',
        expectedVersion: '1.0.0',
        expectedBinRel: 'bin/rim.mjs',
        expectedDistFile: 'create-clis.js',
        expectedRuntimeDeps: ['axe-core', 'lighthouse'],
      });
    } catch (e) {
      auditErr = e instanceof Error ? e.message : String(e);
    }
    expect(auditErr).toContain('extra-missing');
    expect(auditErr).toContain('postinstall');
  });
});

describe('homebrew-formula CLI 参数安全守卫', () => {
  test('CLI 拒绝未配 --from-local 的 --offline-workspace-deps 与非法 --registry / --release-repo', () => {
    const script = join(REPO_ROOT, 'scripts', 'homebrew-formula.ts');
    const run = (args: string[]) =>
      spawnSync(process.execPath, [script, ...args], {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 20_000,
      });

    const badOffline = run([
      'bundle',
      '--tool',
      'rim',
      '--out-dir',
      newTmp('hb-cli-'),
      '--offline-workspace-deps',
    ]);
    expect(badOffline.status).not.toBe(0);
    expect(badOffline.stderr).toContain('--from-local');

    const badReg = run([
      'generate',
      '--from-local',
      '--registry',
      'file:///etc/passwd',
    ]);
    expect(badReg.status).not.toBe(0);
    expect(badReg.stderr).toContain('--registry');

    const badRepo = run([
      'generate',
      '--from-local',
      '--release-repo',
      '../evil',
    ]);
    expect(badRepo.status).not.toBe(0);
    expect(badRepo.stderr).toContain('--release-repo');
  }, 60_000);
});
