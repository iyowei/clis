/**
 * 跨平台操作系统原生语言探测与语言标签归一化 (`macOS` / `Windows` / `Linux`)。
 */
import { spawnSync } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { join, win32 } from 'node:path';

import { extractMacPreferredLanguage } from './bplist.ts';
import { isAbsoluteAnyPlatform, safeOsHomedir } from './safe-fs.ts';
import type { DetectedSystemLocale, LangPreference, Locale } from './types.ts';

const ENCODING_OR_MODIFIER_RE = /[.@].*$/;

/** 解析用户输入的语言偏好 (`system` | `en` | `zh`), 非法值返回 `null` */
export function parseLangPreference(raw: string): LangPreference | null {
  const cleaned = raw
    .trim()
    .replace(ENCODING_OR_MODIFIER_RE, '')
    .replaceAll('_', '-')
    .toLowerCase();
  if (
    cleaned === 'system' ||
    cleaned === 'auto' ||
    cleaned === 'os' ||
    cleaned === 'default'
  ) {
    return 'system';
  }
  if (cleaned === 'en' || cleaned === 'english' || cleaned.startsWith('en-')) {
    return 'en';
  }
  if (
    cleaned === 'zh' ||
    cleaned === 'chinese' ||
    cleaned === 'chs' ||
    cleaned === 'cht' ||
    cleaned.startsWith('zh-')
  ) {
    return 'zh';
  }
  return null;
}

/** 将任意操作系统区域/语言标签归类为 `'zh'` 或 `'en'` (`C` / `POSIX` 等中性值跳过并继续匹配回退链) */
export function classifyLocaleTag(raw: string): Locale | null {
  for (const segment of raw.split(':')) {
    const trimmed = segment.trim();
    if (trimmed === '') continue;
    const cleaned = trimmed
      .replace(ENCODING_OR_MODIFIER_RE, '')
      .replaceAll('_', '-')
      .trim()
      .toLowerCase();
    if (
      cleaned === '' ||
      cleaned === 'c' ||
      cleaned === 'posix' ||
      cleaned === 'utf-8' ||
      cleaned === 'utf8'
    ) {
      continue;
    }
    if (
      cleaned === 'zh' ||
      cleaned === 'chinese' ||
      cleaned === 'chs' ||
      cleaned === 'cht' ||
      cleaned.startsWith('zh-')
    ) {
      return 'zh';
    }
    if (/^[a-z]{2,3}(?:-[a-z0-9]+)*$/.test(cleaned)) {
      return 'en';
    }
  }
  return null;
}

function detectFromEnvVars(
  env: Record<string, string | undefined>,
): DetectedSystemLocale | null {
  for (const key of ['LC_ALL', 'LC_MESSAGES', 'LANG', 'LANGUAGE'] as const) {
    const val = env[key];
    if (val === undefined || val.trim() === '') continue;
    const locale = classifyLocaleTag(val);
    if (locale !== null) {
      return { locale, rawTag: val.trim(), method: 'env' };
    }
  }
  return null;
}

function parseLinuxLocaleText(text: string): DetectedSystemLocale | null {
  const entries = new Map<string, string>();
  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (line === '' || line.startsWith('#')) continue;
    const m = /^(LC_ALL|LC_MESSAGES|LANG)\s*=\s*["']?([^"'\s#]+)["']?/.exec(
      line,
    );
    if (m?.[1] !== undefined && m[2] !== undefined) {
      entries.set(m[1], m[2]);
    }
  }
  for (const key of ['LC_ALL', 'LC_MESSAGES', 'LANG'] as const) {
    const tag = entries.get(key);
    if (tag === undefined) continue;
    const locale = classifyLocaleTag(tag);
    if (locale !== null) {
      return { locale, rawTag: tag, method: 'linux-conf' };
    }
  }
  return null;
}

function detectFromLinuxLocaleConf(
  etcDir = '/etc',
): DetectedSystemLocale | null {
  for (const file of ['locale.conf', 'default/locale']) {
    const target = join(etcDir, file);
    if (!existsSync(target)) continue;
    try {
      const found = parseLinuxLocaleText(readFileSync(target, 'utf8'));
      if (found !== null) return found;
    } catch {
      // 忽略权限或读取异常, 继续回退
    }
  }
  return null;
}

function detectMacOsPlistLocale(
  trimmedHome: string,
): DetectedSystemLocale | null {
  if (!isAbsoluteAnyPlatform(trimmedHome)) return null;
  const plistPath = join(
    trimmedHome,
    'Library/Preferences/.GlobalPreferences.plist',
  );
  if (!existsSync(plistPath)) return null;
  try {
    const tag = extractMacPreferredLanguage(readFileSync(plistPath));
    if (tag === null) return null;
    const locale = classifyLocaleTag(tag);
    return locale !== null
      ? { locale, rawTag: tag, method: 'macos-prefs' }
      : null;
  } catch {
    return null;
  }
}

function detectMacOsPreferred(
  home: string,
  allowDefaultsFallback: boolean,
): DetectedSystemLocale | null {
  const fromPlist = detectMacOsPlistLocale(home.trim());
  if (fromPlist !== null) return fromPlist;
  if (allowDefaultsFallback && existsSync('/usr/bin/defaults')) {
    try {
      const res = spawnSync(
        '/usr/bin/defaults',
        ['read', '-g', 'AppleLanguages'],
        {
          encoding: 'utf8',
          stdio: ['ignore', 'pipe', 'pipe'],
          timeout: 400,
        },
      );
      if (res.status === 0 && typeof res.stdout === 'string') {
        const m = /"([^"]+)"|([A-Za-z]{2,3}(?:-[A-Za-z0-9]+)*)/.exec(
          res.stdout,
        );
        const tag = (m?.[1] ?? m?.[2] ?? '').trim();
        const locale = classifyLocaleTag(tag);
        if (locale !== null) {
          return { locale, rawTag: tag, method: 'macos-prefs' };
        }
      }
    } catch {
      // 忽略子进程失败
    }
  }
  return null;
}

const WIN32_ABS_ROOT_RE = /^[A-Za-z]:[\\/]/;

let cachedWindowsSystemLocale: DetectedSystemLocale | null | undefined;

/**
 * 解析 Windows 系统内置 `reg.exe` 绝对路径 (`%SystemRoot%\System32\reg.exe`),
 * 严禁裸名调用 `'reg.exe'` 以防 Windows `CreateProcessW` 优先搜索 `cwd` 造成任意目录劫持。
 */
export function resolveWindowsRegExe(
  env: Record<string, string | undefined> = process.env,
  existsFn: (p: string) => boolean = existsSync,
): string | null {
  const candidates = [env.SystemRoot, env.SYSTEMROOT, env.WINDIR, env.windir];
  let systemRoot = 'C:\\Windows';
  for (const raw of candidates) {
    const trimmed = raw?.trim() ?? '';
    if (trimmed !== '' && WIN32_ABS_ROOT_RE.test(trimmed)) {
      systemRoot = trimmed;
      break;
    }
  }
  const candidate = win32.join(systemRoot, 'System32', 'reg.exe');
  return existsFn(candidate) ? candidate : null;
}

/** 严格解析 `reg.exe query` 输出行, 要求 `REG_*` 类型后存在非空值列 (空 `REG_MULTI_SZ` 返回 null) */
export function parseRegQueryValue(
  stdout: string,
  valueName: string,
): string | null {
  const escaped = valueName.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const lineRe = new RegExp(
    `^\\s*${escaped}\\s+REG_[A-Z_]+(?:\\s+(.+))?$`,
    'i',
  );
  for (const line of stdout.split(/\r?\n/)) {
    const match = lineRe.exec(line);
    if (match === null) continue;
    const rawField = match[1]?.trim() ?? '';
    if (rawField === '') return null;
    const first = rawField.split('\\0')[0]?.trim() ?? '';
    return first !== '' ? first : null;
  }
  return null;
}

function detectWindowsUiLanguage(
  env: Record<string, string | undefined>,
): DetectedSystemLocale | null {
  if (cachedWindowsSystemLocale !== undefined) return cachedWindowsSystemLocale;
  const regExe = resolveWindowsRegExe(env);
  if (regExe === null) {
    cachedWindowsSystemLocale = null;
    return null;
  }
  const queries: ReadonlyArray<readonly [string, string]> = [
    ['HKCU\\Control Panel\\Desktop', 'PreferredUILanguages'],
    ['HKCU\\Control Panel\\Desktop\\MuiCached', 'MachinePreferredUILanguages'],
    ['HKCU\\Control Panel\\International', 'LocaleName'],
  ];
  for (const [regKey, valueName] of queries) {
    try {
      const res = spawnSync(regExe, ['query', regKey, '/v', valueName], {
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: 500,
        windowsHide: true,
      });
      if (res.status !== 0 || typeof res.stdout !== 'string') continue;
      const rawVal = parseRegQueryValue(res.stdout, valueName);
      if (rawVal === null) continue;
      const locale = classifyLocaleTag(rawVal);
      if (locale !== null) {
        cachedWindowsSystemLocale = {
          locale,
          rawTag: rawVal,
          method: 'windows-ui',
        };
        return cachedWindowsSystemLocale;
      }
    } catch {
      // 忽略 reg.exe 异常
    }
  }
  cachedWindowsSystemLocale = null;
  return null;
}

function detectFromIntl(): DetectedSystemLocale | null {
  try {
    const tag = Intl.DateTimeFormat().resolvedOptions().locale;
    const locale = classifyLocaleTag(tag);
    if (locale !== null) {
      return { locale, rawTag: tag, method: 'intl' };
    }
  } catch {
    // 忽略 ICU 缺失异常
  }
  return null;
}

export interface DetectSystemLocaleOptions {
  platform?: NodeJS.Platform;
  homedir?: string;
  env?: Record<string, string | undefined>;
  etcDir?: string;
  allowSubprocess?: boolean;
}

/**
 * 探测操作系统原生首选语言:
 * - macOS 优先读 `.GlobalPreferences.plist` (`AppleLanguages`), 避免终端默认 `LANG=en_US.UTF-8` 误判;
 * - Windows 优先读注册表 UI 语言, 再回退 `Intl` 与环境变量;
 * - Linux 优先读 `LC_ALL` / `LC_MESSAGES` / `LANG`, 遇 `C.UTF-8` 等中性值时回退 `/etc/locale.conf`。
 */
export function detectSystemLocale(
  options: DetectSystemLocaleOptions = {},
): DetectedSystemLocale {
  const env = options.env ?? process.env;
  if (
    env.CLIS_TEST_OS_LOCALE !== undefined &&
    env.CLIS_TEST_OS_LOCALE.trim() !== ''
  ) {
    const locale = classifyLocaleTag(env.CLIS_TEST_OS_LOCALE);
    if (locale !== null) {
      return {
        locale,
        rawTag: env.CLIS_TEST_OS_LOCALE.trim(),
        method: 'test-override',
      };
    }
  }

  const hostTestFallback = (): DetectedSystemLocale | null => {
    if (options.env !== undefined && 'CLIS_TEST_OS_LOCALE' in options.env) {
      return null;
    }
    const raw = process.env.CLIS_TEST_OS_LOCALE;
    if (raw === undefined || raw.trim() === '') return null;
    const locale = classifyLocaleTag(raw);
    return locale !== null
      ? { locale, rawTag: raw.trim(), method: 'test-override' }
      : null;
  };

  const platform = options.platform ?? process.platform;
  const allowSubprocess =
    options.allowSubprocess ?? options.homedir === undefined;
  const testFallback = hostTestFallback();

  if (platform === 'darwin') {
    if (options.homedir === undefined && testFallback !== null) {
      return detectFromEnvVars(env) ?? testFallback;
    }
    const realHome = safeOsHomedir();
    const home = options.homedir ?? realHome;
    return (
      detectMacOsPreferred(
        home,
        allowSubprocess && (home === realHome || realHome === ''),
      ) ??
      detectFromEnvVars(env) ??
      testFallback ??
      detectFromIntl() ?? { locale: 'en', rawTag: 'en', method: 'fallback' }
    );
  }

  if (platform === 'win32') {
    if (testFallback !== null) {
      return detectFromEnvVars(env) ?? testFallback;
    }
    const winRes = allowSubprocess ? detectWindowsUiLanguage(env) : null;
    return (
      winRes ??
      detectFromEnvVars(env) ??
      detectFromIntl() ?? {
        locale: 'en',
        rawTag: 'en',
        method: 'fallback',
      }
    );
  }

  if (options.etcDir === undefined && testFallback !== null) {
    return detectFromEnvVars(env) ?? testFallback;
  }
  return (
    detectFromEnvVars(env) ??
    detectFromLinuxLocaleConf(options.etcDir) ??
    testFallback ??
    detectFromIntl() ?? { locale: 'en', rawTag: 'en', method: 'fallback' }
  );
}
