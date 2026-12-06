/**
 * 外部子进程命令桥接 (`bridge-command.ts`):
 * 零 shell 元字符安全分词 + 绝对 PATH 解析 + 空闲 PORT 注入 + HTTP 就绪轮询 + 退出回收。
 */
import { spawn } from 'node:child_process';
import { win32 } from 'node:path';

import { RimError } from './errors.ts';
import { type RimLocale, rimT, sanitizeLine } from './locale.ts';
import {
  allocateFreePort,
  isExistingFile,
  isPlatformAbsolutePath,
  resolveAbsoluteFromPath,
  resolveSameOriginUrl,
  sleepMs,
  waitWithTimeout,
} from './runtime.ts';
import { buildSanitizedChildEnv } from './security.ts';
import type { BridgeConfig, RunningTarget } from './types.ts';

const SHELL_META_RE = /[;&|`$<>()\r\n\0]/;
const CMD_BATCH_EXT_RE = /\.(?:cmd|bat)$/i;
const CMD_META_OR_SPACE_RE = /[\s&|<>^()%!=;,]/;
const CMD_FORBIDDEN_RE = /[\r\n\0"]/;
const CMD_PERCENT_HAZARD_RE = /[&|<>^()]/;

export interface SafeSpawnInvocation {
  readonly command: string;
  readonly args: readonly string[];
  readonly windowsVerbatimArguments?: boolean;
}

function wrapCmdQuotes(segment: string): string {
  return `"${segment.replace(/(\\+)$/, '$1$1')}"`;
}

function escapeWin32BatchToken(token: string, isPath: boolean): string | null {
  if (CMD_FORBIDDEN_RE.test(token)) return null;
  if (token.includes('%') && CMD_PERCENT_HAZARD_RE.test(token)) return null;
  if (token === '') return isPath ? null : '""';
  if (!isPath && !CMD_META_OR_SPACE_RE.test(token)) return token;
  if (!/[%!]/.test(token)) return wrapCmdQuotes(token);
  const esc = isPath ? '^' : '^^^';
  let out = '';
  let buf = '';
  for (const ch of token) {
    if (ch === '%' || ch === '!') {
      if (buf !== '') {
        out += wrapCmdQuotes(buf);
        buf = '';
      }
      out += `${esc}${ch}`;
    } else {
      buf += ch;
    }
  }
  if (buf !== '') out += wrapCmdQuotes(buf);
  return out;
}

/** 构造跨平台安全 spawn 调用规格 (Windows `.cmd`/`.bat` 经 ComSpec `/d /s /c` + `windowsVerbatimArguments`) */
export function buildSafeSpawnInvocation(
  binPath: string,
  args: readonly string[],
  options: {
    readonly platform?: NodeJS.Platform;
    readonly env?: NodeJS.ProcessEnv;
    readonly locale?: RimLocale;
  } = {},
): SafeSpawnInvocation {
  const platform = options.platform ?? process.platform;
  const env = options.env ?? process.env;
  const locale = options.locale ?? 'zh';
  if (platform !== 'win32' || !CMD_BATCH_EXT_RE.test(binPath)) {
    return { command: binPath, args: [...args] };
  }
  const all = [binPath, ...args];
  if (
    all.some((t) => t.includes('%')) &&
    all.some((t) => CMD_PERCENT_HAZARD_RE.test(t))
  ) {
    throw new RimError(
      'INVALID_ARGUMENT',
      rimT(
        locale,
        '安全拦截: Windows 批处理参数禁止同时包含 % 与元字符 (&|<>^())',
        'Security error: Windows batch arguments cannot combine % with shell metacharacters',
      ),
    );
  }
  const escPath = escapeWin32BatchToken(binPath, true);
  if (escPath === null) {
    throw new RimError(
      'INVALID_ARGUMENT',
      rimT(
        locale,
        `安全拦截: 批处理路径包含非法字符 (${binPath})`,
        `Security error: invalid characters in batch executable path (${binPath})`,
      ),
    );
  }
  const escArgs: string[] = [];
  for (const arg of args) {
    const escaped = escapeWin32BatchToken(arg, false);
    if (escaped === null) {
      throw new RimError(
        'INVALID_ARGUMENT',
        rimT(
          locale,
          '安全拦截: Windows 批处理参数包含禁止字符 (双引号或换行)',
          'Security error: Windows batch argument contains forbidden characters (quotes/newlines)',
        ),
      );
    }
    escArgs.push(escaped);
  }
  const rawComSpec = env.ComSpec?.trim() || env.COMSPEC?.trim() || '';
  const comSpec =
    rawComSpec !== '' && isPlatformAbsolutePath(rawComSpec, 'win32')
      ? rawComSpec
      : win32.join(
          env.SystemRoot?.trim() || 'C:\\Windows',
          'System32',
          'cmd.exe',
        );
  const cmdLine =
    escArgs.length > 0 ? `${escPath} ${escArgs.join(' ')}` : escPath;
  return {
    command: comSpec,
    args: ['/d', '/s', '/c', `"${cmdLine}"`],
    windowsVerbatimArguments: true,
  };
}

/** 安全拆分外部命令字符串 (支持单双引号, 严格拒绝 shell 元字符以防注入) */
export function splitSafeCommand(
  command: string,
  locale: RimLocale = 'zh',
): string[] {
  if (SHELL_META_RE.test(command)) {
    throw new RimError(
      'INVALID_ARGUMENT',
      rimT(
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
    throw new RimError(
      'INVALID_ARGUMENT',
      rimT(
        locale,
        '命令桥接存在未闭合引号',
        'Unclosed quote in command bridge',
      ),
    );
  }
  if (current !== '') tokens.push(current);
  if (tokens.length === 0) {
    throw new RimError(
      'INVALID_ARGUMENT',
      rimT(locale, '命令桥接不能为空', 'Command bridge cannot be empty'),
    );
  }
  return tokens;
}

function signalProcessTree(
  child: ReturnType<typeof spawn>,
  sig: NodeJS.Signals,
): void {
  const pid = child.pid;
  if (process.platform !== 'win32' && typeof pid === 'number' && pid > 0) {
    try {
      process.kill(-pid, sig);
      return;
    } catch {
      // 回退到单进程信号
    }
  }
  try {
    child.kill(sig);
  } catch {
    // 忽略已退出进程
  }
}

/** 启动子进程命令桥接, 注入 PORT=freePort (含 {port}/{{port}} 占位符) 并轮询 readyPath 直至就绪 */
export async function startCommandBridge(options: {
  readonly projectRoot: string;
  readonly bridge: BridgeConfig;
  readonly port?: number | 'auto';
  readonly entryPath: string;
  readonly locale: RimLocale;
  readonly signal?: AbortSignal;
  readonly fetchFn?: typeof fetch;
}): Promise<RunningTarget> {
  const { projectRoot, bridge, entryPath, locale, signal } = options;
  const fetchFn = options.fetchFn ?? fetch;
  const isAborted = (): boolean => signal?.aborted === true;

  if (isAborted()) {
    throw new RimError(
      'CANCELLED',
      rimT(locale, '命令桥接启动已取消', 'Command bridge startup cancelled'),
    );
  }

  let argv: string[] = [];
  if (bridge.argv !== undefined && bridge.argv.length > 0) {
    argv = [...bridge.argv];
  } else if (bridge.command !== undefined) {
    argv = splitSafeCommand(bridge.command, locale);
  }
  if (argv.length === 0) {
    throw new RimError(
      'CONFIG_INVALID',
      rimT(
        locale,
        'command 桥接缺少 argv 或 command',
        'Command bridge requires argv or command',
      ),
    );
  }

  const rawBin = argv[0]!;
  let resolvedBin: string | null = null;
  if (isPlatformAbsolutePath(rawBin)) {
    resolvedBin = isExistingFile(rawBin) ? rawBin : null;
  } else {
    resolvedBin = resolveAbsoluteFromPath([rawBin]);
  }
  if (resolvedBin === null) {
    throw new RimError(
      'BRIDGE_FAILED',
      rimT(
        locale,
        `无法在绝对 PATH 中找到命令桥接可执行文件: ${rawBin}`,
        `Command bridge executable not found in absolute PATH: ${rawBin}`,
      ),
    );
  }

  const port =
    typeof options.port === 'number' &&
    Number.isInteger(options.port) &&
    options.port > 0
      ? options.port
      : await allocateFreePort();
  const expandedArgs = argv
    .slice(1)
    .map((arg) =>
      arg
        .replaceAll('{{port}}', String(port))
        .replaceAll('{port}', String(port)),
    );
  const invocation = buildSafeSpawnInvocation(resolvedBin, expandedArgs, {
    locale,
  });

  const origin = `http://127.0.0.1:${port}`;
  const entryUrl = resolveSameOriginUrl(origin, entryPath, locale, 'path');
  const readyUrl = resolveSameOriginUrl(
    origin,
    bridge.readyPath ?? entryPath,
    locale,
    'readyPath',
  );
  const readyTimeoutMs = bridge.readyTimeoutMs ?? 15_000;

  const child = spawn(invocation.command, [...invocation.args], {
    cwd: projectRoot,
    env: {
      ...buildSanitizedChildEnv(process.env, bridge.env),
      HOST: '127.0.0.1',
      PORT: String(port),
    },
    stdio: ['ignore', 'ignore', 'pipe'],
    detached: process.platform !== 'win32',
    windowsHide: true,
    ...(invocation.windowsVerbatimArguments === true
      ? { windowsVerbatimArguments: true }
      : {}),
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

  let stopped = false;
  const stop = async (): Promise<void> => {
    if (stopped) return;
    stopped = true;
    if (exited) return;
    signalProcessTree(child, 'SIGTERM');
    await waitWithTimeout(exitPromise, 2500);
    if (!exited) {
      signalProcessTree(child, 'SIGKILL');
      await waitWithTimeout(exitPromise, 1000);
    }
  };

  try {
    const deadline = Date.now() + readyTimeoutMs;
    while (Date.now() < deadline) {
      if (isAborted()) {
        throw new RimError(
          'CANCELLED',
          rimT(
            locale,
            '命令桥接启动已取消',
            'Command bridge startup cancelled',
          ),
        );
      }
      if (exited) {
        const detail = sanitizeLine(stderrBuf).slice(0, 240);
        throw new RimError(
          'BRIDGE_FAILED',
          rimT(
            locale,
            `命令桥接在就绪前退出 (exit=${String(exitCode)})${detail !== '' ? `: ${detail}` : ''}`,
            `Command bridge exited before becoming ready (exit=${String(exitCode)})${detail !== '' ? `: ${detail}` : ''}`,
          ),
        );
      }
      const remainingMs = deadline - Date.now();
      if (remainingMs <= 0) break;
      const probeCtrl = new AbortController();
      const onParentAbort = (): void => probeCtrl.abort();
      signal?.addEventListener('abort', onParentAbort, { once: true });
      const probeTimer = setTimeout(
        () => probeCtrl.abort(),
        Math.min(remainingMs, 1500),
      );
      try {
        const resp = await fetchFn(readyUrl, { signal: probeCtrl.signal });
        await resp.body?.cancel().catch(() => {});
        if (resp.status < 500) {
          return {
            url: entryUrl,
            origin,
            mode: 'command',
            detail: argv.join(' '),
            isLocal: true,
            stop,
          };
        }
      } catch {
        // 尚未就绪或单次探测超时
      } finally {
        clearTimeout(probeTimer);
        signal?.removeEventListener('abort', onParentAbort);
      }
      const sleepBudget = Math.min(40, Math.max(0, deadline - Date.now()));
      if (sleepBudget > 0) {
        await sleepMs(sleepBudget, signal);
      }
    }

    throw new RimError(
      'BRIDGE_FAILED',
      rimT(
        locale,
        `命令桥接 ${readyUrl} 未在 ${readyTimeoutMs}ms 内就绪`,
        `Command bridge ${readyUrl} did not become ready within ${readyTimeoutMs}ms`,
      ),
    );
  } catch (error) {
    await stop();
    throw error;
  }
}
