/**
 * 原生 Chrome CDP HTTP/2 vs HTTP/3 (QUIC) 对比与路径 MTU 黑洞探针 (`probe-h2h3.ts`)。
 * 零 Puppeteer 依赖: 直接通过原生 `CdpClient` 对比:
 * - Run A (H2): `--disable-quic`
 * - Run B (H3): `--enable-quic --quic-version=h3 --origin-to-force-quic-on=<host>:<port>`
 * 捕获“小包能通但大流 H3 卡死/失败”的经典路径 MTU 黑洞; 非 HTTPS 或无 Chrome 时优雅 `SKIP`。
 */
import { CdpClient, waitForCdpPageWsUrl } from './cdp.ts';
import { launchChrome } from './chrome.ts';
import { SiteGateError, isSiteGateError } from './errors.ts';
import { type SiteGateLocale, sanitizeLine, sgT } from './locale.ts';
import { sleepMs } from './runtime.ts';
import type { ChromeSession } from './types.ts';

export interface ProtocolRunStats {
  readonly mode: 'h2' | 'h3';
  readonly completed: boolean;
  readonly durationMs: number;
  readonly totalRequests: number;
  readonly finishedCount: number;
  readonly failedCount: number;
  readonly stalledCount: number;
  readonly totalEncodedBytes: number;
  readonly protocols: readonly string[];
  readonly mainProtocol: string | null;
  readonly failedSamples: readonly string[];
}

export interface H2H3ComparisonResult {
  readonly status: 'PASS' | 'WARN' | 'FAIL' | 'SKIP';
  readonly reason?: string;
  readonly h2?: ProtocolRunStats;
  readonly h3?: ProtocolRunStats;
  readonly h3Negotiated?: boolean;
  readonly mtuBlackholeSuspected?: boolean;
}

function matchesAnyOrigin(
  rawUrl: string,
  allowedOrigins: ReadonlySet<string>,
): boolean {
  try {
    return allowedOrigins.has(new URL(rawUrl).origin);
  } catch {
    return false;
  }
}

async function runSingleProtocolCapture(options: {
  readonly targetUrl: string;
  readonly mode: 'h2' | 'h3';
  readonly chromePath: string;
  readonly extraFlags: readonly string[];
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly launchChromeFn?: (opts: {
    chromePath: string;
    coldGpu: boolean;
    timeoutMs: number;
    locale: SiteGateLocale;
    extraFlags?: readonly string[];
    signal?: AbortSignal;
  }) => Promise<ChromeSession>;
}): Promise<ProtocolRunStats> {
  const launcher = options.launchChromeFn ?? launchChrome;
  const targetOrigin = new URL(options.targetUrl).origin;
  const startedAt = performance.now();
  const session = await launcher({
    chromePath: options.chromePath,
    coldGpu: false,
    timeoutMs: Math.min(options.timeoutMs, 15_000),
    locale: options.locale,
    extraFlags: options.extraFlags,
    signal: options.signal,
  });

  let cdp: CdpClient | null = null;
  try {
    const wsUrl = await waitForCdpPageWsUrl({
      debugPort: session.port,
      timeoutMs: Math.min(options.timeoutMs, 10_000),
      locale: options.locale,
      signal: options.signal,
    });
    cdp = await CdpClient.connect(
      wsUrl,
      Math.min(options.timeoutMs, 10_000),
      options.signal,
    );
    await cdp.send('Page.enable');
    await cdp.send('Network.enable');
    await cdp.send('Network.setCacheDisabled', { cacheDisabled: true });

    let completed = false;
    const allowedOrigins = new Set<string>([targetOrigin]);
    const navStarted = performance.now();
    await cdp.send('Page.navigate', { url: options.targetUrl });

    const deadline = Date.now() + options.timeoutMs;
    while (Date.now() < deadline) {
      if (options.signal?.aborted === true) break;
      const navState = await cdp
        .evalValue<{ ready: boolean; href: string }>(
          "({ ready: document.readyState === 'complete', href: window.location.href })",
          2000,
        )
        .catch(() => ({ ready: false, href: 'about:blank' }));
      if (
        typeof navState?.href === 'string' &&
        (navState.href.startsWith('http://') ||
          navState.href.startsWith('https://'))
      ) {
        try {
          allowedOrigins.add(new URL(navState.href).origin);
        } catch {
          // ignore
        }
      }
      if (
        navState?.ready === true &&
        navState.href !== 'about:blank' &&
        cdp.networkRecords.size > 0
      ) {
        // 等待短窗口让预加载/关键同源请求完成
        await sleepMs(250, options.signal).catch(() => {});
        const pendingSameOrigin = [...cdp.networkRecords.values()].filter(
          (r) =>
            matchesAnyOrigin(r.url, allowedOrigins) && !r.finished && !r.failed,
        );
        if (pendingSameOrigin.length === 0) {
          completed = true;
          break;
        }
      }
      const step = Math.min(100, Math.max(0, deadline - Date.now()));
      if (step > 0) await sleepMs(step, options.signal).catch(() => {});
    }

    const durationMs = Math.max(0, Math.round(performance.now() - navStarted));
    const sameOriginRecords = [...cdp.networkRecords.values()].filter((r) =>
      matchesAnyOrigin(r.url, allowedOrigins),
    );
    const protocols = new Set<string>();
    let finishedCount = 0;
    let failedCount = 0;
    let stalledCount = 0;
    let totalEncodedBytes = 0;
    let mainProtocol: string | null = null;
    const failedSamples: string[] = [];

    for (const rec of sameOriginRecords) {
      if (rec.protocol !== undefined && rec.protocol !== '') {
        protocols.add(rec.protocol.toLowerCase());
        if (mainProtocol === null) mainProtocol = rec.protocol.toLowerCase();
      }
      totalEncodedBytes += rec.encodedDataLength;
      if (rec.failed || (rec.status !== undefined && rec.status >= 400)) {
        failedCount += 1;
        if (failedSamples.length < 5) {
          failedSamples.push(
            sanitizeLine(
              `${rec.url} (${rec.errorText ?? `HTTP ${String(rec.status)}`})`,
            ),
          );
        }
      } else if (rec.finished) {
        finishedCount += 1;
      } else {
        stalledCount += 1;
        if (failedSamples.length < 5) {
          failedSamples.push(sanitizeLine(`${rec.url} (stalled/in-flight)`));
        }
      }
    }

    return {
      mode: options.mode,
      completed:
        completed &&
        sameOriginRecords.length > 0 &&
        failedCount === 0 &&
        stalledCount === 0,
      durationMs:
        durationMs > 0 ? durationMs : Math.round(performance.now() - startedAt),
      totalRequests: sameOriginRecords.length,
      finishedCount,
      failedCount,
      stalledCount,
      totalEncodedBytes,
      protocols: [...protocols].sort(),
      mainProtocol,
      failedSamples,
    };
  } finally {
    cdp?.close();
    await session.cleanup();
  }
}

/** 对比目标 HTTPS 站点的 HTTP/2 与 HTTP/3 (QUIC) 全资产加载表现并检测路径 MTU 黑洞 */
export async function runH2H3MtuProbe(options: {
  readonly targetUrl: string;
  readonly chromePath: string | null;
  readonly timeoutMs?: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly launchChromeFn?: (opts: {
    chromePath: string;
    coldGpu: boolean;
    timeoutMs: number;
    locale: SiteGateLocale;
    extraFlags?: readonly string[];
    signal?: AbortSignal;
  }) => Promise<ChromeSession>;
}): Promise<H2H3ComparisonResult> {
  const { targetUrl, chromePath, locale, signal } = options;
  let parsed: URL;
  try {
    parsed = new URL(targetUrl);
  } catch {
    return {
      status: 'SKIP',
      reason: sgT(
        locale,
        '目标 URL 无效, 跳过 H2/H3 探针',
        'Invalid URL; skipping H2/H3 probe',
      ),
    };
  }
  if (parsed.protocol !== 'https:') {
    return {
      status: 'SKIP',
      reason: sgT(
        locale,
        '目标为纯 HTTP 地址 (QUIC/H3 仅适用于 HTTPS), 跳过 H2/H3 对比',
        'Target is plain HTTP (QUIC/H3 requires HTTPS); skipping H2/H3 probe',
      ),
    };
  }
  if (chromePath === null || chromePath === '') {
    return {
      status: 'SKIP',
      reason: sgT(
        locale,
        '未检测到本机 Chrome, 跳过 CDP H2/H3 对比探针',
        'Chrome not detected; skipping CDP H2/H3 comparison probe',
      ),
    };
  }

  const hostPort = `${parsed.hostname}:${parsed.port !== '' ? parsed.port : '443'}`;
  const perRunTimeout = Math.min(options.timeoutMs ?? 15_000, 20_000);

  try {
    const h2 = await runSingleProtocolCapture({
      targetUrl,
      mode: 'h2',
      chromePath,
      extraFlags: ['--disable-quic'],
      timeoutMs: perRunTimeout,
      locale,
      signal,
      launchChromeFn: options.launchChromeFn,
    });
    if (signal?.aborted === true) {
      throw new SiteGateError(
        'CANCELLED',
        sgT(locale, 'H2/H3 探针已取消', 'H2/H3 probe cancelled'),
      );
    }
    const h3 = await runSingleProtocolCapture({
      targetUrl,
      mode: 'h3',
      chromePath,
      extraFlags: ['--enable-quic', `--origin-to-force-quic-on=${hostPort}`],
      timeoutMs: perRunTimeout,
      locale,
      signal,
      launchChromeFn: options.launchChromeFn,
    });

    const h3Negotiated = h3.protocols.some((p) => p.startsWith('h3'));
    const h3HasQuicFailure =
      h3.totalRequests === 0 ||
      h3.failedCount > 0 ||
      h3.stalledCount > 0 ||
      !h3.completed;
    const h2Healthy =
      h2.totalRequests > 0 &&
      h2.completed &&
      h2.failedCount === 0 &&
      h2.stalledCount === 0;
    const mtuBlackholeSuspected = h2Healthy && h3HasQuicFailure;

    if (mtuBlackholeSuspected) {
      return {
        status: 'FAIL',
        h2,
        h3,
        h3Negotiated,
        mtuBlackholeSuspected: true,
        reason: sgT(
          locale,
          `疑似 QUIC 路径 MTU 黑洞: H2 完整加载 (${h2.finishedCount}/${h2.totalRequests}, ${h2.durationMs}ms), 但 H3 出现失败/挂起 (${h3.failedCount} 失败, ${h3.stalledCount} 挂起)`,
          `Suspected QUIC Path MTU blackhole: H2 succeeded (${h2.finishedCount}/${h2.totalRequests}, ${h2.durationMs}ms) while H3 failed/stalled (${h3.failedCount} failed, ${h3.stalledCount} stalled)`,
        ),
      };
    }

    if (h3HasQuicFailure) {
      return {
        status: 'FAIL',
        h2,
        h3,
        h3Negotiated,
        mtuBlackholeSuspected: false,
        reason: sgT(
          locale,
          `H2 与 H3 加载均存在异常: H2 (${h2.failedCount} 失败, ${h2.stalledCount} 挂起), H3 (${h3.failedCount} 失败, ${h3.stalledCount} 挂起)`,
          `Both H2 and H3 reported load errors: H2 (${h2.failedCount} failed, ${h2.stalledCount} stalled), H3 (${h3.failedCount} failed, ${h3.stalledCount} stalled)`,
        ),
      };
    }

    if (!h2Healthy) {
      return {
        status: 'WARN',
        h2,
        h3,
        h3Negotiated,
        mtuBlackholeSuspected: false,
        reason: sgT(
          locale,
          `H3 加载成功 (${h3.finishedCount}/${h3.totalRequests}), 但 H2 对照组异常 (${h2.failedCount} 失败, ${h2.stalledCount} 挂起)`,
          `H3 succeeded (${h3.finishedCount}/${h3.totalRequests}), while H2 baseline had errors (${h2.failedCount} failed, ${h2.stalledCount} stalled)`,
        ),
      };
    }

    if (!h3Negotiated) {
      return {
        status: 'WARN',
        h2,
        h3,
        h3Negotiated: false,
        mtuBlackholeSuspected: false,
        reason: sgT(
          locale,
          `H3/QUIC 未协商生效 (实际协议: ${h3.protocols.join(', ') || 'unknown'}; H2 ${h2.durationMs}ms vs H3 ${h3.durationMs}ms)`,
          `H3/QUIC was not negotiated (observed: ${h3.protocols.join(', ') || 'unknown'}; H2 ${h2.durationMs}ms vs H3 ${h3.durationMs}ms)`,
        ),
      };
    }

    return {
      status: 'PASS',
      h2,
      h3,
      h3Negotiated: true,
      mtuBlackholeSuspected: false,
      reason: sgT(
        locale,
        `H2 (${h2.durationMs}ms) 与 H3 (${h3.durationMs}ms, ${h3.protocols.join(',')}) 全部 ${h3.finishedCount} 个资产完整加载, 无 MTU 黑洞`,
        `H2 (${h2.durationMs}ms) and H3 (${h3.durationMs}ms, ${h3.protocols.join(',')}) loaded all ${h3.finishedCount} assets with no MTU blackhole`,
      ),
    };
  } catch (error) {
    if (isSiteGateError(error) && error.code === 'CANCELLED') {
      throw error;
    }
    return {
      status: 'SKIP',
      reason: sgT(
        locale,
        `H2/H3 探针执行受限已跳过: ${sanitizeLine(error instanceof Error ? error.message : String(error))}`,
        `H2/H3 probe skipped due to runtime limitation: ${sanitizeLine(error instanceof Error ? error.message : String(error))}`,
      ),
    };
  }
}
