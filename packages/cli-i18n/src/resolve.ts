/**
 * 按工具独立的语言配置读写、四层优先级决策、`--lang` 参数剥离与终端混排列宽工具。
 */
import { existsSync, readFileSync } from 'node:fs';

import { displayWidth, padEndDisplay, padStartDisplay } from '@iyowei/cli-tty';

import { detectSystemLocale, parseLangPreference } from './detect.ts';
import {
  WIN32_ABS_PATH_RE,
  hasEnvKey,
  isAbsoluteAnyPlatform,
  isAbsoluteForPlatform,
  readEnvValue,
  resolveSafeLangFilePath,
  safeOsHomedir,
  safeUserInfoHome,
  writeLangFileAtomic,
} from './safe-fs.ts';
import type {
  LangPreference,
  Locale,
  ResolveLocaleOptions,
  ResolvedLocale,
} from './types.ts';

export { displayWidth, padEndDisplay, padStartDisplay };

/** 由工具名派生专属语言环境变量名 (`fan` -> `FAN_LANG`, `create-clis` -> `CREATE_CLIS_LANG`) */
export function defaultToolLangEnvVar(toolName: string): string {
  const prefix = toolName
    .trim()
    .replace(/[^A-Za-z0-9]+/g, '_')
    .replace(/^_+|_+$/g, '')
    .toUpperCase();
  return `${prefix}_LANG`;
}

function resolveWin32HomeFromEnv(
  env: Record<string, string | undefined>,
): string {
  if (hasEnvKey(env, 'USERPROFILE', 'win32')) {
    const profile = readEnvValue(env, 'USERPROFILE', 'win32');
    return profile !== '' && WIN32_ABS_PATH_RE.test(profile) ? profile : '';
  }
  const drive = readEnvValue(env, 'HOMEDRIVE', 'win32');
  const homePath = readEnvValue(env, 'HOMEPATH', 'win32');
  if (drive !== '' && homePath !== '') {
    const combined = `${drive}${homePath}`;
    if (WIN32_ABS_PATH_RE.test(combined)) return combined;
  }
  return '';
}

function normalizeWinCompare(p: string): string {
  return p.replaceAll('\\', '/').replace(/\/+$/, '').toLowerCase();
}

function hasDotDotSegment(p: string): boolean {
  return p.split(/[\\/]/).includes('..');
}

function joinRawPosix(base: string, ...parts: string[]): string {
  const clean = base.replace(/\/+$/, '') || '/';
  return clean === '/' ? `/${parts.join('/')}` : `${clean}/${parts.join('/')}`;
}

function joinRawWin32(base: string, ...parts: string[]): string {
  const clean = base.replace(/[/\\]+$/, '');
  return `${clean}\\${parts.join('\\')}`;
}

/** 安全解析非空绝对家目录: 跳过空串与相对 HOME, 兼容跨平台测试注入的任意绝对 homedir (真实落盘另由 assertSafeLangPath 严检宿主平台风味) */
export function resolveSafeHomeDir(
  options: {
    homedir?: string;
    env?: Record<string, string | undefined>;
    platform?: NodeJS.Platform;
  } = {},
): string {
  const platform = options.platform ?? process.platform;
  const env = options.env ?? process.env;
  if (options.homedir !== undefined) {
    const explicit = options.homedir.trim();
    return explicit !== '' && isAbsoluteAnyPlatform(explicit) ? explicit : '';
  }

  if (platform === 'win32') {
    if (
      hasEnvKey(env, 'USERPROFILE', 'win32') ||
      hasEnvKey(env, 'HOMEDRIVE', 'win32') ||
      hasEnvKey(env, 'HOMEPATH', 'win32')
    ) {
      return resolveWin32HomeFromEnv(env);
    }
  } else if (hasEnvKey(env, 'HOME', platform)) {
    const envHome = readEnvValue(env, 'HOME', platform);
    return envHome !== '' && envHome.startsWith('/') ? envHome : '';
  }

  const isTargetAbs = (p: string): boolean =>
    isAbsoluteForPlatform(p, platform);
  const fromOs = safeOsHomedir();
  if (fromOs !== '' && isTargetAbs(fromOs)) return fromOs;

  const fromPasswd = safeUserInfoHome();
  if (fromPasswd !== '' && isTargetAbs(fromPasswd)) {
    return fromPasswd;
  }
  return '';
}

/** 计算单个 CLI 工具独立的持久化语言配置文件路径 (`~/.config/<tool>/lang.json` 或 `%APPDATA%\<tool>\lang.json`) */
export function resolveLangConfigPath(options: {
  toolName: string;
  platform?: NodeJS.Platform;
  homedir?: string;
  env?: Record<string, string | undefined>;
}): string {
  const platform = options.platform ?? process.platform;
  const env = options.env ?? process.env;
  const hasExplicitHome = options.homedir !== undefined;
  const home = resolveSafeHomeDir({
    homedir: options.homedir,
    env,
    platform,
  });
  if (platform === 'win32') {
    const appData = readEnvValue(env, 'APPDATA', 'win32');
    const honorAppData =
      appData !== '' &&
      WIN32_ABS_PATH_RE.test(appData) &&
      (!hasExplicitHome ||
        (home !== '' &&
          !hasDotDotSegment(appData) &&
          (normalizeWinCompare(appData) === normalizeWinCompare(home) ||
            normalizeWinCompare(appData).startsWith(
              `${normalizeWinCompare(home)}/`,
            ))));
    if (honorAppData) {
      // 保留原始未折叠路径段, 避免 `link\..` 在进入软链祖先链守卫前被词法消去
      return joinRawWin32(appData, options.toolName, 'lang.json');
    }
    const base = hasExplicitHome ? home : resolveWin32HomeFromEnv(env) || home;
    if (base === '') return '';
    return joinRawWin32(
      base,
      'AppData',
      'Roaming',
      options.toolName,
      'lang.json',
    );
  }
  const xdgConfig = env.XDG_CONFIG_HOME?.trim();
  const normPosixHome = home.replace(/\/+$/, '') || '/';
  const honorXdg =
    xdgConfig !== undefined &&
    xdgConfig !== '' &&
    xdgConfig.startsWith('/') &&
    (!hasExplicitHome ||
      (home !== '' &&
        !hasDotDotSegment(xdgConfig) &&
        (xdgConfig === normPosixHome ||
          xdgConfig.startsWith(
            normPosixHome === '/' ? '/' : `${normPosixHome}/`,
          ))));
  if (honorXdg) {
    // 保留原始未折叠路径段, 避免 `link/..` 在进入软链祖先链守卫前被词法消去
    return joinRawPosix(xdgConfig, options.toolName, 'lang.json');
  }
  if (home === '') return '';
  return joinRawPosix(home, '.config', options.toolName, 'lang.json');
}

/** 读取已保存的语言偏好; 文件不存在、相对路径、符号链接或损坏时安全返回 `null` (视为默认 `'system'`) */
export function readPersistedLang(configPath: string): LangPreference | null {
  const trimmed = configPath.trim();
  if (trimmed === '' || !isAbsoluteForPlatform(trimmed, process.platform)) {
    return null;
  }
  try {
    const targetPath = resolveSafeLangFilePath(trimmed);
    if (!existsSync(targetPath)) return null;
    const raw = readFileSync(targetPath, 'utf8');
    const parsed = JSON.parse(raw) as { lang?: unknown };
    if (typeof parsed?.lang !== 'string') return null;
    return parseLangPreference(parsed.lang);
  } catch {
    return null;
  }
}

/** 写入单个工具的语言偏好配置 (`system` | `en` | `zh`) */
export function writePersistedLang(
  configPath: string,
  lang: LangPreference,
): void {
  const trimmed = configPath.trim();
  writeLangFileAtomic(trimmed, `${JSON.stringify({ lang }, null, 2)}\n`);
}

/**
 * 按四层确定性优先级解析当前 CLI 生效语言:
 * `--lang` 旗标 > `<TOOL>_LANG` 环境变量 > `CLIS_LANG` 环境变量 > 工具独立 `lang.json` (默认 `system`)。
 */
export function resolveCliLocale(
  options: ResolveLocaleOptions,
): ResolvedLocale {
  const env = options.env ?? process.env;
  const platform = options.platform ?? process.platform;
  const home = resolveSafeHomeDir({
    homedir: options.homedir,
    env,
    platform,
  });
  const envVarName =
    options.envVarName ?? defaultToolLangEnvVar(options.toolName);
  const configPath =
    options.configPath ??
    resolveLangConfigPath({
      toolName: options.toolName,
      platform,
      homedir: options.homedir,
      env,
    });
  // 仅当调用方显式隔离 homedir 时透传给 detectSystemLocale (否则保留 undefined 以允许生产态系统语言探针)
  const system =
    options.detectSystem?.() ??
    detectSystemLocale({
      platform,
      ...(options.homedir !== undefined ? { homedir: options.homedir } : {}),
      env,
    });

  const finalize = (
    preference: LangPreference,
    source: ResolvedLocale['source'],
  ): ResolvedLocale => ({
    locale: preference === 'system' ? system.locale : preference,
    preference,
    source,
    envVarName,
    configPath,
    system,
  });

  if (options.flag !== undefined && options.flag.trim() !== '') {
    const fromFlag = parseLangPreference(options.flag);
    if (fromFlag !== null) return finalize(fromFlag, 'flag');
  }

  const toolEnvVal = env[envVarName];
  if (toolEnvVal !== undefined && toolEnvVal.trim() !== '') {
    const fromToolEnv = parseLangPreference(toolEnvVal);
    if (fromToolEnv !== null) return finalize(fromToolEnv, 'tool-env');
  }

  const suiteEnvVal = env.CLIS_LANG;
  if (suiteEnvVal !== undefined && suiteEnvVal.trim() !== '') {
    const fromSuiteEnv = parseLangPreference(suiteEnvVal);
    if (fromSuiteEnv !== null) return finalize(fromSuiteEnv, 'suite-env');
  }

  const testRealHome = process.env.CLIS_TEST_REAL_HOME;
  const isUnisolatedTestHome =
    testRealHome !== undefined &&
    testRealHome !== '' &&
    options.configPath === undefined &&
    options.homedir === undefined &&
    home === testRealHome;

  if (!isUnisolatedTestHome) {
    const persisted = readPersistedLang(configPath);
    if (persisted !== null) {
      return finalize(persisted, 'config');
    }
  }

  return finalize('system', 'default');
}

export interface StripLangResult {
  /** 剥离 `--lang` 后的剩余参数列表 (严格保留 `--` 及其后全部位置参数) */
  argv: string[];
  /** 解析出的 `--lang` 偏好值 (未传则为 `undefined`) */
  lang?: LangPreference;
  /** `--lang` 缺值或非法时的已本地化错误消息 */
  error?: string;
}

function formatInvalidLangError(
  raw: string | null,
  fallbackLocale: Locale,
): string {
  if (raw === null) {
    return fallbackLocale === 'zh'
      ? '参数 --lang 缺少取值 (可选值: system | en | zh)'
      : 'Option --lang requires a value (expected: system | en | zh)';
  }
  return fallbackLocale === 'zh'
    ? `参数 --lang 不支持 "${raw}" (可选值: system | en | zh)`
    : `Invalid --lang value "${raw}" (expected: system | en | zh)`;
}

/**
 * 在进入各工具自身参数解析前统一提取并剥离 `--lang <system|en|zh>` / `--lang=<val>`:
 * - 遇到 `--` 终止符立即停止剥离, 其后原样保留;
 * - 支持传入 `valueFlags` 跳过携带独立取值的旗标 (如 `--exclude --lang` 不会误判为语言旗标);
 * - 若 `--lang` 非法, 按当前系统/已保存语言返回本地化错误消息。
 */
export function stripLangArgs(
  argv: readonly string[],
  options: {
    fallbackLocale?: Locale;
    valueFlags?: ReadonlySet<string>;
  } = {},
): StripLangResult {
  const fallbackLocale = options.fallbackLocale ?? 'en';
  const valueFlags = options.valueFlags;
  const rest: string[] = [];
  let lang: LangPreference | undefined;
  let afterDash = false;

  const errLocale = (): Locale =>
    lang === 'en' || lang === 'zh' ? lang : fallbackLocale;
  const failLang = (raw: string | null): StripLangResult => ({
    argv: [...argv],
    ...(lang !== undefined ? { lang } : {}),
    error: formatInvalidLangError(raw, errLocale()),
  });

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i]!;
    if (afterDash) {
      rest.push(arg);
      continue;
    }
    if (arg === '--') {
      afterDash = true;
      rest.push(arg);
      continue;
    }
    if (arg === '--lang') {
      const next = argv[i + 1];
      if (next === undefined || next === '' || next.startsWith('-')) {
        return failLang(null);
      }
      const parsed = parseLangPreference(next);
      if (parsed === null) {
        return failLang(next);
      }
      lang = parsed;
      i += 1;
      continue;
    }
    if (arg.startsWith('--lang=')) {
      const raw = arg.slice('--lang='.length);
      if (raw.trim() === '') {
        return failLang(null);
      }
      const parsed = parseLangPreference(raw);
      if (parsed === null) {
        return failLang(raw);
      }
      lang = parsed;
      continue;
    }
    rest.push(arg);
    if (!valueFlags?.has(arg) || i + 1 >= argv.length) continue;
    const val = argv[i + 1]!;
    if (val === '--lang') {
      const nextAfterLang = i + 2 < argv.length ? argv[i + 2]! : undefined;
      const nextLang =
        nextAfterLang !== undefined ? parseLangPreference(nextAfterLang) : null;
      if (nextLang !== null) {
        lang = nextLang;
        // 保留 '--lang' 占位防后续参数前移冒充当前值旗标取值, 同时让缺值报错使用目标语言
        rest.push(val);
        i += 2;
        continue;
      }
      if (nextAfterLang === '--') {
        // 相邻 `--pm --lang -- --json --lang en`: 保留占位与值槽 `--`, 不截断后置 `--lang`
        rest.push(val, nextAfterLang);
        i += 2;
        continue;
      }
      rest.push(val);
      i += 1;
      continue;
    }
    if (val.startsWith('--lang=')) {
      const nextLang = parseLangPreference(val.slice('--lang='.length));
      if (nextLang !== null) lang = nextLang;
      rest.push(val);
      i += 1;
      continue;
    }
    // 仅当紧随 token 为 `--` 或非旗标值时才当作该值旗标的值槽消费;
    // 若紧随另一旗标 (如 `--pm --pm -- --json --lang en` 或 `--pm --check -- --json --lang en`),
    // 留给下轮循环按旗标本身处理以严格对齐全仓有状态消费语义。
    if (val === '--' || !val.startsWith('-')) {
      rest.push(val);
      i += 1;
    }
  }

  return { argv: rest, lang };
}

/** 轻量双语选择器 (`t(locale, '中文', 'English')`) */
export function t<T>(locale: Locale, zh: T, en: T): T {
  return locale === 'zh' ? zh : en;
}

/**
 * CLI 帮助页「单轴线右栏左对齐」规范 (全仓所有 CLI 必须遵循):
 * 同一帮助页内所有两栏分区的右侧说明 / 取值 / URL, 必须统一左对齐到同一条垂直列线 (`descCol`),
 * 列宽按终端显示宽度 (`displayWidth`, CJK/全角=2, ASCII=1) 计算并至少保留 `minGap` 列间距,
 * 禁止各分区各自计算列宽导致右栏参差不齐。
 */
export function computeHelpDescColumn(
  plainLefts: readonly string[],
  minGap = 3,
): number {
  const maxWidth = plainLefts.reduce(
    (max, item) => Math.max(max, displayWidth(item)),
    0,
  );
  return maxWidth + Math.max(2, minGap);
}

/** 按全页统一右栏起始列线 `descCol` 拼接两栏帮助行, 保证全页各分区右栏左边缘笔直对齐 */
export function alignHelpRow(
  styledLeft: string,
  plainLeft: string,
  rightText: string,
  descCol: number,
  indent = '    ',
): string {
  const pad = ' '.repeat(Math.max(2, descCol - displayWidth(plainLeft)));
  return `${indent}${styledLeft}${pad}${rightText}`;
}
