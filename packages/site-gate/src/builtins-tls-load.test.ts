/**
 * 零额外安装内置网络引擎闭环验证 (`builtins-tls-load.test.ts`):
 * 1) 内置原生 `node:tls` 协议矩阵、证书信任/有效期/弱套件/弱密钥与 SSRF 钉选;
 * 2) 内置原生 `node:http2` 多路复用与 HTTP/1.1 Keep-Alive 连接池压测。
 */
import { describe, expect, test } from 'bun:test';

import { createSign, generateKeyPairSync } from 'node:crypto';
import { createServer as createHttpServer } from 'node:http';
import {
  type ServerHttp2Stream,
  createSecureServer as createH2SecureServer,
} from 'node:http2';
import { createServer as createTlsServer } from 'node:tls';

import {
  SiteGateError,
  classifyTlsProbeError,
  evaluateTlsAuditResult,
  isSiteGateError,
  isWeakTlsCipher,
  isWeakTlsKey,
  runBuiltinPooledLoad,
  runBuiltinTlsAudit,
  runLoadProbe,
} from './index.ts';

function derLen(n: number): Buffer {
  if (n < 128) return Buffer.from([n]);
  const bytes: number[] = [];
  let v = n;
  while (v > 0) {
    bytes.unshift(v % 256);
    v = Math.floor(v / 256);
  }
  return Buffer.from([128 + bytes.length, ...bytes]);
}
function derTag(tag: number, body: Buffer): Buffer {
  return Buffer.concat([Buffer.from([tag]), derLen(body.length), body]);
}
function derSeq(...items: Buffer[]): Buffer {
  return derTag(0x30, Buffer.concat(items));
}
function derInt(buf: Buffer): Buffer {
  const b = buf[0]! >= 0x80 ? Buffer.concat([Buffer.from([0]), buf]) : buf;
  return derTag(0x02, b);
}
function derOid(nums: readonly number[]): Buffer {
  const out = [nums[0]! * 40 + nums[1]!];
  for (let i = 2; i < nums.length; i += 1) {
    let v = nums[i]!;
    const tmp = [v % 128];
    v = Math.floor(v / 128);
    while (v > 0) {
      tmp.unshift(128 + (v % 128));
      v = Math.floor(v / 128);
    }
    out.push(...tmp);
  }
  return derTag(0x06, Buffer.from(out));
}
function derUtcTime(d: Date): Buffer {
  const pad = (n: number): string => String(n).padStart(2, '0');
  const s =
    String(d.getUTCFullYear()).slice(-2) +
    pad(d.getUTCMonth() + 1) +
    pad(d.getUTCDate()) +
    pad(d.getUTCHours()) +
    pad(d.getUTCMinutes()) +
    pad(d.getUTCSeconds()) +
    'Z';
  return derTag(0x17, Buffer.from(s, 'ascii'));
}

/** 纯 `node:crypto` 生成本地自签 EC P-256 或 RSA 证书 (零 `openssl` 外部依赖, 三端通用) */
function makeLocalTestCert(
  daysValid = 90,
  rsaBits = 0,
): { cert: string; key: string } {
  const { privateKey, publicKey } =
    rsaBits > 0
      ? generateKeyPairSync('rsa', { modulusLength: rsaBits })
      : generateKeyPairSync('ec', { namedCurve: 'prime256v1' });
  const spki = publicKey.export({ type: 'spki', format: 'der' }) as Buffer;
  const sigAlg =
    rsaBits > 0
      ? derSeq(derOid([1, 2, 840, 113549, 1, 1, 11]), Buffer.from([5, 0]))
      : derSeq(derOid([1, 2, 840, 10045, 4, 3, 2]));
  const cn = derSeq(
    derTag(
      0x31,
      derSeq(derOid([2, 5, 4, 3]), derTag(0x0c, Buffer.from('localhost'))),
    ),
  );
  const now = Date.now();
  const notBefore = new Date(now - 60_000);
  const notAfter = new Date(now + daysValid * 86_400_000);
  const san = derSeq(
    derTag(0x82, Buffer.from('localhost', 'ascii')),
    derTag(0x87, Buffer.from([127, 0, 0, 1])),
  );
  const extSan = derSeq(derOid([2, 5, 29, 17]), derTag(0x04, san));
  const basicConstraints = derSeq(
    derOid([2, 5, 29, 19]),
    Buffer.from([0x01, 0x01, 0xff]),
    derTag(0x04, derSeq(Buffer.from([0x01, 0x01, 0xff]))),
  );
  const tbs = derSeq(
    derTag(0xa0, derInt(Buffer.from([2]))),
    derInt(Buffer.from([1, 2, 3, 4])),
    sigAlg,
    cn,
    derSeq(derUtcTime(notBefore), derUtcTime(notAfter)),
    cn,
    spki,
    derTag(0xa3, derSeq(basicConstraints, extSan)),
  );
  const signer = createSign('sha256');
  signer.update(tbs);
  const sig = signer.sign(privateKey);
  const certDer = derSeq(
    tbs,
    sigAlg,
    derTag(0x03, Buffer.concat([Buffer.from([0]), sig])),
  );
  const b64 = certDer
    .toString('base64')
    .match(/.{1,64}/g)!
    .join('\n');
  return {
    cert: `-----BEGIN CERTIFICATE-----\n${b64}\n-----END CERTIFICATE-----\n`,
    key: privateKey.export({ type: 'pkcs8', format: 'pem' }).toString(),
  };
}

describe('内置零外依原生 node:tls 体检引擎', () => {
  test('纯函数裁定弱套件、弱密钥、旧协议 TLS 1.0/1.1 与证书有效期', () => {
    expect(isWeakTlsCipher('TLS_AES_256_GCM_SHA384')).toBe(false);
    expect(isWeakTlsCipher('ECDHE-ECDSA-AES128-GCM-SHA256')).toBe(false);
    expect(isWeakTlsCipher('RC4-SHA')).toBe(true);
    expect(isWeakTlsCipher('DES-CBC3-SHA')).toBe(true);
    expect(isWeakTlsKey('RSA', 2048)).toBe(false);
    expect(isWeakTlsKey('RSA', 1024)).toBe(true);
    expect(isWeakTlsKey('EC', 256)).toBe(false);
    expect(isWeakTlsKey('EC', 192)).toBe(true);
    expect(
      classifyTlsProbeError({ code: 'ERR_SSL_NO_PROTOCOLS_AVAILABLE' }),
    ).toBe('client-unsupported');
    expect(
      classifyTlsProbeError({ code: 'ERR_SSL_TLSV1_ALERT_PROTOCOL_VERSION' }),
    ).toBe('rejected');
    expect(
      classifyTlsProbeError({
        code: 'ERR_SSL_UNSUPPORTED_PROTOCOL',
        message: 'SSL routines::unsupported protocol',
      }),
    ).toBe('rejected');

    const legacyFail = evaluateTlsAuditResult({
      tls13: 'offered',
      tls12: 'offered',
      tls11: 'offered',
      tls10: 'rejected',
      negotiatedCipher: 'TLS_AES_256_GCM_SHA384',
    });
    expect(legacyFail.status).toBe('FAIL');
    expect(legacyFail.vulnerableItems.length).toBeGreaterThan(0);

    const warnOnly = evaluateTlsAuditResult({
      tls13: 'rejected',
      tls12: 'offered',
      tls11: 'rejected',
      tls10: 'rejected',
      negotiatedCipher: 'ECDHE-ECDSA-AES128-GCM-SHA256',
      cert: {
        subject: 'demo.test',
        issuer: 'Demo CA',
        validFrom: '',
        validTo: '',
        daysRemaining: 15,
        notYetValid: false,
        authorized: true,
        authorizationError: null,
        keyType: 'EC',
        keyBits: 256,
        curve: 'prime256v1',
        sanCount: 1,
        fingerprint256: null,
        chainLength: 2,
      },
    });
    expect(warnOnly.status).toBe('WARN');
    expect(warnOnly.warnings.length).toBe(2);
  });

  test('真实本地 node:tls 服务器端到端验证 PASS / 不可信 FAIL / HTTP SKIP / SSRF 拦截', async () => {
    const { cert, key } = makeLocalTestCert(90);
    const srv = createTlsServer(
      {
        key,
        cert,
        ALPNProtocols: ['h2', 'http/1.1'],
        minVersion: 'TLSv1.2',
        maxVersion: 'TLSv1.3',
      },
      (sock) => {
        sock.end();
      },
    );
    await new Promise<void>((res) => srv.listen(0, '127.0.0.1', () => res()));
    const addr = srv.address();
    const port = addr !== null && typeof addr === 'object' ? addr.port : 0;

    try {
      const trusted = await runBuiltinTlsAudit({
        targetUrl: `https://localhost:${port}/`,
        allowLoopback: true,
        ca: cert,
        timeoutMs: 8000,
        locale: 'en',
        lookupFn: async () => [{ address: '127.0.0.1', family: 4 }],
      });
      expect(trusted.status).toBe('PASS');
      expect(trusted.tls13).toBe('offered');
      expect(trusted.tls12).toBe('offered');
      expect(trusted.tls11).not.toBe('offered');
      expect(trusted.tls10).not.toBe('offered');
      expect(trusted.alpnProtocol).toBe('h2');
      expect(trusted.cert?.authorized).toBe(true);
      expect(trusted.cert?.daysRemaining).toBeGreaterThan(80);

      const untrusted = await runBuiltinTlsAudit({
        targetUrl: `https://localhost:${port}/`,
        allowLoopback: true,
        timeoutMs: 8000,
        locale: 'en',
        lookupFn: async () => [{ address: '127.0.0.1', family: 4 }],
      });
      expect(untrusted.status).toBe('FAIL');
      expect(untrusted.cert?.authorized).toBe(false);

      const httpSkip = await runBuiltinTlsAudit({
        targetUrl: 'http://127.0.0.1:8080/',
        allowLoopback: true,
        timeoutMs: 5000,
        locale: 'en',
      });
      expect(httpSkip.status).toBe('SKIP');

      let ssrfErr: unknown;
      try {
        await runBuiltinTlsAudit({
          targetUrl: 'https://169.254.169.254/',
          allowLoopback: false,
          timeoutMs: 5000,
          locale: 'en',
        });
      } catch (e) {
        ssrfErr = e;
      }
      expect(isSiteGateError(ssrfErr)).toBe(true);
      expect((ssrfErr as SiteGateError).code).toBe('SSRF_BLOCKED');
    } finally {
      await new Promise<void>((res) => srv.close(() => res()));
    }
  }, 30_000);
});

describe('内置零外依 HTTP/2 多路复用与 HTTP/1.1 Keep-Alive 压测引擎', () => {
  test('HTTPS ALPN h2 自动走 builtin-h2 多路复用流, HTTP/1.1 走 builtin-h1 连接池且禁跟重定向', async () => {
    const { cert, key } = makeLocalTestCert(90);
    const h2Srv = createH2SecureServer({ key, cert });
    h2Srv.on('stream', (stream: ServerHttp2Stream) => {
      stream.respond({ ':status': 200, 'content-type': 'text/plain' });
      stream.end('h2-payload');
    });
    await new Promise<void>((res) => h2Srv.listen(0, '127.0.0.1', () => res()));
    const h2Addr = h2Srv.address();
    const h2Port =
      h2Addr !== null && typeof h2Addr === 'object' ? h2Addr.port : 0;

    let h1Connections = 0;
    const h1Srv = createHttpServer((req, res) => {
      if (req.url === '/redir') {
        res.writeHead(302, { Location: '/target' });
        res.end();
        return;
      }
      res.writeHead(200, { 'Content-Type': 'text/plain' });
      res.end('h1-keepalive');
    });
    h1Srv.on('connection', () => {
      h1Connections += 1;
    });
    await new Promise<void>((res) => h1Srv.listen(0, '127.0.0.1', () => res()));
    const h1Addr = h1Srv.address();
    const h1Port =
      h1Addr !== null && typeof h1Addr === 'object' ? h1Addr.port : 0;

    try {
      const h2Out = await runBuiltinPooledLoad({
        targetUrl: `https://localhost:${h2Port}/`,
        pin: {
          hostname: 'localhost',
          address: '127.0.0.1',
          family: 4,
          isLoopback: true,
        },
        concurrency: 4,
        durationMs: 1000,
        maxRequests: 20,
        ca: cert,
        locale: 'en',
      });
      expect(h2Out.runnerUsed).toBe('builtin-h2');
      expect(h2Out.protocol).toBe('h2');
      expect(h2Out.totalRequests).toBe(20);
      expect(h2Out.successCount).toBe(20);
      expect(h2Out.totalBytes).toBeGreaterThan(0);

      const h1Out = await runLoadProbe({
        targetUrl: `http://127.0.0.1:${h1Port}/`,
        allowLoad: false,
        loadConfig: { concurrency: 2, durationMs: 1000, maxRequests: 16 },
        timeoutMs: 10_000,
        locale: 'en',
      });
      expect(h1Out.status).toBe('PASS');
      expect(h1Out.metrics.runner).toBe('builtin-h1');
      expect(h1Out.metrics.protocol).toBe('http/1.1');
      expect(h1Out.metrics.totalRequests).toBe(16);
      expect(h1Connections).toBeLessThan(16);

      const redirOut = await runLoadProbe({
        targetUrl: `http://127.0.0.1:${h1Port}/redir`,
        allowLoad: false,
        loadConfig: { concurrency: 2, durationMs: 500, maxRequests: 4 },
        timeoutMs: 10_000,
        locale: 'en',
      });
      const sc = redirOut.evidence.statusCounts as Record<string, number>;
      expect(sc['302']).toBe(4);
    } finally {
      await new Promise<void>((res) => h2Srv.close(() => res()));
      h1Srv.closeAllConnections?.();
      await new Promise<void>((res) => h1Srv.close(() => res()));
    }
  }, 30_000);
});
