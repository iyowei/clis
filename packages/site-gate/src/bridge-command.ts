/**
 * 外部子进程命令桥接 (`bridge-command.ts`):
 * 零 shell 元字符安全分词 + 绝对 PATH 解析 + 空闲 PORT 注入 + HTTP 就绪轮询 + 退出回收。
 */
import { spawn } from 'node:child_process';
import { isAbsolute } from 'node:path';

import { SiteGateError } from './errors.ts';
import { type SiteGateLocale, sanitizeLine, sgT } from './locale.ts';
import {
  allocateFreePort,
  isExistingFile,
  resolveAbsoluteFromPath,
  sleepMs,
} from './runtime.ts';
import type { BridgeConfig, RunningTarget } from './types.ts';

const SHELL_META_RE = /[;&|`$<>()\r\n\0]/;

/** 安全拆分外部命令字符串 (支持单双引号, 严格拒绝 shell 元字符以防注入) */
export function splitSafeCommand(
  command: string,
  locale: SiteGateLocale = 'zh',
): string[] {
  if (SHELL_META_RE.test(command)) {
    throw new SiteGateError(
      'INVALID_ARGUMENT',
      sgT(
        locale,
        '命令桥接禁止包含 shell 元字符 (;&|`$<>()), 请使用 argv 数组或纯净命令参数',
        'Command bridge forbids shell metacharacters (;&|`$<>()); pass a clean command or argv array',
      ),
    );
  }
  const tokens: string[] = [];
  let current = '';
  let quote: '"' | "'" | '' = '';
  for (let i = 0; i < command.length; i += 1) {
    const ch = command[i]!;
    if (quote !== '') {
      if (ch === quote) quote = '';
      else current += ch;
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      continue;
    }
    if (/\s/.test(ch)) {
      if (current !== '') {
        tokens.push(current);
        current = '';
      }
      continue;
    }
    current += ch;
  }
  if (quote !== '') {
    throw new SiteGateError(
      'INVALID_ARGUMENT',
      sgT(locale, '命令桥接存在未闭合引号', 'Unclosed quote in command bridge'),
    );
  }
  if (current !== '') tokens.push(current);
  if (tokens.length === 0) {
    throw new SiteGateError(
      'INVALID_ARGUMENT',
      sgT(locale, '命令桥接不能为空', 'Command bridge cannot be empty'),
    );
  }
  return tokens;
}

function normalizePath(rawPath?: string): string {
  const trimmed = rawPath?.trim() ?? '';
  if (trimmed === '' || trimmed === '/') return '/';
  return trimmed.startsWith('/') ? trimmed : `/${trimmed}`;
}

/** 启动子进程命令桥接, 注入 PORT=freePort 并轮询 readyPath 直至就绪 */
export async function startCommandBridge(options: {
  readonly projectRoot: string;
  readonly bridge: BridgeConfig;
  readonly entryPath: string;
  readonly locale: SiteGateLocale;
  readonly signal?: AbortSignal;
  readonly fetchFn?: typeof fetch;
}): Promise<RunningTarget> {
  const { projectRoot, bridge, entryPath, locale, signal } = options;
  const fetchFn = options.fetchFn ?? fetch;

  let argv: string[] = [];
  if (bridge.argv !== undefined && bridge.argv.length > 0) {
    argv = [...bridge.argv];
  } else if (bridge.command !== undefined) {
    argv = splitSafeCommand(bridge.command, locale);
  }
  if (argv.length === 0) {
    throw new SiteGateError(
      'CONFIG_INVALID',
      sgT(
        locale,
        'command 桥接缺少 argv 或 command',
        'Command bridge requires argv or command',
      ),
    );
  }

  const rawBin = argv[0]!;
  let resolvedBin: string | null = null;
  if (isAbsolute(rawBin)) {
    resolvedBin = isExistingFile(rawBin) ? rawBin : null;
  } else {
    resolvedBin = resolveAbsoluteFromPath([rawBin]);
  }
  if (resolvedBin === null) {
    throw new SiteGateError(
      'BRIDGE_FAILED',
      sgT(
        locale,
        `无法在绝对 PATH 中找到命令桥接可执行文件: ${rawBin}`,
        `Command bridge executable not found in absolute PATH: ${rawBin}`,
      ),
    );
  }

  const port = await allocateFreePort();
  const origin = `http://127.0.0.1:${port}`;
  const readyPath = normalizePath(bridge.readyPath ?? entryPath);
  const readyParsed = new URL(readyPath, origin);
  if (readyParsed.origin !== origin) {
    throw new SiteGateError(
      'INVALID_ARGUMENT',
      sgT(
        locale,
        `安全拦截: readyPath 不可逃出本地服务源 (${readyPath})`,
        `Security error: readyPath must stay on local server origin (${readyPath})`,
      ),
    );
  }
  const readyUrl = readyParsed.href;
  const readyTimeoutMs = bridge.readyTimeoutMs ?? 15_000;

  const child = spawn(resolvedBin, argv.slice(1), {
    cwd: projectRoot,
    env: {
      ...process.env,
      ...bridge.env,
      HOST: '127.0.0.1',
      PORT: String(port),
    },
    stdio: ['ignore', 'ignore', 'pipe'],
    windowsHide: true,
  });

  let exited = false;
  let exitCode: number | null = null;
  let stderrBuf = '';
  child.stderr?.setEncoding('utf8');
  child.stderr?.on('data', (chunk: string) => {
    if (stderrBuf.length < 2048) stderrBuf += chunk;
  });
  const exitPromise = new Promise<void>((res) => {
    child.once('exit', (code) => {
      exited = true;
      exitCode = code;
      res();
    });
    child.once('error', () => {
      exited = true;
      res();
    });
  });

  const stop = async (): Promise<void> => {
    if (exited) return;
    try {
      child.kill('SIGTERM');
    } catch {
      // 忽略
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
  };

  const deadline = Date.now() + readyTimeoutMs;
  while (Date.now() < deadline) {
    if (signal?.aborted === true) {
      await stop();
      throw new SiteGateError(
        'CANCELLED',
        sgT(locale, '命令桥接启动已取消', 'Command bridge startup cancelled'),
      );
    }
    if (exited) {
      const detail = sanitizeLine(stderrBuf).slice(0, 240);
      throw new SiteGateError(
        'BRIDGE_FAILED',
        sgT(
          locale,
          `命令桥接在就绪前退出 (exit=${String(exitCode)})${detail !== '' ? `: ${detail}` : ''}`,
          `Command bridge exited before becoming ready (exit=${String(exitCode)})${detail !== '' ? `: ${detail}` : ''}`,
        ),
      );
    }
    try {
      const resp = await fetchFn(readyUrl, { signal });
      if (resp.status < 500) {
        return {
          url: `${origin}${entryPath}`,
          origin,
          mode: 'command',
          detail: argv.join(' '),
          stop,
        };
      }
    } catch {
      // 尚未就绪
    }
    await sleepMs(40, signal);
  }

  await stop();
  throw new SiteGateError(
    'BRIDGE_FAILED',
    sgT(
      locale,
      `命令桥接 ${readyUrl} 未在 ${readyTimeoutMs}ms 内就绪`,
      `Command bridge ${readyUrl} did not become ready within ${readyTimeoutMs}ms`,
    ),
  );
}
