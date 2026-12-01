import { afterAll, describe, expect, test } from 'bun:test';

import { spawnSync } from 'node:child_process';
import {
  mkdirSync,
  readFileSync,
  realpathSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { resolveRepoRoot } from './cli-helpers.ts';
import {
  beginRoundCheckpoint,
  loadCheckpoint,
  recordFileBackup,
  resolveHomeTmpBase,
  rollbackRoundCheckpoint,
  upsertLedgerRecord,
} from './ledger.ts';

const tmpRoots: string[] = [];
const SKILL_ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const LOOP_CLI = join(SKILL_ROOT, 'scripts/extract-loop.ts');

function makeSandboxRepo(files: Record<string, unknown>): string {
  const home =
    process.env.HOME?.trim() || process.env.USERPROFILE?.trim() || '.';
  const dir = join(
    home,
    'tmp',
    `extract-harden-cli-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
  );
  mkdirSync(dir, { recursive: true });
  tmpRoots.push(dir);
  for (const [rel, content] of Object.entries(files)) {
    const abs = join(dir, rel);
    mkdirSync(dirname(abs), { recursive: true });
    writeFileSync(
      abs,
      typeof content === 'string' ? content : JSON.stringify(content, null, 2),
      'utf8',
    );
  }
  return dir;
}

function runCli(
  args: readonly string[],
  opts: { cwd?: string; env?: Record<string, string> } = {},
) {
  const res = spawnSync('bun', [LOOP_CLI, ...args], {
    cwd: opts.cwd,
    encoding: 'utf8',
    timeout: 30_000,
    stdio: ['ignore', 'pipe', 'pipe'],
    env: { ...process.env, ...opts.env },
  });
  return {
    status: res.status,
    stdout: res.stdout ?? '',
    stderr: res.stderr ?? '',
    error: res.error?.message,
  };
}

afterAll(() => {
  for (const dir of tmpRoots) {
    rmSync(dir, { recursive: true, force: true });
    rmSync(resolveHomeTmpBase(dir), { recursive: true, force: true });
  }
}, 30_000);

describe('Slice 5 事务检查点防线 [R5-1]', () => {
  test('[R5-1] 事务防误删已有目录、禁二次回滚、禁向已闭轮次补备份、禁目录备份、防 roundId 穿越与空 HOME 回退', () => {
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'tx-guard',
        private: true,
        workspaces: ['packages/*'],
      },
      'packages/existing/package.json': { name: '@demo/existing' },
      'packages/existing/src/index.ts': 'export const keep = 1;\n',
    });

    const ledgerPath = join(repo, '.tmp-ledger.json');
    process.env.EXTRACT_LEDGER_PATH = ledgerPath;
    try {
      // extract 模式严禁指向已存在目录 (防止回滚误删健康既有包)
      expect(() =>
        beginRoundCheckpoint(
          repo,
          '@demo/existing',
          'packages/existing',
          [],
          'extract',
        ),
      ).toThrow(/已存在/);

      // reabsorb 模式严禁指向不存在目录
      expect(() =>
        beginRoundCheckpoint(
          repo,
          '@demo/ghost',
          'packages/ghost',
          [],
          'reabsorb',
        ),
      ).toThrow(/不存在/);

      // 合法开启一轮 extract
      const cp = beginRoundCheckpoint(
        repo,
        '@demo/fresh',
        'packages/fresh',
        ['packages/existing/src/index.ts'],
        'extract',
      );

      // 禁止向 backup-file 传入目录
      expect(() => recordFileBackup(cp, 'packages/existing/src')).toThrow(
        /目录/,
      );

      // 回滚后严禁二次回滚, 也严禁再追加备份
      writeFileSync(join(repo, 'packages/existing/src/index.ts'), 'MUTATED\n');
      rollbackRoundCheckpoint(repo, cp.roundId);
      expect(
        readFileSync(join(repo, 'packages/existing/src/index.ts'), 'utf8'),
      ).toBe('export const keep = 1;\n');

      writeFileSync(
        join(repo, 'packages/existing/src/index.ts'),
        'export const laterEdit = 2;\n',
      );
      expect(() => rollbackRoundCheckpoint(repo, cp.roundId)).toThrow(/已回滚/);
      expect(
        readFileSync(join(repo, 'packages/existing/src/index.ts'), 'utf8'),
      ).toBe('export const laterEdit = 2;\n');

      const closedCp = loadCheckpoint(repo, cp.roundId);
      expect(() =>
        recordFileBackup(closedCp, 'packages/existing/package.json'),
      ).toThrow(/已结束/);

      // roundId 路径穿越硬拒
      expect(() => loadCheckpoint(repo, '../../outside')).toThrow(/非法/);

      // 已提交轮次同样禁止追加备份
      const cp2 = beginRoundCheckpoint(
        repo,
        '@demo/fresh2',
        'packages/fresh2',
        [],
        'extract',
      );
      upsertLedgerRecord(
        repo,
        {
          fingerprint: 'fp-ok',
          status: 'accepted',
          packageName: '@demo/fresh2',
          reason: 'ok',
          memberDigests: {},
          distinctDomains: 2,
          recordedAt: new Date().toISOString(),
        },
        true,
        cp2.roundId,
      );
      const committedCp = loadCheckpoint(repo, cp2.roundId);
      expect(() =>
        recordFileBackup(committedCp, 'packages/existing/package.json'),
      ).toThrow(/已结束/);

      // HOME 为空串时必须安全回退到 USERPROFILE
      const prevHome = process.env.HOME;
      const prevProfile = process.env.USERPROFILE;
      try {
        process.env.HOME = '';
        process.env.USERPROFILE = join(repo, 'win-profile');
        expect(resolveHomeTmpBase(repo)).toContain('win-profile');
      } finally {
        if (prevHome === undefined) delete process.env.HOME;
        else process.env.HOME = prevHome;
        if (prevProfile === undefined) delete process.env.USERPROFILE;
        else process.env.USERPROFILE = prevProfile;
      }
    } finally {
      delete process.env.EXTRACT_LEDGER_PATH;
    }
  });
});

describe('Slice 5 通用 CI 与 verify-round 契约防线 [R5-2]', () => {
  test('[R5-2] 通用 monorepo verify-round 不再硬依赖 scripts/ci.ts; resolveRepoRoot 支持 { packages }; verify-round 拦模式冲突', () => {
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'generic-mono',
        private: true,
        workspaces: { packages: ['packages/*'] },
        scripts: {
          test: 'bun -e "process.exit(0)"',
        },
      },
      'packages/a/package.json': { name: '@gen/a', bin: { a: 'bin/a.mjs' } },
      'packages/a/src/index.ts': 'export const a = 1;\n',
      'packages/old/package.json': {
        name: '@gen/old',
        private: true,
        clisRole: 'shared-lib',
      },
      'packages/old/src/index.ts': 'export const old = 1;\n',
    });

    // resolveRepoRoot 在 { packages } 对象工作区子目录内应准确定位仓根
    const prevCwd = process.cwd();
    try {
      process.chdir(join(repo, 'packages/a'));
      expect(resolveRepoRoot([])).toBe(realpathSync(repo));
    } finally {
      process.chdir(prevCwd);
    }

    const env = { EXTRACT_LEDGER_PATH: join(repo, '.tmp-ledger.json') };
    // residue 轮次在不带 --skip-ci 时于无 scripts/ci.ts 仓库中应自动走 package.json scripts.test 成功
    const beginRes = runCli(
      [
        'begin-round',
        '--mode',
        'residue',
        '--name',
        'residue-fp1',
        '--dir',
        'packages/a',
        '--touch',
        'packages/a/src/index.ts',
        '--repo',
        repo,
      ],
      { env },
    );
    expect(beginRes.status, beginRes.stderr).toBe(0);
    const residueCp = JSON.parse(beginRes.stdout) as { roundId: string };

    // 显式传错 --mode extract 与检查点 residue 冲突必须报退 1
    const badMode = runCli(
      [
        'verify-round',
        '--dir',
        'packages/a',
        '--round',
        residueCp.roundId,
        '--mode',
        'extract',
        '--skip-ci',
        '--repo',
        repo,
      ],
      { env },
    );
    expect(badMode.status).toBe(1);
    expect(badMode.stderr).toContain('模式');

    // 正确走通用 package.json test 脚本 (不传 --skip-ci!)
    const okVerify = runCli(
      [
        'verify-round',
        '--dir',
        'packages/a',
        '--round',
        residueCp.roundId,
        '--mode',
        'residue',
        '--repo',
        repo,
      ],
      { env },
    );
    expect(okVerify.status, okVerify.stderr).toBe(0);

    // 回滚后开启 reabsorb 轮次, verify-round 必须硬拒 reabsorb 检查点
    expect(
      runCli(['rollback-round', '--round', residueCp.roundId, '--repo', repo], {
        env,
      }).status,
    ).toBe(0);
    const reCpRes = runCli(
      [
        'begin-round',
        '--mode',
        'reabsorb',
        '--name',
        '@gen/old',
        '--dir',
        'packages/old',
        '--repo',
        repo,
      ],
      { env },
    );
    expect(reCpRes.status, reCpRes.stderr).toBe(0);
    const reCp = JSON.parse(reCpRes.stdout) as { roundId: string };
    const wrongCmd = runCli(
      [
        'verify-round',
        '--dir',
        'packages/old',
        '--round',
        reCp.roundId,
        '--skip-ci',
        '--repo',
        repo,
      ],
      { env },
    );
    expect(wrongCmd.status).toBe(1);
    expect(wrongCmd.stderr).toContain('verify-reabsorb');
  }, 30_000);
});

describe('Slice 5 round-status 与 --help 单源契约 [R5-3]', () => {
  test('[R5-3] 新增 round-status 只读查锁/检查点/孤儿锁状态与 --help / -h 单源用法输出', () => {
    const repo = makeSandboxRepo({
      'package.json': {
        name: 'status-demo',
        private: true,
        workspaces: ['packages/*'],
      },
      'packages/a/package.json': { name: '@demo/a', bin: { a: 'bin/a.mjs' } },
      'packages/a/src/index.ts': 'export const a = 1;\n',
    });
    const env = { EXTRACT_LEDGER_PATH: join(repo, '.tmp-ledger.json') };

    // 1) --help / -h 全局与子命令均正常退出 0 且列出单源命令
    const topHelp = runCli(['--help']);
    expect(topHelp.status, topHelp.stderr).toBe(0);
    expect(topHelp.stdout).toContain('round-status');
    const subHelp = runCli(['round-status', '-h']);
    expect(subHelp.status, subHelp.stderr).toBe(0);
    expect(subHelp.stdout).toContain('round-status');

    // 2) 无活跃轮次时 round-status 返回 hasActiveRound: false
    const idleRes = runCli(['round-status', '--repo', repo], { env });
    expect(idleRes.status, idleRes.stderr).toBe(0);
    const idle = JSON.parse(idleRes.stdout) as Record<string, unknown>;
    expect(idle.hasActiveRound).toBe(false);
    expect(idle.activeRoundId).toBeNull();
    expect(idle.checkpointMissing).toBe(false);
    expect(idle.checkpoint).toBeNull();

    // 3) 开启轮次后 round-status 完整展示检查点与已备份文件
    const beginRes = runCli(
      [
        'begin-round',
        '--mode',
        'extract',
        '--name',
        '@demo/new-lib',
        '--dir',
        'packages/new-lib',
        '--touch',
        'packages/a/package.json',
        '--repo',
        repo,
      ],
      { env },
    );
    expect(beginRes.status, beginRes.stderr).toBe(0);
    const cp = JSON.parse(beginRes.stdout) as { roundId: string };

    const activeRes = runCli(['round-status', '--repo', repo], { env });
    expect(activeRes.status, activeRes.stderr).toBe(0);
    const active = JSON.parse(activeRes.stdout) as {
      hasActiveRound: boolean;
      activeRoundId: string;
      checkpointMissing: boolean;
      checkpoint: {
        roundId: string;
        mode: string;
        candidatePkgName: string;
        candidateDir: string;
        backedUpFiles: string[];
      };
    };
    expect(active.hasActiveRound).toBe(true);
    expect(active.activeRoundId).toBe(cp.roundId);
    expect(active.checkpointMissing).toBe(false);
    expect(active.checkpoint.mode).toBe('extract');
    expect(active.checkpoint.candidatePkgName).toBe('@demo/new-lib');
    expect(active.checkpoint.backedUpFiles).toContain(
      'packages/a/package.json',
    );

    // 4) 模拟检查点文件丢失 (孤儿锁) -> checkpointMissing: true
    rmSync(join(resolveHomeTmpBase(repo), 'rounds', `${cp.roundId}.json`), {
      force: true,
    });
    const orphanRes = runCli(['round-status', '--repo', repo], { env });
    expect(orphanRes.status, orphanRes.stderr).toBe(0);
    const orphan = JSON.parse(orphanRes.stdout) as Record<string, unknown>;
    expect(orphan.hasActiveRound).toBe(true);
    expect(orphan.checkpointMissing).toBe(true);
    expect(orphan.checkpoint).toBeNull();
  }, 30_000);
});
