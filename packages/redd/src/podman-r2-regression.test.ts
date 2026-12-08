import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  chmodSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { generateBundle } from './index.ts';

const createdDirs: string[] = [];
const makeTmp = (): string => {
  const dir = mkdtempSync(join(tmpdir(), 'redd-r2-reg-'));
  createdDirs.push(dir);
  return dir;
};

afterEach(() => {
  for (const dir of createdDirs.splice(0)) {
    rmSync(dir, { recursive: true, force: true });
  }
}, 15_000);

const writeExecutable = (filePath: string, content: string): void => {
  writeFileSync(filePath, content, 'utf8');
  chmodSync(filePath, 0o755);
};

const resolveMakeBin = (): string => {
  const cltMake = '/Library/Developer/CommandLineTools/usr/bin/make';
  return process.platform === 'darwin' && existsSync(cltMake)
    ? cltMake
    : 'make';
};

describe('Round 2 Podman Makefile, backup 0-byte tar, and restore RDB->AOF loop regressions (B20/B21/B22)', () => {
  test('Makefile uses shell-level $$REDIS_*_PASSWORD expansion so make -n leaks zero plaintext secrets', () => {
    if (process.platform === 'win32') return;
    const workDir = makeTmp();
    const res = generateBundle({
      workDir,
      globalStateDir: join(workDir, '.xdg-state'),
      manifest: {
        mode: 'single',
        name: 'make-sec',
        apps: [{ name: 'api', user: 'apiuser' }],
        nodes: [{ os: 'linux', backupDir: '/srv/backups' }],
      },
      locale: 'en',
    });
    const bundleDir = res.bundleDirs[0]!;
    const makefile = readFileSync(join(bundleDir, 'Makefile'), 'utf8');
    expect(makefile).toContain('$$REDIS_ADMIN_PASSWORD');
    expect(makefile).toContain('$$REDIS_PROBE_PASSWORD');
    expect(makefile).not.toContain('$(REDIS_ADMIN_PASSWORD)');
    expect(makefile).not.toContain('$(REDIS_PROBE_PASSWORD)');
    expect(makefile).not.toMatch(/^\s*-?include\s+.*SECRETS/m);

    const secretsText = readFileSync(join(bundleDir, '.env.secrets'), 'utf8');
    const adminPass =
      /^REDIS_ADMIN_PASSWORD=(.+)$/m.exec(secretsText)?.[1] ?? '';
    const probePass =
      /^REDIS_PROBE_PASSWORD=(.+)$/m.exec(secretsText)?.[1] ?? '';
    expect(adminPass.length).toBeGreaterThanOrEqual(12);
    expect(probePass.length).toBeGreaterThanOrEqual(12);
    const makeDry = spawnSync(
      resolveMakeBin(),
      ['-n', '-C', bundleDir, 'cli', 'info', 'slowlog', 'status'],
      { encoding: 'utf8', stdio: ['ignore', 'pipe', 'pipe'], timeout: 25_000 },
    );
    expect(makeDry.status).toBe(0);
    expect(makeDry.stdout).not.toContain(adminPass);
    expect(makeDry.stdout).not.toContain(probePass);
  }, 30_000);

  test('backup.sh rejects 0-byte AOF archive on tar rc=1 and preserves existing production backups', () => {
    if (process.platform === 'win32') return;
    const workDir = makeTmp();
    const binDir = join(workDir, 'bin');
    mkdirSync(binDir, { recursive: true });
    const counter = join(workDir, 'save-counter');
    writeFileSync(counter, '2000', 'utf8');
    const fakePodman = join(binDir, 'podman');
    writeExecutable(
      fakePodman,
      `#!/usr/bin/env bash
set -euo pipefail
case "$1" in
  exec)
    shift
    while [ "$#" -gt 0 ]; do case "$1" in -e) shift 2 ;; -i|-it|-t) shift ;; *) break ;; esac; done
    shift
    if [ "$1" = "tar" ]; then exit 1; fi
    case "$*" in
      *LASTSAVE*) cat "${counter}" ;;
      *"INFO persistence"*) printf 'rdb_bgsave_in_progress:0\\nrdb_last_bgsave_status:ok\\n' ;;
      *"BGSAVE SCHEDULE"*) val="$(cat "${counter}")"; printf '%s' "$((val + 1))" > "${counter}"; echo OK ;;
    esac ;;
  cp) printf 'REDIS0011FAKE_RDB_CONTENT' > "$3" ;;
esac
`,
    );

    const res = generateBundle({
      workDir,
      globalStateDir: join(workDir, '.xdg-state'),
      manifest: {
        mode: 'single',
        name: 'empty-aof',
        persistence: 'aof',
        keepDaily: 1,
        backupMinFreeMb: 0,
        apps: [{ name: 'api', user: 'apiuser' }],
        nodes: [
          {
            os: 'linux',
            backupDir: join(workDir, 'backups'),
            podmanBin: fakePodman,
          },
        ],
      },
      locale: 'en',
    });
    const dailyDir = join(res.backupDirs[0]!, 'daily');
    mkdirSync(dailyDir, { recursive: true });
    const existingAof = join(dailyDir, 'aof-20260101_000001.tar.gz');
    writeFileSync(existingAof, 'valid-old-aof', 'utf8');

    const run = spawnSync('bash', [join(res.bundleDirs[0]!, 'backup.sh')], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 30_000,
    });
    expect(run.status).not.toBe(0);
    expect(run.stderr).toContain('AOF archive is empty');
    expect(existsSync(existingAof)).toBe(true);
  }, 30_000);
});

describe('Round 2 restore.sh RDB->AOF conversion failure and timeout guards (B22)', () => {
  test('restore.sh executes RDB->AOF rewrite loop and aborts on rewrite err or timeout without printing RESTORE OK', () => {
    if (process.platform === 'win32') return;
    const workDir = makeTmp();
    const binDir = join(workDir, 'bin');
    const mockData = join(workDir, 'data');
    const mockTmp = join(workDir, 'tmp');
    mkdirSync(binDir, { recursive: true });
    mkdirSync(mockData, { recursive: true });
    mkdirSync(mockTmp, { recursive: true });
    const modeFile = join(workDir, 'rewrite-mode');
    const startFlag = join(workDir, 'started');

    writeExecutable(
      join(binDir, 'redis-server'),
      '#!/usr/bin/env bash\nexit 0\n',
    );
    writeExecutable(join(binDir, 'chown'), '#!/usr/bin/env bash\nexit 0\n');
    writeExecutable(
      join(binDir, 'redis-cli'),
      `#!/usr/bin/env bash
set -euo pipefail
mode="$(cat "${modeFile}")"
case "$*" in
  *ping*) printf 'PONG\\n' ;;
  *"CONFIG SET appendonly yes"*)
    mkdir -p "${mockData}/appendonlydir"
    if [ "$mode" = "ok" ]; then
      printf 'file appendonly.aof.1.base.rdb seq 1 type b\\n' > "${mockData}/appendonlydir/appendonly.aof.manifest"
    fi
    printf 'OK\\n'
    ;;
  *"INFO persistence"*)
    if [ "$mode" = "err" ]; then
      printf 'aof_rewrite_in_progress:0\\naof_rewrite_scheduled:0\\naof_last_bgrewrite_status:err\\n'
    elif [ "$mode" = "timeout" ]; then
      printf 'aof_rewrite_in_progress:1\\naof_rewrite_scheduled:0\\naof_last_bgrewrite_status:ok\\n'
    else
      printf 'aof_rewrite_in_progress:0\\naof_rewrite_scheduled:0\\naof_last_bgrewrite_status:ok\\n'
    fi
    ;;
  *DBSIZE*) printf '(integer) 9\\n' ;;
  *SHUTDOWN*) exit 0 ;;
esac
`,
    );
    writeExecutable(
      join(binDir, 'podman-compose'),
      `#!/usr/bin/env bash
if printf '%s' "$*" | grep -q " start "; then
  touch "${startFlag}"
fi
exit 0
`,
    );
    const fakePodman = join(binDir, 'podman');
    writeExecutable(
      fakePodman,
      `#!/usr/bin/env bash
set -euo pipefail
case "$1" in
  run)
    script=""
    for arg in "$@"; do script="$arg"; done
    patched="$(printf '%s' "$script" | sed "s|/data|${mockData}|g; s|/tmp/redd-restore|${mockTmp}/redd-restore|g")"
    PATH="${binDir}:$PATH" /bin/sh -ec "$patched"
    ;;
  exec)
    shift
    while [ "$#" -gt 0 ]; do case "$1" in -e) shift 2 ;; -i|-it|-t) shift ;; *) break ;; esac; done
    shift
    PATH="${binDir}:$PATH" "$@"
    ;;
esac
`,
    );

    const res = generateBundle({
      workDir,
      globalStateDir: join(workDir, '.xdg-state'),
      manifest: {
        mode: 'single',
        name: 'restore-r2',
        persistence: 'hybrid',
        apps: [{ name: 'api', user: 'apiuser' }],
        nodes: [
          {
            os: 'linux',
            backupDir: join(workDir, 'backups'),
            podmanBin: fakePodman,
          },
        ],
      },
      locale: 'en',
    });
    const bundleDir = res.bundleDirs[0]!;
    const rdbRaw = join(workDir, 'dump.rdb');
    writeFileSync(rdbRaw, 'REDIS0011TEST', 'utf8');
    const rdbGz = join(workDir, 'dump-20260101.rdb.gz');
    writeFileSync(
      rdbGz,
      spawnSync('gzip', ['-c', rdbRaw], {
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 15_000,
      }).stdout,
    );
    const env = {
      ...process.env,
      PATH: `${binDir}:${process.env.PATH ?? ''}`,
      RESTORE_WAIT_SEC: '2',
    };

    // Case 1: rewrite failure (aof_last_bgrewrite_status:err) must abort before start
    writeFileSync(modeFile, 'err', 'utf8');
    const errRun = spawnSync('bash', [join(bundleDir, 'restore.sh'), rdbGz], {
      encoding: 'utf8',
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 30_000,
    });
    expect(errRun.status).not.toBe(0);
    expect(errRun.stderr).toContain('RDB->AOF rewrite failed');
    expect(errRun.stdout).not.toContain('RESTORE OK');
    expect(existsSync(startFlag)).toBe(false);

    // Case 2: timeout (still in progress after RESTORE_WAIT_SEC) must abort before start
    writeFileSync(modeFile, 'timeout', 'utf8');
    const timeoutRun = spawnSync(
      'bash',
      [join(bundleDir, 'restore.sh'), rdbGz],
      {
        encoding: 'utf8',
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 30_000,
      },
    );
    expect(timeoutRun.status).not.toBe(0);
    expect(timeoutRun.stderr).toContain('Timed out or incomplete RDB->AOF');
    expect(timeoutRun.stdout).not.toContain('RESTORE OK');
    expect(existsSync(startFlag)).toBe(false);

    // Case 3: healthy conversion with manifest completes cleanly
    writeFileSync(modeFile, 'ok', 'utf8');
    const okRun = spawnSync('bash', [join(bundleDir, 'restore.sh'), rdbGz], {
      encoding: 'utf8',
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 30_000,
    });
    expect(okRun.status).toBe(0);
    expect(okRun.stdout).toContain('RESTORE OK');
  }, 30_000);
});
