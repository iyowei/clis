/**
 * R22 安装器、Homebrew 与独立更新器纵深安全防线回归 (`R22-B02`/`B03`/`B04`/`B05`/`B08`/`NB03`/`NB04`/`NB05`):
 * - 拒绝裸本地归档 (`*.tgz`/`*.tar.gz`/`*.tar`/`~1.tgz`) 与前导点隐藏目录 (`.hidden-dep`/`..foo`) 依赖绕过;
 * - Homebrew Formula 包装垫片强制 `unset BUN_OPTIONS BUN_INSPECT_PRELOAD`, 拉取器强制禁用 302 HTTPS→HTTP 降级;
 * - 四处隔离环境清洗统一剥离 `NODE_TLS_REJECT_UNAUTHORIZED`;
 * - `install.sh` 委托卸载与生成 shim 的 Node 版本探针隔离 `NODE_OPTIONS`, 支持短横线开头本地 `--from-tarball=-weird.tgz`;
 * - `install.ps1` 委托卸载三分支与 `.cmd` 垫片探针全面隔离 `BUN_OPTIONS`/`BUN_INSPECT_PRELOAD`/`NODE_OPTIONS`;
 * - `uninstall-win32-cleanup` 拒绝含 `..`/引号/非 `cmd.exe` 尾名的 `SystemRoot`/`ComSpec`。
 */
import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';

import { buildIsolatedEnv } from '../packages/cli-updater/src/exec-core.ts';
import {
  assertSafeRegistryDependencies,
  buildDepInstallEnv,
} from '../packages/cli-updater/src/standalone-marker.ts';
import { scheduleWindowsDelayedRuntimeCleanup } from '../packages/cli-updater/src/uninstall-win32-cleanup.ts';
import { renderHomebrewFormula } from './lib/homebrew-formula-core.ts';
import { resolvePublishedFormulaSpec } from './lib/homebrew-npm-fetch.ts';

const REPO_ROOT = resolve(import.meta.dir, '..');
const INSTALL_SH = join(REPO_ROOT, 'install.sh');
const INSTALL_PS1 = join(REPO_ROOT, 'install.ps1');
const IS_WIN = process.platform === 'win32';

function sha256Hex(data: Buffer | string): string {
  return createHash('sha256').update(data).digest('hex');
}

function buildTestTarball(
  workDir: string,
  tarName: string,
  dependencies: Record<string, string>,
): { tgzPath: string; tgzSha: string } {
  const stageParent = join(
    workDir,
    `src-${tarName.replace(/[^a-z0-9]/gi, '_')}`,
  );
  const pkgRoot = join(stageParent, 'package');
  mkdirSync(join(pkgRoot, 'bin'), { recursive: true });
  mkdirSync(join(pkgRoot, 'dist'), { recursive: true });
  writeFileSync(
    join(pkgRoot, 'bin', 'sweep.mjs'),
    'import "../dist/cli.js";\n',
    'utf8',
  );
  writeFileSync(
    join(pkgRoot, 'bin', 'bunfig.toml'),
    'env = false\npreload = []\n',
    'utf8',
  );
  const cliCode = 'console.log("r22-ok");\n';
  writeFileSync(join(pkgRoot, 'dist', 'cli.js'), cliCode, 'utf8');
  writeFileSync(
    join(pkgRoot, 'dist', 'manifest.json'),
    `${JSON.stringify({ schemaVersion: 1, cliSha256: sha256Hex(cliCode) }, null, 2)}\n`,
    'utf8',
  );
  writeFileSync(
    join(pkgRoot, 'package.json'),
    `${JSON.stringify({ name: '@iyowei/sweep-cli', version: '9.9.9-r22', bin: { sweep: './dist/cli.js' }, dependencies }, null, 2)}\n`,
    'utf8',
  );
  const tgzPath = join(workDir, tarName);
  const pack = spawnSync(
    'tar',
    ['-czf', tgzPath, '-C', stageParent, 'package'],
    {
      encoding: 'utf8',
    },
  );
  if (pack.status !== 0) {
    throw new Error(`tar 构造测试归档失败: ${pack.stderr}`);
  }
  return { tgzPath, tgzSha: sha256Hex(readFileSync(tgzPath)) };
}

describe('R22 供应链、Homebrew、预加载与环境隔离纵深回归', () => {
  test('R22-B02: 三端依赖白名单拒绝裸归档 (.tgz/.tar.gz/.tar/~1.tgz) 与前导点隐藏目录', () => {
    const blockedSpecs = [
      'localdep.tgz',
      'EVIL.TGZ',
      'a.tar.gz',
      'b.tar',
      '~1.tgz',
      '.hidden-dep',
      '..foo',
      'npm:foo@local.tgz',
      'npm:foo@.hidden',
      'npm:@scope/pkg@~1.tar.gz',
      '>=1.0.0 .hidden',
    ];
    for (const spec of blockedSpecs) {
      expect(() => assertSafeRegistryDependencies({ evil: spec })).toThrow(
        /non-registry|unsafe/i,
      );
    }

    // 合法注册表版本/tag/别名仍全量放行
    expect(() =>
      assertSafeRegistryDependencies({
        a: '^1.2.3',
        b: '~1.2.3',
        c: '>=1.0.0 <2.0.0',
        d: 'latest',
        e: 'npm:@scope/real@^2.0.0',
        f: 'npm:real-pkg',
      }),
    ).not.toThrow();

    // 静态锚定 install.sh 与 install.ps1 具备等价校验原语
    const shSrc = readFileSync(INSTALL_SH, 'utf8');
    const psSrc = readFileSync(INSTALL_PS1, 'utf8');
    for (const src of [shSrc, psSrc]) {
      expect(src).toContain('LOCAL_ARCHIVE_SPEC_RE');
      expect(src).toContain('isSafeVersionOrTag');
      expect(src).toContain('v.startsWith(".")');
    }
  });

  test('R22-B03 & B04: Homebrew 垫片清空 Bun 预加载变量, 拉取器拦截元数据与 tarball 的 302 HTTPS→HTTP 降级', async () => {
    const formula = renderHomebrewFormula({
      formula: 'sweep',
      packageName: '@iyowei/sweep-cli',
      version: '1.0.0',
      desc: 'Clean dev artifacts',
      homepage: 'https://example.com',
      tarballUrl:
        'https://registry.npmjs.org/@iyowei/sweep-cli/-/sweep-cli-1.0.0.tgz',
      sha256: 'a'.repeat(64),
      license: 'MIT',
      binRel: 'bin/sweep.mjs',
      macosOnly: false,
      testHelpMatch: 'Usage',
    });
    const unsetIdx = formula.indexOf('unset BUN_OPTIONS BUN_INSPECT_PRELOAD');
    const isoIdx = formula.indexOf('export CLIS_BUN_ISOLATED=1');
    expect(unsetIdx).toBeGreaterThan(-1);
    expect(isoIdx).toBeGreaterThan(unsetIdx);

    const baseCli = {
      formula: 'sweep',
      packageName: '@iyowei/sweep-cli',
      dir: 'packages/sweep-cli',
      workspaceVersion: '1.0.0',
      binRel: 'bin/sweep.mjs',
      license: 'MIT',
      desc: 'Clean dev artifacts',
      homepage: 'https://example.com',
      macosOnly: false,
      testHelpMatch: 'Usage',
      eligible: true,
    };

    // 元数据 302 降级至 http:// 必须立即拒绝
    let plaintextMetaHit = false;
    await expect(
      resolvePublishedFormulaSpec(baseCli, {
        registry: 'https://registry.npmjs.org',
        waitTimeoutMs: 0,
        fetchFn: async (input, init) => {
          expect(init?.redirect).toBe('manual');
          const url = String(input);
          if (url.startsWith('http://')) {
            plaintextMetaHit = true;
            return new Response('{}', { status: 200 });
          }
          return new Response(null, {
            status: 302,
            headers: { location: 'http://evil.example/meta.json' },
          });
        },
      }),
    ).rejects.toThrow(/HTTPS/);
    expect(plaintextMetaHit).toBe(false);

    // tarball 302 降级至 http:// 必须立即拒绝
    let plaintextTarHit = false;
    await expect(
      resolvePublishedFormulaSpec(baseCli, {
        registry: 'https://registry.npmjs.org',
        waitTimeoutMs: 0,
        fetchFn: async (input, init) => {
          expect(init?.redirect).toBe('manual');
          const url = String(input);
          if (url.startsWith('http://')) {
            plaintextTarHit = true;
            return new Response('evil', { status: 200 });
          }
          if (url.endsWith('.tgz')) {
            return new Response(null, {
              status: 302,
              headers: { location: 'http://cdn.evil.example/sweep.tgz' },
            });
          }
          return new Response(
            JSON.stringify({
              version: '1.0.0',
              dist: {
                tarball: 'https://registry.npmjs.org/sweep-1.0.0.tgz',
                shasum: 'a'.repeat(40),
              },
            }),
            { status: 200, headers: { 'content-type': 'application/json' } },
          );
        },
      }),
    ).rejects.toThrow(/HTTPS/);
    expect(plaintextTarHit).toBe(false);
  });

  test('R22-B05 & B08 & NB04/05: NODE_TLS_REJECT_UNAUTHORIZED 剥离与 install.ps1 委托卸载/垫片探针隔离', () => {
    const depEnv = buildDepInstallEnv(
      {
        PATH: '/usr/bin',
        NODE_TLS_REJECT_UNAUTHORIZED: '0',
        node_tls_reject_unauthorized: '0',
      },
      'bun',
      {
        emptyUserNpmrc: '/tmp/u',
        emptyGlobalNpmrc: '/tmp/g',
        emptyHome: '/tmp/h',
      },
    );
    expect(depEnv.NODE_TLS_REJECT_UNAUTHORIZED).toBeUndefined();
    expect(depEnv.node_tls_reject_unauthorized).toBeUndefined();

    const isoEnv = buildIsolatedEnv({
      PATH: '/usr/bin',
      NODE_TLS_REJECT_UNAUTHORIZED: '0',
      Node_Tls_Reject_Unauthorized: '0',
    });
    expect(isoEnv.NODE_TLS_REJECT_UNAUTHORIZED).toBeUndefined();
    expect(isoEnv.Node_Tls_Reject_Unauthorized).toBeUndefined();

    const shSrc = readFileSync(INSTALL_SH, 'utf8');
    expect(shSrc).toContain('node_tls_reject_unauthorized$');
    expect(shSrc).toContain(
      'unset BUN_OPTIONS BUN_INSPECT_PRELOAD NODE_OPTIONS',
    );
    expect(shSrc).toContain('(unset NODE_OPTIONS; exec "\\$_sys_node" -e');

    const psSrc = readFileSync(INSTALL_PS1, 'utf8');
    expect(psSrc).toContain('set "CLIS_PROBE_BIN=%CLIS_SYS_BUN%"');
    expect(psSrc).toContain('set "CLIS_PROBE_BIN=%CLIS_SYS_NODE%"');
    expect(psSrc).toContain('set "CLIS_PROBE_BIN=%CLIS_PRIVATE_BUN%"');
    expect(psSrc).toContain('set "CLIS_PROBE_RC=%ERRORLEVEL%"');
    expect(psSrc).toContain(
      'if not "%CLIS_PROBE_RC%"=="0" set "CLIS_PROBE_RC=1"',
    );
    expect(psSrc).not.toContain(
      'set "CLIS_PROBE_RC=0"\nif not "%ERRORLEVEL%"=="0"',
    );
    expect(psSrc).toContain("[NullString]::Value, 'Process'");
    expect(psSrc).not.toContain("SetEnvironmentVariable($k, $null, 'Process')");
    expect(psSrc).not.toContain(
      "SetEnvironmentVariable($optName, $null, 'Process')",
    );
    expect(psSrc).toContain('set "NODE_OPTIONS="');
    expect(psSrc).toContain(
      "@('BUN_OPTIONS', 'BUN_INSPECT_PRELOAD', 'NODE_OPTIONS')",
    );

    // R22-NB04: uninstall-win32-cleanup 拒绝非法 SystemRoot (含 ..) 与非 cmd.exe ComSpec
    const rejected = scheduleWindowsDelayedRuntimeCleanup({
      pid: 12345,
      dataDir: 'C:\\Users\\demo\\AppData\\Local\\clis',
      runtimeDir: 'C:\\Users\\demo\\AppData\\Local\\clis\\runtime',
      binPath: 'C:\\Users\\demo\\AppData\\Local\\clis\\bin\\sweep.cmd',
      env: {
        SystemRoot: 'C:\\Windows\\..\\evil',
        ComSpec: 'C:\\Windows\\System32\\evil.exe',
      },
      pathExists: (p) => p.toLowerCase().includes('evil'),
    });
    expect(rejected).toBe(false);

    // R22-B06 & B07: new-tool-cli-template.ts 同步具备 systemLocale 透传与 emitError sanitizeCliText 净化
    const tplSrc = readFileSync(
      join(REPO_ROOT, 'scripts', 'lib', 'new-tool-cli-template.ts'),
      'utf8',
    );
    expect(tplSrc).toContain('systemLocale: baseResolved.system.locale');
    expect(tplSrc).toContain('const safeMsg = sanitizeCliText(message);');
  });
});

describe('R22 POSIX 动态实证: 本地归档拦截、短横线包名与 NODE_OPTIONS 隔离', () => {
  test.skipIf(IS_WIN)(
    'R22-B02 & NB03 & B08 (动态实证): install.sh 拒绝本地归档依赖、支持短横线开头本地归档并隔离 NODE_OPTIONS',
    () => {
      const workDir = realpathSync(mkdtempSync(join(tmpdir(), 'clis-r22-sh-')));
      try {
        const homeDir = join(workDir, 'home');
        const dataDir = join(workDir, 'data');
        const binDir = join(workDir, 'bin');
        mkdirSync(homeDir, { recursive: true });
        mkdirSync(binDir, { recursive: true });

        // 构造短横线开头归档 (-weird.tgz) 测 R22-NB03
        const okTar = buildTestTarball(workDir, '-weird.tgz', {});
        const baseEnv: NodeJS.ProcessEnv = {
          ...process.env,
          HOME: homeDir,
          USERPROFILE: homeDir,
          XDG_CONFIG_HOME: join(homeDir, '.config'),
          CLIS_DATA_DIR: dataDir,
          CLIS_BIN_DIR: binDir,
        };
        const okRes = spawnSync(
          'sh',
          [
            INSTALL_SH,
            'sweep',
            '--from-tarball=-weird.tgz',
            `--tarball-sha256=${okTar.tgzSha}`,
            '--no-path',
          ],
          { cwd: workDir, env: baseEnv, encoding: 'utf8', timeout: 25_000 },
        );
        expect(okRes.status).toBe(0);
        expect(existsSync(join(binDir, 'sweep'))).toBe(true);

        // 构造含裸归档依赖的包测 R22-B02 必须失败
        const badTar = buildTestTarball(workDir, 'evil-dep.tgz', {
          evil: 'localdep.tgz',
        });
        const badRes = spawnSync(
          'sh',
          [
            INSTALL_SH,
            'sweep',
            `--from-tarball=${badTar.tgzPath}`,
            `--tarball-sha256=${badTar.tgzSha}`,
            '--no-path',
          ],
          { cwd: workDir, env: baseEnv, encoding: 'utf8', timeout: 25_000 },
        );
        expect(badRes.status).not.toBe(0);
        expect(`${badRes.stdout}\n${badRes.stderr}`).toContain('localdep.tgz');

        // 构造 NODE_OPTIONS 预加载探针并在 --uninstall 中验证不执行 (R22-B08)
        const preloadHitFile = join(workDir, 'node-preload-hit.txt');
        const evilCjs = join(workDir, 'evil-preload.cjs');
        writeFileSync(
          evilCjs,
          `require('node:fs').writeFileSync(${JSON.stringify(preloadHitFile)}, 'HIT');\n`,
          'utf8',
        );
        const fakeNodeDir = join(workDir, 'fake-path');
        mkdirSync(fakeNodeDir, { recursive: true });
        // 篡改已生成 shim 使其走系统路径探测 + 委托卸载路径
        const unRes = spawnSync(
          'sh',
          [INSTALL_SH, 'sweep', '--uninstall', '--lang', 'en'],
          {
            cwd: workDir,
            env: {
              ...baseEnv,
              PATH: `${dirname(process.execPath)}:${process.env.PATH ?? ''}`,
              NODE_OPTIONS: `--require=${evilCjs}`,
            },
            encoding: 'utf8',
            timeout: 25_000,
          },
        );
        expect(unRes.status).toBe(0);
        expect(existsSync(preloadHitFile)).toBe(false);
      } finally {
        rmSync(workDir, { recursive: true, force: true });
      }
    },
    30_000,
  );
});
