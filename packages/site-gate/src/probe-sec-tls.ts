/**
 * 内置零外依原生 `node:tls` 并发握手体检引擎 (`probe-sec-tls.ts`)。
 * 全程经 `resolveAndPinHost` 钉选已校验 IP 并透传 SNI, 并发探测主握手 + TLS 1.3/1.2/1.1/1.0 协议矩阵。
 */
import { isIP } from 'node:net';
import { connect as tlsConnect } from 'node:tls';

import { SiteGateError, isSiteGateError } from './errors.ts';
import { type SiteGateLocale, sanitizeLine, sgT } from './locale.ts';
import {
  appendBuiltinTlsFindings,
  classifyTlsProbeError,
  evaluateTlsAuditResult,
  isWeakTlsCipher,
  isWeakTlsKey,
  summarizePeerCert,
} from './probe-sec-tls-eval.ts';
import { type ResolvedHostPin, resolveAndPinHost } from './security.ts';
import type {
  BuiltinTlsAuditResult,
  TlsCertSummary,
  TlsProtocolProbeState,
} from './types.ts';

export {
  type BuiltinTlsAuditResult,
  type TlsCertSummary,
  type TlsProtocolProbeState,
  appendBuiltinTlsFindings,
  classifyTlsProbeError,
  evaluateTlsAuditResult,
  isWeakTlsCipher,
  isWeakTlsKey,
};

interface SingleHandshakeResult {
  readonly ok: boolean;
  readonly protocol?: string | null;
  readonly cipher?: string | null;
  readonly alpn?: string | null;
  readonly cert?: TlsCertSummary;
  readonly errorKind?: 'rejected' | 'client-unsupported' | 'error';
  readonly errorMessage?: string;
}

async function runSingleTlsHandshake(options: {
  readonly pin: ResolvedHostPin;
  readonly port: number;
  readonly servername?: string;
  readonly version?: 'TLSv1.3' | 'TLSv1.2' | 'TLSv1.1' | 'TLSv1';
  readonly ciphers?: string;
  readonly ca?: string | Buffer;
  readonly collectCert: boolean;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
}): Promise<SingleHandshakeResult> {
  if (options.signal?.aborted === true) {
    throw new SiteGateError(
      'CANCELLED',
      sgT(options.locale, 'TLS 体检已取消', 'TLS audit cancelled'),
    );
  }
  return await new Promise<SingleHandshakeResult>((resolvePromise, reject) => {
    let settled = false;
    let socket: ReturnType<typeof tlsConnect> | null = null;

    const finish = (fn: () => void): void => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      options.signal?.removeEventListener('abort', onAbort);
      try {
        socket?.destroy();
      } catch {
        // 忽略重复销毁
      }
      fn();
    };

    const onAbort = (): void => {
      finish(() =>
        reject(
          new SiteGateError(
            'CANCELLED',
            sgT(options.locale, 'TLS 体检已取消', 'TLS audit cancelled'),
          ),
        ),
      );
    };
    options.signal?.addEventListener('abort', onAbort, { once: true });

    const timer = setTimeout(() => {
      finish(() =>
        resolvePromise({
          ok: false,
          errorKind: 'error',
          errorMessage: `TLS handshake timed out after ${options.timeoutMs}ms`,
        }),
      );
    }, options.timeoutMs);

    try {
      socket = tlsConnect(
        {
          host: options.pin.address,
          port: options.port,
          ...(options.servername !== undefined
            ? { servername: options.servername }
            : {}),
          ...(options.version !== undefined
            ? { minVersion: options.version, maxVersion: options.version }
            : {}),
          ...(options.ciphers !== undefined
            ? { ciphers: options.ciphers }
            : {}),
          ...(options.ca !== undefined ? { ca: options.ca } : {}),
          rejectUnauthorized: false,
          ...(options.collectCert ? { ALPNProtocols: ['h2', 'http/1.1'] } : {}),
        },
        () => {
          const sock = socket!;
          const protocol = sock.getProtocol() ?? null;
          const cipherInfo = sock.getCipher();
          const cipher = cipherInfo?.standardName ?? cipherInfo?.name ?? null;
          const alpn =
            typeof sock.alpnProtocol === 'string' && sock.alpnProtocol !== ''
              ? sock.alpnProtocol
              : null;
          const authErr =
            sock.authorizationError !== null &&
            sock.authorizationError !== undefined
              ? String(sock.authorizationError)
              : null;
          const cert = options.collectCert
            ? summarizePeerCert(
                sock.getPeerCertificate(true),
                sock.authorized,
                authErr,
                Date.now(),
              )
            : undefined;
          finish(() =>
            resolvePromise({ ok: true, protocol, cipher, alpn, cert }),
          );
        },
      );
      socket.once('error', (err) => {
        const msg = err instanceof Error ? err.message : String(err);
        finish(() =>
          resolvePromise({
            ok: false,
            errorKind: classifyTlsProbeError(err),
            errorMessage: sanitizeLine(msg),
          }),
        );
      });
    } catch (err) {
      const msg = err instanceof Error ? err.message : String(err);
      finish(() =>
        resolvePromise({
          ok: false,
          errorKind: classifyTlsProbeError(err),
          errorMessage: sanitizeLine(msg),
        }),
      );
    }
  });
}

async function probeSpecificTlsVersion(options: {
  readonly pin: ResolvedHostPin;
  readonly port: number;
  readonly servername?: string;
  readonly version: 'TLSv1.3' | 'TLSv1.2' | 'TLSv1.1' | 'TLSv1';
  readonly ca?: string | Buffer;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
}): Promise<TlsProtocolProbeState> {
  const first = await runSingleTlsHandshake({
    ...options,
    collectCert: false,
  });
  if (first.ok) return 'offered';
  if (
    first.errorKind === 'client-unsupported' &&
    (options.version === 'TLSv1.1' || options.version === 'TLSv1')
  ) {
    const retry = await runSingleTlsHandshake({
      ...options,
      ciphers: 'DEFAULT@SECLEVEL=0',
      collectCert: false,
    });
    if (retry.ok) return 'offered';
    if (retry.errorMessage?.includes('INVALID_COMMAND') === true) {
      return 'client-unsupported';
    }
    return retry.errorKind ?? 'error';
  }
  return first.errorKind ?? 'error';
}

/** 执行内置零外依原生 `node:tls` 深度 TLS 体检 (SSRF IP 钉选 + 协议矩阵 + 证书链与有效期) */
export async function runBuiltinTlsAudit(options: {
  readonly targetUrl: string;
  readonly allowLoopback: boolean;
  readonly minCertDays?: number;
  readonly ca?: string | Buffer;
  readonly timeoutMs: number;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly lookupFn?: (
    hostname: string,
  ) => Promise<
    ReadonlyArray<{ readonly address: string; readonly family: number }>
  >;
}): Promise<BuiltinTlsAuditResult> {
  const startedAt = performance.now();
  const parsed = new URL(options.targetUrl);
  const cleanHost = parsed.hostname.replace(/^\[|\]$/g, '');
  const port = parsed.port !== '' ? Number(parsed.port) : 443;

  if (parsed.protocol !== 'https:') {
    return {
      status: 'SKIP',
      engine: 'node:tls',
      host: cleanHost,
      port: parsed.port !== '' ? Number(parsed.port) : 80,
      tls13: 'error',
      tls12: 'error',
      tls11: 'error',
      tls10: 'error',
      vulnerableItems: [],
      warnings: [],
      durationMs: Math.max(0, Math.round(performance.now() - startedAt)),
      reason: sgT(
        options.locale,
        '非 HTTPS 目标, 跳过内置 TLS 体检',
        'Non-HTTPS target; skipping built-in TLS audit',
      ),
    };
  }

  const pin = await resolveAndPinHost({
    hostname: parsed.hostname,
    allowLoopback: options.allowLoopback,
    locale: options.locale,
    lookupFn: options.lookupFn,
  });

  const servername = isIP(cleanHost) === 0 ? cleanHost : undefined;
  const handshakeTimeout = Math.max(1000, Math.min(options.timeoutMs, 5_000));

  try {
    const primary = await runSingleTlsHandshake({
      pin,
      port,
      servername,
      ca: options.ca,
      collectCert: true,
      timeoutMs: handshakeTimeout,
      locale: options.locale,
      signal: options.signal,
    });
    if (!primary.ok) {
      const msg =
        primary.errorMessage ??
        sgT(options.locale, 'TLS 握手失败', 'TLS handshake failed');
      return {
        status: 'FAIL',
        engine: 'node:tls',
        host: cleanHost,
        port,
        pinnedIp: pin.address,
        tls13: 'error',
        tls12: 'error',
        tls11: 'error',
        tls10: 'error',
        vulnerableItems: [msg],
        warnings: [],
        durationMs: Math.max(0, Math.round(performance.now() - startedAt)),
        reason: msg,
      };
    }

    const baseProbe = {
      pin,
      port,
      servername,
      ca: options.ca,
      timeoutMs: handshakeTimeout,
      locale: options.locale,
      signal: options.signal,
    };

    const [tls13, tls12, tls11, tls10] = await Promise.all([
      primary.protocol === 'TLSv1.3'
        ? Promise.resolve<TlsProtocolProbeState>('offered')
        : probeSpecificTlsVersion({ ...baseProbe, version: 'TLSv1.3' }),
      primary.protocol === 'TLSv1.2'
        ? Promise.resolve<TlsProtocolProbeState>('offered')
        : probeSpecificTlsVersion({ ...baseProbe, version: 'TLSv1.2' }),
      primary.protocol === 'TLSv1.1'
        ? Promise.resolve<TlsProtocolProbeState>('offered')
        : probeSpecificTlsVersion({ ...baseProbe, version: 'TLSv1.1' }),
      primary.protocol === 'TLSv1'
        ? Promise.resolve<TlsProtocolProbeState>('offered')
        : probeSpecificTlsVersion({ ...baseProbe, version: 'TLSv1' }),
    ]);

    const evaluated = evaluateTlsAuditResult({
      tls13,
      tls12,
      tls11,
      tls10,
      negotiatedCipher: primary.cipher,
      cert: primary.cert,
      minCertDays: options.minCertDays,
      locale: options.locale,
    });

    return {
      status: evaluated.status,
      engine: 'node:tls',
      host: cleanHost,
      port,
      pinnedIp: pin.address,
      negotiatedProtocol: primary.protocol ?? null,
      negotiatedCipher: primary.cipher ?? null,
      alpnProtocol: primary.alpn ?? null,
      tls13,
      tls12,
      tls11,
      tls10,
      cert: primary.cert,
      weakCipher: evaluated.weakCipher,
      weakKey: evaluated.weakKey,
      vulnerableItems: evaluated.vulnerableItems,
      warnings: evaluated.warnings,
      durationMs: Math.max(0, Math.round(performance.now() - startedAt)),
    };
  } catch (error) {
    if (
      isSiteGateError(error) &&
      (error.code === 'CANCELLED' || error.code === 'SSRF_BLOCKED')
    ) {
      throw error;
    }
    const msg = sanitizeLine(
      error instanceof Error ? error.message : String(error),
    );
    return {
      status: 'FAIL',
      engine: 'node:tls',
      host: cleanHost,
      port,
      pinnedIp: pin.address,
      tls13: 'error',
      tls12: 'error',
      tls11: 'error',
      tls10: 'error',
      vulnerableItems: [msg],
      warnings: [],
      durationMs: Math.max(0, Math.round(performance.now() - startedAt)),
      reason: msg,
    };
  }
}
