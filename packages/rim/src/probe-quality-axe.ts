/**
 * 随包内置 `axe-core` 零额外安装可编程无障碍审计引擎 (`probe-quality-axe.ts`)。
 * - 与 `lighthouse-gate.ts` (ADR 0033) 同口径: 精确锁定 `axe-core@4.14.1` (0 生命周期脚本, 0 额外体积);
 * - 懒读取并内存缓存 `axe-core/axe.min.js`, 通过原生 Chrome CDP `Runtime.evaluate` 注入执行
 *   (天然穿透严格 `script-src 'self'` CSP, 无需 `@axe-core/cli`、chromedriver 或 Puppeteer);
 * - 支持在已有 `smoke` Chrome CDP 会话内零额外启动复用 (~85ms), 亦支持独立启动或离线桩注入。
 */
import { existsSync, readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';

import { CdpClient, waitForCdpPageWsUrl } from './cdp.ts';
import { launchChrome } from './chrome.ts';
import { RimError, isRimError } from './errors.ts';
import { type RimLocale, rimT, sanitizeLine } from './locale.ts';
import type {
  AxeViolationSummary,
  BuiltinAxeAuditResult,
  ChromeSession,
  ProbeFinding,
} from './types.ts';

export type { AxeViolationSummary, BuiltinAxeAuditResult };

/** 将随包 `axe-core` 无障碍审计结果映射为可豁免的 `ProbeFinding[]` */
export function appendBuiltinAxeFindings(
  axe: BuiltinAxeAuditResult,
  locale: RimLocale,
  findings: ProbeFinding[],
): void {
  if (axe.status === 'SKIP') {
    findings.push({
      id: 'quality:axe',
      probe: 'quality',
      status: 'SKIP',
      title:
        axe.reason ??
        rimT(
          locale,
          '内置 axe-core 无障碍审计已跳过',
          'Bundled axe-core accessibility audit skipped',
        ),
    });
    return;
  }
  if (axe.violations.length === 0) {
    const ver = axe.axeVersion ? ` ${axe.axeVersion}` : '';
    findings.push({
      id: 'quality:axe',
      probe: 'quality',
      status: 'PASS',
      title: rimT(
        locale,
        `内置 axe-core${ver} 无障碍审计通过 (0 项违规, ${axe.passCount} 项规则通过)`,
        `Bundled axe-core${ver} accessibility audit passed (0 violations, ${axe.passCount} rules passed)`,
      ),
      value: 0,
    });
    return;
  }
  for (const v of axe.violations) {
    const severe = v.impact === 'critical' || v.impact === 'serious';
    const targetHint =
      v.sampleTargets.length > 0
        ? `${v.nodeCount} node(s): ${v.sampleTargets.join(', ')}`
        : undefined;
    findings.push({
      id: v.id,
      probe: 'quality',
      status: severe ? 'FAIL' : 'WARN',
      title: `axe [${v.impact}] ${v.id}: ${v.help}`,
      ...(targetHint !== undefined ? { detail: targetHint } : {}),
      value: v.nodeCount,
    });
  }
}

export interface AxeRawPayload {
  readonly version?: unknown;
  readonly violations?: unknown;
  readonly incompleteCount?: unknown;
  readonly passCount?: unknown;
  readonly passedRuleIds?: unknown;
}

let cachedAxeSource: string | null = null;

/** 只读探测内置 `axe-core` 包版本与落盘路径 (供 `rim doctor` 使用) */
export function probeAxePackage(cwd: string = process.cwd()): {
  available: boolean;
  version: string | null;
  resolvedPath: string | null;
  error?: string;
} {
  const candidates: Array<() => string> = [
    () => createRequire(import.meta.url).resolve('axe-core/package.json'),
    () =>
      createRequire(join(resolve(cwd), 'package.json')).resolve(
        'axe-core/package.json',
      ),
  ];
  for (const probe of candidates) {
    try {
      const pkgPath = probe();
      if (!existsSync(pkgPath)) continue;
      const parsed = JSON.parse(readFileSync(pkgPath, 'utf8')) as {
        version?: unknown;
      };
      return {
        available: true,
        version: typeof parsed.version === 'string' ? parsed.version : null,
        resolvedPath: dirname(pkgPath),
      };
    } catch {
      // 尝试下一解析锚点
    }
  }
  return {
    available: false,
    version: null,
    resolvedPath: null,
    error: 'axe-core package could not be resolved',
  };
}

/** 懒加载并内存缓存随包 `axe-core/axe.min.js` 脚本源码 */
export function loadAxeSource(cwd: string, locale: RimLocale): string {
  if (cachedAxeSource !== null) return cachedAxeSource;
  const candidates: Array<() => string> = [
    () => createRequire(import.meta.url).resolve('axe-core/axe.min.js'),
    () =>
      createRequire(join(resolve(cwd), 'package.json')).resolve(
        'axe-core/axe.min.js',
      ),
  ];
  for (const probe of candidates) {
    try {
      const minPath = probe();
      if (!existsSync(minPath)) continue;
      cachedAxeSource = readFileSync(minPath, 'utf8');
      return cachedAxeSource;
    } catch {
      // 尝试下一解析锚点
    }
  }
  throw new RimError(
    'CDP_ERROR',
    rimT(
      locale,
      '未能加载随包 axe-core/axe.min.js 依赖, 请重新安装 @iyowei/rim-cli',
      'Failed to load bundled axe-core/axe.min.js; reinstall @iyowei/rim-cli',
    ),
  );
}

function normalizeImpact(raw: unknown): AxeViolationSummary['impact'] {
  if (
    raw === 'critical' ||
    raw === 'serious' ||
    raw === 'moderate' ||
    raw === 'minor'
  ) {
    return raw;
  }
  return 'unknown';
}

/** 纯函数: 将 `axe.run()` 精简原始返回归一化为强类型审计摘要 */
export function parseAxeRawResult(
  raw: AxeRawPayload | null | undefined,
  durationMs: number,
): BuiltinAxeAuditResult {
  const rawViolations = Array.isArray(raw?.violations) ? raw.violations : [];
  const violations: AxeViolationSummary[] = [];
  let hasSevere = false;

  for (const item of rawViolations) {
    if (item === null || typeof item !== 'object') continue;
    const rec = item as Record<string, unknown>;
    const id =
      sanitizeLine(String(rec.id ?? 'axe-violation')) || 'axe-violation';
    const impact = normalizeImpact(rec.impact);
    if (impact === 'critical' || impact === 'serious') hasSevere = true;
    const help = sanitizeLine(String(rec.help ?? rec.description ?? id));
    const helpUrl =
      typeof rec.helpUrl === 'string' && rec.helpUrl.trim() !== ''
        ? sanitizeLine(rec.helpUrl)
        : undefined;
    const nodeCount =
      typeof rec.nodeCount === 'number' && Number.isFinite(rec.nodeCount)
        ? Math.max(0, Math.round(rec.nodeCount))
        : 0;
    const sampleTargets = Array.isArray(rec.sampleTargets)
      ? rec.sampleTargets
          .map((t) => sanitizeLine(String(t ?? '')))
          .filter((t) => t !== '')
          .slice(0, 3)
      : [];
    violations.push({
      id,
      impact,
      help,
      ...(helpUrl !== undefined ? { helpUrl } : {}),
      nodeCount,
      sampleTargets,
    });
  }

  let status: 'PASS' | 'WARN' | 'FAIL' = 'PASS';
  if (hasSevere) status = 'FAIL';
  else if (violations.length > 0) status = 'WARN';

  const incompleteCount =
    typeof raw?.incompleteCount === 'number' &&
    Number.isFinite(raw.incompleteCount)
      ? Math.max(0, Math.round(raw.incompleteCount))
      : 0;
  const passCount =
    typeof raw?.passCount === 'number' && Number.isFinite(raw.passCount)
      ? Math.max(0, Math.round(raw.passCount))
      : 0;
  const passedRuleIds = Array.isArray(raw?.passedRuleIds)
    ? Array.from(
        new Set(
          raw.passedRuleIds
            .map((x) => sanitizeLine(String(x ?? '')).trim())
            .filter((x) => x !== ''),
        ),
      )
    : [];

  return {
    status,
    engine: 'bundled-axe-core',
    axeVersion:
      typeof raw?.version === 'string' ? sanitizeLine(raw.version) : null,
    violationCount: violations.length,
    incompleteCount,
    passCount,
    ...(passedRuleIds.length > 0 ? { passedRuleIds } : {}),
    violations,
    durationMs: Math.max(0, Math.round(durationMs)),
  };
}

/** 在已连接的原生 CDP 会话上注入并执行 `axe-core` 全量无障碍审计 */
export async function runAxeOnCdpClient(options: {
  readonly cdp: CdpClient;
  readonly cwd: string;
  readonly axeTags?: readonly string[];
  readonly timeoutMs: number;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
}): Promise<BuiltinAxeAuditResult> {
  const isAborted = (): boolean => options.signal?.aborted === true;
  if (isAborted()) {
    throw new RimError(
      'CANCELLED',
      rimT(options.locale, '无障碍审计已取消', 'Accessibility audit cancelled'),
    );
  }
  const startedAt = performance.now();
  const axeSource = loadAxeSource(options.cwd, options.locale);
  const evalTimeout = Math.max(2000, Math.min(options.timeoutMs, 25_000));

  // 经 DevTools Runtime.evaluate 注入可无视页面 script-src CSP 限制, 零页面脚本污染
  await options.cdp.send(
    'Runtime.evaluate',
    { expression: axeSource, silent: true },
    evalTimeout,
  );
  if (isAborted()) {
    throw new RimError(
      'CANCELLED',
      rimT(options.locale, '无障碍审计已取消', 'Accessibility audit cancelled'),
    );
  }

  const runOpts: Record<string, unknown> = {
    resultTypes: ['violations', 'incomplete', 'passes'],
  };
  if (options.axeTags !== undefined && options.axeTags.length > 0) {
    runOpts.runOnly = { type: 'tag', values: [...options.axeTags] };
  }

  const expr = `(async () => {
    if (typeof window.axe?.run !== 'function') {
      throw new Error('window.axe.run unavailable after injection');
    }
    const r = await window.axe.run(document, ${JSON.stringify(runOpts)});
    return {
      version: typeof window.axe.version === 'string' ? window.axe.version : null,
      incompleteCount: Array.isArray(r.incomplete) ? r.incomplete.length : 0,
      passCount: Array.isArray(r.passes) ? r.passes.length : 0,
      passedRuleIds: (Array.isArray(r.passes) ? r.passes : [])
        .map((p) => (typeof p?.id === 'string' ? p.id : ''))
        .filter(Boolean),
      violations: (Array.isArray(r.violations) ? r.violations : []).map((v) => ({
        id: v.id,
        impact: v.impact,
        help: v.help,
        helpUrl: v.helpUrl,
        nodeCount: Array.isArray(v.nodes) ? v.nodes.length : 0,
        sampleTargets: (Array.isArray(v.nodes) ? v.nodes : [])
          .slice(0, 3)
          .map((n) => (Array.isArray(n.target) ? n.target.join(' ') : String(n.target ?? '')))
          .filter(Boolean),
      })),
    };
  })()`;

  const raw = await options.cdp.evalValue<AxeRawPayload>(expr, evalTimeout);
  return parseAxeRawResult(raw, performance.now() - startedAt);
}

/** 独立启动无头 Chrome 执行随包 `axe-core` 审计 (支持离线测试注入 `axeRunner`) */
export async function runBuiltinAxeAudit(options: {
  readonly targetUrl: string;
  readonly chromePath: string | null;
  readonly cwd: string;
  readonly axeTags?: readonly string[];
  readonly timeoutMs: number;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
  readonly launchChromeFn?: (input: {
    chromePath: string;
    coldGpu: boolean;
    timeoutMs: number;
    locale: RimLocale;
    extraFlags?: readonly string[];
    signal?: AbortSignal;
  }) => Promise<ChromeSession>;
  readonly axeRunner?: (input: {
    targetUrl: string;
    axeTags?: readonly string[];
    timeoutMs: number;
    locale: RimLocale;
    signal?: AbortSignal;
  }) => Promise<BuiltinAxeAuditResult>;
}): Promise<BuiltinAxeAuditResult> {
  const startedAt = performance.now();
  if (options.axeRunner !== undefined) {
    return await options.axeRunner({
      targetUrl: options.targetUrl,
      axeTags: options.axeTags,
      timeoutMs: options.timeoutMs,
      locale: options.locale,
      signal: options.signal,
    });
  }
  if (options.chromePath === null || options.chromePath === '') {
    return {
      status: 'SKIP',
      engine: 'bundled-axe-core',
      violationCount: 0,
      incompleteCount: 0,
      passCount: 0,
      violations: [],
      durationMs: 0,
      reason: rimT(
        options.locale,
        '未检测到本机 Chrome, 跳过内置 axe-core 无障碍审计',
        'Chrome not detected; skipping bundled axe-core accessibility audit',
      ),
    };
  }

  const launcher = options.launchChromeFn ?? launchChrome;
  const session = await launcher({
    chromePath: options.chromePath,
    coldGpu: false,
    timeoutMs: options.timeoutMs,
    locale: options.locale,
    signal: options.signal,
  });
  let cdp: CdpClient | null = null;
  try {
    const wsUrl = await waitForCdpPageWsUrl({
      debugPort: session.port,
      timeoutMs: options.timeoutMs,
      locale: options.locale,
      signal: options.signal,
    });
    cdp = await CdpClient.connect(wsUrl, options.timeoutMs, options.signal);
    await cdp.send('Page.enable');
    await cdp.send('Runtime.enable');
    await cdp.send('Page.navigate', { url: options.targetUrl });
    await cdp.waitUntil(
      "document.readyState === 'complete'",
      rimT(options.locale, '页面加载完成', 'document.readyState === complete'),
      Math.min(options.timeoutMs, 15_000),
      options.signal,
    );
    return await runAxeOnCdpClient({
      cdp,
      cwd: options.cwd,
      axeTags: options.axeTags,
      timeoutMs: options.timeoutMs,
      locale: options.locale,
      signal: options.signal,
    });
  } catch (error) {
    if (isRimError(error) && error.code === 'CANCELLED') throw error;
    return {
      status: 'SKIP',
      engine: 'bundled-axe-core',
      violationCount: 0,
      incompleteCount: 0,
      passCount: 0,
      violations: [],
      durationMs: Math.max(0, Math.round(performance.now() - startedAt)),
      reason: sanitizeLine(
        error instanceof Error ? error.message : String(error),
      ),
    };
  } finally {
    cdp?.close();
    await session.cleanup();
  }
}
