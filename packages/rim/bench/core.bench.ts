/**
 * `@iyowei/rim` 核心热路径微基准 (`core.bench.ts`, 支持 Bun 与 Node.js 双运行时):
 * 覆盖 HTTP 头与 CSP3 解析、HTML 预加载/链接/锚点扫描、并发裁定聚合、大 JSONL 基线 diff、
 * sanitizeLine / escapeHtml、终端表格渲染与 CLI 冷启动。
 */
import { spawnSync } from 'node:child_process';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

import { renderGateReport } from '../../rim-cli/src/render.ts';
import {
  type BaselineEntry,
  type ProbeResult,
  type RimReport,
  auditSecurityHeaders,
  computeBaselineDiff,
  escapeHtml,
  evaluateGateVerdict,
  evaluateTlsAuditResult,
  parseAxeRawResult,
  parseBaselineJsonl,
  parseCsp,
  parseSrcsetUrls,
  renderHtmlReport,
  sanitizeLine,
  scanHtmlResources,
} from '../src/index.ts';

export interface BenchSample {
  readonly case: string;
  readonly name: string;
  readonly iterations: number;
  readonly minMs: number;
  readonly medianMs: number;
  readonly p95Ms: number;
  readonly opsPerSec: number;
  readonly size: number;
}

function measure(
  caseName: string,
  name: string,
  iterations: number,
  size: number,
  fn: () => void,
  warmup = 5,
): BenchSample {
  for (let i = 0; i < warmup; i += 1) fn();
  const samples: number[] = [];
  for (let i = 0; i < iterations; i += 1) {
    const t0 = performance.now();
    fn();
    samples.push(performance.now() - t0);
  }
  const sorted = [...samples].sort((a, b) => a - b);
  const minMs = sorted[0] ?? 0;
  const medianMs = sorted[Math.floor(sorted.length / 2)] ?? 0;
  const p95Ms =
    sorted[Math.min(sorted.length - 1, Math.ceil(sorted.length * 0.95) - 1)] ??
    medianMs;
  const opsPerSec =
    medianMs > 0 ? Math.round((size / (medianMs / 1000)) * 10) / 10 : 0;
  return {
    case: caseName,
    name,
    iterations,
    minMs: Math.round(minMs * 1000) / 1000,
    medianMs: Math.round(medianMs * 1000) / 1000,
    p95Ms: Math.round(p95Ms * 1000) / 1000,
    opsPerSec,
    size,
  };
}

function buildSampleHtml(): string {
  const links = Array.from(
    { length: 60 },
    (_, i) =>
      `<a href="/section-${i}#heading-${i}">Section ${i}</a><h2 id="heading-${i}">Heading ${i}</h2>`,
  ).join('\n');
  return `<!doctype html><html lang="zh-CN"><head>
    <link rel="preload" href="./assets/engine.a1b2c3d4.js" as="script">
    <link rel="preload" href="./assets/winter.e5f6a7b8.wasm" as="fetch">
    <link rel="stylesheet" href="/assets/main.12345678.css">
    <script>const decoy = '<a href="/not-a-link">fake</a>';</script>
  </head><body>${links}<img src="/assets/hero.webp" alt="hero"></body></html>`;
}

function buildLargeJsonl(count: number): string {
  const lines: string[] = [];
  for (let i = 0; i < count; i += 1) {
    const entry: BaselineEntry = {
      schemaVersion: 1,
      timestamp: `2026-12-06T00:${String(Math.floor(i / 60) % 60).padStart(2, '0')}:${String(i % 60).padStart(2, '0')}.000Z`,
      targetUrl: 'https://qipao.world/',
      host: 'qipao.world',
      preset: 'ci',
      passed: true,
      metrics: {
        htmlBrBytes: 4100 + (i % 80),
        totalCriticalBrBytes: 13100 + (i % 50),
        ttfbMs: 25 + (i % 15),
        mobile: {
          performance: 99,
          accessibility: 92,
          bestPractices: 100,
          seo: 100,
          longTasks: 0,
          tbtMs: 0,
          cls: 0,
        },
        desktop: {
          performance: 100,
          accessibility: 92,
          bestPractices: 100,
          seo: 100,
          longTasks: 0,
          tbtMs: 0,
          cls: 0,
        },
      },
    };
    lines.push(JSON.stringify(entry));
  }
  return `${lines.join('\n')}\n`;
}

function buildSampleReport(): RimReport {
  const probes: ProbeResult[] = [
    {
      id: 'proto',
      status: 'PASS',
      durationMs: 32,
      metrics: {
        htmlBrBytes: 4181,
        htmlGzipBytes: 4820,
        htmlRawBytes: 12900,
        totalCriticalBrBytes: 13153,
        ttfbMs: 18,
      },
      findings: [
        {
          id: 'proto:status',
          probe: 'proto',
          status: 'PASS',
          title: 'HTTP 200 OK',
        },
        {
          id: 'proto:etag-304',
          probe: 'proto',
          status: 'PASS',
          title: '304 Not Modified',
        },
      ],
      evidence: {},
    },
    {
      id: 'sec',
      status: 'PASS',
      durationMs: 2,
      metrics: { hasCsp: true, warnings: 0, failures: 0 },
      findings: [
        {
          id: 'sec:csp-script-inline-safe',
          probe: 'sec',
          status: 'PASS',
          title: 'CSP ok',
        },
      ],
      evidence: {},
    },
    {
      id: 'perf',
      status: 'PASS',
      durationMs: 4200,
      metrics: { mobilePerf: 99, desktopPerf: 100 },
      findings: [
        {
          id: 'meta-viewport',
          probe: 'perf',
          status: 'WAIVED',
          title: 'Viewport zoom disabled',
          waiverReason: 'Locked per product spec',
        },
      ],
      evidence: {},
    },
  ];
  const verdict = evaluateGateVerdict({
    strict: true,
    thresholds: {
      performance: 98,
      accessibility: 92,
      bestPractices: 100,
      seo: 100,
      maxLongTasks: 0,
    },
    probes,
    http: { status: 'pass', routes: [], elapsedMs: 32 },
    lighthouseStatus: 'pass',
    lighthouseSummaries: [],
    smoke: {
      status: 'disabled',
      mode: 'disabled',
      pageExceptions: [],
      consoleErrors: [],
      failedRequests: [],
      steps: [],
      elapsedMs: 0,
    },
    locale: 'en',
  });
  const benchThresholds = {
    performance: 98,
    accessibility: 92,
    bestPractices: 100,
    seo: 100,
    maxLongTasks: 0,
  };
  return {
    targetUrl: 'https://qipao.world/',
    routes: ['/'],
    preset: 'ci',
    siteProfile: 'landing',
    devices: ['mobile', 'desktop'],
    bridge: { mode: 'url', detail: 'https://qipao.world/' },
    configPath: null,
    runtime: {
      name: 'bun',
      version: '1.4.5',
      platform: 'darwin',
      arch: 'arm64',
      profile: 'landing',
    },
    strict: true,
    passed: true,
    thresholds: benchThresholds,
    deviceThresholds: { mobile: benchThresholds, desktop: benchThresholds },
    probes,
    disabledProbes: ['quality', 'load'],
    http: { status: 'pass', routes: [], elapsedMs: 32 },
    lighthouse: { status: 'pass', summaries: [] },
    smoke: {
      status: 'disabled',
      mode: 'disabled',
      pageExceptions: [],
      consoleErrors: [],
      failedRequests: [],
      steps: [],
      elapsedMs: 0,
    },
    verdict,
    elapsedMs: 4234,
  };
}

/** 运行全部核心热路径微基准 (可选 quick 跳过子进程冷启动采样) */
export function runCoreBench(
  options: {
    readonly quick?: boolean;
    readonly caseFilter?: string;
  } = {},
): BenchSample[] {
  const samples: BenchSample[] = [];
  const want = (name: string): boolean =>
    options.caseFilter === undefined ||
    name === options.caseFilter ||
    name.startsWith(options.caseFilter);

  const cspRaw =
    "default-src 'none'; script-src 'self' 'wasm-unsafe-eval' 'sha256-abcdef0123456789=' 'sha256-fedcba9876543210='; style-src 'self' 'sha256-112233445566='; connect-src 'self'; img-src 'self' data: blob:; object-src 'none'; base-uri 'none'; frame-ancestors 'none'";
  const sampleHeaders: Record<string, string> = {
    'content-security-policy': cspRaw,
    'strict-transport-security': 'max-age=31536000; includeSubDomains; preload',
    'x-content-type-options': 'nosniff',
    'x-frame-options': 'DENY',
    'referrer-policy': 'no-referrer',
    'cross-origin-opener-policy': 'same-origin',
    'permissions-policy': 'camera=(), microphone=(), geolocation=()',
  };

  if (want('csp-sec')) {
    samples.push(
      measure('csp-sec', 'parse+audit x500', 20, 500, () => {
        for (let i = 0; i < 500; i += 1) {
          parseCsp(cspRaw);
          auditSecurityHeaders({
            targetUrl: 'https://qipao.world/',
            headers: sampleHeaders,
            locale: 'en',
          });
        }
      }),
    );
  }

  const sampleHtml = buildSampleHtml();
  const sampleLinks = [
    '</assets/engine.a1b2c3d4.js>; rel=preload; as=script, </assets/winter.e5f6a7b8.wasm>; rel=preload; as=fetch',
  ];
  if (want('html-scan')) {
    samples.push(
      measure('html-scan', 'scanHtml+srcset x200', 20, 200, () => {
        for (let i = 0; i < 200; i += 1) {
          scanHtmlResources(sampleHtml, 'https://qipao.world/', sampleLinks);
          parseSrcsetUrls(
            '/cdn/w_400,f_auto/a.webp 400w, /cdn/w_800,f_auto/b.webp 800w, /c.webp 2x',
          );
        }
      }),
    );
  }

  if (want('tls-axe-eval')) {
    const sampleAxe = {
      version: '4.14.1',
      passCount: 42,
      incompleteCount: 0,
      violations: [
        {
          id: 'color-contrast',
          impact: 'serious',
          help: 'Ensure contrast meets WCAG 2 AA',
          nodeCount: 2,
          sampleTargets: ['main p.muted'],
        },
      ],
    };
    samples.push(
      measure('tls-axe-eval', 'tlsEval+axeParse x2000', 20, 2000, () => {
        for (let i = 0; i < 1000; i += 1) {
          evaluateTlsAuditResult({
            tls13: 'offered',
            tls12: 'offered',
            tls11: 'rejected',
            tls10: 'rejected',
            negotiatedCipher: 'TLS_AES_256_GCM_SHA384',
          });
          parseAxeRawResult(sampleAxe, 85);
        }
      }),
    );
  }

  const largeJsonl = buildLargeJsonl(1000);
  if (want('baseline-diff')) {
    samples.push(
      measure('baseline-diff', '1000 jsonl + diff', 15, 1000, () => {
        const entries = parseBaselineJsonl(largeJsonl);
        computeBaselineDiff(
          entries[entries.length - 2]!,
          entries[entries.length - 1]!,
        );
      }),
    );
  }

  const cleanText =
    'https://qipao.world/assets/engine.a1b2c3d4.js — normal line';
  const dirtyText =
    '\u001b]0;title\u0007\u001b[1;31merror\u001b[0m\u009b32m<script>alert(1)</script>\r\n';
  if (want('sanitize-xss')) {
    samples.push(
      measure('sanitize-xss', 'clean+dirty x2000', 20, 2000, () => {
        for (let i = 0; i < 1000; i += 1) {
          sanitizeLine(cleanText);
          sanitizeLine(dirtyText);
          escapeHtml(cleanText);
          escapeHtml(dirtyText);
        }
      }),
    );
  }

  const sampleReport = buildSampleReport();
  if (want('verdict-render')) {
    samples.push(
      measure('verdict-render', 'verdict+term+html x100', 15, 100, () => {
        for (let i = 0; i < 100; i += 1) {
          evaluateGateVerdict({
            strict: true,
            thresholds: sampleReport.thresholds,
            probes: sampleReport.probes,
            disabledProbes: sampleReport.disabledProbes,
            http: sampleReport.http,
            lighthouseStatus: 'disabled',
            lighthouseSummaries: [],
            smoke: sampleReport.smoke,
            locale: 'en',
          });
          renderGateReport(sampleReport, {
            color: false,
            json: false,
            locale: 'en',
          });
          renderHtmlReport(sampleReport, 'en');
        }
      }),
    );
  }

  if (options.quick !== true && want('cli-cold-start')) {
    const cliEntry = resolve(
      dirname(fileURLToPath(import.meta.url)),
      '..',
      '..',
      'rim-cli',
      'dist',
      'cli.js',
    );
    samples.push(
      measure(
        'cli-cold-start',
        'dist/cli.js --version',
        7,
        1,
        () => {
          spawnSync(process.execPath, [cliEntry, '--version'], {
            stdio: ['ignore', 'ignore', 'ignore'],
            timeout: 20_000,
          });
        },
        2,
      ),
    );
  }

  return samples;
}

export const BENCH_ROOT = dirname(fileURLToPath(import.meta.url));
export const RESULTS_FILE = join(BENCH_ROOT, 'results', 'bench.jsonl');
