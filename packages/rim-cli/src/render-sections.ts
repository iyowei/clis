/**
 * `@iyowei/rim-cli` Lighthouse 与基线对比分段渲染子模块 (`render-sections.ts`)。
 */
import { type Locale, sanitizeCliText, t } from '@iyowei/cli-i18n';
import { paintSgr } from '@iyowei/cli-tty';
import type {
  BaselineDiffResult,
  LighthousePresetSummary,
  LighthouseSourceLocation,
} from '@iyowei/rim';

function p(text: string, code: string, color: boolean): string {
  return paintSgr(text, code, color);
}

function formatFindingTag(
  waived: boolean | undefined,
  score: number | null,
  locale: Locale,
): string {
  if (waived === true) return 'WAIVED';
  if (score === null) return t(locale, '提示', 'info');
  return String(Math.round(score * 100));
}

function paintDeltaDirection(direction: string, color: boolean): string {
  if (direction === 'improved') return p('▲', '1;32', color);
  if (direction === 'regressed') return p('▼', '1;31', color);
  return p('=', '2', color);
}

function formatScore(val: number | null | undefined, color: boolean): string {
  if (val === null || val === undefined) return p('N/A', '1;31', color);
  if (val >= 90) return p(String(val), '1;32', color);
  if (val >= 50) return p(String(val), '1;33', color);
  return p(String(val), '1;31', color);
}

function formatSourceLoc(loc: LighthouseSourceLocation | null): string {
  if (loc === null) return '';
  const cleanUrl = sanitizeCliText(loc.url);
  const shortUrl = cleanUrl.replace(/^https?:\/\/[^/]+/, '') || cleanUrl;
  const line = loc.line !== null ? `:${loc.line}` : '';
  const col = loc.line !== null && loc.column !== null ? `:${loc.column}` : '';
  return ` @ ${shortUrl}${line}${col}`;
}

function formatBytesCompact(bytes: number): string {
  if (bytes >= 1024 * 1024) return `${(bytes / (1024 * 1024)).toFixed(1)} MiB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KiB`;
  return `${bytes} B`;
}

function appendPerfDiagnosticsLines(
  summary: LighthousePresetSummary,
  locale: Locale,
  lines: string[],
): void {
  if (summary.lcpElement !== undefined) {
    const lcp = summary.lcpElement;
    const parts: string[] = [];
    if (lcp.selector !== null) parts.push(sanitizeCliText(lcp.selector));
    if (lcp.nodeLabel !== null)
      parts.push(`"${sanitizeCliText(lcp.nodeLabel)}"`);
    const timing: string[] = [];
    if (lcp.ttfbMs !== null) timing.push(`TTFB ${lcp.ttfbMs}ms`);
    if (lcp.loadDelayMs !== undefined && lcp.loadDelayMs !== null) {
      timing.push(`loadDelay ${lcp.loadDelayMs}ms`);
    }
    if (lcp.loadDurationMs !== undefined && lcp.loadDurationMs !== null) {
      timing.push(`loadDuration ${lcp.loadDurationMs}ms`);
    }
    if (lcp.renderDelayMs !== null) {
      timing.push(`renderDelay ${lcp.renderDelayMs}ms`);
    }
    const detail = [parts.join(' '), timing.join(' / ')]
      .filter(Boolean)
      .join(' | ');
    if (detail !== '') {
      lines.push(`${t(locale, 'LCP 元素', 'LCP element')}: ${detail}`);
    }
  }

  const opps = summary.opportunities ?? [];
  if (opps.length > 0) {
    lines.push(
      `${t(locale, `优化机会 Top ${opps.length}`, `Top ${opps.length} opportunities`)}:`,
    );
    for (const opp of opps) {
      const shortUrl =
        sanitizeCliText(opp.url).replace(/^https?:\/\/[^/]+/, '') ||
        sanitizeCliText(opp.url);
      const metrics: string[] = [];
      if (opp.wastedBytes !== null) {
        metrics.push(`wasted ${formatBytesCompact(opp.wastedBytes)}`);
      }
      if (opp.wastedMs !== undefined && opp.wastedMs !== null) {
        metrics.push(`${opp.wastedMs}ms`);
      }
      const tail = metrics.length > 0 ? ` (${metrics.join(', ')})` : '';
      lines.push(`  - [${opp.auditId}] ${shortUrl}${tail}`);
    }
  }

  const deps = summary.deprecations ?? [];
  if (deps.length > 0) {
    lines.push(
      `${t(locale, `弃用 API (${deps.length})`, `Deprecations (${deps.length})`)}:`,
    );
    for (const dep of deps.slice(0, 5)) {
      const apiTag = dep.api !== null ? `[${sanitizeCliText(dep.api)}] ` : '';
      lines.push(
        `  - ${apiTag}${sanitizeCliText(dep.reason)}${formatSourceLoc(dep.sourceCodeLocation)}`,
      );
    }
  }

  const cerrs = summary.consoleErrors ?? [];
  if (cerrs.length > 0) {
    lines.push(
      `${t(locale, `控制台错误 (${cerrs.length})`, `Console errors (${cerrs.length})`)}:`,
    );
    for (const ce of cerrs.slice(0, 5)) {
      let tag = '';
      if (ce.api !== null) tag = `[${sanitizeCliText(ce.api)}] `;
      else if (ce.source !== null) tag = `[${sanitizeCliText(ce.source)}] `;
      lines.push(
        `  - ${tag}${sanitizeCliText(ce.reason)}${formatSourceLoc(ce.sourceCodeLocation)}`,
      );
    }
  }
}

/** 渲染单个设备/路由档位的 Lighthouse 详情段落 */
export function renderLighthouseSection(
  summary: LighthousePresetSummary,
  locale: Locale,
  color: boolean,
): string[] {
  const lines: string[] = [];
  const routeTag =
    summary.route !== undefined && summary.route !== '/'
      ? ` ${summary.route}`
      : '';
  const label = `${summary.preset.toUpperCase()}${routeTag}`;
  lines.push(
    '',
    p(`=== Lighthouse (${label}) [${summary.elapsedMs}ms] ===`, '1;36', color),
  );

  if (summary.runtimeError !== undefined) {
    lines.push(
      p(
        `✗ ${t(locale, '运行期错误', 'Runtime Error')}: ${summary.runtimeError.message}`,
        '1;31',
        color,
      ),
    );
  }

  const sc = summary.scores;
  lines.push(
    locale === 'en'
      ? `Scores: Perf ${formatScore(sc.performance, color)} | A11y ${formatScore(sc.accessibility, color)} | BP ${formatScore(sc['best-practices'], color)} | SEO ${formatScore(sc.seo, color)}`
      : `评分: 性能 ${formatScore(sc.performance, color)} | 无障碍 ${formatScore(sc.accessibility, color)} | 最佳实践 ${formatScore(sc['best-practices'], color)} | SEO ${formatScore(sc.seo, color)}`,
  );

  const m = summary.metrics;
  lines.push(
    locale === 'en'
      ? `Metrics: FCP ${m.fcp} | LCP ${m.lcp} | TBT ${m.tbt} | CLS ${m.cls} | SI ${m.si} | TTFB ${m.ttfb}`
      : `指标: FCP ${m.fcp} | LCP ${m.lcp} | TBT ${m.tbt} | CLS ${m.cls} | SI ${m.si} | TTFB ${m.ttfb}`,
  );

  if (summary.longTasks.length === 0) {
    lines.push(
      p(
        `✓ ${t(locale, '主线程长任务 (>50ms): 0 项', 'Main-thread long tasks (>50ms): 0')}`,
        '32',
        color,
      ),
    );
  } else {
    lines.push(
      p(
        `! ${t(locale, `主线程长任务 (>50ms): ${summary.longTasks.length} 项`, `Main-thread long tasks (>50ms): ${summary.longTasks.length}`)}`,
        '33',
        color,
      ),
    );
    for (const task of summary.longTasks) {
      lines.push(`  - ${task.durationMs}ms @ ${task.startMs}ms | ${task.url}`);
    }
  }

  if (summary.mainThreadTop.length > 0) {
    const breakdown = summary.mainThreadTop
      .map((item) => `${item.groupLabel} ${item.durationMs}ms`)
      .join(' / ');
    lines.push(
      `${t(locale, '主线程耗时拆解', 'Main-thread breakdown')}: ${breakdown}`,
    );
  }

  if (summary.bootupTop.length > 0) {
    const boot = summary.bootupTop
      .map(
        (b) =>
          `${b.url.replace(/^https?:\/\/[^/]+/, '') || b.url} ${b.totalMs}ms (JS ${b.scriptingMs}ms)`,
      )
      .join(' | ');
    lines.push(`${t(locale, '脚本启动耗时', 'Script bootup')}: ${boot}`);
  }

  appendPerfDiagnosticsLines(summary, locale, lines);

  if (summary.findings.length === 0) {
    lines.push(
      p(`✓ ${t(locale, '扣分与警告项: 无', 'Findings: none')}`, '32', color),
    );
  } else {
    lines.push(
      `${t(locale, `扣分与警告项 (${summary.findings.length})`, `Findings (${summary.findings.length})`)}:`,
    );
    for (const f of summary.findings.slice(0, 12)) {
      const tag = formatFindingTag(f.waived, f.score, locale);
      const waiverTail =
        f.waived === true && f.waiverReason !== undefined
          ? ` — ${f.waiverReason}`
          : '';
      lines.push(
        `  - [${tag}] ${f.id}: ${f.title}${f.displayValue !== '' ? ` (${f.displayValue})` : ''}${waiverTail}`,
      );
    }
    if (summary.findings.length > 12) {
      lines.push(
        p(
          `  … ${t(locale, `其余 ${summary.findings.length - 12} 项详见完整报告`, `and ${summary.findings.length - 12} more in report`)}`,
          '2',
          color,
        ),
      );
    }
  }

  if (summary.stabilization?.retried === true) {
    const st = summary.stabilization;
    const scoreSeq = st.samples
      .map((s) => String(s.performance ?? 'N/A'))
      .join(' -> ');
    const stMsg = st.stabilized
      ? t(
          locale,
          `噪声边缘稳定收敛 (${st.attempts} 次串行样本, perf: ${scoreSeq})`,
          `Borderline perf stabilized (${st.attempts} sequential samples, perf: ${scoreSeq})`,
        )
      : t(
          locale,
          `噪声边缘重跑仍未达标 (${st.attempts} 次串行样本, perf: ${scoreSeq})`,
          `Borderline retries exhausted (${st.attempts} sequential samples, perf: ${scoreSeq})`,
        );
    lines.push(p(`~ ${stMsg}`, st.stabilized ? '36' : '33', color));
  }

  if (summary.htmlPath !== undefined || summary.jsonPath !== undefined) {
    const paths = [summary.htmlPath, summary.jsonPath]
      .filter((item): item is string => item !== undefined)
      .join(' | ');
    lines.push(`${t(locale, '报告路径', 'Reports')}: ${paths}`);
  }
  return lines;
}

/** 渲染历史基线 Delta 对比段落 */
export function renderBaselineDiffSection(
  diff: BaselineDiffResult,
  locale: Locale,
  color: boolean,
): string[] {
  const commitSuffix =
    diff.previousGitCommit || diff.currentGitCommit
      ? ` · commit ${diff.previousGitCommit?.slice(0, 7) ?? '-'} -> ${diff.currentGitCommit?.slice(0, 7) ?? '-'}`
      : '';
  const lines: string[] = [
    '',
    p(
      `=== ${t(locale, '基线对比 Delta', 'Baseline Diff Delta')} (${diff.host}) ===`,
      '1;36',
      color,
    ),
    `  ${diff.previousTimestamp ?? t(locale, '(首次基线)', '(first baseline)')} -> ${diff.currentTimestamp}${commitSuffix}`,
  ];
  for (const d of diff.deltas) {
    const sign =
      d.delta !== null && d.delta > 0 ? `+${d.delta}` : String(d.delta ?? '-');
    const tag = paintDeltaDirection(d.direction, color);
    lines.push(
      `  ${tag} ${d.metric.padEnd(24)} ${String(d.before ?? '-')}${d.unit} -> ${String(d.after ?? '-')}${d.unit} (${sign}${d.delta !== null ? d.unit : ''})`,
    );
  }
  return lines;
}
