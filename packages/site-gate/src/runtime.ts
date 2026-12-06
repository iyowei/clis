/**
 * Bun 第一优先、Node.js (>= 22.18.0) 平滑回退的双运行时薄适配层 (ADR 0006 / ADR 0033)。
 * 严格遵循跨平台红线: 外部二进制仅允许绝对路径解析, 拒绝从 cwd 劫持裸可执行文件名。
 */
import {
  accessSync,
  existsSync,
  constants as fsConstants,
  statSync,
} from 'node:fs';
import { mkdir, writeFile } from 'node:fs/promises';
import {
  type IncomingMessage,
  type ServerResponse,
  createServer as createHttpServer,
} from 'node:http';
import { createServer as createNetServer } from 'node:net';
import { dirname, isAbsolute, posix, relative, win32 } from 'node:path';

import { SiteGateError } from './errors.ts';
import { type SiteGateLocale, sgT } from './locale.ts';
import type { SiteGateRuntimeInfo } from './types.ts';

const WIN32_ABS_DIR_RE =
  /^(?:[A-Za-z]:[/\\]|\\\\(?![?.][/\\])[^\\/]+[/\\][^\\/]+)/;
const SCHEME_PREFIX_RE = /^[a-zA-Z][a-zA-Z0-9+.-]*:/;
const PARENT_ESCAPE_RE = /^\.\.(?:[\\/]|$)/;

interface BunRuntimeApis {
  readonly sleep: (ms: number) => Promise<void>;
  readonly write: (path: string, data: string) => Promise<number>;
  readonly file: (path: string) => Blob;
  readonly serve: (options: {
    hostname: string;
    port: number;
    fetch: (req: Request) => Response | Promise<Response>;
  }) => {
    readonly port?: number;
    readonly stop: (closeActive?: boolean) => void;
  };
}

function getBunApis(): BunRuntimeApis | null {
  const candidate = (globalThis as { Bun?: unknown }).Bun;
  if (candidate !== null && typeof candidate === 'object') {
    return candidate as BunRuntimeApis;
  }
  return null;
}

/** 判断当前是否运行在 Bun 下 */
export function isBunRuntime(): boolean {
  return getBunApis() !== null;
}

/** 构造基于文件路径的零拷贝响应 (Bun 下走 Bun.file, Node 下返回 null 交由 readFile 回退) */
export function createBunFileResponse(
  filePath: string,
  headers: Record<string, string>,
): Response | null {
  const bun = getBunApis();
  return bun !== null
    ? new Response(bun.file(filePath), { status: 200, headers })
    : null;
}

/** 读取当前运行时元数据 */
export function getRuntimeInfo(): SiteGateRuntimeInfo {
  const bunVer = process.versions.bun;
  if (typeof bunVer === 'string' && bunVer !== '') {
    return {
      name: 'bun',
      version: bunVer,
      platform: process.platform,
      arch: process.arch,
    };
  }
  return {
    name: 'node',
    version: process.versions.node ?? 'unknown',
    platform: process.platform,
    arch: process.arch,
  };
}

/** 支持 AbortSignal 的异步睡眠 (Bun 优先走 Bun.sleep, Node 回退 setTimeout) */
export function sleepMs(ms: number, signal?: AbortSignal): Promise<void> {
  if (signal?.aborted === true) {
    return Promise.reject(new SiteGateError('CANCELLED', 'Cancelled'));
  }
  const bun = getBunApis();
  if (signal === undefined && bun !== null) {
    return bun.sleep(ms);
  }
  return new Promise((resolve, reject) => {
    const onAbort = (): void => {
      clearTimeout(timer);
      reject(new SiteGateError('CANCELLED', 'Cancelled'));
    };
    const timer = setTimeout(() => {
      signal?.removeEventListener('abort', onAbort);
      resolve();
    }, ms);
    signal?.addEventListener('abort', onAbort, { once: true });
  });
}

/** 等待异步操作完成或超时到达 (Promise 提前落定时立刻 clearTimeout 防定时器滞留) */
export function waitWithTimeout(
  promise: Promise<unknown>,
  timeoutMs: number,
): Promise<boolean> {
  return new Promise<boolean>((resolve) => {
    let settled = false;
    const timer = setTimeout(() => {
      if (settled) return;
      settled = true;
      resolve(false);
    }, timeoutMs);
    if (typeof (timer as { unref?: () => void }).unref === 'function') {
      (timer as { unref: () => void }).unref();
    }
    void promise.then(
      () => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        resolve(true);
      },
      () => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        resolve(true);
      },
    );
  });
}

/** 写入 UTF-8 文本文件 (自动建父目录; Bun 优先走 Bun.write, Node 回退 writeFile) */
export async function writeTextFile(
  filePath: string,
  content: string,
): Promise<void> {
  await mkdir(dirname(filePath), { recursive: true });
  const bun = getBunApis();
  if (bun !== null) {
    await bun.write(filePath, content);
    return;
  }
  await writeFile(filePath, content, 'utf8');
}

/** 探测本机空闲 TCP 端口 (Bun 优先走 Bun.serve 零长尾快路径, Node 回退 node:net) */
export function allocateFreePort(): Promise<number> {
  const bun = getBunApis();
  if (bun !== null) {
    const probe = bun.serve({
      hostname: '127.0.0.1',
      port: 0,
      fetch: () => new Response(''),
    });
    const port = probe.port ?? 0;
    probe.stop(true);
    if (port > 0) return Promise.resolve(port);
  }
  return new Promise((resolve, reject) => {
    const srv = createNetServer();
    srv.unref();
    srv.once('error', reject);
    srv.listen(0, '127.0.0.1', () => {
      const addr = srv.address();
      const port = addr !== null && typeof addr === 'object' ? addr.port : 0;
      srv.close((closeErr) => {
        if (closeErr !== undefined) {
          reject(closeErr);
          return;
        }
        if (port <= 0) {
          reject(new Error('Failed to allocate ephemeral port'));
          return;
        }
        resolve(port);
      });
    });
  });
}

export interface LocalFetchServer {
  readonly port: number;
  readonly url: string;
  readonly stop: () => Promise<void>;
}

async function readIncomingBody(
  req: IncomingMessage,
): Promise<Uint8Array | undefined> {
  if (req.method === 'GET' || req.method === 'HEAD') return undefined;
  const chunks: Buffer[] = [];
  for await (const chunk of req) {
    chunks.push(Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk));
  }
  if (chunks.length === 0) return undefined;
  return new Uint8Array(Buffer.concat(chunks));
}

function writeWebResponseToNode(
  webRes: Response,
  nodeRes: ServerResponse,
  isHead: boolean,
): Promise<void> {
  const headersObj: Record<string, string | string[]> = {};
  for (const [key, value] of webRes.headers.entries()) {
    const existing = headersObj[key];
    if (existing === undefined) {
      headersObj[key] = value;
    } else if (Array.isArray(existing)) {
      existing.push(value);
    } else {
      headersObj[key] = [existing, value];
    }
  }
  nodeRes.writeHead(webRes.status, headersObj);
  if (isHead || webRes.body === null) {
    nodeRes.end();
    return Promise.resolve();
  }
  return webRes.arrayBuffer().then((buf) => {
    nodeRes.end(Buffer.from(buf));
  });
}

/**
 * 启动 Web Fetch 处理函数本地 HTTP 服务 (仅绑定 127.0.0.1 随机空闲端口):
 * - Bun 下直调 `Bun.serve` (零拷贝原生实现);
 * - Node 下平滑回退 `node:http` + Web Request/Response 桥接。
 */
export async function startFetchServer(
  fetchHandler: (req: Request) => Response | Promise<Response>,
  hostname = '127.0.0.1',
): Promise<LocalFetchServer> {
  const bun = getBunApis();
  if (bun !== null) {
    const server = bun.serve({
      hostname,
      port: 0,
      fetch: fetchHandler,
    });
    const port = server.port ?? 0;
    return {
      port,
      url: `http://${hostname}:${port}`,
      stop: async () => {
        server.stop(true);
      },
    };
  }

  return await new Promise<LocalFetchServer>((resolve, reject) => {
    let boundPort = 0;
    const server = createHttpServer((req, res) => {
      const origin = `http://${hostname}:${String(boundPort)}`;
      const rawReqUrl = req.url ?? '/';
      // 拼接 origin + 路径, 防 `GET //evil.com` 经 new URL(raw, origin) 解析逃出本地源
      const safeRel = rawReqUrl.startsWith('/') ? rawReqUrl : `/${rawReqUrl}`;
      let fullUrl: string;
      try {
        fullUrl = new URL(`${origin}${safeRel}`).href;
      } catch {
        res.writeHead(400, { 'Content-Type': 'text/plain; charset=utf-8' });
        res.end('Bad Request');
        return;
      }
      const headers = new Headers();
      for (const [key, value] of Object.entries(req.headers)) {
        if (typeof value === 'string') headers.set(key, value);
        else if (Array.isArray(value)) headers.set(key, value.join(', '));
      }
      const method = req.method ?? 'GET';
      void readIncomingBody(req)
        .then((body) =>
          fetchHandler(
            new Request(fullUrl, {
              method,
              headers,
              ...(body !== undefined ? { body: Buffer.from(body) } : {}),
            }),
          ),
        )
        .then((webRes) =>
          writeWebResponseToNode(webRes, res, method === 'HEAD'),
        )
        .catch(() => {
          if (!res.headersSent) {
            res.writeHead(500, { 'Content-Type': 'text/plain; charset=utf-8' });
          }
          res.end('Internal Server Error');
        });
    });

    server.once('error', reject);
    server.listen(0, hostname, () => {
      const addr = server.address();
      const port = addr !== null && typeof addr === 'object' ? addr.port : 0;
      boundPort = port;
      resolve({
        port,
        url: `http://${hostname}:${port}`,
        stop: () =>
          new Promise<void>((resStop) => {
            server.close(() => resStop());
            server.closeAllConnections?.();
          }),
      });
    });
  });
}

function isRegularFile(candidate: string): boolean {
  try {
    return statSync(candidate).isFile();
  } catch {
    return false;
  }
}

function isExecutableFile(
  candidate: string,
  platform: NodeJS.Platform = process.platform,
): boolean {
  if (!isRegularFile(candidate)) return false;
  if (platform === 'win32') return true;
  try {
    accessSync(candidate, fsConstants.X_OK);
    return true;
  } catch {
    return false;
  }
}

/** 按指定目标平台语义判断路径是否为绝对路径 (解耦宿主机 process.platform) */
export function isPlatformAbsolutePath(
  filePath: string,
  platform: NodeJS.Platform = process.platform,
): boolean {
  return platform === 'win32'
    ? WIN32_ABS_DIR_RE.test(filePath)
    : posix.isAbsolute(filePath);
}

/** 校验规范化后的目标路径严格位于根目录内 (放行 `..foo` 类合法文件名, 拦截 `..` 越界与跨盘符) */
export function isPathWithinRoot(
  realRoot: string,
  realCandidate: string,
): boolean {
  const rel = relative(realRoot, realCandidate);
  return !PARENT_ESCAPE_RE.test(rel) && !isAbsolute(rel);
}

/** 将用户/配置提供的相对路径安全解析至指定 origin 内 (严拒协议前缀与 `//host` 跨源逃逸) */
export function resolveSameOriginUrl(
  origin: string,
  rawPath: string,
  locale: SiteGateLocale = 'zh',
  fieldLabel = 'path',
): string {
  const trimmed = rawPath.trim();
  if (trimmed === '' || trimmed === '.') return `${origin}/`;
  if (SCHEME_PREFIX_RE.test(trimmed) || trimmed.startsWith('//')) {
    throw new SiteGateError(
      'INVALID_ARGUMENT',
      sgT(
        locale,
        `安全拦截: ${fieldLabel} 不可指定外部协议或跨源地址 (${rawPath})`,
        `Security error: ${fieldLabel} must be same-origin relative (${rawPath})`,
      ),
    );
  }
  const normalized = trimmed.startsWith('/') ? trimmed : `/${trimmed}`;
  if (normalized.startsWith('//')) {
    throw new SiteGateError(
      'INVALID_ARGUMENT',
      sgT(
        locale,
        `安全拦截: ${fieldLabel} 不可使用协议相对路径 (${rawPath})`,
        `Security error: ${fieldLabel} must not use protocol-relative path (${rawPath})`,
      ),
    );
  }
  let resolved: URL;
  try {
    resolved = new URL(normalized, origin);
  } catch {
    throw new SiteGateError(
      'INVALID_ARGUMENT',
      sgT(
        locale,
        `非法相对路径 (${fieldLabel}): ${rawPath}`,
        `Invalid relative path (${fieldLabel}): ${rawPath}`,
      ),
    );
  }
  if (resolved.origin !== origin) {
    throw new SiteGateError(
      'INVALID_ARGUMENT',
      sgT(
        locale,
        `安全拦截: ${fieldLabel} 解析结果逃出目标源 (${rawPath})`,
        `Security error: ${fieldLabel} resolved outside target origin (${rawPath})`,
      ),
    );
  }
  return resolved.href;
}

/**
 * 仅从绝对 PATH 目录解析可执行文件绝对路径 (严禁搜索 cwd 或相对路径, 防 win32/POSIX 劫持)。
 */
export function resolveAbsoluteFromPath(
  names: readonly string[],
  options: {
    platform?: NodeJS.Platform;
    env?: NodeJS.ProcessEnv;
    fileProbe?: (candidate: string) => boolean;
  } = {},
): string | null {
  const platform = options.platform ?? process.platform;
  const env = options.env ?? process.env;
  const fileProbe =
    options.fileProbe ??
    ((candidate: string) => isExecutableFile(candidate, platform));
  const rawPath =
    env.PATH?.trim() || (platform === 'win32' ? env.Path?.trim() || '' : '');
  if (rawPath === '') return null;

  const sep = platform === 'win32' ? ';' : ':';
  const exts = platform === 'win32' ? ['.exe', '.com', '.cmd'] : [''];

  for (const rawDir of rawPath.split(sep)) {
    const trimmed = rawDir.trim();
    const dir =
      trimmed.length >= 2 && trimmed.startsWith('"') && trimmed.endsWith('"')
        ? trimmed.slice(1, -1).trim()
        : trimmed;
    if (dir === '') continue;
    if (
      platform === 'win32' ? !WIN32_ABS_DIR_RE.test(dir) : !dir.startsWith('/')
    ) {
      continue;
    }
    for (const name of names) {
      const hasExt = /\.[A-Za-z0-9]+$/.test(name);
      const suffixes = hasExt ? [''] : exts;
      for (const ext of suffixes) {
        const candidate =
          platform === 'win32'
            ? win32.join(dir, `${name}${ext}`)
            : posix.join(dir, `${name}${ext}`);
        if (fileProbe(candidate)) return candidate;
      }
    }
  }
  return null;
}

/** 校验目标 URL 仅限 http / https, 防止 file: / javascript: / data: 等危险协议 */
export function assertSafeHttpUrl(
  rawUrl: string,
  locale: SiteGateLocale = 'zh',
): URL {
  let parsed: URL;
  try {
    parsed = new URL(rawUrl);
  } catch {
    throw new SiteGateError(
      'INVALID_ARGUMENT',
      sgT(locale, `非法目标 URL: ${rawUrl}`, `Invalid target URL: ${rawUrl}`),
    );
  }
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
    throw new SiteGateError(
      'INVALID_ARGUMENT',
      sgT(
        locale,
        `仅支持 http:// 或 https:// 目标地址 (收到协议 ${parsed.protocol})`,
        `Only http:// and https:// URLs are supported (received ${parsed.protocol})`,
      ),
    );
  }
  return parsed;
}

/** 校验用户提供的显式绝对文件路径是否存在 */
export function isExistingFile(filePath: string): boolean {
  return existsSync(filePath) && isRegularFile(filePath);
}
