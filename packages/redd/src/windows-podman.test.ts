import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import {
  ConfigError,
  type DeployManifest,
  deriveRemoteHome,
  generateBundle,
  resolveServerBackupDir,
  resolveServerStackDir,
  validateManifest,
  validateSafeAbsPath,
} from './index.ts';

const tmpDirs: string[] = [];
const makeWorkDir = (): string => {
  const dir = mkdtempSync(join(tmpdir(), 'redd-win-test-'));
  tmpDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, { recursive: true, force: true });
  }
}, 15_000);

const baseWinSingle = (
  overrides: Partial<DeployManifest> = {},
): DeployManifest => ({
  mode: 'single',
  name: 'win-cache',
  hardware: {
    cpuCores: 2,
    memoryGb: 4,
    diskGb: 40,
    workload: 'balanced',
  },
  persistence: 'aof',
  apps: [{ name: 'api', user: 'apiuser', keyPrefix: 'api:' }],
  nodes: [
    {
      os: 'windows',
      bindIp: '127.0.0.1',
      backupDir: 'C:/Users/dev/redd-backups',
    },
  ],
  ...overrides,
});

const findPowerShellBin = (): string | null => {
  const candidates =
    process.platform === 'win32' ? ['pwsh.exe', 'powershell.exe'] : ['pwsh'];
  for (const bin of candidates) {
    const res = spawnSync(bin, ['-NoProfile', '-Command', 'Write-Output OK'], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 15_000,
    });
    if (res.status === 0 && res.stdout.includes('OK')) return bin;
  }
  return null;
};

describe('Windows node path validation & normalization', () => {
  test('accepts safe Windows drive paths and rejects roots, system dirs, reserved devices, traversal, and POSIX paths', () => {
    for (const ok of [
      'C:\\Users\\dev\\redd-backups',
      'C:/Users/dev/redd-backups',
      'D:\\data\\redis-backups',
      'e:/srv/stacks/redis/',
    ]) {
      expect(validateSafeAbsPath(ok, 'windows', 'en')).toBeNull();
      expect(validateSafeAbsPath(ok, 'windows', 'zh')).toBeNull();
    }

    const badPaths = [
      'C:\\',
      'C:/',
      'C:',
      'C:relative\\dir',
      '/var/backups/redd',
      '\\\\server\\share\\backups',
      '\\\\?\\C:\\backups',
      'C:\\Windows\\Temp',
      'c:/windows',
      'C:\\ProgramData\\redd',
      'D:\\System32\\redis',
      'C:\\Recovery\\bak',
      'C:\\PerfLogs\\bak',
      'C:\\Boot\\bak',
      'C:\\path\\to\\backups',
      'C:\\Users\\dev\\CON',
      'C:\\Users\\dev\\nul.txt',
      'D:\\COM1\\backups',
      'D:\\LPT9\\backups',
      'C:\\Users\\dev\\..\\other',
      'C:\\Users\\dev\\.\\bak',
      'C:\\Users\\bad user\\bak',
      'C:\\Users\\dev;rm\\bak',
      'C:\\Users\\dev\\CHANGE_ME',
    ];
    for (const bad of badPaths) {
      expect(validateSafeAbsPath(bad, 'windows', 'en')).not.toBeNull();
      expect(validateSafeAbsPath(bad, 'windows', 'zh')).not.toBeNull();
    }
  });

  test('validates Windows networkMode=host rejection, podmanBin paths, and sentinel warnings', () => {
    expect(() =>
      validateManifest(baseWinSingle({ networkMode: 'host' }), 'en'),
    ).toThrow(ConfigError);
    expect(() =>
      validateManifest(baseWinSingle({ networkMode: 'host' }), 'zh'),
    ).toThrow(ConfigError);

    expect(
      validateManifest(
        baseWinSingle({
          nodes: [
            {
              os: 'windows',
              backupDir: 'D:\\backups\\redis',
              stackDir: 'D:\\stacks\\redis',
              podmanBin: 'C:\\tools\\podman\\podman.exe',
            },
          ],
        }),
        'en',
      ),
    ).toEqual([]);

    expect(
      validateManifest(
        baseWinSingle({
          nodes: [
            {
              os: 'windows',
              backupDir: 'D:/backups/redis',
              podmanBin: 'docker.exe',
            },
          ],
        }),
        'en',
      ),
    ).toEqual([]);

    // Windows absolute podmanBin is rejected on Linux nodes
    expect(() =>
      validateManifest(
        baseWinSingle({
          nodes: [
            {
              os: 'linux',
              backupDir: '/var/backups/redd',
              podmanBin: 'C:\\tools\\podman.exe',
            },
          ],
        }),
        'en',
      ),
    ).toThrow(ConfigError);

    // Traversal in Windows podmanBin is rejected
    expect(() =>
      validateManifest(
        baseWinSingle({
          nodes: [
            {
              os: 'windows',
              backupDir: 'D:\\backups\\redis',
              podmanBin: 'C:\\tools\\..\\podman.exe',
            },
          ],
        }),
        'en',
      ),
    ).toThrow(ConfigError);

    // Sentinel with Windows nodes emits WSL2/Hyper-V port-forwarding notice
    const warnings = validateManifest(
      {
        mode: 'sentinel',
        name: 'win-ha',
        apps: [{ name: 'app', user: 'appuser' }],
        nodes: [
          {
            os: 'windows',
            bindIp: '10.0.0.11',
            backupDir: 'C:/Users/dev/backups',
          },
          {
            os: 'windows',
            bindIp: '10.0.0.12',
            backupDir: 'C:/Users/dev/backups',
          },
          {
            os: 'windows',
            bindIp: '10.0.0.13',
            backupDir: 'C:/Users/dev/backups',
          },
        ],
      },
      'en',
    );
    expect(warnings.some((w) => w.includes('WSL2/Hyper-V'))).toBe(true);
  });

  test('deriveRemoteHome, resolveServerBackupDir, and resolveServerStackDir normalize Windows drive paths idempotently', () => {
    expect(deriveRemoteHome('C:/Users/Alice/redd-backups', 'windows')).toBe(
      'C:\\Users\\Alice',
    );
    expect(deriveRemoteHome('d:\\users\\Bob\\bak', 'windows')).toBe(
      'D:\\Users\\Bob',
    );
    expect(deriveRemoteHome('D:\\backups\\redis', 'windows')).toBeUndefined();

    const fp = 'a1b2c3d4e5f6';
    const firstBak = resolveServerBackupDir(
      'C:/Users/dev/redd-backups',
      'redis',
      'cache',
      fp,
    );
    expect(firstBak).toBe(`C:\\Users\\dev\\redd-backups\\redis-cache-${fp}`);
    expect(resolveServerBackupDir(firstBak, 'redis', 'cache', fp)).toBe(
      firstBak,
    );
    expect(
      resolveServerBackupDir(
        'C:\\Users\\dev\\redis-cache',
        'redis',
        'cache',
        fp,
      ),
    ).toBe(`C:\\Users\\dev\\redis-cache-${fp}`);

    const dirName = `redis-cache-${fp}`;
    expect(
      resolveServerStackDir(
        undefined,
        'C:\\Users\\dev',
        dirName,
        'redis',
        'cache',
        fp,
      ),
    ).toBe(`C:\\Users\\dev\\srv\\stacks\\${dirName}`);
    const explicitStack = resolveServerStackDir(
      'D:/stacks/redis',
      'C:\\Users\\dev',
      dirName,
      'redis',
      'cache',
      fp,
    );
    expect(explicitStack).toBe(`D:\\stacks\\redis\\${dirName}`);
    expect(
      resolveServerStackDir(
        explicitStack,
        'C:\\Users\\dev',
        dirName,
        'redis',
        'cache',
        fp,
      ),
    ).toBe(explicitStack);
  });
});

describe('Windows Podman / Docker bundle emission', () => {
  test('emits native redd.ps1 (UTF-8 BOM + CRLF) and redd.cmd (CRLF) alongside LF container configs with zero SELinux :Z', () => {
    const workDir = makeWorkDir();
    const res = generateBundle({
      workDir,
      globalStateDir: join(workDir, '.xdg-state'),
      manifest: baseWinSingle(),
      locale: 'en',
    });

    expect(res.bundleDirs).toHaveLength(1);
    const bundle = res.bundleDirs[0]!;
    expect(res.backupDirs[0]).toBe(
      `C:\\Users\\dev\\redd-backups\\redis-win-cache-${res.fingerprint}`,
    );

    // Windows bundle emits redd.ps1 + redd.cmd, zero-plaintext users.acl.tmpl, and initial .env.secrets
    expect(existsSync(join(bundle, 'podman-compose.yml'))).toBe(true);
    expect(existsSync(join(bundle, '.env'))).toBe(true);
    expect(existsSync(join(bundle, '.env.secrets'))).toBe(true);
    expect(existsSync(join(bundle, 'redis.conf'))).toBe(true);
    expect(existsSync(join(bundle, 'users.acl.tmpl'))).toBe(true);
    expect(existsSync(join(bundle, 'users.acl'))).toBe(false);
    expect(existsSync(join(bundle, 'redd.ps1'))).toBe(true);
    expect(existsSync(join(bundle, 'redd.cmd'))).toBe(true);
    expect(existsSync(join(bundle, 'Makefile'))).toBe(false);
    expect(existsSync(join(bundle, 'tune-linux-host.sh'))).toBe(false);
    expect(existsSync(join(bundle, 'backup.sh'))).toBe(false);
    expect(existsSync(join(bundle, 'restore.sh'))).toBe(false);
    expect(existsSync(join(bundle, 'bench.sh'))).toBe(false);

    // Linux-container-mounted files MUST be LF-only without BOM
    for (const lfFile of [
      'podman-compose.yml',
      '.env',
      '.env.secrets',
      'redis.conf',
      'users.acl.tmpl',
    ]) {
      const raw = readFileSync(join(bundle, lfFile));
      expect(raw[0] === 0xef && raw[1] === 0xbb && raw[2] === 0xbf).toBe(false);
      expect(raw.toString('utf8')).not.toContain('\r');
    }

    const compose = readFileSync(join(bundle, 'podman-compose.yml'), 'utf8');
    expect(compose).not.toContain(',Z');
    expect(compose).not.toContain(':Z');
    expect(compose).toContain(
      './redis.conf:/usr/local/etc/redis/redis.conf:ro',
    );
    expect(compose).toContain(
      './users.acl.tmpl:/usr/local/etc/redis/users.acl.tmpl:ro',
    );
    expect(compose).toContain('- ./.env.secrets');
    expect(compose).toContain('redis-data:/data');

    const envText = readFileSync(join(bundle, '.env'), 'utf8');
    expect(envText).toContain('REDIS_IMAGE_TAG=8.12.1');
    expect(envText).not.toContain('PASSWORD');
    expect(envText).toContain(
      `BACKUP_DIR=C:\\Users\\dev\\redd-backups\\redis-win-cache-${res.fingerprint}`,
    );

    // redd.ps1 MUST have UTF-8 BOM + CRLF, zero plaintext secrets, zero CJK in en mode
    const ps1Buf = readFileSync(join(bundle, 'redd.ps1'));
    expect(ps1Buf[0]).toBe(0xef);
    expect(ps1Buf[1]).toBe(0xbb);
    expect(ps1Buf[2]).toBe(0xbf);
    const ps1 = ps1Buf.subarray(3).toString('utf8');
    expect(ps1).toContain('\r\n');
    expect(/[\u4e00-\u9fff]/.test(ps1)).toBe(false);
    expect(ps1).toContain('icacls.exe');
    expect(ps1).toContain('GZipStream');
    expect(ps1).toContain('REDD_SCRIPT_B64');
    expect(ps1).toContain('Register-ScheduledTask');
    expect(ps1).toContain("falling back to 'docker'");
    expect(ps1).toContain('Invoke-AclReload');
    expect(ps1).toContain('Invoke-AddApp');
    expect(ps1).toContain('Invoke-ApplySecrets');
    expect(ps1).not.toContain('Invoke-Expression');

    const creds = res.ephemeralCredentials!;
    expect(ps1).not.toContain(creds.system!.admin!.password);
    expect(ps1).not.toContain(creds.system!.backup!.password);
    expect(ps1).not.toContain(creds.system!.probe!.password);

    // redd.cmd MUST use CRLF and bypass ExecutionPolicy cleanly
    const cmdText = readFileSync(join(bundle, 'redd.cmd'), 'utf8');
    expect(cmdText).toContain('\r\n');
    expect(cmdText).toContain('-ExecutionPolicy Bypass');
    expect(cmdText).toContain('redd.ps1');

    // Local Windows single mode skips scp/rsync upload and points directly to .\redd.cmd up
    expect(res.nextSteps.some((s) => s.includes('scp '))).toBe(false);
    expect(res.nextSteps.some((s) => s.includes('rsync '))).toBe(false);
    expect(res.nextSteps[0]).toContain('.\\redd.cmd up');
    expect(res.nextSteps[1]).toContain('schedule-backup');

    // Also render zh bundle and validate PowerShell AST syntax when pwsh/powershell is installed
    const zhWork = makeWorkDir();
    const zhRes = generateBundle({
      workDir: zhWork,
      globalStateDir: join(zhWork, '.xdg-state'),
      manifest: baseWinSingle({
        nodes: [
          {
            os: 'windows',
            backupDir: 'C:\\Users\\dev\\redd-backups',
            stackDir: 'D:\\srv\\stacks',
          },
        ],
      }),
      locale: 'zh',
    });
    expect(zhRes.nextSteps[0]).toContain('Copy-Item');
    expect(zhRes.nextSteps[1]).toContain('.\\redd.cmd up');

    const psBin = findPowerShellBin();
    if (psBin) {
      for (const psFile of [
        join(bundle, 'redd.ps1'),
        join(zhRes.bundleDirs[0]!, 'redd.ps1'),
      ]) {
        const parseCheck = spawnSync(
          psBin,
          [
            '-NoProfile',
            '-NonInteractive',
            '-Command',
            '$errors = $null; $tokens = $null; [System.Management.Automation.Language.Parser]::ParseFile($env:REDD_PS1_FILE, [ref]$tokens, [ref]$errors) | Out-Null; if ($errors.Count -gt 0) { $errors | ForEach-Object { Write-Error $_.Message }; exit 1 }',
          ],
          {
            encoding: 'utf8',
            env: { ...process.env, REDD_PS1_FILE: psFile },
            stdio: ['ignore', 'pipe', 'pipe'],
            timeout: 20_000,
          },
        );
        expect(
          parseCheck.status,
          `${parseCheck.stdout}\n${parseCheck.stderr}`.trim(),
        ).toBe(0);
      }
    }
  }, 60_000);

  test('emits Windows Sentinel bundle and SSH upload steps when sshTarget is configured', () => {
    const workDir = makeWorkDir();
    const res = generateBundle({
      workDir,
      globalStateDir: join(workDir, '.xdg-state'),
      manifest: {
        mode: 'sentinel',
        name: 'win-ha',
        apps: [{ name: 'app', user: 'appuser' }],
        nodes: [
          {
            os: 'windows',
            bindIp: '10.0.0.11',
            backupDir: 'C:/Users/dev/backups',
            sshTarget: 'ops@10.0.0.11',
          },
          {
            os: 'windows',
            bindIp: '10.0.0.12',
            backupDir: 'C:/Users/dev/backups',
          },
          {
            os: 'windows',
            bindIp: '10.0.0.13',
            backupDir: 'C:/Users/dev/backups',
          },
        ],
      },
      locale: 'en',
    });

    expect(res.bundleDirs).toHaveLength(3);
    const n1 = res.bundleDirs[0]!;
    expect(existsSync(join(n1, 'sentinel.conf.init'))).toBe(true);
    expect(existsSync(join(n1, 'redd.ps1'))).toBe(true);
    expect(existsSync(join(n1, 'redd.cmd'))).toBe(true);
    const ps1 = readFileSync(join(n1, 'redd.ps1'), 'utf8');
    expect(ps1).toContain("$IsSentinel = '1' -eq '1'");
    expect(ps1).toContain('sentinel.conf.init');
    expect(res.nextSteps.some((s) => s.includes('scp -r'))).toBe(true);
    expect(res.nextSteps.at(-1)).toContain('.\\redd.cmd up');
  }, 30_000);
});
