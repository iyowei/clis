/**
 * `@iyowei/wake` 唤醒主流程编排器: 合并配置与显式参数、在线预检、SSH 中继故障转移、本机子网感知降级及就绪轮询。
 */
import {
  DEFAULT_RELAY_TIMEOUT_MS,
  DEFAULT_WAIT_TIMEOUT_MS,
  resolveTargetFromConfig,
  resolveWakeConfigPath,
  tryLoadWakeConfig,
} from './config.ts';
import {
  WakeError,
  raceWithAbort,
  sleepCancelable,
  throwIfAborted,
} from './errors.ts';
import { type WakeLocale, loc } from './locale.ts';
import {
  normalizeMacList,
  parseIpv4Octets,
  validateBroadcastIpv4,
  validatePort,
  validateSafeHost,
  validateSafeRelay,
  validateTargetName,
} from './magic.ts';
import {
  listLocalLanInterfaces,
  probeTcpPort,
  resolveBroadcastTargets,
  sendUdpMagicBurst,
} from './network.ts';
import { buildRemoteWakeArgs, dispatchViaRelayList } from './relay.ts';
import type {
  RelayAttempt,
  WakeDeps,
  WakeReport,
  WakeTargetConfig,
  WakeTargetOptions,
  WakeWarning,
} from './types.ts';

interface ResolvedWakePlan {
  targetLabel: string;
  configTargetName?: string;
  macs: string[];
  hasExplicitMacs: boolean;
  host?: string;
  port: number;
  broadcast: string[];
  relays: string[];
  wait: boolean;
  waitTimeoutMs: number;
  relayTimeoutMs: number;
  remoteWakeBin?: string;
  pollIntervalMs: number;
  reburstIntervalMs: number;
  localOnly: boolean;
  noLocalFallback: boolean;
  force: boolean;
  repeatPerDestination: number;
  rounds: number;
  locale?: WakeLocale;
}

function failWake(
  code: WakeError['code'],
  locale: WakeLocale | undefined,
  zh: string,
  en: string,
): never {
  throw new WakeError(code, loc(locale, zh, en));
}

function lookupConfiguredTarget(
  options: WakeTargetOptions,
  hasExplicitMacs: boolean,
  allowRemoteLookup: boolean,
): { name?: string; entry?: WakeTargetConfig } {
  if (hasExplicitMacs && options.target === undefined) return {};
  const { locale } = options;
  const configPath = resolveWakeConfigPath(options);
  const maybeConfig = tryLoadWakeConfig(configPath, locale);
  if (!maybeConfig.exists) {
    if (!hasExplicitMacs && !allowRemoteLookup) {
      failWake(
        'CONFIG_ABSENT',
        locale,
        `未找到 wake 配置文件: ${configPath} (运行 wake init 创建, 或通过 --mac 直接指定 MAC 地址)`,
        `Wake configuration file not found: ${configPath} (run 'wake init' or pass --mac)`,
      );
    }
    return {};
  }

  if (options.target !== undefined) {
    try {
      const hit = resolveTargetFromConfig(
        maybeConfig.loaded.config,
        options.target,
        locale,
      );
      return { name: hit.name, entry: hit.target };
    } catch (error) {
      if (allowRemoteLookup || hasExplicitMacs) return {};
      throw error;
    }
  }
  if (hasExplicitMacs) return {};
  const hit = resolveTargetFromConfig(
    maybeConfig.loaded.config,
    undefined,
    locale,
  );
  return { name: hit.name, entry: hit.target };
}

function resolveWakePlan(options: WakeTargetOptions): ResolvedWakePlan {
  const { locale } = options;
  const hasExplicitMacs = options.macs !== undefined && options.macs.length > 0;
  const relaysOverride = options.relays ?? [];
  const allowRemoteLookup =
    !options.localOnly &&
    options.target !== undefined &&
    relaysOverride.length > 0 &&
    !hasExplicitMacs;

  const { name: configName, entry: configEntry } = lookupConfiguredTarget(
    options,
    hasExplicitMacs,
    allowRemoteLookup,
  );

  const rawMacs = hasExplicitMacs ? options.macs! : (configEntry?.macs ?? []);
  const macs = rawMacs.length > 0 ? normalizeMacList(rawMacs, locale) : [];
  if (macs.length === 0 && !allowRemoteLookup) {
    failWake(
      'INVALID_MAC',
      locale,
      '缺少有效的目标 MAC 地址',
      'At least one valid MAC address is required',
    );
  }
  const validatedTarget =
    options.target !== undefined
      ? validateTargetName(options.target, locale)
      : undefined;
  const targetLabel = configName ?? validatedTarget ?? macs[0] ?? 'ad-hoc';
  const host =
    options.host !== undefined
      ? validateSafeHost(options.host, locale)
      : configEntry?.host;
  const port = validatePort(options.port ?? configEntry?.port, 22, locale);
  const broadcast = (
    (options.broadcast?.length ?? 0) > 0
      ? options.broadcast!
      : (configEntry?.broadcast ?? [])
  ).map((v) => validateBroadcastIpv4(v, locale));
  const relays = options.localOnly
    ? []
    : (relaysOverride.length > 0
        ? relaysOverride
        : (configEntry?.relays ?? [])
      ).map((v) => validateSafeRelay(v, locale));
  const configTargetName = configName ?? validatedTarget;

  return {
    targetLabel,
    ...(configTargetName !== undefined ? { configTargetName } : {}),
    macs,
    hasExplicitMacs: macs.length > 0,
    ...(host !== undefined ? { host } : {}),
    port,
    broadcast,
    relays,
    wait: options.wait ?? host !== undefined,
    waitTimeoutMs:
      options.waitTimeoutMs ??
      configEntry?.waitTimeoutMs ??
      DEFAULT_WAIT_TIMEOUT_MS,
    relayTimeoutMs:
      options.relayTimeoutMs ??
      configEntry?.relayTimeoutMs ??
      DEFAULT_RELAY_TIMEOUT_MS,
    remoteWakeBin: options.remoteWakeBin ?? configEntry?.remoteWakeBin,
    pollIntervalMs: options.pollIntervalMs ?? 1_000,
    reburstIntervalMs: options.reburstIntervalMs ?? 15_000,
    localOnly: options.localOnly === true,
    noLocalFallback: options.noLocalFallback === true,
    force: options.force === true,
    repeatPerDestination: options.repeatPerDestination ?? 2,
    rounds: options.rounds ?? 2,
    ...(locale !== undefined ? { locale } : {}),
  };
}

interface DispatchOutcome {
  method: 'relay' | 'local';
  activeRelay?: string;
  packetsSent: number;
  destinations: string[];
  relayAttempts: RelayAttempt[];
  warnings: WakeWarning[];
}

async function dispatchOnce(
  plan: ResolvedWakePlan,
  deps: WakeDeps,
  onProgress: WakeTargetOptions['onProgress'],
  options: { roundsOverride?: number; signal?: AbortSignal } = {},
): Promise<DispatchOutcome> {
  const { locale } = plan;
  const relayAttempts: RelayAttempt[] = [];
  const warnings: WakeWarning[] = [];

  if (plan.relays.length > 0) {
    const remoteArgs = buildRemoteWakeArgs({
      targetName: plan.configTargetName,
      macs: plan.hasExplicitMacs ? plan.macs : undefined,
      host: plan.host,
      port: plan.port,
      broadcast: plan.broadcast,
      remoteWakeBin: plan.remoteWakeBin,
      locale,
    });
    const relayed = await dispatchViaRelayList({
      relays: plan.relays,
      remoteArgs,
      timeoutMs: plan.relayTimeoutMs,
      dispatch: deps.relay?.dispatchViaRelay,
      onProgress,
      signal: options.signal,
      locale,
    });
    relayAttempts.push(...relayed.relayAttempts);
    if (relayed.activeRelay !== undefined) {
      return {
        method: 'relay',
        activeRelay: relayed.activeRelay,
        packetsSent: relayed.packetsSent,
        destinations: relayed.destinations,
        relayAttempts,
        warnings,
      };
    }
  }

  if (plan.relays.length > 0 && plan.noLocalFallback) {
    const fallbackWord = loc(locale, '失败', 'failed');
    const reasons = relayAttempts
      .map((a) => `${a.relay}: ${a.reason ?? fallbackWord}`)
      .join('; ');
    failWake(
      'RELAY_FAILED',
      locale,
      `全部 SSH 中继均失败且已禁用本机回退 (${reasons})`,
      `All SSH jump hosts failed and local fallback is disabled (${reasons})`,
    );
  }
  if (!plan.hasExplicitMacs) {
    failWake(
      'RELAY_FAILED',
      locale,
      'SSH 中继未成功且本地无对应 MAC 地址可供直接广播',
      'SSH jump host dispatch failed and no local MAC address is available for broadcast',
    );
  }
  if (plan.relays.length > 0) {
    warnings.push({
      code: 'RELAY_FALLBACK',
      message: loc(
        locale,
        '全部配置中继均不可达, 已自动降级为本机局域网 UDP 广播',
        'All configured jump hosts unreachable; fell back to local LAN UDP broadcast',
      ),
    });
  }

  const { destinations, sourceAddresses, matchedSubnet } =
    resolveBroadcastTargets({
      ...(plan.host !== undefined ? { host: plan.host } : {}),
      explicitBroadcasts: plan.broadcast,
      interfaces: (deps.network?.listInterfaces ?? listLocalLanInterfaces)(),
    });
  if (
    plan.host !== undefined &&
    parseIpv4Octets(plan.host) !== null &&
    !matchedSubnet &&
    plan.broadcast.length === 0
  ) {
    warnings.push({
      code: 'LOCAL_SUBNET_MISMATCH',
      message: loc(
        locale,
        `本机未检测到与 ${plan.host} 同网段的物理局域网接口, 已尝试广播地址 ${destinations.join(', ')}`,
        `No local physical LAN interface matches subnet of ${plan.host}; broadcast sent to ${destinations.join(', ')}`,
      ),
    });
  }
  onProgress?.({ phase: 'local-burst', round: 1, destinations });
  const burst = await (deps.network?.sendUdpBurst ?? sendUdpMagicBurst)({
    macs: plan.macs,
    destinations,
    sourceAddresses,
    repeatPerDestination: plan.repeatPerDestination,
    rounds: options.roundsOverride ?? plan.rounds,
    roundIntervalMs: 350,
    ...(options.signal !== undefined ? { signal: options.signal } : {}),
    ...(locale !== undefined ? { locale } : {}),
  });
  for (const udpWarn of burst.warnings) {
    warnings.push({
      code: 'UDP_SEND_PARTIAL',
      message: loc(
        locale,
        `部分 UDP 广播发送失败: ${udpWarn}`,
        `Partial UDP broadcast send failure: ${udpWarn}`,
      ),
    });
  }
  return {
    method: 'local',
    packetsSent: burst.packetsSent,
    destinations: burst.destinations,
    relayAttempts,
    warnings,
  };
}

/** 唤醒指定目标主机 (配置驱动或纯 CLI 参数驱动) */
export async function wakeTarget(
  options: WakeTargetOptions,
  deps: WakeDeps = {},
): Promise<WakeReport> {
  const { signal, locale } = options;
  throwIfAborted(signal, locale);

  const now = deps.clock?.now ?? (() => Date.now());
  const probeTcp = deps.network?.probeTcp ?? probeTcpPort;
  const startMs = now();
  const plan = resolveWakePlan(options);

  const buildWakeReport = (
    status: WakeReport['status'],
    elapsedMs: number,
    extra: Partial<WakeReport> = {},
  ): WakeReport => ({
    target: plan.targetLabel,
    macs: plan.macs,
    ...(plan.host !== undefined ? { host: plan.host } : {}),
    port: plan.port,
    status,
    method: 'none',
    packetsSent: 0,
    destinations: [],
    relayAttempts: [],
    warnings: [],
    elapsedMs,
    dispatched: false,
    ...extra,
  });

  if (plan.host !== undefined && !plan.force) {
    throwIfAborted(signal, locale);
    options.onProgress?.({
      phase: 'precheck',
      host: plan.host,
      port: plan.port,
    });
    const probe = await raceWithAbort(
      probeTcp(plan.host, plan.port, 1_200, signal),
      signal,
      locale,
    );
    throwIfAborted(signal, locale);
    if (probe.reachable) {
      return buildWakeReport('already-online', Math.max(0, now() - startMs));
    }
  }

  throwIfAborted(signal, locale);
  const initial = await dispatchOnce(plan, deps, options.onProgress, {
    signal,
  });
  throwIfAborted(signal, locale);
  const allWarnings = [...initial.warnings];
  const allAttempts = [...initial.relayAttempts];
  let totalPackets = initial.packetsSent;
  let lastMethod = initial.method;
  let activeRelay = initial.activeRelay;
  const destinations = [...initial.destinations];
  const makeFinalReport = (
    status: 'dispatched' | 'woken' | 'timeout',
    elapsedMs: number,
  ): WakeReport =>
    buildWakeReport(status, elapsedMs, {
      method: lastMethod,
      ...(activeRelay !== undefined ? { activeRelay } : {}),
      packetsSent: totalPackets,
      destinations,
      relayAttempts: allAttempts,
      warnings: allWarnings,
      dispatched: true,
    });

  if (plan.wait === false || plan.host === undefined) {
    return makeFinalReport('dispatched', Math.max(0, now() - startMs));
  }

  let nextReburstAt = startMs + plan.reburstIntervalMs;
  let attempt = 0;

  while (now() - startMs < plan.waitTimeoutMs) {
    throwIfAborted(signal, locale);
    attempt += 1;
    const probeBudgetMs = Math.min(
      1_000,
      Math.max(50, plan.waitTimeoutMs - (now() - startMs)),
    );
    const probe = await raceWithAbort(
      probeTcp(plan.host, plan.port, probeBudgetMs, signal),
      signal,
      locale,
    );
    throwIfAborted(signal, locale);
    const elapsedMs = Math.max(0, now() - startMs);
    if (probe.reachable) return makeFinalReport('woken', elapsedMs);

    options.onProgress?.({
      phase: 'waiting',
      host: plan.host,
      port: plan.port,
      elapsedMs,
      timeoutMs: plan.waitTimeoutMs,
      attempt,
    });

    if (now() >= nextReburstAt && plan.reburstIntervalMs > 0) {
      throwIfAborted(signal, locale);
      try {
        const reburstRelays =
          activeRelay !== undefined
            ? [activeRelay, ...plan.relays.filter((r) => r !== activeRelay)]
            : plan.relays;
        const reburst = await dispatchOnce(
          { ...plan, relays: reburstRelays },
          deps,
          undefined,
          { roundsOverride: 1, signal },
        );
        totalPackets += reburst.packetsSent;
        lastMethod = reburst.method;
        activeRelay =
          reburst.method === 'relay' ? reburst.activeRelay : undefined;
        allAttempts.push(...reburst.relayAttempts);
        allWarnings.push(...reburst.warnings);
      } catch (err) {
        if (err instanceof WakeError && err.code === 'CANCELLED') throw err;
        // 周期补发失败不中断等待轮询
      }
      nextReburstAt = now() + plan.reburstIntervalMs;
    }

    const remainingMs = plan.waitTimeoutMs - (now() - startMs);
    if (remainingMs <= 0) break;
    await sleepCancelable(
      deps.clock?.sleep,
      Math.min(plan.pollIntervalMs, remainingMs),
      signal,
      locale,
    );
  }

  return makeFinalReport('timeout', Math.max(0, now() - startMs));
}
