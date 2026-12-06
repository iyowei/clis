/**
 * `@iyowei/doze` 远程休眠主流程编排器:
 * 免配置优先 (直接支持 `~/.ssh/config` 别名或 `user@host`) + 可选 `config.json` 覆盖、
 * 在线预检、远端 OS 自动识别、防断链脱离休眠下发与下线确认轮询。
 */
import {
  DozeError,
  raceWithAbort,
  sleepCancelable,
  throwIfAborted,
} from './errors.ts';
import { loc } from './locale.ts';
import { probeTcpPort } from './network.ts';
import { describePlannedCommand } from './payloads.ts';
import {
  type ResolvedDozePlan,
  decideProbeStrategy,
  formatEndpoint,
  isDnsNotFound,
  resolveDozePlan,
} from './plan.ts';
import {
  detectRemoteOs,
  dispatchRemoteSleep,
  probeSshReachable,
  resolveSshEndpoint,
} from './ssh.ts';
import type {
  DozeDeps,
  DozeOs,
  DozeProbeMethod,
  DozeReport,
  DozeTargetOptions,
  DozeWarning,
} from './types.ts';

async function waitUntilOffline(params: {
  plan: ResolvedDozePlan;
  probe: { method: DozeProbeMethod; host?: string; port?: number };
  deps: DozeDeps;
  probeTcp: NonNullable<NonNullable<DozeDeps['network']>['probeTcp']>;
  probeSshFn: NonNullable<NonNullable<DozeDeps['ssh']>['probeSshReachable']>;
  now: () => number;
  onProgress?: DozeTargetOptions['onProgress'];
  signal?: AbortSignal;
}): Promise<'asleep' | 'timeout'> {
  const { plan, probe, deps, probeTcp, probeSshFn, now, onProgress, signal } =
    params;
  const { locale } = plan;
  const waitStart = now();
  const initialSettleMs = Math.min(plan.delayMs + 500, plan.waitTimeoutMs);
  if (initialSettleMs > 0) {
    await sleepCancelable(deps.clock?.sleep, initialSettleMs, signal, locale);
  }

  const pollInterval =
    plan.pollIntervalMs ?? (probe.method === 'ssh' ? 2_500 : 1_000);
  const endpointLabel =
    probe.method === 'tcp' && probe.host !== undefined
      ? formatEndpoint(probe.host, probe.port ?? 22)
      : plan.ssh;

  const fullProbeTimeoutMs = probe.method === 'ssh' ? plan.sshTimeoutMs : 1_500;
  const minSshProbeMs = Math.min(fullProbeTimeoutMs, 2_000);
  let attempt = 0;
  while (now() - waitStart < plan.waitTimeoutMs) {
    throwIfAborted(signal, locale);
    attempt += 1;
    const remainingMs = plan.waitTimeoutMs - (now() - waitStart);
    if (remainingMs <= 0) break;
    // 尾轮剩余预算不足时, 严禁以截断后的短超时探针把超时误判为已离线 (asleep)
    if (probe.method === 'ssh' && remainingMs < minSshProbeMs) {
      return 'timeout';
    }
    const probeBudgetMs = Math.min(fullProbeTimeoutMs, remainingMs);
    const budgetTruncated = probeBudgetMs < fullProbeTimeoutMs;

    let stillReachable: boolean;
    if (probe.method === 'tcp' && probe.host !== undefined) {
      const res = await raceWithAbort(
        probeTcp(probe.host, probe.port ?? 22, probeBudgetMs, signal),
        signal,
        locale,
      );
      throwIfAborted(signal, locale);
      if (!res.reachable && budgetTruncated && res.reason === 'timeout') {
        return 'timeout';
      }
      stillReachable = res.reachable;
    } else {
      const probeStart = now();
      stillReachable = await raceWithAbort(
        probeSshFn({
          ssh: plan.ssh,
          timeoutMs: probeBudgetMs,
          ...(signal !== undefined ? { signal } : {}),
          ...(locale !== undefined ? { locale } : {}),
        }),
        signal,
        locale,
      );
      throwIfAborted(signal, locale);
      if (!stillReachable && budgetTruncated) {
        const probeElapsed = now() - probeStart;
        if (probeElapsed >= Math.floor(probeBudgetMs * 0.9)) {
          return 'timeout';
        }
      }
    }

    if (!stillReachable) return 'asleep';

    onProgress?.({
      phase: 'waiting',
      endpoint: endpointLabel,
      elapsedMs: Math.max(0, now() - waitStart),
      timeoutMs: plan.waitTimeoutMs,
      attempt,
    });

    const leftMs = plan.waitTimeoutMs - (now() - waitStart);
    if (leftMs <= 0) break;
    await sleepCancelable(
      deps.clock?.sleep,
      Math.min(pollInterval, leftMs),
      signal,
      locale,
    );
  }
  return 'timeout';
}

/** 远程休眠目标主机 (免配置优先, 支持 Windows / Linux / macOS 跨 OS 休眠与下线确认) */
export async function dozeTarget(
  options: DozeTargetOptions = {},
  deps: DozeDeps = {},
): Promise<DozeReport> {
  const { signal, locale } = options;
  throwIfAborted(signal, locale);

  const now = deps.clock?.now ?? (() => Date.now());
  const probeTcp = deps.network?.probeTcp ?? probeTcpPort;
  const resolveEndpointFn = deps.ssh?.resolveEndpoint ?? resolveSshEndpoint;
  const detectOsFn = deps.ssh?.detectOs ?? detectRemoteOs;
  const dispatchFn = deps.ssh?.dispatchSleep ?? dispatchRemoteSleep;
  const probeSshFn = deps.ssh?.probeSshReachable ?? probeSshReachable;

  const startMs = now();
  const plan = resolveDozePlan(options);

  if (plan.osPreference === 'macos' && plan.mode === 'hibernate') {
    throw new DozeError(
      'UNSUPPORTED_MODE',
      loc(
        locale,
        'macOS 不支持远程一次性深度休眠 (--hibernate), 请改用默认睡眠模式 (pmset sleepnow)',
        'macOS does not support one-shot remote hibernation (--hibernate); use standard sleep instead',
      ),
    );
  }

  const endpoint = await raceWithAbort(
    resolveEndpointFn({
      ssh: plan.ssh,
      timeoutMs: plan.sshTimeoutMs,
      ...(signal !== undefined ? { signal } : {}),
      ...(locale !== undefined ? { locale } : {}),
    }),
    signal,
    locale,
  );
  throwIfAborted(signal, locale);

  const warnings: DozeWarning[] = [];
  const probe = decideProbeStrategy(plan, endpoint, warnings);

  const makeReport = (
    status: DozeReport['status'],
    os: DozeOs | 'auto',
    extra: Partial<DozeReport> = {},
  ): DozeReport => ({
    target: plan.targetLabel,
    ssh: plan.ssh,
    os,
    mode: plan.mode,
    status,
    dispatched: false,
    delayMs: plan.delayMs,
    probeMethod: probe.method,
    ...(probe.host !== undefined ? { host: probe.host } : {}),
    ...(probe.port !== undefined ? { port: probe.port } : {}),
    warnings,
    elapsedMs: Math.max(0, now() - startMs),
    ...extra,
  });

  if (plan.dryRun) {
    return makeReport('dry-run', plan.osPreference, {
      plannedCommand: describePlannedCommand(
        plan.osPreference,
        plan.mode,
        plan.delayMs,
      ),
    });
  }

  if (probe.method === 'tcp' && probe.host !== undefined && !plan.force) {
    const port = probe.port ?? 22;
    options.onProgress?.({ phase: 'precheck', host: probe.host, port });
    const pre = await raceWithAbort(
      probeTcp(probe.host, port, 1_200, signal),
      signal,
      locale,
    );
    throwIfAborted(signal, locale);
    if (!pre.reachable) {
      const dnsTypo =
        isDnsNotFound(pre.reason) &&
        !probe.host.toLowerCase().endsWith('.local');
      if (!dnsTypo) {
        return makeReport('already-offline', plan.osPreference);
      }
    }
  }

  let resolvedOs: DozeOs;
  if (plan.osPreference === 'auto') {
    options.onProgress?.({ phase: 'detect-os', ssh: plan.ssh });
    resolvedOs = await raceWithAbort(
      detectOsFn({
        ssh: plan.ssh,
        timeoutMs: plan.sshTimeoutMs,
        ...(signal !== undefined ? { signal } : {}),
        ...(locale !== undefined ? { locale } : {}),
      }),
      signal,
      locale,
    );
    throwIfAborted(signal, locale);
  } else {
    resolvedOs = plan.osPreference;
  }

  if (resolvedOs === 'macos' && plan.mode === 'hibernate') {
    throw new DozeError(
      'UNSUPPORTED_MODE',
      loc(
        locale,
        'macOS 不支持远程一次性深度休眠 (--hibernate), 请改用默认睡眠模式 (pmset sleepnow)',
        'macOS does not support one-shot remote hibernation (--hibernate); use standard sleep instead',
      ),
    );
  }

  options.onProgress?.({
    phase: 'dispatch',
    ssh: plan.ssh,
    os: resolvedOs,
    mode: plan.mode,
  });
  const dispatchedRes = await raceWithAbort(
    dispatchFn({
      ssh: plan.ssh,
      os: resolvedOs,
      mode: plan.mode,
      delayMs: plan.delayMs,
      timeoutMs: plan.sshTimeoutMs,
      ...(signal !== undefined ? { signal } : {}),
      ...(locale !== undefined ? { locale } : {}),
    }),
    signal,
    locale,
  );
  throwIfAborted(signal, locale);

  const dispatchedBase: Partial<DozeReport> = {
    dispatched: true,
    ...(dispatchedRes.remoteCommand !== undefined
      ? { remoteCommand: dispatchedRes.remoteCommand }
      : {}),
  };

  if (!plan.wait || probe.method === 'none') {
    return makeReport('dispatched', resolvedOs, dispatchedBase);
  }

  const finalStatus = await waitUntilOffline({
    plan,
    probe,
    deps,
    probeTcp,
    probeSshFn,
    now,
    onProgress: options.onProgress,
    signal,
  });
  return makeReport(finalStatus, resolvedOs, dispatchedBase);
}
