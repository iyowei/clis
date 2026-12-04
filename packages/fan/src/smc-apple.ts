/**
 * macOS `AppleSMC` 真实硬件传输实现:
 * 仅在 `darwin` 上经随包分发的原生 Universal Mach-O 助手 (`fan-helper`, `arm64 + x86_64`) 与 `/usr/bin/sudo` 调用 `IOKit`。
 * 绝不使用裸命令名执行系统工具, 防 `PATH` / `cwd` 劫持; 非 macOS 平台显式抛出 `UNSUPPORTED_PLATFORM`。
 */
import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';

import { FanError } from './errors.ts';
import { type FanLocale, loc } from './locale.ts';
import { resolveNativeHelperPath } from './native-helper.ts';
import type { FanInfo, FanTransport, FanWriteRequest } from './types.ts';

/** @deprecated 不再依赖系统 Python; 仅保留导出以维持 1.x 向后兼容 */
export const MACOS_PYTHON3_BIN = '/usr/bin/python3';
export const MACOS_SUDO_BIN = '/usr/bin/sudo';
export const MACOS_PGREP_BIN = '/usr/bin/pgrep';

export interface AppleSmcDeps {
  platform?: NodeJS.Platform;
  /** 原生 `fan-helper` 绝对路径覆写 (默认自动解析随包分发的 `assets/bin/fan-helper`) */
  helperBin?: string;
  /** @deprecated 不再使用, 保留可选字段以兼容旧调用方 */
  python3Bin?: string;
  sudoBin?: string;
  pgrepBin?: string;
  geteuid?: () => number;
  exists?: (path: string) => boolean;
  spawnSyncFn?: typeof spawnSync;
  readTimeoutMs?: number;
  writeTimeoutMs?: number;
  /** 非交互模式 (如 `--json`): 向 `/usr/bin/sudo` 传入 `-n` 并启用超时, 禁止打开 `/dev/tty` 阻塞 */
  nonInteractive?: boolean;
  locale?: FanLocale;
}

interface ResolvedAppleSmcDeps {
  platform: NodeJS.Platform;
  helperBin: string;
  sudoBin: string;
  pgrepBin: string;
  geteuid: () => number;
  exists: (path: string) => boolean;
  spawnSyncFn: typeof spawnSync;
  readTimeoutMs: number;
  writeTimeoutMs: number;
  nonInteractive: boolean;
  locale: FanLocale | undefined;
}

function assertSupportedHost(
  platform: NodeJS.Platform,
  helperBin: string,
  exists: (path: string) => boolean,
  locale: FanLocale | undefined,
): void {
  if (platform !== 'darwin') {
    throw new FanError(
      'UNSUPPORTED_PLATFORM',
      loc(
        locale,
        `fan 仅支持 macOS AppleSMC (当前平台: ${platform})`,
        `macOS AppleSMC fan control is only supported on macOS (current: ${platform})`,
      ),
      { details: { reason: 'unsupported_platform', platform } },
    );
  }
  if (!exists(helperBin)) {
    throw new FanError(
      'SMC_UNAVAILABLE',
      loc(
        locale,
        `缺少原生 AppleSMC 助手 (${helperBin}), 请重新安装 @iyowei/fan-cli 或 @iyowei/fan`,
        `Native AppleSMC helper binary is missing (${helperBin}); reinstall @iyowei/fan-cli or @iyowei/fan`,
      ),
      { details: { reason: 'missing_helper', path: helperBin } },
    );
  }
}

interface ParsedSmcOutput {
  fans: FanInfo[];
  hotspotTempC?: number;
}

function parseSmcOutput(
  raw: string,
  locale: FanLocale | undefined,
): ParsedSmcOutput {
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch (error) {
    throw new FanError(
      'SMC_COMMAND_FAILED',
      loc(
        locale,
        `AppleSMC 返回了无效 JSON: ${raw.trim() || '(empty)'}`,
        `AppleSMC returned invalid JSON: ${raw.trim() || '(empty)'}`,
      ),
      {
        cause: error,
        details: {
          reason: 'smc_command_failed',
          detail: `Invalid JSON: ${raw.trim() || '(empty)'}`,
        },
      },
    );
  }
  if (Array.isArray(parsed)) {
    return { fans: parsed as FanInfo[] };
  }
  if (
    parsed !== null &&
    typeof parsed === 'object' &&
    Array.isArray((parsed as { fans?: unknown }).fans)
  ) {
    const obj = parsed as { fans: FanInfo[]; hotspotTempC?: unknown };
    const temp =
      typeof obj.hotspotTempC === 'number' &&
      Number.isFinite(obj.hotspotTempC) &&
      obj.hotspotTempC > 0 &&
      obj.hotspotTempC <= 125
        ? obj.hotspotTempC
        : undefined;
    return {
      fans: obj.fans,
      ...(temp !== undefined ? { hotspotTempC: temp } : {}),
    };
  }
  throw new FanError(
    'SMC_COMMAND_FAILED',
    loc(
      locale,
      'AppleSMC 返回格式异常 (非数组)',
      'AppleSMC returned unexpected response shape',
    ),
    {
      details: {
        reason: 'smc_command_failed',
        detail: 'Unexpected non-array response from AppleSMC',
      },
    },
  );
}

function runSmcPayload(
  payload: unknown,
  elevate: boolean,
  deps: ResolvedAppleSmcDeps,
): ParsedSmcOutput {
  assertSupportedHost(deps.platform, deps.helperBin, deps.exists, deps.locale);
  const serialized = JSON.stringify(payload);
  const needsSudo = elevate && deps.geteuid() !== 0;

  if (needsSudo && !deps.exists(deps.sudoBin)) {
    throw new FanError(
      'PERMISSION_DENIED',
      loc(
        deps.locale,
        `修改风扇转速需要 root 权限, 但找不到 ${deps.sudoBin}`,
        `Administrator privileges are required to change fan speed, but ${deps.sudoBin} was not found`,
      ),
      { details: { reason: 'missing_sudo', path: deps.sudoBin } },
    );
  }

  const nonInteractive = deps.nonInteractive;
  const command = needsSudo ? deps.sudoBin : deps.helperBin;
  let args: string[];
  if (!needsSudo) {
    args = ['smc', serialized];
  } else if (nonInteractive) {
    args = ['-n', deps.helperBin, 'smc', serialized];
  } else {
    args = [deps.helperBin, 'smc', serialized];
  }

  const timeoutMs = elevate ? deps.writeTimeoutMs : deps.readTimeoutMs;
  const result = deps.spawnSyncFn(command, args, {
    encoding: 'utf8',
    stdio: [
      needsSudo && !nonInteractive ? 'inherit' : 'ignore',
      'pipe',
      'pipe',
    ],
    // 需交互输入 sudo 密码时不可加短超时, 非交互 (`--json`) 与非 sudo 路径一律限制超时防挂死
    ...(needsSudo && !nonInteractive ? {} : { timeout: timeoutMs }),
  });

  if (result.error !== undefined) {
    const errCode = (result.error as NodeJS.ErrnoException).code;
    const isTimeout =
      errCode === 'ETIMEDOUT' ||
      /ETIMEDOUT|timed out/i.test(result.error.message);
    throw new FanError(
      isTimeout ? 'SMC_UNAVAILABLE' : 'SMC_COMMAND_FAILED',
      isTimeout
        ? loc(
            deps.locale,
            `${elevate ? '写入' : '读取'} AppleSMC 超时 (${timeoutMs}ms)`,
            `Timed out ${elevate ? 'writing to' : 'reading from'} AppleSMC (${timeoutMs}ms)`,
          )
        : loc(
            deps.locale,
            `执行 ${command} 失败: ${result.error.message}`,
            `Failed to execute ${command}: ${result.error.message}`,
          ),
      {
        cause: result.error,
        details: isTimeout
          ? { reason: 'smc_timeout', timeoutMs, elevate }
          : {
              reason: 'smc_command_failed',
              detail: `${command}: ${result.error.message}`,
            },
      },
    );
  }
  if (result.status !== 0) {
    const detail = (result.stderr ?? '').trim();
    const killedByUser =
      result.signal === 'SIGINT' ||
      result.signal === 'SIGTERM' ||
      result.status === 130;
    if (
      needsSudo &&
      (killedByUser ||
        /password is required|a terminal is required|not in the sudoers|incorrect password/i.test(
          detail,
        ))
    ) {
      throw new FanError(
        'PERMISSION_DENIED',
        loc(
          deps.locale,
          `sudo 提权失败: ${detail || '需要交互输入管理员密码'}`,
          'Administrator privileges required (sudo authentication cancelled or denied)',
        ),
        { details: { reason: 'sudo_denied', detail } },
      );
    }
    const code = result.status === 2 ? 'SMC_UNAVAILABLE' : 'SMC_COMMAND_FAILED';
    const exitDetail =
      result.signal !== null
        ? `signal ${result.signal}`
        : `exit code ${String(result.status)}`;
    const reasonZh =
      result.signal !== null
        ? `信号 ${result.signal}`
        : `退出码 ${String(result.status)}`;
    const enPrefix =
      code === 'SMC_UNAVAILABLE'
        ? 'AppleSMC unavailable'
        : 'AppleSMC command failed';
    throw new FanError(
      code,
      loc(
        deps.locale,
        detail !== '' ? detail : `AppleSMC 调用失败 (${reasonZh})`,
        detail !== ''
          ? `${enPrefix}: ${detail}`
          : `${enPrefix} (${exitDetail})`,
      ),
      {
        details: {
          reason:
            code === 'SMC_UNAVAILABLE'
              ? 'smc_service_unavailable'
              : 'smc_command_failed',
          detail: detail !== '' ? detail : exitDetail,
        },
      },
    );
  }
  return parseSmcOutput(result.stdout ?? '', deps.locale);
}

/** 创建基于 macOS `AppleSMC` 的 `FanTransport` 实例 */
export function createAppleSmcTransport(
  overrides: AppleSmcDeps = {},
): FanTransport {
  const existsFn = overrides.exists ?? existsSync;
  const deps: ResolvedAppleSmcDeps = {
    platform: overrides.platform ?? process.platform,
    helperBin: overrides.helperBin ?? resolveNativeHelperPath(),
    sudoBin: overrides.sudoBin ?? MACOS_SUDO_BIN,
    pgrepBin: overrides.pgrepBin ?? MACOS_PGREP_BIN,
    geteuid:
      overrides.geteuid ??
      (() => (typeof process.geteuid === 'function' ? process.geteuid() : -1)),
    exists: existsFn,
    spawnSyncFn: overrides.spawnSyncFn ?? spawnSync,
    readTimeoutMs: overrides.readTimeoutMs ?? 10_000,
    writeTimeoutMs: overrides.writeTimeoutMs ?? 30_000,
    nonInteractive: overrides.nonInteractive === true,
    locale: overrides.locale,
  };
  let lastHotspotTempC: number | undefined;

  return {
    readFans(): FanInfo[] {
      const out = runSmcPayload({ op: 'read', includeTemp: true }, false, deps);
      lastHotspotTempC = out.hotspotTempC;
      return out.fans;
    },
    applyWrites(requests: readonly FanWriteRequest[]): FanInfo[] {
      const out = runSmcPayload(
        { op: 'write', requests, includeTemp: true },
        true,
        deps,
      );
      lastHotspotTempC = out.hotspotTempC;
      return out.fans;
    },
    readHotspotTempC(): number | undefined {
      return lastHotspotTempC;
    },
    isMacsFanControlRunning(): boolean {
      if (deps.platform !== 'darwin' || !deps.exists(deps.pgrepBin)) {
        return false;
      }
      const res = deps.spawnSyncFn(deps.pgrepBin, ['-x', 'Macs Fan Control'], {
        stdio: 'ignore',
        timeout: deps.readTimeoutMs,
      });
      return res.status === 0;
    },
  };
}
