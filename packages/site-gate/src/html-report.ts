/**
 * 自包含单文件严格 XSS 转义 HTML 摘要报告生成器 (`html-report.ts`)。
 * 特性:
 * - 零外链请求, 内嵌严格 `<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:;">`;
 * - 所有动态字段 (URL / 发现标题 / 豁免理由 / 脚本路径 / 错误文案 / 基线差值) 全部强制经 `escapeHtml` 转义。
 */
import { type SiteGateLocale, sgT } from './locale.ts';
import { escapeHtml } from './security.ts';
import type { ProbeStatus, SiteGateReport } from './types.ts';

function statusBadgeClass(status: ProbeStatus): string {
  if (status === 'PASS') return 'pass';
  if (status === 'WARN') return 'warn';
  if (status === 'FAIL') return 'fail';
  if (status === 'WAIVED') return 'waived';
  return 'skip';
}

function deltaBadgeClass(direction: string): string {
  if (direction === 'improved') return 'pass';
  if (direction === 'regressed') return 'fail';
  return 'skip';
}

function safeHref(rawUrl: string): string {
  try {
    const parsed = new URL(rawUrl);
    if (parsed.protocol === 'http:' || parsed.protocol === 'https:') {
      return escapeHtml(parsed.href);
    }
  } catch {
    // 非 http/https 不生成可点击链接
  }
  return '#';
}

/** 渲染完整自包含单文件 HTML 摘要报告 (`--html <path>`) */
export function renderHtmlReport(
  report: SiteGateReport,
  locale: SiteGateLocale = 'zh',
): string {
  const title = sgT(
    locale,
    `site-gate 审计报告 - ${report.targetUrl}`,
    `site-gate Audit Report - ${report.targetUrl}`,
  );
  const overallLabel = report.passed
    ? sgT(locale, '通过 PASS', 'PASS')
    : sgT(locale, '未通过 FAIL', 'FAIL');
  const overallClass = report.passed ? 'pass' : 'fail';

  const probeRows = report.probes
    .map((p) => {
      const failCnt = p.findings.filter((f) => f.status === 'FAIL').length;
      const warnCnt = p.findings.filter((f) => f.status === 'WARN').length;
      const waivedCnt = p.findings.filter((f) => f.status === 'WAIVED').length;
      return `<tr>
        <td><code>${escapeHtml(p.id)}</code></td>
        <td><span class="badge ${statusBadgeClass(p.status)}">${escapeHtml(p.status)}</span></td>
        <td>${p.durationMs}ms</td>
        <td>${p.findings.length} (${failCnt} fail / ${warnCnt} warn / ${waivedCnt} waived)</td>
      </tr>`;
    })
    .join('\n');

  const probeSections = report.probes
    .map((p) => {
      const items = p.findings
        .map((f) => {
          const waiver =
            f.waiverReason !== undefined
              ? `<div class="waiver">WAIVED: ${escapeHtml(f.waiverReason)}</div>`
              : '';
          const detail =
            f.detail !== undefined
              ? `<div class="detail">${escapeHtml(f.detail)}</div>`
              : '';
          return `<li>
            <span class="badge ${statusBadgeClass(f.status)}">${escapeHtml(f.status)}</span>
            <code>${escapeHtml(f.id)}</code>
            <span>${escapeHtml(f.title)}</span>
            ${detail}${waiver}
          </li>`;
        })
        .join('\n');
      return `<section class="card">
        <h2>${escapeHtml(p.id.toUpperCase())} <span class="badge ${statusBadgeClass(p.status)}">${escapeHtml(p.status)}</span> <small>${p.durationMs}ms</small></h2>
        <ul class="findings">${items || `<li>${escapeHtml(sgT(locale, '无异常条目', 'No findings'))}</li>`}</ul>
      </section>`;
    })
    .join('\n');

  const lhSection =
    report.lighthouse.summaries.length > 0
      ? `<section class="card">
          <h2>Lighthouse</h2>
          <table>
            <thead><tr><th>Device</th><th>Route</th><th>Perf</th><th>A11y</th><th>BP</th><th>SEO</th><th>FCP</th><th>LCP</th><th>TBT</th><th>CLS</th><th>Long Tasks</th></tr></thead>
            <tbody>
              ${report.lighthouse.summaries
                .map(
                  (s) => `<tr>
                    <td>${escapeHtml(s.preset)}</td>
                    <td><code>${escapeHtml(s.route ?? '/')}</code></td>
                    <td>${escapeHtml(String(s.scores.performance ?? 'N/A'))}</td>
                    <td>${escapeHtml(String(s.scores.accessibility ?? 'N/A'))}</td>
                    <td>${escapeHtml(String(s.scores['best-practices'] ?? 'N/A'))}</td>
                    <td>${escapeHtml(String(s.scores.seo ?? 'N/A'))}</td>
                    <td>${escapeHtml(s.metrics.fcp)}</td>
                    <td>${escapeHtml(s.metrics.lcp)}</td>
                    <td>${escapeHtml(s.metrics.tbt)}</td>
                    <td>${escapeHtml(s.metrics.cls)}</td>
                    <td>${s.longTasks.length}</td>
                  </tr>`,
                )
                .join('\n')}
            </tbody>
          </table>
        </section>`
      : '';

  const diffSection =
    report.baselineDiff !== undefined
      ? `<section class="card">
          <h2>${escapeHtml(sgT(locale, '基线对比 Delta', 'Baseline Diff Delta'))}</h2>
          <p class="meta">${escapeHtml(report.baselineDiff.previousTimestamp ?? sgT(locale, '首次记录', 'first run'))} -> ${escapeHtml(report.baselineDiff.currentTimestamp)}</p>
          <table>
            <thead><tr><th>Metric</th><th>Before</th><th>After</th><th>Delta</th><th>Status</th></tr></thead>
            <tbody>
              ${report.baselineDiff.deltas
                .map((d) => {
                  const sign =
                    d.delta !== null && d.delta > 0
                      ? `+${d.delta}`
                      : String(d.delta ?? '-');
                  const cls = deltaBadgeClass(d.direction);
                  return `<tr>
                    <td><code>${escapeHtml(d.metric)}</code></td>
                    <td>${escapeHtml(d.before === null ? '-' : `${d.before}${d.unit}`)}</td>
                    <td>${escapeHtml(d.after === null ? '-' : `${d.after}${d.unit}`)}</td>
                    <td>${escapeHtml(`${sign}${d.delta !== null ? d.unit : ''}`)}</td>
                    <td><span class="badge ${cls}">${escapeHtml(d.direction)}</span></td>
                  </tr>`;
                })
                .join('\n')}
            </tbody>
          </table>
        </section>`
      : '';

  return `<!doctype html>
<html lang="${locale === 'en' ? 'en' : 'zh-CN'}">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width,initial-scale=1">
  <meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:;">
  <title>${escapeHtml(title)}</title>
  <style>
    :root { color-scheme: light dark; font-family: ui-sans-serif, system-ui, -apple-system, sans-serif; }
    body { max-width: 1080px; margin: 24px auto; padding: 0 16px; line-height: 1.5; }
    header { display: flex; flex-wrap: wrap; gap: 12px; align-items: baseline; border-bottom: 1px solid #8884; padding-bottom: 12px; margin-bottom: 18px; }
    h1 { margin: 0; font-size: 1.35rem; }
    .meta { color: #888; font-size: 0.9rem; }
    .card { border: 1px solid #8883; border-radius: 10px; padding: 14px 16px; margin-bottom: 16px; }
    .card h2 { margin: 0 0 10px; font-size: 1.05rem; display: flex; align-items: center; gap: 8px; }
    table { width: 100%; border-collapse: collapse; font-size: 0.9rem; }
    th, td { text-align: left; padding: 6px 8px; border-bottom: 1px solid #8882; }
    .findings { list-style: none; padding: 0; margin: 0; display: grid; gap: 6px; }
    .findings li { font-size: 0.92rem; }
    .detail { color: #888; font-size: 0.84rem; margin-left: 16px; }
    .waiver { color: #0b7285; font-size: 0.84rem; margin-left: 16px; }
    .badge { display: inline-block; padding: 1px 7px; border-radius: 999px; font-size: 0.78rem; font-weight: 600; }
    .badge.pass { background: #16a34a22; color: #16a34a; }
    .badge.warn { background: #d9770622; color: #d97706; }
    .badge.fail { background: #dc262622; color: #dc2626; }
    .badge.waived { background: #0891b222; color: #0891b2; }
    .badge.skip { background: #6b728022; color: #6b7280; }
    code { font-family: ui-monospace, SFMono-Regular, Menlo, monospace; font-size: 0.86em; }
  </style>
</head>
<body>
  <header>
    <h1>site-gate</h1>
    <span class="badge ${overallClass}">${escapeHtml(overallLabel)}</span>
    <a href="${safeHref(report.targetUrl)}" rel="noopener noreferrer">${escapeHtml(report.targetUrl)}</a>
    <span class="meta">preset=${escapeHtml(report.preset)} · ${escapeHtml(report.bridge.mode)} · ${escapeHtml(report.runtime.name)} ${escapeHtml(report.runtime.version)} · ${report.elapsedMs}ms</span>
  </header>
  <section class="card">
    <h2>${escapeHtml(sgT(locale, '探针总览', 'Probe Overview'))}</h2>
    <table>
      <thead><tr><th>Probe</th><th>Status</th><th>Duration</th><th>Findings</th></tr></thead>
      <tbody>${probeRows}</tbody>
    </table>
  </section>
  ${lhSection}
  ${probeSections}
  ${diffSection}
</body>
</html>
`;
}
