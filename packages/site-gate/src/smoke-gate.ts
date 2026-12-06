/**
 * 默认零配置 Chrome CDP 运行时冒烟与声明式 E2E 步骤闸门 (`smoke-gate.ts`)。
 * - 零配置默认检查: 打开目标页 -> 等待就绪 -> 校验 0 页面异常、0 console.error、0 同源失败请求;
 * - 声明式 `smoke.steps[]` 支持 viewport / navigate / waitUntil / click / setValue / assert;
 * - 可选 `smoke.argv` 外部命令桥接 (无 shell 绝对路径执行)。
 */
import { spawn } from 'node:child_process';

import { buildSafeSpawnInvocation } from './bridge-command.ts';
import { CdpClient, waitForCdpPageWsUrl } from './cdp.ts';
import { launchChrome } from './chrome.ts';
import { SiteGateError, isSiteGateError } from './errors.ts';
import { type SiteGateLocale, sanitizeLine, sgT } from './locale.ts';
import {
  isExistingFile,
  isPlatformAbsolutePath,
  resolveAbsoluteFromPath,
  resolveSameOriginUrl,
} from './runtime.ts';
import { buildSanitizedChildEnv } from './security.ts';
import type {
  SmokeFailedRequest,
  SmokeGateConfig,
  SmokeGateResult,
  SmokeStep,
  SmokeStepResult,
} from './types.ts';

function shouldIgnoreRequest(
  req: SmokeFailedRequest,
  targetOrigin: string,
  ignorePaths: readonly string[],
): boolean {
  let parsed: URL;
  try {
    parsed = new URL(req.url);
  } catch {
    return false;
  }
  if (parsed.origin !== targetOrigin) return true;
  return ignorePaths.some(
    (p) => parsed.pathname === p || parsed.pathname.endsWith(p),
  );
}

async function runSingleSmokeStep(options: {
  cdp: CdpClient;
  step: SmokeStep;
  index: number;
  targetOrigin: string;
  defaultTimeoutMs: number;
  locale: SiteGateLocale;
  signal?: AbortSignal;
}): Promise<SmokeStepResult> {
  const { cdp, step, index, targetOrigin, defaultTimeoutMs, locale, signal } =
    options;
  if (signal?.aborted === true) {
    throw new SiteGateError(
      'CANCELLED',
      sgT(locale, '冒烟测试已取消', 'Smoke gate cancelled'),
    );
  }
  const startedAt = performance.now();
  const label = step.label ?? `${step.action} #${index + 1}`;
  try {
    if (step.action === 'viewport') {
      await cdp.send('Emulation.setDeviceMetricsOverride', {
        width: step.width,
        height: step.height,
        deviceScaleFactor: step.deviceScaleFactor ?? 1,
        mobile: step.mobile === true,
      });
    } else if (step.action === 'navigate') {
      const resolvedUrl = resolveSameOriginUrl(
        targetOrigin,
        step.path,
        locale,
        'navigate',
      );
      await cdp.send('Page.navigate', { url: resolvedUrl });
    } else if (step.action === 'waitUntil') {
      await cdp.waitUntil(
        step.expr,
        label,
        step.timeoutMs ?? defaultTimeoutMs,
        signal,
      );
    } else if (step.action === 'click') {
      const clicked = await cdp.evalValue<boolean>(
        `(() => { const el = document.querySelector(${JSON.stringify(step.selector)}); if (!el) return false; el.click(); return true; })()`,
      );
      if (!clicked) {
        throw new Error(`Selector not found for click: ${step.selector}`);
      }
    } else if (step.action === 'setValue') {
      const evt = step.event ?? 'input';
      const updated = await cdp.evalValue<boolean>(
        `(() => { const el = document.querySelector(${JSON.stringify(step.selector)}); if (!el) return false; el.value = ${JSON.stringify(step.value)}; el.dispatchEvent(new Event(${JSON.stringify(evt)}, { bubbles: true })); return true; })()`,
      );
      if (!updated) {
        throw new Error(`Selector not found for setValue: ${step.selector}`);
      }
    } else if (step.action === 'assert') {
      const actual = await cdp.evalValue<unknown>(step.expr);
      if (step.expected !== undefined) {
        if (actual !== step.expected) {
          throw new Error(
            `Expected ${JSON.stringify(step.expected)}, got ${JSON.stringify(actual)}`,
          );
        }
      } else if (step.includes !== undefined) {
        const text = String(actual ?? '');
        if (!text.toLowerCase().includes(step.includes.toLowerCase())) {
          throw new Error(`Expected "${text}" to include "${step.includes}"`);
        }
      } else if (!actual) {
        throw new Error(`Assertion falsy: ${step.expr}`);
      }
    }
    return {
      index,
      action: step.action,
      label,
      passed: true,
      elapsedMs: Math.max(0, Math.round(performance.now() - startedAt)),
    };
  } catch (error) {
    if (isSiteGateError(error) && error.code === 'CANCELLED') {
      throw error;
    }
    return {
      index,
      action: step.action,
      label,
      passed: false,
      elapsedMs: Math.max(0, Math.round(performance.now() - startedAt)),
      error: sanitizeLine(
        error instanceof Error ? error.message : String(error),
      ),
    };
  }
}

function killSmokeChild(
  child: ReturnType<typeof spawn>,
  sig: NodeJS.Signals,
): void {
  const pid = child.pid;
  if (process.platform !== 'win32' && typeof pid === 'number' && pid > 0) {
    try {
      process.kill(-pid, sig);
      return;
    } catch {
      // 回退单进程信号
    }
  }
  try {
    child.kill(sig);
  } catch {
    // 忽略已退出进程
  }
}

async function runExternalSmokeCommand(options: {
  argv: readonly string[];
  targetUrl: string;
  cwd: string;
  timeoutMs: number;
  locale: SiteGateLocale;
  signal?: AbortSignal;
}): Promise<SmokeGateResult> {
  if (options.signal?.aborted === true) {
    throw new SiteGateError(
      'CANCELLED',
      sgT(options.locale, '冒烟测试已取消', 'Smoke gate cancelled'),
    );
  }
  const startedAt = performance.now();
  const rawBin = options.argv[0] ?? '';
  let binPath: string | null = null;
  if (isPlatformAbsolutePath(rawBin)) {
    binPath = isExistingFile(rawBin) ? rawBin : null;
  } else {
    binPath = resolveAbsoluteFromPath([rawBin]);
  }
  if (binPath === null) {
    throw new SiteGateError(
      'SMOKE_FAILED',
      sgT(
        options.locale,
        `无法解析外部冒烟命令可执行文件: ${rawBin}`,
        `Could not resolve external smoke executable: ${rawBin}`,
      ),
    );
  }

  const invocation = buildSafeSpawnInvocation(binPath, options.argv.slice(1), {
    locale: options.locale,
  });

  return await new Promise<SmokeGateResult>((resolvePromise, rejectPromise) => {
    const child = spawn(invocation.command, [...invocation.args], {
      cwd: options.cwd,
      env: buildSanitizedChildEnv(process.env, {
        SITE_GATE_URL: options.targetUrl,
      }),
      stdio: ['ignore', 'ignore', 'pipe'],
      detached: process.platform !== 'win32',
      windowsHide: true,
      ...(invocation.windowsVerbatimArguments === true
        ? { windowsVerbatimArguments: true }
        : {}),
    });
    let stderr = '';
    let timedOut = false;
    let settled = false;
    let killTimer: ReturnType<typeof setTimeout> | null = null;

    child.stderr?.setEncoding('utf8');
    child.stderr?.on('data', (chunk: string) => {
      if (stderr.length < 4096) stderr += chunk;
    });

    const escalateKill = (): void => {
      killSmokeChild(child, 'SIGTERM');
      killTimer = setTimeout(() => {
        killSmokeChild(child, 'SIGKILL');
      }, 1500);
      if (typeof (killTimer as { unref?: () => void }).unref === 'function') {
        (killTimer as { unref: () => void }).unref();
      }
    };

    const cleanupListeners = (): void => {
      clearTimeout(timer);
      if (killTimer !== null) {
        clearTimeout(killTimer);
        killTimer = null;
      }
      options.signal?.removeEventListener('abort', onAbort);
    };

    const timer = setTimeout(() => {
      timedOut = true;
      escalateKill();
    }, options.timeoutMs);

    const onAbort = (): void => {
      if (settled) return;
      settled = true;
      escalateKill();
      cleanupListeners();
      rejectPromise(
        new SiteGateError(
          'CANCELLED',
          sgT(options.locale, '冒烟测试已取消', 'Smoke gate cancelled'),
        ),
      );
    };
    options.signal?.addEventListener('abort', onAbort, { once: true });

    child.once('error', (err) => {
      if (settled) return;
      settled = true;
      cleanupListeners();
      rejectPromise(
        new SiteGateError(
          'SMOKE_FAILED',
          sanitizeLine(err.message),
          undefined,
          err,
        ),
      );
    });
    child.once('close', (code) => {
      if (settled) return;
      settled = true;
      cleanupListeners();
      const elapsedMs = Math.max(0, Math.round(performance.now() - startedAt));
      if (code === 0 && !timedOut) {
        resolvePromise({
          status: 'pass',
          mode: 'command',
          finalUrl: options.targetUrl,
          pageExceptions: [],
          consoleErrors: [],
          failedRequests: [],
          steps: [],
          elapsedMs,
        });
        return;
      }
      const stderrSuffix =
        stderr.trim() !== '' ? `: ${sanitizeLine(stderr).slice(0, 240)}` : '';
      const reason = timedOut
        ? sgT(
            options.locale,
            `外部冒烟命令超时 (${options.timeoutMs}ms)${stderrSuffix}`,
            `External smoke command timed out after ${options.timeoutMs}ms${stderrSuffix}`,
          )
        : sgT(
            options.locale,
            `外部冒烟命令退出码 ${String(code)}${stderrSuffix}`,
            `External smoke command exited with code ${String(code)}${stderrSuffix}`,
          );
      resolvePromise({
        status: 'fail',
        mode: 'command',
        finalUrl: options.targetUrl,
        pageExceptions: [],
        consoleErrors: [],
        failedRequests: [],
        steps: [],
        elapsedMs,
        reason,
      });
    });
  });
}

/** 执行内置 Chrome CDP 冒烟与声明式 E2E 步骤 (或外部命令桥接) */
export async function runSmokeGate(options: {
  targetUrl: string;
  chromePath: string;
  config: SmokeGateConfig;
  cwd?: string;
  timeoutMs: number;
  locale: SiteGateLocale;
  signal?: AbortSignal;
  afterSmokeHook?: (cdp: CdpClient) => Promise<void>;
}): Promise<SmokeGateResult> {
  const { targetUrl, chromePath, config, timeoutMs, locale, signal } = options;

  if (config.argv !== undefined && config.argv.length > 0) {
    return await runExternalSmokeCommand({
      argv: config.argv,
      targetUrl,
      cwd: options.cwd ?? process.cwd(),
      timeoutMs,
      locale,
      signal,
    });
  }

  const startedAt = performance.now();
  const viewport = config.viewport ?? {
    width: 1440,
    height: 900,
    mobile: false,
  };
  const targetOrigin = new URL(targetUrl).origin;
  const ignorePaths = config.ignoreRequestPaths ?? ['/favicon.ico'];

  const session = await launchChrome({
    chromePath,
    coldGpu: false,
    timeoutMs,
    windowSize: { width: viewport.width, height: viewport.height },
    locale,
    signal,
  });

  let cdp: CdpClient | null = null;
  const stepResults: SmokeStepResult[] = [];
  let finalUrl = targetUrl;

  try {
    const wsUrl = await waitForCdpPageWsUrl({
      debugPort: session.port,
      timeoutMs,
      locale,
      signal,
    });
    cdp = await CdpClient.connect(wsUrl, timeoutMs, signal);
    await cdp.send('Page.enable');
    await cdp.send('Runtime.enable');
    await cdp.send('Network.enable');
    await cdp.send('Emulation.setDeviceMetricsOverride', {
      width: viewport.width,
      height: viewport.height,
      deviceScaleFactor: 1,
      mobile: viewport.mobile === true,
    });

    await cdp.send('Page.navigate', { url: targetUrl });
    await cdp.waitUntil(
      "document.readyState === 'complete'",
      sgT(locale, '页面加载完成', 'document.readyState === complete'),
      config.waitReadyTimeoutMs ?? Math.min(timeoutMs, 15_000),
      signal,
    );

    const steps = config.steps ?? [];
    for (let i = 0; i < steps.length; i += 1) {
      const res = await runSingleSmokeStep({
        cdp,
        step: steps[i]!,
        index: i,
        targetOrigin,
        defaultTimeoutMs: Math.min(timeoutMs, 15_000),
        locale,
        signal,
      });
      stepResults.push(res);
      if (!res.passed) break;
    }

    const observedUrl = await cdp
      .evalValue<string>('window.location.href')
      .catch(() => targetUrl);
    if (typeof observedUrl === 'string' && observedUrl !== '') {
      finalUrl = observedUrl;
    }

    const failedReqs = cdp.failedRequests.filter(
      (req) => !shouldIgnoreRequest(req, targetOrigin, ignorePaths),
    );
    const pageExceptions = [...cdp.pageExceptions];
    const consoleErrors = [...cdp.consoleErrors];

    // 复用同一已就绪 Chrome CDP 会话执行后置钩子 (如随包 axe-core 审计, 0 额外浏览器启动)
    if (options.afterSmokeHook !== undefined && signal?.aborted !== true) {
      if (stepResults.length > 0 && finalUrl !== targetUrl) {
        await cdp.send('Page.navigate', { url: targetUrl });
        await cdp.waitUntil(
          "document.readyState === 'complete'",
          sgT(locale, '页面重载完成', 'document.readyState === complete'),
          config.waitReadyTimeoutMs ?? Math.min(timeoutMs, 15_000),
          signal,
        );
      }
      await options.afterSmokeHook(cdp);
    }

    const reasons: string[] = [];
    const failedStep = stepResults.find((s) => !s.passed);
    if (failedStep !== undefined) {
      reasons.push(`${failedStep.label}: ${failedStep.error ?? 'failed'}`);
    }
    if (config.failOnPageError !== false && pageExceptions.length > 0) {
      reasons.push(
        sgT(
          locale,
          `未捕获页面异常 (${pageExceptions.length}): ${pageExceptions[0]}`,
          `uncaught page exceptions (${pageExceptions.length}): ${pageExceptions[0]}`,
        ),
      );
    }
    if (config.failOnConsoleError !== false && consoleErrors.length > 0) {
      reasons.push(
        sgT(
          locale,
          `控制台错误 (${consoleErrors.length}): ${consoleErrors[0]}`,
          `console errors (${consoleErrors.length}): ${consoleErrors[0]}`,
        ),
      );
    }
    if (config.failOnRequestError !== false && failedReqs.length > 0) {
      const first = failedReqs[0]!;
      reasons.push(
        sgT(
          locale,
          `同源请求失败 (${failedReqs.length}): ${first.status} ${first.url}`,
          `failed same-origin requests (${failedReqs.length}): ${first.status} ${first.url}`,
        ),
      );
    }

    return {
      status: reasons.length === 0 ? 'pass' : 'fail',
      mode: 'cdp',
      finalUrl,
      pageExceptions,
      consoleErrors,
      failedRequests: failedReqs,
      steps: stepResults,
      elapsedMs: Math.max(0, Math.round(performance.now() - startedAt)),
      ...(reasons.length > 0 ? { reason: reasons.join(' | ') } : {}),
    };
  } finally {
    cdp?.close();
    await session.cleanup();
  }
}
