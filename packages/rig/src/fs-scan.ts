/**
 * 跨平台安全文件遍历、绝对路径可执行文件解析与零子进程 Git 提交读取原语。
 */
import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs';
import {
  delimiter,
  extname,
  isAbsolute,
  join,
  relative,
  resolve,
} from 'node:path';

const IGNORED_DIRS: ReadonlySet<string> = new Set([
  '.git',
  '.hg',
  '.svn',
  'node_modules',
  'dist',
  'build',
  '.next',
  '.nuxt',
  '.turbo',
  'coverage',
  '.nyc_output',
  'target',
  'vendor',
  '.venv',
  'venv',
  '__pycache__',
  'logs',
  'tmp',
]);

const SOURCE_EXTS: ReadonlySet<string> = new Set([
  '.ts',
  '.tsx',
  '.mts',
  '.cts',
  '.js',
  '.jsx',
  '.mjs',
  '.cjs',
  '.go',
  '.rs',
  '.py',
  '.java',
  '.kt',
]);

export interface ScannedSourceFile {
  readonly absPath: string;
  readonly relPath: string;
  readonly ext: string;
  readonly content: string;
}

/** 将相对路径规范为跨平台正斜杠展示形态 (避免 Windows 反斜杠漂移) */
export function toPosixRelPath(rootDir: string, absPath: string): string {
  return relative(rootDir, absPath).replaceAll('\\', '/');
}

export function isInsideDir(rootDir: string, targetPath: string): boolean {
  const rel = relative(resolve(rootDir), resolve(targetPath));
  return rel === '' || (!rel.startsWith('..') && !isAbsolute(rel));
}

export function safeReadText(
  absPath: string,
  maxBytes = 256_000,
): string | null {
  try {
    const st = statSync(absPath);
    if (!st.isFile() || st.size > maxBytes) return null;
    return readFileSync(absPath, 'utf8');
  } catch {
    return null;
  }
}

const NON_RUNTIME_DIRS: ReadonlySet<string> = new Set([
  'test',
  'tests',
  '__tests__',
  'benchmarks',
  'try',
  'examples',
  'playground',
  'fixtures',
]);

export function scanSourceFiles(
  rootDir: string,
  options: {
    readonly maxFiles?: number;
    readonly maxBytesPerFile?: number;
    readonly includeTests?: boolean;
  } = {},
): ScannedSourceFile[] {
  const maxFiles = options.maxFiles ?? 300;
  const maxBytesPerFile = options.maxBytesPerFile ?? 128_000;
  const includeTests = options.includeTests ?? false;
  const results: ScannedSourceFile[] = [];

  const walk = (dir: string, depth: number): void => {
    if (depth > 8 || results.length >= maxFiles) return;
    let entries;
    try {
      entries = readdirSync(dir, { withFileTypes: true });
    } catch {
      return;
    }
    entries.sort((a, b) => a.name.localeCompare(b.name));
    for (const entry of entries) {
      if (results.length >= maxFiles) return;
      if (entry.isDirectory()) {
        if (IGNORED_DIRS.has(entry.name)) continue;
        if (!includeTests && NON_RUNTIME_DIRS.has(entry.name)) {
          continue;
        }
        walk(join(dir, entry.name), depth + 1);
        continue;
      }
      if (!entry.isFile()) continue;
      const ext = extname(entry.name).toLowerCase();
      if (!SOURCE_EXTS.has(ext)) continue;
      if (!includeTests && /\.(?:test|spec)\.[^.]+$/i.test(entry.name)) {
        continue;
      }
      const absPath = join(dir, entry.name);
      const content = safeReadText(absPath, maxBytesPerFile);
      if (content === null) continue;
      results.push({
        absPath,
        relPath: toPosixRelPath(rootDir, absPath),
        ext,
        content,
      });
    }
  };

  walk(rootDir, 0);
  return results;
}

function resolveGitDir(cur: string, dotGit: string): string {
  if (!statSync(dotGit).isFile()) return dotGit;
  const ptr = readFileSync(dotGit, 'utf8').trim();
  const m = /^gitdir:\s*(.+)$/i.exec(ptr);
  return m?.[1] ? resolve(cur, m[1].trim()) : dotGit;
}

function readShaFromGitRef(gitDir: string, targetRef: string): string | null {
  const refPath = join(gitDir, targetRef);
  if (existsSync(refPath)) {
    const sha = readFileSync(refPath, 'utf8').trim();
    if (/^[0-9a-f]{40}$/i.test(sha)) return sha.slice(0, 12);
  }
  const packed = safeReadText(join(gitDir, 'packed-refs'));
  if (!packed) return null;
  for (const line of packed.split('\n')) {
    const parts = line.trim().split(/\s+/);
    if (parts.length >= 2 && parts[1] === targetRef && parts[0]) {
      return parts[0].slice(0, 12);
    }
  }
  return null;
}

/** 零子进程读取 Git HEAD 提交 SHA (兼容普通仓库与 worktree) */
export function readGitCommitFast(repoDir: string): string | null {
  let cur = resolve(repoDir);
  for (let i = 0; i < 6; i += 1) {
    const dotGit = join(cur, '.git');
    if (existsSync(dotGit)) {
      try {
        const gitDir = resolveGitDir(cur, dotGit);
        const head = readFileSync(join(gitDir, 'HEAD'), 'utf8').trim();
        if (/^[0-9a-f]{40}$/i.test(head)) return head.slice(0, 12);
        const refMatch = /^ref:\s*(.+)$/.exec(head);
        return refMatch?.[1]
          ? readShaFromGitRef(gitDir, refMatch[1].trim())
          : null;
      } catch {
        return null;
      }
    }
    const parent = resolve(cur, '..');
    if (parent === cur) break;
    cur = parent;
  }
  return null;
}

/**
 * 仅从 PATH 解析绝对可执行文件路径，禁止返回裸命令名
 * (避免 Windows CreateProcessW 优先搜索 cwd 导致任意目录二进制劫持)。
 */
export function resolveExecutableOnPath(
  name: string,
  env: Readonly<Record<string, string | undefined>> = process.env,
  platform: NodeJS.Platform = process.platform,
): string | null {
  if (!name || name.includes('/') || name.includes('\\')) {
    return existsSync(name) ? resolve(name) : null;
  }
  const rawPath = (env.PATH ?? env.Path ?? '').trim();
  if (!rawPath) return null;
  const exts =
    platform === 'win32'
      ? (env.PATHEXT ?? '.EXE;.CMD;.BAT')
          .split(';')
          .map((e) => e.trim().toLowerCase())
          .filter(Boolean)
      : [''];
  for (const dir of rawPath.split(delimiter)) {
    const cleanDir = dir.trim();
    if (!cleanDir) continue;
    for (const ext of exts) {
      const candidate = join(cleanDir, `${name}${ext}`);
      try {
        if (statSync(candidate).isFile()) return candidate;
      } catch {
        // 继续尝试下一候选目录
      }
    }
  }
  return null;
}
