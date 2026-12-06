/**
 * 内置 TLS 体检纯函数裁定与证书摘要提取模块 (`probe-sec-tls-eval.ts`)。
 * 覆盖弱加密套件判定、弱公钥长度判定、协议矩阵错误分类、证书链防循环解析与 ProbeFinding 构造。
 */
import type { DetailedPeerCertificate } from 'node:tls';

import { type SiteGateLocale, sanitizeLine, sgT } from './locale.ts';
import type {
  BuiltinTlsAuditResult,
  ProbeFinding,
  TlsCertSummary,
  TlsProtocolProbeState,
} from './types.ts';

const WEAK_CIPHER_RE =
  /(?:^|[-_])(?:NULL|EXPORT|EXP|RC4|RC2|DES|3DES|DES-CBC3|MD5|ANON|ADH|AECDH|IDEA|SEED)(?:$|[-_])/i;

const CLIENT_UNSUPPORTED_RE =
  /ERR_SSL_NO_PROTOCOLS_AVAILABLE|ERR_TLS_INVALID_PROTOCOL_VERSION|no protocols available|unsupported protocol/i;

const SERVER_REJECTED_RE =
  /TLSV1_ALERT_PROTOCOL_VERSION|UNSUPPORTED_PROTOCOL|HANDSHAKE_FAILURE|NO_CIPHERS_AVAILABLE|WRONG_VERSION_NUMBER|ECONNRESET|alert protocol version|handshake failure|socket hang up/i;

/** 判断协商的 TLS 加密套件是否属于已知弱算法 (纯函数) */
export function isWeakTlsCipher(
  cipherName: string | null | undefined,
): boolean {
  if (cipherName === null || cipherName === undefined) return false;
  const trimmed = cipherName.trim();
  if (trimmed === '') return false;
  return WEAK_CIPHER_RE.test(trimmed);
}

/** 判断证书公钥算法与长度是否低于安全底线 (RSA < 2048 或 EC < 224, 纯函数) */
export function isWeakTlsKey(
  keyType: 'RSA' | 'EC' | null,
  keyBits: number | null,
): boolean {
  if (keyBits === null || !Number.isFinite(keyBits) || keyBits <= 0) {
    return false;
  }
  if (keyType === 'RSA') return keyBits < 2048;
  if (keyType === 'EC') return keyBits < 224;
  return false;
}

/** 区分协议探测失败原因是客户端 OpenSSL 禁用、服务端显式拒收还是网络异常 (纯函数) */
export function classifyTlsProbeError(
  err: unknown,
): 'rejected' | 'client-unsupported' | 'error' {
  const rec = err as { code?: unknown; message?: unknown } | null | undefined;
  const combined = `${String(rec?.code ?? '')} ${String(rec?.message ?? err ?? '')}`;
  if (CLIENT_UNSUPPORTED_RE.test(combined)) return 'client-unsupported';
  if (SERVER_REJECTED_RE.test(combined)) return 'rejected';
  return 'error';
}

/** 从 Node/Bun `getPeerCertificate(true)` 提取证书有效期、公钥强度与无环证书链长度 */
export function summarizePeerCert(
  rawCert: DetailedPeerCertificate | Record<string, never>,
  authorized: boolean,
  authorizationError: string | null,
  nowMs: number,
): TlsCertSummary | undefined {
  if (!rawCert || Object.keys(rawCert).length === 0) return undefined;
  const cert = rawCert as DetailedPeerCertificate;
  const validFrom = typeof cert.valid_from === 'string' ? cert.valid_from : '';
  const validTo = typeof cert.valid_to === 'string' ? cert.valid_to : '';
  const fromMs = validFrom !== '' ? Date.parse(validFrom) : Number.NaN;
  const toMs = validTo !== '' ? Date.parse(validTo) : Number.NaN;
  const daysRemaining = Number.isFinite(toMs)
    ? Math.floor((toMs - nowMs) / 86_400_000)
    : null;
  const notYetValid = Number.isFinite(fromMs) && fromMs > nowMs;

  let curve: string | null = null;
  if (typeof cert.asn1Curve === 'string' && cert.asn1Curve !== '') {
    curve = cert.asn1Curve;
  } else if (typeof cert.nistCurve === 'string' && cert.nistCurve !== '') {
    curve = cert.nistCurve;
  }
  let keyType: 'RSA' | 'EC' | null = null;
  if (curve !== null) keyType = 'EC';
  else if (typeof cert.modulus === 'string' && cert.modulus !== '') {
    keyType = 'RSA';
  }
  const keyBits =
    typeof cert.bits === 'number' && Number.isFinite(cert.bits)
      ? cert.bits
      : null;

  const subjectCn = cert.subject?.CN;
  const rawIssuer = cert.issuer?.O ?? cert.issuer?.CN ?? '';
  const subject = sanitizeLine(
    Array.isArray(subjectCn) ? (subjectCn[0] ?? '') : (subjectCn ?? ''),
  );
  const issuer = sanitizeLine(
    Array.isArray(rawIssuer) ? (rawIssuer[0] ?? '') : rawIssuer,
  );
  const sanCount =
    typeof cert.subjectaltname === 'string' && cert.subjectaltname.trim() !== ''
      ? cert.subjectaltname
          .split(',')
          .map((s) => s.trim())
          .filter((s) => s !== '').length
      : 0;

  // 防自签证书 issuerCertificate 指向自身的死循环
  let chainLength = 0;
  const visited = new Set<string>();
  let cursor: DetailedPeerCertificate | undefined = cert;
  while (cursor !== undefined && Object.keys(cursor).length > 0) {
    const fp =
      cursor.fingerprint256 ?? cursor.fingerprint ?? `idx-${chainLength}`;
    if (visited.has(fp)) break;
    visited.add(fp);
    chainLength += 1;
    if (chainLength >= 12) break;
    cursor = cursor.issuerCertificate;
  }

  return {
    subject,
    issuer,
    validFrom: sanitizeLine(validFrom),
    validTo: sanitizeLine(validTo),
    daysRemaining,
    notYetValid,
    authorized,
    authorizationError:
      authorizationError !== null ? sanitizeLine(authorizationError) : null,
    keyType,
    keyBits,
    curve: curve !== null ? sanitizeLine(curve) : null,
    sanCount,
    fingerprint256:
      typeof cert.fingerprint256 === 'string'
        ? sanitizeLine(cert.fingerprint256)
        : null,
    chainLength,
  };
}

/** 根据 TLS 协议矩阵、证书状态与加密强度纯函数裁定 PASS/WARN/FAIL */
export function evaluateTlsAuditResult(input: {
  readonly tls13: TlsProtocolProbeState;
  readonly tls12: TlsProtocolProbeState;
  readonly tls11: TlsProtocolProbeState;
  readonly tls10: TlsProtocolProbeState;
  readonly negotiatedCipher?: string | null;
  readonly cert?: TlsCertSummary;
  readonly minCertDays?: number;
  readonly locale?: SiteGateLocale;
}): {
  readonly status: 'PASS' | 'WARN' | 'FAIL';
  readonly weakCipher: boolean;
  readonly weakKey: boolean;
  readonly vulnerableItems: readonly string[];
  readonly warnings: readonly string[];
} {
  const locale = input.locale ?? 'en';
  const warnDays = Math.max(7, input.minCertDays ?? 30);
  const vulnerableItems: string[] = [];
  const warnings: string[] = [];

  if (input.tls10 === 'offered') {
    vulnerableItems.push(
      sgT(
        locale,
        'TLS 1.0 已弃用协议仍在对外提供服务',
        'Deprecated TLS 1.0 protocol is still offered',
      ),
    );
  }
  if (input.tls11 === 'offered') {
    vulnerableItems.push(
      sgT(
        locale,
        'TLS 1.1 已弃用协议仍在对外提供服务',
        'Deprecated TLS 1.1 protocol is still offered',
      ),
    );
  }
  if (input.tls12 !== 'offered' && input.tls13 !== 'offered') {
    vulnerableItems.push(
      sgT(
        locale,
        '未检测到 TLS 1.2 或 TLS 1.3 支持',
        'Neither TLS 1.2 nor TLS 1.3 is offered',
      ),
    );
  } else if (input.tls13 !== 'offered') {
    warnings.push(
      sgT(
        locale,
        '未启用 TLS 1.3 (仅支持 TLS 1.2)',
        'TLS 1.3 not offered (TLS 1.2 only)',
      ),
    );
  }

  const weakCipher = isWeakTlsCipher(input.negotiatedCipher);
  if (weakCipher) {
    vulnerableItems.push(
      sgT(
        locale,
        `协商到弱加密套件: ${sanitizeLine(input.negotiatedCipher ?? '')}`,
        `Weak negotiated cipher suite: ${sanitizeLine(input.negotiatedCipher ?? '')}`,
      ),
    );
  }

  const cert = input.cert;
  const weakKey =
    cert !== undefined && isWeakTlsKey(cert.keyType, cert.keyBits);
  if (weakKey && cert !== undefined) {
    vulnerableItems.push(
      sgT(
        locale,
        `证书公钥强度不足 (${cert.keyType ?? 'unknown'} ${String(cert.keyBits)} bits)`,
        `Weak certificate public key (${cert.keyType ?? 'unknown'} ${String(cert.keyBits)} bits)`,
      ),
    );
  }

  if (cert !== undefined) {
    if (!cert.authorized) {
      vulnerableItems.push(
        sgT(
          locale,
          `TLS 证书链或域名校验未通过 (${cert.authorizationError ?? 'unauthorized'})`,
          `TLS certificate verification failed (${cert.authorizationError ?? 'unauthorized'})`,
        ),
      );
    }
    if (cert.notYetValid) {
      vulnerableItems.push(
        sgT(
          locale,
          `TLS 证书尚未生效 (validFrom=${cert.validFrom})`,
          `TLS certificate is not yet valid (validFrom=${cert.validFrom})`,
        ),
      );
    }
    if (cert.daysRemaining !== null) {
      if (cert.daysRemaining < 0) {
        vulnerableItems.push(
          sgT(
            locale,
            `TLS 证书已过期 (${Math.abs(cert.daysRemaining)} 天前)`,
            `TLS certificate expired (${Math.abs(cert.daysRemaining)} days ago)`,
          ),
        );
      } else if (cert.daysRemaining < 7) {
        vulnerableItems.push(
          sgT(
            locale,
            `TLS 证书将在 ${cert.daysRemaining} 天内过期 (< 7 天高危线)`,
            `TLS certificate expires in ${cert.daysRemaining} day(s) (< 7 day critical threshold)`,
          ),
        );
      } else if (cert.daysRemaining < warnDays) {
        warnings.push(
          sgT(
            locale,
            `TLS 证书即将过期 (剩余 ${cert.daysRemaining} 天 < ${warnDays} 天)`,
            `TLS certificate expiring soon (${cert.daysRemaining} days remaining < ${warnDays} days)`,
          ),
        );
      }
    }
  }

  let status: 'PASS' | 'WARN' | 'FAIL' = 'PASS';
  if (vulnerableItems.length > 0) status = 'FAIL';
  else if (warnings.length > 0) status = 'WARN';
  return { status, weakCipher, weakKey, vulnerableItems, warnings };
}

/** 将内置 TLS 审计结果映射为可豁免的颗粒度 `ProbeFinding[]` */
export function appendBuiltinTlsFindings(
  tls: BuiltinTlsAuditResult,
  locale: SiteGateLocale,
  findings: ProbeFinding[],
): void {
  if (tls.status === 'SKIP') return;

  if (tls.tls10 === 'offered' || tls.tls11 === 'offered') {
    const legacy: string[] = [];
    if (tls.tls10 === 'offered') legacy.push('TLS 1.0');
    if (tls.tls11 === 'offered') legacy.push('TLS 1.1');
    findings.push({
      id: 'sec:tls-legacy-protocol',
      probe: 'sec',
      status: 'FAIL',
      title: sgT(
        locale,
        `服务端仍提供已弃用协议: ${legacy.join(', ')}`,
        `Server still offers deprecated protocol(s): ${legacy.join(', ')}`,
      ),
    });
  }

  if (tls.weakCipher === true) {
    findings.push({
      id: 'sec:tls-weak-cipher',
      probe: 'sec',
      status: 'FAIL',
      title: sgT(
        locale,
        `协商到弱 TLS 加密套件: ${tls.negotiatedCipher ?? 'unknown'}`,
        `Weak TLS cipher suite negotiated: ${tls.negotiatedCipher ?? 'unknown'}`,
      ),
    });
  }

  if (tls.weakKey === true) {
    findings.push({
      id: 'sec:tls-weak-key',
      probe: 'sec',
      status: 'FAIL',
      title: sgT(
        locale,
        `TLS 证书公钥强度不足 (${tls.cert?.keyType ?? 'unknown'} ${String(tls.cert?.keyBits ?? '?')} bits)`,
        `Weak TLS certificate key (${tls.cert?.keyType ?? 'unknown'} ${String(tls.cert?.keyBits ?? '?')} bits)`,
      ),
    });
  }

  if (
    tls.cert !== undefined &&
    (!tls.cert.authorized || tls.cert.notYetValid)
  ) {
    findings.push({
      id: 'sec:tls-cert-invalid',
      probe: 'sec',
      status: 'FAIL',
      title: sgT(
        locale,
        `TLS 证书校验未通过 (${tls.cert.authorizationError ?? 'invalid'})`,
        `TLS certificate validation failed (${tls.cert.authorizationError ?? 'invalid'})`,
      ),
    });
  }

  const days = tls.cert?.daysRemaining ?? null;
  if (days !== null && days < 7) {
    findings.push({
      id: 'sec:tls-cert-expiry',
      probe: 'sec',
      status: 'FAIL',
      title: sgT(
        locale,
        days < 0
          ? `TLS 证书已过期 (${Math.abs(days)} 天前)`
          : `TLS 证书即将在 ${days} 天内过期`,
        days < 0
          ? `TLS certificate expired (${Math.abs(days)} days ago)`
          : `TLS certificate expires in ${days} day(s)`,
      ),
      value: days,
      threshold: 7,
    });
  } else if (days !== null && tls.status === 'WARN' && days < 365) {
    const expiryWarn = tls.warnings.find((w) => /expir|过期/i.test(w));
    if (expiryWarn !== undefined) {
      findings.push({
        id: 'sec:tls-cert-expiry',
        probe: 'sec',
        status: 'WARN',
        title: expiryWarn,
        value: days,
      });
    }
  }

  if (tls.tls13 !== 'offered' && tls.tls12 === 'offered') {
    findings.push({
      id: 'sec:tls-no-tls13',
      probe: 'sec',
      status: 'WARN',
      title: sgT(
        locale,
        'TLS 1.3 未启用 (仅支持 TLS 1.2)',
        'TLS 1.3 not offered (TLS 1.2 only)',
      ),
    });
  }

  const addedSpecificFail = findings.some(
    (f) => f.id.startsWith('sec:tls-') && f.status === 'FAIL',
  );
  if (tls.status === 'FAIL' && !addedSpecificFail) {
    findings.push({
      id: 'sec:tls',
      probe: 'sec',
      status: 'FAIL',
      title: sgT(
        locale,
        `内置 TLS 体检失败: ${tls.vulnerableItems[0] ?? tls.reason ?? 'TLS error'}`,
        `Built-in TLS audit failed: ${tls.vulnerableItems[0] ?? tls.reason ?? 'TLS error'}`,
      ),
      detail: tls.vulnerableItems.slice(0, 4).join('; '),
    });
  } else if (tls.status === 'PASS') {
    const alpn =
      tls.alpnProtocol !== null && tls.alpnProtocol !== undefined
        ? `, ALPN=${tls.alpnProtocol}`
        : '';
    const daysText = days !== null ? `${days}d` : '?';
    findings.push({
      id: 'sec:tls',
      probe: 'sec',
      status: 'PASS',
      title: sgT(
        locale,
        `内置 TLS 体检通过 (${tls.negotiatedProtocol ?? 'TLS'}, ${tls.negotiatedCipher ?? '-'}${alpn}, TLS1.3=${tls.tls13}, TLS1.2=${tls.tls12}, 证书剩余 ${daysText})`,
        `Built-in TLS audit passed (${tls.negotiatedProtocol ?? 'TLS'}, ${tls.negotiatedCipher ?? '-'}${alpn}, TLS1.3=${tls.tls13}, TLS1.2=${tls.tls12}, cert=${daysText})`,
      ),
      ...(days !== null ? { value: days } : {}),
    });
  }
}
