/**
 * `uninstall` 子命令统一参数解析与帮助渲染 (纯函数, 零 IO)。
 * 默认执行最彻底清理 (CLI 本体 + XDG 配置目录 + 工具自注册钩子),
 * 通用旗标仅覆盖 `--keep-config` / `--dry-run` / `-y, --yes` / `--json` / `--pm` / `--verbose`;
 * 各工具专属保留选项通过 `keepFlags` 声明式注入, 本库不硬编码任何单一工具概念。
 */
import {
  HELP_BAR_BLOCK,
  HELP_RULE,
  type LangPreference,
  type Locale,
  alignHelpRow,
  computeHelpDescColumn,
  createHelpStyles,
  displayWidth,
  formatExitAndDocsSection,
  parseLangPreference,
  stripLangArgs,
  t,
} from '@iyowei/cli-i18n';

import { type PackageManager, SUPPORTED_PACKAGE_MANAGERS } from './detect.ts';
import { sanitizeText } from './ui.ts';

/** `uninstall` 子命令中吃值的全部旗标清单 (供 CLI 外壳透传 parser 单源引用, 防遗漏) */
export const UNINSTALL_VALUE_FLAGS = ['--pm', '--lang'] as const;

/** 工具专属的可选保留旗标声明 (由具体 CLI 注册, cli-updater 零硬编码业务概念) */
export interface UninstallKeepFlagSpec {
  /** 唯一键 (例如 'service' / 'cache', 将透传进钩子上下文的 keptFlags) */
  key: string;
  /** 长选项名 (如 '--keep-cache') */
  flag: string;
  /** 中文帮助文案 */
  descZh: string;
  /** 英文帮助文案 */
  descEn: string;
}

/** `uninstall` 子命令解析结果 */
export interface UninstallOptions {
  /** 跳过交互确认 (非 TTY 与 --json 执行模式必传) */
  yes: boolean;
  /** 仅预览待清理项与卸载命令, 零副作用 */
  dryRun: boolean;
  /** 保留用户配置目录 (~/.config/<tool> 或 %APPDATA%/<tool>) */
  keepConfig: boolean;
  /** 命中的工具专属保留旗标 key 列表 (按声明顺序去重) */
  keptFlags: string[];
  /** 实时透传包管理器原始输出 (默认静默捕获并在失败时展开尾部摘要) */
  verbose: boolean;
  /** 手动覆盖自动探测的全局包管理器 */
  pm?: PackageManager;
  /** 临时指定本次界面语言 */
  lang?: LangPreference;
  /** 以结构化 JSON 格式输出预览、结果或错误 */
  json: boolean;
  /** 打印 uninstall 子命令帮助 */
  help: boolean;
}

export type ParseUninstallOutcome =
  | { ok: true; options: UninstallOptions }
  | { ok: false; message: string; json: boolean };

export interface ParseUninstallConfig {
  binName?: string;
  keepFlags?: readonly UninstallKeepFlagSpec[];
}

export interface FormatUninstallHelpOptions {
  docsUrl?: string;
  keepFlags?: readonly UninstallKeepFlagSpec[];
  defaultSummaryZh?: string;
  defaultSummaryEn?: string;
}

const PM_SET: ReadonlySet<string> = new Set(SUPPORTED_PACKAGE_MANAGERS);

function isPackageManager(value: string): value is PackageManager {
  return PM_SET.has(value);
}

function nextValueToken(argv: readonly string[], index: number): string | null {
  const next = argv[index + 1];
  if (next === undefined || next === '' || next.startsWith('-')) return null;
  return next;
}

function hasJsonFlagBeforeDashDash(argv: readonly string[]): boolean {
  let expectValue = false;
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i]!;
    if (expectValue) {
      expectValue = false;
      if (arg === '--json') return true;
      if (arg === '--' || !arg.startsWith('-')) continue;
    }
    if (arg === '--') break;
    if (arg === '--json') return true;
    if (arg === '--pm' || arg === '--lang') expectValue = true;
  }
  return false;
}

function applyPm(
  options: UninstallOptions,
  value: string,
  locale: Locale,
): string | null {
  const normalized = value.trim().toLowerCase();
  const list = SUPPORTED_PACKAGE_MANAGERS.join(' | ');
  if (!isPackageManager(normalized)) {
    return t(
      locale,
      `参数 --pm 不支持 "${value}" (可选值: ${list})`,
      `Invalid --pm value "${value}" (expected: ${list})`,
    );
  }
  options.pm = normalized;
  return null;
}

function applyLang(
  options: UninstallOptions,
  value: string,
  locale: Locale,
): string | null {
  const parsed = parseLangPreference(value);
  if (parsed === null) {
    return t(
      locale,
      `参数 --lang 不支持 "${value}" (可选值: system | en | zh)`,
      `Invalid --lang value "${value}" (expected: system | en | zh)`,
    );
  }
  options.lang = parsed;
  return null;
}

/** 解析 `<cli> uninstall` 之后的全部参数 */
export function parseUninstallArgs(
  argv: readonly string[],
  locale: Locale = 'zh',
  config: ParseUninstallConfig = {},
): ParseUninstallOutcome {
  const options: UninstallOptions = {
    yes: false,
    dryRun: false,
    keepConfig: false,
    keptFlags: [],
    verbose: false,
    json: false,
    help: false,
  };
  const customFlagMap = new Map<string, string>();
  for (const spec of config.keepFlags ?? []) {
    customFlagMap.set(spec.flag, spec.key);
  }
  const wantJson = hasJsonFlagBeforeDashDash(argv);
  const pmList = SUPPORTED_PACKAGE_MANAGERS.join(' | ');
  const helpCmd =
    config.binName !== undefined && config.binName.trim() !== ''
      ? `${sanitizeText(config.binName)} uninstall --help`
      : 'uninstall --help';
  const preLang = stripLangArgs(argv, {
    fallbackLocale: locale,
    valueFlags: new Set(UNINSTALL_VALUE_FLAGS),
  }).lang;
  const activeLocale: Locale =
    preLang === 'en' || preLang === 'zh' ? preLang : locale;
  const usageError = (message: string): ParseUninstallOutcome => ({
    ok: false,
    json: wantJson,
    message: `${message} ${t(activeLocale, `(用 ${helpCmd} 查看用法)`, `(run '${helpCmd}' for usage)`)}`,
  });

  let afterDashDash = false;
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i]!;
    if (!afterDashDash && arg === '--') {
      afterDashDash = true;
      continue;
    }
    if (afterDashDash || !arg.startsWith('-')) {
      return usageError(
        t(activeLocale, `多余的参数: ${arg}`, `Unexpected argument: ${arg}`),
      );
    }
    if (arg === '--help' || arg === '-h') {
      options.help = true;
      continue;
    }
    if (arg === '--yes' || arg === '-y') {
      options.yes = true;
      continue;
    }
    if (arg === '--dry-run') {
      options.dryRun = true;
      continue;
    }
    if (arg === '--keep-config') {
      options.keepConfig = true;
      continue;
    }
    const customKey = customFlagMap.get(arg);
    if (customKey !== undefined) {
      if (!options.keptFlags.includes(customKey)) {
        options.keptFlags.push(customKey);
      }
      continue;
    }
    if (arg === '--verbose') {
      options.verbose = true;
      continue;
    }
    if (arg === '--json') {
      options.json = true;
      continue;
    }
    if (arg === '--pm' || arg.startsWith('--pm=')) {
      const val =
        arg === '--pm' ? nextValueToken(argv, i) : arg.slice('--pm='.length);
      if (val === null || val === '') {
        return usageError(
          t(
            activeLocale,
            `参数 --pm 缺少取值 (可选值: ${pmList})`,
            `Option --pm requires a value (expected: ${pmList})`,
          ),
        );
      }
      const err = applyPm(options, val, activeLocale);
      if (err !== null) return usageError(err);
      if (arg === '--pm') i += 1;
      continue;
    }
    if (arg === '--lang' || arg.startsWith('--lang=')) {
      const val =
        arg === '--lang'
          ? nextValueToken(argv, i)
          : arg.slice('--lang='.length);
      if (val === null || val === '') {
        return usageError(
          t(
            activeLocale,
            '参数 --lang 缺少取值 (可选值: system | en | zh)',
            'Option --lang requires a value (expected: system | en | zh)',
          ),
        );
      }
      const err = applyLang(options, val, activeLocale);
      if (err !== null) return usageError(err);
      if (arg === '--lang') i += 1;
      continue;
    }
    return usageError(
      t(
        activeLocale,
        `子命令 uninstall 不支持参数: ${arg}`,
        `Unknown option for 'uninstall': ${arg}`,
      ),
    );
  }

  return { ok: true, options };
}

/** 渲染统一的 `uninstall` 子命令帮助文本 (中英双语, 严格 <= 80 显示列, color=false 零 ANSI) */
export function formatUninstallHelp(
  binName: string,
  packageName: string,
  color = false,
  locale: Locale = 'zh',
  helpOpts: FormatUninstallHelpOptions = {},
): string {
  const safeBin = sanitizeText(binName);
  const safePkg = sanitizeText(packageName);
  const {
    badge: makeBadge,
    bold,
    dim,
    section,
    token,
  } = createHelpStyles(color);
  const badge = makeBadge(
    `${HELP_BAR_BLOCK} ${safeBin.toUpperCase()} UNINSTALL `,
  );
  const pmList = SUPPORTED_PACKAGE_MANAGERS.join(' | ');
  const zh = locale !== 'en';
  const extraOptionRows: Array<readonly [string, string | undefined, string]> =
    (helpOpts.keepFlags ?? []).map((spec) => [
      spec.flag,
      undefined,
      zh ? spec.descZh : spec.descEn,
    ]);

  const options: Array<readonly [string, string | undefined, string]> = zh
    ? [
        ['--dry-run', undefined, '仅预览将清理的本体、配置与命令, 不执行卸载'],
        ['-y, --yes', undefined, '跳过交互确认 (非 TTY 与 --json 必传)'],
        [
          '--keep-config',
          undefined,
          '保留配置目录 (~/.config/<工具>), 适合重装',
        ],
        ...extraOptionRows,
        ['--pm', '<管理器>', `指定全局包管理器 (${pmList})`],
        ['--verbose', undefined, '实时显示包管理器原始输出 (默认静默接管)'],
        ['--json', undefined, '以 JSON 格式输出卸载预览或执行结果'],
        ['--lang', '<语言>', '临时指定本次显示语言 (system | en | zh)'],
      ]
    : [
        [
          '--dry-run',
          undefined,
          'Preview uninstall actions without modifying disk',
        ],
        [
          '-y, --yes',
          undefined,
          'Skip confirmation (required in non-TTY / --json)',
        ],
        [
          '--keep-config',
          undefined,
          'Keep user config directory for reinstall',
        ],
        ...extraOptionRows,
        ['--pm', '<manager>', `Global package manager (${pmList})`],
        [
          '--verbose',
          undefined,
          'Stream raw package manager output (default quiet)',
        ],
        ['--json', undefined, 'Emit uninstall plan or result as JSON'],
        [
          '--lang',
          '<lang>',
          'Display language for this run (system | en | zh)',
        ],
      ];

  const metaOptions: ReadonlyArray<
    readonly [string, string | undefined, string]
  > = [['-h, --help', undefined, zh ? '显示本帮助' : 'Show this help message']];

  const defaultCleanDesc = zh
    ? (helpOpts.defaultSummaryZh ??
      '默认卸载本体并清理工具配置目录 (一键脚本末项回收 runtime)')
    : (helpOpts.defaultSummaryEn ??
      'Removes CLI, tool config dir, and unused script runtime');

  const notes: ReadonlyArray<readonly [string, string]> = zh
    ? [
        ['彻底清理', defaultCleanDesc],
        ['安全护栏', '交互先预览再确认; 非 TTY / --json 缺 --yes 拒绝执行'],
        ['来源边界', '源码检出、npx/bunx 与本地项目依赖拒绝自卸载'],
      ]
    : [
        ['Default', defaultCleanDesc],
        ['Safety', 'Confirms in TTY; non-TTY / --json requires --yes'],
        ['Guard', 'Refuses source checkouts, npx/bunx, and local deps'],
      ];

  const descCol = computeHelpDescColumn([
    ...options.map(([f, a]) => (a === undefined ? f : `${f} ${a}`)),
    ...metaOptions.map(([f, a]) => (a === undefined ? f : `${f} ${a}`)),
    ...notes.map(([k]) => k),
  ]);
  const optLine = ([f, a, d]: readonly [
    string,
    string | undefined,
    string,
  ]): string => {
    const plain = a === undefined ? f : `${f} ${a}`;
    const styled = a === undefined ? token(f) : `${token(f)} ${dim(a)}`;
    return alignHelpRow(styled, plain, dim(d), descCol);
  };
  const exitAndDocs = formatExitAndDocsSection({
    locale: zh ? 'zh' : 'en',
    color,
    descCol,
    exitZeroDesc: zh
      ? '成功 (含 --dry-run、取消与 -h/--help)'
      : 'Success (including --dry-run, cancel, --help)',
    exitOneDesc: zh
      ? '失败 (参数非法、缺 --yes、受拒来源或卸载出错)'
      : 'Error (bad args, missing --yes, or uninstall error)',
    docsUrl:
      helpOpts.docsUrl !== undefined
        ? sanitizeText(helpOpts.docsUrl)
        : undefined,
  });

  const badgePlain = `${HELP_BAR_BLOCK} ${safeBin.toUpperCase()} UNINSTALL `;
  const titleLabel = zh ? '彻底卸载工具' : 'Self-Uninstall';
  const headerSingle = `  ${badgePlain}  ${titleLabel} (${safePkg})`;
  const headerLines =
    displayWidth(headerSingle) <= 80
      ? [`  ${badge}  ${bold(titleLabel)} ${dim(`(${safePkg})`)}`]
      : [`  ${badge}  ${bold(titleLabel)}`, `  ${dim(`(${safePkg})`)}`];

  return [
    '',
    ...headerLines,
    `  ${dim(zh ? '自动识别安装源 (脚本 / Homebrew / bun / npm / pnpm / yarn / volta) 并卸载。' : 'Detects install origin (script / Homebrew / bun / npm / pnpm / yarn / volta).')}`,
    `  ${dim(HELP_RULE)}`,
    '',
    `  ${section(zh ? '用法' : 'Usage')}`,
    `    ${bold(`${safeBin} uninstall`)} ${dim(zh ? '[选项]' : '[options]')}`,
    '',
    `  ${section(zh ? '选项' : 'Options')}`,
    ...options.map(optLine),
    '',
    ...metaOptions.map(optLine),
    '',
    `  ${section(zh ? '说明' : 'Notes')}`,
    ...notes.map(([k, d]) => alignHelpRow(bold(k), k, dim(d), descCol)),
    '',
    ...exitAndDocs,
  ].join('\n');
}
