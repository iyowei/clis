/**
 * CLI 参数严格解析、未知旗标防线、路径安全围栏、仓库根查找与多签名平衡拆分助手。
 */
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { scanWorkspace } from './analyzer.ts';
import { CLI_BOOLEAN_FLAGS, CLI_COMMAND_SPECS } from './cli-contract.ts';
import { assertInsideRepo } from './fs-utils.ts';
import {
  checkpointFilePath,
  getLastScanPath,
  loadCheckpoint,
  loadLedger,
} from './ledger.ts';
import type { RoundCheckpoint, ScanReport } from './types.ts';

export { assertInsideRepo };

export function formatCliUsage(cmd: string): string {
  const spec = CLI_COMMAND_SPECS[cmd];
  if (spec === undefined) {
    return `可用命令: ${Object.keys(CLI_COMMAND_SPECS).join(' | ')}`;
  }
  const req = spec.required.map((f) => `${f} <val>`).join(' ');
  const opt = spec.optional.map((f) => `[${f}]`).join(' ');
  return `用法: ${cmd} ${req} ${opt}`.trim();
}

export function formatCliHelp(cmd?: string): string {
  if (cmd !== undefined && CLI_COMMAND_SPECS[cmd] !== undefined) {
    const spec = CLI_COMMAND_SPECS[cmd]!;
    return `${formatCliUsage(cmd)}\n说明: ${spec.summary}\n`;
  }
  const lines = [
    '用法: extract-loop.ts <command> [options]  (可用 --help / -h 查看帮助)',
    '',
    '可用命令:',
  ];
  for (const [name, spec] of Object.entries(CLI_COMMAND_SPECS)) {
    lines.push(`  ${name.padEnd(18)} ${spec.summary}`);
  }
  return `${lines.join('\n')}\n`;
}

/** 处理顶层或子命令级 --help / -h (命中时写 stdout 并返回 true) */
export function maybeHandleHelp(cmd: string, rest: readonly string[]): boolean {
  if (cmd === '--help' || cmd === '-h' || cmd === 'help') {
    const target = rest[0];
    process.stdout.write(
      formatCliHelp(
        target !== undefined && CLI_COMMAND_SPECS[target] !== undefined
          ? target
          : undefined,
      ),
    );
    return true;
  }
  if (
    CLI_COMMAND_SPECS[cmd] !== undefined &&
    (rest.includes('--help') || rest.includes('-h'))
  ) {
    process.stdout.write(formatCliHelp(cmd));
    return true;
  }
  return false;
}

/** 只读检查当前仓库活跃轮次锁、检查点备份清单与孤儿锁状态 */
export function inspectRoundStatus(repoRoot: string): {
  schemaVersion: number;
  repoRoot: string;
  roundsExecuted: number;
  hasActiveRound: boolean;
  activeRoundId: string | null;
  checkpointMissing: boolean;
  checkpoint: {
    roundId: string;
    mode: 'extract' | 'reabsorb' | 'residue';
    roundNumber: number;
    candidatePkgName: string;
    candidateDir: string;
    reabsorbInto: string | null;
    startedAt: string;
    backedUpFiles: string[];
  } | null;
} {
  const ledger = loadLedger(repoRoot);
  const absRoot = resolve(repoRoot);
  const activeId = ledger.activeRoundId;
  const base = {
    schemaVersion: 1,
    repoRoot: absRoot,
    roundsExecuted: ledger.roundsExecuted,
  };
  if (activeId === undefined) {
    return {
      ...base,
      hasActiveRound: false,
      activeRoundId: null,
      checkpointMissing: false,
      checkpoint: null,
    };
  }
  const cpPath = checkpointFilePath(repoRoot, activeId);
  if (!existsSync(cpPath)) {
    return {
      ...base,
      hasActiveRound: true,
      activeRoundId: activeId,
      checkpointMissing: true,
      checkpoint: null,
    };
  }
  const cp = loadCheckpoint(repoRoot, activeId);
  if (cp.committed === true || cp.rolledBack === true) {
    return {
      ...base,
      hasActiveRound: false,
      activeRoundId: null,
      checkpointMissing: false,
      checkpoint: null,
    };
  }
  return {
    ...base,
    hasActiveRound: true,
    activeRoundId: cp.roundId,
    checkpointMissing: false,
    checkpoint: {
      roundId: cp.roundId,
      mode: cp.mode,
      roundNumber: cp.roundNumber,
      candidatePkgName: cp.candidatePkgName,
      candidateDir: cp.candidateDir,
      reabsorbInto: cp.reabsorbInto ?? null,
      startedAt: cp.startedAt,
      backedUpFiles: cp.backups.map((b) => b.relPath).sort(),
    },
  };
}

/** 基于 CLI_COMMAND_SPECS[cmd] 统一拦截未知 --* 旗标、多余位置参数与带值旗标漏值 */
export function assertValidCliFlags(
  cmd: string,
  argv: readonly string[],
): void {
  const spec = CLI_COMMAND_SPECS[cmd];
  if (spec === undefined) {
    process.stderr.write(`${formatCliUsage('')}\n`);
    process.exit(2);
  }
  const allowed = new Set([...spec.required, ...spec.optional]);
  for (let i = 0; i < argv.length;) {
    const token = argv[i]!;
    if (!allowed.has(token)) {
      const label = token.startsWith('-') ? '未知参数旗标' : '多余位置参数';
      process.stderr.write(`${label}: ${token}\n${formatCliUsage(cmd)}\n`);
      process.exit(2);
    }
    if (CLI_BOOLEAN_FLAGS.has(token)) {
      i += 1;
      continue;
    }
    const val = argv[i + 1];
    if (val === undefined || val.startsWith('--')) {
      process.stderr.write(
        `参数错误: ${token} 缺少有效取值\n${formatCliUsage(cmd)}\n`,
      );
      process.exit(2);
    }
    i += 2;
  }
}

function loadCheckpointOrExit(
  repoRoot: string,
  roundId: string,
): RoundCheckpoint {
  try {
    return loadCheckpoint(repoRoot, roundId);
  } catch (err) {
    process.stderr.write(
      `${err instanceof Error ? err.message : String(err)}\n`,
    );
    process.exit(1);
  }
}

export function assertRoundCheckpointMatch(
  repoRoot: string,
  roundId: string,
  opts: {
    expectedMode?: 'extract' | 'reabsorb' | 'residue';
    expectedDir?: string;
    expectedPkgName?: string;
  },
): 'extract' | 'reabsorb' | 'residue' {
  const cp = loadCheckpointOrExit(repoRoot, roundId);
  if (cp.committed === true || cp.rolledBack === true) {
    process.stderr.write(`轮次 ${roundId} 已结束 (committed/rolledBack)\n`);
    process.exit(1);
  }
  if (opts.expectedDir !== undefined && cp.candidateDir !== opts.expectedDir) {
    process.stderr.write(
      `轮次 ${roundId} 绑定目录 (${cp.candidateDir}) 与 --dir (${opts.expectedDir}) 不一致\n`,
    );
    process.exit(1);
  }
  if (opts.expectedMode !== undefined && cp.mode !== opts.expectedMode) {
    process.stderr.write(
      `活跃轮次 ${roundId} 模式 (${cp.mode}) 与提交参数 --mode ${opts.expectedMode} 不一致\n`,
    );
    process.exit(1);
  }
  if (
    opts.expectedPkgName !== undefined &&
    cp.mode !== 'residue' &&
    cp.candidatePkgName !== opts.expectedPkgName
  ) {
    process.stderr.write(
      `活跃轮次 ${roundId} 目标包 (${cp.candidatePkgName}) 与 --name ${opts.expectedPkgName} 不一致\n`,
    );
    process.exit(1);
  }
  return cp.mode;
}

/** 校验 verify-reabsorb 显式 --round 或活跃轮次检查点的 reabsorbInto / 目标目录一致性 */
export function assertReabsorbCheckpointMatch(
  repoRoot: string,
  opts: {
    roundId?: string;
    expectedPkgName: string;
    expectedDir: string;
    intoPath?: string;
  },
): void {
  let targetRoundId = opts.roundId;
  if (targetRoundId === undefined) {
    const ledger = loadLedger(repoRoot);
    if (ledger.activeRoundId === undefined) return;
    let activeCp: RoundCheckpoint;
    try {
      activeCp = loadCheckpoint(repoRoot, ledger.activeRoundId);
    } catch {
      return;
    }
    if (activeCp.committed === true || activeCp.rolledBack === true) return;
    targetRoundId = ledger.activeRoundId;
  }

  assertRoundCheckpointMatch(repoRoot, targetRoundId, {
    expectedMode: 'reabsorb',
    expectedDir: opts.expectedDir,
    expectedPkgName: opts.expectedPkgName,
  });
  const cp = loadCheckpointOrExit(repoRoot, targetRoundId);
  if (cp.reabsorbInto !== undefined && cp.reabsorbInto !== opts.intoPath) {
    process.stderr.write(
      `轮次 ${targetRoundId} 记录的 reabsorbInto (${cp.reabsorbInto}) 与 --into (${opts.intoPath ?? '未传'}) 不一致\n`,
    );
    process.exit(1);
  }
}

const SCRIPT_DIR = dirname(fileURLToPath(import.meta.url));

/** 严格读取旗标值: 若后续缺失或紧接着另一个 --flag 则视同缺失, 防止参数错位吞并 */
export function getFlag(
  argv: readonly string[],
  name: string,
): string | undefined {
  const idx = argv.indexOf(name);
  if (idx < 0) return undefined;
  const val = argv[idx + 1];
  if (val === undefined || val.startsWith('--')) return undefined;
  return val;
}

export function hasFlag(argv: readonly string[], name: string): boolean {
  return argv.includes(name);
}

export function splitCsv(raw: string | undefined): string[] {
  if (raw === undefined || raw.trim() === '') return [];
  return raw
    .split(',')
    .map((s) => s.trim())
    .filter((s) => s.length > 0);
}

/** 平衡括号拆分多签名 (支持多次传 --signatures、分号/竖线或括号外顶层逗号) */
export function collectSignatureArgs(argv: readonly string[]): string[] {
  const rawChunks: string[] = [];
  for (let i = 0; i < argv.length; i += 1) {
    if (argv[i] === '--signatures') {
      const val = argv[i + 1];
      if (val !== undefined && !val.startsWith('--')) rawChunks.push(val);
    }
  }
  const out: string[] = [];
  for (const chunk of rawChunks) {
    let cur = '';
    let depth = 0;
    for (const ch of chunk) {
      if (ch === '(' || ch === '<' || ch === '{' || ch === '[') depth += 1;
      else if (ch === ')' || ch === '>' || ch === '}' || ch === ']') {
        depth = Math.max(0, depth - 1);
      }
      if (depth === 0 && (ch === ';' || ch === '|' || ch === ',')) {
        if (cur.trim().length > 0) out.push(cur.trim());
        cur = '';
      } else {
        cur += ch;
      }
    }
    if (cur.trim().length > 0) out.push(cur.trim());
  }
  return out;
}

export function writeOut(data: unknown): void {
  process.stdout.write(`${JSON.stringify(data, null, 2)}\n`);
}

/** 严格校验显式传入的非负整数旗标, 拒绝负数或非数字输入 */
export function parseStrictNonNegativeInt(
  argv: readonly string[],
  flag: string,
  envKey?: string,
): number | undefined {
  const idx = argv.indexOf(flag);
  let raw: string | undefined;
  if (idx >= 0) {
    raw = getFlag(argv, flag);
    if (raw === undefined) {
      process.stderr.write(`参数错误: ${flag} 缺少非负整数值\n`);
      process.exit(2);
    }
  } else if (envKey !== undefined) {
    const envVal = process.env[envKey];
    if (envVal !== undefined && envVal.trim() !== '') raw = envVal.trim();
  }
  if (raw === undefined) return undefined;
  if (!/^\d+$/.test(raw.trim())) {
    process.stderr.write(`参数错误: ${flag} 需要非负整数, 收到 "${raw}"\n`);
    process.exit(2);
  }
  return Number.parseInt(raw.trim(), 10);
}

export function resolveRepoRoot(argv: readonly string[]): string {
  const explicit = getFlag(argv, '--repo');
  if (explicit !== undefined && explicit.trim() !== '') {
    return resolve(explicit.trim());
  }
  let cur = resolve(process.cwd());
  for (let i = 0; i < 8; i += 1) {
    const pkgPath = join(cur, 'package.json');
    if (existsSync(pkgPath)) {
      try {
        const parsed = JSON.parse(readFileSync(pkgPath, 'utf8')) as {
          workspaces?: unknown;
        };
        const hasWorkspaces =
          Array.isArray(parsed.workspaces) ||
          (parsed.workspaces !== null &&
            typeof parsed.workspaces === 'object' &&
            Array.isArray(
              (parsed.workspaces as Record<string, unknown>).packages,
            ));
        if (hasWorkspaces) return cur;
      } catch {
        // 忽略无效清单继续向上定位
      }
    }
    const parent = dirname(cur);
    if (parent === cur) break;
    cur = parent;
  }
  return resolve(SCRIPT_DIR, '../../../..');
}

export function saveLastScanToTmp(
  repoRoot: string,
  report: ScanReport,
): string {
  const outPath = getLastScanPath(repoRoot);
  mkdirSync(dirname(outPath), { recursive: true });
  writeFileSync(outPath, `${JSON.stringify(report, null, 2)}\n`, 'utf8');
  return outPath;
}

export function loadCachedOrScan(repoRoot: string): ScanReport {
  const cachedPath = getLastScanPath(repoRoot);
  if (existsSync(cachedPath)) {
    try {
      const cached = JSON.parse(readFileSync(cachedPath, 'utf8')) as ScanReport;
      if (resolve(cached.repoRoot) === resolve(repoRoot)) return cached;
    } catch {
      // 缓存损坏回退现场扫仓
    }
  }
  return scanWorkspace(repoRoot, loadLedger(repoRoot));
}

function runStepOrExit(
  repoRoot: string,
  phaseLabel: string,
  args: readonly string[],
): void {
  const ci = spawnSync('bun', args, {
    cwd: repoRoot,
    timeout: 300_000,
    stdio: ['ignore', 'inherit', 'inherit'],
  });
  if (ci.status !== 0) {
    const errDetail = ci.error?.message ? ` (${ci.error.message})` : '';
    process.stderr.write(
      `\n${phaseLabel}: bun ${args.join(' ')} 退出码 ${ci.status ?? 1}${errDetail}\n`,
    );
    process.exit(ci.status ?? 1);
  }
}

export function runWorkspaceCiVerify(
  repoRoot: string,
  phaseLabel: string,
): void {
  if (existsSync(join(repoRoot, 'scripts/ci.ts'))) {
    runStepOrExit(repoRoot, phaseLabel, ['scripts/ci.ts', '--verify']);
    return;
  }
  const rootPkgPath = join(repoRoot, 'package.json');
  if (!existsSync(rootPkgPath)) return;
  let scripts: Record<string, unknown> = {};
  try {
    const raw = JSON.parse(readFileSync(rootPkgPath, 'utf8')) as {
      scripts?: unknown;
    };
    if (
      raw.scripts !== null &&
      typeof raw.scripts === 'object' &&
      !Array.isArray(raw.scripts)
    ) {
      scripts = raw.scripts as Record<string, unknown>;
    }
  } catch {
    return;
  }
  if (typeof scripts.ci === 'string') {
    runStepOrExit(repoRoot, phaseLabel, ['run', 'ci']);
    return;
  }
  const fallbackOrder = ['typecheck', 'build', 'test'].filter(
    (name) => typeof scripts[name] === 'string',
  );
  if (fallbackOrder.length === 0) {
    process.stderr.write(
      `${phaseLabel}: 未发现 scripts/ci.ts 或根 package.json ci/typecheck/build/test 脚本, 跳过自动 CI\n`,
    );
    return;
  }
  for (const scriptName of fallbackOrder) {
    runStepOrExit(repoRoot, phaseLabel, ['run', scriptName]);
  }
}
