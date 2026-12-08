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

import {
  formatScenarioActionSteps,
  formatUploadNextStep,
} from './emit-podman-helpers.ts';
import { type DeployManifest, generateBundle } from './index.ts';
import { parseSshInput } from './ssh.ts';

const createdDirs: string[] = [];
const makeTmp = (): string => {
  const dir = mkdtempSync(join(tmpdir(), 'redd-podman-reg-'));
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

const createFakeBackupPodman = (
  binDir: string,
  argvLog: string,
  stateCounter: string,
): string => {
  const fakePodman = join(binDir, 'podman');
  writeExecutable(
    fakePodman,
    `#!/usr/bin/env bash
set -euo pipefail
printf '%s\\n' "$*" >> "${argvLog}"
case "$1" in
  exec)
    shift
    while [ "$#" -gt 0 ]; do
      case "$1" in -e) shift 2 ;; -i|-it|-t) shift ;; *) break ;; esac
    done
    shift
    if [ "$1" = "tar" ]; then
      TMP_AOF="$(mktemp -d)"
      mkdir -p "$TMP_AOF/appendonlydir"
      printf 'AOF_DATA' > "$TMP_AOF/appendonlydir/appendonly.aof.1.incr.aof"
      tar -czf - -C "$TMP_AOF" appendonlydir
      rm -rf "$TMP_AOF"
      exit 1
    fi
    case "$*" in
      *LASTSAVE*) cat "${stateCounter}" ;;
      *"INFO persistence"*) printf 'rdb_bgsave_in_progress:0\\nrdb_last_bgsave_status:ok\\n' ;;
      *"BGSAVE SCHEDULE"*)
        val="$(cat "${stateCounter}")"
        printf '%s' "$((val + 1))" > "${stateCounter}"
        printf 'Background saving scheduled\\n'
        ;;
    esac
    ;;
  cp) printf 'REDIS0011FAKE_RDB_CONTENT' > "$3" ;;
esac
`,
  );
  return fakePodman;
};

const createFakeRestorePodman = (
  binDir: string,
  runLog: string,
  pingCount: string,
): string => {
  const fakePodman = join(binDir, 'podman');
  writeExecutable(
    fakePodman,
    `#!/usr/bin/env bash
set -euo pipefail
printf 'PODMAN:%s\\n' "$*" >> "${runLog}"
case "$1" in
  compose) exit 0 ;;
  run) cat >/dev/null; exit 0 ;;
  exec)
    case "$*" in
      *ping*)
        c="$(cat "${pingCount}")"
        c="$((c + 1))"
        printf '%s' "$c" > "${pingCount}"
        if [ "$c" -le 2 ]; then
          printf '(error) LOADING Redis is loading the dataset in memory\\n'
          exit 1
        fi
        printf 'PONG\\n'
        ;;
      *DBSIZE*) printf '(integer) 42\\n' ;;
    esac
    ;;
esac
`,
  );
  writeExecutable(
    join(binDir, 'podman-compose'),
    '#!/usr/bin/env bash\nexit 0\n',
  );
  return fakePodman;
};

describe('Podman compose, Makefile, and Windows upload regressions (B01/B04/B05/B06/B17)', () => {
  test('single and sentinel bundles drop UID 999 direct bind-mount read, use json-file logging, and protect sentinel secrets', () => {
    const workDir = makeTmp();
    const singleManifest: DeployManifest = {
      mode: 'single',
      name: 'pod-single',
      persistence: 'hybrid',
      apps: [{ name: 'api', user: 'apiuser', keyPrefix: 'api:' }],
      nodes: [{ os: 'linux', backupDir: '/srv/backups' }],
    };
    const gState = join(workDir, '.xdg-state');
    const singleRes = generateBundle({
      workDir,
      globalStateDir: gState,
      manifest: singleManifest,
      locale: 'en',
    });
    const singleDir = singleRes.bundleDirs[0]!;
    const compose = readFileSync(join(singleDir, 'podman-compose.yml'), 'utf8');
    const redisConf = readFileSync(join(singleDir, 'redis.conf'), 'utf8');
    const makefile = readFileSync(join(singleDir, 'Makefile'), 'utf8');

    expect(compose).not.toContain('user: "999:999"');
    expect(compose).toContain(
      'exec gosu redis redis-server /run/redd/redis.conf',
    );
    expect(compose).toContain(
      'exec su-exec redis redis-server /run/redd/redis.conf',
    );
    expect(compose).toContain('driver: json-file');
    expect(compose).not.toContain('driver: k8s-file');
    expect(compose).not.toContain('max-file:');
    expect(redisConf).toContain('aclfile /run/redd/users.acl');
    expect(makefile).toContain(
      'REDISCLI_AUTH="$$REDIS_ADMIN_PASSWORD" $(PODMAN) exec -it -e REDISCLI_AUTH',
    );
    expect(makefile).not.toContain('$(REDIS_ADMIN_PASSWORD)');
    expect(makefile).not.toContain('$(REDIS_PROBE_PASSWORD)');
    expect(makefile).not.toContain('-e REDISCLI_AUTH="');
    expect(makefile).not.toMatch(/^\s*-?include\s+.*SECRETS/m);

    const sentinelManifest: DeployManifest = {
      mode: 'sentinel',
      name: 'pod-ha',
      persistence: 'aof',
      apps: [{ name: 'api', user: 'apiuser', keyPrefix: 'api:' }],
      nodes: [
        { os: 'linux', bindIp: '10.0.0.11', backupDir: '/srv/backups' },
        { os: 'linux', bindIp: '10.0.0.12', backupDir: '/srv/backups' },
        { os: 'linux', bindIp: '10.0.0.13', backupDir: '/srv/backups' },
      ],
    };
    const haRes = generateBundle({
      workDir,
      globalStateDir: gState,
      manifest: sentinelManifest,
      locale: 'en',
    });
    const node2Dir = haRes.bundleDirs[1]!;
    const haCompose = readFileSync(
      join(node2Dir, 'podman-compose.yml'),
      'utf8',
    );
    const haMakefile = readFileSync(join(node2Dir, 'Makefile'), 'utf8');

    expect(haCompose).not.toContain('user: "999:999"');
    expect(haCompose).toContain(
      './redis.conf:/usr/local/etc/redis/redis.conf.init:ro,Z',
    );
    expect(haCompose).toContain(
      'if [ ! -f /data/redis.conf ]; then cp /usr/local/etc/redis/redis.conf.init /data/redis.conf; fi',
    );
    expect(haCompose).toContain(
      'exec gosu redis redis-server /data/redis.conf',
    );
    expect(haCompose).toContain(
      'exec gosu redis redis-sentinel /data/sentinel.conf',
    );
    expect(haCompose).not.toContain('driver: k8s-file');
    expect(haCompose).not.toContain('max-file:');
    expect(haMakefile).toContain('Missing sentinel.conf.init');
    expect(haMakefile).toContain('@chmod 0600 "$(SECRETS_SRC)"');
  });

  test('win32 upload avoids scp -r double nesting and double-quotes cmd.exe post-upload ssh command', () => {
    const parsedSsh = parseSshInput('ssh -p 2222 ops@10.0.0.5');
    const sameBase = formatUploadNextStep({
      nodeName: 'main',
      role: 'single',
      bundleDir: 'C:\\work\\dist\\redis-cache-aabbccddeeff',
      remoteStackDir: '~/srv/stacks/redis-cache-aabbccddeeff',
      parsedSsh,
      excludeSecrets: false,
      platform: 'win32',
      locale: 'en',
    });
    expect(sameBase).toContain('"mkdir -p ~/srv/stacks"');
    expect(sameBase).toContain(
      '"C:\\work\\dist\\redis-cache-aabbccddeeff" "ops@10.0.0.5:~/srv/stacks/"',
    );

    const winPost = formatScenarioActionSteps({
      scenario: 'initial',
      remoteStackDir: '~/srv/stacks/redis-cache-aabbccddeeff',
      parsedSsh,
      os: 'linux',
      fingerprint: 'aabbccddeeff',
      hasAclChanged: false,
      platform: 'win32',
      locale: 'en',
    });
    expect(winPost[0]!).toContain(
      '"cd ~/srv/stacks/redis-cache-aabbccddeeff && make up && make status"',
    );
    expect(winPost[0]!).not.toContain("'cd ~/srv/stacks");
  });
});

describe('Podman backup.sh regression (B03/B04)', () => {
  test('backup.sh --drill isolates artifacts without deleting prod backups and tolerates tar rc=1', () => {
    if (process.platform === 'win32') return;
    const workDir = makeTmp();
    const backupBase = join(workDir, 'backups');
    const binDir = join(workDir, 'fake-bin');
    mkdirSync(binDir, { recursive: true });
    const argvLog = join(workDir, 'podman-argv.log');
    const stateCounter = join(workDir, 'save-counter');
    writeFileSync(stateCounter, '1000', 'utf8');
    const fakePodman = createFakeBackupPodman(binDir, argvLog, stateCounter);

    const res = generateBundle({
      workDir,
      globalStateDir: join(workDir, '.xdg-state'),
      manifest: {
        mode: 'single',
        name: 'ops-test',
        persistence: 'hybrid',
        keepDaily: 2,
        keepWeekly: 2,
        backupMinFreeMb: 0,
        apps: [{ name: 'api', user: 'apiuser' }],
        nodes: [{ os: 'linux', backupDir: backupBase, podmanBin: fakePodman }],
      },
      locale: 'en',
    });
    const bundleDir = res.bundleDirs[0]!;
    const dailyDir = join(res.backupDirs[0]!, 'daily');
    mkdirSync(dailyDir, { recursive: true });
    const oldRdb = join(dailyDir, 'dump-20260101_000001.rdb.gz');
    const newRdb = join(dailyDir, 'dump-20260102_000001.rdb.gz');
    const oldAof = join(dailyDir, 'aof-20260101_000001.tar.gz');
    const newAof = join(dailyDir, 'aof-20260102_000001.tar.gz');
    for (const f of [oldRdb, newRdb, oldAof, newAof]) {
      writeFileSync(f, 'placeholder', 'utf8');
    }

    const drillRun = spawnSync(
      'bash',
      [join(bundleDir, 'backup.sh'), '--drill'],
      {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 30_000,
      },
    );
    expect(drillRun.status).toBe(0);
    expect(drillRun.stdout).toContain('DRILL OK');
    expect(existsSync(oldRdb)).toBe(true);
    expect(existsSync(oldAof)).toBe(true);

    const normalRun = spawnSync('bash', [join(bundleDir, 'backup.sh')], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 30_000,
    });
    expect(normalRun.status).toBe(0);
    expect(normalRun.stdout).toContain('BACKUP OK');

    const secretsText = readFileSync(join(bundleDir, '.env.secrets'), 'utf8');
    const backupPass =
      /^REDIS_BACKUP_PASSWORD=(.+)$/m.exec(secretsText)?.[1] ?? '';
    expect(backupPass.length).toBeGreaterThanOrEqual(12);
    const loggedArgs = readFileSync(argvLog, 'utf8');
    expect(loggedArgs).toContain('BGSAVE SCHEDULE');
    expect(loggedArgs).not.toContain(backupPass);

    const backupScript = readFileSync(join(bundleDir, 'backup.sh'), 'utf8');
    expect(backupScript).toContain('umask 077');
    expect(backupScript).toContain(
      'WEEKLY_AOF="${WEEKLY_DIR}/aof-${TS}.tar.gz"',
    );
    expect(backupScript).toContain(
      'prune_dir "${WEEKLY_DIR}" "${KEEP_WEEKLY}" "aof-*.tar.gz"',
    );
  }, 30_000);
});

describe('Podman restore.sh and bench.sh regressions (B02/B04)', () => {
  test('restore.sh handles AOF tar.gz, hybrid RDB->AOF conversion, and polls past LOADING', () => {
    if (process.platform === 'win32') return;
    const workDir = makeTmp();
    const binDir = join(workDir, 'fake-bin');
    mkdirSync(binDir, { recursive: true });
    const runLog = join(workDir, 'restore-calls.log');
    const pingCount = join(workDir, 'ping-count');
    writeFileSync(pingCount, '0', 'utf8');
    const fakePodman = createFakeRestorePodman(binDir, runLog, pingCount);

    const res = generateBundle({
      workDir,
      globalStateDir: join(workDir, '.xdg-state'),
      manifest: {
        mode: 'single',
        name: 'restore-ha',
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
    writeFileSync(rdbRaw, 'REDIS0011TESTDATA', 'utf8');
    const rdbGz = join(workDir, 'dump-20260101.rdb.gz');
    const gzRes = spawnSync('gzip', ['-c', rdbRaw], {
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 15_000,
    });
    writeFileSync(rdbGz, gzRes.stdout);

    const env = {
      ...process.env,
      PATH: `${binDir}:${process.env.PATH ?? ''}`,
      RESTORE_WAIT_SEC: '10',
    };
    const rdbRestore = spawnSync(
      'bash',
      [join(bundleDir, 'restore.sh'), rdbGz],
      {
        encoding: 'utf8',
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 30_000,
      },
    );
    expect(rdbRestore.status).toBe(0);
    expect(rdbRestore.stdout).toContain('RESTORE OK');
    const logText = readFileSync(runLog, 'utf8');
    expect(logText).toContain('CONFIG SET appendonly yes');
    expect(logText).toContain('chown -R 999:999 /data');

    const aofStage = join(workDir, 'aof-stage');
    mkdirSync(join(aofStage, 'appendonlydir'), { recursive: true });
    writeFileSync(
      join(aofStage, 'appendonlydir', 'appendonly.aof.manifest'),
      'file appendonly.aof.1.base.rdb seq 1 type b\n',
      'utf8',
    );
    const aofTar = join(workDir, 'aof-20260101.tar.gz');
    const tarCreate = spawnSync(
      'tar',
      ['-czf', aofTar, '-C', aofStage, 'appendonlydir'],
      { stdio: ['ignore', 'pipe', 'pipe'], timeout: 15_000 },
    );
    expect(tarCreate.status).toBe(0);

    const aofRestore = spawnSync(
      'bash',
      [join(bundleDir, 'restore.sh'), aofTar],
      {
        encoding: 'utf8',
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 30_000,
      },
    );
    expect(aofRestore.status).toBe(0);
    expect(aofRestore.stdout).toContain('RESTORE OK');
    expect(readFileSync(runLog, 'utf8')).toContain('tar -xzf - -C /data');
  }, 30_000);

  test('bench.sh never leaks admin password in argv and uses ephemeral scoped ACL user with cleanup', () => {
    if (process.platform === 'win32') return;
    const workDir = makeTmp();
    const binDir = join(workDir, 'fake-bin');
    mkdirSync(binDir, { recursive: true });
    const argvLog = join(workDir, 'bench-argv.log');
    const stdinLog = join(workDir, 'bench-stdin.log');

    const fakePodman = join(binDir, 'podman');
    writeExecutable(
      fakePodman,
      `#!/usr/bin/env bash
set -euo pipefail
printf 'ARGS:%s\\n' "$*" >> "${argvLog}"
for arg in "$@"; do
  if [ "$arg" = "-i" ]; then
    cat >> "${stdinLog}"
    break
  fi
done
`,
    );

    const res = generateBundle({
      workDir,
      globalStateDir: join(workDir, '.xdg-state'),
      manifest: {
        mode: 'single',
        name: 'bench-sec',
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
    const secretsText = readFileSync(join(bundleDir, '.env.secrets'), 'utf8');
    const adminPass =
      /^REDIS_ADMIN_PASSWORD=(.+)$/m.exec(secretsText)?.[1] ?? '';
    expect(adminPass.length).toBeGreaterThanOrEqual(12);

    const run = spawnSync('bash', [join(bundleDir, 'bench.sh')], {
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 30_000,
    });
    expect(run.status).toBe(0);

    const loggedArgs = readFileSync(argvLog, 'utf8');
    const loggedStdin = readFileSync(stdinLog, 'utf8');
    expect(loggedArgs).not.toContain(adminPass);
    expect(loggedArgs).toContain('ACL DELUSER __redd_bench_');
    expect(loggedStdin).toContain(
      'resetkeys ~__redd_bench__:* resetchannels &__redd_bench__:* -@all +ping +set +get',
    );
  }, 30_000);
});
