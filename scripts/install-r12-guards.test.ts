/**
 * 一键安装脚本第 12 轮安全防线回归测试 (R12-B07 / R12-B08 / R12-B10 / NB-3)。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  readFileSync,
  rmSync,
  symlinkSync,
  writeFileSync,
} from 'node:fs';
import { join, resolve } from 'node:path';

import {
  buildHermeticPosixBin,
  runAsync,
} from './lib/install-test-fixtures.ts';
import { makeTmpRoot } from './lib/tmp-root.ts';

const ROOT = resolve(import.meta.dir, '..');
const tempDirs: string[] = [];

function allocTmp(prefix: string): string {
  const d = makeTmpRoot(prefix);
  tempDirs.push(d);
  return d;
}

afterEach(() => {
  while (tempDirs.length > 0) {
    rmSync(tempDirs.pop()!, { recursive: true, force: true });
  }
}, 15_000);

describe('install.sh & install.ps1 安全不变量 (R12-B07/B08/B10 & NB-3)', () => {
  test('静态守门: 大小写无关 HTTPS 降级校验、顶层垫片覆盖 CLIS_ENTRY_ARGV1 与 PS $appFailed 非零退出', () => {
    const shText = readFileSync(join(ROOT, 'install.sh'), 'utf8');
    expect(shText).toContain('_reg_low=');
    expect(shText).toContain('_tar_low=');
    expect(shText).toContain('export CLIS_ENTRY_ARGV1="\\$0"');
    expect(shText).toContain('_require_digest=1');
    expect(shText).toContain('uninstall --yes --lang en');

    const ps1Text = readFileSync(join(ROOT, 'install.ps1'), 'utf8');
    expect(ps1Text).toContain('set "CLIS_ENTRY_ARGV1=%~f0"');
    expect(ps1Text).toContain('if ($appFailed)');
    expect(ps1Text).toContain(
      '^https://github\\.com/oven-sh/bun/releases/tag/(bun-v[A-Za-z0-9._-]+)$',
    );
    expect(ps1Text).toContain('(?:^|[\\\\/])\\.\\.?(?:[\\\\/]|$)');
    expect(ps1Text).toContain("@('uninstall', '--yes', '--lang', 'en')");
    expect(ps1Text).toContain('& $BinPath @unArgs');
    expect(ps1Text).toContain('CLIS_EXTRACT_REQUIRE_DIGEST');
    expect(ps1Text).toContain('GetUnresolvedProviderPathFromPSPath');
    expect(ps1Text).toContain("Test-Path -Path 'Env:USERPROFILE'");
    expect(shText).toContain('*\\\\*) die');

    // R16-B01: Detect-ExistingRuntime 与 Install-PrivateBun 返回值函数内绝不可含 Write-Output (防污染返回管线成 Object[])
    const detectBody = ps1Text.slice(
      ps1Text.indexOf('function Detect-ExistingRuntime'),
      ps1Text.indexOf('function Select-BunWindowsZip'),
    );
    expect(detectBody).not.toContain('Write-Output');
    const privBunBody = ps1Text.slice(
      ps1Text.indexOf('function Install-PrivateBun'),
      ps1Text.indexOf('function Write-Utf8NoBom'),
    );
    expect(privBunBody).not.toContain('Write-Output');
  });
});

describe('install.ps1 第 16 轮管线与摘要校验回归 (R16-B01 / R16-B02)', () => {
  test('R16-B02 实测: install.ps1 内嵌 extract.cjs 在 CLIS_EXTRACT_REQUIRE_DIGEST=1 下拒绝纯空白 integrity/shasum', async () => {
    const ps1Text = readFileSync(join(ROOT, 'install.ps1'), 'utf8');
    const m =
      /function Write-ExtractScript[\s\S]*?\$js = @'\r?\n([\s\S]*?)\r?\n'@/.exec(
        ps1Text,
      );
    expect(m).not.toBeNull();
    const root = allocTmp('clis-r16-ps1-extract-');
    const extractPath = join(root, 'extract.cjs');
    const dummyTgz = join(root, 'dummy.tgz');
    writeFileSync(extractPath, m![1]!, 'utf8');
    writeFileSync(dummyTgz, 'not-a-valid-tgz');

    const res = await runAsync(
      process.execPath,
      [
        extractPath,
        dummyTgz,
        join(root, 'out'),
        '@iyowei/sweep-cli',
        'sweep.mjs',
        'dist/cli.js',
      ],
      {
        timeoutMs: 15_000,
        env: {
          ...process.env,
          CLIS_EXTRACT_REQUIRE_DIGEST: '1',
          CLIS_EXTRACT_INTEGRITY: '   \t ',
          CLIS_EXTRACT_SHASUM: ' ',
        },
      },
    );
    expect(res.status).toBe(3);
    expect(res.stderr).toContain('Missing required registry integrity digest');
  }, 25_000);

  if (process.platform === 'win32') {
    test('Windows 实测: R16-B01 Detect-ExistingRuntime 仅返回单一 Hashtable (零 Write-Output 管线污染)', async () => {
      const ps1Path = join(ROOT, 'install.ps1');
      const probe = [
        `$src = Get-Content -LiteralPath '${ps1Path.replaceAll("'", "''")}' -Raw`,
        "$start = $src.IndexOf('function Get-AbsPathDirs')",
        "$end = $src.IndexOf('function Select-BunWindowsZip')",
        '$defs = $src.Substring($start, $end - $start)',
        'Invoke-Expression $defs',
        "$rt = Detect-ExistingRuntime -RuntimeDir 'C:\\__nonexistent_clis_rt__' -ExplicitBunUrl ''",
        'if (-not ($rt -is [hashtable])) { [Console]::Error.WriteLine("BAD_TYPE:" + $rt.GetType().FullName); exit 2 }',
        'if (-not $rt.ContainsKey("ActiveRuntime")) { [Console]::Error.WriteLine("NO_KEY"); exit 3 }',
        '[Console]::Out.WriteLine("OK_HASHTABLE:" + $rt.ActiveKind)',
      ].join('; ');
      const res = await runAsync(
        'powershell.exe',
        ['-NoProfile', '-NonInteractive', '-Command', probe],
        { env: process.env, timeoutMs: 30_000 },
      );
      expect(res.status, res.stderr).toBe(0);
      expect(res.stdout).toContain('OK_HASHTABLE:');
    }, 35_000);
  }

  if (process.platform !== 'win32') {
    test('POSIX 实测: install.sh --uninstall 拒绝外部悬空软链 HOME 与含 .. 的 HOME 删除宿主目录', async () => {
      const root = allocTmp('clis-r12-un-');
      const extDir = join(root, 'ext');
      const victimDir = join(root, 'victim');
      const victimApp = join(victimDir, 'apps', 'sweep');
      mkdirSync(extDir, { recursive: true });
      mkdirSync(victimApp, { recursive: true });
      const canary = join(victimApp, 'KEEP.txt');
      writeFileSync(canary, 'KEEP');
      const danglingHome = join(extDir, 'ghost-home-link');
      symlinkSync('../victim/ghost-user', danglingHome);

      const binPath = buildHermeticPosixBin(root, { includeRealBun: true });
      const baseEnv = {
        PATH: binPath,
        CLIS_INSTALL_HOME: victimDir,
        CLIS_BIN_DIR: join(root, 'bin'),
        CLIS_NON_INTERACTIVE: '1',
      };

      const unDangling = await runAsync(
        'sh',
        [join(ROOT, 'install.sh'), '--tool', 'sweep', '--uninstall'],
        { timeoutMs: 15_000, env: { ...baseEnv, HOME: danglingHome } },
      );
      expect(unDangling.status).not.toBe(0);
      expect(existsSync(canary)).toBe(true);

      const unDotDot = await runAsync(
        'sh',
        [join(ROOT, 'install.sh'), '--tool', 'sweep', '--uninstall'],
        {
          timeoutMs: 15_000,
          env: { ...baseEnv, HOME: `${root}/nonexistent/../victim` },
        },
      );
      expect(unDotDot.status).not.toBe(0);
      expect(existsSync(canary)).toBe(true);

      // R15-B06: 安装路径必须实施与卸载对等的安全校验 (拒 $HOME、nonexistent/..、软链目录)
      const safeHome = join(root, 'safe-home');
      mkdirSync(safeHome, { recursive: true });
      const fakeTgz = join(root, 'dummy.tgz');
      writeFileSync(fakeTgz, 'not-a-tarball');
      const symData = join(root, 'sym-data');
      symlinkSync(victimDir, symData);
      for (const badInstallHome of [
        safeHome,
        `${root}/ghost-r15/../data-r15`,
        `${root}/bad\\slash`,
        symData,
      ]) {
        const res = await runAsync(
          'sh',
          [
            join(ROOT, 'install.sh'),
            '--tool',
            'sweep',
            '--from-tarball',
            fakeTgz,
            '--no-path',
          ],
          {
            timeoutMs: 15_000,
            env: {
              ...baseEnv,
              HOME: safeHome,
              CLIS_INSTALL_HOME: badInstallHome,
              CLIS_BIN_DIR: join(root, 'bin-r15'),
            },
          },
        );
        expect(res.status, badInstallHome).not.toBe(0);
      }
      expect(existsSync(join(root, 'ghost-r15'))).toBe(false);

      // R15-B07: 注册表元数据 version 含换行符必须被 run_metadata_inspector_js 拒绝 (防跳过外层摘要)
      const server = Bun.serve({
        port: 0,
        fetch() {
          return new Response(
            JSON.stringify({
              version: '1.0.0\nhttp://127.0.0.1/evil.tgz\n\n',
              dist: {
                tarball: 'http://127.0.0.1/good.tgz',
                integrity: 'sha512-AAAA',
                shasum: 'a'.repeat(40),
              },
            }),
            { headers: { 'content-type': 'application/json' } },
          );
        },
      });
      try {
        const smuggle = await runAsync(
          'sh',
          [
            join(ROOT, 'install.sh'),
            '--tool',
            'sweep',
            '--registry',
            `http://127.0.0.1:${String(server.port)}`,
            '--no-path',
          ],
          {
            timeoutMs: 15_000,
            env: {
              ...baseEnv,
              HOME: safeHome,
              CLIS_INSTALL_HOME: join(root, 'smuggle-data'),
              CLIS_BIN_DIR: join(root, 'smuggle-bin'),
            },
          },
        );
        expect(smuggle.status).not.toBe(0);
      } finally {
        await server.stop(true);
      }
    }, 30_000);
  }
});

describe('install.sh & install.ps1 第 17 轮安全与混合布局回归 (R17-B01/B02/B03/NB08)', () => {
  test('静态守门与 extract.cjs 严格十六进制字符集校验', async () => {
    const ps1Text = readFileSync(join(ROOT, 'install.ps1'), 'utf8');
    expect(ps1Text).toContain('function Invoke-SafeNativeCapture');
    expect(ps1Text).toContain('Get-ChildItem -LiteralPath $unpackDir');
    expect(ps1Text).toContain("prov.Name -ne 'FileSystem'");
    expect(ps1Text).toContain('[.\\s]+$');
    expect(ps1Text).toContain('/^[0-9a-fA-F]{40}$/');

    const m =
      /function Write-ExtractScript[\s\S]*?\$js = @'\r?\n([\s\S]*?)\r?\n'@/.exec(
        ps1Text,
      );
    expect(m).not.toBeNull();
    const root = allocTmp('clis-r17-extract-');
    const extractPath = join(root, 'extract.cjs');
    const dummyTgz = join(root, 'dummy.tgz');
    writeFileSync(extractPath, m![1]!, 'utf8');
    writeFileSync(dummyTgz, 'payload-bytes');

    const badHex = await runAsync(
      process.execPath,
      [
        extractPath,
        dummyTgz,
        join(root, 'out'),
        '@iyowei/sweep-cli',
        'sweep.mjs',
        'dist/cli.js',
      ],
      {
        timeoutMs: 15_000,
        env: {
          ...process.env,
          CLIS_EXTRACT_REQUIRE_DIGEST: '1',
          CLIS_EXTRACT_SHASUM: `${'a'.repeat(40)}zzzz`,
        },
      },
    );
    expect(badHex.status).toBe(3);
  }, 25_000);

  if (process.platform !== 'win32') {
    test('POSIX 实测: R17-B03 混合嵌套+旧平铺回退卸载保留 runtime 且非法 HOME 在委托前 fail-closed', async () => {
      const root = allocTmp('clis-r17-mix-');
      const home = join(root, 'home');
      const dataDir = join(root, 'data');
      const binDir = join(root, 'bin');
      mkdirSync(home, { recursive: true });
      mkdirSync(join(dataDir, 'apps', 'wake'), { recursive: true });
      mkdirSync(join(dataDir, 'sweep'), { recursive: true });
      mkdirSync(join(dataDir, 'runtime'), { recursive: true });
      mkdirSync(binDir, { recursive: true });
      writeFileSync(join(dataDir, 'sweep', 'marker.txt'), 'legacy-sweep');
      writeFileSync(join(dataDir, 'runtime', 'bun'), 'private-bun');
      writeFileSync(join(binDir, 'wake'), '#!/bin/sh\nexit 1\n');
      const binPath = buildHermeticPosixBin(root, { includeRealBun: true });

      // 1. 非法 HOME (换行/反斜杠/双斜杠/尾空格) 必须在 install.sh 侧 fail-closed 拦截, 绝不进入回退删盘
      for (const badHome of [
        `${home}\nextra`,
        `${home}\\sub`,
        `${home}//sub`,
        `${home} `,
      ]) {
        const res = await runAsync(
          'sh',
          [join(ROOT, 'install.sh'), 'wake', '--uninstall'],
          {
            timeoutMs: 15_000,
            env: {
              PATH: binPath,
              HOME: badHome,
              CLIS_INSTALL_HOME: dataDir,
              CLIS_BIN_DIR: binDir,
              CLIS_NON_INTERACTIVE: '1',
            },
          },
        );
        expect(res.status, badHome).not.toBe(0);
      }
      expect(existsSync(join(dataDir, 'apps', 'wake'))).toBe(true);
      expect(existsSync(join(dataDir, 'runtime', 'bun'))).toBe(true);

      // 2. 合法 HOME 下回退卸载嵌套 wake, 必须检测到根下旧平铺 sweep 并完整保留共享 runtime/bun
      const okUn = await runAsync(
        'sh',
        [join(ROOT, 'install.sh'), 'wake', '--uninstall'],
        {
          timeoutMs: 15_000,
          env: {
            PATH: binPath,
            HOME: home,
            CLIS_INSTALL_HOME: dataDir,
            CLIS_BIN_DIR: binDir,
            CLIS_NON_INTERACTIVE: '1',
          },
        },
      );
      expect(okUn.status, okUn.stderr).toBe(0);
      expect(existsSync(join(dataDir, 'apps', 'wake'))).toBe(false);
      expect(existsSync(join(dataDir, 'sweep', 'marker.txt'))).toBe(true);
      expect(existsSync(join(dataDir, 'runtime', 'bun'))).toBe(true);
    }, 30_000);
  }

  if (process.platform === 'win32') {
    test('Windows 实测: R17-B01/B02 Invoke-SafeNativeCapture 容忍 stderr 告警且拦截 NTFS 尾点/C:../HKCU', async () => {
      const ps1Path = join(ROOT, 'install.ps1');
      const probe = [
        "$ErrorActionPreference = 'Stop'",
        `$src = Get-Content -LiteralPath '${ps1Path.replaceAll("'", "''")}' -Raw`,
        "$start = $src.IndexOf('function Get-AbsPathDirs')",
        "$end = $src.IndexOf('function Select-BunWindowsZip')",
        'Invoke-Expression $src.Substring($start, $end - $start)',
        "$r = Invoke-SafeNativeCapture -ExePath 'cmd.exe' -Arguments @('/c', 'echo ok-out & echo warn-err 1>&2 & exit /b 0')",
        'if ($r.ExitCode -ne 0 -or $r.FirstLine.Trim() -ne "ok-out") { exit 2 }',
        '[Console]::Out.WriteLine("OK_SAFE_NATIVE")',
      ].join('; ');
      const cap = await runAsync(
        'powershell.exe',
        ['-NoProfile', '-NonInteractive', '-Command', probe],
        { env: process.env, timeoutMs: 30_000 },
      );
      expect(cap.status, cap.stderr).toBe(0);
      expect(cap.stdout).toContain('OK_SAFE_NATIVE');

      for (const badDir of [
        'C:\\Windows.\\',
        'C:..\\Windows',
        'HKCU:\\Software\\clis',
      ]) {
        const res = await runAsync(
          'powershell.exe',
          [
            '-NoProfile',
            '-NonInteractive',
            '-ExecutionPolicy',
            'Bypass',
            '-File',
            ps1Path,
            '-Tool',
            'sweep',
            '-Uninstall',
            '-DataDir',
            badDir,
          ],
          { env: process.env, timeoutMs: 30_000 },
        );
        expect(res.status, badDir).not.toBe(0);
      }
    }, 60_000);
  }
});
