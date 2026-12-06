/**
 * 按域名管理历史水位线与回归 Delta 对比 (`baseline.ts`):
 * - 存储路径: `~/.cache/rim/<safe-host-slug>/history.jsonl` (遵循 XDG_CACHE_HOME / HOME / USERPROFILE 隔离);
 * - 强制经 `toSafeHostSlug` + `realpathSync` + `isPathWithinRoot` 防符号链接与路径穿越;
 * - 纯函数 `parseBaselineJsonl` 与 `computeBaselineDiff` 支持大日志零副作用快速对比。
 */
import {
  appendFileSync,
  existsSync,
  lstatSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  realpathSync,
  writeFileSync,
} from 'node:fs';
import { homedir } from 'node:os';
import { join, resolve } from 'node:path';

import { RimError } from './errors.ts';
import { resolveGitHeadCommit } from './git-commit.ts';
import { type RimLocale, rimT } from './locale.ts';
import { isPathWithinRoot } from './runtime.ts';
import { toSafeHostSlug } from './security.ts';
import type {
  BaselineDeltaItem,
  BaselineDeviceMetrics,
  BaselineDiffResult,
  BaselineEntry,
  RimReport,
} from './types.ts';

export { resolveGitHeadCommit };

/** 解析基线缓存根目录 (优先显式指定 > XDG_CACHE_HOME > ~/.cache/rim) */
export function resolveBaselineCacheRoot(
  options: {
    readonly cacheDir?: string;
    readonly env?: NodeJS.ProcessEnv;
  } = {},
): string {
  if (options.cacheDir !== undefined && options.cacheDir.trim() !== '') {
    return resolve(options.cacheDir.trim());
  }
  const env = options.env ?? process.env;
  const xdgCache = env.XDG_CACHE_HOME?.trim() || '';
  if (xdgCache !== '') {
    return join(resolve(xdgCache), 'rim');
  }
  const home = env.HOME?.trim() || env.USERPROFILE?.trim() || homedir();
  return join(resolve(home), '.cache', 'rim');
}

function resolveSafeHostFile(options: {
  readonly hostOrUrl: string;
  readonly cacheDir?: string;
  readonly env?: NodeJS.ProcessEnv;
  readonly createDir?: boolean;
  readonly locale?: RimLocale;
}): {
  readonly root: string;
  readonly slug: string;
  readonly filePath: string;
} {
  const locale = options.locale ?? 'zh';
  const root = resolveBaselineCacheRoot(options);
  if (options.createDir === true) {
    mkdirSync(root, { recursive: true });
  }
  const slug = toSafeHostSlug(options.hostOrUrl);
  const hostDir = join(root, slug);

  if (existsSync(root)) {
    const realRoot = (realpathSync.native ?? realpathSync)(root);
    let hostDirLstat: ReturnType<typeof lstatSync> | null = null;
    try {
      hostDirLstat = lstatSync(hostDir);
    } catch {
      hostDirLstat = null;
    }
    if (hostDirLstat !== null) {
      if (hostDirLstat.isSymbolicLink() && !existsSync(hostDir)) {
        throw new RimError(
          'BASELINE_ERROR',
          rimT(
            locale,
            `安全拦截: 基线目录为悬空符号链接 (${slug})`,
            `Security error: baseline directory is a dangling symlink (${slug})`,
          ),
        );
      }
      const realHost = (realpathSync.native ?? realpathSync)(hostDir);
      if (!isPathWithinRoot(realRoot, realHost)) {
        throw new RimError(
          'BASELINE_ERROR',
          rimT(
            locale,
            `安全拦截: 基线目录符号链接逃出缓存根 (${slug})`,
            `Security error: baseline directory symlink escapes cache root (${slug})`,
          ),
        );
      }
    } else if (options.createDir === true) {
      mkdirSync(hostDir, { recursive: true });
    }

    const filePath = join(hostDir, 'history.jsonl');
    let fileLstat: ReturnType<typeof lstatSync> | null = null;
    try {
      fileLstat = lstatSync(filePath);
    } catch {
      fileLstat = null;
    }
    if (fileLstat !== null) {
      if (fileLstat.isSymbolicLink() && !existsSync(filePath)) {
        throw new RimError(
          'BASELINE_ERROR',
          rimT(
            locale,
            `安全拦截: 基线历史文件为悬空符号链接 (${slug})`,
            `Security error: baseline history file is a dangling symlink (${slug})`,
          ),
        );
      }
      const realFile = (realpathSync.native ?? realpathSync)(filePath);
      if (!isPathWithinRoot(realRoot, realFile)) {
        throw new RimError(
          'BASELINE_ERROR',
          rimT(
            locale,
            `安全拦截: 基线历史文件符号链接逃出缓存根 (${slug})`,
            `Security error: baseline history file symlink escapes cache root (${slug})`,
          ),
        );
      }
    }
    return { root: realRoot, slug, filePath };
  }
  return { root, slug, filePath: join(hostDir, 'history.jsonl') };
}

/** 解析 JSONL 基线文本为条目数组 (容忍空行与尾随损坏行, 零 split 整表数组分配) */
export function parseBaselineJsonl(text: string): BaselineEntry[] {
  const out: BaselineEntry[] = [];
  const len = text.length;
  let pos = 0;
  while (pos < len) {
    let nl = text.indexOf('\n', pos);
    if (nl === -1) nl = len;
    const trimmed = text.slice(pos, nl).trim();
    pos = nl + 1;
    if (trimmed === '') continue;
    try {
      const parsed = JSON.parse(trimmed) as Partial<BaselineEntry>;
      if (
        parsed !== null &&
        typeof parsed === 'object' &&
        typeof parsed.timestamp === 'string' &&
        typeof parsed.host === 'string' &&
        parsed.metrics !== undefined &&
        typeof parsed.metrics === 'object'
      ) {
        out.push(parsed as BaselineEntry);
      }
    } catch {
      // 跳过单行损坏记录
    }
  }
  return out;
}

/** 从一次完整 `RimReport` 提炼紧凑的 `BaselineEntry` */
export function extractBaselineEntry(
  report: RimReport,
  timestamp: string = new Date().toISOString(),
  hostOverride?: string,
  gitCommit?: string | null,
): BaselineEntry {
  const protoProbe = report.probes.find((p) => p.id === 'proto');
  const secProbe = report.probes.find((p) => p.id === 'sec');
  const loadProbe = report.probes.find((p) => p.id === 'load');
  const mobileSum = report.lighthouse.summaries.find(
    (s) => s.preset === 'mobile',
  );
  const desktopSum = report.lighthouse.summaries.find(
    (s) => s.preset === 'desktop',
  );

  const toDev = (s: typeof mobileSum): BaselineDeviceMetrics | undefined =>
    s === undefined
      ? undefined
      : {
          performance: s.scores.performance ?? null,
          accessibility: s.scores.accessibility ?? null,
          bestPractices: s.scores['best-practices'] ?? null,
          seo: s.scores.seo ?? null,
          longTasks: s.longTasks.length,
          tbtMs: s.metrics.tbtMs,
          cls: s.metrics.clsValue,
        };

  const numOrNull = (v: unknown): number | null =>
    typeof v === 'number' && Number.isFinite(v) ? v : null;

  const mobile = toDev(mobileSum);
  const desktop = toDev(desktopSum);

  return {
    schemaVersion: 1,
    timestamp,
    targetUrl: report.targetUrl,
    host: toSafeHostSlug(
      hostOverride !== undefined && hostOverride.trim() !== ''
        ? hostOverride
        : report.targetUrl,
    ),
    preset: report.preset,
    passed: report.passed,
    ...(gitCommit !== undefined && gitCommit !== null && gitCommit !== ''
      ? { gitCommit }
      : {}),
    runtime: report.runtime,
    metrics: {
      ...(protoProbe !== undefined
        ? {
            htmlBrBytes: numOrNull(protoProbe.metrics.htmlBrBytes),
            totalCriticalBrBytes: numOrNull(
              protoProbe.metrics.totalCriticalBrBytes,
            ),
            ttfbMs: numOrNull(protoProbe.metrics.ttfbMs),
          }
        : {}),
      ...(mobile !== undefined ? { mobile } : {}),
      ...(desktop !== undefined ? { desktop } : {}),
      ...(secProbe !== undefined
        ? {
            secWarnings: numOrNull(secProbe.metrics.warnings) ?? 0,
            secFailures: numOrNull(secProbe.metrics.failures) ?? 0,
          }
        : {}),
      ...(loadProbe !== undefined && loadProbe.status !== 'SKIP'
        ? {
            loadRps: numOrNull(loadProbe.metrics.rps),
            loadP95Ms: numOrNull(loadProbe.metrics.p95Ms),
          }
        : {}),
    },
  };
}

/** 追加保存单条基线记录到 `~/.cache/rim/<safe-host-slug>/history.jsonl` */
export function saveBaselineEntry(
  entry: BaselineEntry,
  options: {
    readonly cacheDir?: string;
    readonly env?: NodeJS.ProcessEnv;
    readonly locale?: RimLocale;
  } = {},
): string {
  const { filePath } = resolveSafeHostFile({
    hostOrUrl: entry.host || entry.targetUrl,
    cacheDir: options.cacheDir,
    env: options.env,
    createDir: true,
    locale: options.locale,
  });
  appendFileSync(filePath, `${JSON.stringify(entry)}\n`, 'utf8');
  return filePath;
}

/** 读取指定域名或 URL 的历史基线列表 (按时间升序) */
export function loadBaselineHistory(
  hostOrUrl: string,
  options: {
    readonly cacheDir?: string;
    readonly env?: NodeJS.ProcessEnv;
    readonly locale?: RimLocale;
  } = {},
): BaselineEntry[] {
  const { filePath } = resolveSafeHostFile({
    hostOrUrl,
    cacheDir: options.cacheDir,
    env: options.env,
    createDir: false,
    locale: options.locale,
  });
  if (!existsSync(filePath)) return [];
  return parseBaselineJsonl(readFileSync(filePath, 'utf8'));
}

function pushDelta(
  deltas: BaselineDeltaItem[],
  metric: string,
  before: number | null | undefined,
  after: number | null | undefined,
  unit: string,
  higherIsBetter: boolean,
): void {
  const b = before ?? null;
  const a = after ?? null;
  if (b === null && a === null) return;
  if (b === null || a === null) {
    deltas.push({
      metric,
      before: b,
      after: a,
      delta: null,
      unit,
      direction: 'unchanged',
    });
    return;
  }
  const diff = Math.round((a - b) * 1000) / 1000;
  let direction: BaselineDeltaItem['direction'] = 'unchanged';
  if (diff !== 0) {
    const good = higherIsBetter ? diff > 0 : diff < 0;
    direction = good ? 'improved' : 'regressed';
  }
  deltas.push({ metric, before: b, after: a, delta: diff, unit, direction });
}

/** 计算两次基线之间的指标 Delta (纯函数, 自动识别上升为改善还是回归) */
export function computeBaselineDiff(
  previous: BaselineEntry | null,
  current: BaselineEntry,
): BaselineDiffResult {
  const deltas: BaselineDeltaItem[] = [];
  const pm = previous?.metrics;
  const cm = current.metrics;

  pushDelta(deltas, 'htmlBrBytes', pm?.htmlBrBytes, cm.htmlBrBytes, 'B', false);
  pushDelta(
    deltas,
    'totalCriticalBrBytes',
    pm?.totalCriticalBrBytes,
    cm.totalCriticalBrBytes,
    'B',
    false,
  );
  pushDelta(deltas, 'ttfbMs', pm?.ttfbMs, cm.ttfbMs, 'ms', false);

  for (const dev of ['mobile', 'desktop'] as const) {
    const pd = pm?.[dev];
    const cd = cm[dev];
    if (pd === undefined && cd === undefined) continue;
    pushDelta(
      deltas,
      `${dev}.performance`,
      pd?.performance,
      cd?.performance,
      'pts',
      true,
    );
    pushDelta(
      deltas,
      `${dev}.accessibility`,
      pd?.accessibility,
      cd?.accessibility,
      'pts',
      true,
    );
    pushDelta(
      deltas,
      `${dev}.bestPractices`,
      pd?.bestPractices,
      cd?.bestPractices,
      'pts',
      true,
    );
    pushDelta(deltas, `${dev}.seo`, pd?.seo, cd?.seo, 'pts', true);
    pushDelta(
      deltas,
      `${dev}.longTasks`,
      pd?.longTasks,
      cd?.longTasks,
      '',
      false,
    );
    pushDelta(deltas, `${dev}.tbtMs`, pd?.tbtMs, cd?.tbtMs, 'ms', false);
    pushDelta(deltas, `${dev}.cls`, pd?.cls, cd?.cls, '', false);
  }

  pushDelta(deltas, 'secFailures', pm?.secFailures, cm.secFailures, '', false);
  pushDelta(deltas, 'secWarnings', pm?.secWarnings, cm.secWarnings, '', false);
  pushDelta(deltas, 'loadRps', pm?.loadRps, cm.loadRps, 'req/s', true);
  pushDelta(deltas, 'loadP95Ms', pm?.loadP95Ms, cm.loadP95Ms, 'ms', false);

  const regressedCount = deltas.filter(
    (d) => d.direction === 'regressed',
  ).length;
  const improvedCount = deltas.filter((d) => d.direction === 'improved').length;

  const hasCommitMeta =
    previous?.gitCommit !== undefined || current.gitCommit !== undefined;

  return {
    host: current.host,
    previousTimestamp: previous?.timestamp ?? null,
    currentTimestamp: current.timestamp,
    ...(hasCommitMeta
      ? {
          previousGitCommit: previous?.gitCommit ?? null,
          currentGitCommit: current.gitCommit ?? null,
        }
      : {}),
    deltas,
    regressedCount,
    improvedCount,
  };
}

export interface BaselineHostSummary {
  readonly host: string;
  readonly entries: number;
  readonly latestTimestamp: string | null;
  readonly latestTargetUrl: string | null;
  readonly latestPassed: boolean | null;
  readonly latestGitCommit?: string | null;
}

/** 列出全部已保存基线的域名清单 */
export function listBaselineHosts(
  options: {
    readonly cacheDir?: string;
    readonly env?: NodeJS.ProcessEnv;
  } = {},
): BaselineHostSummary[] {
  const root = resolveBaselineCacheRoot(options);
  if (!existsSync(root)) return [];
  const realRoot = (realpathSync.native ?? realpathSync)(root);
  const out: BaselineHostSummary[] = [];
  for (const entry of readdirSync(realRoot, { withFileTypes: true })) {
    if (!entry.isDirectory()) continue;
    const histPath = join(realRoot, entry.name, 'history.jsonl');
    if (!existsSync(histPath)) continue;
    const realHist = (realpathSync.native ?? realpathSync)(histPath);
    if (!isPathWithinRoot(realRoot, realHist)) continue;
    const records = parseBaselineJsonl(readFileSync(realHist, 'utf8'));
    const latest = records[records.length - 1];
    out.push({
      host: entry.name,
      entries: records.length,
      latestTimestamp: latest?.timestamp ?? null,
      latestTargetUrl: latest?.targetUrl ?? null,
      latestPassed: latest?.passed ?? null,
      ...(latest?.gitCommit !== undefined
        ? { latestGitCommit: latest.gitCommit }
        : {}),
    });
  }
  return out.sort((a, b) => a.host.localeCompare(b.host));
}

/** 裁剪指定域名的历史基线, 仅保留最新 `keep` 条 (默认 10 条) */
export function pruneBaselineHistory(
  hostOrUrl: string,
  keep = 10,
  options: {
    readonly cacheDir?: string;
    readonly env?: NodeJS.ProcessEnv;
    readonly locale?: RimLocale;
  } = {},
): { readonly host: string; readonly before: number; readonly after: number } {
  const safeKeep = Math.max(0, Math.round(keep));
  const { slug, filePath } = resolveSafeHostFile({
    hostOrUrl,
    cacheDir: options.cacheDir,
    env: options.env,
    createDir: false,
    locale: options.locale,
  });
  if (!existsSync(filePath)) {
    return { host: slug, before: 0, after: 0 };
  }
  const records = parseBaselineJsonl(readFileSync(filePath, 'utf8'));
  const retained = safeKeep === 0 ? [] : records.slice(-safeKeep);
  const content =
    retained.length > 0
      ? `${retained.map((r) => JSON.stringify(r)).join('\n')}\n`
      : '';
  writeFileSync(filePath, content, 'utf8');
  return { host: slug, before: records.length, after: retained.length };
}
