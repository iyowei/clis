/**
 * `@iyowei/rig-cli` 人类可读双语终端报告渲染器。
 */
import { type Locale, sanitizeCliText } from '@iyowei/cli-i18n';
import { paintSgr } from '@iyowei/cli-tty';
import type {
  ProbeStatus,
  RigBaselineEntry,
  RigDoctorReport,
  RigReport,
  RigRuleMeta,
} from '@iyowei/rig';

function paintStatus(status: ProbeStatus, color: boolean): string {
  if (status === 'PASS') return paintSgr('PASS  ', '1;32', color);
  if (status === 'WARN') return paintSgr('WARN  ', '1;33', color);
  if (status === 'FAIL') return paintSgr('FAIL  ', '1;31', color);
  if (status === 'WAIVED') return paintSgr('WAIVED', '36', color);
  return paintSgr('SKIP  ', '2', color);
}

export function renderAuditReport(
  report: RigReport,
  color: boolean,
  locale: Locale,
): string {
  const isEn = locale === 'en';
  const lines: string[] = [''];
  const headerBadge = report.passed
    ? paintSgr(isEn ? ' PASS ' : ' 通过 ', '1;42;30', color)
    : paintSgr(isEn ? ' FAIL ' : ' 未通过 ', '1;41;37', color);
  const commitTag = report.gitCommit ? ` @ ${report.gitCommit}` : '';
  const defaultStack = isEn ? 'generic' : '通用';
  const stacksText =
    report.detectedStacks.length > 0
      ? report.detectedStacks.join(', ')
      : defaultStack;

  lines.push(
    `  ${headerBadge}  ${paintSgr('rig', '1', color)} ${sanitizeCliText(report.targetDir)}${commitTag}`,
  );
  lines.push(
    `  ${paintSgr(
      isEn
        ? `preset=${report.preset} strict=${String(report.strict)} stacks=[${stacksText}] executed=${report.verdict.executedCount} (${report.durationMs}ms)`
        : `档位=${report.preset} 严格=${String(report.strict)} 技术栈=[${stacksText}] 已检=${report.verdict.executedCount}（${report.durationMs}ms）`,
      '2',
      color,
    )}`,
  );
  if (report.rules && report.rules.length > 0) {
    lines.push(
      `  ${paintSgr(
        isEn
          ? `targeted rules: ${report.rules.join(', ')}`
          : `局部靶向规则: ${report.rules.join(', ')}`,
        '33',
        color,
      )}`,
    );
  }
  lines.push('');

  for (const probe of report.probes) {
    lines.push(
      `  ${paintStatus(probe.status, color)} ${paintSgr(`[${probe.id}]`, '1', color)} ${paintSgr(`(${probe.durationMs}ms)`, '2', color)}${probe.reason ? ` - ${sanitizeCliText(probe.reason)}` : ''}`,
    );
    for (const f of probe.findings) {
      if (f.status === 'PASS') continue;
      const loc =
        f.file !== undefined
          ? ` (${sanitizeCliText(f.file)}${f.line !== undefined ? `:${f.line}` : ''})`
          : '';
      lines.push(
        `    ${paintStatus(f.status, color)} ${f.id}${paintSgr(loc, '2', color)}  ${sanitizeCliText(f.title)}`,
      );
      if (f.detail) {
        lines.push(
          `           ${paintSgr(sanitizeCliText(f.detail), '2', color)}`,
        );
      }
      if (f.waiverReason) {
        lines.push(
          `           ${paintSgr(`${isEn ? 'waiver' : '豁免理由'}: ${sanitizeCliText(f.waiverReason)}`, '36', color)}`,
        );
      }
      if (f.status === 'FAIL' || f.status === 'WARN') {
        lines.push(
          `           ${paintSgr(`owner=${f.owner} | ${f.repro}`, '2', color)}`,
        );
      }
    }
  }

  lines.push('');
  lines.push(
    `  ${paintSgr(
      isEn
        ? `Summary: fail=${report.verdict.failures.length} warn=${report.verdict.warnings.length} waived=${report.verdict.waived.length} skip=${report.verdict.skipped.length}`
        : `汇总：失败=${report.verdict.failures.length} 告警=${report.verdict.warnings.length} 豁免=${report.verdict.waived.length} 跳过=${report.verdict.skipped.length}`,
      '1',
      color,
    )}`,
  );

  if (report.baselineDiff) {
    const d = report.baselineDiff;
    lines.push(
      `  ${paintSgr(
        isEn
          ? `Baseline diff (${d.previousCommit ?? 'unknown'} -> ${d.currentCommit ?? 'head'}): newlyFailed=${d.newlyFailed.length} fixed=${d.fixed.length} newlyWarned=${d.newlyWarned.length}`
          : `基线差分 (${d.previousCommit ?? '未知'} -> ${d.currentCommit ?? '当前'}): 新增失败=${d.newlyFailed.length} 已修复=${d.fixed.length} 新增告警=${d.newlyWarned.length}`,
        d.regressed ? '31' : '32',
        color,
      )}`,
    );
  }

  lines.push('');
  return lines.join('\n');
}

export function renderDoctorReport(
  doc: RigDoctorReport,
  color: boolean,
  locale: Locale,
): string {
  const isEn = locale === 'en';
  const lines = [
    '',
    `  ${paintSgr('rig doctor', '1', color)}`,
    `  ${isEn ? 'Runtime' : '运行时'}: ${doc.runtime.name} ${doc.runtime.version} (${doc.runtime.platform})`,
    `  ${isEn ? 'Container engines' : '容器引擎'}: podman=${doc.engines.podman ?? '-'} docker=${doc.engines.docker ?? '-'}`,
    `  ${isEn ? 'Optional linters' : '可选扩展'}: hadolint=${doc.optionalTools.hadolint ?? '-'} trivy=${doc.optionalTools.trivy ?? '-'}`,
    `  ${isEn ? 'Target' : '目标目录'}: ${sanitizeCliText(doc.target.dir)}`,
    `  ${isEn ? 'Stacks' : '探测技术栈'}: ${doc.target.detectedStacks.join(', ') || '-'}`,
    `  ${isEn ? 'Containerfile' : '镜像文件'}: ${doc.target.containerfile ?? '-'}`,
    `  ${isEn ? 'Compose' : '编排文件'}: ${doc.target.composeFiles.join(', ') || '-'}`,
    `  ${isEn ? 'Config' : '配置文件'}: ${doc.target.configPath ?? '-'}`,
    '',
  ];
  return lines.join('\n');
}

export function renderRulesCatalog(
  rules: readonly RigRuleMeta[],
  color: boolean,
  locale: Locale,
): string {
  const isEn = locale === 'en';
  const lines = [
    '',
    `  ${paintSgr(`rig rules (${rules.length})`, '1', color)}`,
    '',
  ];
  for (const r of rules) {
    const sev =
      r.defaultSeverity === 'FAIL'
        ? paintSgr('FAIL', '1;31', color)
        : paintSgr('WARN', '1;33', color);
    const title = isEn ? r.titleEn : r.titleZh;
    lines.push(
      `  ${sev}  ${paintSgr(r.id, '1', color)} ${paintSgr(`[${r.probe}${r.stack ? `/${r.stack}` : ''}]`, '2', color)}  ${title}`,
    );
  }
  lines.push('');
  return lines.join('\n');
}

export function renderBaselineHistory(
  entries: readonly RigBaselineEntry[],
  color: boolean,
  locale: Locale,
): string {
  const isEn = locale === 'en';
  if (entries.length === 0) {
    return `\n  ${isEn ? 'No saved baselines yet. Run with --save-baseline first.' : '尚无历史基线记录，可先运行 --save-baseline 写入。'}\n`;
  }
  const lines = [
    '',
    `  ${paintSgr(isEn ? `Baseline history (${entries.length})` : `历史基线 (${entries.length})`, '1', color)}`,
    '',
  ];
  for (const e of entries.slice(-10)) {
    const status = e.passed
      ? paintSgr('PASS', '1;32', color)
      : paintSgr('FAIL', '1;31', color);
    lines.push(
      `  ${status}  ${e.timestamp}  ${e.gitCommit ?? '-'}  checks=${e.executedCount} fail=${e.failedRuleIds.length} warn=${e.warnedRuleIds.length}`,
    );
  }
  lines.push('');
  return lines.join('\n');
}
