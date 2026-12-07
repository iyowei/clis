/**
 * `sec` 安全响应头、CSP3 深度解析、指纹泄漏与可选 `testssl.sh` TLS 体检统一探针 (`probe-sec.ts`)。
 */
import { type RimLocale, rimT, sanitizeLine } from './locale.ts';
import {
  type ParsedCsp,
  auditCspHeader,
  parseCsp,
  parseCspList,
} from './probe-sec-csp.ts';
import {
  type TestsslSummary,
  appendTestsslFindings,
  runOptionalTestssl,
} from './probe-sec-testssl.ts';
import {
  appendBuiltinTlsFindings,
  runBuiltinTlsAudit,
} from './probe-sec-tls.ts';
import type {
  BuiltinTlsAuditResult,
  HttpGateConfig,
  ProbeFinding,
  ProbeResult,
  SecProbeConfig,
  WaiverRule,
} from './types.ts';
import { aggregateProbeStatus, applyWaiversToFindings } from './waivers.ts';

export { type ParsedCsp, auditCspHeader, parseCsp, parseCspList };

const EMPTY_STRING_SET: ReadonlySet<string> = new Set();
const CHECKED_STD_HEADERS: ReadonlySet<string> = new Set([
  'content-security-policy',
  'strict-transport-security',
  'x-content-type-options',
  'x-frame-options',
  'referrer-policy',
  'cross-origin-opener-policy',
  'permissions-policy',
]);

function auditHstsAndCoreHeaders(options: {
  readonly isHttps: boolean;
  readonly headers: Readonly<Record<string, string>>;
  readonly parsedCsp: ParsedCsp | null;
  readonly requiredSet: ReadonlySet<string>;
  readonly locale: RimLocale;
  readonly findings: ProbeFinding[];
}): void {
  const { isHttps, headers, parsedCsp, requiredSet, locale, findings } =
    options;
  if (isHttps) {
    const hsts = headers['strict-transport-security']?.trim() ?? '';
    const maxAgeMatch = /max-age\s*=\s*(\d+)/i.exec(hsts);
    const maxAge = maxAgeMatch !== null ? Number(maxAgeMatch[1]) : 0;
    if (hsts === '') {
      findings.push({
        id: 'sec:hsts',
        probe: 'sec',
        status: requiredSet.has('strict-transport-security') ? 'FAIL' : 'WARN',
        title: rimT(
          locale,
          'HTTPS 站点缺少 Strict-Transport-Security (HSTS) 响应头',
          'HTTPS site is missing Strict-Transport-Security (HSTS) header',
        ),
      });
    } else if (maxAge < 15_552_000) {
      findings.push({
        id: 'sec:hsts-short',
        probe: 'sec',
        status:
          maxAge === 0 && requiredSet.has('strict-transport-security')
            ? 'FAIL'
            : 'WARN',
        title: rimT(
          locale,
          `HSTS max-age 过短 (${maxAge}s < 15552000s / 180 天)`,
          `HSTS max-age is too short (${maxAge}s < 15552000s / 180 days)`,
        ),
        value: maxAge,
        threshold: 15_552_000,
      });
    } else {
      findings.push({
        id: 'sec:hsts',
        probe: 'sec',
        status: 'PASS',
        title: `HSTS ok (max-age=${maxAge})`,
        value: maxAge,
      });
    }
  }

  const xcto = sanitizeLine(
    headers['x-content-type-options']?.trim().toLowerCase() ?? '',
  );
  findings.push(
    xcto === 'nosniff'
      ? {
          id: 'sec:x-content-type-options',
          probe: 'sec',
          status: 'PASS',
          title: 'X-Content-Type-Options: nosniff',
        }
      : {
          id: 'sec:x-content-type-options',
          probe: 'sec',
          status: requiredSet.has('x-content-type-options') ? 'FAIL' : 'WARN',
          title: rimT(
            locale,
            `X-Content-Type-Options 未设为 nosniff (${xcto || 'missing'})`,
            `X-Content-Type-Options is not nosniff (${xcto || 'missing'})`,
          ),
          value: xcto || 'missing',
        },
  );

  const xfo = sanitizeLine(headers['x-frame-options']?.trim() ?? '');
  const hasFrameAncestors =
    parsedCsp !== null &&
    Object.hasOwn(parsedCsp.directives, 'frame-ancestors');
  if (xfo === '' && !hasFrameAncestors) {
    findings.push({
      id: 'sec:x-frame-options',
      probe: 'sec',
      status: requiredSet.has('x-frame-options') ? 'FAIL' : 'WARN',
      title: rimT(
        locale,
        '缺少 X-Frame-Options 与 CSP frame-ancestors 防点击劫持头',
        'Missing both X-Frame-Options and CSP frame-ancestors',
      ),
    });
  } else if (xfo === '' && requiredSet.has('x-frame-options')) {
    findings.push({
      id: 'sec:x-frame-options',
      probe: 'sec',
      status: 'FAIL',
      title: rimT(
        locale,
        '缺少必需响应头 X-Frame-Options',
        'Missing required header X-Frame-Options',
      ),
    });
  } else {
    findings.push({
      id: 'sec:x-frame-options',
      probe: 'sec',
      status: 'PASS',
      title: `Clickjacking guard ok (${xfo || 'CSP frame-ancestors'})`,
    });
  }

  const rp = sanitizeLine(headers['referrer-policy']?.trim() ?? '');
  findings.push(
    rp === '' || rp.toLowerCase() === 'unsafe-url'
      ? {
          id: 'sec:referrer-policy',
          probe: 'sec',
          status: requiredSet.has('referrer-policy') ? 'FAIL' : 'WARN',
          title: rimT(
            locale,
            `Referrer-Policy 缺失或过于宽松 (${rp || 'missing'})`,
            `Referrer-Policy missing or unsafe (${rp || 'missing'})`,
          ),
          value: rp || 'missing',
        }
      : {
          id: 'sec:referrer-policy',
          probe: 'sec',
          status: 'PASS',
          title: `Referrer-Policy: ${rp}`,
        },
  );

  const coop = sanitizeLine(
    headers['cross-origin-opener-policy']?.trim() ?? '',
  );
  findings.push(
    coop === '' || coop.toLowerCase() === 'unsafe-none'
      ? {
          id: 'sec:coop',
          probe: 'sec',
          status: requiredSet.has('cross-origin-opener-policy')
            ? 'FAIL'
            : 'WARN',
          title: rimT(
            locale,
            `Cross-Origin-Opener-Policy (COOP) 缺失或为 unsafe-none (${coop || 'missing'})`,
            `Cross-Origin-Opener-Policy (COOP) missing or unsafe-none (${coop || 'missing'})`,
          ),
          value: coop || 'missing',
        }
      : {
          id: 'sec:coop',
          probe: 'sec',
          status: 'PASS',
          title: `COOP: ${coop}`,
        },
  );

  const pp = headers['permissions-policy']?.trim() ?? '';
  findings.push(
    pp === ''
      ? {
          id: 'sec:permissions-policy',
          probe: 'sec',
          status: requiredSet.has('permissions-policy') ? 'FAIL' : 'WARN',
          title: rimT(
            locale,
            '缺少 Permissions-Policy 浏览器权限收敛头',
            'Missing Permissions-Policy header',
          ),
        }
      : {
          id: 'sec:permissions-policy',
          probe: 'sec',
          status: 'PASS',
          title: 'Permissions-Policy present',
        },
  );
}

/** 纯函数: 基于已采集的响应头执行全套内建安全头、CSP3 与指纹头审计 */
export function auditSecurityHeaders(options: {
  readonly targetUrl: string;
  readonly headers: Readonly<Record<string, string>>;
  readonly httpConfig?: HttpGateConfig;
  readonly secConfig?: SecProbeConfig;
  readonly locale: RimLocale;
}): {
  readonly findings: ProbeFinding[];
  readonly csp: ParsedCsp | null;
  readonly leakedFingerprints: readonly string[];
} {
  const { targetUrl, headers, locale } = options;
  const secCfg = options.secConfig ?? {};
  const httpCfg = options.httpConfig ?? {};
  const hasReq =
    (httpCfg.requireSecurityHeaders?.length ?? 0) > 0 ||
    (secCfg.requireHeaders?.length ?? 0) > 0;
  const requiredSet: ReadonlySet<string> = hasReq
    ? new Set<string>([
        ...(httpCfg.requireSecurityHeaders ?? []).map((h) => h.toLowerCase()),
        ...(secCfg.requireHeaders ?? []).map((h) => h.toLowerCase()),
      ])
    : EMPTY_STRING_SET;
  const forbidSet: ReadonlySet<string> =
    (secCfg.forbidHeaders?.length ?? 0) > 0
      ? new Set<string>(secCfg.forbidHeaders!.map((h) => h.toLowerCase()))
      : EMPTY_STRING_SET;
  const findings: ProbeFinding[] = [];

  let parsedCsp: ParsedCsp | null = null;
  if (secCfg.checkCsp !== false) {
    const cspAudit = auditCspHeader(
      headers['content-security-policy'],
      locale,
      requiredSet.has('content-security-policy'),
    );
    parsedCsp = cspAudit.parsed;
    findings.push(...cspAudit.findings);
  }

  auditHstsAndCoreHeaders({
    isHttps: targetUrl.toLowerCase().startsWith('https://'),
    headers,
    parsedCsp,
    requiredSet,
    locale,
    findings,
  });

  for (const reqH of requiredSet) {
    if (CHECKED_STD_HEADERS.has(reqH)) continue;
    const val = headers[reqH]?.trim() ?? '';
    if (val === '') {
      findings.push({
        id: `sec:header:${reqH}`,
        probe: 'sec',
        status: 'FAIL',
        title: rimT(
          locale,
          `缺少必需安全响应头: ${reqH}`,
          `Missing required security header: ${reqH}`,
        ),
      });
    }
  }

  const DEFAULT_FINGERPRINT_HEADERS: ReadonlySet<string> = new Set([
    'server',
    'x-powered-by',
    'x-aspnet-version',
  ]);
  const leakedFingerprints: string[] = [];
  for (const fp of DEFAULT_FINGERPRINT_HEADERS) {
    const val = headers[fp]?.trim() ?? '';
    if (val !== '') {
      const cleanVal = sanitizeLine(val);
      leakedFingerprints.push(`${fp}: ${cleanVal}`);
      findings.push({
        id: `sec:fingerprint-${fp}`,
        probe: 'sec',
        status: forbidSet.has(fp) ? 'FAIL' : 'WARN',
        title: rimT(
          locale,
          `响应暴露服务端指纹头 ${fp}: ${cleanVal}`,
          `Response leaks server fingerprint header ${fp}: ${cleanVal}`,
        ),
        value: cleanVal,
      });
    }
  }

  for (const forbidden of forbidSet) {
    if (DEFAULT_FINGERPRINT_HEADERS.has(forbidden)) continue;
    const val = headers[forbidden]?.trim() ?? '';
    if (val !== '') {
      const cleanVal = sanitizeLine(val);
      leakedFingerprints.push(`${forbidden}: ${cleanVal}`);
      findings.push({
        id: `sec:forbid-${forbidden}`,
        probe: 'sec',
        status: 'FAIL',
        title: rimT(
          locale,
          `响应包含禁止响应头 ${forbidden}: ${cleanVal}`,
          `Response contains forbidden header ${forbidden}: ${cleanVal}`,
        ),
        value: cleanVal,
      });
    }
  }

  return { findings, csp: parsedCsp, leakedFingerprints };
}

/** 运行统一 `sec` 探针 (零外依安全头/CSP3 + 内置 `node:tls` 体检 + 可选外部 `testssl.sh`) */
export async function runSecProbe(options: {
  readonly targetUrl: string;
  readonly allowLoopback?: boolean;
  readonly headers: Readonly<Record<string, string>>;
  readonly httpConfig?: HttpGateConfig;
  readonly secConfig?: SecProbeConfig;
  readonly waivers?: readonly WaiverRule[];
  readonly runTls?: boolean;
  readonly runTestssl?: boolean;
  readonly timeoutMs: number;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
  readonly resolveAdapterBin?: (names: readonly string[]) => string | null;
  readonly tlsAuditFn?: (input: {
    targetUrl: string;
    allowLoopback: boolean;
    minCertDays?: number;
    timeoutMs: number;
    locale: RimLocale;
    signal?: AbortSignal;
  }) => Promise<BuiltinTlsAuditResult>;
}): Promise<ProbeResult> {
  const startedAt = performance.now();
  const audited = auditSecurityHeaders({
    targetUrl: options.targetUrl,
    headers: options.headers,
    httpConfig: options.httpConfig,
    secConfig: options.secConfig,
    locale: options.locale,
  });

  const findings: ProbeFinding[] = [...audited.findings];
  let tlsAudit: BuiltinTlsAuditResult | undefined;
  const wantTls =
    (options.runTls === true && options.secConfig?.checkTls !== false) ||
    options.secConfig?.checkTls === true;
  if (wantTls) {
    const tlsInput = {
      targetUrl: options.targetUrl,
      allowLoopback: options.allowLoopback === true,
      minCertDays: options.secConfig?.tlsMinCertDays,
      timeoutMs: options.timeoutMs,
      locale: options.locale,
      signal: options.signal,
    };
    tlsAudit =
      options.tlsAuditFn !== undefined
        ? await options.tlsAuditFn(tlsInput)
        : await runBuiltinTlsAudit(tlsInput);
    appendBuiltinTlsFindings(tlsAudit, options.locale, findings);
  }

  let testssl: TestsslSummary | undefined;
  if (options.runTestssl === true || options.secConfig?.runTestssl === true) {
    testssl = await runOptionalTestssl({
      targetUrl: options.targetUrl,
      timeoutMs: options.timeoutMs,
      locale: options.locale,
      signal: options.signal,
      resolveAdapterBin: options.resolveAdapterBin,
    });
    appendTestsslFindings(testssl, options.locale, findings);
  }

  let certDaysRemaining: number | undefined;
  if (
    tlsAudit?.cert?.daysRemaining !== undefined &&
    tlsAudit.cert.daysRemaining !== null
  ) {
    certDaysRemaining = tlsAudit.cert.daysRemaining;
  } else if (
    testssl?.certDaysRemaining !== undefined &&
    testssl.certDaysRemaining !== null
  ) {
    certDaysRemaining = testssl.certDaysRemaining;
  }

  const finalFindings = applyWaiversToFindings(findings, options.waivers);
  return {
    id: 'sec',
    status: aggregateProbeStatus(finalFindings, 'PASS'),
    durationMs: Math.max(0, Math.round(performance.now() - startedAt)),
    metrics: {
      hasCsp: audited.csp !== null,
      hasHsts: Boolean(options.headers['strict-transport-security']),
      hasXcto:
        options.headers['x-content-type-options']?.toLowerCase() === 'nosniff',
      hasCoop: Boolean(options.headers['cross-origin-opener-policy']),
      hasPermissionsPolicy: Boolean(options.headers['permissions-policy']),
      leakedFingerprintCount: audited.leakedFingerprints.length,
      failures: finalFindings.filter((f) => f.status === 'FAIL').length,
      warnings: finalFindings.filter((f) => f.status === 'WARN').length,
      waived: finalFindings.filter((f) => f.status === 'WAIVED').length,
      ...(certDaysRemaining !== undefined ? { certDaysRemaining } : {}),
      ...(tlsAudit !== undefined && tlsAudit.status !== 'SKIP'
        ? {
            tlsProtocol: tlsAudit.negotiatedProtocol ?? null,
            tls13: tlsAudit.tls13 === 'offered',
            tls12: tlsAudit.tls12 === 'offered',
            alpnProtocol: tlsAudit.alpnProtocol ?? null,
          }
        : {}),
    },
    findings: finalFindings,
    evidence: {
      cspDirectives: audited.csp?.directives ?? null,
      leakedFingerprints: audited.leakedFingerprints,
      ...(tlsAudit !== undefined ? { tls: tlsAudit } : {}),
      ...(testssl !== undefined ? { testssl } : {}),
    },
  };
}
