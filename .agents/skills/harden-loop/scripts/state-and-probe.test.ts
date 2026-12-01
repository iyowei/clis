import { afterAll, describe, expect, test } from 'bun:test';

import {
  existsSync,
  mkdirSync,
  mkdtempSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';

import { buildIsolatedEnv } from './fs-guard.ts';
import {
  getLedgerFilePath,
  getRoundFilePath,
  loadHardenLedger,
} from './ledger-store.ts';
import {
  runBeginRoundCommand,
  runCloseRoundCommand,
  runReportCommand,
  runScanCommand,
  runStatusCommand,
} from './planner.ts';
import {
  buildProbeShellInvocation,
  runDisposeSurface,
  runRecordProbe,
} from './probe-runner.ts';

const created: string[] = [];

function makeSandbox(): { repo: string; tmpBase: string; target: string } {
  const root = mkdtempSync(join(tmpdir(), 'hl-state-'));
  created.push(root);
  const repo = join(root, 'repo');
  const tmpBase = join(root, 'tmp-state');
  const target = 'pkg/mod';
  mkdirSync(join(repo, target, 'src'), { recursive: true });
  mkdirSync(tmpBase, { recursive: true });
  writeFileSync(
    join(repo, target, 'src/parse.ts'),
    [
      'export function parseConfig(raw: string): unknown {',
      '  return JSON.parse(raw);',
      '}',
    ].join('\n'),
  );
  writeFileSync(
    join(repo, target, 'src/parse.test.ts'),
    [
      "import { expect, test } from 'bun:test';",
      "import { parseConfig } from './parse.ts';",
      "test('ok', () => { expect(parseConfig('{\"a\":1}')).toEqual({ a: 1 }); });",
    ].join('\n'),
  );
  return { repo, tmpBase, target };
}

function restoreTmpBase(prev: string | undefined): void {
  if (prev === undefined) delete process.env.HARDEN_LOOP_TMP_BASE;
  else process.env.HARDEN_LOOP_TMP_BASE = prev;
}

afterAll(() => {
  for (const d of created) rmSync(d, { recursive: true, force: true });
}, 30_000);

describe('harden-loop 磁盘状态机、反伪收敛门禁与指纹锁解封', () => {
  test('物理阻止无探针关轮、阻止未核销攻击面关轮、实跑隔离探针后推进 cleanStreak 至 CONVERGED', () => {
    const { repo, tmpBase, target } = makeSandbox();
    const prev = process.env.HARDEN_LOOP_TMP_BASE;
    process.env.HARDEN_LOOP_TMP_BASE = tmpBase;
    try {
      const begun = runBeginRoundCommand(repo, target, {
        includeCoverage: false,
        includeCliFuzz: false,
      });
      expect(begun.surfaces.length).toBeGreaterThanOrEqual(1);
      const surfId = begun.surfaces[0]!.id;

      // 活跃轮次锁阻止重复 begin-round
      expect(() =>
        runBeginRoundCommand(repo, target, {
          includeCoverage: false,
          includeCliFuzz: false,
        }),
      ).toThrow(/存在尚未结案的活跃轮次/);

      // 未核销攻击面禁止 close-round
      expect(() =>
        runCloseRoundCommand(repo, target, begun.roundId, 'try skip'),
      ).toThrow(/必检攻击面未核销/);

      // VERIFIED_SAFE 未绑探针回执必须硬拒
      expect(() =>
        runDisposeSurface({
          repoRoot: repo,
          targetRel: target,
          roundId: begun.roundId,
          surfaceId: surfId,
          verdict: 'VERIFIED_SAFE',
          reason: 'trust me',
        }),
      ).toThrow(/必须通过 --probe/);

      // DEFERRED 缺升级条件、WONTFIX 缺反证均必须硬拒
      expect(() =>
        runDisposeSurface({
          repoRoot: repo,
          targetRel: target,
          roundId: begun.roundId,
          surfaceId: surfId,
          verdict: 'DEFERRED',
          reason: 'later',
        }),
      ).toThrow(/--upgrade-trigger/);
      expect(() =>
        runDisposeSurface({
          repoRoot: repo,
          targetRel: target,
          roundId: begun.roundId,
          surfaceId: surfId,
          verdict: 'WONTFIX',
          reason: 'nope',
        }),
      ).toThrow(/--counter-evidence/);

      // 即使把全部表面记为 DEFERRED, 零实跑探针依然禁止 close-round (防 Pass 3 走过场)
      for (const s of begun.surfaces) {
        runDisposeSurface({
          repoRoot: repo,
          targetRel: target,
          roundId: begun.roundId,
          surfaceId: s.id,
          verdict: 'DEFERRED',
          reason: 'low prob',
          upgradeTrigger: 'when untrusted input reaches parseConfig',
        });
      }
      expect(() =>
        runCloseRoundCommand(repo, target, begun.roundId, 'no probe'),
      ).toThrow(/反伪收敛门禁拦截/);

      // 实跑隔离探针 (验证探针 HOME 已隔离) 并绑定 custom 项后可顺利关闭洁净轮
      const probeRes = runRecordProbe({
        repoRoot: repo,
        targetRel: target,
        roundId: begun.roundId,
        surfaceIds: [surfId, 'custom:isolation-check'],
        cmd: 'bun -e "console.log(process.env.HOME)"',
        expectExit: '0',
        note: 'verify isolated home execution',
      });
      expect(probeRes.receipt.passedExpectation).toBe(true);
      expect(
        probeRes.receipt.stdoutExcerpt,
        `exit=${probeRes.receipt.exitCode} stderr=${probeRes.receipt.stderrExcerpt}`,
      ).toContain('harden-probe-');

      // 改绑为 VERIFIED_SAFE + 有效 probeId
      const disp = runDisposeSurface({
        repoRoot: repo,
        targetRel: target,
        roundId: begun.roundId,
        surfaceId: surfId,
        verdict: 'VERIFIED_SAFE',
        probeId: probeRes.receipt.probeId,
        reason: 'verified via sandbox probe',
      });
      expect(disp.remainingOpenCount).toBe(0);

      const closed = runCloseRoundCommand(
        repo,
        target,
        begun.roundId,
        'slice 1 clean with real probe',
      );
      expect(closed.verdict).toBe('CLEAN_CLOSED');
      expect(closed.stopping.decision).toBe('CONVERGED');
      expect(closed.stopping.cleanStreak).toBe(1);
    } finally {
      restoreTmpBase(prev);
    }
  }, 30_000);

  test('DEFERRED/WONTFIX SHA-256 指纹锁在源码不变时锁定, 源码改动后自动解封为 reeligible; 损坏状态文件明确报错', () => {
    const { repo, tmpBase, target } = makeSandbox();
    const prev = process.env.HARDEN_LOOP_TMP_BASE;
    process.env.HARDEN_LOOP_TMP_BASE = tmpBase;
    try {
      const begun = runBeginRoundCommand(repo, target, {
        includeCoverage: false,
        includeCliFuzz: false,
      });
      const surf = begun.surfaces[0]!;
      runDisposeSurface({
        repoRoot: repo,
        targetRel: target,
        roundId: begun.roundId,
        surfaceId: surf.id,
        verdict: 'WONTFIX',
        reason: 'caller validates json upstream',
        counterEvidence: 'wrapping hides exact parse error line from caller',
      });
      runRecordProbe({
        repoRoot: repo,
        targetRel: target,
        roundId: begun.roundId,
        surfaceIds: ['custom:sanity'],
        cmd: 'bun -e "process.exit(0)"',
        expectExit: '0',
        note: 'sanity probe',
      });
      runCloseRoundCommand(repo, target, begun.roundId, 'closed with wontfix');

      // 源码未改 -> scan 自动过滤已锁定 surface, status 显示 lockedCount=1, reeligible=0
      const scanLocked = runScanCommand(repo, target, {
        includeCoverage: false,
        includeCliFuzz: false,
      });
      expect(scanLocked.lockedSurfaceIds).toContain(surf.id);
      expect(scanLocked.activeSurfaces.some((s) => s.id === surf.id)).toBe(
        false,
      );

      const st1 = runStatusCommand(repo, target);
      expect(st1.lockedCount).toBe(1);
      expect(st1.reeligibleItems.length).toBe(0);

      // 修改关联文件 -> 自动解封为 reeligible!
      writeFileSync(
        join(repo, surf.file),
        [
          'export function parseConfig(raw: string): unknown {',
          '  return JSON.parse(raw.trim());',
          '}',
        ].join('\n'),
      );
      const st2 = runStatusCommand(repo, target);
      expect(st2.lockedCount).toBe(0);
      expect(st2.reeligibleItems.some((r) => r.surfaceId === surf.id)).toBe(
        true,
      );

      const rep = runReportCommand(repo, target);
      expect(rep.wontFixTable.length).toBe(1);

      // 损坏 round JSON 与 ledger JSON 必须明确报错
      const roundPath = getRoundFilePath(repo, target, begun.roundId);
      mkdirSync(dirname(roundPath), { recursive: true });
      writeFileSync(roundPath, '{broken', 'utf8');
      const ledgerPath = getLedgerFilePath(repo, target);
      writeFileSync(ledgerPath, '{broken', 'utf8');
      expect(() => loadHardenLedger(repo, target)).toThrow(/台账文件损坏/);
    } finally {
      restoreTmpBase(prev);
    }
  }, 30_000);
});

describe('harden-loop 跨平台 shell 与隔离环境单测', () => {
  test('跨平台探针 shell 构造与隔离环境键大小写去重 (防 Windows cmd.exe 双引号转义失效)', () => {
    const winInv = buildProbeShellInvocation(
      'bun -e "console.log(process.env.HOME)"',
      'win32',
      { ComSpec: '  ', COMSPEC: 'C:\\Windows\\System32\\cmd.exe' },
    );
    expect(winInv).toEqual({
      bin: 'C:\\Windows\\System32\\cmd.exe',
      args: ['/d', '/s', '/c', '"bun -e "console.log(process.env.HOME)""'],
      windowsVerbatimArguments: true,
    });

    const winFallback = buildProbeShellInvocation('echo ok', 'win32', {});
    expect(winFallback.bin).toBe('cmd.exe');
    expect(winFallback.windowsVerbatimArguments).toBe(true);

    const posixInv = buildProbeShellInvocation(
      'bun -e "console.log(1)"',
      'darwin',
      {},
    );
    expect(posixInv).toEqual({
      bin: '/bin/sh',
      args: ['-c', 'bun -e "console.log(1)"'],
    });

    const isoHome = join(mkdtempSync(join(tmpdir(), 'hl-iso-')), 'h');
    created.push(dirname(isoHome));
    const env = buildIsolatedEnv(
      isoHome,
      { CUSTOM_FLAG: '1' },
      {
        Home: '/old-home',
        UserProfile: 'C:\\Old',
        AppData: 'C:\\OldApp',
        Path: 'C:\\bin',
      },
    );
    expect(env.HOME).toBe(isoHome);
    expect(env.USERPROFILE).toBe(isoHome);
    expect('Home' in env).toBe(false);
    expect('UserProfile' in env).toBe(false);
    expect('AppData' in env).toBe(false);
    expect(env.Path).toBe('C:\\bin');
    expect(env.CUSTOM_FLAG).toBe('1');
    expect(existsSync(join(isoHome, 'AppData', 'Roaming'))).toBe(true);
    expect(existsSync(join(isoHome, 'AppData', 'Local'))).toBe(true);
  });
});
