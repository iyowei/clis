/**
 * HTML 扫描线性时间辅助原语 (`html-scan-linear.ts`):
 * 以手写索引扫描替代可回溯正则, 防止恶意未闭合标签/注释/脚本起始符导致 ReDoS 无限阻塞。
 */

export function isHtmlWhitespaceCode(code: number): boolean {
  return (
    (code >= 9 && code <= 13) ||
    code === 32 ||
    code === 0xa0 ||
    code === 0x1680 ||
    (code >= 0x2000 && code <= 0x200a) ||
    code === 0x2028 ||
    code === 0x2029 ||
    code === 0x202f ||
    code === 0x205f ||
    code === 0x3000 ||
    code === 0xfeff
  );
}

export function isWordCode(code: number): boolean {
  return (
    (code >= 48 && code <= 57) ||
    (code >= 65 && code <= 90) ||
    (code >= 97 && code <= 122) ||
    code === 95
  );
}

function isAsciiAlphaCode(code: number): boolean {
  return (code >= 65 && code <= 90) || (code >= 97 && code <= 122);
}

/**
 * 线性时间剥离完整 HTML 注释 (成对 `<!-- ... -->`), 防重复未闭合注释起始符导致的回溯型 ReDoS。
 * 语义与原 `/<!--[\s\S]*?-->/g` 一致: 仅替换成对闭合注释, 未闭合起始符原样保留。
 */
export function stripHtmlComments(html: string): string {
  if (!html.includes('<!--')) return html;
  const parts: string[] = [];
  let pos = 0;
  let cursor = 0;
  while (cursor < html.length) {
    const open = html.indexOf('<!--', cursor);
    if (open === -1) break;
    const close = html.indexOf('-->', open + 4);
    if (close === -1) break;
    parts.push(html.slice(pos, open), ' ');
    pos = close + 3;
    cursor = pos;
  }
  if (pos === 0) return html;
  parts.push(html.slice(pos));
  return parts.join('');
}

/**
 * 线性时间剥离完整 `<script ...>...</script>` / `<style ...>...</style>` 块,
 * 防重复 `<script`/`<style` 起始符触发 `[^>]*` + `[\s\S]*?` 回溯型 ReDoS。
 */
export function stripNonMarkup(html: string): string {
  if (
    !html.includes('<script') &&
    !html.includes('<SCRIPT') &&
    !html.includes('<style') &&
    !html.includes('<STYLE')
  ) {
    return html;
  }
  const lower = html.toLowerCase();
  const lastClose: Record<'script' | 'style', number> = {
    script: lower.lastIndexOf('</script>'),
    style: lower.lastIndexOf('</style>'),
  };
  const parts: string[] = [];
  let pos = 0;
  let search = 0;
  let nextGt = -1;
  const findGt = (from: number): number => {
    if (nextGt < from) nextGt = lower.indexOf('>', from);
    return nextGt;
  };
  while (search < lower.length) {
    const lt = lower.indexOf('<', search);
    if (lt === -1) break;
    if (lower.charCodeAt(lt + 1) !== 115 /* 's' */) {
      search = lt + 1;
      continue;
    }
    let name: 'script' | 'style' | null = null;
    if (lower.startsWith('<script', lt)) name = 'script';
    else if (lower.startsWith('<style', lt)) name = 'style';
    if (name === null) {
      search = lt + 1;
      continue;
    }
    const afterIdx = lt + name.length + 1;
    if (afterIdx < lower.length && isWordCode(lower.charCodeAt(afterIdx))) {
      search = lt + 1;
      continue;
    }
    const gt = findGt(afterIdx);
    if (gt === -1) break;
    const closeToken = name === 'script' ? '</script>' : '</style>';
    if (lastClose[name] <= gt) {
      search = lt + 1;
      continue;
    }
    const closeIdx = lower.indexOf(closeToken, gt + 1);
    if (closeIdx === -1) {
      search = lt + 1;
      continue;
    }
    parts.push(html.slice(pos, lt), ' ');
    pos = closeIdx + closeToken.length;
    search = pos;
  }
  if (pos === 0) return html;
  parts.push(html.slice(pos));
  return parts.join('');
}

/** 线性扫描全部 HTML 起始标签 (`<name attr...>`), 回调标签小写名与原始属性串 */
export function scanHtmlTags(
  html: string,
  onTag: (tagName: string, rawAttrs: string) => void,
): void {
  let search = 0;
  let nextGt = -1;
  const findGt = (from: number): number => {
    if (nextGt < from) nextGt = html.indexOf('>', from);
    return nextGt;
  };
  while (search < html.length) {
    const lt = html.indexOf('<', search);
    if (lt === -1) break;
    let i = lt + 1;
    if (i >= html.length || !isAsciiAlphaCode(html.charCodeAt(i))) {
      search = lt + 1;
      continue;
    }
    const nameStart = i;
    i += 1;
    while (i < html.length) {
      const code = html.charCodeAt(i);
      if (isWordCode(code) || code === 45 /* '-' */) i += 1;
      else break;
    }
    const nameEnd = i;
    if (
      nameEnd >= html.length ||
      !isHtmlWhitespaceCode(html.charCodeAt(nameEnd))
    ) {
      search = lt + 1;
      continue;
    }
    const gt = findGt(nameEnd + 1);
    if (gt === -1) break;
    if (gt < nameEnd + 2) {
      // `<a >` 无属性内容, 与原正则 [^>]+ 语义一致不匹配
      search = lt + 1;
      continue;
    }
    let k = nameEnd;
    while (k < gt && isHtmlWhitespaceCode(html.charCodeAt(k))) k += 1;
    const rawAttrs = k < gt ? html.slice(k, gt) : html.slice(nameEnd + 1, gt);
    onTag(html.slice(nameStart, nameEnd).toLowerCase(), rawAttrs);
    search = gt + 1;
  }
}
