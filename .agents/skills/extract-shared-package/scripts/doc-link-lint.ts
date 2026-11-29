/**
 * Markdown 围栏剥离、仓库 GitHub slug 解析与包 README 孤儿文档入链校验器。
 */
import { existsSync, readFileSync } from 'node:fs';
import { join, posix } from 'node:path';

function isPlainObj(v: unknown): v is Record<string, unknown> {
  return v !== null && typeof v === 'object' && !Array.isArray(v);
}

export function stripFencedCode(content: string): string {
  let fenceChar: string | null = null;
  let fenceLen = 0;
  return content
    .split('\n')
    .map((line) => {
      if (fenceChar === null) {
        const open = line.match(/^\s*(`{3,}|~{3,})(.*)$/);
        const info = open?.[2] ?? '';
        if (open !== null && (open[1]![0] !== '`' || !info.includes('`'))) {
          fenceChar = open[1]![0]!;
          fenceLen = open[1]!.length;
          return '';
        }
        return line;
      }
      const close = line.match(/^\s*(`{3,}|~{3,})\s*$/);
      if (
        close !== null &&
        close[1]![0] === fenceChar &&
        close[1]!.length >= fenceLen
      ) {
        fenceChar = null;
        fenceLen = 0;
      }
      return '';
    })
    .join('\n');
}

function parseGithubSlug(raw: string): string | null {
  const m = raw.match(
    /(?:github\.com[:/]|^github:)([A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+?)(?:\.git)?\/?$/,
  );
  if (m?.[1] !== undefined) return m[1].toLowerCase();
  return /^[A-Za-z0-9_.-]+\/[A-Za-z0-9_.-]+$/.test(raw)
    ? raw.toLowerCase()
    : null;
}

function resolveSelfGithubMatcher(
  repoRoot?: string,
): (ownerRepo: string) => boolean {
  if (repoRoot === undefined) return (slug) => slug === 'iyowei/clis';
  const slugs = new Set<string>();
  let repoShort = '';
  const pkgPath = join(repoRoot, 'package.json');
  if (existsSync(pkgPath)) {
    try {
      const pkg = JSON.parse(readFileSync(pkgPath, 'utf8')) as Record<
        string,
        unknown
      >;
      if (typeof pkg.name === 'string')
        repoShort = pkg.name.replace(/^@[^/]+\//, '').toLowerCase();
      const repoVal = isPlainObj(pkg.repository)
        ? pkg.repository.url
        : pkg.repository;
      const parsed =
        typeof repoVal === 'string' ? parseGithubSlug(repoVal.trim()) : null;
      if (parsed !== null) slugs.add(parsed);
    } catch {
      // 忽略异常 package.json
    }
  }
  const gitCfg = join(repoRoot, '.git', 'config');
  if (existsSync(gitCfg)) {
    for (const m of readFileSync(gitCfg, 'utf8').matchAll(
      /^\s*url\s*=\s*(\S+)\s*$/gm,
    )) {
      const parsed = parseGithubSlug(m[1]!);
      if (parsed !== null) slugs.add(parsed);
    }
  }
  if (slugs.size > 0) return (slug) => slugs.has(slug);
  if (repoShort !== '') return (slug) => slug.endsWith(`/${repoShort}`);
  return (slug) => slug === 'iyowei/clis';
}

export function hasMarkdownLinkToPkgReadme(
  docText: string,
  docFile: string,
  cleanPkgDir: string,
  repoRoot?: string,
): boolean {
  const stripped = stripFencedCode(docText);
  const baseDir = posix.dirname(docFile);
  const isSelfRepo = resolveSelfGithubMatcher(repoRoot);
  const escapedDir = cleanPkgDir.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const readmeRe = new RegExp(
    `^${escapedDir}/README(?:\\.[^/]+)?(?:\\.md)?$`,
    'i',
  );

  for (const m of stripped.matchAll(/\]\(\s*<?([^)\s>]+)>?(?:\s+[^)]*)?\)/g)) {
    const raw = m[1]!;
    if (raw.startsWith('#') || raw.startsWith('//')) continue;
    let resolved = '';
    if (raw.includes('://')) {
      const gh = raw.match(
        /^https?:\/\/github\.com\/([^/]+\/[^/]+)\/(?:blob|tree)\/[^/]+\/([^#?\s]+)/i,
      );
      if (gh === null || !isSelfRepo(gh[1]!.toLowerCase())) continue;
      resolved = posix.normalize(gh[2]!).replace(/\/+$/, '');
    } else if (/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(raw)) {
      continue;
    } else {
      const pathPart = (raw.split('#')[0] ?? '').split('?')[0] ?? '';
      if (pathPart === '') continue;
      const joined = pathPart.startsWith('/')
        ? pathPart.slice(1)
        : posix.join(baseDir, pathPart);
      resolved = posix.normalize(joined).replace(/\/+$/, '');
    }
    if (resolved === cleanPkgDir || readmeRe.test(resolved)) return true;
  }
  return false;
}

export function checkRootDocRegistrations(
  repoRoot: string,
  cleanPkgDir: string,
  pkgName: string,
  isPrivate: boolean,
  violations: string[],
): void {
  const needsReadmeLink =
    existsSync(join(repoRoot, cleanPkgDir, 'README.md')) &&
    !existsSync(join(repoRoot, cleanPkgDir, 'docs', 'README.md'));
  // 私有内部共享库仅在工程文档总索引 (docs/README.md) 登记, 不强求写入根目录 README
  const docFiles = isPrivate
    ? ['docs/README.md']
    : ['README.md', 'README.zh-CN.md', 'docs/README.md'];

  const escapeRe = (s: string): string =>
    s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const pkgNameRe = new RegExp(
    `(?:^|[^a-zA-Z0-9_/-])${escapeRe(pkgName)}(?:$|[^a-zA-Z0-9_-])`,
  );
  const pkgDirRe = new RegExp(
    `(?:^|[^a-zA-Z0-9_-])${escapeRe(cleanPkgDir)}(?:$|/|[^a-zA-Z0-9_-])`,
  );

  for (const docFile of docFiles) {
    const docAbs = join(repoRoot, docFile);
    if (!existsSync(docAbs)) continue;
    const text = readFileSync(docAbs, 'utf8');
    const stripped = stripFencedCode(text);
    if (!pkgNameRe.test(stripped) && !pkgDirRe.test(stripped)) {
      violations.push(`${docFile} 尚未登记共享库 ${pkgName}`);
      continue;
    }
    if (
      needsReadmeLink &&
      !hasMarkdownLinkToPkgReadme(text, docFile, cleanPkgDir, repoRoot)
    ) {
      const rel =
        docFile === 'docs/README.md'
          ? `../${cleanPkgDir}/README.md`
          : `${cleanPkgDir}/README.md`;
      violations.push(
        `${docFile} 登记 ${pkgName} 时须包含指向 ${rel} 的 Markdown 链接 (防止零入链孤儿包 README)`,
      );
    }
  }
}
