/**
 * `@iyowei/doze` 内部目标计划解析与探测策略决策 (严禁由 package root 公开暴露)。
 */
import {
  DEFAULT_DELAY_MS,
  DEFAULT_SSH_TIMEOUT_MS,
  DEFAULT_WAIT_TIMEOUT_MS,
  resolveDozeConfigPath,
  resolveTargetFromConfig,
  tryLoadDozeConfig,
} from './config.ts';
import { DozeError } from './errors.ts';
import { type DozeLocale, loc } from './locale.ts';
import type {
  DozeMode,
  DozeOsPreference,
  DozeProbeMethod,
  DozeTargetConfig,
  DozeTargetOptions,
  DozeWarning,
  SshEndpointInfo,
} from './types.ts';
import {
  validateDelayMs,
  validateOsPreference,
  validatePort,
  validateSafeHost,
  validateSafeSshTarget,
} from './validate.ts';

export interface ResolvedDozePlan {
  targetLabel: string;
  ssh: string;
  osPreference: DozeOsPreference;
  mode: DozeMode;
  explicitHost?: string;
  explicitPort?: number;
  delayMs: number;
  wait: boolean;
  waitTimeoutMs: number;
  sshTimeoutMs: number;
  pollIntervalMs?: number;
  dryRun: boolean;
  force: boolean;
  locale?: DozeLocale;
}

export function formatEndpoint(host: string, port: number): string {
  const safeHost =
    host.includes(':') && !host.startsWith('[') ? `[${host}]` : host;
  return `${safeHost}:${String(port)}`;
}

export function isDnsNotFound(reason: string | undefined): boolean {
  return reason === 'ENOTFOUND' || reason === 'EAI_NONAME';
}

export function clampPositiveMs(
  raw: number | undefined,
  fallback: number,
  range: readonly [number, number],
  field: string,
  locale?: DozeLocale,
): number {
  if (raw === undefined) return fallback;
  const [minMs, maxMs] = range;
  if (typeof raw !== 'number' || !Number.isFinite(raw)) {
    throw new DozeError(
      'INVALID_DELAY',
      loc(
        locale,
        `无效的 ${field}: ${String(raw)} (期望 ${String(minMs)}-${String(maxMs)} ms)`,
        `Invalid ${field}: ${String(raw)} (expected ${String(minMs)}-${String(maxMs)} ms)`,
      ),
    );
  }
  const rounded = Math.round(raw);
  if (rounded < minMs || rounded > maxMs) {
    throw new DozeError(
      'INVALID_DELAY',
      loc(
        locale,
        `${field} 超出允许范围 (${String(minMs)}-${String(maxMs)} ms)`,
        `${field} is out of range (${String(minMs)}-${String(maxMs)} ms)`,
      ),
    );
  }
  return rounded;
}

function lookupTargetPlan(options: DozeTargetOptions): {
  label: string;
  ssh: string;
  entry?: DozeTargetConfig;
} {
  const { locale } = options;
  const configPath = resolveDozeConfigPath(options);
  const maybeConfig = tryLoadDozeConfig(configPath, locale);

  if (options.target !== undefined) {
    const rawTarget = options.target.trim();
    if (
      maybeConfig.exists &&
      Object.hasOwn(maybeConfig.loaded.config.targets, rawTarget)
    ) {
      const hit = maybeConfig.loaded.config.targets[rawTarget]!;
      return { label: rawTarget, ssh: hit.ssh, entry: hit };
    }
    const safeSsh = validateSafeSshTarget(rawTarget, locale);
    return { label: safeSsh, ssh: safeSsh };
  }

  if (!maybeConfig.exists) {
    throw new DozeError(
      'CONFIG_ABSENT',
      loc(
        locale,
        `未指定目标主机且未找到配置文件 (${configPath}); 请直接传 SSH 目标 (如 doze win) 或运行 doze init 设置默认主机`,
        `No target specified and no config file found (${configPath}); pass an SSH target (e.g. 'doze win') or run 'doze init'`,
      ),
    );
  }
  const hit = resolveTargetFromConfig(
    maybeConfig.loaded.config,
    undefined,
    locale,
  );
  return { label: hit.name, ssh: hit.target.ssh, entry: hit.target };
}

/** 合并显式参数与可选配置条目并校验全部边界 */
export function resolveDozePlan(options: DozeTargetOptions): ResolvedDozePlan {
  const { locale } = options;
  const { label, ssh, entry } = lookupTargetPlan(options);

  const osPreference =
    options.os !== undefined
      ? validateOsPreference(options.os, locale)
      : (entry?.os ?? 'auto');
  const hibernate = options.hibernate ?? entry?.hibernate ?? false;
  const mode: DozeMode = hibernate ? 'hibernate' : 'sleep';
  const explicitHost =
    options.host !== undefined
      ? validateSafeHost(options.host, locale)
      : entry?.host;
  const explicitPort =
    options.port !== undefined
      ? validatePort(options.port, 22, locale)
      : entry?.port;
  const delayMs =
    options.delayMs !== undefined
      ? validateDelayMs(options.delayMs, locale)
      : (entry?.delayMs ?? DEFAULT_DELAY_MS);
  const waitTimeoutMs = clampPositiveMs(
    options.waitTimeoutMs ?? entry?.waitTimeoutMs,
    DEFAULT_WAIT_TIMEOUT_MS,
    [1_000, 300_000],
    'waitTimeoutMs',
    locale,
  );
  const sshTimeoutMs = clampPositiveMs(
    options.sshTimeoutMs ?? entry?.sshTimeoutMs,
    DEFAULT_SSH_TIMEOUT_MS,
    [2_000, 60_000],
    'sshTimeoutMs',
    locale,
  );
  const pollIntervalMs =
    options.pollIntervalMs !== undefined
      ? clampPositiveMs(
          options.pollIntervalMs,
          1_000,
          [100, 60_000],
          'pollIntervalMs',
          locale,
        )
      : undefined;

  return {
    targetLabel: label,
    ssh,
    osPreference,
    mode,
    ...(explicitHost !== undefined ? { explicitHost } : {}),
    ...(explicitPort !== undefined ? { explicitPort } : {}),
    delayMs,
    wait: options.wait ?? true,
    waitTimeoutMs,
    sshTimeoutMs,
    ...(pollIntervalMs !== undefined ? { pollIntervalMs } : {}),
    dryRun: options.dryRun === true,
    force: options.force === true,
    ...(locale !== undefined ? { locale } : {}),
  };
}

/** 依据显式探测参数与 `ssh -G` 端点结果确定下线确认方式 (`tcp` / `ssh` / `none`) */
export function decideProbeStrategy(
  plan: ResolvedDozePlan,
  endpoint: SshEndpointInfo | null,
  warnings: DozeWarning[],
): { method: DozeProbeMethod; host?: string; port?: number } {
  const { locale } = plan;
  if (plan.explicitHost !== undefined) {
    return {
      method: 'tcp',
      host: plan.explicitHost,
      port: plan.explicitPort ?? endpoint?.port ?? 22,
    };
  }
  const hasProxy =
    endpoint?.proxyJump !== undefined || endpoint?.proxyCommand !== undefined;
  if (hasProxy) {
    if (plan.wait) {
      warnings.push({
        code: 'PROXY_JUMP_SSH_PROBE',
        message: loc(
          locale,
          '检测到 SSH 代理跳转 (ProxyJump/ProxyCommand), 已自动跳过直连 TCP 预检并改用 SSH 探测下线状态',
          'SSH ProxyJump/ProxyCommand detected; skipped direct TCP precheck and switched offline verification to SSH probing',
        ),
      });
    }
    return {
      method: 'ssh',
      ...(endpoint?.hostname !== undefined ? { host: endpoint.hostname } : {}),
      port: plan.explicitPort ?? endpoint?.port ?? 22,
    };
  }
  if (endpoint?.hostname !== undefined) {
    return {
      method: 'tcp',
      host: endpoint.hostname,
      port: plan.explicitPort ?? endpoint.port,
    };
  }
  if (plan.wait) {
    warnings.push({
      code: 'PROBE_HOST_UNRESOLVED',
      message: loc(
        locale,
        '未能从 ssh -G 解析目标探测地址, 下发后将跳过下线确认轮询 (可显式传 --host)',
        'Could not resolve probe hostname via ssh -G; skipping offline wait polling (pass --host explicitly)',
      ),
    });
  }
  return { method: 'none' };
}
