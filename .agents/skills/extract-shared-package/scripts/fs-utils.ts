/**
 * 共享文件枚举、相对路径解析、指纹快照与基础设施路径判定工具 (单向底盘, 无循环引用)。
 */
import {
  existsSync,
  lstatSync,
  readdirSync,
  readlinkSync,
  realpathSync,
  statSync,
} from 'node:fs';
import {
  dirname,
  extname,
  isAbsolute,
  join,
  posix,
  relative,
  resolve,
} from 'node:path';

import type { SimilarityCluster } from './types.ts';

const WIN_DRIVE_OR_UNC_RE = /^(?:[a-zA-Z]:|[\\/])/;

const MAX_SYMLINK_HOPS = 16;

function resolveRealTargetPath(targetAbs: string, hops = 0): string {
  if (hops > MAX_SYMLINK_HOPS) {
    throw new Error(`路径越界拒绝 (符号链接层级过深或存在循环): ${targetAbs}`);
  }
  const tail: string[] = [];
  let cursor = targetAbs;
  while (true) {
    if (existsSync(cursor)) {
      const base = realpathSync(cursor);
      return tail.length === 0 ? base : join(base, ...tail.reverse());
    }
    try {
      const st = lstatSync(cursor);
      if (st.isSymbolicLink()) {
        const linkTarget = readlinkSync(cursor);
        const parentDir = dirname(cursor);
        const realParent =
          parentDir === cursor
            ? parentDir
            : resolveRealTargetPath(parentDir, hops + 1);
        const resolved = resolve(realParent, linkTarget);
        const realDest = resolveRealTargetPath(resolved, hops + 1);
        return tail.length === 0 ? realDest : join(realDest, ...tail.reverse());
      }
    } catch (err) {
      if (err instanceof Error && err.message.includes('路径越界拒绝')) {
        throw err;
      }
      // 节点尚不存在, 继续向上寻找最深已存在祖先
    }
    const parent = dirname(cursor);
    if (parent === cursor) return targetAbs;
    tail.push(cursor.slice(parent.length).replace(/^[\\/]+/, ''));
    cursor = parent;
  }
}

/** 强制检验目标路径严格位于 repoRoot 内部, 彻底杜绝 ../ 与符号链接越界删改外部目录 */
export function assertInsideRepo(
  repoRoot: string,
  relPath: string,
  label: string,
): string {
  const rootAbs = resolve(repoRoot);
  const cleaned = relPath.trim();
  if (
    cleaned === '' ||
    isAbsolute(cleaned) ||
    WIN_DRIVE_OR_UNC_RE.test(cleaned)
  ) {
    throw new Error(
      `路径越界拒绝 (${label}): 必须为仓库内相对路径, 收到 "${relPath}"`,
    );
  }
  const normalizedInput = cleaned.replaceAll('\\', '/');
  const targetAbs = resolve(rootAbs, normalizedInput);
  const rel = relative(rootAbs, targetAbs).replaceAll('\\', '/');
  if (
    rel === '' ||
    rel === '.' ||
    rel === '..' ||
    rel.startsWith('../') ||
    isAbsolute(rel)
  ) {
    throw new Error(
      `路径越界拒绝 (${label}): "${relPath}" 试图脱离仓库根目录 ${rootAbs}`,
    );
  }
  const realRoot = existsSync(rootAbs) ? realpathSync(rootAbs) : rootAbs;
  const realTarget = resolveRealTargetPath(targetAbs);
  const realRel = relative(realRoot, realTarget).replaceAll('\\', '/');
  if (
    realRel === '' ||
    realRel === '.' ||
    realRel === '..' ||
    realRel.startsWith('../') ||
    isAbsolute(realRel)
  ) {
    throw new Error(
      `路径越界拒绝 (${label}): "${relPath}" 经符号链接指向仓库根目录 ${realRoot} 之外`,
    );
  }
  return rel;
}

const PROD_EXTS = new Set(['.ts', '.tsx', '.js', '.jsx', '.mts', '.mjs']);
const TS_EXTS = new Set(['.ts', '.tsx', '.mts']);

const SKIP_DIRS = new Set([
  'node_modules',
  '.git',
  '.turbo',
  'dist',
  'assets',
  'template',
  'template-skeletons',
  'bench',
  'docs',
  'mutants',
]);

const SKIP_PROD_SUFFIX_RE =
  /(?:\.(?:test|spec)\.(?:ts|tsx|mts|js|jsx|mjs)|\.(?:fixtures|smoke|node-smoke)\.ts|\.d\.m?ts)$/;

export function isInfraPath(relPath: string): boolean {
  return (
    relPath.includes('/scripts/') ||
    relPath.includes('/bin/') ||
    relPath.endsWith('.mjs')
  );
}

export function isProductionSourceFile(relPath: string): boolean {
  const ext = extname(relPath);
  if (!PROD_EXTS.has(ext)) return false;
  return !SKIP_PROD_SUFFIX_RE.test(relPath);
}

/** 递归遍历指定子目录下全部生产脚本 (用于 analyzer 与 package-lint 共享) */
export function walkFilesUnder(
  repoRoot: string,
  rootRelDir: string,
  filterFn: (relPath: string) => boolean,
): string[] {
  const out: string[] = [];
  const startAbs = join(repoRoot, rootRelDir);
  if (!existsSync(startAbs) || !statSync(startAbs).isDirectory()) return out;

  const walk = (dir: string): void => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      if (entry.isDirectory()) {
        if (!SKIP_DIRS.has(entry.name)) walk(join(dir, entry.name));
        continue;
      }
      if (!entry.isFile()) continue;
      const abs = join(dir, entry.name);
      const rel = relative(repoRoot, abs).replaceAll('\\', '/');
      if (filterFn(rel)) out.push(rel);
    }
  };
  walk(startAbs);
  return out.sort();
}

export function walkPackageSourceFiles(
  repoRoot: string,
  pkgDir: string,
): string[] {
  return walkFilesUnder(repoRoot, pkgDir, isProductionSourceFile);
}

export function walkTsFiles(repoRoot: string, relDir: string): string[] {
  return walkFilesUnder(repoRoot, relDir, (rel) => TS_EXTS.has(extname(rel)));
}

/** 将相对导入解析到仓内真实存在的文件 (兼容 POSIX 风格、目录尾斜杠、ESM `.js/.jsx -> .ts/.tsx` 与目录索引) */
export function resolveRelativeModuleTarget(
  fromRepoRel: string,
  specifier: string,
  candidateFiles: ReadonlySet<string>,
): string | null {
  const baseDir = posix.dirname(fromRepoRel.replaceAll('\\', '/'));
  const raw = posix
    .normalize(posix.join(baseDir, specifier.replaceAll('\\', '/')))
    .replace(/\/+$/, '');
  if (candidateFiles.has(raw)) return raw;

  if (raw.endsWith('.js') || raw.endsWith('.mjs') || raw.endsWith('.jsx')) {
    const extLen = raw.endsWith('.js') ? 3 : 4;
    const stem = raw.slice(0, -extLen);
    const tsExts = raw.endsWith('.jsx')
      ? ['.tsx', '.ts']
      : ['.ts', '.tsx', '.mts'];
    for (const tsExt of tsExts) {
      if (candidateFiles.has(`${stem}${tsExt}`)) return `${stem}${tsExt}`;
    }
  }

  for (const ext of [
    '.ts',
    '.tsx',
    '.mts',
    '.js',
    '.jsx',
    '.mjs',
    '/index.ts',
    '/index.tsx',
    '/index.mts',
    '/index.js',
    '/index.jsx',
    '/index.mjs',
  ]) {
    const candidate = `${raw}${ext}`;
    if (candidateFiles.has(candidate)) return candidate;
  }
  return null;
}

function segmentToRegex(seg: string): RegExp {
  const escaped = seg
    .replace(/[.+^${}()|[\]\\]/g, '\\$&')
    .replaceAll('*', '[^/]*')
    .replaceAll('?', '[^/]');
  return new RegExp(`^${escaped}$`);
}

function matchWorkspaceSegments(
  repoRoot: string,
  curRel: string,
  segments: readonly string[],
  segIdx: number,
  out: Set<string>,
): void {
  if (segIdx >= segments.length) {
    if (curRel !== '' && existsSync(join(repoRoot, curRel, 'package.json'))) {
      out.add(curRel);
    }
    return;
  }
  const seg = segments[segIdx]!;
  const curAbs = curRel === '' ? repoRoot : join(repoRoot, curRel);
  if (!existsSync(curAbs)) return;
  try {
    if (!statSync(curAbs).isDirectory()) return;
  } catch {
    return;
  }

  if (seg === '**') {
    matchWorkspaceSegments(repoRoot, curRel, segments, segIdx + 1, out);
    for (const entry of readdirSync(curAbs, { withFileTypes: true })) {
      if (!entry.isDirectory() || SKIP_DIRS.has(entry.name)) continue;
      if (entry.name.startsWith('.')) continue;
      const nextRel = curRel === '' ? entry.name : `${curRel}/${entry.name}`;
      matchWorkspaceSegments(repoRoot, nextRel, segments, segIdx, out);
    }
    return;
  }

  if (!seg.includes('*') && !seg.includes('?')) {
    const nextRel = curRel === '' ? seg : `${curRel}/${seg}`;
    if (existsSync(join(repoRoot, nextRel))) {
      matchWorkspaceSegments(repoRoot, nextRel, segments, segIdx + 1, out);
    }
    return;
  }

  const re = segmentToRegex(seg);
  for (const entry of readdirSync(curAbs, { withFileTypes: true })) {
    if (!entry.isDirectory() || SKIP_DIRS.has(entry.name)) continue;
    if (entry.name.startsWith('.')) continue;
    if (!re.test(entry.name)) continue;
    const nextRel = curRel === '' ? entry.name : `${curRel}/${entry.name}`;
    matchWorkspaceSegments(repoRoot, nextRel, segments, segIdx + 1, out);
  }
}

function normalizeWorkspacePattern(raw: string): string[] | null {
  const trimmed = raw
    .trim()
    .replaceAll('\\', '/')
    .replace(/^\.\//, '')
    .replace(/\/+$/, '');
  if (trimmed === '' || trimmed.startsWith('/')) return null;
  const segments = trimmed.split('/').filter((s) => s !== '' && s !== '.');
  if (segments.length === 0 || segments.some((s) => s === '..')) return null;
  return segments;
}

/** 解析根 package.json workspaces (支持数组、{ packages } 对象、多级通配、显式目录与 ! 排除规则) */
export function expandWorkspaceDirs(
  repoRoot: string,
  rawWorkspaces: unknown,
): string[] {
  let rawPatterns: unknown[] = [];
  if (Array.isArray(rawWorkspaces)) {
    rawPatterns = rawWorkspaces;
  } else if (
    rawWorkspaces !== null &&
    typeof rawWorkspaces === 'object' &&
    Array.isArray((rawWorkspaces as Record<string, unknown>).packages)
  ) {
    rawPatterns = (rawWorkspaces as { packages: unknown[] }).packages;
  }

  const included = new Set<string>();
  const excluded = new Set<string>();
  for (const item of rawPatterns) {
    if (typeof item !== 'string') continue;
    const isNegated = item.trim().startsWith('!');
    const pattern = isNegated ? item.trim().slice(1) : item;
    const segments = normalizeWorkspacePattern(pattern);
    if (segments === null) continue;
    matchWorkspaceSegments(
      repoRoot,
      '',
      segments,
      0,
      isNegated ? excluded : included,
    );
  }

  return [...included].filter((d) => !excluded.has(d)).sort();
}

/** 构造用于台账抑制判定的统一成员摘要快照 */
export function buildMemberDigests(
  cluster: Pick<SimilarityCluster, 'members'>,
): Record<string, string> {
  const digests: Record<string, string> = {};
  for (const m of cluster.members) {
    digests[`${m.file}#${m.symbolName}`] = m.rawDigest;
  }
  return digests;
}
