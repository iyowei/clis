/**
 * 统一 `<cli> lang [system|en|zh]` 子命令编排与 Apple HIG 风格双语视图渲染。
 */
import { detectColorChannels } from '@iyowei/cli-tty';

import { parseLangPreference } from './detect.ts';
import {
  HELP_BAR_BLOCK,
  createHelpStyles,
  paintHelp,
} from './help-primitives.ts';
import {
  formatLangHelp,
  sanitizeInline,
  shortenHomePath,
} from './lang-help.ts';
import {
  displayWidth,
  resolveCliLocale,
  resolveSafeHomeDir,
  t,
  writePersistedLang,
} from './resolve.ts';
import type {
  LangCommandOptions,
  LangPreference,
  Locale,
  ResolvedLocale,
} from './types.ts';

export { formatLangHelp };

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
  const home = resolveSafeHomeDir({
    homedir: options.homedir,
    env,
    platform: options.platform,
  });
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
    const safe = sanitizeInline(message);
    if (wantJson) {
      const payload = JSON.stringify({
        ok: false,
        error: { code, message: safe },
      });
      if (options.err !== undefined) {
        options.err(payload);
      } else {
        process.stderr.write(`${payload}\n`);
      }
      return;
    }
    err(safe);
  };

  const badOpt = preDash.find(
    (tok) => tok !== '--help' && tok !== '-h' && tok.startsWith('-'),
  );
  if (badOpt !== undefined) {
    emitErr(
      'INVALID_ARGUMENT',
      t(current.locale, `未知选项: ${badOpt}`, `Unknown option: ${badOpt}`),
    );
    return invalidCode;
  }

  if (preDash.includes('--help') || preDash.includes('-h')) {
    const extraPos = [
      ...preDash.filter((tok) => tok !== '--help' && tok !== '-h'),
      ...postDash,
    ];
    if (extraPos.length > 0) {
      emitErr(
        'INVALID_ARGUMENT',
        t(
          current.locale,
          `多余的参数: ${extraPos[0]} (用 ${options.binName} lang --help 查看用法)`,
          `Unexpected argument: ${extraPos[0]} (run '${options.binName} lang --help' for usage)`,
        ),
      );
      return invalidCode;
    }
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
