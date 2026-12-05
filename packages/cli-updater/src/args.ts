/**
 * `update` 子命令统一参数解析与帮助渲染 (纯函数, 零 IO)。
 * 调用方: `update.ts` (`runSelfUpdate`), 仓内全部 CLI (`sweep` / `codd` / `create-clis`) 共用同一套语法与错误文案。
 * 支持旗标: `--check` / `--force` / `--verbose` / `--pm <pm>` / `--registry <url>` / `-h, --help`。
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
import { isValidRegistryUrl } from './semver.ts';
import { sanitizeText } from './ui.ts';

/** `update` 子命令中吃值的全部旗标清单 (供 CLI 外壳透传 parser 单源引用, 防遗漏) */
export const UPDATE_VALUE_FLAGS = ['--pm', '--registry', '--lang'] as const;

/** `update` 子命令解析结果 */
export interface UpdateOptions {
  /** 仅检查远端最新版本与当前安装方式, 不执行更新 */
  check: boolean;
  /** 即使远端版本未高于当前版本, 仍强制重新安装最新版 */
  force: boolean;
  /** 实时透传包管理器原始输出 (默认静默捕获并在失败时展开尾部摘要) */
  verbose: boolean;
  /** 手动覆盖自动探测的包管理器 */
  pm?: PackageManager;
  /** 临时指定本次查询与安装使用的 npm registry */
  registry?: string;
  /** 临时指定本次自更新界面语言 */
  lang?: LangPreference;
  /** 以单行 JSON 协议输出自更新结果或错误 */
  json?: boolean;
  /** 打印 update 子命令帮助 */
  help: boolean;
}

export type ParseUpdateOutcome =
  | { ok: true; options: UpdateOptions }
  | { ok: false; message: string; json?: boolean };

const PM_SET: ReadonlySet<string> = new Set(SUPPORTED_PACKAGE_MANAGERS);

function isPackageManager(value: string): value is PackageManager {
  return PM_SET.has(value);
}

/** 校验并应用 --pm 取值 */
function applyPm(
  options: UpdateOptions,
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

/** 校验并应用 --registry 取值 */
function applyRegistry(
  options: UpdateOptions,
  value: string,
  locale: Locale,
): string | null {
  const trimmed = value.trim();
  if (!isValidRegistryUrl(trimmed)) {
    return t(
      locale,
      `参数 --registry 不是合法的 http(s) URL: "${value}"`,
      `Invalid --registry URL (must be http/https): "${value}"`,
    );
  }
  options.registry = trimmed;
  return null;
}

function applyLang(
  options: UpdateOptions,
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

/** 消费带值旗标的下一个 token (缺失或呈旗标形态时返回 null) */
function nextValueToken(argv: readonly string[], index: number): string | null {
  const next = argv[index + 1];
  if (next === undefined || next === '' || next.startsWith('-')) return null;
  return next;
}

/** 解析 `<cli> update` 之后的全部参数 */
export function parseUpdateArgs(
  argv: readonly string[],
  locale: Locale = 'zh',
  binName?: string,
): ParseUpdateOutcome {
  const options: UpdateOptions = {
    check: false,
    force: false,
    verbose: false,
    help: false,
  };
  const pmList = SUPPORTED_PACKAGE_MANAGERS.join(' | ');
  const helpCmd =
    binName !== undefined && binName.trim() !== ''
      ? `${sanitizeText(binName)} update --help`
      : 'update --help';
  let jsonRequested = false;
  let expectValue = false;
  for (let i = 0; i < argv.length; i += 1) {
    const token = argv[i]!;
    if (expectValue) {
      expectValue = false;
      if (token === '--json') {
        jsonRequested = true;
        continue;
      }
      if (token === '--' || !token.startsWith('-')) continue;
    }
    if (token === '--') break;
    if (token === '--json') {
      jsonRequested = true;
      continue;
    }
    if (token === '--pm' || token === '--registry' || token === '--lang') {
      expectValue = true;
    }
  }
  const preLang = stripLangArgs(argv, {
    fallbackLocale: locale,
    valueFlags: new Set(UPDATE_VALUE_FLAGS),
  }).lang;
  const activeLocale: Locale =
    preLang === 'en' || preLang === 'zh' ? preLang : locale;
  const usageError = (message: string): ParseUpdateOutcome => ({
    ok: false,
    message: `${message} ${t(activeLocale, `(用 ${helpCmd} 查看用法)`, `(run '${helpCmd}' for usage)`)}`,
    ...(jsonRequested ? { json: true } : {}),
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
    if (arg === '--json') {
      options.json = true;
      continue;
    }
    if (arg === '--check') {
      options.check = true;
      continue;
    }
    if (arg === '--force') {
      options.force = true;
      continue;
    }
    if (arg === '--verbose') {
      options.verbose = true;
      continue;
    }
    if (arg === '--pm') {
      const val = nextValueToken(argv, i);
      if (val === null) {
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
      i += 1;
      continue;
    }
    if (arg.startsWith('--pm=')) {
      const val = arg.slice('--pm='.length);
      if (val === '') {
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
      continue;
    }
    if (arg === '--registry') {
      const val = nextValueToken(argv, i);
      if (val === null) {
        return usageError(
          t(
            activeLocale,
            '参数 --registry 缺少取值',
            'Option --registry requires a URL value',
          ),
        );
      }
      const err = applyRegistry(options, val, activeLocale);
      if (err !== null) return usageError(err);
      i += 1;
      continue;
    }
    if (arg.startsWith('--registry=')) {
      const val = arg.slice('--registry='.length);
      if (val === '') {
        return usageError(
          t(
            activeLocale,
            '参数 --registry 缺少取值',
            'Option --registry requires a URL value',
          ),
        );
      }
      const err = applyRegistry(options, val, activeLocale);
      if (err !== null) return usageError(err);
      continue;
    }
    if (arg === '--lang') {
      const val = nextValueToken(argv, i);
      if (val === null) {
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
      i += 1;
      continue;
    }
    if (arg.startsWith('--lang=')) {
      const val = arg.slice('--lang='.length);
      if (val === '') {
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
      continue;
    }
    return usageError(
      t(
        activeLocale,
        `子命令 update 不支持参数: ${arg}`,
        `Unknown option for 'update': ${arg}`,
      ),
    );
  }

  return { ok: true, options };
}

/**
 * 渲染统一的 `update` 子命令帮助文本 (与主视图同源标准 SGR 单色系, color=false 时零 ANSI 逐字等价)。
 * 遵循全仓「单轴线右栏左对齐」规范: 选项与说明两栏共用同一 `descCol` 列线, 禁止分段各自缩进。
 */
export function formatUpdateHelp(
  binName: string,
  packageName: string,
  color = false,
  locale: Locale = 'zh',
  docsUrl?: string,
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
  const badge = makeBadge(`${HELP_BAR_BLOCK} ${safeBin.toUpperCase()} UPDATE `);
  const pmList = SUPPORTED_PACKAGE_MANAGERS.join(' | ');
  const zh = locale !== 'en';
  const options: ReadonlyArray<readonly [string, string | undefined, string]> =
    zh
      ? [
          ['--check', undefined, '仅检查最新版本与当前安装方式, 不执行更新'],
          ['--pm', '<管理器>', `指定包管理器 (${pmList})`],
          ['--registry', '<url>', '临时指定本次查询与更新所用的 npm registry'],
          ['--force', undefined, '即使已是最新版本仍强制重新安装'],
          ['--verbose', undefined, '实时显示包管理器原始输出 (默认静默接管)'],
          ['--json', undefined, '以 JSON 格式输出更新检查或升级结果'],
          ['--lang', '<语言>', '临时指定本次显示语言 (system | en | zh)'],
        ]
      : [
          [
            '--check',
            undefined,
            'Check latest version and install origin without upgrading',
          ],
          ['--pm', '<manager>', `Package manager (${pmList})`],
          ['--registry', '<url>', 'Use a custom npm registry URL for this run'],
          [
            '--force',
            undefined,
            'Reinstall latest version even if already up to date',
          ],
          [
            '--verbose',
            undefined,
            'Stream raw package manager output (default: quiet)',
          ],
          ['--json', undefined, 'Emit update status or result as JSON'],
          [
            '--lang',
            '<lang>',
            'Display language for this run (system | en | zh)',
          ],
        ];
  const metaOptions: ReadonlyArray<
    readonly [string, string | undefined, string]
  > = [['-h, --help', undefined, zh ? '显示本帮助' : 'Show this help message']];
  const notes: ReadonlyArray<readonly [string, string]> = zh
    ? [
        ['识别依据', '按磁盘真实落位路径判定, 不受 bun/node 切换影响'],
        ['安全边界', 'npx/dlx/本地依赖不覆盖; 源码软链卸载转全局安装'],
        ['环境隔离', '更新子进程运行于空临时目录, 隔离 cwd 配置干扰'],
        ['镜像源', '读 ~/.bunfig.toml (bun) 或 ~/.npmrc, 缺省官方源'],
      ]
    : [
        [
          'Detection',
          'Resolved from package path on disk, runtime-independent',
        ],
        ['Safety', 'Skips npx/dlx/local; unlinks source links on switch'],
        [
          'Isolation',
          'Runs in clean temp dir with lifecycle env vars stripped',
        ],
        [
          'Registry',
          'Reads ~/.bunfig.toml (bun) or ~/.npmrc; default npmjs.org',
        ],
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
      ? '成功 (含 --check 与 -h/--help)'
      : 'Success (including --check and --help)',
    exitOneDesc: zh
      ? '失败 (参数非法、网络或更新出错)'
      : 'Error (invalid args, network, or upgrade error)',
    docsUrl: docsUrl !== undefined ? sanitizeText(docsUrl) : undefined,
  });

  const badgePlain = `${HELP_BAR_BLOCK} ${safeBin.toUpperCase()} UPDATE `;
  const titleLabel = zh ? '自更新工具' : 'Self-Update';
  const headerSingle = `  ${badgePlain}  ${titleLabel} (${safePkg})`;
  const headerLines =
    displayWidth(headerSingle) <= 80
      ? [`  ${badge}  ${bold(titleLabel)} ${dim(`(${safePkg})`)}`]
      : [`  ${badge}  ${bold(titleLabel)}`, `  ${dim(`(${safePkg})`)}`];

  return [
    '',
    ...headerLines,
    `  ${dim(zh ? '自动识别安装源 (脚本 / Homebrew / bun / npm / pnpm / yarn / volta) 并升级。' : 'Auto-detects origin (script / Homebrew / bun / npm / pnpm / yarn / volta).')}`,
    `  ${dim(HELP_RULE)}`,
    '',
    `  ${section(zh ? '用法' : 'Usage')}`,
    `    ${bold(`${safeBin} update`)} ${dim(zh ? '[选项]' : '[options]')}`,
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
