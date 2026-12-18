/**
 * `@iyowei/taut-cli` 人类可读帮助页与体检报告渲染辅助。
 */
import {
  HELP_RULE,
  type Locale,
  alignHelpRow,
  computeHelpDescColumn,
  createHelpStyles,
  displayWidth,
  formatExitAndDocsSection,
  t,
} from '@iyowei/cli-i18n';
import type { TautDoctorReport, TautReport } from '@iyowei/taut';

export const BIN = 'taut';
export const TOOL_NAME = 'taut';
export const DOCS_URL =
  'https://github.com/iyowei/clis/tree/main/packages/taut-cli';

function formatReportVerdict(report: TautReport, locale: Locale): string {
  if (report.passed) return t(locale, 'PASS', 'PASS');
  if (report.exitCode === 3) {
    return t(locale, 'MISSING TOOL (STRICT)', 'MISSING TOOL (STRICT)');
  }
  return t(locale, 'FAIL', 'FAIL');
}

function formatFindingLocation(
  file: string | undefined,
  line: number | undefined,
): string {
  if (!file) return '';
  if (line !== undefined) return `${file}:${String(line)}`;
  return file;
}

export function renderHelp(version: string, locale: Locale): string {
  const isEn = locale === 'en';
  const s = createHelpStyles(false);
  const commands: ReadonlyArray<readonly [string, string]> = isEn
    ? [
        ['run [dir]', 'Run hygiene checkups (default command)'],
        ['doctor [dir]', 'Detect stacks and 3rd-party tool readiness'],
        ['lang', 'Show or save display language (system | en | zh)'],
        ['update', 'Upgrade CLI via detected installer (--check)'],
        ['uninstall', 'Remove CLI and config (--dry-run / --keep-config)'],
      ]
    : [
        ['run [dir]', '执行代码与产物反向体检 (默认动作)'],
        ['doctor [dir]', '探测技术栈与第三方体检工具就绪状态'],
        ['lang', '查看或设置显示语言 (system | en | zh)'],
        ['update', '自动识别安装器升级到最新版 (--check 仅检查)'],
        ['uninstall', '彻底卸载 CLI 与配置 (--dry-run / --keep-config)'],
      ];
  const options: ReadonlyArray<readonly [string, string]> = isEn
    ? [
        ['--only <dims>', 'Comma list: dead,copy,artifact'],
        ['--strict', 'Fail on warnings (exit 1) or missing tools (exit 3)'],
        ['--diff <file>', 'Compare against a previous JSON report baseline'],
        ['--json', 'Emit machine-readable JSON output'],
        ['--lang <system|en|zh>', 'Override output language for this run'],
        ['-V, --version', 'Print version'],
        ['-h, --help', 'Show this help'],
      ]
    : [
        ['--only <dims>', '指定维度逗号列表: dead,copy,artifact'],
        ['--strict', '严格门禁: 告警退 1, 缺第三方工具退 3'],
        ['--diff <file>', '与历史 JSON 报告基线对比增量与体积变化'],
        ['--json', '输出结构化 JSON 结果 (便于脚本与 AI 集成)'],
        ['--lang <system|en|zh>', '单次覆盖输出语言 (默认 system)'],
        ['-V, --version', '输出版本号'],
        ['-h, --help', '显示本帮助'],
      ];
  const descCol = computeHelpDescColumn([
    ...commands.map(([name]) => name),
    ...options.map(([flag]) => flag),
    '0',
    '1',
    '2',
    '3',
  ]);
  const desc = isEn
    ? 'Code & runtime hygiene gate (zero dead code, memory, zero-copy, artifacts)'
    : '代码与运行态极客体检门禁 (0 死代码 / 内存稳态 / 0 拷贝 / 产物纯净)';
  const singleTitle = `  ${BIN} v${version} - ${desc}`;
  const headerLines =
    displayWidth(singleTitle) <= 80
      ? [singleTitle]
      : [`  ${BIN} v${version}`, `  ${s.dim(desc)}`];
  const lines = [
    '',
    ...headerLines,
    `  ${s.dim(HELP_RULE)}`,
    '',
    `  ${s.section(t(locale, '用法', 'Usage'))}`,
    `    ${BIN} ${t(locale, '[目录] [选项]', '[dir] [options]')}`,
    `    ${BIN} ${t(locale, '<子命令> [目录] [选项]', '<command> [dir] [options]')}`,
    '',
    `  ${s.section(t(locale, '子命令', 'Commands'))}`,
    ...commands.map(([name, itemDesc]) =>
      alignHelpRow(s.bold(name), name, s.dim(itemDesc), descCol),
    ),
    '',
    `  ${s.section(t(locale, '选项', 'Options'))}`,
    ...options.map(([flag, itemDesc]) =>
      alignHelpRow(s.token(flag), flag, s.dim(itemDesc), descCol),
    ),
    '',
    ...formatExitAndDocsSection({
      locale,
      color: false,
      descCol,
      exitZeroDesc: t(
        locale,
        '体检通过 / 执行成功',
        'Checkup passed / Success',
      ),
      exitOneDesc: t(
        locale,
        '体检未通过 (2 参数错 / 3 缺工具)',
        'Checkup failed (2 usage / 3 missing tool)',
      ),
      docsUrl: DOCS_URL,
    }),
  ];
  return lines.join('\n');
}

export function renderDoctorHuman(
  report: TautDoctorReport,
  locale: Locale,
): string {
  const lines: string[] = [];
  lines.push(
    t(
      locale,
      `taut doctor — 目标: ${report.targetDir}`,
      `taut doctor — target: ${report.targetDir}`,
    ),
  );
  lines.push(
    t(
      locale,
      `技术栈: ${report.detectedStacks.join(', ') || '(未识别)'}`,
      `Stacks: ${report.detectedStacks.join(', ') || '(none detected)'}`,
    ),
  );
  lines.push('');
  for (const tool of report.tools) {
    if (tool.status === 'not-applicable') continue;
    const badge = tool.status === 'available' ? '[OK]' : '[MISSING]';
    const detail =
      tool.status === 'available'
        ? (tool.version ?? tool.command ?? '')
        : t(
            locale,
            `安装建议: ${tool.installHint}`,
            `install: ${tool.installHint}`,
          );
    lines.push(`  ${badge} ${tool.id} (${tool.dimension}) — ${detail}`);
  }
  return `${lines.join('\n')}\n`;
}

export function renderReportHuman(report: TautReport, locale: Locale): string {
  const lines: string[] = [];
  const verdict = formatReportVerdict(report, locale);
  lines.push(
    t(
      locale,
      `taut [${verdict}] 目标: ${report.targetDir}`,
      `taut [${verdict}] target: ${report.targetDir}`,
    ),
  );
  lines.push(
    t(
      locale,
      `技术栈: ${report.detectedStacks.join(', ') || '(未识别)'} | 错误: ${String(report.summary.errors)} | 警告: ${String(report.summary.warnings)} | 缺失工具: ${String(report.summary.missingTools)}`,
      `Stacks: ${report.detectedStacks.join(', ') || '(none)'} | errors: ${String(report.summary.errors)} | warnings: ${String(report.summary.warnings)} | missing tools: ${String(report.summary.missingTools)}`,
    ),
  );
  for (const dim of report.dimensions) {
    lines.push(
      `  [${dim.status.toUpperCase()}] ${dim.dimension} (${String(dim.durationMs)}ms, tools: ${dim.toolsUsed.join(', ') || 'none'})`,
    );
    for (const missing of dim.missingTools) {
      lines.push(
        t(
          locale,
          `    - [缺工具] ${missing.id}: ${missing.installHint}`,
          `    - [missing tool] ${missing.id}: ${missing.installHint}`,
        ),
      );
    }
    for (const f of dim.findings) {
      const loc = formatFindingLocation(f.file, f.line);
      lines.push(
        `    - [${f.severity.toUpperCase()}] ${f.rule}${loc ? ` (${loc})` : ''}: ${f.message}`,
      );
    }
  }
  return `${lines.join('\n')}\n`;
}
