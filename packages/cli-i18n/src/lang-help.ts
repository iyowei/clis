/**
 * `<cli> lang --help` 双语帮助页渲染 (从 `lang-command.ts` 拆出以遵守单文件行数上限)。
 */
import {
  HELP_BAR_BLOCK,
  HELP_RULE,
  createHelpStyles,
  formatExitAndDocsSection,
} from './help-primitives.ts';
import {
  alignHelpRow,
  computeHelpDescColumn,
  displayWidth,
  resolveSafeHomeDir,
} from './resolve.ts';
import type { Locale } from './types.ts';

const CONTROL_CHAR_RE = /\p{Cc}/gu;

export function sanitizeInline(raw: string): string {
  return raw.replace(CONTROL_CHAR_RE, ' ').replace(/\s+/g, ' ').trim();
}

export function shortenHomePath(filePath: string, home: string): string {
  const normHome = home.replace(/[\\/]+$/, '');
  if (
    normHome !== '' &&
    filePath.startsWith(normHome) &&
    (filePath[normHome.length] === '/' || filePath[normHome.length] === '\\')
  ) {
    return `~${filePath.slice(normHome.length)}`;
  }
  return filePath;
}

/**
 * 渲染 `<cli> lang --help` 双语帮助。
 * 遵循全仓「单轴线右栏左对齐」规范: 用法与可选值两栏共用同一 `descCol`, 确保右侧说明严格垂直对齐。
 */
export function formatLangHelp(options: {
  binName: string;
  envVarName: string;
  configPath: string;
  locale: Locale;
  color?: boolean;
  homedir?: string;
  supportsJson?: boolean;
  docsUrl?: string;
}): string {
  const color = options.color ?? false;
  const { locale } = options;
  const safeBin = sanitizeInline(options.binName);
  const safeCfg = sanitizeInline(
    shortenHomePath(
      options.configPath,
      options.homedir ?? resolveSafeHomeDir(),
    ),
  );
  const s = createHelpStyles(color);
  const badge = s.badge(`${HELP_BAR_BLOCK} ${safeBin.toUpperCase()} LANG `);
  const { bold, dim, section, token: cyan } = s;

  const compactPrecedenceCfg = (): string => {
    const prefixCols = displayWidth(
      `--lang > ${options.envVarName} > CLIS_LANG > `,
    );
    const suffixCols = locale === 'zh' ? 7 : 5;
    if (4 + prefixCols + displayWidth(safeCfg) + suffixCols <= 80) {
      return safeCfg;
    }
    const isWinPath = safeCfg.includes('\\');
    const sep = isWinPath ? '\\' : '/';
    const segments = safeCfg.split(/[\\/]+/).filter(Boolean);
    const base = segments.at(-1) ?? safeCfg;
    const parent = segments.at(-2) ?? '';
    const tail = parent !== '' ? `${parent}${sep}${base}` : base;
    const compactEnv = isWinPath
      ? `%APPDATA%\\${tail}`
      : `$XDG_CONFIG_HOME/${tail}`;
    if (4 + prefixCols + displayWidth(compactEnv) + suffixCols <= 80) {
      return compactEnv;
    }
    const compactTail = `...${sep}${tail}`;
    if (4 + prefixCols + displayWidth(compactTail) + suffixCols <= 80) {
      return compactTail;
    }
    return `...${sep}${base}`;
  };
  const precedenceCfg = compactPrecedenceCfg();
  const cmdDefault = `${safeBin} lang`;
  const cmdSet = `${safeBin} lang <system|en|zh>`;
  const baseLefts = [
    cmdDefault,
    'system',
    'en',
    'zh',
    '--lang <lang>',
    '-h, --help',
    ...(options.supportsJson === true ? ['--json'] : []),
  ];
  const wideDescCol = computeHelpDescColumn([...baseLefts, cmdSet]);
  const maxRightCols = locale === 'zh' ? 38 : 42;
  const wrapCmdSet = 4 + wideDescCol + maxRightCols > 80;
  const descCol = wrapCmdSet
    ? Math.min(34, computeHelpDescColumn(baseLefts))
    : wideDescCol;
  const row = (styledLeft: string, plainLeft: string, desc: string): string =>
    alignHelpRow(styledLeft, plainLeft, desc, descCol);
  const cmdSetRow = (desc: string): string =>
    wrapCmdSet
      ? `    ${bold(cmdDefault)} ${cyan('<system|en|zh>')}\n${' '.repeat(4 + descCol)}${dim(desc)}`
      : row(`${bold(cmdDefault)} ${cyan('<system|en|zh>')}`, cmdSet, dim(desc));

  const rule = dim(HELP_RULE);
  const zh = locale === 'zh';
  const exitAndDocs = formatExitAndDocsSection({
    locale,
    color,
    descCol,
    exitZeroDesc: zh
      ? '成功 (含正常执行与 -h/--help)'
      : 'Success (command completed or --help)',
    exitOneDesc: zh
      ? '失败 (参数非法、配置或执行错误)'
      : 'Error (invalid arguments or runtime error)',
    docsUrl: options.docsUrl,
  });

  if (zh) {
    return [
      '',
      `  ${badge}  ${bold('界面语言设置')}`,
      `  ${dim(`查看或切换 ${safeBin} 显示语言 (独立保存, 默认跟随系统)。`)}`,
      `  ${rule}`,
      '',
      `  ${section('用法')}`,
      row(bold(cmdDefault), cmdDefault, dim('查看当前生效语言与配置来源')),
      cmdSetRow('保存该工具的默认显示语言'),
      '',
      `  ${section('可选值')}`,
      row(cyan('system'), 'system', '跟随操作系统首选语言 (默认)'),
      row(cyan('en'), 'en', '固定使用英文界面 (即使系统语言为中文)'),
      row(cyan('zh'), 'zh', '固定使用简体中文界面'),
      '',
      `  ${section('选项')}`,
      ...(options.supportsJson === true
        ? [row(cyan('--json'), '--json', dim('以 JSON 格式输出结果'))]
        : []),
      row(
        cyan('--lang <lang>'),
        '--lang <lang>',
        dim('单次覆盖语言 (system | en | zh)'),
      ),
      row(cyan('-h, --help'), '-h, --help', dim('显示本帮助')),
      '',
      `  ${section('优先级')}`,
      `    ${cyan('--lang')} > ${cyan(options.envVarName)} > ${cyan('CLIS_LANG')} > ${dim(precedenceCfg)} > ${dim('系统')}`,
      '',
      ...exitAndDocs,
    ].join('\n');
  }

  return [
    '',
    `  ${badge}  ${bold('Display Language')}`,
    `  ${dim(`Inspect or set display language for ${safeBin} (saved per tool).`)}`,
    `  ${rule}`,
    '',
    `  ${section('Usage')}`,
    row(
      bold(cmdDefault),
      cmdDefault,
      dim('Show active language and preference source'),
    ),
    cmdSetRow('Save persistent language preference'),
    '',
    `  ${section('Values')}`,
    row(cyan('system'), 'system', 'Follow OS language (default)'),
    row(cyan('en'), 'en', 'Always display in English'),
    row(cyan('zh'), 'zh', 'Always display in Simplified Chinese'),
    '',
    `  ${section('Options')}`,
    ...(options.supportsJson === true
      ? [row(cyan('--json'), '--json', dim('Emit JSON result'))]
      : []),
    row(
      cyan('--lang <lang>'),
      '--lang <lang>',
      dim('Override language for this run'),
    ),
    row(cyan('-h, --help'), '-h, --help', dim('Show this help')),
    '',
    `  ${section('Precedence')}`,
    `    ${cyan('--lang')} > ${cyan(options.envVarName)} > ${cyan('CLIS_LANG')} > ${dim(precedenceCfg)} > ${dim('OS')}`,
    '',
    ...exitAndDocs,
  ].join('\n');
}
