/**
 * `@iyowei/site-gate-cli` 双语终端与统一 JSON 信封渲染器 (`render.ts`)。
 * 遵循 NO_COLOR 与非 TTY 降级红线, 使用 ✓ / ! / ✗ 文本符号保底可读性。
 */
import { type Locale, t } from '@iyowei/cli-i18n';
import { paintSgr } from '@iyowei/cli-tty';
import type {
  LighthousePresetSummary,
  SiteGateDoctorReport,
  SiteGateReport,
} from '@iyowei/site-gate';

function p(text: string, code: string, color: boolean): string {
  return paintSgr(text, code, color);
}

function formatScore(val: number | null | undefined, color: boolean): string {
  if (val === null || val === undefined) return p('N/A', '1;31', color);
  if (val >= 90) return p(String(val), '1;32', color);
  if (val >= 50) return p(String(val), '1;33', color);
  return p(String(val), '1;31', color);
}

function renderLighthouseSection(
  summary: LighthousePresetSummary,
  locale: Locale,
  color: boolean,
): string[] {
  const lines: string[] = [];
  const label = summary.preset.toUpperCase();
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

  if (summary.findings.length === 0) {
    lines.push(
      p(`✓ ${t(locale, '扣分与警告项: 无', 'Findings: none')}`, '32', color),
    );
  } else {
    lines.push(
      `${t(locale, `扣分与警告项 (${summary.findings.length})`, `Findings (${summary.findings.length})`)}:`,
    );
    for (const f of summary.findings.slice(0, 12)) {
      const tag =
        f.score === null
          ? t(locale, '提示', 'info')
          : String(Math.round(f.score * 100));
      lines.push(
        `  - [${tag}] ${f.id}: ${f.title}${f.displayValue !== '' ? ` (${f.displayValue})` : ''}`,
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

  if (summary.htmlPath !== undefined || summary.jsonPath !== undefined) {
    const paths = [summary.htmlPath, summary.jsonPath]
      .filter((item): item is string => item !== undefined)
      .join(' | ');
    lines.push(`${t(locale, '报告路径', 'Reports')}: ${paths}`);
  }
  return lines;
}

/** 渲染 `site-gate` 主报告 (人类可读文本或统一 JSON 信封) */
export function renderGateReport(
  report: SiteGateReport,
  options: {
    readonly color: boolean;
    readonly json: boolean;
    readonly locale: Locale;
  },
): string {
  if (options.json) {
    const envelope = report.passed
      ? { ok: true as const, report }
      : { ok: false as const, code: 'GATE_FAILED' as const, report };
    return JSON.stringify(envelope, null, 2);
  }

  const { color, locale } = options;
  const lines: string[] = [
    `${p('site-gate', '1;36', color)} ${report.targetUrl} (${report.bridge.mode} · ${report.runtime.name} ${report.runtime.version} · ${report.elapsedMs}ms)`,
  ];

  if (report.http.status !== 'disabled') {
    let mark = p('✓', '1;32', color);
    if (report.http.status === 'fail') mark = p('✗', '1;31', color);
    else if (report.http.status === 'warn') mark = p('!', '1;33', color);
    lines.push(
      `${mark} HTTP (${report.http.routes.length} ${t(locale, '路由', 'routes')}, ${report.http.elapsedMs}ms)`,
    );
    for (const route of report.http.routes) {
      const rMark = route.passed ? '✓' : '✗';
      const enc =
        route.contentEncoding !== null ? `, ${route.contentEncoding}` : '';
      lines.push(
        `  ${rMark} ${route.method} ${route.path} -> ${route.status} (${route.ttfbMs}ms${enc})${route.failureReason !== undefined ? ` [${route.failureReason}]` : ''}`,
      );
    }
  }

  for (const summary of report.lighthouse.summaries) {
    lines.push(...renderLighthouseSection(summary, locale, color));
  }

  if (report.smoke.status !== 'disabled') {
    const sMark =
      report.smoke.status === 'pass'
        ? p('✓', '1;32', color)
        : p('✗', '1;31', color);
    const smokeTitle =
      report.smoke.mode === 'command'
        ? `${t(locale, '外部冒烟命令', 'External Smoke Command')} (${report.smoke.elapsedMs}ms)`
        : `${t(locale, 'CDP 运行时冒烟', 'CDP Runtime Smoke')} (${report.smoke.steps.length} ${t(locale, '步', 'steps')}, ${report.smoke.elapsedMs}ms)`;
    lines.push('', `${sMark} ${smokeTitle}`);
    for (const step of report.smoke.steps) {
      const icon = step.passed ? '✓' : '✗';
      lines.push(
        `  ${icon} ${step.label} (${step.elapsedMs}ms)${step.error !== undefined ? ` — ${step.error}` : ''}`,
      );
    }
    if (report.smoke.reason !== undefined) {
      lines.push(p(`  ✗ ${report.smoke.reason}`, '1;31', color));
    }
  }

  if (report.verdict.disabled.length > 0) {
    lines.push(
      p(
        `! ${t(locale, '已显式禁用', 'Explicitly disabled')}: ${report.verdict.disabled.map((d) => d.id).join(', ')}`,
        '2',
        color,
      ),
    );
  }

  if (report.verdict.failures.length > 0) {
    const header = report.strict
      ? p(
          `✗ ${t(locale, '门禁未通过', 'Gate failed')} (${report.verdict.failures.length}):`,
          '1;31',
          color,
        )
      : p(
          `! ${t(locale, `建议模式发现 ${report.verdict.failures.length} 项未达标 (未开启 --strict, 退出码 0; 传 --strict 阻断)`, `Advisory: ${report.verdict.failures.length} check failure(s) (non-strict, exit 0; pass --strict to fail)`)}:`,
          '1;33',
          color,
        );
    lines.push('', header);
    for (const item of report.verdict.failures) {
      lines.push(`  - [${item.code ?? item.gate}] ${item.message}`);
    }
  } else {
    lines.push(
      '',
      p(
        `✓ ${t(locale, `门禁通过 (已执行 ${report.verdict.executedCount} 项检查)`, `Gate passed (${report.verdict.executedCount} checks executed)`)}`,
        '1;32',
        color,
      ),
    );
  }

  return lines.join('\n');
}

/** 渲染 `site-gate doctor` 只读体检报告 */
export function renderDoctorReport(
  doctor: SiteGateDoctorReport,
  options: {
    readonly color: boolean;
    readonly json: boolean;
    readonly locale: Locale;
  },
): string {
  if (options.json) {
    return JSON.stringify({ ok: true, doctor }, null, 2);
  }
  const { color, locale } = options;
  const ok = (yes: boolean): string =>
    yes ? p('✓', '1;32', color) : p('✗', '1;31', color);

  const lines = [
    p(`site-gate doctor`, '1;36', color),
    `  ${ok(true)} ${t(locale, '运行时', 'Runtime')}: ${doctor.runtime.name} ${doctor.runtime.version} (${doctor.runtime.platform}/${doctor.runtime.arch})`,
    `  ${ok(doctor.lighthouse.available)} Lighthouse: ${doctor.lighthouse.available ? `${doctor.lighthouse.version ?? 'ok'} (${doctor.lighthouse.resolvedPath ?? ''})` : (doctor.lighthouse.error ?? 'missing')}`,
    `  ${ok(doctor.chrome.available)} Chrome: ${doctor.chrome.available ? `${doctor.chrome.path} [${doctor.chrome.source}]` : t(locale, '未检测到 Chrome / Chromium / Edge', 'Chrome / Chromium / Edge not found')}`,
    `  ${ok(doctor.config.valid)} ${t(locale, '配置', 'Config')}: ${doctor.config.path ?? t(locale, '未配置 (走零配置默认模式)', 'none (zero-config defaults)')}${doctor.config.error !== undefined ? ` — ${doctor.config.error}` : ''}`,
    `  ${ok(doctor.defaultBridge.detected)} ${t(locale, '默认桥接', 'Default bridge')}: ${doctor.defaultBridge.mode} (${doctor.defaultBridge.detail})`,
  ];
  return lines.join('\n');
}
