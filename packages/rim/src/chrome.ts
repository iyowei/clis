/**
 * 零外部依赖跨平台 Chrome / Chromium / Edge 发现、启动与隔离生命周期管理。
 * - 自适应步进退避探测 DevTools 端口 (15ms -> 25ms -> 50ms), 比固定 100ms 轮询更快就绪;
 * - 竞态监听子进程提前退出, 崩溃秒报不空等超时;
 * - macOS 自动启用 Metal ANGLE, 可选 `--cold-gpu` 关闭着色器磁盘缓存;
 * - 退出与中止时完整回收临时 user-data-dir (兼容 Windows 文件锁重试)。
 */
import { spawn } from 'node:child_process';
import { existsSync, readFileSync } from 'node:fs';
import { chmod, mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join, win32 } from 'node:path';

import { RimError } from './errors.ts';
import { type RimLocale, rimT, sanitizeLine } from './locale.ts';
import {
  isExistingFile,
  isPlatformAbsolutePath,
  resolveAbsoluteFromPath,
  sleepMs,
  waitWithTimeout,
} from './runtime.ts';
import { buildSanitizedChildEnv } from './security.ts';
import type { ChromeSession, RimDoctorReport } from './types.ts';

const DEVTOOLS_LISTENING_RE = /DevTools listening on ws:\/\/[^:\s]+:(\d+)\//;

export interface ChromeDiscoveryResult {
  readonly path: string | null;
  readonly source: RimDoctorReport['chrome']['source'];
}

function standardChromeCandidates(
  platform: NodeJS.Platform,
  env: NodeJS.ProcessEnv,
): string[] {
  if (platform === 'darwin') {
    return [
      '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
      '/Applications/Google Chrome Canary.app/Contents/MacOS/Google Chrome Canary',
      '/Applications/Chromium.app/Contents/MacOS/Chromium',
      '/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge',
      '/Applications/Brave Browser.app/Contents/MacOS/Brave Browser',
    ];
  }
  if (platform === 'win32') {
    const localAppData = env.LOCALAPPDATA?.trim() || '';
    const programFiles = env.ProgramFiles?.trim() || 'C:\\Program Files';
    const programFilesX86 =
      env['ProgramFiles(x86)']?.trim() || 'C:\\Program Files (x86)';
    return [
      ...(localAppData !== ''
        ? [
            win32.join(
              localAppData,
              'Google',
              'Chrome',
              'Application',
              'chrome.exe',
            ),
            win32.join(localAppData, 'Chromium', 'Application', 'chrome.exe'),
          ]
        : []),
      win32.join(programFiles, 'Google', 'Chrome', 'Application', 'chrome.exe'),
      win32.join(
        programFilesX86,
        'Google',
        'Chrome',
        'Application',
        'chrome.exe',
      ),
      win32.join(
        programFiles,
        'Microsoft',
        'Edge',
        'Application',
        'msedge.exe',
      ),
      win32.join(
        programFilesX86,
        'Microsoft',
        'Edge',
        'Application',
        'msedge.exe',
      ),
    ];
  }
  return [
    '/usr/bin/google-chrome',
    '/usr/bin/google-chrome-stable',
    '/usr/bin/chromium',
    '/usr/bin/chromium-browser',
    '/snap/bin/chromium',
    '/usr/bin/microsoft-edge',
    '/usr/bin/brave-browser',
  ];
}

/** 跨平台确定性探测本机 Chrome / Chromium / Edge 可执行绝对路径 */
export function resolveChromePath(
  options: {
    explicitPath?: string;
    platform?: NodeJS.Platform;
    env?: NodeJS.ProcessEnv;
    fileProbe?: (candidate: string) => boolean;
  } = {},
): ChromeDiscoveryResult {
  const platform = options.platform ?? process.platform;
  const env = options.env ?? process.env;
  const fileProbe = options.fileProbe ?? isExistingFile;

  const explicit = options.explicitPath?.trim();
  if (explicit !== undefined && explicit !== '') {
    if (isPlatformAbsolutePath(explicit, platform) && fileProbe(explicit)) {
      return { path: explicit, source: 'option' };
    }
    return { path: null, source: 'none' };
  }

  for (const rawEnv of [env.RIM_CHROME_PATH, env.CHROME_PATH]) {
    const p = rawEnv?.trim() ?? '';
    if (p !== '' && isPlatformAbsolutePath(p, platform) && fileProbe(p)) {
      return { path: p, source: 'env' };
    }
  }

  for (const candidate of standardChromeCandidates(platform, env)) {
    if (fileProbe(candidate)) {
      return { path: candidate, source: 'standard' };
    }
  }

  const pathNames =
    platform === 'win32'
      ? ['chrome', 'msedge']
      : [
          'google-chrome',
          'google-chrome-stable',
          'chromium',
          'chromium-browser',
          'microsoft-edge',
        ];
  const fromPath = resolveAbsoluteFromPath(pathNames, {
    platform,
    env,
    fileProbe,
  });
  if (fromPath !== null) {
    return { path: fromPath, source: 'path' };
  }

  return { path: null, source: 'none' };
}

/** 构造无头 Chrome 启动参数 (纯函数, 便于单测校验) */
export function buildChromeLaunchFlags(options: {
  port: number;
  profileDir: string;
  coldGpu: boolean;
  platform?: NodeJS.Platform;
  windowSize?: { width: number; height: number };
  extraFlags?: readonly string[];
}): string[] {
  const platform = options.platform ?? process.platform;
  const flags = [
    '--headless=new',
    `--remote-debugging-port=${options.port}`,
    `--user-data-dir=${options.profileDir}`,
    '--no-first-run',
    '--no-default-browser-check',
    '--disable-background-networking',
    '--disable-component-extensions-with-background-pages',
    '--disable-default-apps',
    '--disable-sync',
    '--password-store=basic',
    '--ignore-gpu-blocklist',
  ];
  if (options.windowSize !== undefined) {
    flags.push(
      `--window-size=${options.windowSize.width},${options.windowSize.height}`,
    );
  }
  if (options.coldGpu) {
    flags.push('--disable-gpu-shader-disk-cache');
  }
  if (platform === 'darwin') {
    flags.push('--use-mock-keychain', '--use-gl=angle', '--use-angle=metal');
  }
  if (platform === 'linux') {
    flags.push('--disable-dev-shm-usage');
    if (process.getuid?.() === 0) {
      flags.push('--no-sandbox');
    }
  }
  if (options.extraFlags !== undefined && options.extraFlags.length > 0) {
    flags.push(...options.extraFlags);
  }
  flags.push('about:blank');
  return flags;
}

const POLL_BACKOFF_MS = [15, 20, 25, 35, 50] as const;

/** 自适应步进轮询 Chrome DevTools 调试端口, 同时监听子进程早退 */
export async function waitForDevToolsReady(options: {
  port: number;
  timeoutMs: number;
  locale: RimLocale;
  signal?: AbortSignal;
  isExited?: () => { exited: boolean; code: number | null; stderr: string };
  fetchFn?: typeof fetch;
}): Promise<void> {
  const fetchFn = options.fetchFn ?? fetch;
  const deadline = Date.now() + options.timeoutMs;
  let attempt = 0;

  while (Date.now() < deadline) {
    if (options.signal?.aborted === true) {
      throw new RimError(
        'CANCELLED',
        rimT(options.locale, '操作已取消', 'Operation cancelled'),
      );
    }
    const exitInfo = options.isExited?.();
    if (exitInfo?.exited === true) {
      const detail = sanitizeLine(exitInfo.stderr).slice(0, 240);
      throw new RimError(
        'CHROME_LAUNCH_FAILED',
        rimT(
          options.locale,
          `无头 Chrome 在调试端口就绪前提前退出 (exit=${String(exitInfo.code)})${detail !== '' ? `: ${detail}` : ''}`,
          `Headless Chrome exited before DevTools port became ready (exit=${String(exitInfo.code)})${detail !== '' ? `: ${detail}` : ''}`,
        ),
      );
    }
    const remainingMs = deadline - Date.now();
    if (remainingMs <= 0) break;
    const probeCtrl = new AbortController();
    const onParentAbort = (): void => probeCtrl.abort();
    options.signal?.addEventListener('abort', onParentAbort, { once: true });
    const probeTimer = setTimeout(
      () => probeCtrl.abort(),
      Math.min(remainingMs, 1500),
    );
    try {
      const res = await fetchFn(
        `http://127.0.0.1:${options.port}/json/version`,
        {
          signal: probeCtrl.signal,
        },
      );
      await res.body?.cancel().catch(() => {});
      if (res.ok) return;
    } catch {
      // 端口尚未监听, 按步进退避重试
    } finally {
      clearTimeout(probeTimer);
      options.signal?.removeEventListener('abort', onParentAbort);
    }
    const stepMs =
      POLL_BACKOFF_MS[Math.min(attempt, POLL_BACKOFF_MS.length - 1)] ?? 50;
    attempt += 1;
    const sleepBudget = Math.min(stepMs, Math.max(0, deadline - Date.now()));
    if (sleepBudget > 0) {
      await sleepMs(sleepBudget, options.signal);
    }
  }

  throw new RimError(
    'CHROME_LAUNCH_FAILED',
    rimT(
      options.locale,
      `Chrome 调试端口 ${options.port} 未在 ${options.timeoutMs}ms 内就绪`,
      `Chrome DevTools port ${options.port} did not become ready within ${options.timeoutMs}ms`,
    ),
  );
}

function readDevToolsActivePort(profileDir: string): number | null {
  const filePath = join(profileDir, 'DevToolsActivePort');
  if (!existsSync(filePath)) return null;
  try {
    const firstLine = readFileSync(filePath, 'utf8')
      .split(/\r?\n/, 1)[0]
      ?.trim();
    const port = Number(firstLine);
    return Number.isInteger(port) && port > 0 && port <= 65_535 ? port : null;
  } catch {
    return null;
  }
}

/** 启动独立隔离的无头 Chrome 实例并返回可重入清理函数 (--remote-debugging-port=0 零端口竞争直出就绪端口) */
export async function launchChrome(options: {
  chromePath: string;
  coldGpu: boolean;
  timeoutMs?: number;
  windowSize?: { width: number; height: number };
  extraFlags?: readonly string[];
  locale?: RimLocale;
  signal?: AbortSignal;
}): Promise<ChromeSession> {
  const locale = options.locale ?? 'zh';
  const timeoutMs = options.timeoutMs ?? 15_000;
  if (options.signal?.aborted === true) {
    throw new RimError(
      'CANCELLED',
      rimT(locale, '操作已取消', 'Operation cancelled'),
    );
  }
  if (
    !isPlatformAbsolutePath(options.chromePath) ||
    !isExistingFile(options.chromePath)
  ) {
    throw new RimError(
      'CHROME_NOT_FOUND',
      rimT(
        locale,
        `指定的 Chrome 可执行文件不存在: ${options.chromePath}`,
        `Specified Chrome binary does not exist: ${options.chromePath}`,
      ),
    );
  }

  const profileDir = await mkdtemp(join(tmpdir(), 'rim-chrome-'));
  if (process.platform !== 'win32') {
    await chmod(profileDir, 0o700).catch(() => {});
  }

  const flags = buildChromeLaunchFlags({
    port: 0,
    profileDir,
    coldGpu: options.coldGpu,
    windowSize: options.windowSize,
    extraFlags: options.extraFlags,
  });

  const child = spawn(options.chromePath, flags, {
    env: buildSanitizedChildEnv(),
    stdio: ['ignore', 'ignore', 'pipe'],
    windowsHide: true,
  });

  let exited = false;
  let exitCode: number | null = null;
  let stderrBuf = '';
  let detectedPort: number | null = null;
  let onPortDetected: ((port: number) => void) | null = null;
  let onEarlyExit: (() => void) | null = null;

  child.stderr?.setEncoding('utf8');
  child.stderr?.on('data', (chunk: string) => {
    if (stderrBuf.length < 4096) {
      stderrBuf += chunk;
    }
    if (detectedPort === null) {
      const match = DEVTOOLS_LISTENING_RE.exec(stderrBuf);
      if (match !== null) {
        const parsed = Number(match[1]);
        if (Number.isInteger(parsed) && parsed > 0) {
          detectedPort = parsed;
          onPortDetected?.(parsed);
        }
      }
    }
  });

  const exitPromise = new Promise<void>((resolve) => {
    const markExit = (code: number | null): void => {
      if (exited) return;
      exited = true;
      exitCode = code;
      onEarlyExit?.();
      resolve();
    };
    child.once('exit', (code) => markExit(code));
    child.once('error', () => markExit(null));
  });

  let cleaned = false;
  const cleanup = async (): Promise<void> => {
    if (cleaned) return;
    cleaned = true;
    if (!exited) {
      try {
        child.kill('SIGTERM');
      } catch {
        // 进程已退出
      }
      await waitWithTimeout(exitPromise, 2500);
      if (!exited) {
        try {
          child.kill('SIGKILL');
        } catch {
          // 忽略
        }
        await waitWithTimeout(exitPromise, 1000);
      }
    }
    await rm(profileDir, {
      recursive: true,
      force: true,
      maxRetries: 5,
      retryDelay: 80,
    }).catch(() => {});
  };

  let boundPort: number;
  try {
    boundPort = await new Promise<number>((resolvePort, rejectPort) => {
      if (detectedPort !== null) {
        resolvePort(detectedPort);
        return;
      }
      let settled = false;
      const done = (fn: () => void): void => {
        if (settled) return;
        settled = true;
        clearTimeout(timeoutTimer);
        clearInterval(filePoll);
        onPortDetected = null;
        onEarlyExit = null;
        options.signal?.removeEventListener('abort', onAbort);
        fn();
      };
      const rejectEarlyExit = (): void => {
        const detail = sanitizeLine(stderrBuf).slice(0, 240);
        done(() =>
          rejectPort(
            new RimError(
              'CHROME_LAUNCH_FAILED',
              rimT(
                locale,
                `无头 Chrome 在调试端口就绪前提前退出 (exit=${String(exitCode)})${detail !== '' ? `: ${detail}` : ''}`,
                `Headless Chrome exited before DevTools port became ready (exit=${String(exitCode)})${detail !== '' ? `: ${detail}` : ''}`,
              ),
            ),
          ),
        );
      };
      const onAbort = (): void => {
        done(() =>
          rejectPort(
            new RimError(
              'CANCELLED',
              rimT(locale, '操作已取消', 'Operation cancelled'),
            ),
          ),
        );
      };
      options.signal?.addEventListener('abort', onAbort, { once: true });
      onPortDetected = (p: number) => {
        done(() => resolvePort(p));
      };
      onEarlyExit = rejectEarlyExit;
      const timeoutTimer = setTimeout(() => {
        const detail = sanitizeLine(stderrBuf).slice(0, 240);
        done(() =>
          rejectPort(
            new RimError(
              'CHROME_LAUNCH_FAILED',
              rimT(
                locale,
                `Chrome 调试端口未在 ${timeoutMs}ms 内就绪${detail !== '' ? `: ${detail}` : ''}`,
                `Chrome DevTools port did not become ready within ${timeoutMs}ms${detail !== '' ? `: ${detail}` : ''}`,
              ),
            ),
          ),
        );
      }, timeoutMs);
      const filePoll = setInterval(() => {
        const fromFile = readDevToolsActivePort(profileDir);
        if (fromFile !== null) {
          done(() => resolvePort(fromFile));
        }
      }, 40);
      if (exited) rejectEarlyExit();
    });
  } catch (error) {
    await cleanup();
    throw error;
  }

  return {
    port: boundPort,
    chromePath: options.chromePath,
    cleanup,
  };
}
