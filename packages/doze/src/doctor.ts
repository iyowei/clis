/**
 * `@iyowei/doze` 严格只读环境与睡眠锁诊断 (`doze doctor`):
 * 检查配置、本机 `ssh`、SSH 端点解析、TCP 连通、免密 SSH、远端 OS/特权以及活跃唤醒锁 (`powercfg /requests` / `systemd-inhibit` / `pmset -g assertions`),
 * 绝不触发休眠。
 */
import {
  DEFAULT_SSH_TIMEOUT_MS,
  resolveDozeConfigPath,
  resolveTargetFromConfig,
  tryLoadDozeConfig,
} from './config.ts';
import { raceWithAbort, throwIfAborted } from './errors.ts';
import { type DozeLocale, loc } from './locale.ts';
import { probeTcpPort } from './network.ts';
import { clampPositiveMs } from './plan.ts';
import {
  inspectRemoteHost,
  resolveSshBinary,
  resolveSshEndpoint,
} from './ssh.ts';
import type {
  DozeDeps,
  DozeDoctorReport,
  DozeOsPreference,
  DozePathContext,
  DozeWarning,
  SshEndpointInfo,
} from './types.ts';
import {
  validateOsPreference,
  validatePort,
  validateSafeHost,
  validateSafeSshTarget,
} from './validate.ts';

export interface DiagnoseDozeOptions extends DozePathContext {
  target?: string;
  os?: DozeOsPreference;
  host?: string;
  port?: number;
  sshTimeoutMs?: number;
  signal?: AbortSignal;
  locale?: DozeLocale;
}

interface ResolvedDoctorTarget {
  configExists: boolean;
  configError?: string;
  targetName?: string;
  targetFromConfig?: boolean;
  ssh?: string;
  osPreference: DozeOsPreference;
  explicitHost?: string;
  explicitPort?: number;
  sshTimeoutMs: number;
}

function resolveDoctorTarget(
  configPath: string,
  options: DiagnoseDozeOptions,
): ResolvedDoctorTarget {
  const { locale } = options;
  const explicitSshTimeout =
    options.sshTimeoutMs !== undefined
      ? clampPositiveMs(
          options.sshTimeoutMs,
          DEFAULT_SSH_TIMEOUT_MS,
          [2_000, 60_000],
          'sshTimeoutMs',
          locale,
        )
      : undefined;
  const fallbackTimeout = explicitSshTimeout ?? DEFAULT_SSH_TIMEOUT_MS;
  const explicitOs =
    options.os !== undefined
      ? validateOsPreference(options.os, locale)
      : undefined;
  const explicitHost =
    options.host !== undefined
      ? validateSafeHost(options.host, locale)
      : undefined;
  const explicitPort =
    options.port !== undefined
      ? validatePort(options.port, 22, locale)
      : undefined;

  let loaded;
  try {
    loaded = tryLoadDozeConfig(configPath, locale);
  } catch (error) {
    const fallbackSsh =
      options.target !== undefined
        ? validateSafeSshTarget(options.target, locale)
        : undefined;
    return {
      configExists: true,
      configError: (error as Error).message,
      ...(options.target !== undefined ? { targetName: options.target } : {}),
      ...(fallbackSsh !== undefined ? { ssh: fallbackSsh } : {}),
      osPreference: explicitOs ?? 'auto',
      ...(explicitHost !== undefined ? { explicitHost } : {}),
      ...(explicitPort !== undefined ? { explicitPort } : {}),
      sshTimeoutMs: fallbackTimeout,
    };
  }

  if (options.target !== undefined) {
    const trimmed = options.target.trim();
    if (loaded.exists && Object.hasOwn(loaded.loaded.config.targets, trimmed)) {
      const entry = loaded.loaded.config.targets[trimmed]!;
      return {
        configExists: true,
        targetName: trimmed,
        targetFromConfig: true,
        ssh: entry.ssh,
        osPreference: explicitOs ?? entry.os ?? 'auto',
        ...(explicitHost !== undefined || entry.host !== undefined
          ? { explicitHost: explicitHost ?? entry.host }
          : {}),
        ...(explicitPort !== undefined || entry.port !== undefined
          ? { explicitPort: explicitPort ?? entry.port }
          : {}),
        sshTimeoutMs:
          explicitSshTimeout ?? entry.sshTimeoutMs ?? DEFAULT_SSH_TIMEOUT_MS,
      };
    }
    const safeSsh = validateSafeSshTarget(trimmed, locale);
    return {
      configExists: loaded.exists,
      targetName: safeSsh,
      targetFromConfig: false,
      ssh: safeSsh,
      osPreference: explicitOs ?? 'auto',
      ...(explicitHost !== undefined ? { explicitHost } : {}),
      ...(explicitPort !== undefined ? { explicitPort } : {}),
      sshTimeoutMs: fallbackTimeout,
    };
  }

  if (!loaded.exists) {
    return {
      configExists: false,
      osPreference: explicitOs ?? 'auto',
      ...(explicitHost !== undefined ? { explicitHost } : {}),
      ...(explicitPort !== undefined ? { explicitPort } : {}),
      sshTimeoutMs: fallbackTimeout,
    };
  }

  const cfg = loaded.loaded.config;
  const shouldLookup =
    cfg.defaultTarget !== undefined || Object.keys(cfg.targets).length === 1;
  if (!shouldLookup) {
    return {
      configExists: true,
      osPreference: explicitOs ?? 'auto',
      ...(explicitHost !== undefined ? { explicitHost } : {}),
      ...(explicitPort !== undefined ? { explicitPort } : {}),
      sshTimeoutMs: fallbackTimeout,
    };
  }

  try {
    const hit = resolveTargetFromConfig(cfg, undefined, locale);
    return {
      configExists: true,
      targetName: hit.name,
      targetFromConfig: true,
      ssh: hit.target.ssh,
      osPreference: explicitOs ?? hit.target.os ?? 'auto',
      ...(explicitHost !== undefined || hit.target.host !== undefined
        ? { explicitHost: explicitHost ?? hit.target.host }
        : {}),
      ...(explicitPort !== undefined || hit.target.port !== undefined
        ? { explicitPort: explicitPort ?? hit.target.port }
        : {}),
      sshTimeoutMs:
        explicitSshTimeout ?? hit.target.sshTimeoutMs ?? DEFAULT_SSH_TIMEOUT_MS,
    };
  } catch (error) {
    return {
      configExists: true,
      configError: (error as Error).message,
      osPreference: explicitOs ?? 'auto',
      sshTimeoutMs: fallbackTimeout,
    };
  }
}

/** 严格只读诊断本机 SSH、目标连通性、远端休眠权限与活跃唤醒锁 (绝不触发休眠) */
export async function diagnoseDoze(
  options: DiagnoseDozeOptions = {},
  deps: DozeDeps = {},
): Promise<DozeDoctorReport> {
  const { locale, signal } = options;
  throwIfAborted(signal, locale);

  const configPath = resolveDozeConfigPath(options);
  const sshBin = (deps.ssh?.findSshBinary ?? resolveSshBinary)();
  const resolved = resolveDoctorTarget(configPath, options);
  const warnings: DozeWarning[] = [];

  if (resolved.ssh === undefined) {
    return {
      configPath,
      configExists: resolved.configExists,
      ...(resolved.configError !== undefined
        ? { configError: resolved.configError }
        : {}),
      sshBinAvailable: sshBin !== null,
      ...(sshBin !== null ? { sshBin } : {}),
      blockers: [],
      warnings,
    };
  }

  let endpoint: SshEndpointInfo | null = null;
  if (sshBin !== null) {
    endpoint = await raceWithAbort(
      (deps.ssh?.resolveEndpoint ?? resolveSshEndpoint)({
        ssh: resolved.ssh,
        timeoutMs: resolved.sshTimeoutMs,
        ...(signal !== undefined ? { signal } : {}),
        ...(locale !== undefined ? { locale } : {}),
      }),
      signal,
      locale,
    );
    throwIfAborted(signal, locale);
  }

  const hasProxy =
    endpoint?.proxyJump !== undefined || endpoint?.proxyCommand !== undefined;
  const tcpHost =
    resolved.explicitHost ?? (!hasProxy ? endpoint?.hostname : undefined);
  const tcpPort = resolved.explicitPort ?? endpoint?.port ?? 22;

  let tcpReachable: boolean | undefined;
  let tcpLatencyMs: number | undefined;
  if (tcpHost !== undefined) {
    const probeTcp = deps.network?.probeTcp ?? probeTcpPort;
    const tcpRes = await raceWithAbort(
      probeTcp(tcpHost, tcpPort, 1_500, signal),
      signal,
      locale,
    );
    throwIfAborted(signal, locale);
    tcpReachable = tcpRes.reachable;
    tcpLatencyMs = tcpRes.latencyMs;
  }

  let sshReachable: boolean | undefined;
  let remoteOs: DozeDoctorReport['remoteOs'];
  let canSleep: boolean | undefined;
  let hibernateAllowed: boolean | undefined;
  let suspendAllowed: boolean | undefined;
  let sleepCommand: string | undefined;
  let blockers: DozeDoctorReport['blockers'] = [];
  let blockersNote: string | undefined;
  let errorMsg: string | undefined;

  if (sshBin !== null) {
    const inspectFn = deps.ssh?.inspectHost ?? inspectRemoteHost;
    const outcome = await raceWithAbort(
      inspectFn({
        ssh: resolved.ssh,
        osPreference: resolved.osPreference,
        timeoutMs: resolved.sshTimeoutMs,
        ...(signal !== undefined ? { signal } : {}),
        ...(locale !== undefined ? { locale } : {}),
      }),
      signal,
      locale,
    );
    throwIfAborted(signal, locale);
    sshReachable = outcome.reachable;
    if (outcome.inspect !== undefined) {
      remoteOs = outcome.inspect.os;
      canSleep = outcome.inspect.canSleep;
      hibernateAllowed = outcome.inspect.hibernateAllowed;
      suspendAllowed = outcome.inspect.suspendAllowed;
      sleepCommand = outcome.inspect.sleepCommand;
      blockers = outcome.inspect.blockers;
      blockersNote = outcome.inspect.blockersNote;
      if (outcome.inspect.reason !== undefined) {
        errorMsg = outcome.inspect.reason;
      }
      if (blockersNote !== undefined) {
        warnings.push({
          code: 'BLOCKERS_UNAVAILABLE',
          message: blockersNote,
        });
      }
    } else if (outcome.reason !== undefined) {
      errorMsg = outcome.reason;
    }
  } else {
    sshReachable = false;
    errorMsg = loc(
      locale,
      '本机未找到可用 ssh 可执行文件',
      'Local ssh executable not found',
    );
  }

  return {
    configPath,
    configExists: resolved.configExists,
    ...(resolved.configError !== undefined
      ? { configError: resolved.configError }
      : {}),
    ...(resolved.targetName !== undefined
      ? { targetName: resolved.targetName }
      : {}),
    ...(resolved.targetFromConfig !== undefined
      ? { targetFromConfig: resolved.targetFromConfig }
      : {}),
    ssh: resolved.ssh,
    sshBinAvailable: sshBin !== null,
    ...(sshBin !== null ? { sshBin } : {}),
    ...(endpoint !== null ? { endpoint } : {}),
    ...(tcpReachable !== undefined ? { tcpReachable } : {}),
    ...(tcpLatencyMs !== undefined ? { tcpLatencyMs } : {}),
    ...(sshReachable !== undefined ? { sshReachable } : {}),
    ...(remoteOs !== undefined ? { remoteOs } : {}),
    ...(canSleep !== undefined ? { canSleep } : {}),
    ...(hibernateAllowed !== undefined ? { hibernateAllowed } : {}),
    ...(suspendAllowed !== undefined ? { suspendAllowed } : {}),
    ...(sleepCommand !== undefined ? { sleepCommand } : {}),
    blockers,
    ...(blockersNote !== undefined ? { blockersNote } : {}),
    warnings,
    ...(errorMsg !== undefined ? { error: errorMsg } : {}),
  };
}
