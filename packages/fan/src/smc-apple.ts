/**
 * macOS `AppleSMC` 真实硬件传输实现 (仅在 `darwin` 上通过 `/usr/bin/python3` 与 `/usr/bin/sudo` 调用 `IOKit`)。
 * 绝不使用裸命令名执行系统工具, 防 `PATH` / `cwd` 劫持; 非 macOS 平台显式抛出 `UNSUPPORTED_PLATFORM`。
 */
import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';

import { FanError } from './errors.ts';
import { SMC_PY_SCRIPT } from './smc-script.ts';
import type { FanInfo, FanTransport, FanWriteRequest } from './types.ts';

export const MACOS_PYTHON3_BIN = '/usr/bin/python3';
export const MACOS_SUDO_BIN = '/usr/bin/sudo';
export const MACOS_PGREP_BIN = '/usr/bin/pgrep';
export const MACOS_XCODE_SELECT_BIN = '/usr/bin/xcode-select';

export interface AppleSmcDeps {
  platform?: NodeJS.Platform;
  python3Bin?: string;
  sudoBin?: string;
  pgrepBin?: string;
  geteuid?: () => number;
  exists?: (path: string) => boolean;
  spawnSyncFn?: typeof spawnSync;
  isPythonStub?: () => boolean;
  readTimeoutMs?: number;
  writeTimeoutMs?: number;
}

const CLT_STUB_DETAIL_RE =
  /xcode-select|command line developer tools|invalid active developer path/i;

function assertSupportedHost(
  platform: NodeJS.Platform,
  python3Bin: string,
  exists: (path: string) => boolean,
  isPythonStub: () => boolean,
): void {
  if (platform !== 'darwin') {
    throw new FanError(
      'UNSUPPORTED_PLATFORM',
      `fan 仅支持 macOS AppleSMC (当前平台: ${platform})`,
      { details: { reason: 'unsupported_platform', platform } },
    );
  }
  if (!exists(python3Bin)) {
    throw new FanError(
      'SMC_UNAVAILABLE',
      `缺少系统 Python 运行时 (${python3Bin}), 无法访问 AppleSMC`,
      { details: { reason: 'missing_python', path: python3Bin } },
    );
  }
  if (isPythonStub()) {
    throw new FanError(
      'SMC_UNAVAILABLE',
      `检测到 ${python3Bin} 为未安装 Xcode Command Line Tools 的占位桩, 请先运行 \`xcode-select --install\``,
      {
        details: {
          reason: 'missing_python',
          path: python3Bin,
          detail:
            'Xcode Command Line Tools not installed; run `xcode-select --install` first',
        },
      },
    );
  }
}

interface ParsedSmcOutput {
  fans: FanInfo[];
  hotspotTempC?: number;
}

function parseSmcOutput(raw: string): ParsedSmcOutput {
  let parsed: unknown;
  try {
    parsed = JSON.parse(raw);
  } catch (error) {
    throw new FanError(
      'SMC_COMMAND_FAILED',
      `AppleSMC 返回了无效 JSON: ${raw.trim() || '(empty)'}`,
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
  throw new FanError('SMC_COMMAND_FAILED', 'AppleSMC 返回格式异常 (非数组)', {
    details: {
      reason: 'smc_command_failed',
      detail: 'Unexpected non-array response from AppleSMC',
    },
  });
}

function runSmcPayload(
  payload: unknown,
  elevate: boolean,
  deps: Required<AppleSmcDeps>,
): ParsedSmcOutput {
  assertSupportedHost(
    deps.platform,
    deps.python3Bin,
    deps.exists,
    deps.isPythonStub,
  );
  const serialized = JSON.stringify(payload);
  const needsSudo = elevate && deps.geteuid() !== 0;

  if (needsSudo && !deps.exists(deps.sudoBin)) {
    throw new FanError(
      'PERMISSION_DENIED',
      `修改风扇转速需要 root 权限, 但找不到 ${deps.sudoBin}`,
      { details: { reason: 'missing_sudo', path: deps.sudoBin } },
    );
  }

  const command = needsSudo ? deps.sudoBin : deps.python3Bin;
  const args = needsSudo
    ? [deps.python3Bin, '-c', SMC_PY_SCRIPT, serialized]
    : ['-c', SMC_PY_SCRIPT, serialized];

  const timeoutMs = elevate ? deps.writeTimeoutMs : deps.readTimeoutMs;
  const result = deps.spawnSyncFn(command, args, {
    encoding: 'utf8',
    stdio: [needsSudo ? 'inherit' : 'ignore', 'pipe', 'pipe'],
    // 需交互输入 sudo 密码时不可加短超时, 其余非交互路径均限制超时防挂死
    ...(needsSudo ? {} : { timeout: timeoutMs }),
  });

  if (result.error !== undefined) {
    const errCode = (result.error as NodeJS.ErrnoException).code;
    const isTimeout =
      errCode === 'ETIMEDOUT' ||
      /ETIMEDOUT|timed out/i.test(result.error.message);
    throw new FanError(
      isTimeout ? 'SMC_UNAVAILABLE' : 'SMC_COMMAND_FAILED',
      isTimeout
        ? `${elevate ? '写入' : '读取'} AppleSMC 超时 (${timeoutMs}ms)`
        : `执行 ${command} 失败: ${result.error.message}`,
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
    if (CLT_STUB_DETAIL_RE.test(detail)) {
      throw new FanError(
        'SMC_UNAVAILABLE',
        `系统 ${deps.python3Bin} 需要先安装 Xcode Command Line Tools, 请运行 \`xcode-select --install\``,
        {
          details: {
            reason: 'missing_python',
            path: deps.python3Bin,
            detail:
              'Xcode Command Line Tools not installed; run `xcode-select --install` first',
          },
        },
      );
    }
    if (
      needsSudo &&
      /password is required|a terminal is required|not in the sudoers|incorrect password/i.test(
        detail,
      )
    ) {
      throw new FanError(
        'PERMISSION_DENIED',
        `sudo 提权失败: ${detail || '需要交互输入管理员密码'}`,
        { details: { reason: 'sudo_denied', detail } },
      );
    }
    const code = result.status === 2 ? 'SMC_UNAVAILABLE' : 'SMC_COMMAND_FAILED';
    const exitDetail =
      result.signal !== null
        ? `signal ${result.signal}`
        : `exit code ${String(result.status)}`;
    const reason =
      result.signal !== null
        ? `信号 ${result.signal}`
        : `退出码 ${String(result.status)}`;
    throw new FanError(
      code,
      detail !== '' ? detail : `AppleSMC 调用失败 (${reason})`,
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
  return parseSmcOutput(result.stdout ?? '');
}

/** 创建基于 macOS `AppleSMC` 的 `FanTransport` 实例 */
export function createAppleSmcTransport(
  overrides: AppleSmcDeps = {},
): FanTransport {
  const platform = overrides.platform ?? process.platform;
  const python3Bin = overrides.python3Bin ?? MACOS_PYTHON3_BIN;
  const existsFn = overrides.exists ?? existsSync;
  let cachedStubState: boolean | null = null;
  const defaultIsPythonStub = (): boolean => {
    if (
      platform !== 'darwin' ||
      python3Bin !== MACOS_PYTHON3_BIN ||
      overrides.spawnSyncFn !== undefined
    ) {
      return false;
    }
    if (cachedStubState !== null) return cachedStubState;
    if (!existsFn(MACOS_XCODE_SELECT_BIN)) {
      cachedStubState = false;
      return false;
    }
    const probe = spawnSync(MACOS_XCODE_SELECT_BIN, ['-p'], {
      stdio: 'ignore',
      timeout: 2_000,
    });
    cachedStubState = probe.error === undefined && probe.status !== 0;
    return cachedStubState;
  };
  const deps: Required<AppleSmcDeps> = {
    platform,
    python3Bin,
    sudoBin: overrides.sudoBin ?? MACOS_SUDO_BIN,
    pgrepBin: overrides.pgrepBin ?? MACOS_PGREP_BIN,
    geteuid:
      overrides.geteuid ??
      (() => (typeof process.geteuid === 'function' ? process.geteuid() : -1)),
    exists: existsFn,
    spawnSyncFn: overrides.spawnSyncFn ?? spawnSync,
    isPythonStub: overrides.isPythonStub ?? defaultIsPythonStub,
    readTimeoutMs: overrides.readTimeoutMs ?? 10_000,
    writeTimeoutMs: overrides.writeTimeoutMs ?? 30_000,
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
