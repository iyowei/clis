/**
 * `@iyowei/doze` 可选配置文件解析与安全加载 (免配置优先, 仅在存在或显式要求时读取)。
 */
import { lstatSync, readFileSync } from 'node:fs';

import {
  resolveDefaultDozeConfigPath,
  resolveDozeConfigPath,
  resolveSafeDozeFilePath,
} from './config-path.ts';
import { DozeError } from './errors.ts';
import { type DozeLocale, loc } from './locale.ts';
import type {
  DozeConfig,
  DozeTargetConfig,
  LoadedDozeConfig,
} from './types.ts';
import {
  validateDelayMs,
  validateOsPreference,
  validatePort,
  validateSafeHost,
  validateSafeSshTarget,
  validateTargetName,
} from './validate.ts';

export { resolveDefaultDozeConfigPath, resolveDozeConfigPath };

export const DEFAULT_DELAY_MS = 1_500;
export const DEFAULT_WAIT_TIMEOUT_MS = 30_000;
export const DEFAULT_SSH_TIMEOUT_MS = 10_000;
export const MAX_DOZE_CONFIG_BYTES = 1024 * 1024;

function isRecord(value: unknown): value is Record<string, unknown> {
  return value !== null && typeof value === 'object' && !Array.isArray(value);
}

function dozeErr(
  code: DozeError['code'],
  locale: DozeLocale | undefined,
  zh: string,
  en: string,
  cause?: unknown,
): DozeError {
  return new DozeError(
    code,
    loc(locale, zh, en),
    cause !== undefined ? { cause } : undefined,
  );
}

const invalidConfig = (
  locale: DozeLocale | undefined,
  zh: string,
  en: string,
  cause?: unknown,
): DozeError => dozeErr('CONFIG_INVALID', locale, zh, en, cause);

function parseBoundedMs(
  raw: unknown,
  field: string,
  targetName: string,
  range: readonly [number, number],
  locale?: DozeLocale,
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

function optionalStringField(
  raw: unknown,
  field: string,
  targetName: string,
  locale?: DozeLocale,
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
  locale?: DozeLocale,
): DozeTargetConfig {
  if (!isRecord(raw)) {
    throw invalidConfig(
      locale,
      `目标 "${name}" 必须为对象`,
      `Target "${name}" must be a JSON object`,
    );
  }
  const rawSsh = optionalStringField(raw.ssh, 'ssh', name, locale);
  if (rawSsh === undefined || rawSsh.trim() === '') {
    throw invalidConfig(
      locale,
      `目标 "${name}" 缺少非空 ssh 字段`,
      `Target "${name}" is missing a non-empty ssh field`,
    );
  }
  const ssh = validateSafeSshTarget(rawSsh, locale);

  const rawOs = optionalStringField(raw.os, 'os', name, locale);
  const os =
    rawOs !== undefined ? validateOsPreference(rawOs, locale) : undefined;

  const rawHost = optionalStringField(raw.host, 'host', name, locale);
  const host =
    rawHost !== undefined ? validateSafeHost(rawHost, locale) : undefined;

  const port =
    raw.port !== undefined ? validatePort(raw.port, 22, locale) : undefined;

  if (raw.hibernate !== undefined && typeof raw.hibernate !== 'boolean') {
    throw invalidConfig(
      locale,
      `目标 "${name}" 的 hibernate 必须为布尔值`,
      `Target "${name}" field hibernate must be a boolean`,
    );
  }
  const hibernate = raw.hibernate;

  const delayMs =
    raw.delayMs !== undefined
      ? validateDelayMs(raw.delayMs, locale)
      : undefined;
  const waitTimeoutMs = parseBoundedMs(
    raw.waitTimeoutMs,
    'waitTimeoutMs',
    name,
    [1_000, 300_000],
    locale,
  );
  const sshTimeoutMs = parseBoundedMs(
    raw.sshTimeoutMs,
    'sshTimeoutMs',
    name,
    [2_000, 60_000],
    locale,
  );

  const trimmedNote = optionalStringField(
    raw.note,
    'note',
    name,
    locale,
  )?.trim();
  const note =
    trimmedNote !== undefined && trimmedNote !== '' ? trimmedNote : undefined;

  return {
    ssh,
    ...(os !== undefined ? { os } : {}),
    ...(host !== undefined ? { host } : {}),
    ...(port !== undefined ? { port } : {}),
    ...(hibernate !== undefined ? { hibernate } : {}),
    ...(delayMs !== undefined ? { delayMs } : {}),
    ...(waitTimeoutMs !== undefined ? { waitTimeoutMs } : {}),
    ...(sshTimeoutMs !== undefined ? { sshTimeoutMs } : {}),
    ...(note !== undefined ? { note } : {}),
  };
}

/** 校验并规范化解析后的配置对象 (`version: 1`) */
export function validateDozeConfig(
  raw: unknown,
  locale?: DozeLocale,
): DozeConfig {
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

  const targets: Record<string, DozeTargetConfig> = {};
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
export function loadDozeConfig(
  filePath: string,
  locale?: DozeLocale,
): LoadedDozeConfig {
  if (filePath.trim() === '') {
    throw dozeErr(
      'CONFIG_ABSENT',
      locale,
      '未找到 doze 配置文件 (无法解析家目录, 可直接传 SSH 目标如 doze win, 或传 --config / DOZE_CONFIG)',
      'Doze configuration file not found (cannot resolve home directory; pass an SSH target like `doze win`, or --config / DOZE_CONFIG)',
    );
  }
  const resolvedPath = resolveSafeDozeFilePath(
    filePath,
    process.platform,
    'CONFIG_READ_FAILED',
    locale,
  );
  let stat;
  try {
    stat = lstatSync(resolvedPath);
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') {
      throw dozeErr(
        'CONFIG_ABSENT',
        locale,
        `未找到 doze 配置文件: ${resolvedPath} (可直接传 SSH 目标如 doze win, 或运行 doze init 创建默认配置)`,
        `Doze configuration file not found: ${resolvedPath} (pass an SSH target like 'doze win' or run 'doze init')`,
        error,
      );
    }
    throw dozeErr(
      'CONFIG_READ_FAILED',
      locale,
      `无法读取 doze 配置文件 ${resolvedPath}: ${(error as Error).message}`,
      `Failed to read doze configuration ${resolvedPath}: ${(error as Error).message}`,
      error,
    );
  }
  if (stat.isSymbolicLink() || !stat.isFile()) {
    throw dozeErr(
      'CONFIG_READ_FAILED',
      locale,
      `拒绝从符号链接或非常规文件加载配置: ${resolvedPath}`,
      `Refused to load configuration from symlink or non-regular file: ${resolvedPath}`,
    );
  }
  if (stat.size > MAX_DOZE_CONFIG_BYTES) {
    throw invalidConfig(
      locale,
      `doze 配置文件体积超出上限 (${String(MAX_DOZE_CONFIG_BYTES)} 字节): ${resolvedPath}`,
      `Doze configuration file exceeds size limit (${String(MAX_DOZE_CONFIG_BYTES)} bytes): ${resolvedPath}`,
    );
  }

  let rawText: string;
  try {
    rawText = readFileSync(resolvedPath, 'utf8');
  } catch (error) {
    throw dozeErr(
      'CONFIG_READ_FAILED',
      locale,
      `读取配置文件失败 ${resolvedPath}: ${(error as Error).message}`,
      `Failed to read doze configuration ${resolvedPath}: ${(error as Error).message}`,
      error,
    );
  }

  let parsed: unknown;
  try {
    parsed = JSON.parse(rawText);
  } catch (error) {
    throw invalidConfig(
      locale,
      `配置文件不是合法 JSON (${resolvedPath}): ${(error as Error).message}`,
      `Configuration file is not valid JSON (${resolvedPath}): ${(error as Error).message}`,
      error,
    );
  }

  return { path: resolvedPath, config: validateDozeConfig(parsed, locale) };
}

/** 安全尝试加载配置: 不存在时返回 `{ exists: false }` 而不抛错 */
export function tryLoadDozeConfig(
  filePath: string,
  locale?: DozeLocale,
):
  { exists: true; loaded: LoadedDozeConfig } | { exists: false; path: string } {
  try {
    return { exists: true, loaded: loadDozeConfig(filePath, locale) };
  } catch (error) {
    if (error instanceof DozeError && error.code === 'CONFIG_ABSENT') {
      return { exists: false, path: filePath };
    }
    throw error;
  }
}

/** 从已加载配置按名称或默认规则解析目标条目 */
export function resolveTargetFromConfig(
  config: DozeConfig,
  requestedName?: string,
  locale?: DozeLocale,
): { name: string; target: DozeTargetConfig } {
  if (requestedName !== undefined) {
    const safeName = validateTargetName(requestedName, locale);
    const hit = Object.hasOwn(config.targets, safeName)
      ? config.targets[safeName]
      : undefined;
    if (hit === undefined) {
      const available = Object.keys(config.targets);
      throw new DozeError(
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
    const hit = Object.hasOwn(config.targets, config.defaultTarget)
      ? config.targets[config.defaultTarget]
      : undefined;
    if (hit !== undefined) return { name: config.defaultTarget, target: hit };
  }

  const names = Object.keys(config.targets);
  if (names.length === 1) {
    const onlyName = names[0]!;
    return { name: onlyName, target: config.targets[onlyName]! };
  }
  if (names.length === 0) {
    throw dozeErr(
      'TARGET_NOT_FOUND',
      locale,
      '配置文件中尚无目标设备 (可直接传 SSH 目标如 doze win, 或运行 doze init 添加)',
      "No targets configured yet (pass an SSH target like 'doze win' or run 'doze init')",
    );
  }
  throw dozeErr(
    'TARGET_NOT_FOUND',
    locale,
    `配置了多个目标 (${names.join(', ')}), 且未设置 defaultTarget, 请显式指定目标名`,
    `Multiple targets configured (${names.join(', ')}) with no defaultTarget; specify a target name`,
  );
}
