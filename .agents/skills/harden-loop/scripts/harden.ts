/**
 * harden-loop 主命令行入口 (单源 CLI 契约 + 严格旗标守卫 + 干净错误收口)。
 */
import { CLI_BOOLEAN_FLAGS, CLI_COMMAND_SPECS } from './cli-contract.ts';
import { runEvaluateCommand, runRecoverCommand } from './evaluator.ts';
import { resolveRepoRoot } from './fs-guard.ts';
import {
  runBeginRoundCommand,
  runCloseRoundCommand,
  runReportCommand,
  runScanCommand,
  runStatusCommand,
} from './planner.ts';
import { runDisposeSurface, runRecordProbe } from './probe-runner.ts';

function formatUsage(cmd: string): string {
  const spec = CLI_COMMAND_SPECS[cmd];
  if (spec === undefined) {
    return `可用命令: ${Object.keys(CLI_COMMAND_SPECS).join(' | ')}`;
  }
  const req = spec.required.map((f) => `${f} <val>`).join(' ');
  const opt = spec.optional
    .map((f) => (CLI_BOOLEAN_FLAGS.has(f) ? `[${f}]` : `[${f} <val>]`))
    .join(' ');
  return `用法: harden.ts ${cmd} ${req} ${opt}`.trim();
}

function formatHelp(cmd?: string): string {
  if (cmd !== undefined && CLI_COMMAND_SPECS[cmd] !== undefined) {
    const spec = CLI_COMMAND_SPECS[cmd]!;
    return `${formatUsage(cmd)}\n说明: ${spec.summary}\n`;
  }
  const lines = [
    '用法: bun .agents/skills/harden-loop/scripts/harden.ts <command> [options]  (--help / -h 查看帮助)',
    '',
    '可用命令:',
  ];
  for (const [name, spec] of Object.entries(CLI_COMMAND_SPECS)) {
    lines.push(`  ${name.padEnd(18)} ${spec.summary}`);
  }
  return `${lines.join('\n')}\n`;
}

function maybeHandleHelp(cmd: string, rest: readonly string[]): boolean {
  if (cmd === '--help' || cmd === '-h' || cmd === 'help') {
    const target = rest[0];
    process.stdout.write(
      formatHelp(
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
    process.stdout.write(formatHelp(cmd));
    return true;
  }
  return false;
}

class UsageError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'UsageError';
  }
}

function parseValidatedFlags(
  cmd: string,
  argv: readonly string[],
): { values: Map<string, string>; flags: Set<string> } {
  const spec = CLI_COMMAND_SPECS[cmd];
  if (spec === undefined) {
    throw new UsageError(`未知命令: "${cmd}"\n${formatUsage('')}`);
  }
  const allowed = new Set([...spec.required, ...spec.optional]);
  const values = new Map<string, string>();
  const flags = new Set<string>();

  for (let i = 0; i < argv.length;) {
    const token = argv[i]!;
    if (!allowed.has(token)) {
      const label = token.startsWith('-') ? '未知参数旗标' : '多余位置参数';
      throw new UsageError(`${label}: ${token}\n${formatUsage(cmd)}`);
    }
    if (CLI_BOOLEAN_FLAGS.has(token)) {
      flags.add(token);
      i += 1;
      continue;
    }
    if (values.has(token)) {
      throw new UsageError(`参数 ${token} 不允许重复传入\n${formatUsage(cmd)}`);
    }
    const val = argv[i + 1];
    if (val === undefined || val.startsWith('--') || val.trim() === '') {
      throw new UsageError(
        `参数错误: ${token} 缺少有效非空取值\n${formatUsage(cmd)}`,
      );
    }
    values.set(token, val.trim());
    i += 2;
  }

  for (const req of spec.required) {
    if (!values.has(req)) {
      throw new UsageError(`缺少必填参数 ${req}\n${formatUsage(cmd)}`);
    }
  }
  return { values, flags };
}

function parsePositiveInt(
  raw: string | undefined,
  flag: string,
): number | undefined {
  if (raw === undefined) return undefined;
  if (!/^[1-9]\d*$/.test(raw)) {
    throw new UsageError(`参数错误: ${flag} 需要正整数, 收到 "${raw}"`);
  }
  return Number.parseInt(raw, 10);
}

function splitCsv(raw: string | undefined): string[] {
  if (raw === undefined || raw.trim() === '') return [];
  return raw
    .split(',')
    .map((s) => s.trim())
    .filter((s) => s.length > 0);
}

function writeJson(data: unknown): void {
  process.stdout.write(`${JSON.stringify(data, null, 2)}\n`);
}

function dispatch(
  cmd: string,
  values: ReadonlyMap<string, string>,
  flags: ReadonlySet<string>,
): void {
  const repoRoot = resolveRepoRoot(values.get('--repo'));
  const target = values.get('--target')!;

  if (cmd === 'status') {
    writeJson(
      runStatusCommand(
        repoRoot,
        target,
        parsePositiveInt(values.get('--max-rounds'), '--max-rounds'),
      ),
    );
    return;
  }
  if (cmd === 'scan') {
    writeJson(
      runScanCommand(repoRoot, target, {
        sliceIndex: parsePositiveInt(values.get('--slice'), '--slice'),
        includeCoverage: !flags.has('--no-coverage'),
        includeCliFuzz: !flags.has('--no-cli-fuzz'),
      }),
    );
    return;
  }
  if (cmd === 'begin-round') {
    writeJson(
      runBeginRoundCommand(repoRoot, target, {
        sliceIndex: parsePositiveInt(values.get('--slice'), '--slice'),
        maxRounds: parsePositiveInt(values.get('--max-rounds'), '--max-rounds'),
        includeCoverage: !flags.has('--no-coverage'),
        includeCliFuzz: !flags.has('--no-cli-fuzz'),
      }),
    );
    return;
  }
  if (cmd === 'record-probe') {
    const expRaw = values.get('--expect-exit') ?? '0';
    if (expRaw !== '0' && expRaw !== 'nonzero' && expRaw !== 'any') {
      throw new UsageError(
        `不支持的 --expect-exit "${expRaw}", 仅允许 0 | nonzero | any`,
      );
    }
    writeJson(
      runRecordProbe({
        repoRoot,
        targetRel: target,
        roundId: values.get('--round')!,
        surfaceIds: splitCsv(values.get('--surface')),
        cmd: values.get('--cmd'),
        scriptPath: values.get('--script'),
        expectExit: expRaw,
        note: values.get('--note') ?? '',
      }),
    );
    return;
  }
  if (cmd === 'dispose-surface') {
    const verdictRaw = values.get('--verdict')!;
    if (
      verdictRaw !== 'VERIFIED_SAFE' &&
      verdictRaw !== 'DEFERRED' &&
      verdictRaw !== 'WONTFIX'
    ) {
      throw new UsageError(
        `不支持的 --verdict "${verdictRaw}", 仅允许 VERIFIED_SAFE | DEFERRED | WONTFIX`,
      );
    }
    writeJson(
      runDisposeSurface({
        repoRoot,
        targetRel: target,
        roundId: values.get('--round')!,
        surfaceId: values.get('--surface')!,
        verdict: verdictRaw,
        reason: values.get('--reason')!,
        probeId: values.get('--probe'),
        upgradeTrigger: values.get('--upgrade-trigger'),
        counterEvidence: values.get('--counter-evidence'),
      }),
    );
    return;
  }
  if (cmd === 'evaluate') {
    const res = runEvaluateCommand({
      repoRoot,
      targetRel: target,
      roundId: values.get('--round')!,
      summary: values.get('--summary')!,
      surfaceIds: splitCsv(values.get('--surfaces')),
      allowNoRedTest: flags.has('--allow-no-red-test'),
      noCommit: flags.has('--no-commit'),
      commitMessage: values.get('--commit-message'),
      autoRevert: flags.has('--auto-revert'),
    });
    writeJson(res);
    if (!res.ok) process.exit(1);
    return;
  }
  if (cmd === 'close-round') {
    writeJson(
      runCloseRoundCommand(
        repoRoot,
        target,
        values.get('--round')!,
        values.get('--note')!,
      ),
    );
    return;
  }
  if (cmd === 'recover') {
    writeJson(runRecoverCommand(repoRoot, target, values.get('--round')));
    return;
  }
  if (cmd === 'report') {
    writeJson(runReportCommand(repoRoot, target));
  }
}

function main(): void {
  try {
    const [cmd = '', ...rest] = process.argv.slice(2);
    if (maybeHandleHelp(cmd, rest)) return;
    const { values, flags } = parseValidatedFlags(cmd, rest);
    dispatch(cmd, values, flags);
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    process.stderr.write(`${msg}\n`);
    process.exit(err instanceof UsageError ? 2 : 1);
  }
}

if (import.meta.main) main();
