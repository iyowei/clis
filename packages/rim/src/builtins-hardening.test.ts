/**
 * 内置 TLS / HTTP/2 / 压测边界与纯 Node.js 24 双运行时回归测试 (`builtins-hardening.test.ts`):
 * - 证书临期 WARN 与 TLS FAIL 共存时不丢失 `sec:tls-cert-expiry`;
 * - 真实旧协议 TLS 1.0/1.1 服务端在 Bun 与纯 Node.js OpenSSL 3 (`DEFAULT@SECLEVEL=0`) 下均准确判红;
 * - 纯 Node.js 下实跑内置 HTTP/2 多路复用压测与 IPv6 `[::1]` 明文 `h2c` 连接。
 */
import { describe, expect, test } from 'bun:test';

import { spawn, spawnSync } from 'node:child_process';
import { createSign, generateKeyPairSync } from 'node:crypto';
import { existsSync } from 'node:fs';
import {
  type IncomingMessage,
  type ServerResponse,
  createServer as createHttpServer,
} from 'node:http';
import {
  type ServerHttp2Stream,
  createServer as createH2PlainServer,
  createSecureServer as createH2SecureServer,
} from 'node:http2';
import { dirname, resolve } from 'node:path';
import { createServer as createTlsServer } from 'node:tls';
import { fileURLToPath, pathToFileURL } from 'node:url';

import {
  type BuiltinTlsAuditResult,
  type ProbeFinding,
  appendBuiltinTlsFindings,
  runBuiltinPooledLoad,
  runBuiltinTlsAudit,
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
const derTag = (tag: number, body: Buffer): Buffer =>
  Buffer.concat([Buffer.from([tag]), derLen(body.length), body]);
const derSeq = (...items: Buffer[]): Buffer =>
  derTag(0x30, Buffer.concat(items));
const derInt = (buf: Buffer): Buffer =>
  derTag(0x02, buf[0]! >= 0x80 ? Buffer.concat([Buffer.from([0]), buf]) : buf);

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

function makeRsa2048Cert(): { cert: string; key: string } {
  const { privateKey, publicKey } = generateKeyPairSync('rsa', {
    modulusLength: 2048,
  });
  const spki = publicKey.export({ type: 'spki', format: 'der' }) as Buffer;
  const sigAlg = derSeq(
    derOid([1, 2, 840, 113549, 1, 1, 11]),
    Buffer.from([5, 0]),
  );
  const cn = derSeq(
    derTag(
      0x31,
      derSeq(derOid([2, 5, 4, 3]), derTag(0x0c, Buffer.from('localhost'))),
    ),
  );
  const now = Date.now();
  const san = derSeq(
    derTag(0x82, Buffer.from('localhost', 'ascii')),
    derTag(0x87, Buffer.from([127, 0, 0, 1])),
  );
  const extSan = derSeq(derOid([2, 5, 29, 17]), derTag(0x04, san));
  const bc = derSeq(
    derOid([2, 5, 29, 19]),
    Buffer.from([0x01, 0x01, 0xff]),
    derTag(0x04, derSeq(Buffer.from([0x01, 0x01, 0xff]))),
  );
  const tbs = derSeq(
    derTag(0xa0, derInt(Buffer.from([2]))),
    derInt(Buffer.from([1, 2, 3, 4])),
    sigAlg,
    cn,
    derSeq(
      derUtcTime(new Date(now - 60_000)),
      derUtcTime(new Date(now + 90 * 86_400_000)),
    ),
    cn,
    spki,
    derTag(0xa3, derSeq(bc, extSan)),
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

function handleSlowLoadRequest(
  _req: IncomingMessage,
  res: ServerResponse,
): void {
  setTimeout(() => {
    res.writeHead(200, { 'Content-Type': 'text/plain' });
    res.end('ok');
  }, 450);
}

function runAsyncNodeEval(
  script: string,
): Promise<{ status: number | null; stdout: string; stderr: string }> {
  return new Promise((resolveRun) => {
    const child = spawn('node', ['--input-type=module', '-e', script], {
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
    });
    let stdout = '';
    let stderr = '';
    child.stdout?.setEncoding('utf8');
    child.stderr?.setEncoding('utf8');
    child.stdout?.on('data', (c: string) => {
      stdout += c;
    });
    child.stderr?.on('data', (c: string) => {
      stderr += c;
    });
    const timer = setTimeout(() => {
      try {
        child.kill('SIGKILL');
      } catch {
        // ignore
      }
    }, 20_000);
    child.once('close', (code) => {
      clearTimeout(timer);
      resolveRun({ status: code, stdout, stderr });
    });
    child.once('error', (err) => {
      clearTimeout(timer);
      resolveRun({ status: null, stdout, stderr: err.message });
    });
  });
}

describe('内置 TLS/H2 双运行时与边界加固回归', () => {
  test('appendBuiltinTlsFindings 在 FAIL 状态下仍保留证书临期 WARN', () => {
    const failPlusExpiry: BuiltinTlsAuditResult = {
      status: 'FAIL',
      engine: 'node:tls',
      host: 'demo.test',
      port: 443,
      tls13: 'offered',
      tls12: 'offered',
      tls11: 'offered',
      tls10: 'rejected',
      cert: {
        subject: 'demo.test',
        issuer: 'Demo CA',
        validFrom: '',
        validTo: '',
        daysRemaining: 12,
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
      weakCipher: false,
      weakKey: false,
      vulnerableItems: ['Deprecated TLS 1.1 protocol is still offered'],
      warnings: ['TLS certificate expiring soon (12 days remaining < 30 days)'],
      durationMs: 10,
    };
    const findings: ProbeFinding[] = [];
    appendBuiltinTlsFindings(failPlusExpiry, 'en', findings);
    expect(
      findings.some(
        (f) => f.id === 'sec:tls-legacy-protocol' && f.status === 'FAIL',
      ),
    ).toBe(true);
    expect(
      findings.some(
        (f) => f.id === 'sec:tls-cert-expiry' && f.status === 'WARN',
      ),
    ).toBe(true);
  });

  test('旧协议 TLS 1.0/1.1 在 Bun 与纯 Node.js OpenSSL 3 下均准确检出, 且 Node H2 与 IPv6 h2c 正常压测', async () => {
    const { cert, key } = makeRsa2048Cert();
    const legacySrv = createTlsServer(
      {
        key,
        cert,
        minVersion: 'TLSv1',
        maxVersion: 'TLSv1.2',
        ...(typeof process.versions.bun === 'string'
          ? {}
          : { ciphers: 'DEFAULT@SECLEVEL=0' }),
      },
      (sock) => {
        sock.end();
      },
    );
    await new Promise<void>((res) =>
      legacySrv.listen(0, '127.0.0.1', () => res()),
    );
    const lAddr = legacySrv.address();
    const lPort = lAddr !== null && typeof lAddr === 'object' ? lAddr.port : 0;

    const h2Srv = createH2SecureServer({ key, cert });
    h2Srv.on('stream', (stream: ServerHttp2Stream) => {
      stream.respond({ ':status': 200 });
      stream.end('node-h2-ok');
    });
    await new Promise<void>((res) => h2Srv.listen(0, '127.0.0.1', () => res()));
    const h2Addr = h2Srv.address();
    const h2Port =
      h2Addr !== null && typeof h2Addr === 'object' ? h2Addr.port : 0;

    try {
      const bunLegacy = await runBuiltinTlsAudit({
        targetUrl: `https://localhost:${lPort}/`,
        allowLoopback: true,
        ca: cert,
        timeoutMs: 8000,
        locale: 'en',
        lookupFn: async () => [{ address: '127.0.0.1', family: 4 }],
      });
      expect(bunLegacy.status).toBe('FAIL');
      expect(bunLegacy.tls10).toBe('offered');
      expect(bunLegacy.tls11).toBe('offered');

      const distEntry = resolve(
        dirname(fileURLToPath(import.meta.url)),
        '..',
        'dist',
        'index.js',
      );
      if (existsSync(distEntry)) {
        const nodeProbe = spawnSync('node', ['-p', 'process.versions.node'], {
          encoding: 'utf8',
          stdio: ['ignore', 'pipe', 'pipe'],
          timeout: 15_000,
        });
        if (nodeProbe.status === 0) {
          const script = [
            `import { runBuiltinTlsAudit, runBuiltinPooledLoad } from ${JSON.stringify(pathToFileURL(distEntry).href)};`,
            `const ca = ${JSON.stringify(cert)};`,
            `const tls = await runBuiltinTlsAudit({ targetUrl: 'https://localhost:${lPort}/', allowLoopback: true, ca, timeoutMs: 8000, locale: 'en', lookupFn: async () => [{ address: '127.0.0.1', family: 4 }] });`,
            `const load = await runBuiltinPooledLoad({ targetUrl: 'https://localhost:${h2Port}/', pin: { hostname: 'localhost', address: '127.0.0.1', family: 4, isLoopback: true }, concurrency: 2, durationMs: 800, maxRequests: 8, ca, locale: 'en' });`,
            'process.stdout.write(JSON.stringify({ tlsStatus: tls.status, tls10: tls.tls10, tls11: tls.tls11, loadRunner: load.runnerUsed, loadOk: load.successCount }));',
          ].join('\n');
          const nodeRun = await runAsyncNodeEval(script);
          expect(nodeRun.status, nodeRun.stderr).toBe(0);
          const parsed = JSON.parse(nodeRun.stdout) as {
            tlsStatus: string;
            tls10: string;
            tls11: string;
            loadRunner: string;
            loadOk: number;
          };
          expect(parsed.tlsStatus).toBe('FAIL');
          expect(parsed.tls10).toBe('offered');
          expect(parsed.tls11).toBe('offered');
          expect(parsed.loadRunner).toBe('builtin-h2');
          expect(parsed.loadOk).toBe(8);
        }
      }

      // IPv6 [::1] 明文 h2c 压测 (验证 createConnection 不拼非法 http://::1:port)
      const h2cV6 = createH2PlainServer();
      h2cV6.on('stream', (stream: ServerHttp2Stream) => {
        stream.respond({ ':status': 200 });
        stream.end('h2c-v6');
      });
      const v6Bound = await new Promise<boolean>((res) => {
        h2cV6.once('error', () => res(false));
        h2cV6.listen(0, '::1', () => res(true));
      });
      if (v6Bound) {
        try {
          const v6Addr = h2cV6.address();
          const v6Port =
            v6Addr !== null && typeof v6Addr === 'object' ? v6Addr.port : 0;
          const v6Out = await runBuiltinPooledLoad({
            targetUrl: `http://[::1]:${v6Port}/`,
            pin: {
              hostname: '::1',
              address: '::1',
              family: 6,
              isLoopback: true,
            },
            preferProtocol: 'h2',
            concurrency: 2,
            durationMs: 800,
            maxRequests: 6,
            locale: 'en',
          });
          expect(v6Out.runnerUsed).toBe('builtin-h2');
          expect(v6Out.successCount).toBe(6);
        } finally {
          await new Promise<void>((res) => h2cV6.close(() => res()));
        }
      }
    } finally {
      await new Promise<void>((res) => legacySrv.close(() => res()));
      await new Promise<void>((res) => h2Srv.close(() => res()));
    }
  }, 30_000);

  test('短 durationMs 压测不因 400ms 截断误杀健康在途请求 (450ms 慢响应正常收口)', async () => {
    const slowSrv = createHttpServer(handleSlowLoadRequest);
    await new Promise<void>((res) => slowSrv.listen(0, '127.0.0.1', res));
    const addr = slowSrv.address();
    const port = addr !== null && typeof addr === 'object' ? addr.port : 0;
    try {
      const out = await runBuiltinPooledLoad({
        targetUrl: `http://127.0.0.1:${port}/`,
        pin: {
          hostname: '127.0.0.1',
          address: '127.0.0.1',
          family: 4,
          isLoopback: true,
        },
        concurrency: 2,
        durationMs: 300,
        maxRequests: 4,
        locale: 'en',
      });
      expect(out.errorCount).toBe(0);
      expect(out.successCount).toBeGreaterThanOrEqual(2);
    } finally {
      await new Promise<void>((res) => slowSrv.close(() => res()));
    }
  }, 15_000);
});
