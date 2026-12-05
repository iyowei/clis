import { describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  chmodSync,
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

import { assertSafeRemoteDir } from './lib/ci-remote-safety.ts';

const REPO_ROOT = resolve(import.meta.dir, '..');
const INSTALL_SH = join(REPO_ROOT, 'install.sh');
const INSTALL_PS1 = join(REPO_ROOT, 'install.ps1');
const IS_WIN = process.platform === 'win32';

describe('R18 安装器与跨端安全护栏', () => {
  test('R18-B02/B04/B06/B07/NB01/NB03/NB04/NB06: 静态不变量与 ci-remote 8.3 扩展名短名拦截', () => {
    const shSrc = readFileSync(INSTALL_SH, 'utf8');
    const psSrc = readFileSync(INSTALL_PS1, 'utf8');

    // R18-B02/R19-B01: 清除 staging 根级配置/node_modules/锁文件并隔离依赖安装
    for (const token of [
      '"bunfig.toml"',
      '".bunfig.toml"',
      '".npmrc"',
      '".env"',
      '"node_modules"',
      '"bun.lock"',
      '"package-lock.json"',
    ]) {
      expect(shSrc).toContain(token);
      expect(psSrc).toContain(token);
    }
    expect(shSrc).toContain('"--config=$_clean_dep_bunfig" --no-env-file');
    expect(shSrc).toContain('"--userconfig=$_empty_user_npmrc"');
    expect(psSrc).toContain('"--config=$cleanBunfig", \'--no-env-file\'');
    expect(psSrc).toContain('"--userconfig=$emptyUserNpmrc"');

    // R18-B04: 带扩展名 8.3 短名守卫与 ci-remote-safety 对齐
    expect(psSrc).toContain('~\\d+(?:\\.[^/]+)?(?:/|$)');
    expect(psSrc).toContain('~\\d+(?:\\.[^/\\\\]+)?$');
    expect(() => assertSafeRemoteDir('C:\\PROGRA~1.EXT', 'windows')).toThrow();
    expect(() =>
      assertSafeRemoteDir('C:\\ALICES~1.SMI\\work', 'windows'),
    ).toThrow();

    // R18-B06/R19-B02: 默认同源 .cmd 使用纯 ASCII %~dp0 相对路径; 非同源路径锁定绝对 System32\chcp.com
    expect(psSrc).toContain('%~dp0..\\apps\\$toolKey');
    expect(psSrc).toContain('%~dp0..\\runtime\\bun.exe');
    expect(psSrc).toContain('"%CLIS_CHCP%" 65001 >nul 2>nul');
    expect(psSrc).not.toContain('chcp 65001 >nul 2>nul');

    // R18-NB01/NB03/NB04/NB06: 设备前缀、LASTEXITCODE 重置、staging 清理、双语委托
    expect(psSrc).toContain('(?![?.][/\\\\])');
    expect(psSrc).toContain('$global:LASTEXITCODE = -1');
    expect(psSrc).toContain(
      "if ($script:IsEn) { @('uninstall', '--yes', '--lang', 'en') } else { @('uninstall', '--yes', '--lang', 'zh') }",
    );
    expect(shSrc).toContain('uninstall --yes --lang zh');
  });

  if (!IS_WIN) {
    test('R18-B07/NB05/NB06: install.sh 拒绝空参数值、尾随换行、C0 控制符并透传 --lang zh', () => {
      const root = realpathSync(mkdtempSync(join(tmpdir(), 'install-sh-r18-')));
      try {
        // R18-B07: 空 --tarball-sha256 立即拒收
        for (const args of [
          [
            'sweep',
            '--from-tarball',
            '/nonexistent.tgz',
            '--tarball-sha256',
            '',
          ],
          ['sweep', '--from-tarball', '/nonexistent.tgz', '--tarball-sha256='],
          ['sweep', '--tarball-sha256', '', '--uninstall'],
          ['sweep', '--version', '   ', '--uninstall'],
        ]) {
          const res = spawnSync('sh', [INSTALL_SH, ...args], {
            env: { ...process.env, HOME: root },
            encoding: 'utf8',
          });
          expect(res.status).not.toBe(0);
        }

        // R18-NB05: 尾随换行与 C0 控制符 (\x07 / \x1b) 立即拒收
        const resTrailNl = spawnSync(
          'sh',
          [INSTALL_SH, 'sweep', '--uninstall', '--yes'],
          {
            env: {
              ...process.env,
              HOME: root,
              CLIS_INSTALL_HOME: `${root}/safe-dir\n`,
            },
            encoding: 'utf8',
          },
        );
        expect(resTrailNl.status).not.toBe(0);

        for (const badHome of [
          `${root}/home\x07evil`,
          `${root}/home\x1bevil`,
        ]) {
          const resCtrl = spawnSync(
            'sh',
            [INSTALL_SH, 'sweep', '--uninstall', '--yes'],
            {
              env: {
                ...process.env,
                HOME: badHome,
                CLIS_INSTALL_HOME: `${root}/clis-data`,
                CLIS_BIN_DIR: `${root}/clis-bin`,
              },
              encoding: 'utf8',
            },
          );
          expect(resCtrl.status).not.toBe(0);
        }

        // R18-NB06: LANG=en_US.UTF-8 下显式 --uninstall --lang zh 必须向委托 CLI 传入 --lang zh
        const dataDir = join(root, 'data');
        const binDir = join(root, 'bin');
        const appDir = join(dataDir, 'apps', 'sweep');
        const binPath = join(binDir, 'sweep');
        const argvLog = join(root, 'argv.log');
        mkdirSync(appDir, { recursive: true });
        mkdirSync(binDir, { recursive: true });
        writeFileSync(
          join(appDir, '.clis-install.json'),
          '{"schemaVersion":1}\n',
          'utf8',
        );
        writeFileSync(
          binPath,
          `#!/bin/sh\nprintf '%s\\n' "$@" > "${argvLog}"\nrm -rf "${appDir}" "${binPath}"\nexit 0\n`,
          'utf8',
        );
        chmodSync(binPath, 0o755);

        const resZh = spawnSync(
          'sh',
          [INSTALL_SH, 'sweep', '--uninstall', '--lang', 'zh', '--yes'],
          {
            env: {
              ...process.env,
              HOME: root,
              LANG: 'en_US.UTF-8',
              LC_ALL: 'en_US.UTF-8',
              CLIS_INSTALL_HOME: dataDir,
              CLIS_BIN_DIR: binDir,
            },
            encoding: 'utf8',
          },
        );
        expect(resZh.status).toBe(0);
        expect(existsSync(argvLog)).toBe(true);
        const logged = readFileSync(argvLog, 'utf8').trim().split('\n');
        expect(logged).toEqual(['uninstall', '--yes', '--lang', 'zh']);
      } finally {
        rmSync(root, { recursive: true, force: true });
      }
    }, 30_000);
  }
});

describe('R18 Windows PowerShell 实机护栏', () => {
  if (IS_WIN) {
    test('R18-B04/B06/B07/NB03: Windows PowerShell 真机校验空参数、带扩展名 8.3 短名、非 ASCII .cmd 垫片与 LASTEXITCODE', () => {
      const root = mkdtempSync(join(tmpdir(), 'install-ps1-r18-'));
      try {
        // R18-B07: 显式传入空 -TarballSha256 拒收
        const emptySha = spawnSync(
          'powershell.exe',
          [
            '-NoProfile',
            '-ExecutionPolicy',
            'Bypass',
            '-File',
            INSTALL_PS1,
            '-Tool',
            'sweep',
            '-FromTarball',
            join(root, 'x.tgz'),
            '-TarballSha256',
            '',
          ],
          { encoding: 'utf8' },
        );
        expect(emptySha.status).not.toBe(0);

        // R18-B04: 拦截根下带扩展名 8.3 短名与通配符
        for (const badDir of ['C:\\PROGRA~1.EXT', 'C:\\tools\\bad*dir']) {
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
              '-DataDir',
              badDir,
              '-BinDir',
              join(root, 'bin'),
            ],
            { encoding: 'utf8' },
          );
          expect(badRes.status).not.toBe(0);
        }

        // R18-NB03: Invoke-SafeNativeCapture 在前序成功退出码 0 后调用不存在命令须返回非 0
        const probePs = join(root, 'probe-r18.ps1');
        writeFileSync(
          probePs,
          [
            "$ErrorActionPreference = 'Stop'",
            `$src = Get-Content -LiteralPath '${INSTALL_PS1.replaceAll("'", "''")}' -Raw`,
            "$fn = [regex]::Match($src, 'function Invoke-SafeNativeCapture \\{[\\s\\S]*?\\n\\}').Value",
            'Invoke-Expression $fn',
            'cmd.exe /c exit 0',
            "$r = Invoke-SafeNativeCapture -ExePath 'C:\\nonexistent-r18-bin-xyz.exe' -Arguments @('--version')",
            'if ($r.ExitCode -eq 0) { exit 2 }',
            'exit 0',
          ].join('\r\n'),
          'utf8',
        );
        const probeRes = spawnSync(
          'powershell.exe',
          ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', probePs],
          { encoding: 'utf8' },
        );
        expect(probeRes.status).toBe(0);

        // R18-B06: 中文目录默认同源 .cmd 垫片使用纯 ASCII %~dp0 路径, 在 cmd.exe 下可正常定位入口
        const zhData = join(root, '中文用户目录');
        const zhBin = join(zhData, 'bin');
        const zhApp = join(zhData, 'apps', 'sweep');
        const zhEntryDir = join(zhApp, 'bin');
        mkdirSync(zhEntryDir, { recursive: true });
        writeFileSync(
          join(zhEntryDir, 'sweep.mjs'),
          'console.log("R18_ZH_OK");\n',
          'utf8',
        );
        writeFileSync(
          join(zhEntryDir, 'bunfig.toml'),
          'env = false\npreload = []\n',
          'utf8',
        );

        const shimPs = join(root, 'shim-r18.ps1');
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
            "Write-WindowsCmdShim -DataDir $env:R18_ZH_DATA -BinDir $env:R18_ZH_BIN -BinPath $env:R18_ZH_BINPATH -AppDir $env:R18_ZH_APP -RuntimeDir $env:R18_ZH_RT -EntryFile 'sweep.mjs' -BinName 'sweep'",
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
              R18_ZH_DATA: zhData,
              R18_ZH_BIN: zhBin,
              R18_ZH_BINPATH: join(zhBin, 'sweep.cmd'),
              R18_ZH_APP: zhApp,
              R18_ZH_RT: join(zhData, 'runtime'),
            },
          },
        );
        expect(genRes.status).toBe(0);
        const cmdText = readFileSync(join(zhBin, 'sweep.cmd'), 'utf8');
        expect(cmdText).toContain('set "CLIS_APP_DIR=%~dp0..\\apps\\sweep"');
        expect(cmdText).toContain(
          'set "CLIS_PRIVATE_BUN=%~dp0..\\runtime\\bun.exe"',
        );
        // 真机在 cmd.exe 下执行中文目录里的 .cmd 垫片
        const runRes = spawnSync(
          'cmd.exe',
          ['/d', '/c', join(zhBin, 'sweep.cmd')],
          {
            encoding: 'utf8',
          },
        );
        expect(runRes.status).toBe(0);
        expect(runRes.stdout).toContain('R18_ZH_OK');
      } finally {
        rmSync(root, { recursive: true, force: true });
      }
    }, 60_000);
  }
});
