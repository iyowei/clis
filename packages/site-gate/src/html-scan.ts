/**
 * 高性能零外部依赖 HTML 与 HTTP `Link` 预加载/链接/锚点扫描器 (`html-scan.ts`)。
 * - 剥离注释与 `<script>` / `<style>` 内容后再做单趟标签扫描, 避免 JS 字符串误报死链;
 * - 热路径零多余对象分配: 非链接/资源标签仅在含 `id` 时提取锚点, 根相对 URL 走零 `new URL()` 拼接快路径。
 */

export interface PreloadEntry {
  readonly rawHref: string;
  readonly resolvedUrl: string;
  readonly rel: 'preload' | 'modulepreload';
  readonly as?: string;
  readonly source: 'html' | 'header';
}

export interface ScannedLink {
  readonly rawHref: string;
  readonly resolvedUrl: string;
  readonly kind: 'anchor' | 'link' | 'img' | 'script' | 'stylesheet';
  readonly hash?: string;
}

export interface HtmlScanResult {
  readonly preloads: readonly PreloadEntry[];
  readonly links: readonly ScannedLink[];
  readonly hashAnchors: readonly string[];
  readonly domIds: ReadonlySet<string>;
}

const LINK_HEADER_ITEM_RE = /<([^>]+)>([^,]*)/g;
const LINK_REL_RE = /;\s*rel\s*=\s*"?([^";\s]+)"?/i;
const LINK_AS_RE = /;\s*as\s*=\s*"?([^";\s]+)"?/i;
const HTML_COMMENTS_RE = /<!--[\s\S]*?-->/g;
const STRIP_NON_MARKUP_RE =
  /<script\b[^>]*>[\s\S]*?<\/script>|<style\b[^>]*>[\s\S]*?<\/style>/gi;

function hasUnsafeRootRelChar(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const c = value.charCodeAt(i);
    if (c <= 32 || c === 92 /* '\\' */) return true;
  }
  return false;
}
const TAG_RE = /<([a-zA-Z][a-zA-Z0-9-]*)\s+([^>]+)>/g;
const ATTR_RE =
  /([a-zA-Z_:][a-zA-Z0-9_.:-]*)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+)))?/g;
const SCRIPT_SRC_TAG_RE = /<script\b([^>]*\bsrc\s*=[^>]*)>/gi;
const ID_ATTR_FAST_RE = /\bid\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))/i;
const NON_HTTP_SCHEME_RE = /^(?:mailto:|tel:|javascript:|data:|blob:|about:)/i;

function resolveWithParsedBase(
  rawHref: string,
  parsedBase: URL,
  baseOrigin: string,
): string | null {
  const trimmed = rawHref.trim();
  if (trimmed === '' || trimmed.charCodeAt(0) === 35 /* '#' */) return null;
  // 根相对路径零 URL 构造快路径 (排除 //、/.、\、控制字符与空白)
  if (
    trimmed.charCodeAt(0) === 47 /* '/' */ &&
    trimmed.charCodeAt(1) !== 47 /* '/' */ &&
    !trimmed.includes('/.') &&
    !hasUnsafeRootRelChar(trimmed)
  ) {
    return `${baseOrigin}${trimmed}`;
  }
  if (NON_HTTP_SCHEME_RE.test(trimmed)) return null;
  try {
    const resolved = new URL(trimmed, parsedBase);
    if (resolved.protocol !== 'http:' && resolved.protocol !== 'https:') {
      return null;
    }
    return resolved.href;
  } catch {
    return null;
  }
}

/** 将相对路径 (`./`、`../`、`/`) 安全解析至基准路由 URL (过滤非 http/https 协议) */
export function resolveHtmlResourceUrl(
  rawHref: string,
  baseUrl: string,
): string | null {
  let parsedBase: URL;
  try {
    parsedBase = new URL(baseUrl);
  } catch {
    return null;
  }
  return resolveWithParsedBase(rawHref, parsedBase, parsedBase.origin);
}

function parseLinkPreloadWithBase(
  linkHeaders: readonly string[],
  parsedBase: URL,
  baseOrigin: string,
): PreloadEntry[] {
  if (linkHeaders.length === 0) return [];
  const out: PreloadEntry[] = [];
  for (let i = 0; i < linkHeaders.length; i += 1) {
    const header = linkHeaders[i]!;
    if (header.trim() === '') continue;
    LINK_HEADER_ITEM_RE.lastIndex = 0;
    let m: RegExpExecArray | null;
    while ((m = LINK_HEADER_ITEM_RE.exec(header)) !== null) {
      const rawHref = m[1]!.trim();
      const params = m[2] ?? '';
      const relMatch = LINK_REL_RE.exec(params);
      const rel = relMatch?.[1]?.toLowerCase();
      if (rel !== 'preload' && rel !== 'modulepreload') continue;
      const resolvedUrl = resolveWithParsedBase(
        rawHref,
        parsedBase,
        baseOrigin,
      );
      if (resolvedUrl === null) continue;
      const asMatch = LINK_AS_RE.exec(params);
      out.push({
        rawHref,
        resolvedUrl,
        rel,
        ...(asMatch?.[1] !== undefined ? { as: asMatch[1].toLowerCase() } : {}),
        source: 'header',
      });
    }
  }
  return out;
}

/** 解析 RFC 8288 HTTP `Link` 响应头中的 `preload` / `modulepreload` 条目 */
export function parseLinkPreloadHeader(
  linkHeaders: readonly string[],
  baseUrl: string,
): PreloadEntry[] {
  if (linkHeaders.length === 0) return [];
  let parsedBase: URL;
  try {
    parsedBase = new URL(baseUrl);
  } catch {
    return [];
  }
  return parseLinkPreloadWithBase(linkHeaders, parsedBase, parsedBase.origin);
}

function extractScriptSrcLinks(
  html: string,
  parsedBase: URL,
  baseOrigin: string,
  links: ScannedLink[],
): void {
  if (!html.includes('<script') && !html.includes('<SCRIPT')) return;
  SCRIPT_SRC_TAG_RE.lastIndex = 0;
  let sm: RegExpExecArray | null;
  while ((sm = SCRIPT_SRC_TAG_RE.exec(html)) !== null) {
    ATTR_RE.lastIndex = 0;
    let am: RegExpExecArray | null;
    while ((am = ATTR_RE.exec(sm[1]!)) !== null) {
      if (am[1]!.toLowerCase() !== 'src') continue;
      const src = (am[2] ?? am[3] ?? am[4] ?? '').trim();
      if (src !== '') {
        const resolved = resolveWithParsedBase(src, parsedBase, baseOrigin);
        if (resolved !== null) {
          links.push({
            rawHref: src,
            resolvedUrl: resolved,
            kind: 'script',
          });
        }
      }
      break;
    }
  }
}

/** 单趟扫描 HTML 中的 preload、链接、图片/脚本资源与页内 DOM ID / 锚点引用 */
export function scanHtmlResources(
  html: string,
  baseUrl: string,
  linkHeaders: readonly string[] = [],
): HtmlScanResult {
  let parsedBase: URL;
  try {
    parsedBase = new URL(baseUrl);
  } catch {
    return { preloads: [], links: [], hashAnchors: [], domIds: new Set() };
  }
  const baseOrigin = parsedBase.origin;
  const preloads: PreloadEntry[] = parseLinkPreloadWithBase(
    linkHeaders,
    parsedBase,
    baseOrigin,
  );
  const links: ScannedLink[] = [];
  const hashAnchors: string[] = [];
  const domIds = new Set<string>();

  const withoutComments = html.includes('<!--')
    ? html.replace(HTML_COMMENTS_RE, ' ')
    : html;
  extractScriptSrcLinks(withoutComments, parsedBase, baseOrigin, links);

  const stripped = withoutComments.replace(STRIP_NON_MARKUP_RE, ' ');
  TAG_RE.lastIndex = 0;
  let tm: RegExpExecArray | null;
  while ((tm = TAG_RE.exec(stripped)) !== null) {
    const rawAttrs = tm[2];
    if (rawAttrs === undefined || rawAttrs === '') continue;
    const tag = tm[1]!.toLowerCase();

    // 非链接/资源标签快速路径: 仅检查 id 属性, 零对象分配
    if (tag !== 'a' && tag !== 'link' && tag !== 'img') {
      if (rawAttrs.includes('id') || rawAttrs.includes('ID')) {
        const idMatch = ID_ATTR_FAST_RE.exec(rawAttrs);
        const idVal = (
          idMatch?.[1] ??
          idMatch?.[2] ??
          idMatch?.[3] ??
          ''
        ).trim();
        if (idVal !== '') domIds.add(idVal);
      }
      continue;
    }

    let idVal = '';
    let nameVal = '';
    let hrefVal = '';
    let srcVal = '';
    let relVal = '';
    let asVal = '';
    ATTR_RE.lastIndex = 0;
    let am: RegExpExecArray | null;
    while ((am = ATTR_RE.exec(rawAttrs)) !== null) {
      const k = am[1]!.toLowerCase();
      const v = am[2] ?? am[3] ?? am[4] ?? '';
      if (k === 'id') idVal = v;
      else if (k === 'href') hrefVal = v;
      else if (k === 'src') srcVal = v;
      else if (k === 'rel') relVal = v;
      else if (k === 'as') asVal = v;
      else if (k === 'name') nameVal = v;
    }

    if (idVal.trim() !== '') domIds.add(idVal.trim());

    if (tag === 'a') {
      if (nameVal.trim() !== '') domIds.add(nameVal.trim());
      const href = hrefVal.trim();
      if (href === '') continue;
      if (href.charCodeAt(0) === 35 /* '#' */) {
        const targetId = href.slice(1).trim();
        if (targetId !== '' && targetId.toLowerCase() !== 'top') {
          hashAnchors.push(targetId);
        }
        continue;
      }
      const resolved = resolveWithParsedBase(href, parsedBase, baseOrigin);
      if (resolved !== null) {
        const hashIdx = resolved.indexOf('#');
        const hash = hashIdx !== -1 ? resolved.slice(hashIdx + 1) : undefined;
        links.push({
          rawHref: href,
          resolvedUrl: resolved,
          kind: 'anchor',
          ...(hash !== undefined && hash !== '' ? { hash } : {}),
        });
      }
      continue;
    }

    if (tag === 'link') {
      const href = hrefVal.trim();
      if (href === '' || relVal === '') continue;
      const relLower = relVal.toLowerCase();
      const isModulePreload =
        relLower === 'modulepreload' ||
        relLower.split(/\s+/).includes('modulepreload');
      const isPreload =
        !isModulePreload &&
        (relLower === 'preload' || relLower.split(/\s+/).includes('preload'));
      const isStylesheet =
        !isModulePreload &&
        !isPreload &&
        (relLower === 'stylesheet' ||
          relLower.split(/\s+/).includes('stylesheet'));
      if (!isModulePreload && !isPreload && !isStylesheet) continue;
      const resolved = resolveWithParsedBase(href, parsedBase, baseOrigin);
      if (resolved === null) continue;
      if (isPreload || isModulePreload) {
        const asLower = asVal.trim().toLowerCase();
        preloads.push({
          rawHref: href,
          resolvedUrl: resolved,
          rel: isModulePreload ? 'modulepreload' : 'preload',
          ...(asLower !== '' ? { as: asLower } : {}),
          source: 'html',
        });
      } else {
        links.push({
          rawHref: href,
          resolvedUrl: resolved,
          kind: 'stylesheet',
        });
      }
      continue;
    }

    // tag === 'img'
    const src = srcVal.trim();
    if (src !== '') {
      const resolved = resolveWithParsedBase(src, parsedBase, baseOrigin);
      if (resolved !== null) {
        links.push({ rawHref: src, resolvedUrl: resolved, kind: 'img' });
      }
    }
  }

  return { preloads, links, hashAnchors, domIds };
}
