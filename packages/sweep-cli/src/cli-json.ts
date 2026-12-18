/**
 * `@iyowei/sweep-cli` 结构化 JSON 输出与错误格式化原语 (面向脚本与 AI Agent)。
 */
import {
  type Locale,
  runLangCommand,
  scopeValueFlagsForSubcommand,
  stripLangArgs,
  t,
} from '@iyowei/cli-i18n';
import type { ColorChannels } from '@iyowei/cli-tty';
import {
  UNINSTALL_VALUE_FLAGS,
  UPDATE_VALUE_FLAGS,
  isWithinDir,
  runSelfUninstall,
  runSelfUpdate,
} from '@iyowei/cli-updater';
import type { SweepPlan, SweepReport, SweepSummary } from '@iyowei/sweep';

import { abortedUnattemptedCount, toExecuteEntry } from './outcome.ts';
import { neutralLine, render, sanitizeOutputLine } from './render.ts';

export function resolveSweepValueFlags(
  argv: readonly string[],
): ReadonlySet<string> {
  return scopeValueFlagsForSubcommand(argv, {
    rootFlags: ['--exclude', '--include', '--config'],
    updateFlags: [...UPDATE_VALUE_FLAGS],
    uninstallFlags: [...UNINSTALL_VALUE_FLAGS],
  });
}

export function detectSweepRawJson(
  argv: readonly string[],
  valueFlags: ReadonlySet<string>,
): boolean {
  let expectValue = false;
  for (let i = 0; i < argv.length; i += 1) {
    const tok = argv[i]!;
    if (expectValue) {
      expectValue = false;
      if (tok === '--json') return true;
      if (tok === '--' || !tok.startsWith('-')) continue;
    }
    if (tok === '--') break;
    if (tok === '--json') return true;
    if (valueFlags.has(tok)) expectValue = true;
  }
  return false;
}

export function runSweepLangSubcommand(ctx: {
  args: readonly string[];
  flag?: 'system' | 'en' | 'zh';
  json: boolean;
  locale: Locale;
  systemLocale?: Locale;
  colors: ColorChannels;
  home: string;
  print: (line: string) => void;
  warnLine: (line: string) => void;
  emitErr: (line: string, code?: string) => void;
}): number {
  const stripped = stripLangArgs(ctx.args, {
    fallbackLocale: ctx.locale,
    systemLocale: ctx.systemLocale,
  });
  if (stripped.error !== undefined) {
    ctx.emitErr(stripped.error, 'INVALID_ARGUMENT');
    return 1;
  }
  return runLangCommand({
    toolName: 'sweep',
    binName: 'sweep',
    docsUrl: 'https://github.com/iyowei/clis/tree/main/packages/sweep-cli',
    argv: stripped.argv,
    flag: stripped.lang ?? ctx.flag,
    supportsJson: true,
    json: ctx.json,
    color: ctx.colors,
    out: ctx.print,
    err: ctx.json
      ? (line) => process.stderr.write(`${line}\n`)
      : (line) => ctx.warnLine(line),
  });
}

export async function runSweepUpdaterSubcommand(ctx: {
  command: 'update' | 'uninstall';
  args: readonly string[];
  json: boolean;
  locale: Locale;
  entryMetaUrl: string;
  colors: ColorChannels;
}): Promise<number> {
  const docsUrl = 'https://github.com/iyowei/clis/tree/main/packages/sweep-cli';
  if (ctx.command === 'update') {
    return await runSelfUpdate({
      binName: 'sweep',
      toolName: 'sweep',
      docsUrl,
      entryMetaUrl: ctx.entryMetaUrl,
      argv: ctx.args,
      json: ctx.json,
      locale: ctx.locale,
      color: ctx.colors,
    });
  }
  return await runSelfUninstall({
    binName: 'sweep',
    toolName: 'sweep',
    docsUrl,
    entryMetaUrl: ctx.entryMetaUrl,
    argv: ctx.args,
    json: ctx.json,
    locale: ctx.locale,
    color: ctx.colors,
    hooks: {
      externalConfigNote: ({ configDir, locale }) => {
        const custom = process.env.SWEEP_CONFIG?.trim();
        if (!custom || isWithinDir(custom, configDir)) return null;
        return t(
          locale,
          `环境变量 SWEEP_CONFIG 指向外部文件 (${custom}), 默认不会删除`,
          `SWEEP_CONFIG points outside the config dir (${custom}); leaving it untouched`,
        );
      },
    },
  });
}

/**
 * CLI JSON 序列化统一出口: 额外转义 U+2028/U+2029 行分隔符, 防止原始行分隔符进入逐行消费面,
 * 同时保持 JSON.parse 往返语义等价。
 */
export function stringifyCliJson(value: unknown, space?: number): string {
  return JSON.stringify(value, null, space)
    .replaceAll('\u2028', '\\u2028')
    .replaceAll('\u2029', '\\u2029');
}

export function formatSweepErrorJson(code: string, message: string): string {
  return stringifyCliJson({
    ok: false,
    error: { code, message: sanitizeOutputLine(message) },
  });
}

export function emitSweepRunOutcome(ctx: {
  report: SweepReport;
  summary: SweepSummary;
  collectedWarnings: readonly string[];
  json: boolean;
  stdoutColor: boolean;
  stderrColor: boolean;
  home: string;
  notes: string[];
  runtime: string | undefined;
  locale: Locale;
  print: (line: string) => void;
  warn: (line: string) => void;
}): number {
  const {
    report,
    summary,
    collectedWarnings,
    json,
    stdoutColor,
    stderrColor,
    home,
    notes,
    runtime,
    locale,
    print,
    warn,
  } = ctx;

  if (report.status === 'rejected') {
    const rejected = report.validation?.rejected ?? [];
    const msg = t(
      locale,
      `整批拒绝: ${rejected.length} 个目标未通过安全闸, 未执行任何删除`,
      `Batch rejected: ${rejected.length} target(s) failed safety guard; nothing was deleted`,
    );
    if (json) {
      process.stderr.write(
        `${stringifyCliJson({
          ok: false,
          error: {
            code: 'BATCH_REJECTED',
            message: msg,
            rejected: rejected.map((item) => ({
              target: item.target,
              message: item.message,
            })),
          },
        })}\n`,
      );
      return 1;
    }
    warn(msg);
    for (const item of rejected) {
      process.stderr.write(
        `${neutralLine(sanitizeOutputLine(`${item.target} (${item.message})`), stderrColor)}\n`,
      );
    }
    return 1;
  }

  if (json) {
    print(formatSweepRunJson(report, summary, collectedWarnings));
    return summary.failed === 0 && summary.unprocessed === 0 && !summary.aborted
      ? 0
      : 1;
  }

  print(
    render({
      mode: 'execute',
      roots: report.plan.roots,
      entries: report.entries.map((e) => toExecuteEntry(e, locale)),
      color: stdoutColor,
      home,
      releasedBytes: report.releasedBytes,
      notes,
      runtime,
      trailer: report.plan.trailer,
      locale,
    }),
  );

  if (report.removal?.aborted !== undefined) {
    const unattempted = abortedUnattemptedCount(report, summary);
    const reason = report.removal.aborted.message;
    warn(t(locale, `整批中止: ${reason}`, `Batch aborted: ${reason}`));
    process.stderr.write(
      `${neutralLine(
        t(
          locale,
          `本轮未执行删除: ${unattempted} 处`,
          `Targets left untouched: ${unattempted}`,
        ),
        stderrColor,
      )}\n`,
    );
  }

  return summary.failed === 0 && summary.unprocessed === 0 && !summary.aborted
    ? 0
    : 1;
}

export function formatSweepPlanJson(
  plan: SweepPlan,
  warnings: readonly string[],
): string {
  const totalBytes = plan.entries.reduce(
    (sum, entry) => sum + (entry.bytes ?? 0),
    0,
  );
  return stringifyCliJson(
    {
      ok: true,
      mode: 'preview',
      roots: plan.roots,
      totalBytes,
      entries: plan.entries.map((e) => ({
        target: e.target,
        project: e.project,
        root: e.root,
        action: e.action,
        kind: e.kind,
        ...(e.kindReason !== undefined ? { kindReason: e.kindReason } : {}),
        bytes: e.bytes ?? null,
        ...(e.unmeasuredReason !== undefined
          ? { unmeasuredReason: e.unmeasuredReason }
          : {}),
        ...(e.crossDevice !== undefined ? { crossDevice: e.crossDevice } : {}),
        inBatch: e.inBatch,
        ...(e.skipReason !== undefined ? { skipReason: e.skipReason } : {}),
        ...(e.skipNote !== undefined ? { skipNote: e.skipNote } : {}),
      })),
      skipped: plan.skipped,
      trailer: plan.trailer ?? [],
      warnings,
    },
    2,
  );
}

export function formatSweepRunJson(
  report: SweepReport,
  summary: SweepSummary,
  warnings: readonly string[],
): string {
  return stringifyCliJson(
    {
      ok: summary.failed === 0 && summary.unprocessed === 0 && !summary.aborted,
      mode: 'execute',
      status: report.status,
      roots: report.plan.roots,
      releasedBytes: report.releasedBytes ?? null,
      summary,
      entries: report.entries.map((e) => ({
        target: e.target,
        project: e.project,
        action: e.action,
        bytes: e.bytes ?? null,
        outcome: e.outcome,
      })),
      ...(report.removal?.aborted !== undefined
        ? { aborted: report.removal.aborted }
        : {}),
      warnings,
    },
    2,
  );
}
