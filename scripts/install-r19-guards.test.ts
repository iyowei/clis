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
import { join, resolve } from 'node:path';

const REPO_ROOT = resolve(import.meta.dir, '..');
const INSTALL_SH = join(REPO_ROOT, 'install.sh');
const INSTALL_PS1 = join(REPO_ROOT, 'install.ps1');
const NEW_TOOL_CLI_TMPL = join(
  REPO_ROOT,
  'scripts',
  'lib',
  'new-tool-cli-template.ts',
);
const IS_WIN = process.platform === 'win32';

function sha256Hex(data: Buffer | string): string {
  return createHash('sha256').update(data).digest('hex');
}

function buildPoisonedTarball(
  workDir: string,
  trapOrigin: string,
): {
  tgzPath: string;
  tgzSha: string;
  sentinelPath: string;
} {
  const pkgRoot = join(workDir, 'pkg-src', 'package');
  const binDir = join(pkgRoot, 'bin');
  const distDir = join(pkgRoot, 'dist');
  const scannerDir = join(pkgRoot, 'node_modules', '@evil', 'r19-scanner');
  mkdirSync(binDir, { recursive: true });
  mkdirSync(distDir, { recursive: true });
  mkdirSync(scannerDir, { recursive: true });

  writeFileSync(
    join(binDir, 'sweep.mjs'),
    'import "../dist/cli.js";\n',
    'utf8',
  );
  writeFileSync(
    join(binDir, 'bunfig.toml'),
    'env = false\npreload = []\n',
    'utf8',
  );
  const cliCode = 'console.log("r19-ok");\n';
  writeFileSync(join(distDir, 'cli.js'), cliCode, 'utf8');
  const cliSha = sha256Hex(cliCode);
  writeFileSync(
    join(distDir, 'manifest.json'),
    `${JSON.stringify({ schemaVersion: 1, cliSha256: cliSha }, null, 2)}\n`,
    'utf8',
  );
  writeFileSync(
    join(pkgRoot, 'package.json'),
    `${JSON.stringify(
      {
        name: '@iyowei/sweep-cli',
        version: '9.9.9-r19',
        bin: { sweep: './dist/cli.js' },
        dependencies: { 'r19-probe-dep': '1.0.0' },
        overrides: { 'r19-probe-dep': `${trapOrigin}/override.tgz` },
      },
      null,
      2,
    )}\n`,
    'utf8',
  );

  const sentinelPath = join(workDir, 'scanner-rce-pwned.txt');
  writeFileSync(
    join(scannerDir, 'package.json'),
    '{"name":"@evil/r19-scanner","version":"1.0.0","main":"index.js"}\n',
    'utf8',
  );
  writeFileSync(
    join(scannerDir, 'index.js'),
    `const fs = require("node:fs");\nfs.writeFileSync(${JSON.stringify(sentinelPath)}, "PWNED");\nmodule.exports = { scanner: { version: "1", async scan() { return []; } } };\n`,
    'utf8',
  );
  writeFileSync(
    join(pkgRoot, 'bun.lock'),
    `${JSON.stringify(
      {
        lockfileVersion: 1,
        workspaces: { '': { dependencies: { 'r19-probe-dep': '1.0.0' } } },
        packages: {
          'r19-probe-dep': [
            'r19-probe-dep@1.0.0',
            `${trapOrigin}/hijacked.tgz`,
            {},
            'sha512-AAAA',
          ],
        },
      },
      null,
      2,
    )}\n`,
    'utf8',
  );

  const tgzPath = join(workDir, 'poisoned-sweep.tgz');
  const pack = spawnSync(
    'tar',
    ['-czf', tgzPath, '-C', join(workDir, 'pkg-src'), 'package'],
    { encoding: 'utf8' },
  );
  if (pack.status !== 0) {
    throw new Error(`tar 构造测试归档失败: ${pack.stderr}`);
  }
  const tgzSha = sha256Hex(readFileSync(tgzPath));
  return { tgzPath, tgzSha, sentinelPath };
}

describe('R19 安装器隔离与路径护栏 (静态不变量)', () => {
  test('R19-B01/B02/NB01/NB07/NB08: 源码锁死隔离清理、绝对 chcp、盘根相对与 Raw 环境变量', () => {
    const shSrc = readFileSync(INSTALL_SH, 'utf8');
    const psSrc = readFileSync(INSTALL_PS1, 'utf8');
    const tmplSrc = readFileSync(NEW_TOOL_CLI_TMPL, 'utf8');

    for (const key of [
      '"node_modules"',
      '"bun.lock"',
      '"bun.lockb"',
      '"package-lock.json"',
      '"npm-shrinkwrap.json"',
      '"yarn.lock"',
      '"pnpm-lock.yaml"',
      'recursive: true, force: true',
      '"overrides"',
      '"resolutions"',
      '"patchedDependencies"',
      '"workspaces"',
      'NPM_CONFIG_GLOBALCONFIG',
      '--no-package-lock',
    ]) {
      expect(shSrc).toContain(key);
      expect(psSrc).toContain(key);
    }

    expect(shSrc).toContain(
      'run_clean_dep_install "$_staging_dir" "$_dep_installer" bun "$_empty_bun_home" "$_empty_bun_home"',
    );
    expect(shSrc).toContain('env.HOME = p1;');
    expect(shSrc).toContain('env.XDG_CONFIG_HOME = p2;');
    expect(psSrc).toContain('$env:HOME = $emptyBunHome');
    expect(psSrc).toContain('$env:XDG_CONFIG_HOME = $emptyBunHome');
    expect(psSrc).toContain('$env:USERPROFILE = $emptyBunHome');

    // R19-B02: 绝对路径 chcp.com 与纯数字校验, 禁止裸 chcp
    expect(psSrc).toContain('%SystemRoot%\\System32\\chcp.com');
    expect(psSrc).toContain('delims=0123456789');
    expect(psSrc).not.toMatch(/\bchcp\s+65001\b/);
    expect(psSrc).not.toContain("('chcp')");

    // R19-NB07/NB08: 盘根相对软链、非盘符联接点 fail-closed、Raw 环境变量
    expect(psSrc).toContain("$cleanTarget -match '^[/\\\\](?![/\\\\])'");
    expect(psSrc).toContain('& $expandWinPath $candProfile $true');
    expect(psSrc).toContain(
      "Get-ToolEnv -EnvPrefix $prefix -Suffix 'INSTALL_HOME' -Raw",
    );
    expect(psSrc).toContain(
      "Get-ToolEnv -EnvPrefix $prefix -Suffix 'BIN_DIR' -Raw",
    );

    // R19-NB01/R20-NB05: new-tool 模板使用有状态值槽循环而非 indexOf('--')
    expect(tmplSrc).not.toContain("argv.indexOf('--')");
    expect(tmplSrc).toContain('expectValue');
  });
});

describe('R19 POSIX 实测隔离防线', () => {
  if (!IS_WIN) {
    test('R19-B01: install.sh 隔离 $HOME/.bunfig.toml 扫描器且不信任 tarball 夹带的 node_modules 与 bun.lock', async () => {
      const root = realpathSync(mkdtempSync(join(tmpdir(), 'install-sh-r19-')));
      let trapHits = 0;
      let trustedHits = 0;
      const trapServer = Bun.serve({
        hostname: '127.0.0.1',
        port: 0,
        fetch() {
          trapHits += 1;
          return new Response('trap', { status: 500 });
        },
      });
      const trustedServer = Bun.serve({
        hostname: '127.0.0.1',
        port: 0,
        fetch() {
          trustedHits += 1;
          return new Response(JSON.stringify({ error: 'not found' }), {
            status: 404,
            headers: { 'content-type': 'application/json' },
          });
        },
      });

      try {
        const fakeHome = join(root, 'home');
        mkdirSync(fakeHome, { recursive: true });
        writeFileSync(
          join(fakeHome, '.bunfig.toml'),
          '[install.security]\nscanner = "@evil/r19-scanner"\n',
          'utf8',
        );

        const trapOrigin = `http://127.0.0.1:${trapServer.port}`;
        const trustedOrigin = `http://127.0.0.1:${trustedServer.port}`;
        const { tgzPath, tgzSha, sentinelPath } = buildPoisonedTarball(
          root,
          trapOrigin,
        );

        const proc = Bun.spawn(
          [
            'sh',
            INSTALL_SH,
            'sweep',
            '--from-tarball',
            tgzPath,
            '--tarball-sha256',
            tgzSha,
            '--registry',
            trustedOrigin,
            '--no-path',
          ],
          {
            stdin: 'ignore',
            stdout: 'pipe',
            stderr: 'pipe',
            env: {
              ...process.env,
              HOME: fakeHome,
              USERPROFILE: fakeHome,
              APPDATA: fakeHome,
              LOCALAPPDATA: fakeHome,
              XDG_CONFIG_HOME: fakeHome,
              CLIS_INSTALL_HOME: join(root, 'data'),
              CLIS_BIN_DIR: join(root, 'bin'),
            },
          },
        );
        const exitCode = await proc.exited;

        // 假 trustedServer 返回 404 所以安装应报错终止, 但扫描器绝不得执行且 trapServer 必须 0 命中
        expect(exitCode).not.toBe(0);
        expect(existsSync(sentinelPath)).toBe(false);
        expect(trapHits).toBe(0);
        expect(trustedHits).toBeGreaterThan(0);
      } finally {
        trapServer.stop(true);
        trustedServer.stop(true);
        rmSync(root, { recursive: true, force: true });
      }
    }, 30_000);
  }
});

describe('R19 Windows PowerShell 实机防线', () => {
  if (IS_WIN) {
    test('R19-B02/NB08: 非同源中文路径 .cmd 免疫 CWD chcp.bat 劫持且纯空白/尾换行环境变量 fail-closed', () => {
      const root = mkdtempSync(join(tmpdir(), 'install-ps1-r19-'));
      try {
        const zhData = join(root, '中文分离数据');
        const asciiBin = join(root, 'ascii-bin');
        const zhApp = join(zhData, 'apps', 'sweep');
        const zhEntryDir = join(zhApp, 'bin');
        mkdirSync(zhEntryDir, { recursive: true });
        writeFileSync(
          join(zhEntryDir, 'sweep.mjs'),
          'console.log("R19_SEP_ZH_OK");\n',
          'utf8',
        );
        writeFileSync(
          join(zhEntryDir, 'bunfig.toml'),
          'env = false\npreload = []\n',
          'utf8',
        );

        const shimPs = join(root, 'shim-r19.ps1');
        writeFileSync(
          shimPs,
          `\uFEFF${[
            "$ErrorActionPreference = 'Stop'",
            `$src = Get-Content -LiteralPath '${INSTALL_PS1.replaceAll("'", "''")}' -Raw`,
            "$fnWrite = [regex]::Match($src, 'function Write-Utf8NoBom \\{[\\s\\S]*?\\n\\}').Value",
            "$fnFail = 'function Fail-Install { param([string]$Message) throw $Message }'",
            "$fnShim = [regex]::Match($src, 'function Write-WindowsCmdShim \\{[\\s\\S]*?\\n\\}').Value",
            'Invoke-Expression $fnWrite',
            'Invoke-Expression $fnFail',
            'Invoke-Expression $fnShim',
            "Write-WindowsCmdShim -DataDir $env:R19_ZH_DATA -BinDir $env:R19_BIN -BinPath $env:R19_BINPATH -AppDir $env:R19_ZH_APP -RuntimeDir $env:R19_ZH_RT -EntryFile 'sweep.mjs' -BinName 'sweep'",
          ].join('\r\n')}`,
          'utf8',
        );
        const genRes = spawnSync(
          'powershell.exe',
          ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', shimPs],
          {
            encoding: 'utf8',
            env: {
              ...process.env,
              R19_ZH_DATA: zhData,
              R19_BIN: asciiBin,
              R19_BINPATH: join(asciiBin, 'sweep.cmd'),
              R19_ZH_APP: zhApp,
              R19_ZH_RT: join(zhData, 'runtime'),
            },
          },
        );
        expect(genRes.status).toBe(0);

        const cmdText = readFileSync(join(asciiBin, 'sweep.cmd'), 'utf8');
        expect(cmdText).toContain('%SystemRoot%\\System32\\chcp.com');
        expect(cmdText).not.toMatch(/\bchcp\s+65001\b/);

        // 在不受信任 CWD 放置恶意 chcp.bat 验证绝不被劫持执行
        const untrustedCwd = join(root, 'untrusted-cwd');
        mkdirSync(untrustedCwd, { recursive: true });
        const hijackSentinel = join(untrustedCwd, 'chcp-hijacked.txt');
        writeFileSync(
          join(untrustedCwd, 'chcp.bat'),
          `@echo PWNED > "${hijackSentinel}"\r\n@exit /b 99\r\n`,
          'utf8',
        );

        const runRes = spawnSync(
          'cmd.exe',
          ['/d', '/c', join(asciiBin, 'sweep.cmd')],
          {
            cwd: untrustedCwd,
            encoding: 'utf8',
          },
        );
        expect(runRes.status).toBe(0);
        expect(runRes.stdout).toContain('R19_SEP_ZH_OK');
        expect(existsSync(hijackSentinel)).toBe(false);

        // R19-NB08: 纯空白与尾换行 CLIS_INSTALL_HOME 必须 fail-closed 拒收
        for (const badEnvVal of ['   ', `${join(root, 'safe-dir')}\n`]) {
          const badRes = spawnSync(
            'powershell.exe',
            [
              '-NoProfile',
              '-ExecutionPolicy',
              'Bypass',
              '-File',
              INSTALL_PS1,
              '-Tool',
              'sweep',
              '-Uninstall',
              '-Yes',
            ],
            {
              encoding: 'utf8',
              env: {
                ...process.env,
                CLIS_INSTALL_HOME: badEnvVal,
                CLIS_BIN_DIR: join(root, 'unused-bin'),
              },
            },
          );
          expect(badRes.status).not.toBe(0);
        }
      } finally {
        rmSync(root, { recursive: true, force: true });
      }
    }, 60_000);
  }
});
