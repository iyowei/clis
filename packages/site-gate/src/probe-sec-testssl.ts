/**
 * 可选 `testssl.sh --jsonfile` TLS 深度体检适配器 (`probe-sec-testssl.ts`, 缺失优雅 `SKIP`)。
 */
import { spawn } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

import { buildSafeSpawnInvocation } from './bridge-command.ts';
import { type SiteGateLocale, sanitizeLine, sgT } from './locale.ts';
import { resolveAbsoluteFromPath, waitWithTimeout } from './runtime.ts';
import { buildSanitizedChildEnv } from './security.ts';
import type { ProbeFinding } from './types.ts';

export interface TestsslSummary {
  readonly status: 'PASS' | 'WARN' | 'FAIL' | 'SKIP';
  readonly binPath?: string;
  readonly tls12?: boolean;
  readonly tls13?: boolean;
  readonly earlyData?: string;
  readonly certDaysRemaining?: number | null;
  readonly vulnerableItems?: readonly string[];
  readonly reason?: string;
}

/** 将外部 `testssl.sh` 审计摘要转换为统一 `ProbeFinding` 条目 */
export function appendTestsslFindings(
  testssl: TestsslSummary,
  locale: SiteGateLocale,
  findings: ProbeFinding[],
): void {
  if (testssl.status === 'FAIL') {
    findings.push({
      id: 'sec:testssl',
      probe: 'sec',
      status: 'FAIL',
      title: sgT(
        locale,
        `testssl.sh 检出高危 TLS 问题 (${testssl.vulnerableItems?.length ?? 0} 项, 证书剩余 ${String(testssl.certDaysRemaining ?? '?')} 天)`,
        `testssl.sh detected high-severity TLS issues (${testssl.vulnerableItems?.length ?? 0} items, cert days=${String(testssl.certDaysRemaining ?? '?')})`,
      ),
      detail: testssl.vulnerableItems?.slice(0, 5).join('; '),
    });
  } else if (testssl.status === 'WARN') {
    findings.push({
      id: 'sec:testssl-cert-expiry',
      probe: 'sec',
      status: 'WARN',
      title: sgT(
        locale,
        `TLS 证书即将过期 (剩余 ${String(testssl.certDaysRemaining)} 天)`,
        `TLS certificate expiring soon (${String(testssl.certDaysRemaining)} days remaining)`,
      ),
      value: testssl.certDaysRemaining,
    });
  } else if (testssl.status === 'PASS') {
    findings.push({
      id: 'sec:testssl',
      probe: 'sec',
      status: 'PASS',
      title: sgT(
        locale,
        `testssl.sh TLS 体检通过 (TLS1.2=${String(testssl.tls12)}, TLS1.3=${String(testssl.tls13)}, 证书剩余 ${String(testssl.certDaysRemaining ?? '?')} 天)`,
        `testssl.sh TLS audit passed (TLS1.2=${String(testssl.tls12)}, TLS1.3=${String(testssl.tls13)}, cert days=${String(testssl.certDaysRemaining ?? '?')})`,
      ),
    });
  }
}

function classifyTestsslStatus(
  vulnerableCount: number,
  certDays: number | null,
): 'PASS' | 'WARN' | 'FAIL' {
  if (vulnerableCount > 0 || (certDays !== null && certDays < 7)) return 'FAIL';
  if (certDays !== null && certDays < 30) return 'WARN';
  return 'PASS';
}

/** 若本机绝对 PATH 存在 `testssl.sh`, 则对 HTTPS 目标运行深度 TLS 审计, 否则优雅 SKIP */
export async function runOptionalTestssl(options: {
  readonly targetUrl: string;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly resolveAdapterBin?: (names: readonly string[]) => string | null;
}): Promise<TestsslSummary> {
  const parsed = new URL(options.targetUrl);
  if (parsed.protocol !== 'https:') {
    return {
      status: 'SKIP',
      reason: sgT(
        options.locale,
        '非 HTTPS 目标, 跳过 testssl.sh TLS 体检',
        'Non-HTTPS target; skipping testssl.sh TLS check',
      ),
    };
  }
  const resolver =
    options.resolveAdapterBin ??
    ((names: readonly string[]) => resolveAbsoluteFromPath(names));
  const binPath = resolver(['testssl.sh', 'testssl']);
  if (binPath === null) {
    return {
      status: 'SKIP',
      reason: sgT(
        options.locale,
        '未安装 testssl.sh, 跳过深度 TLS 体检 (可经 brew install testssl 安装)',
        'testssl.sh not installed; skipping deep TLS audit (install via brew install testssl)',
      ),
    };
  }

  const tmpDir = await mkdtemp(join(tmpdir(), 'site-gate-testssl-'));
  const jsonOut = join(tmpDir, 'result.json');
  try {
    const inv = buildSafeSpawnInvocation(
      binPath,
      ['--jsonfile', jsonOut, '--quiet', '--fast', options.targetUrl],
      { locale: options.locale },
    );
    const child = spawn(inv.command, [...inv.args], {
      env: buildSanitizedChildEnv(),
      stdio: ['ignore', 'ignore', 'pipe'],
      windowsHide: true,
      ...(inv.windowsVerbatimArguments === true
        ? { windowsVerbatimArguments: true }
        : {}),
    });
    let stderrBuf = '';
    child.stderr?.setEncoding('utf8');
    child.stderr?.on('data', (chunk: string) => {
      if (stderrBuf.length < 4096) stderrBuf += chunk;
    });
    let exited = false;
    const exitPromise = new Promise<void>((res) => {
      child.once('close', () => {
        exited = true;
        res();
      });
      child.once('error', () => {
        exited = true;
        res();
      });
    });
    const onAbort = (): void => {
      try {
        child.kill('SIGTERM');
      } catch {
        // ignore
      }
    };
    options.signal?.addEventListener('abort', onAbort, { once: true });
    try {
      const finished = await waitWithTimeout(
        exitPromise,
        Math.min(options.timeoutMs, 45_000),
      );
      if (!finished && !exited) {
        try {
          child.kill('SIGKILL');
        } catch {
          // ignore
        }
        return {
          status: 'SKIP',
          binPath,
          reason: sgT(
            options.locale,
            'testssl.sh 执行超时已跳过',
            'testssl.sh timed out; skipped',
          ),
        };
      }
    } finally {
      options.signal?.removeEventListener('abort', onAbort);
    }

    if (!existsSync(jsonOut)) {
      const errDetail = sanitizeLine(stderrBuf).slice(0, 160);
      return {
        status: 'SKIP',
        binPath,
        reason: sgT(
          options.locale,
          `testssl.sh 未生成 JSON 报告${errDetail !== '' ? `: ${errDetail}` : ''}`,
          `testssl.sh produced no JSON output${errDetail !== '' ? `: ${errDetail}` : ''}`,
        ),
      };
    }

    const rawParsed = JSON.parse(readFileSync(jsonOut, 'utf8')) as
      | Array<{ id?: string; severity?: string; finding?: string }>
      | {
          scanResult?: Array<{
            id?: string;
            severity?: string;
            finding?: string;
          }>;
        };
    let rawItems: Array<{ id?: string; severity?: string; finding?: string }> =
      [];
    if (Array.isArray(rawParsed)) {
      rawItems = rawParsed;
    } else if (Array.isArray(rawParsed?.scanResult)) {
      rawItems = rawParsed.scanResult;
    }
    let tls12: boolean | undefined;
    let tls13: boolean | undefined;
    let earlyData: string | undefined;
    let certDaysRemaining: number | null = null;
    const vulnerableItems: string[] = [];

    for (const item of Array.isArray(rawItems) ? rawItems : []) {
      const id = String(item.id ?? '');
      const sev = String(item.severity ?? '').toUpperCase();
      const finding = sanitizeLine(String(item.finding ?? ''));
      if (id === 'TLS1_2') {
        tls12 = /offered/i.test(finding) && !/not offered/i.test(finding);
      } else if (id === 'TLS1_3') {
        tls13 = /offered/i.test(finding) && !/not offered/i.test(finding);
      } else if (/early_data|0-rtt/i.test(id)) {
        earlyData = finding;
      } else if (id === 'cert_notAfter' || id === 'cert_expirationStatus') {
        const daysMatch = /(\d+)\s*days/i.exec(finding);
        if (daysMatch !== null) certDaysRemaining = Number(daysMatch[1]);
      }
      if (sev === 'CRITICAL' || sev === 'HIGH') {
        vulnerableItems.push(`${id}: ${finding}`);
      }
    }

    return {
      status: classifyTestsslStatus(vulnerableItems.length, certDaysRemaining),
      binPath,
      tls12,
      tls13,
      earlyData,
      certDaysRemaining,
      vulnerableItems,
    };
  } catch (error) {
    return {
      status: 'SKIP',
      binPath,
      reason: sanitizeLine(
        error instanceof Error ? error.message : String(error),
      ),
    };
  } finally {
    await rm(tmpDir, { recursive: true, force: true }).catch(() => {});
  }
}
