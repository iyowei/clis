/**
 * 高性能零外部依赖 HTML 与 HTTP `Link` 预加载/链接/锚点扫描器 (`html-scan.ts`)。
 * - 剥离注释与 `<script>` / `<style>` 内容后再做单趟标签扫描, 避免 JS 字符串误报死链;
 * - 热路径零多余对象分配: 非链接/资源标签仅在含 `id` 时提取锚点, 根相对 URL 走零 `new URL()` 拼接快路径。
 */
import {
  isWordCode,
  scanHtmlTags,
  stripHtmlComments,
  stripNonMarkup,
} from './html-scan-linear.ts';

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
  readonly kind:
    'anchor' | 'link' | 'img' | 'script' | 'stylesheet' | 'media' | 'iframe';
  readonly hash?: string;
}

export interface HtmlScanResult {
  readonly preloads: readonly PreloadEntry[];
  readonly links: readonly ScannedLink[];
  readonly hashAnchors: readonly string[];
  readonly domIds: ReadonlySet<string>;
}

const LINK_REL_RE = /;\s*rel\s*=\s*"?([^";\s]+)"?/i;
const LINK_AS_RE = /;\s*as\s*=\s*"?([^";\s]+)"?/i;

function hasUnsafeRootRelChar(value: string): boolean {
  for (let i = 0; i < value.length; i += 1) {
    const c = value.charCodeAt(i);
    if (c <= 32 || c === 92 /* '\\' */) return true;
  }
  return false;
}
const ATTR_RE =
  /([a-zA-Z_:][a-zA-Z0-9_.:-]*)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+)))?/g;
const ID_ATTR_FAST_RE = /\bid\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'=<>`]+))/i;
const NON_HTTP_SCHEME_RE = /^(?:mailto:|tel:|javascript:|data:|blob:|about:)/i;

const HTML_ATTR_ENTITY_RE = /&(?:amp|quot|apos|lt|gt|#38|#39|#x26|#x27);/gi;
const HTML_ATTR_ENTITY_MAP: Readonly<Record<string, string>> = {
  '&amp;': '&',
  '&#38;': '&',
  '&#x26;': '&',
  '&quot;': '"',
  '&apos;': "'",
  '&#39;': "'",
  '&#x27;': "'",
  '&lt;': '<',
  '&gt;': '>',
};

/** 轻量解码 HTML 属性内常见字符实体 (无 `&` 时零分配快路径) */
function decodeHtmlAttrEntities(value: string): string {
  if (!value.includes('&')) return value;
  return value.replace(
    HTML_ATTR_ENTITY_RE,
    (m) => HTML_ATTR_ENTITY_MAP[m.toLowerCase()] ?? m,
  );
}
const LINK_RESOURCE_RELS = new Set([
  'icon',
  'shortcut',
  'apple-touch-icon',
  'manifest',
  'canonical',
]);
const RESOURCE_TAGS = new Set([
  'a',
  'link',
  'img',
  'source',
  'video',
  'audio',
  'iframe',
  'area',
]);

/** 按 HTML Living Standard 解析 `srcset` 候选 URL 列表 (兼容 URL 内逗号与 1x/800w 描述符) */
export function parseSrcsetUrls(rawSrcset: string): string[] {
  const out: string[] = [];
  const len = rawSrcset.length;
  let i = 0;
  while (i < len) {
    while (i < len) {
      const c = rawSrcset.charCodeAt(i);
      if (c > 32 && c !== 44 /* ',' */) break;
      i += 1;
    }
    if (i >= len) break;
    const urlStart = i;
    while (i < len && rawSrcset.charCodeAt(i) > 32) {
      i += 1;
    }
    let url = rawSrcset.slice(urlStart, i);
    // 无描述符且以逗号结尾时直接剥离尾逗号继续解析下一个候选
    if (url.endsWith(',')) {
      while (url.endsWith(',')) url = url.slice(0, -1);
      if (url !== '') out.push(url);
      continue;
    }
    if (url !== '') out.push(url);
    // 跳过可选宽度/像素密度描述符直至逗号分隔符
    let parenDepth = 0;
    while (i < len) {
      const ch = rawSrcset.charCodeAt(i);
      if (ch === 40 /* '(' */) parenDepth += 1;
      else if (ch === 41 /* ')' */ && parenDepth > 0) parenDepth -= 1;
      else if (ch === 44 /* ',' */ && parenDepth === 0) {
        i += 1;
        break;
      }
      i += 1;
    }
  }
  return out;
}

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
    let cursor = 0;
    while (cursor < header.length) {
      const open = header.indexOf('<', cursor);
      if (open === -1) break;
      const close = header.indexOf('>', open + 1);
      if (close === -1) break;
      const rawHref = header.slice(open + 1, close).trim();
      let paramsEnd = header.indexOf(',', close + 1);
      if (paramsEnd === -1) paramsEnd = header.length;
      const params = header.slice(close + 1, paramsEnd);
      cursor = paramsEnd < header.length ? paramsEnd + 1 : header.length;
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
  let search = 0;
  let nextGt = -1;
  while (search < html.length) {
    const lt = html.indexOf('<', search);
    if (lt === -1) break;
    const c1 = html.charCodeAt(lt + 1);
    if (
      (c1 !== 115 /* s */ && c1 !== 83) /* S */ ||
      lt + 7 > html.length ||
      html.slice(lt + 1, lt + 7).toLowerCase() !== 'script'
    ) {
      search = lt + 1;
      continue;
    }
    const afterIdx = lt + 7;
    if (afterIdx < html.length && isWordCode(html.charCodeAt(afterIdx))) {
      search = lt + 1;
      continue;
    }
    if (nextGt < afterIdx) nextGt = html.indexOf('>', afterIdx);
    if (nextGt === -1) break;
    const rawAttrs = html.slice(afterIdx, nextGt);
    search = nextGt + 1;
    if (!/\bsrc\s*=/.test(rawAttrs)) continue;
    ATTR_RE.lastIndex = 0;
    let am: RegExpExecArray | null;
    while ((am = ATTR_RE.exec(rawAttrs)) !== null) {
      if (am[1]!.toLowerCase() !== 'src') continue;
      const src = decodeHtmlAttrEntities(
        (am[2] ?? am[3] ?? am[4] ?? '').trim(),
      );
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

  const withoutComments = stripHtmlComments(html);
  extractScriptSrcLinks(withoutComments, parsedBase, baseOrigin, links);

  const stripped = stripNonMarkup(withoutComments);
  scanHtmlTags(stripped, (tag, rawAttrs) => {
    if (rawAttrs === '') return;

    // 非链接/资源标签快速路径: 仅检查 id 属性, 零对象分配
    if (!RESOURCE_TAGS.has(tag)) {
      if (rawAttrs.includes('id') || rawAttrs.includes('ID')) {
        const idMatch = ID_ATTR_FAST_RE.exec(rawAttrs);
        const idVal = decodeHtmlAttrEntities(
          (idMatch?.[1] ?? idMatch?.[2] ?? idMatch?.[3] ?? '').trim(),
        );
        if (idVal !== '') domIds.add(idVal);
      }
      return;
    }

    let idVal = '';
    let nameVal = '';
    let hrefVal = '';
    let srcVal = '';
    let srcsetVal = '';
    let posterVal = '';
    let relVal = '';
    let asVal = '';
    ATTR_RE.lastIndex = 0;
    let am: RegExpExecArray | null;
    while ((am = ATTR_RE.exec(rawAttrs)) !== null) {
      const k = am[1]!.toLowerCase();
      const v = decodeHtmlAttrEntities(am[2] ?? am[3] ?? am[4] ?? '');
      if (k === 'id') idVal = v;
      else if (k === 'href') hrefVal = v;
      else if (k === 'src') srcVal = v;
      else if (k === 'srcset') srcsetVal = v;
      else if (k === 'poster') posterVal = v;
      else if (k === 'rel') relVal = v;
      else if (k === 'as') asVal = v;
      else if (k === 'name') nameVal = v;
    }

    if (idVal.trim() !== '') domIds.add(idVal.trim());

    if (tag === 'a' || tag === 'area') {
      if (tag === 'a' && nameVal.trim() !== '') domIds.add(nameVal.trim());
      const href = hrefVal.trim();
      if (href === '') return;
      if (href.charCodeAt(0) === 35 /* '#' */) {
        const targetId = href.slice(1).trim();
        if (targetId !== '' && targetId.toLowerCase() !== 'top') {
          hashAnchors.push(targetId);
        }
        return;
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
      return;
    }

    if (tag === 'link') {
      const href = hrefVal.trim();
      if (href === '' || relVal === '') return;
      const relTokens = relVal.toLowerCase().split(/\s+/).filter(Boolean);
      const isModulePreload = relTokens.includes('modulepreload');
      const isPreload = !isModulePreload && relTokens.includes('preload');
      const isStylesheet =
        !isModulePreload && !isPreload && relTokens.includes('stylesheet');
      const isOtherResource =
        !isModulePreload &&
        !isPreload &&
        !isStylesheet &&
        relTokens.some((tok) => LINK_RESOURCE_RELS.has(tok));
      if (!isModulePreload && !isPreload && !isStylesheet && !isOtherResource) {
        return;
      }
      const resolved = resolveWithParsedBase(href, parsedBase, baseOrigin);
      if (resolved === null) return;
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
          kind: isStylesheet ? 'stylesheet' : 'link',
        });
      }
      return;
    }

    const pushCandidate = (raw: string, kind: ScannedLink['kind']): void => {
      const trimmed = raw.trim();
      if (trimmed === '') return;
      const resolved = resolveWithParsedBase(trimmed, parsedBase, baseOrigin);
      if (resolved !== null) {
        links.push({ rawHref: trimmed, resolvedUrl: resolved, kind });
      }
    };

    if (tag === 'img') {
      pushCandidate(srcVal, 'img');
      if (srcsetVal.trim() !== '') {
        for (const candidate of parseSrcsetUrls(srcsetVal)) {
          pushCandidate(candidate, 'img');
        }
      }
      return;
    }

    if (tag === 'iframe') {
      pushCandidate(srcVal, 'iframe');
      return;
    }

    // source / video / audio
    pushCandidate(srcVal, 'media');
    if (posterVal.trim() !== '') pushCandidate(posterVal, 'img');
    if (srcsetVal.trim() !== '') {
      for (const candidate of parseSrcsetUrls(srcsetVal)) {
        pushCandidate(candidate, 'media');
      }
    }
  });

  return { preloads, links, hashAnchors, domIds };
}
