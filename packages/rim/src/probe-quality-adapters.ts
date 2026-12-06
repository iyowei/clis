/**
 * `quality` 探针可选外部 CLI 覆盖适配器 (`lychee` / `@axe-core/cli`, 仅在显式配置且本机存在时启用)。
 */
import { spawn } from 'node:child_process';

import { buildSafeSpawnInvocation } from './bridge-command.ts';
import { RimError } from './errors.ts';
import { type RimLocale, rimT, sanitizeLine } from './locale.ts';
import { resolveAbsoluteFromPath, waitWithTimeout } from './runtime.ts';
import { buildSanitizedChildEnv } from './security.ts';
import type { ProbeFinding } from './types.ts';

export async function runExternalJsonTool(options: {
  readonly binPath: string;
  readonly args: readonly string[];
  readonly timeoutMs: number;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
}): Promise<{
  ok: boolean;
  code: number | null;
  stdout: string;
  stderr: string;
}> {
  const inv = buildSafeSpawnInvocation(options.binPath, options.args, {
    locale: options.locale,
  });
  return await new Promise((resolvePromise) => {
    const child = spawn(inv.command, [...inv.args], {
      env: buildSanitizedChildEnv(),
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsHide: true,
      ...(inv.windowsVerbatimArguments === true
        ? { windowsVerbatimArguments: true }
        : {}),
    });
    let stdout = '';
    let stderr = '';
    let exited = false;
    child.stdout?.setEncoding('utf8');
    child.stderr?.setEncoding('utf8');
    child.stdout?.on('data', (c: string) => {
      if (stdout.length < 512_000) stdout += c;
    });
    child.stderr?.on('data', (c: string) => {
      if (stderr.length < 16_384) stderr += c;
    });
    const exitP = new Promise<number | null>((res) => {
      child.once('close', (code) => {
        exited = true;
        res(code);
      });
      child.once('error', () => {
        exited = true;
        res(null);
      });
    });
    const onAbort = (): void => {
      try {
        child.kill('SIGTERM');
      } catch {
        // ignore
      }
    };
    options.signal?.addEventListener('abort', onAbort, { once: true });
    void waitWithTimeout(exitP, options.timeoutMs).then(async (done) => {
      options.signal?.removeEventListener('abort', onAbort);
      if (!done && !exited) {
        try {
          child.kill('SIGKILL');
        } catch {
          // ignore
        }
        resolvePromise({ ok: false, code: null, stdout, stderr: 'timed out' });
        return;
      }
      const code = await exitP;
      if (options.signal?.aborted === true) {
        resolvePromise({ ok: false, code: null, stdout, stderr: 'cancelled' });
        return;
      }
      resolvePromise({ ok: code === 0, code, stdout, stderr });
    });
  });
}

export async function runExternalAxeCliAdapter(options: {
  readonly axeBin: string;
  readonly targetUrl: string;
  readonly timeoutMs: number;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
  readonly findings: ProbeFinding[];
}): Promise<Record<string, unknown>> {
  const { axeBin, targetUrl, timeoutMs, locale, signal, findings } = options;
  const res = await runExternalJsonTool({
    binPath: axeBin,
    args: [targetUrl, '--stdout'],
    timeoutMs: Math.min(timeoutMs, 30_000),
    locale,
    signal,
  });
  if (signal?.aborted === true) {
    throw new RimError(
      'CANCELLED',
      rimT(locale, '质量探针已取消', 'Quality probe cancelled'),
    );
  }
  try {
    const parsed = JSON.parse(res.stdout) as Array<{
      violations?: Array<{ id?: string; impact?: string; help?: string }>;
    }>;
    const violations = parsed?.[0]?.violations ?? [];
    if (violations.length === 0) {
      findings.push({
        id: 'quality:axe',
        probe: 'quality',
        status: 'PASS',
        title: rimT(
          locale,
          '外部 axe CLI 无障碍审计通过 (0 项违规)',
          'External axe CLI accessibility audit passed (0 violations)',
        ),
        value: 0,
      });
    }
    let hasSevere = false;
    for (const v of violations) {
      const ruleId = String(v.id ?? 'axe-violation');
      const severe = v.impact === 'critical' || v.impact === 'serious';
      if (severe) hasSevere = true;
      findings.push({
        id: ruleId,
        probe: 'quality',
        status: severe ? 'FAIL' : 'WARN',
        title: `axe [${v.impact ?? 'issue'}] ${ruleId}: ${sanitizeLine(String(v.help ?? ''))}`,
      });
    }
    let axeStatus: 'PASS' | 'WARN' | 'FAIL' = 'PASS';
    if (hasSevere) axeStatus = 'FAIL';
    else if (violations.length > 0) axeStatus = 'WARN';
    return {
      status: axeStatus,
      engine: 'external-axe',
      binPath: axeBin,
      violationCount: violations.length,
    };
  } catch {
    return {
      status: 'SKIP',
      engine: 'external-axe',
      binPath: axeBin,
      reason: rimT(
        locale,
        'axe 输出不可解析已跳过',
        'axe output was not valid JSON; skipped',
      ),
    };
  }
}

export async function runExternalLycheeAdapter(options: {
  readonly lycheeBin: string;
  readonly targetUrl: string;
  readonly timeoutMs: number;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
  readonly findings: ProbeFinding[];
}): Promise<Record<string, unknown>> {
  const { lycheeBin, targetUrl, timeoutMs, locale, signal, findings } = options;
  const res = await runExternalJsonTool({
    binPath: lycheeBin,
    args: ['--format', 'json', '--no-progress', targetUrl],
    timeoutMs: Math.min(timeoutMs, 25_000),
    locale,
    signal,
  });
  if (signal?.aborted === true) {
    throw new RimError(
      'CANCELLED',
      rimT(locale, '质量探针已取消', 'Quality probe cancelled'),
    );
  }
  let failCount: number | undefined;
  try {
    const parsed = JSON.parse(res.stdout) as {
      errors?: number;
      fail_count?: number;
    };
    if (typeof parsed.errors === 'number') failCount = parsed.errors;
    else if (typeof parsed.fail_count === 'number') {
      failCount = parsed.fail_count;
    }
  } catch {
    // 非 JSON 输出回退退出码判定
  }
  const ok = res.ok && (failCount === undefined || failCount === 0);
  if (!ok) {
    findings.push({
      id: 'quality:lychee',
      probe: 'quality',
      status: 'WARN',
      title: rimT(
        locale,
        `lychee 外部链接检查检出异常 (${failCount !== undefined ? `${failCount} 项失败, ` : ''}exit=${String(res.code)})`,
        `lychee link checker reported issues (${failCount !== undefined ? `${failCount} failed, ` : ''}exit=${String(res.code)})`,
      ),
    });
  }
  return {
    status: ok ? 'PASS' : 'WARN',
    binPath: lycheeBin,
    exitCode: res.code,
    ...(failCount !== undefined ? { failCount } : {}),
  };
}

/** 执行显式开启的外部质量适配器 (`lychee` / 外部 `axe` CLI) */
export async function runOptionalExternalQualityAdapters(options: {
  readonly targetUrl: string;
  readonly runLychee: boolean;
  readonly runExternalAxeCli: boolean;
  readonly resolvedAxeBin?: string | null;
  readonly timeoutMs: number;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
  readonly resolveAdapterBin?: (names: readonly string[]) => string | null;
  readonly findings: ProbeFinding[];
}): Promise<Record<string, unknown>> {
  const { targetUrl, locale, signal, findings } = options;
  const adaptersEvidence: Record<string, unknown> = {};
  const resolver =
    options.resolveAdapterBin ??
    ((names: readonly string[]) => resolveAbsoluteFromPath(names));

  if (options.runLychee) {
    const lycheeBin = resolver(['lychee']);
    adaptersEvidence.lychee =
      lycheeBin === null
        ? {
            status: 'SKIP',
            reason: rimT(
              locale,
              '未安装外部 lychee, 已由内置全量链接/外链扫描引擎兜底',
              'External lychee not installed; covered by built-in link scanner',
            ),
          }
        : await runExternalLycheeAdapter({
            lycheeBin,
            targetUrl,
            timeoutMs: options.timeoutMs,
            locale,
            signal,
            findings,
          });
  }

  if (options.runExternalAxeCli) {
    const axeBin =
      options.resolvedAxeBin !== undefined
        ? options.resolvedAxeBin
        : resolver(['axe']);
    adaptersEvidence.axe =
      axeBin === null
        ? {
            status: 'SKIP',
            reason: rimT(
              locale,
              '未安装外部 @axe-core/cli (axe), 可启用随包内置 axe-core 引擎',
              'External @axe-core/cli (axe) not installed; bundled axe-core is available',
            ),
          }
        : await runExternalAxeCliAdapter({
            axeBin,
            targetUrl,
            timeoutMs: options.timeoutMs,
            locale,
            signal,
            findings,
          });
  }

  return adaptersEvidence;
}
