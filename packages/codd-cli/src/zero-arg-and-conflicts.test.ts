/**
 * `codd-cli` §5.2 无参智能探测与向导 4 级同名冲突推导端到端验收测试。
 */
import { afterEach, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  existsSync,
  mkdtempSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const PKG_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const CLI_ENTRY = join(PKG_ROOT, 'src/cli.ts');

const tmpDirs: string[] = [];
const makeTmp = (prefix: string): string => {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), prefix)));
  tmpDirs.push(dir);
  return dir;
};

afterEach(() => {
  while (tmpDirs.length > 0) {
    rmSync(tmpDirs.pop()!, {
      recursive: true,
      force: true,
      maxRetries: 5,
      retryDelay: 50,
    });
  }
}, 15_000);

const sampleManifest = (name: string, port: number, sshTarget?: string) => ({
  mode: 'single',
  name,
  port,
  hardware: { cpuCores: 2, memoryGb: 2, diskGb: 32, workload: 'balanced' },
  apps: [{ db: 'app', user: 'appu' }],
  nodes: [
    {
      os: 'linux',
      bindIp: '127.0.0.1',
      backupDir: '/home/ops/bak',
      ...(sshTarget ? { sshTarget } : {}),
    },
  ],
});

describe('§5.2 codd 无参智能探测 (§4.4.3) 与向导 4 级冲突命名 (§4.4.2)', () => {
  test('无参运行优先级: 精确 mongodb.json > 唯一 mongodb-*.json (忽略 schema/example/lock) > 多候选 AMBIGUOUS_MANIFEST > 空目录报错', () => {
    const stateHome = makeTmp('codd-det-state-');
    const env = {
      ...process.env,
      CODD_STATE_HOME: stateHome,
      NO_COLOR: '1',
      TERM: 'dumb',
    };

    // 1. 空目录在 --json (非交互) 下报 CONFIG_ERROR
    const emptyDir = makeTmp('codd-det-empty-');
    const rEmpty = spawnSync('bun', [CLI_ENTRY, '--dry-run', '--json'], {
      cwd: emptyDir,
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      encoding: 'utf8',
      timeout: 20_000,
    });
    expect(rEmpty.status).toBe(1);
    expect(JSON.parse(rEmpty.stderr).error.code).toBe('CONFIG_ERROR');

    // 2. 唯一 mongodb-shared.json (同目录存在 schema/example/lock 杂件) -> 自动匹配
    const singleDir = makeTmp('codd-det-single-');
    writeFileSync(
      join(singleDir, 'deploy.schema.json'),
      '{"type":"object"}',
      'utf8',
    );
    writeFileSync(
      join(singleDir, 'mongodb-2c2g.example.json'),
      JSON.stringify(sampleManifest('example', 27110)),
      'utf8',
    );
    writeFileSync(
      join(singleDir, 'mongodb-shared.json'),
      JSON.stringify(sampleManifest('shared', 27117)),
      'utf8',
    );
    const rSingle = spawnSync('bun', [CLI_ENTRY, '--dry-run'], {
      cwd: singleDir,
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      encoding: 'utf8',
      timeout: 20_000,
    });
    expect(rSingle.status, rSingle.stderr).toBe(0);
    expect(rSingle.stdout).toContain('mongodb-shared.json');

    // 3. 出现第二份 mongodb-orders.json -> 非交互返回 AMBIGUOUS_MANIFEST 并列出全部候选
    writeFileSync(
      join(singleDir, 'mongodb-orders.json'),
      JSON.stringify(sampleManifest('orders', 27118)),
      'utf8',
    );
    const rMulti = spawnSync('bun', [CLI_ENTRY, '--dry-run', '--json'], {
      cwd: singleDir,
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      encoding: 'utf8',
      timeout: 20_000,
    });
    expect(rMulti.status).toBe(1);
    const multiErr = JSON.parse(rMulti.stderr) as {
      ok: boolean;
      error: { code: string; message: string };
    };
    expect(multiErr.error.code).toBe('AMBIGUOUS_MANIFEST');
    expect(multiErr.error.message).toContain('mongodb-orders.json');
    expect(multiErr.error.message).toContain('mongodb-shared.json');

    // 4. 精确 mongodb.json 优先级高于多个 mongodb-*.json
    writeFileSync(
      join(singleDir, 'mongodb.json'),
      JSON.stringify(sampleManifest('mongo', 27119)),
      'utf8',
    );
    const rExact = spawnSync('bun', [CLI_ENTRY, '--dry-run', '--json'], {
      cwd: singleDir,
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      encoding: 'utf8',
      timeout: 20_000,
    });
    expect(rExact.status, rExact.stderr).toBe(0);
    expect(JSON.parse(rExact.stdout).name).toBe('mongo');
  }, 60_000);

  test('向导保存同名冲突时按 4 级语义推导新文件名 (宿主机不同 -> mongodb-shared-ecs-sh.json) 且各持独立指纹', () => {
    const stateHome = makeTmp('codd-conf-state-');
    const cwd = makeTmp('codd-conf-cwd-');
    const env = {
      ...process.env,
      CODD_STATE_HOME: stateHome,
      NO_COLOR: '1',
      TERM: 'dumb',
    };

    // 既有实例 1: mongodb-shared.json (sshTarget: ops@ecs-hz)
    writeFileSync(
      join(cwd, 'mongodb-shared.json'),
      JSON.stringify(sampleManifest('shared', 27117, 'ops@ecs-hz')),
      'utf8',
    );
    const gen1 = spawnSync(
      'bun',
      [CLI_ENTRY, 'mongodb-shared.json', '--json'],
      {
        cwd,
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        encoding: 'utf8',
        timeout: 20_000,
      },
    );
    expect(gen1.status, gen1.stderr).toBe(0);
    const fp1 = (JSON.parse(gen1.stdout) as { fingerprint: string })
      .fingerprint;

    // 再次跑向导创建同名 shared 但目标宿主机为 ops@ecs-sh -> 选择选项 2 (另存为新独立实例) 并直接回车采纳推导名
    const wizInput = [
      '1', // single
      '', // default name: shared
      '27118', // port
      '1', // 2c2g
      '1', // balanced
      'app:appu', // apps
      '1', // linux
      '127.0.0.1', // bindIp
      'ops@ecs-sh', // sshTarget -> 触发第 1 级推导: mongodb-shared-ecs-sh.json
      '/home/ops/bak', // backupDir
      'y', // save manifest
      '', // default: mongodb-shared.json -> 触发同名冲突菜单
      '2', // create new independent instance
      '', // accept suggested: mongodb-shared-ecs-sh.json
    ].join('\n');
    const wiz2 = spawnSync('bun', [CLI_ENTRY, 'wizard'], {
      cwd,
      env,
      input: `${wizInput}\n`,
      encoding: 'utf8',
      timeout: 25_000,
    });
    expect(wiz2.status, wiz2.stderr).toBe(0);
    expect(existsSync(join(cwd, 'mongodb-shared-ecs-sh.json'))).toBe(true);
    expect(existsSync(join(cwd, 'mongodb-shared-ecs-sh.lock.json'))).toBe(true);
    const lock2 = JSON.parse(
      readFileSync(join(cwd, 'mongodb-shared-ecs-sh.lock.json'), 'utf8'),
    ) as { fingerprint: string };
    expect(lock2.fingerprint).not.toBe(fp1);
  }, 60_000);
});

describe('§5.2 codd ls --local 同目录多工具共存隔离', () => {
  test('同目录与 redd 清单/伴生锁共存时, codd ls --local 仅盘点 MongoDB 实例而不误报 redis 锁为 invalid', () => {
    const dir = makeTmp('codd-coloc-');
    const stateRoot = join(dir, 'state');
    const env = {
      ...process.env,
      CODD_STATE_HOME: join(stateRoot, 'codd'),
      NO_COLOR: '1',
      TERM: 'dumb',
    };

    const mongoPath = join(dir, 'mongodb-shared.json');
    writeFileSync(
      mongoPath,
      JSON.stringify(sampleManifest('shared', 27141), null, 2),
      'utf8',
    );
    const gen = spawnSync('bun', [CLI_ENTRY, mongoPath, '--lang', 'en'], {
      cwd: dir,
      env,
      stdio: ['ignore', 'pipe', 'pipe'],
      encoding: 'utf8',
      timeout: 30_000,
    });
    expect(gen.status, gen.stderr).toBe(0);

    // Co-locate a Redis manifest and its redd companion lock in the exact same directory
    writeFileSync(
      join(dir, 'redis-shared.json'),
      JSON.stringify(
        {
          mode: 'single',
          name: 'shared',
          apps: [{ name: 'api', user: 'apiuser', keyPrefix: 'api:' }],
          nodes: [
            { os: 'linux', bindIp: '127.0.0.1', backupDir: '/var/backups' },
          ],
        },
        null,
        2,
      ),
      'utf8',
    );
    writeFileSync(
      join(dir, 'redis-shared.lock.json'),
      JSON.stringify(
        {
          schemaVersion: 2,
          tool: 'redd',
          mode: 'single',
          name: 'shared',
          stackPrefix: 'redis',
          fingerprint: '112233445566',
          persistence: 'memory-only',
          targets: [],
          adminUsername: 'admin',
          backupUsername: 'backup',
          probeUsername: 'probe',
          replUsername: 'repl',
          sentinelUsername: 'sentinel',
          provisionedApps: [{ name: 'api', user: 'apiuser' }],
          updatedAt: '2026-12-08T00:00:00.000Z',
        },
        null,
        2,
      ),
      'utf8',
    );
    // Also a lockless redis manifest
    writeFileSync(
      join(dir, 'redis-draft.json'),
      JSON.stringify(
        {
          mode: 'single',
          name: 'draft',
          apps: [{ name: 'cache', user: 'cacheu' }],
        },
        null,
        2,
      ),
      'utf8',
    );

    const ls = spawnSync(
      'bun',
      [CLI_ENTRY, 'ls', '--local', '--json', '--lang', 'en'],
      {
        cwd: dir,
        env,
        stdio: ['ignore', 'pipe', 'pipe'],
        encoding: 'utf8',
        timeout: 30_000,
      },
    );
    expect(ls.status, ls.stderr).toBe(0);
    const payload = JSON.parse(ls.stdout) as {
      ok: boolean;
      instances: Array<{ manifestFile?: string; status: string }>;
    };
    expect(payload.ok).toBe(true);
    expect(payload.instances).toHaveLength(1);
    expect(payload.instances[0]!.manifestFile).toBe('mongodb-shared.json');
    expect(payload.instances[0]!.status).toBe('active');
  }, 45_000);
});
