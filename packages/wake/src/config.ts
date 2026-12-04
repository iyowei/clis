/**
 * `@iyowei/wake` 配置文件路径解析与安全加载 (零外部依赖, 防符号链接逃逸与畸形数据注入)。
 */
import { lstatSync, readFileSync } from 'node:fs';
import { homedir as osHomedir } from 'node:os';
import { join } from 'node:path';

import { WakeError } from './errors.ts';
import { type WakeLocale, loc } from './locale.ts';
import {
  normalizeMacList,
  validateBroadcastIpv4,
  validatePort,
  validateSafeHost,
  validateSafeRelay,
  validateTargetName,
} from './magic.ts';
import type {
  LoadedWakeConfig,
  WakeConfig,
  WakePathContext,
  WakeTargetConfig,
} from './types.ts';

export const DEFAULT_WAIT_TIMEOUT_MS = 90_000;
export const DEFAULT_RELAY_TIMEOUT_MS = 10_000;

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

/** 按目标平台规范化路径分隔符, 消除测试桩与宿主平台差异 */
function joinPlatformPath(
  platform: NodeJS.Platform,
  ...parts: string[]
): string {
  const joined = join(...parts);
  return platform === 'win32'
    ? joined.replaceAll('/', '\\')
    : joined.replaceAll('\\', '/');
}

/** 解析默认配置文件路径 (POSIX: `~/.config/wake/config.json`; Windows: `%APPDATA%\\wake\\config.json`) */
export function resolveDefaultWakeConfigPath(
  context: WakePathContext = {},
): string {
  const platform = context.platform ?? process.platform;
  const env = context.env ?? process.env;
  const home = context.homedir ?? osHomedir();

  if (platform === 'win32') {
    const appData =
      env.APPDATA && env.APPDATA.trim() !== ''
        ? env.APPDATA
        : joinPlatformPath(platform, home, 'AppData', 'Roaming');
    return joinPlatformPath(platform, appData, 'wake', 'config.json');
  }

  const xdg = env.XDG_CONFIG_HOME;
  const base =
    xdg && xdg.trim() !== ''
      ? xdg
      : joinPlatformPath(platform, home, '.config');
  return joinPlatformPath(platform, base, 'wake', 'config.json');
}

/** 解析最终生效配置路径: 显式参数 `--config` > `WAKE_CONFIG` > 平台默认路径 */
export function resolveWakeConfigPath(context: WakePathContext = {}): string {
  const explicit = context.configPath?.trim();
  if (explicit) return explicit;
  const envPath = (context.env ?? process.env).WAKE_CONFIG?.trim();
  return envPath || resolveDefaultWakeConfigPath(context);
}

function wakeErr(
  code: WakeError['code'],
  locale: WakeLocale | undefined,
  zh: string,
  en: string,
  cause?: unknown,
): WakeError {
  return new WakeError(
    code,
    loc(locale, zh, en),
    cause !== undefined ? { cause } : undefined,
  );
}

const invalidConfig = (
  locale: WakeLocale | undefined,
  zh: string,
  en: string,
  cause?: unknown,
): WakeError => wakeErr('CONFIG_INVALID', locale, zh, en, cause);

function parseOptionalStringArray(
  raw: unknown,
  field: string,
  targetName: string,
  normalize: (value: string) => string,
  locale?: WakeLocale,
): string[] | undefined {
  if (raw === undefined) return undefined;
  if (!Array.isArray(raw)) {
    throw invalidConfig(
      locale,
      `目标 "${targetName}" 的 ${field} 必须为字符串数组`,
      `Target "${targetName}" field ${field} must be a string array`,
    );
  }
  const out: string[] = [];
  const seen = new Set<string>();
  for (const item of raw) {
    if (typeof item !== 'string') {
      throw invalidConfig(
        locale,
        `目标 "${targetName}" 的 ${field} 包含非字符串项`,
        `Target "${targetName}" field ${field} contains a non-string item`,
      );
    }
    const normalized = normalize(item);
    if (!seen.has(normalized)) {
      seen.add(normalized);
      out.push(normalized);
    }
  }
  return out;
}

function parsePositiveMs(
  raw: unknown,
  field: string,
  targetName: string,
  range: readonly [number, number],
  locale?: WakeLocale,
): number | undefined {
  if (raw === undefined) return undefined;
  const [minMs, maxMs] = range;
  if (typeof raw !== 'number' || !Number.isFinite(raw)) {
    throw invalidConfig(
      locale,
      `目标 "${targetName}" 的 ${field} 必须为有限数字`,
      `Target "${targetName}" field ${field} must be a finite number`,
    );
  }
  const rounded = Math.round(raw);
  if (rounded < minMs || rounded > maxMs) {
    throw invalidConfig(
      locale,
      `目标 "${targetName}" 的 ${field} 超出允许范围 (${minMs}-${maxMs} ms)`,
      `Target "${targetName}" field ${field} is out of range (${minMs}-${maxMs} ms)`,
    );
  }
  return rounded;
}

function requireOptionalString(
  raw: unknown,
  field: string,
  targetName: string,
  locale?: WakeLocale,
): string | undefined {
  if (raw === undefined) return undefined;
  if (typeof raw !== 'string') {
    throw invalidConfig(
      locale,
      `目标 "${targetName}" 的 ${field} 须为字符串`,
      `Target "${targetName}" field ${field} must be a string`,
    );
  }
  return raw;
}

function normalizeTargetEntry(
  name: string,
  raw: unknown,
  locale?: WakeLocale,
): WakeTargetConfig {
  if (!isRecord(raw)) {
    throw invalidConfig(
      locale,
      `目标 "${name}" 必须为对象`,
      `Target "${name}" must be a JSON object`,
    );
  }
  if (!Array.isArray(raw.macs) || raw.macs.length === 0) {
    throw invalidConfig(
      locale,
      `目标 "${name}" 缺少非空 macs 数组`,
      `Target "${name}" is missing a non-empty macs array`,
    );
  }
  const rawMacStrings: string[] = [];
  for (const item of raw.macs) {
    if (typeof item !== 'string') {
      throw invalidConfig(
        locale,
        `目标 "${name}" 的 macs 必须全为字符串`,
        `Target "${name}" macs entries must all be strings`,
      );
    }
    rawMacStrings.push(item);
  }
  const macs = normalizeMacList(rawMacStrings, locale);
  const rawHost = requireOptionalString(raw.host, 'host', name, locale);
  const host =
    rawHost !== undefined ? validateSafeHost(rawHost, locale) : undefined;
  const port = raw.port === undefined ? 22 : validatePort(raw.port, 22, locale);
  const broadcast = parseOptionalStringArray(
    raw.broadcast,
    'broadcast',
    name,
    (v) => validateBroadcastIpv4(v, locale),
    locale,
  );
  const relays = parseOptionalStringArray(
    raw.relays,
    'relays',
    name,
    (v) => validateSafeRelay(v, locale),
    locale,
  );
  const waitTimeoutMs = parsePositiveMs(
    raw.waitTimeoutMs,
    'waitTimeoutMs',
    name,
    [1_000, 600_000],
    locale,
  );
  const relayTimeoutMs = parsePositiveMs(
    raw.relayTimeoutMs,
    'relayTimeoutMs',
    name,
    [1_000, 120_000],
    locale,
  );

  let remoteWakeBin: string | undefined;
  const rawBin = requireOptionalString(
    raw.remoteWakeBin,
    'remoteWakeBin',
    name,
    locale,
  );
  if (rawBin !== undefined) {
    const trimmed = rawBin.trim();
    if (trimmed !== '') {
      const body = trimmed.startsWith('~/') ? trimmed.slice(2) : trimmed;
      if (
        body === '' ||
        trimmed.startsWith('-') ||
        trimmed.includes('..') ||
        !/^[a-zA-Z0-9._/@-]+$/.test(body)
      ) {
        throw invalidConfig(
          locale,
          `目标 "${name}" 的 remoteWakeBin 含非法字符: ${trimmed}`,
          `Target "${name}" field remoteWakeBin contains invalid characters: ${trimmed}`,
        );
      }
      remoteWakeBin = trimmed;
    }
  }

  const trimmedNote = requireOptionalString(
    raw.note,
    'note',
    name,
    locale,
  )?.trim();
  const note =
    trimmedNote !== undefined && trimmedNote !== '' ? trimmedNote : undefined;

  return {
    macs,
    ...(host !== undefined ? { host } : {}),
    port,
    ...(broadcast !== undefined && broadcast.length > 0 ? { broadcast } : {}),
    ...(relays !== undefined && relays.length > 0 ? { relays } : {}),
    ...(waitTimeoutMs !== undefined ? { waitTimeoutMs } : {}),
    ...(relayTimeoutMs !== undefined ? { relayTimeoutMs } : {}),
    ...(remoteWakeBin !== undefined ? { remoteWakeBin } : {}),
    ...(note !== undefined ? { note } : {}),
  };
}

/** 校验并规范化解析后的配置对象 (`version: 1`) */
export function validateWakeConfig(
  raw: unknown,
  locale?: WakeLocale,
): WakeConfig {
  if (!isRecord(raw)) {
    throw invalidConfig(
      locale,
      '配置文件根节点必须为 JSON 对象',
      'Configuration root must be a JSON object',
    );
  }
  if (raw.version !== 1) {
    throw invalidConfig(
      locale,
      `不支持的配置版本: ${String(raw.version)} (期望 1)`,
      `Unsupported configuration version: ${String(raw.version)} (expected 1)`,
    );
  }
  if (!isRecord(raw.targets)) {
    throw invalidConfig(
      locale,
      '配置缺少 targets 对象',
      'Configuration is missing the targets object',
    );
  }

  const targets: Record<string, WakeTargetConfig> = {};
  for (const [rawKey, rawVal] of Object.entries(raw.targets)) {
    const key = validateTargetName(rawKey, locale);
    if (Object.hasOwn(targets, key)) {
      throw invalidConfig(
        locale,
        `重复的目标名称: ${key}`,
        `Duplicate target name: ${key}`,
      );
    }
    targets[key] = normalizeTargetEntry(key, rawVal, locale);
  }

  let defaultTarget: string | undefined;
  if (raw.defaultTarget !== undefined) {
    if (typeof raw.defaultTarget !== 'string') {
      throw invalidConfig(
        locale,
        'defaultTarget 必须为字符串',
        'defaultTarget must be a string',
      );
    }
    const name = validateTargetName(raw.defaultTarget, locale);
    if (!Object.hasOwn(targets, name)) {
      throw invalidConfig(
        locale,
        `defaultTarget "${name}" 未在 targets 中定义`,
        `defaultTarget "${name}" is not defined in targets`,
      );
    }
    defaultTarget = name;
  }

  return {
    version: 1,
    ...(defaultTarget !== undefined ? { defaultTarget } : {}),
    targets,
  };
}

/** 从磁盘严格加载并校验配置文件 (拒绝符号链接与损坏 JSON) */
export function loadWakeConfig(
  filePath: string,
  locale?: WakeLocale,
): LoadedWakeConfig {
  let stat;
  try {
    stat = lstatSync(filePath);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') {
      throw wakeErr(
        'CONFIG_ABSENT',
        locale,
        `未找到 wake 配置文件: ${filePath} (运行 wake init 创建)`,
        `Wake configuration file not found: ${filePath} (run 'wake init' to create one)`,
        error,
      );
    }
    throw wakeErr(
      'CONFIG_READ_FAILED',
      locale,
      `无法读取 wake 配置文件 ${filePath}: ${(error as Error).message}`,
      `Failed to read wake configuration ${filePath}: ${(error as Error).message}`,
      error,
    );
  }
  if (stat.isSymbolicLink() || !stat.isFile()) {
    throw wakeErr(
      'CONFIG_READ_FAILED',
      locale,
      `拒绝从符号链接或非常规文件加载配置: ${filePath}`,
      `Refused to load configuration from symlink or non-regular file: ${filePath}`,
    );
  }

  let rawText: string;
  try {
    rawText = readFileSync(filePath, 'utf8');
  } catch (error) {
    throw wakeErr(
      'CONFIG_READ_FAILED',
      locale,
      `读取配置文件失败 ${filePath}: ${(error as Error).message}`,
      `Failed to read wake configuration ${filePath}: ${(error as Error).message}`,
      error,
    );
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(rawText);
  } catch (error) {
    throw invalidConfig(
      locale,
      `配置文件不是合法 JSON (${filePath}): ${(error as Error).message}`,
      `Configuration file is not valid JSON (${filePath}): ${(error as Error).message}`,
      error,
    );
  }

  return { path: filePath, config: validateWakeConfig(parsed, locale) };
}

/** 安全尝试加载配置: 不存在时返回 `{ exists: false }` 而不抛错 */
export function tryLoadWakeConfig(
  filePath: string,
  locale?: WakeLocale,
):
  { exists: true; loaded: LoadedWakeConfig } | { exists: false; path: string } {
  try {
    return { exists: true, loaded: loadWakeConfig(filePath, locale) };
  } catch (error) {
    if (error instanceof WakeError && error.code === 'CONFIG_ABSENT') {
      return { exists: false, path: filePath };
    }
    throw error;
  }
}

/** 从已加载配置按名称或默认规则解析目标配置 */
export function resolveTargetFromConfig(
  config: WakeConfig,
  requestedName?: string,
  locale?: WakeLocale,
): { name: string; target: WakeTargetConfig } {
  if (requestedName !== undefined) {
    const safeName = validateTargetName(requestedName, locale);
    const hit = Object.hasOwn(config.targets, safeName)
      ? config.targets[safeName]
      : undefined;
    if (hit === undefined) {
      const available = Object.keys(config.targets);
      throw new WakeError(
        'TARGET_NOT_FOUND',
        available.length > 0
          ? loc(
              locale,
              `未找到目标 "${safeName}" (已配置: ${available.join(', ')})`,
              `Target "${safeName}" not found (configured: ${available.join(', ')})`,
            )
          : loc(
              locale,
              `未找到目标 "${safeName}" (当前配置尚无任何目标)`,
              `Target "${safeName}" not found (no targets configured)`,
            ),
      );
    }
    return { name: safeName, target: hit };
  }

  if (config.defaultTarget !== undefined) {
    const hit = config.targets[config.defaultTarget];
    if (hit !== undefined) return { name: config.defaultTarget, target: hit };
  }

  const names = Object.keys(config.targets);
  if (names.length === 1) {
    const onlyName = names[0]!;
    return { name: onlyName, target: config.targets[onlyName]! };
  }
  if (names.length === 0) {
    throw wakeErr(
      'TARGET_NOT_FOUND',
      locale,
      '配置文件中尚无目标设备 (运行 wake init 添加或直接传入 --mac)',
      "No targets configured yet (run 'wake init' or pass --mac)",
    );
  }
  throw wakeErr(
    'TARGET_NOT_FOUND',
    locale,
    `配置了多个目标 (${names.join(', ')}), 且未设置 defaultTarget, 请显式指定目标名`,
    `Multiple targets configured (${names.join(', ')}) with no defaultTarget; specify a target name`,
  );
}
