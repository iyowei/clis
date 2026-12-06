/**
 * 零外部依赖跨平台 Chrome / Chromium / Edge 发现、启动与隔离生命周期管理。
 * - 自适应步进退避探测 DevTools 端口 (15ms -> 25ms -> 50ms), 比固定 100ms 轮询更快就绪;
 * - 竞态监听子进程提前退出, 崩溃秒报不空等超时;
 * - macOS 自动启用 Metal ANGLE, 可选 `--cold-gpu` 关闭着色器磁盘缓存;
 * - 退出与中止时完整回收临时 user-data-dir (兼容 Windows 文件锁重试)。
 */
import { spawn } from 'node:child_process';
import { chmod, mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { isAbsolute, join, win32 } from 'node:path';

import { SiteGateError } from './errors.ts';
import { type SiteGateLocale, sanitizeLine, sgT } from './locale.ts';
import {
  allocateFreePort,
  isExistingFile,
  resolveAbsoluteFromPath,
  sleepMs,
} from './runtime.ts';
import type { ChromeSession, SiteGateDoctorReport } from './types.ts';

export interface ChromeDiscoveryResult {
  readonly path: string | null;
  readonly source: SiteGateDoctorReport['chrome']['source'];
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
    if (isAbsolute(explicit) && fileProbe(explicit)) {
      return { path: explicit, source: 'option' };
    }
    return { path: null, source: 'none' };
  }

  const fromEnv = env.CHROME_PATH?.trim() || env.SITE_GATE_CHROME_PATH?.trim();
  if (fromEnv !== undefined && fromEnv !== '') {
    if (isAbsolute(fromEnv) && fileProbe(fromEnv)) {
      return { path: fromEnv, source: 'env' };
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
    flags.push('--use-gl=angle', '--use-angle=metal');
  }
  if (platform === 'linux' && process.getuid?.() === 0) {
    flags.push('--no-sandbox');
  }
  flags.push('about:blank');
  return flags;
}

const POLL_BACKOFF_MS = [15, 20, 25, 35, 50] as const;

/** 自适应步进轮询 Chrome DevTools 调试端口, 同时监听子进程早退 */
export async function waitForDevToolsReady(options: {
  port: number;
  timeoutMs: number;
  locale: SiteGateLocale;
  signal?: AbortSignal;
  isExited?: () => { exited: boolean; code: number | null; stderr: string };
  fetchFn?: typeof fetch;
}): Promise<void> {
  const fetchFn = options.fetchFn ?? fetch;
  const deadline = Date.now() + options.timeoutMs;
  let attempt = 0;

  while (Date.now() < deadline) {
    if (options.signal?.aborted === true) {
      throw new SiteGateError(
        'CANCELLED',
        sgT(options.locale, '操作已取消', 'Operation cancelled'),
      );
    }
    const exitInfo = options.isExited?.();
    if (exitInfo?.exited === true) {
      const detail = sanitizeLine(exitInfo.stderr).slice(0, 240);
      throw new SiteGateError(
        'CHROME_LAUNCH_FAILED',
        sgT(
          options.locale,
          `无头 Chrome 在调试端口就绪前提前退出 (exit=${String(exitInfo.code)})${detail !== '' ? `: ${detail}` : ''}`,
          `Headless Chrome exited before DevTools port became ready (exit=${String(exitInfo.code)})${detail !== '' ? `: ${detail}` : ''}`,
        ),
      );
    }
    try {
      const res = await fetchFn(
        `http://127.0.0.1:${options.port}/json/version`,
        {
          signal: options.signal,
        },
      );
      if (res.ok) return;
    } catch {
      // 端口尚未监听, 按步进退避重试
    }
    const stepMs =
      POLL_BACKOFF_MS[Math.min(attempt, POLL_BACKOFF_MS.length - 1)] ?? 50;
    attempt += 1;
    await sleepMs(stepMs, options.signal);
  }

  throw new SiteGateError(
    'CHROME_LAUNCH_FAILED',
    sgT(
      options.locale,
      `Chrome 调试端口 ${options.port} 未在 ${options.timeoutMs}ms 内就绪`,
      `Chrome DevTools port ${options.port} did not become ready within ${options.timeoutMs}ms`,
    ),
  );
}

/** 启动独立隔离的无头 Chrome 实例并返回可重入清理函数 */
export async function launchChrome(options: {
  chromePath: string;
  coldGpu: boolean;
  timeoutMs?: number;
  windowSize?: { width: number; height: number };
  locale?: SiteGateLocale;
  signal?: AbortSignal;
}): Promise<ChromeSession> {
  const locale = options.locale ?? 'zh';
  const timeoutMs = options.timeoutMs ?? 15_000;
  if (!isAbsolute(options.chromePath) || !isExistingFile(options.chromePath)) {
    throw new SiteGateError(
      'CHROME_NOT_FOUND',
      sgT(
        locale,
        `指定的 Chrome 可执行文件不存在: ${options.chromePath}`,
        `Specified Chrome binary does not exist: ${options.chromePath}`,
      ),
    );
  }

  const port = await allocateFreePort();
  const profileDir = await mkdtemp(join(tmpdir(), 'site-gate-chrome-'));
  if (process.platform !== 'win32') {
    await chmod(profileDir, 0o700).catch(() => {});
  }

  const flags = buildChromeLaunchFlags({
    port,
    profileDir,
    coldGpu: options.coldGpu,
    windowSize: options.windowSize,
  });

  const child = spawn(options.chromePath, flags, {
    stdio: ['ignore', 'ignore', 'pipe'],
    windowsHide: true,
  });

  let exited = false;
  let exitCode: number | null = null;
  let stderrBuf = '';
  child.stderr?.setEncoding('utf8');
  child.stderr?.on('data', (chunk: string) => {
    if (stderrBuf.length < 2048) {
      stderrBuf += chunk;
    }
  });

  const exitPromise = new Promise<void>((resolve) => {
    child.once('exit', (code) => {
      exited = true;
      exitCode = code;
      resolve();
    });
    child.once('error', () => {
      exited = true;
      resolve();
    });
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
      await Promise.race([exitPromise, sleepMs(2500).catch(() => {})]);
      if (!exited) {
        try {
          child.kill('SIGKILL');
        } catch {
          // 忽略
        }
        await Promise.race([exitPromise, sleepMs(1000).catch(() => {})]);
      }
    }
    await rm(profileDir, {
      recursive: true,
      force: true,
      maxRetries: 5,
      retryDelay: 80,
    }).catch(() => {});
  };

  try {
    await waitForDevToolsReady({
      port,
      timeoutMs,
      locale,
      signal: options.signal,
      isExited: () => ({ exited, code: exitCode, stderr: stderrBuf }),
    });
  } catch (error) {
    await cleanup();
    throw error;
  }

  return {
    port,
    chromePath: options.chromePath,
    cleanup,
  };
}
