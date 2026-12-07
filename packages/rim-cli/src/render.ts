/**
 * `@iyowei/rim-cli` 双语终端红绿灯分组表格与统一 JSON 信封渲染器 (`render.ts`)。
 * 遵循 NO_COLOR 与非 TTY 降级红线, 使用 ✓ / ! / ✗ / ○ 文本符号保底可读性。
 */
import { type Locale, sanitizeCliText, t } from '@iyowei/cli-i18n';
import { paintSgr } from '@iyowei/cli-tty';
import type { ProbeResult, ProbeStatus, RimReport } from '@iyowei/rim';

import {
  renderBaselineDiffSection,
  renderLighthouseSection,
} from './render-sections.ts';

export { renderDoctorReport } from './render-doctor.ts';

function p(text: string, code: string, color: boolean): string {
  return paintSgr(text, code, color);
}

function paintStatus(status: ProbeStatus, color: boolean): string {
  if (status === 'PASS') return p('PASS  ', '1;32', color);
  if (status === 'WARN') return p('WARN  ', '1;33', color);
  if (status === 'FAIL') return p('FAIL  ', '1;31', color);
  if (status === 'WAIVED') return p('WAIVED', '1;36', color);
  return p('SKIP  ', '2', color);
}

function statusMark(status: ProbeStatus, color: boolean): string {
  if (status === 'PASS') return p('✓', '1;32', color);
  if (status === 'WARN') return p('!', '1;33', color);
  if (status === 'FAIL') return p('✗', '1;31', color);
  if (status === 'WAIVED') return p('~', '1;36', color);
  return p('○', '2', color);
}

function renderProbeSummaryTable(
  probes: readonly ProbeResult[],
  locale: Locale,
  color: boolean,
): string[] {
  if (probes.length === 0) return [];
  const lines = [
    '',
    p(t(locale, '=== 探针总览 ===', '=== Probe Overview ==='), '1;36', color),
  ];
  for (const probe of probes) {
    const failCnt = probe.findings.filter((f) => f.status === 'FAIL').length;
    const warnCnt = probe.findings.filter((f) => f.status === 'WARN').length;
    const waivedCnt = probe.findings.filter(
      (f) => f.status === 'WAIVED',
    ).length;
    const counts = `${failCnt} fail / ${warnCnt} warn${waivedCnt > 0 ? ` / ${waivedCnt} waived` : ''}`;
    lines.push(
      `  ${statusMark(probe.status, color)} ${probe.id.padEnd(8)} ${paintStatus(probe.status, color)}  ${String(probe.durationMs).padStart(5)}ms  (${counts})`,
    );
  }
  return lines;
}

function formatFindingLine(
  f: ProbeResult['findings'][number],
  color: boolean,
): string {
  const w =
    f.waiverReason !== undefined
      ? ` [WAIVED: ${sanitizeCliText(f.waiverReason)}]`
      : '';
  const detail =
    f.status !== 'PASS' && f.detail !== undefined && f.detail.trim() !== ''
      ? ` — ${sanitizeCliText(f.detail)}`
      : '';
  return `  ${statusMark(f.status, color)} [${sanitizeCliText(f.id)}] ${sanitizeCliText(f.title)}${detail}${w}`;
}

function renderProtoSection(
  probe: ProbeResult,
  locale: Locale,
  color: boolean,
): string[] {
  const lines: string[] = [
    '',
    p(`=== PROTO [${probe.status}] (${probe.durationMs}ms) ===`, '1;36', color),
  ];
  const m = probe.metrics;
  const brB = m.htmlBrBytes ?? '-';
  const gzB = m.htmlGzipBytes ?? '-';
  const rawB = m.htmlRawBytes ?? '-';
  const critB = m.totalCriticalBrBytes ?? 0;
  lines.push(
    locale === 'en'
      ? `  Encodings: br=${String(brB)}B | gzip=${String(gzB)}B | raw=${String(rawB)}B | critical=${String(critB)}B | TTFB=${String(m.ttfbMs ?? '-')}ms`
      : `  压缩体积: br=${String(brB)}B | gzip=${String(gzB)}B | raw=${String(rawB)}B | 关键预加载=${String(critB)}B | TTFB=${String(m.ttfbMs ?? '-')}ms`,
  );
  const h2h3 = probe.evidence.h2h3 as
    { status?: string; reason?: string } | undefined;
  if (h2h3 !== undefined && typeof h2h3.reason === 'string') {
    lines.push(
      `  H2/H3: [${h2h3.status ?? 'SKIP'}] ${sanitizeCliText(h2h3.reason)}`,
    );
  }
  for (const f of probe.findings) {
    if (f.status === 'PASS') continue;
    lines.push(formatFindingLine(f, color));
  }
  return lines;
}

function renderSecSection(
  probe: ProbeResult,
  locale: Locale,
  color: boolean,
): string[] {
  const lines: string[] = [
    '',
    p(`=== SEC [${probe.status}] (${probe.durationMs}ms) ===`, '1;36', color),
  ];
  const interesting = probe.findings.filter((f) => f.status !== 'PASS');
  const tlsPass = probe.findings.find(
    (f) => f.id === 'sec:tls' && f.status === 'PASS',
  );
  if (interesting.length === 0) {
    lines.push(
      `  ${p('✓', '1;32', color)} ${t(locale, '全部安全响应头与 CSP3 规则通过', 'All security headers and CSP3 checks passed')}`,
    );
  } else {
    for (const f of interesting) {
      lines.push(formatFindingLine(f, color));
    }
  }
  if (tlsPass !== undefined) {
    lines.push(
      `  ${p('✓', '1;32', color)} [sec:tls] ${sanitizeCliText(tlsPass.title)}`,
    );
  }
  const tlsEv = probe.evidence.tls as
    { status?: string; reason?: string } | undefined;
  if (tlsEv !== undefined && tlsEv.status === 'SKIP' && tlsEv.reason) {
    lines.push(p(`  ○ TLS: ${sanitizeCliText(tlsEv.reason)}`, '2', color));
  }
  const testssl = probe.evidence.testssl as
    { status?: string; reason?: string } | undefined;
  if (testssl !== undefined && testssl.status === 'SKIP' && testssl.reason) {
    lines.push(
      p(`  ○ testssl.sh: ${sanitizeCliText(testssl.reason)}`, '2', color),
    );
  }
  return lines;
}

function renderLoadSection(probe: ProbeResult, color: boolean): string[] {
  const lines: string[] = [
    '',
    p(`=== LOAD [${probe.status}] (${probe.durationMs}ms) ===`, '1;36', color),
  ];
  for (const f of probe.findings) {
    const waiver =
      f.waiverReason !== undefined
        ? ` [WAIVED: ${sanitizeCliText(f.waiverReason)}]`
        : '';
    const detail =
      f.status !== 'PASS' && f.detail !== undefined && f.detail.trim() !== ''
        ? ` — ${sanitizeCliText(f.detail)}`
        : '';
    lines.push(
      `  ${statusMark(f.status, color)} ${sanitizeCliText(f.title)}${detail}${waiver}`,
    );
  }
  return lines;
}

/** 渲染 `rim` 主报告 (人类可读红绿灯分组文本或统一 JSON 信封) */
export function renderGateReport(
  report: RimReport,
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
  const profileMeta =
    report.siteProfile !== 'landing'
      ? ` · profile=${sanitizeCliText(report.siteProfile)}`
      : '';
  const rulesMeta =
    report.rules !== undefined && report.rules.length > 0
      ? ` · rules=${sanitizeCliText(report.rules.join(','))}`
      : '';
  const lines: string[] = [
    `${p('rim', '1;36', color)} ${report.targetUrl} (preset=${report.preset}${profileMeta}${rulesMeta} · ${report.bridge.mode} · ${report.runtime.name} ${report.runtime.version} · ${report.elapsedMs}ms)`,
  ];

  lines.push(...renderProbeSummaryTable(report.probes, locale, color));

  const protoProbe = report.probes.find((pr) => pr.id === 'proto');
  if (protoProbe !== undefined) {
    lines.push(...renderProtoSection(protoProbe, locale, color));
  }

  const secProbe = report.probes.find((pr) => pr.id === 'sec');
  if (secProbe !== undefined) {
    lines.push(...renderSecSection(secProbe, locale, color));
  }

  for (const summary of report.lighthouse.summaries) {
    lines.push(...renderLighthouseSection(summary, locale, color));
  }

  const qualityProbe = report.probes.find((pr) => pr.id === 'quality');
  if (report.smoke.status !== 'disabled') {
    let sMark = p('✗', '1;31', color);
    if (report.smoke.status === 'pass') sMark = p('✓', '1;32', color);
    else if (report.smoke.status === 'skip') sMark = p('○', '2', color);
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
      lines.push(
        report.smoke.status === 'skip'
          ? p(`  ○ ${report.smoke.reason}`, '2', color)
          : p(`  ✗ ${report.smoke.reason}`, '1;31', color),
      );
    }
  }
  if (qualityProbe !== undefined) {
    const extraFindings = qualityProbe.findings.filter(
      (f) => f.id !== 'quality:smoke',
    );
    for (const f of extraFindings) {
      lines.push(formatFindingLine(f, color));
    }
  }

  const loadProbe = report.probes.find((pr) => pr.id === 'load');
  if (loadProbe !== undefined) {
    lines.push(...renderLoadSection(loadProbe, color));
  }

  if (report.baselineDiff !== undefined) {
    lines.push(
      ...renderBaselineDiffSection(report.baselineDiff, locale, color),
    );
  }
  if (report.baselineSavedPath !== undefined) {
    lines.push(
      p(
        `✓ ${t(locale, '基线已存档', 'Baseline saved')}: ${report.baselineSavedPath}`,
        '32',
        color,
      ),
    );
  }
  if (report.htmlReportPath !== undefined) {
    lines.push(
      p(
        `✓ ${t(locale, 'HTML 摘要报告', 'HTML summary report')}: ${report.htmlReportPath}`,
        '32',
        color,
      ),
    );
  }

  if (report.verdict.waived.length > 0) {
    lines.push(
      p(
        `~ ${t(locale, `已豁免 (${report.verdict.waived.length})`, `Waived (${report.verdict.waived.length})`)}: ${report.verdict.waived.map((w) => w.message).join(' | ')}`,
        '36',
        color,
      ),
    );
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
      const ownerTag = item.owner !== undefined ? ` (${item.owner})` : '';
      lines.push(
        `  - [${item.code ?? item.gate}]${ownerTag} ${sanitizeCliText(item.message)}`,
      );
      if (item.repro !== undefined) {
        lines.push(p(`    repro: ${sanitizeCliText(item.repro)}`, '2', color));
      }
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
