/**
 * `rim baseline list|diff|prune` 子命令执行与渲染 (`baseline-cmd.ts`)。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import { paintSgr } from '@iyowei/cli-tty';
import {
  computeBaselineDiff,
  listBaselineHosts,
  loadBaselineHistory,
  pruneBaselineHistory,
} from '@iyowei/rim';

import type { BaselineAction } from './args.ts';

export interface BaselineCommandOptions {
  readonly action?: BaselineAction;
  readonly target?: string;
  readonly keep?: number;
  readonly json: boolean;
  readonly color: boolean;
  readonly locale: Locale;
  readonly cacheDir?: string;
  readonly out: (line: string) => void;
  readonly err: (line: string) => void;
}

function emitErr(
  opts: BaselineCommandOptions,
  code: string,
  message: string,
): number {
  if (opts.json) {
    opts.err(JSON.stringify({ ok: false, error: { code, message } }));
  } else {
    opts.err(
      opts.color ? `${paintSgr('✗', '1;31', true)} ${message}` : message,
    );
  }
  return 1;
}

function paintPassedFlag(
  passed: boolean | null | undefined,
  color: boolean,
): string {
  if (passed === true) return paintSgr('PASS', '1;32', color);
  if (passed === false) return paintSgr('FAIL', '1;31', color);
  return '-';
}

function paintDeltaTag(direction: string, color: boolean): string {
  if (direction === 'improved') return paintSgr('▲', '1;32', color);
  if (direction === 'regressed') return paintSgr('▼', '1;31', color);
  return paintSgr('=', '2', color);
}

/** 执行 `rim baseline list | diff | prune` */
export function runBaselineCommand(opts: BaselineCommandOptions): number {
  const action = opts.action ?? 'list';
  const { locale, json, color, out } = opts;
  const cacheOpts = { cacheDir: opts.cacheDir, locale };

  if (action === 'list') {
    const hosts = listBaselineHosts({ cacheDir: opts.cacheDir });
    if (json) {
      out(JSON.stringify({ ok: true, hosts }, null, 2));
      return 0;
    }
    if (hosts.length === 0) {
      out(
        t(
          locale,
          '暂无已保存的基线记录 (运行审计时附加 --save-baseline 自动存档)。',
          'No saved baselines yet (pass --save-baseline when running an audit).',
        ),
      );
      return 0;
    }
    const lines = [paintSgr('rim baseline list', '1;36', color)];
    for (const h of hosts) {
      const st = paintPassedFlag(h.latestPassed, color);
      const commitTag =
        h.latestGitCommit !== undefined && h.latestGitCommit !== null
          ? `  ${h.latestGitCommit.slice(0, 7)}`
          : '';
      lines.push(
        `  ${h.host.padEnd(28)} ${String(h.entries).padStart(3)} ${t(locale, '条', 'runs')}  ${st}  ${h.latestTimestamp ?? '-'}${commitTag}`,
      );
    }
    out(lines.join('\n'));
    return 0;
  }

  if (action === 'diff') {
    const target =
      opts.target ?? listBaselineHosts({ cacheDir: opts.cacheDir })[0]?.host;
    if (target === undefined) {
      return emitErr(
        opts,
        'BASELINE_NOT_FOUND',
        t(
          locale,
          '未指定域名且当前无已保存基线记录',
          'No host specified and no saved baselines found',
        ),
      );
    }
    const history = loadBaselineHistory(target, cacheOpts);
    if (history.length < 2) {
      return emitErr(
        opts,
        'BASELINE_INSUFFICIENT',
        t(
          locale,
          `域名 ${target} 仅有 ${history.length} 条基线, 至少需要 2 条才可对比`,
          `Host ${target} has only ${history.length} baseline entry; need at least 2 to diff`,
        ),
      );
    }
    const previous = history[history.length - 2]!;
    const current = history[history.length - 1]!;
    const diff = computeBaselineDiff(previous, current);
    if (json) {
      out(JSON.stringify({ ok: true, diff }, null, 2));
      return 0;
    }
    const commitSuffix =
      diff.previousGitCommit || diff.currentGitCommit
        ? ` · commit ${diff.previousGitCommit?.slice(0, 7) ?? '-'} -> ${diff.currentGitCommit?.slice(0, 7) ?? '-'}`
        : '';
    const lines = [
      paintSgr(`rim baseline diff (${diff.host})`, '1;36', color),
      `  ${diff.previousTimestamp} -> ${diff.currentTimestamp}${commitSuffix}`,
    ];
    for (const d of diff.deltas) {
      const sign =
        d.delta !== null && d.delta > 0
          ? `+${d.delta}`
          : String(d.delta ?? '-');
      const tag = paintDeltaTag(d.direction, color);
      lines.push(
        `  ${tag} ${d.metric.padEnd(24)} ${String(d.before ?? '-')}${d.unit} -> ${String(d.after ?? '-')}${d.unit} (${sign}${d.delta !== null ? d.unit : ''})`,
      );
    }
    out(lines.join('\n'));
    return 0;
  }

  // prune
  const target = opts.target;
  const keep = opts.keep ?? 10;
  if (target === undefined) {
    const hosts = listBaselineHosts({ cacheDir: opts.cacheDir });
    const results = hosts.map((h) =>
      pruneBaselineHistory(h.host, keep, cacheOpts),
    );
    if (json) {
      out(JSON.stringify({ ok: true, keep, results }, null, 2));
      return 0;
    }
    out(
      t(
        locale,
        `✓ 已裁剪 ${results.length} 个域名的基线历史 (保留最新 ${keep} 条)`,
        `✓ Pruned ${results.length} host baseline histories (kept latest ${keep})`,
      ),
    );
    return 0;
  }

  const pruned = pruneBaselineHistory(target, keep, cacheOpts);
  if (json) {
    out(JSON.stringify({ ok: true, keep, result: pruned }, null, 2));
    return 0;
  }
  out(
    t(
      locale,
      `✓ ${pruned.host}: 基线记录 ${pruned.before} -> ${pruned.after} 条`,
      `✓ ${pruned.host}: baseline entries ${pruned.before} -> ${pruned.after}`,
    ),
  );
  return 0;
}
