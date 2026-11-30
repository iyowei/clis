/**
 * 强制可执行对抗探针执行器 (`record-probe`) 与攻击面核销门禁 (`dispose-surface`)。
 * 物理杜绝口头宣称“静态看了一遍无发现”的假收敛。
 */
import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync, statSync } from 'node:fs';
import { resolve } from 'node:path';

import {
  assertInsideRepo,
  sha256File,
  sha256Hex,
  withTempIsolatedHome,
} from './fs-guard.ts';
import {
  loadHardenLedger,
  loadRoundState,
  saveRoundState,
} from './ledger-store.ts';
import type { ProbeReceipt, RoundState, SurfaceDisposition } from './types.ts';

const MAX_EXCERPT_CHARS = 800;

function trimExcerpt(raw: string): string {
  const clean = raw.trim();
  if (clean.length <= MAX_EXCERPT_CHARS) return clean;
  return `${clean.slice(0, MAX_EXCERPT_CHARS)}...[truncated]`;
}

function assertActiveRound(
  repoRoot: string,
  targetRel: string,
  roundId: string,
): RoundState {
  const ledger = loadHardenLedger(repoRoot, targetRel);
  if (ledger.activeRoundId !== roundId) {
    throw new Error(
      `轮次 ${roundId} 非当前活跃轮次 (activeRoundId=${ledger.activeRoundId ?? 'null'})`,
    );
  }
  const round = loadRoundState(repoRoot, targetRel, roundId);
  if (round.status !== 'ACTIVE') {
    throw new Error(`轮次 ${roundId} 已结束 (status=${round.status})`);
  }
  return round;
}

export interface RecordProbeInput {
  repoRoot: string;
  targetRel: string;
  roundId: string;
  surfaceIds: string[];
  cmd?: string;
  scriptPath?: string;
  expectExit: '0' | 'nonzero' | 'any';
  note: string;
}

export interface ProbeShellInvocation {
  bin: string;
  args: string[];
  windowsVerbatimArguments?: boolean;
}

/** 构造跨平台探针 shell 调用: Windows 必须走 ComSpec /d /s /c + windowsVerbatimArguments 防双引号被转义成 \" */
export function buildProbeShellInvocation(
  cmdText: string,
  platform: NodeJS.Platform = process.platform,
  env: NodeJS.ProcessEnv = process.env,
): ProbeShellInvocation {
  if (platform === 'win32') {
    const comspec = env.ComSpec?.trim() || env.COMSPEC?.trim() || 'cmd.exe';
    return {
      bin: comspec,
      args: ['/d', '/s', '/c', `"${cmdText}"`],
      windowsVerbatimArguments: true,
    };
  }
  return {
    bin: '/bin/sh',
    args: ['-c', cmdText],
  };
}

/** 在隔离家目录中真实执行对抗探针并持久化回执 */
export function runRecordProbe(input: RecordProbeInput): {
  ok: true;
  roundId: string;
  receipt: ProbeReceipt;
  totalProbesInRound: number;
} {
  const safeTarget = assertInsideRepo(
    input.repoRoot,
    input.targetRel,
    '--target',
  );
  const round = assertActiveRound(input.repoRoot, safeTarget, input.roundId);

  if (input.surfaceIds.length === 0) {
    throw new Error(
      'record-probe 至少需绑定 1 个 --surface (扫描 ID 或 custom:<名>)',
    );
  }
  const knownIds = new Set(round.surfaces.map((s) => s.id));
  for (const sid of input.surfaceIds) {
    if (!knownIds.has(sid) && !sid.startsWith('custom:')) {
      throw new Error(
        `未知攻击面 ID "${sid}" (须为本轮 surfaces 清单 ID 或以 custom: 开头的自定义对抗项)`,
      );
    }
  }

  const hasCmd = input.cmd !== undefined && input.cmd.trim() !== '';
  const hasScript =
    input.scriptPath !== undefined && input.scriptPath.trim() !== '';
  if (hasCmd === hasScript) {
    throw new Error('record-probe 必须且仅能传入 --cmd 与 --script 其中之一');
  }

  let mode: 'cmd' | 'script' = 'cmd';
  let commandOrPath = '';
  let contentSha = '';
  let exitCode: number | null = null;
  let stdout = '';
  let stderr = '';
  const t0 = Date.now();

  withTempIsolatedHome('harden-probe-', (_home, env) => {
    if (hasScript) {
      mode = 'script';
      const absScript = resolve(input.repoRoot, input.scriptPath!.trim());
      if (!existsSync(absScript) || !statSync(absScript).isFile()) {
        throw new Error(`探针脚本不存在或非普通文件: ${absScript}`);
      }
      commandOrPath = absScript;
      contentSha = sha256Hex(readFileSync(absScript), 16);
      const runner =
        absScript.endsWith('.mjs') || absScript.endsWith('.cjs')
          ? 'node'
          : 'bun';
      const res = spawnSync(runner, [absScript], {
        cwd: input.repoRoot,
        encoding: 'utf8',
        env,
        timeout: 30_000,
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      exitCode = res.status;
      stdout = res.stdout ?? '';
      stderr =
        res.stderr && res.stderr.trim() !== ''
          ? res.stderr
          : (res.error?.message ?? '');
    } else {
      mode = 'cmd';
      const cmdText = input.cmd!.trim();
      commandOrPath = cmdText;
      contentSha = sha256Hex(cmdText, 16);
      const inv = buildProbeShellInvocation(cmdText, process.platform, env);
      const res = spawnSync(inv.bin, inv.args, {
        cwd: input.repoRoot,
        encoding: 'utf8',
        env,
        timeout: 30_000,
        stdio: ['ignore', 'pipe', 'pipe'],
        ...(inv.windowsVerbatimArguments === true
          ? { windowsVerbatimArguments: true }
          : {}),
      });
      exitCode = res.status;
      stdout = res.stdout ?? '';
      stderr =
        res.stderr && res.stderr.trim() !== ''
          ? res.stderr
          : (res.error?.message ?? '');
    }
  });

  const durationMs = Date.now() - t0;
  let passedExpectation = true;
  if (input.expectExit === '0') passedExpectation = exitCode === 0;
  else if (input.expectExit === 'nonzero') {
    passedExpectation = exitCode !== null && exitCode !== 0;
  }

  const probeId = `p${round.probes.length + 1}-${sha256Hex(`${contentSha}:${Date.now()}`, 6)}`;
  const receipt: ProbeReceipt = {
    probeId,
    surfaceIds: [...new Set(input.surfaceIds)].sort(),
    mode,
    commandOrPath,
    expectExit: input.expectExit,
    exitCode,
    passedExpectation,
    durationMs,
    stdoutExcerpt: trimExcerpt(stdout),
    stderrExcerpt: trimExcerpt(stderr),
    contentSha256: contentSha,
    note: input.note,
    executedAt: new Date().toISOString(),
  };

  round.probes.push(receipt);
  saveRoundState(input.repoRoot, safeTarget, round);

  return {
    ok: true,
    roundId: round.roundId,
    receipt,
    totalProbesInRound: round.probes.length,
  };
}

export interface DisposeSurfaceInput {
  repoRoot: string;
  targetRel: string;
  roundId: string;
  surfaceId: string;
  verdict: 'VERIFIED_SAFE' | 'DEFERRED' | 'WONTFIX';
  reason: string;
  probeId?: string;
  upgradeTrigger?: string;
  counterEvidence?: string;
}

/** 核销单条攻击面: 强制检查可执行探针绑定 / 升级条件 / 反证依据 */
export function runDisposeSurface(input: DisposeSurfaceInput): {
  ok: true;
  roundId: string;
  disposition: SurfaceDisposition;
  remainingOpenCount: number;
} {
  const safeTarget = assertInsideRepo(
    input.repoRoot,
    input.targetRel,
    '--target',
  );
  const round = assertActiveRound(input.repoRoot, safeTarget, input.roundId);
  const surface = round.surfaces.find((s) => s.id === input.surfaceId);
  if (surface === undefined) {
    throw new Error(`本轮未发现攻击面 ID "${input.surfaceId}", 无法核销`);
  }

  if (input.verdict === 'VERIFIED_SAFE') {
    if (!input.probeId) {
      throw new Error(
        `VERIFIED_SAFE 必须通过 --probe <probeId> 绑定本轮实跑过的对抗探针回执 (禁止纯静态口头放行)`,
      );
    }
    const probe = round.probes.find((p) => p.probeId === input.probeId);
    if (probe === undefined) {
      throw new Error(`未在本轮找到探针回执 ${input.probeId}`);
    }
    if (!probe.surfaceIds.includes(input.surfaceId)) {
      throw new Error(
        `探针回执 ${input.probeId} 未绑定目标攻击面 ${input.surfaceId} (实际绑定: ${probe.surfaceIds.join(', ')})`,
      );
    }
    if (!probe.passedExpectation) {
      throw new Error(
        `探针回执 ${input.probeId} 未满足预期退出码 (expect=${probe.expectExit}, actual=${probe.exitCode}), 不可核销为 VERIFIED_SAFE`,
      );
    }
  } else if (input.verdict === 'DEFERRED') {
    if (!input.upgradeTrigger || input.upgradeTrigger.trim().length < 4) {
      throw new Error(
        'DEFERRED (Tier 3 暂缓池) 必须提供非空 --upgrade-trigger 说明升级触发条件',
      );
    }
  } else if (input.verdict === 'WONTFIX') {
    if (!input.counterEvidence || input.counterEvidence.trim().length < 4) {
      throw new Error(
        'WONTFIX (Tier 4 排除表) 必须提供非空 --counter-evidence 说明「提供了会导致什么问题」',
      );
    }
  }

  const disposition: SurfaceDisposition = {
    surfaceId: surface.id,
    file: surface.file,
    category: surface.category,
    verdict: input.verdict,
    reason: input.reason,
    probeId: input.probeId,
    upgradeTrigger: input.upgradeTrigger,
    counterEvidence: input.counterEvidence,
    fileSha256AtDecision: sha256File(resolve(input.repoRoot, surface.file)),
    recordedAt: new Date().toISOString(),
  };

  round.dispositions[surface.id] = disposition;
  saveRoundState(input.repoRoot, safeTarget, round);

  const remainingOpenCount = round.surfaces.filter(
    (s) => round.dispositions[s.id] === undefined,
  ).length;
  return {
    ok: true,
    roundId: round.roundId,
    disposition,
    remainingOpenCount,
  };
}
