/**
 * 统一 `<cli> lang [system|en|zh]` 子命令编排与 Apple HIG 风格双语视图渲染。
 */
import { homedir as osHomedir } from 'node:os';

import { detectColorChannels } from '@iyowei/cli-tty';

import { parseLangPreference } from './detect.ts';
import {
  HELP_BAR_BLOCK,
  HELP_RULE,
  createHelpStyles,
  formatExitAndDocsSection,
  paintHelp,
} from './help-primitives.ts';
import {
  alignHelpRow,
  computeHelpDescColumn,
  displayWidth,
  resolveCliLocale,
  t,
  writePersistedLang,
} from './resolve.ts';
import type {
  LangCommandOptions,
  LangPreference,
  Locale,
  ResolvedLocale,
} from './types.ts';

const CONTROL_CHAR_RE = /\p{Cc}/gu;

function sanitizeInline(raw: string): string {
  return raw.replace(CONTROL_CHAR_RE, ' ').replace(/\s+/g, ' ').trim();
}

function shortenHomePath(filePath: string, home: string): string {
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

function formatLocaleName(locale: Locale): string {
  return locale === 'zh' ? '简体中文 (zh)' : 'English (en)';
}

function formatSourceNote(resolved: ResolvedLocale, locale: Locale): string {
  switch (resolved.source) {
    case 'default':
      return t(locale, '默认跟随系统', 'default · system');
    case 'config':
      return resolved.preference === 'system'
        ? t(locale, '已保存 · 跟随系统', 'saved · system')
        : t(locale, '已保存配置', 'saved');
    case 'flag':
      return t(locale, '本次 --lang 覆盖', 'overridden via --lang');
    case 'tool-env':
      return t(
        locale,
        `环境变量 ${resolved.envVarName} 覆盖`,
        `overridden via ${resolved.envVarName}`,
      );
    case 'suite-env':
      return t(locale, '环境变量 CLIS_LANG 覆盖', 'overridden via CLIS_LANG');
  }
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
    shortenHomePath(options.configPath, options.homedir ?? osHomedir()),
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
    return `...${sep}${tail}`;
  };
  const precedenceCfg = compactPrecedenceCfg();
  const cmdDefault = `${safeBin} lang`;
  const cmdSet = `${safeBin} lang <system|en|zh>`;
  const descCol = computeHelpDescColumn([
    cmdDefault,
    cmdSet,
    'system',
    'en',
    'zh',
    '--lang <lang>',
    '-h, --help',
    ...(options.supportsJson === true ? ['--json'] : []),
  ]);
  const row = (styledLeft: string, plainLeft: string, desc: string): string =>
    alignHelpRow(styledLeft, plainLeft, desc, descCol);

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
      row(
        `${bold(cmdDefault)} ${cyan('<system|en|zh>')}`,
        cmdSet,
        dim('保存该工具的默认显示语言'),
      ),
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
    row(
      `${bold(cmdDefault)} ${cyan('<system|en|zh>')}`,
      cmdSet,
      dim('Save persistent language preference'),
    ),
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

function resolveDashboardTitle(
  locale: Locale,
  updatedTo: LangPreference | undefined,
): string {
  if (updatedTo === undefined) return t(locale, '语言偏好', 'Language');
  if (updatedTo === 'system') {
    return t(locale, '已恢复跟随系统语言', 'Following System Language');
  }
  return t(locale, '已更新显示语言', 'Language Updated');
}

function resolveUpdatedSummary(
  locale: Locale,
  updatedTo: LangPreference,
  systemLocale: Locale,
): string {
  if (updatedTo === 'system') {
    return t(
      locale,
      '已保存为默认 system · 自动跟随操作系统语言',
      'Saved default (system) · Follows operating system language',
    );
  }
  if (updatedTo === 'en' && systemLocale === 'zh') {
    return t(
      locale,
      '已保存偏好 (en) · 优先于中文系统语言展示',
      'Saved preference (en) · Overrides Chinese system language',
    );
  }
  if (updatedTo === 'zh' && systemLocale === 'en') {
    return t(
      locale,
      '已保存偏好 (zh) · 优先于英文系统语言展示',
      'Saved preference (zh) · Overrides English system language',
    );
  }
  return t(
    locale,
    `已保存语言偏好 (${updatedTo})`,
    `Saved language preference (${updatedTo})`,
  );
}

function renderLangDashboard(options: {
  binName: string;
  resolved: ResolvedLocale;
  updatedTo?: LangPreference;
  color: boolean;
  home: string;
}): string {
  const { binName, resolved, updatedTo, color, home } = options;
  const { locale } = resolved;
  const safeBin = sanitizeInline(binName);
  const {
    badge: makeBadge,
    bold,
    dim,
    token: cyan,
    green,
  } = createHelpStyles(color);
  const badge = makeBadge(`${HELP_BAR_BLOCK} ${safeBin.toUpperCase()} `);

  const title = resolveDashboardTitle(locale, updatedTo);

  const labelCols = locale === 'zh' ? 12 : 14;
  const kv = (label: string, val: string): string => {
    const pad = ' '.repeat(Math.max(2, labelCols - displayWidth(label)));
    return `  ${dim(label)}${pad}${val}`;
  };

  const sysTag = sanitizeInline(resolved.system.rawTag);
  const sysText = `${sysTag} ${dim('→')} ${resolved.system.locale}`;
  const prefText = `${cyan(resolved.preference)} ${dim(`(${formatSourceNote(resolved, locale)})`)}`;
  const cfgShort = sanitizeInline(shortenHomePath(resolved.configPath, home));

  const rows = [
    '',
    `  ${badge}  ${bold(title)}`,
    '',
    kv(t(locale, '当前生效', 'Active'), bold(formatLocaleName(locale))),
    kv(t(locale, '自定义项', 'Preference'), prefText),
    kv(t(locale, '系统语言', 'System'), sysText),
    kv(t(locale, '配置文件', 'Config'), dim(cfgShort)),
    '',
  ];

  if (updatedTo !== undefined) {
    const summary = resolveUpdatedSummary(
      locale,
      updatedTo,
      resolved.system.locale,
    );
    rows.push(`  ${green('✓')} ${dim(summary)}`);
  } else {
    rows.push(
      `  ${dim(
        t(
          locale,
          `切换语言: ${safeBin} lang <system|en|zh>`,
          `Switch language: ${safeBin} lang <system|en|zh>`,
        ),
      )}`,
    );
  }

  return rows.join('\n');
}

/** 执行 `<cli> lang [system|en|zh]` 子命令并返回退出码 */
export function runLangCommand(options: LangCommandOptions): number {
  const env = options.env ?? process.env;
  const home = options.homedir ?? env.HOME ?? osHomedir();
  const colors = options.color ?? detectColorChannels(env);
  const invalidCode = options.invalidExitCode ?? 1;
  const out =
    options.out ?? ((line: string) => process.stdout.write(`${line}\n`));
  const err =
    options.err ??
    ((line: string) => {
      const safe = sanitizeInline(line);
      const prefix = colors.stderr ? `${paintHelp('✗', '1;31', true)} ` : '';
      process.stderr.write(`${prefix}${safe}\n`);
    });

  const current = resolveCliLocale(options);
  const dashIdx = options.argv.indexOf('--');
  const rawPreDash =
    dashIdx === -1 ? options.argv : options.argv.slice(0, dashIdx);
  const postDash = dashIdx === -1 ? [] : options.argv.slice(dashIdx + 1);
  const wantJson = options.json === true || rawPreDash.includes('--json');
  const preDash = rawPreDash.filter((tok) => tok !== '--json');
  const args = [...preDash, ...postDash];

  const emitErr = (code: string, message: string): void => {
    if (wantJson) {
      const payload = JSON.stringify({ ok: false, error: { code, message } });
      if (options.err !== undefined) {
        options.err(payload);
      } else {
        process.stderr.write(`${payload}\n`);
      }
      return;
    }
    err(message);
  };

  if (preDash.includes('--help') || preDash.includes('-h')) {
    const help = formatLangHelp({
      binName: options.binName,
      envVarName: current.envVarName,
      configPath: current.configPath,
      locale: current.locale,
      color: wantJson ? false : colors.stdout,
      homedir: home,
      supportsJson: options.supportsJson,
      docsUrl: options.docsUrl,
    });
    out(wantJson ? JSON.stringify({ ok: true, help }, null, 2) : help);
    return 0;
  }

  if (args.length === 0) {
    out(
      wantJson
        ? JSON.stringify(
            { ok: true, tool: options.toolName, ...current },
            null,
            2,
          )
        : renderLangDashboard({
            binName: options.binName,
            resolved: current,
            color: colors.stdout,
            home,
          }),
    );
    return 0;
  }

  if (args.length > 1) {
    emitErr(
      'INVALID_ARGUMENT',
      t(
        current.locale,
        `子命令 lang 至多接受 1 个参数 (用法: ${options.binName} lang [system|en|zh])`,
        `Too many arguments for 'lang' (usage: ${options.binName} lang [system|en|zh])`,
      ),
    );
    return invalidCode;
  }

  const rawTarget = args[0]!;
  const target = parseLangPreference(rawTarget);
  if (target === null) {
    emitErr(
      'INVALID_ARGUMENT',
      t(
        current.locale,
        `不支持的语言选项 "${rawTarget}" (可选值: system | en | zh)`,
        `Unsupported language "${rawTarget}" (expected: system | en | zh)`,
      ),
    );
    return invalidCode;
  }

  try {
    writePersistedLang(current.configPath, target);
  } catch (error) {
    const msg = error instanceof Error ? error.message : String(error);
    emitErr(
      'CONFIG_WRITE_FAILED',
      t(
        current.locale,
        `写入语言配置失败 (${current.configPath}): ${msg}`,
        `Failed to save language preference (${current.configPath}): ${msg}`,
      ),
    );
    return 1;
  }

  // 重新解析保存后的真实生效状态 (遵循 --lang > <TOOL>_LANG > CLIS_LANG > lang.json 优先级)
  const updated = resolveCliLocale({
    ...options,
    flag: options.flag,
    env,
  });

  out(
    wantJson
      ? JSON.stringify(
          {
            ok: true,
            updated: true,
            tool: options.toolName,
            savedPreference: target,
            ...updated,
          },
          null,
          2,
        )
      : renderLangDashboard({
          binName: options.binName,
          resolved: updated,
          updatedTo: target,
          color: colors.stdout,
          home,
        }),
  );
  return 0;
}
