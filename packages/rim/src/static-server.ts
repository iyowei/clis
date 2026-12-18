/**
 * 默认零配置高性能静态站点服务桥接 (`static-server.ts`)。
 * - Bun 下利用 `Bun.serve` + `Bun.file` 零拷贝响应, Node 下经 `startFetchServer` 无缝回退;
 * - 预压缩 `.br` / `.gz` 内容协商 (精确处理 `q=0` 拒收权重);
 * - 热路径零正则 `extractPathname` 与快速 `acceptsEncoding`;
 * - 严格安全边界: 拒收控制字符 / `%00` / `..` 及经 `realpathSync` 逃出根目录的符号链接。
 */
import {
  existsSync,
  constants as fsConstants,
  lstatSync,
  realpathSync,
  statSync,
} from 'node:fs';
import { open } from 'node:fs/promises';
import { extname, join, posix, resolve } from 'node:path';

import { RimError } from './errors.ts';
import { type RimLocale, rimT } from './locale.ts';
import {
  isPathWithinRoot,
  resolveSameOriginUrl,
  startFetchServer,
} from './runtime.ts';
import type { RunningTarget } from './types.ts';

const MIME_TYPES: Readonly<Record<string, string>> = {
  '.html': 'text/html; charset=utf-8',
  '.htm': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.mjs': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.json': 'application/json; charset=utf-8',
  '.map': 'application/json; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.wasm': 'application/wasm',
  '.png': 'image/png',
  '.jpg': 'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.webp': 'image/webp',
  '.avif': 'image/avif',
  '.gif': 'image/gif',
  '.ico': 'image/x-icon',
  '.woff': 'font/woff',
  '.woff2': 'font/woff2',
  '.txt': 'text/plain; charset=utf-8',
  '.xml': 'application/xml; charset=utf-8',
};

const STATIC_ASSET_EXT_RE =
  /\.(?:js|mjs|css|map|json|png|jpe?g|webp|avif|gif|svg|ico|wasm|woff2?|ttf|eot|txt|xml)$/i;

/** 零 URL 对象分配快速提取 pathname (兼容完整 URL 与相对路径) */
export function extractPathname(rawUrl: string): string {
  const schemeEnd = rawUrl.indexOf('://');
  const start = schemeEnd === -1 ? 0 : schemeEnd + 3;
  const slash = rawUrl.indexOf('/', start);
  const query = rawUrl.indexOf('?', start);
  const hash = rawUrl.indexOf('#', start);
  let delim = -1;
  if (query !== -1 && hash !== -1) {
    delim = query < hash ? query : hash;
  } else if (query !== -1) {
    delim = query;
  } else {
    delim = hash;
  }
  if (slash === -1 || (delim !== -1 && delim < slash)) return '/';
  if (delim === -1) return rawUrl.slice(slash);
  return rawUrl.slice(slash, delim);
}

const BR_FAST_RE = /(?:^|[,\s])br(?:[,\s]|$)/i;
const GZ_FAST_RE = /(?:^|[,\s])gzip(?:[,\s]|$)/i;

/** 解析 Accept-Encoding 编码协商 (常规无权重无通配走预编译 Yarr JIT 零分配快路径, 含 q/* 走完整权重解析) */
export function acceptsEncoding(
  header: string | null | undefined,
  encoding: 'br' | 'gzip',
): boolean {
  if (header === null || header === undefined || header === '') return false;
  if (!header.includes(';') && !header.includes('*')) {
    return encoding === 'br'
      ? BR_FAST_RE.test(header)
      : GZ_FAST_RE.test(header);
  }

  let wildcardQ: number | null = null;
  for (const rawPart of header.split(',')) {
    const segments = rawPart.trim().toLowerCase().split(';');
    const name = (segments[0] ?? '').trim();
    if (name === '') continue;
    let q = 1;
    for (let i = 1; i < segments.length; i += 1) {
      const param = segments[i]!.trim();
      if (!param.startsWith('q=')) continue;
      const parsed = Number.parseFloat(param.slice(2).trim());
      q = Number.isFinite(parsed) ? parsed : 1;
    }
    if (name === encoding) return q > 0;
    if (name === '*') wildcardQ = q;
  }
  return wildcardQ !== null && wildcardQ > 0;
}

/** 规范化可选 basePath (如 '/bridge/' -> '/bridge', '/' -> '') */
export function normalizeBasePath(raw?: string): string {
  if (raw === undefined) return '';
  const trimmed = raw.trim();
  if (trimmed === '' || trimmed === '/') return '';
  const withLead = trimmed.startsWith('/') ? trimmed : `/${trimmed}`;
  return withLead.replace(/\/+$/, '');
}

/** 规范化静态请求路径并拦截控制字符、目录穿越与非法编码 */
export function normalizeStaticPath(
  rawPathname: string,
  basePath = '',
): string | null {
  let decoded: string;
  try {
    decoded = decodeURIComponent(rawPathname);
  } catch {
    return null;
  }
  if (/\p{Cc}/u.test(decoded)) return null;
  if (decoded.includes('\\')) return null;
  if (decoded.split('/').includes('..')) return null;

  const normBase = normalizeBasePath(basePath);
  let target = decoded;
  if (normBase !== '') {
    if (target === normBase || target === `${normBase}/`) {
      target = '/';
    } else if (target.startsWith(`${normBase}/`)) {
      target = target.slice(normBase.length);
    }
  }

  const normalized = posix.normalize(
    target.startsWith('/') ? target : `/${target}`,
  );
  if (normalized.split('/').includes('..') || !normalized.startsWith('/')) {
    return null;
  }
  if (normalized === '/' || normalized.endsWith('/')) {
    return `${normalized}index.html`;
  }
  return normalized;
}

function hasSymlinkComponent(realRoot: string, candidatePath: string): boolean {
  const rel = candidatePath
    .slice(realRoot.length)
    .split(/[\\/]+/)
    .filter((s) => s !== '');
  let cursor = realRoot;
  for (const part of rel) {
    cursor = join(cursor, part);
    try {
      if (lstatSync(cursor).isSymbolicLink()) return true;
    } catch {
      return true;
    }
  }
  return false;
}

async function readStaticFileNoSymlink(filePath: string): Promise<Buffer> {
  const noFollow =
    typeof fsConstants.O_NOFOLLOW === 'number' ? fsConstants.O_NOFOLLOW : 0;
  const handle = await open(filePath, fsConstants.O_RDONLY + noFollow);
  try {
    const st = await handle.stat();
    if (!st.isFile()) throw new Error('Not a regular file');
    return await handle.readFile();
  } finally {
    await handle.close();
  }
}

function isInsideRoot(realRoot: string, candidatePath: string): string | null {
  if (!existsSync(candidatePath)) return null;
  if (hasSymlinkComponent(realRoot, candidatePath)) return null;
  let realCandidate: string;
  try {
    realCandidate = (realpathSync.native ?? realpathSync)(candidatePath);
  } catch {
    return null;
  }
  if (!isPathWithinRoot(realRoot, realCandidate)) return null;
  try {
    if (!statSync(realCandidate).isFile()) return null;
  } catch {
    return null;
  }
  return realCandidate;
}

function buildNotFoundResponse(): Response {
  return new Response('Not Found', {
    status: 404,
    headers: {
      'Content-Type': 'text/plain; charset=utf-8',
      'Cache-Control': 'no-store',
      'X-Content-Type-Options': 'nosniff',
    },
  });
}

function pickCompressedVariant(
  realRoot: string,
  basePath: string,
  acceptEncoding: string | null,
): { filePath: string; encoding?: 'br' | 'gzip' } {
  if (acceptsEncoding(acceptEncoding, 'br')) {
    const br = isInsideRoot(realRoot, `${basePath}.br`);
    if (br !== null) return { filePath: br, encoding: 'br' };
  }
  if (acceptsEncoding(acceptEncoding, 'gzip')) {
    const gz = isInsideRoot(realRoot, `${basePath}.gz`);
    if (gz !== null) return { filePath: gz, encoding: 'gzip' };
  }
  return { filePath: basePath };
}

export interface StaticSiteServerOptions {
  readonly dir: string;
  readonly basePath?: string;
  readonly spaFallback?: boolean;
  readonly entryPath?: string;
  readonly locale?: RimLocale;
}

/** 创建默认高性能预压缩静态站点服务桥接 (仅监听 127.0.0.1 随机空闲端口) */
export async function createStaticSiteServer(
  options: StaticSiteServerOptions,
): Promise<RunningTarget> {
  const locale = options.locale ?? 'zh';
  const absDir = resolve(options.dir);
  if (!existsSync(absDir)) {
    throw new RimError(
      'BRIDGE_FAILED',
      rimT(
        locale,
        `静态站点目录不存在: ${absDir}`,
        `Static site directory does not exist: ${absDir}`,
      ),
    );
  }
  const realRoot = (realpathSync.native ?? realpathSync)(absDir);
  if (!statSync(realRoot).isDirectory()) {
    throw new RimError(
      'BRIDGE_FAILED',
      rimT(
        locale,
        `静态站点路径不是目录: ${absDir}`,
        `Static site path is not a directory: ${absDir}`,
      ),
    );
  }

  const basePath = normalizeBasePath(options.basePath);
  const spaFallback = options.spaFallback !== false;

  const fetchHandler = async (req: Request): Promise<Response> => {
    const method = req.method.toUpperCase();
    if (method !== 'GET' && method !== 'HEAD') {
      return new Response('Method Not Allowed', {
        status: 405,
        headers: {
          Allow: 'GET, HEAD',
          'Content-Type': 'text/plain; charset=utf-8',
          'Cache-Control': 'no-store',
          'X-Content-Type-Options': 'nosniff',
        },
      });
    }

    const rawPath = extractPathname(req.url);
    const relPath = normalizeStaticPath(rawPath, basePath);
    if (relPath === null) return buildNotFoundResponse();

    let resolvedRel = relPath;
    let absCandidate = join(realRoot, relPath.slice(1));
    let safeFile = isInsideRoot(realRoot, absCandidate);

    if (safeFile === null) {
      if (!spaFallback || STATIC_ASSET_EXT_RE.test(relPath)) {
        return buildNotFoundResponse();
      }
      resolvedRel = '/index.html';
      absCandidate = join(realRoot, 'index.html');
      safeFile = isInsideRoot(realRoot, absCandidate);
      if (safeFile === null) return buildNotFoundResponse();
    }

    const chosen = pickCompressedVariant(
      realRoot,
      safeFile,
      req.headers.get('accept-encoding'),
    );
    let st: ReturnType<typeof statSync>;
    try {
      st = statSync(chosen.filePath);
    } catch {
      return buildNotFoundResponse();
    }
    const ext = extname(resolvedRel).toLowerCase();
    const isHtml = ext === '.html' || ext === '.htm';
    const contentType = MIME_TYPES[ext] ?? 'application/octet-stream';
    const etag = `"${st.size.toString(16)}-${Math.trunc(st.mtimeMs).toString(16)}-${chosen.encoding ?? 'raw'}"`;
    const headers: Record<string, string> = {
      'Content-Type': contentType,
      'Content-Length': String(st.size),
      'Cache-Control': isHtml
        ? 'no-cache, must-revalidate'
        : 'public, max-age=3600',
      Vary: 'Accept-Encoding',
      ETag: etag,
      'Last-Modified': new Date(st.mtimeMs).toUTCString(),
      'X-Content-Type-Options': 'nosniff',
      'Referrer-Policy': 'strict-origin-when-cross-origin',
      'X-Frame-Options': 'SAMEORIGIN',
      ...(chosen.encoding !== undefined
        ? { 'Content-Encoding': chosen.encoding }
        : {}),
    };

    if (req.headers.get('if-none-match') === etag) {
      return new Response(null, { status: 304, headers });
    }
    if (method === 'HEAD') {
      return new Response(null, { status: 200, headers });
    }
    const bytes = await readStaticFileNoSymlink(chosen.filePath).catch(
      () => null,
    );
    if (bytes === null) return buildNotFoundResponse();
    return new Response(bytes, { status: 200, headers });
  };

  const server = await startFetchServer(fetchHandler, '127.0.0.1');
  const rawEntry = options.entryPath?.trim() ?? '';
  let targetUrl: string;
  if (rawEntry === '' || rawEntry === '/') {
    targetUrl =
      basePath !== '' ? `${server.url}${basePath}/` : `${server.url}/`;
  } else {
    const safeUrl = resolveSameOriginUrl(
      server.url,
      rawEntry,
      locale,
      'entryPath',
    );
    const parsedEntry = new URL(safeUrl);
    const entryPathOnly = parsedEntry.pathname;
    if (
      basePath !== '' &&
      entryPathOnly !== basePath &&
      !entryPathOnly.startsWith(`${basePath}/`)
    ) {
      targetUrl = `${server.url}${basePath}${entryPathOnly}${parsedEntry.search}${parsedEntry.hash}`;
    } else {
      targetUrl = safeUrl;
    }
  }

  return {
    url: targetUrl,
    origin: server.url,
    mode: 'static',
    detail: realRoot,
    isLocal: true,
    stop: server.stop,
  };
}
