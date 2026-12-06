/**
 * 进程内懒加载可编程 Lighthouse 审计引擎 (`lighthouse-gate.ts`, ADR 0033)。
 * - 零全局前置安装: 随包锁定 `lighthouse@13.7.0`, 仅在运行审计时动态 `import('lighthouse')` 并缓存;
 * - LHR 配置构造与零拷贝摘要提取委托给 `lighthouse-extract.ts`;
 * - 测试与集成方可通过 `deps.lighthouseRunner` 完全离线注入。
 */
import { existsSync, readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

import { SiteGateError } from './errors.ts';
import {
  LIGHTHOUSE_CATEGORIES,
  buildLighthouseConfig,
  extractLighthouseSummary,
  toRouteReportSlug,
} from './lighthouse-extract.ts';
import { type SiteGateLocale, sanitizeLine, sgT } from './locale.ts';
import { writeTextFile } from './runtime.ts';
import type {
  LighthousePreset,
  LighthousePresetSummary,
  LighthouseRunnerInput,
  LighthouseRunnerOutput,
  WaiverRule,
} from './types.ts';

export { buildLighthouseConfig, extractLighthouseSummary, toRouteReportSlug };

type ProgrammaticLighthouseFn = (
  url: string,
  flags?: Record<string, unknown>,
  config?: Record<string, unknown>,
) => Promise<
  | {
      lhr: Record<string, unknown>;
      report: string | string[];
    }
  | undefined
>;

let cachedLighthouseFn: ProgrammaticLighthouseFn | null = null;

/** 探测内置/项目可编程 lighthouse 包版本与落盘路径 (供 `site-gate doctor` 只读体检) */
export function probeLighthousePackage(cwd: string = process.cwd()): {
  available: boolean;
  version: string | null;
  resolvedPath: string | null;
  error?: string;
} {
  const candidates: Array<() => string> = [
    () => createRequire(import.meta.url).resolve('lighthouse/package.json'),
    () =>
      createRequire(join(resolve(cwd), 'package.json')).resolve(
        'lighthouse/package.json',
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
      // 尝试下一个解析锚点
    }
  }
  return {
    available: false,
    version: null,
    resolvedPath: null,
    error: 'lighthouse package could not be resolved',
  };
}

/** 懒加载并缓存官方可编程 `lighthouse` 模块 (同进程多档位仅加载 1 次) */
export async function loadLighthouseFn(
  cwd: string,
  locale: SiteGateLocale,
): Promise<ProgrammaticLighthouseFn> {
  if (cachedLighthouseFn !== null) return cachedLighthouseFn;

  try {
    const mod = (await import('lighthouse')) as {
      default?: ProgrammaticLighthouseFn;
    };
    if (typeof mod.default === 'function') {
      cachedLighthouseFn = mod.default;
      return cachedLighthouseFn;
    }
  } catch {
    // 回退到工作区/调用目录 node_modules 解析
  }

  try {
    const req = createRequire(join(resolve(cwd), 'package.json'));
    const entryPath = req.resolve('lighthouse');
    const mod = (await import(pathToFileURL(entryPath).href)) as {
      default?: ProgrammaticLighthouseFn;
    };
    if (typeof mod.default === 'function') {
      cachedLighthouseFn = mod.default;
      return cachedLighthouseFn;
    }
  } catch (error) {
    throw new SiteGateError(
      'LIGHTHOUSE_UNAVAILABLE',
      sgT(
        locale,
        `未能加载可编程 lighthouse 依赖包, 请重新安装 @iyowei/site-gate-cli (${sanitizeLine(error instanceof Error ? error.message : String(error))})`,
        `Failed to load programmatic lighthouse dependency; reinstall @iyowei/site-gate-cli (${sanitizeLine(error instanceof Error ? error.message : String(error))})`,
      ),
      undefined,
      error,
    );
  }

  throw new SiteGateError(
    'LIGHTHOUSE_UNAVAILABLE',
    sgT(
      locale,
      '加载到的 lighthouse 模块缺少默认导出函数',
      'Loaded lighthouse module is missing its default runner export',
    ),
  );
}

/** 默认进程内可编程 Lighthouse 执行器 */
export async function defaultLighthouseRunner(
  input: LighthouseRunnerInput,
  cwd: string,
): Promise<LighthouseRunnerOutput> {
  const lighthouse = await loadLighthouseFn(cwd, input.locale);
  const result = await lighthouse(
    input.url,
    {
      port: input.port,
      output: input.writeReports ? ['html', 'json'] : ['json'],
      logLevel: 'error',
      locale: input.locale,
      onlyCategories: [...LIGHTHOUSE_CATEGORIES],
    },
    buildLighthouseConfig(input.preset, input.cpuSlowdown),
  );
  if (result === undefined || result.lhr === undefined) {
    throw new SiteGateError(
      'LIGHTHOUSE_FAILED',
      sgT(
        input.locale,
        `Lighthouse (${input.preset}) 未返回有效结果`,
        `Lighthouse (${input.preset}) did not return a valid result`,
      ),
    );
  }
  const reports = Array.isArray(result.report)
    ? result.report
    : [result.report];
  return {
    lhr: result.lhr,
    ...(input.writeReports && typeof reports[0] === 'string'
      ? { htmlReport: reports[0] }
      : {}),
    ...(input.writeReports && typeof reports[1] === 'string'
      ? { jsonReport: reports[1] }
      : {}),
  };
}

async function raceWithAbort<T>(
  promise: Promise<T>,
  signal: AbortSignal | undefined,
  locale: SiteGateLocale,
): Promise<T> {
  if (signal === undefined) return await promise;
  if (signal.aborted) {
    throw new SiteGateError(
      'CANCELLED',
      sgT(locale, 'Lighthouse 审计已取消', 'Lighthouse audit cancelled'),
    );
  }
  let onAbort: (() => void) | undefined;
  const abortPromise = new Promise<never>((_resolve, reject) => {
    onAbort = () => {
      reject(
        new SiteGateError(
          'CANCELLED',
          sgT(locale, 'Lighthouse 审计已取消', 'Lighthouse audit cancelled'),
        ),
      );
    };
    signal.addEventListener('abort', onAbort, { once: true });
  });
  try {
    return await Promise.race([promise, abortPromise]);
  } finally {
    if (onAbort !== undefined) {
      signal.removeEventListener('abort', onAbort);
    }
  }
}

/** 执行单个档位 Lighthouse 审计并按需写入 HTML/JSON 报告 */
export async function runLighthousePresetAudit(options: {
  url: string;
  route?: string;
  multiRoute?: boolean;
  port: number;
  preset: LighthousePreset;
  cpuSlowdown: number | null;
  outDir: string;
  writeReports: boolean;
  cwd: string;
  locale: SiteGateLocale;
  waivers?: readonly WaiverRule[];
  signal?: AbortSignal;
  runner?: (input: LighthouseRunnerInput) => Promise<LighthouseRunnerOutput>;
}): Promise<LighthousePresetSummary> {
  const startedAt = performance.now();
  const runInput: LighthouseRunnerInput = {
    url: options.url,
    port: options.port,
    preset: options.preset,
    locale: options.locale,
    cpuSlowdown: options.cpuSlowdown,
    writeReports: options.writeReports,
    signal: options.signal,
  };

  const outPromise =
    options.runner !== undefined
      ? options.runner(runInput)
      : defaultLighthouseRunner(runInput, options.cwd);
  const out = await raceWithAbort(outPromise, options.signal, options.locale);

  let htmlPath: string | undefined;
  let jsonPath: string | undefined;
  if (options.writeReports) {
    const absOutDir = resolve(options.cwd, options.outDir);
    const slugPart =
      options.multiRoute === true &&
      options.route !== undefined &&
      options.route !== '/'
        ? `${toRouteReportSlug(options.route)}-`
        : '';
    if (out.htmlReport !== undefined) {
      htmlPath = join(absOutDir, `report-${slugPart}${options.preset}.html`);
      await writeTextFile(htmlPath, out.htmlReport);
    }
    if (out.jsonReport !== undefined) {
      jsonPath = join(absOutDir, `report-${slugPart}${options.preset}.json`);
      await writeTextFile(jsonPath, out.jsonReport);
    }
  }

  const elapsedMs = Math.max(0, Math.round(performance.now() - startedAt));
  return extractLighthouseSummary({
    lhr: out.lhr,
    preset: options.preset,
    route: options.route,
    url: options.url,
    elapsedMs,
    htmlPath,
    jsonPath,
    waivers: options.waivers,
  });
}
