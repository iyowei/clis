/**
 * `@iyowei/wake` 配置文件安全原子写入 (0o600 权限, 祖先路径符号链接检查, wx 临时文件 + rename)。
 */
import { randomBytes } from 'node:crypto';
import {
  chmodSync,
  lstatSync,
  mkdirSync,
  renameSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { posix, win32 } from 'node:path';

import { resolveSafeWakeFilePath } from './config-path.ts';
import { tryLoadWakeConfig, validateWakeConfig } from './config.ts';
import { WakeError } from './errors.ts';
import { type WakeLocale, loc } from './locale.ts';
import { validateTargetName } from './magic.ts';
import type { WakeConfig, WakeTargetConfig } from './types.ts';

function checkTargetNotSymlink(filePath: string, locale?: WakeLocale): void {
  try {
    const st = lstatSync(filePath);
    if (st.isSymbolicLink() || !st.isFile()) {
      throw new WakeError(
        'CONFIG_WRITE_FAILED',
        loc(
          locale,
          `拒绝覆盖符号链接或非常规配置文件: ${filePath}`,
          `Refused to overwrite symlink or non-regular configuration file: ${filePath}`,
        ),
      );
    }
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code === 'ENOENT') return;
    if (error instanceof WakeError) throw error;
    throw new WakeError(
      'CONFIG_WRITE_FAILED',
      loc(
        locale,
        `检查目标配置文件状态失败 (${filePath}): ${(error as Error).message}`,
        `Failed to inspect configuration file (${filePath}): ${(error as Error).message}`,
      ),
      { cause: error },
    );
  }
}

/** 校验并原子落盘 `config.json` (POSIX 下锁定为 0o600 仅当前用户可读) */
export function saveWakeConfig(
  filePath: string,
  config: WakeConfig,
  options: { platform?: NodeJS.Platform; locale?: WakeLocale } = {},
): WakeConfig {
  const { locale } = options;
  if (filePath.trim() === '') {
    throw new WakeError(
      'CONFIG_WRITE_FAILED',
      loc(
        locale,
        '配置文件路径为空 (无法解析家目录, 请传 --config 或设 WAKE_CONFIG)',
        'Configuration file path is empty (cannot resolve home directory; pass --config or set WAKE_CONFIG)',
      ),
    );
  }
  const normalized = validateWakeConfig(config, locale);
  const platform = options.platform ?? process.platform;
  const ops = platform === 'win32' ? win32 : posix;
  const resolvedPath = resolveSafeWakeFilePath(
    filePath,
    platform,
    'CONFIG_WRITE_FAILED',
    locale,
  );
  checkTargetNotSymlink(resolvedPath, locale);
  const parent = ops.dirname(resolvedPath);

  try {
    mkdirSync(parent, { recursive: true, mode: 0o700 });
  } catch (error) {
    throw new WakeError(
      'CONFIG_WRITE_FAILED',
      loc(
        locale,
        `创建配置目录失败 (${parent}): ${(error as Error).message}`,
        `Failed to create configuration directory (${parent}): ${(error as Error).message}`,
      ),
      { cause: error },
    );
  }

  const tmpPath = ops.join(
    parent,
    `.config.tmp.${String(process.pid)}.${String(Date.now())}.${randomBytes(6).toString('hex')}`,
  );
  const payload = `${JSON.stringify(normalized, null, 2)}\n`;

  const retryRename = (src: string, dst: string): void => {
    const delays = [25, 75, 150];
    const sleepBuf = new Int32Array(new SharedArrayBuffer(4));
    for (let attempt = 0; ; attempt += 1) {
      try {
        renameSync(src, dst);
        return;
      } catch (err) {
        const code = (err as NodeJS.ErrnoException).code ?? '';
        if (
          platform === 'win32' &&
          (code === 'EPERM' || code === 'EACCES' || code === 'EBUSY') &&
          attempt < delays.length
        ) {
          Atomics.wait(sleepBuf, 0, 0, delays[attempt]!);
          continue;
        }
        throw err;
      }
    }
  };

  try {
    writeFileSync(tmpPath, payload, {
      encoding: 'utf8',
      flag: 'wx',
      mode: 0o600,
    });
    if (platform !== 'win32') {
      chmodSync(tmpPath, 0o600);
    }
    retryRename(tmpPath, resolvedPath);
    if (platform !== 'win32') {
      chmodSync(resolvedPath, 0o600);
    }
  } catch (error) {
    try {
      rmSync(tmpPath, { force: true });
    } catch {
      // 清理临时文件尽力而为
    }
    throw new WakeError(
      'CONFIG_WRITE_FAILED',
      loc(
        locale,
        `写入配置文件失败 (${resolvedPath}): ${(error as Error).message}`,
        `Failed to write configuration file (${resolvedPath}): ${(error as Error).message}`,
      ),
      { cause: error },
    );
  }

  return normalized;
}

/** 新增或更新单个目标设备条目并落盘 */
export function upsertWakeTarget(
  filePath: string,
  name: string,
  target: WakeTargetConfig,
  options: {
    setDefault?: boolean;
    overwrite?: boolean;
    locale?: WakeLocale;
  } = {},
): WakeConfig {
  const { locale } = options;
  const safeName = validateTargetName(name, locale);
  const resolvedPath = resolveSafeWakeFilePath(
    filePath,
    process.platform,
    'CONFIG_WRITE_FAILED',
    locale,
  );
  const loaded = tryLoadWakeConfig(resolvedPath, locale);
  const current: WakeConfig = loaded.exists
    ? loaded.loaded.config
    : { version: 1, targets: {} };

  if (options.overwrite === false && Object.hasOwn(current.targets, safeName)) {
    throw new WakeError(
      'CONFIG_WRITE_FAILED',
      loc(
        locale,
        `目标 "${safeName}" 已存在于 ${resolvedPath} (传入 --force 允许覆盖)`,
        `Target "${safeName}" already exists in ${resolvedPath} (pass --force to overwrite)`,
      ),
    );
  }

  const nextTargets: Record<string, WakeTargetConfig> = {
    ...current.targets,
    [safeName]: target,
  };
  const shouldSetDefault =
    options.setDefault === true ||
    current.defaultTarget === undefined ||
    Object.keys(current.targets).length === 0;
  let nextDefault = current.defaultTarget;
  if (shouldSetDefault) {
    nextDefault = safeName;
  }

  return saveWakeConfig(
    resolvedPath,
    {
      version: 1,
      ...(nextDefault !== undefined ? { defaultTarget: nextDefault } : {}),
      targets: nextTargets,
    },
    { locale },
  );
}

/** 从配置中移除指定目标 (若为 defaultTarget 则同步重置) */
export function removeWakeTarget(
  filePath: string,
  name: string,
  options: { locale?: WakeLocale } = {},
): WakeConfig {
  const { locale } = options;
  const safeName = validateTargetName(name, locale);
  const resolvedPath =
    filePath.trim() === ''
      ? filePath
      : resolveSafeWakeFilePath(
          filePath,
          process.platform,
          'CONFIG_WRITE_FAILED',
          locale,
        );
  const loaded = tryLoadWakeConfig(resolvedPath, locale);
  if (!loaded.exists) {
    throw new WakeError(
      'CONFIG_ABSENT',
      loc(
        locale,
        `未找到配置文件: ${resolvedPath}`,
        `Wake configuration file not found: ${resolvedPath}`,
      ),
    );
  }
  const current = loaded.loaded.config;
  if (!Object.hasOwn(current.targets, safeName)) {
    throw new WakeError(
      'TARGET_NOT_FOUND',
      loc(
        locale,
        `目标 "${safeName}" 不存在`,
        `Target "${safeName}" does not exist`,
      ),
    );
  }

  const nextTargets: Record<string, WakeTargetConfig> = {};
  for (const [k, v] of Object.entries(current.targets)) {
    if (k !== safeName) nextTargets[k] = v;
  }
  const remaining = Object.keys(nextTargets);
  let nextDefault = current.defaultTarget;
  if (current.defaultTarget === safeName) {
    nextDefault = remaining.length === 1 ? remaining[0] : undefined;
  }

  return saveWakeConfig(
    resolvedPath,
    {
      version: 1,
      ...(nextDefault !== undefined ? { defaultTarget: nextDefault } : {}),
      targets: nextTargets,
    },
    { locale },
  );
}
