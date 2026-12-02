/**
 * `@iyowei/sweep-cli` 结构化 JSON 输出与错误格式化原语 (面向脚本与 AI Agent)。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import {
  isWithinDir,
  runSelfUninstall,
  runSelfUpdate,
} from '@iyowei/cli-updater';
import type { SweepPlan, SweepReport, SweepSummary } from '@iyowei/sweep';
import type { ColorChannels } from '@iyowei/tty-color';

import { localizePlanTrailer, localizeSweepReason } from './i18n-messages.ts';
import { abortedUnattemptedCount, toExecuteEntry } from './outcome.ts';
import { neutralLine, render, sanitizeOutputLine } from './render.ts';

export async function runSweepUpdaterSubcommand(ctx: {
  command: 'update' | 'uninstall';
  args: readonly string[];
  json: boolean;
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

export function formatSweepErrorJson(code: string, message: string): string {
  return JSON.stringify({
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
        `${JSON.stringify({
          ok: false,
          error: {
            code: 'BATCH_REJECTED',
            message: msg,
            rejected: rejected.map((item) => ({
              target: item.target,
              message: localizeSweepReason(item.message, locale),
            })),
          },
        })}\n`,
      );
      return 1;
    }
    warn(msg);
    for (const item of rejected) {
      const reason = localizeSweepReason(item.message, locale);
      process.stderr.write(
        `${neutralLine(sanitizeOutputLine(`${item.target} (${reason})`), stderrColor)}\n`,
      );
    }
    return 1;
  }

  if (json) {
    print(formatSweepRunJson(report, summary, collectedWarnings, locale));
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
      trailer: localizePlanTrailer(report.plan.trailer, locale),
      locale,
    }),
  );

  if (report.removal?.aborted !== undefined) {
    const unattempted = abortedUnattemptedCount(report, summary);
    const reason = localizeSweepReason(report.removal.aborted.message, locale);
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
  locale: Locale,
): string {
  const totalBytes = plan.entries.reduce(
    (sum, entry) => sum + (entry.bytes ?? 0),
    0,
  );
  return JSON.stringify(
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
        ...(e.kindReason !== undefined
          ? { kindReason: localizeSweepReason(e.kindReason, locale) }
          : {}),
        bytes: e.bytes ?? null,
        ...(e.unmeasuredReason !== undefined
          ? {
              unmeasuredReason: localizeSweepReason(e.unmeasuredReason, locale),
            }
          : {}),
        ...(e.crossDevice !== undefined ? { crossDevice: e.crossDevice } : {}),
        inBatch: e.inBatch,
      })),
      trailer: localizePlanTrailer(plan.trailer, locale) ?? [],
      warnings,
    },
    null,
    2,
  );
}

export function formatSweepRunJson(
  report: SweepReport,
  summary: SweepSummary,
  warnings: readonly string[],
  locale: Locale,
): string {
  return JSON.stringify(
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
        ? {
            aborted: {
              ...report.removal.aborted,
              message: localizeSweepReason(
                report.removal.aborted.message,
                locale,
              ),
            },
          }
        : {}),
      warnings,
    },
    null,
    2,
  );
}
