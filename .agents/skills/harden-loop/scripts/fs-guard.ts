/**
 * 路径安全围栏、SHA-256 指纹、隔离环境、快照与无损恢复底盘 (零循环依赖)。
 */
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  copyFileSync,
  existsSync,
  lstatSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  readlinkSync,
  realpathSync,
  rmSync,
  statSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, isAbsolute, join, relative, resolve } from 'node:path';

const WIN_DRIVE_OR_ROOT_RE = /^(?:[a-zA-Z]:|[\\/])/;
const MAX_SYMLINK_HOPS = 16;

export const SKIP_DIRS: ReadonlySet<string> = new Set([
  'node_modules',
  '.git',
  '.turbo',
  'dist',
  'coverage',
  'mutants',
]);

export function sha256Hex(content: string | Uint8Array, len = 16): string {
  return createHash('sha256').update(content).digest('hex').slice(0, len);
}

export function sha256File(absPath: string, len = 16): string {
  if (!existsSync(absPath)) return 'missing';
  return sha256Hex(readFileSync(absPath), len);
}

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
    }
    const parent = dirname(cursor);
    if (parent === cursor) return targetAbs;
    tail.push(cursor.slice(parent.length).replace(/^[\\/]+/, ''));
    cursor = parent;
  }
}

/** 强制检验目标路径严格位于 repoRoot 内部 (防 ../、反斜杠穿越、盘符/UNC 与多跳相对软链逃逸) */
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
    WIN_DRIVE_OR_ROOT_RE.test(cleaned)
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

/** 构造覆盖 POSIX + Windows 全套变量的隔离家目录环境 (清理大小写冲突键并预建 AppData 子目录) */
export function buildIsolatedEnv(
  isolatedHome: string,
  extra: Record<string, string> = {},
  baseEnv: NodeJS.ProcessEnv = process.env,
): Record<string, string> {
  const xdgConfig = join(isolatedHome, '.config');
  const appData = join(isolatedHome, 'AppData', 'Roaming');
  const localAppData = join(isolatedHome, 'AppData', 'Local');
  mkdirSync(xdgConfig, { recursive: true });
  mkdirSync(appData, { recursive: true });
  mkdirSync(localAppData, { recursive: true });

  const overrides: Record<string, string> = {
    HOME: isolatedHome,
    USERPROFILE: isolatedHome,
    XDG_CONFIG_HOME: xdgConfig,
    APPDATA: appData,
    LOCALAPPDATA: localAppData,
    LC_ALL: 'C',
    LANG: 'C',
    ...extra,
  };
  const overrideUpper = new Set(
    Object.keys(overrides).map((k) => k.toUpperCase()),
  );
  const env: Record<string, string> = {};
  for (const [k, v] of Object.entries(baseEnv)) {
    if (v === undefined || overrideUpper.has(k.toUpperCase())) continue;
    env[k] = v;
  }
  return { ...env, ...overrides };
}

/** 创建临时隔离目录, 并在回调后自动清理 */
export function withTempIsolatedHome<T>(
  prefix: string,
  fn: (homeDir: string, env: Record<string, string>) => T,
): T {
  const dir = mkdtempSync(join(tmpdir(), prefix));
  try {
    return fn(dir, buildIsolatedEnv(dir));
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

/** 递归收集目录内全部普通文件 (相对 repoRoot, POSIX 分隔, 跳过构建产物与隐藏版本库目录) */
export function walkTargetFiles(repoRoot: string, targetRel: string): string[] {
  const safeTarget = assertInsideRepo(repoRoot, targetRel, '--target');
  const startAbs = join(repoRoot, safeTarget);
  if (!existsSync(startAbs) || !statSync(startAbs).isDirectory()) {
    throw new Error(`目标目录不存在或非目录: ${safeTarget}`);
  }
  const out: string[] = [];
  const walk = (cur: string): void => {
    for (const entry of readdirSync(cur, { withFileTypes: true })) {
      if (entry.isDirectory()) {
        if (!SKIP_DIRS.has(entry.name)) walk(join(cur, entry.name));
        continue;
      }
      if (!entry.isFile()) continue;
      const abs = join(cur, entry.name);
      out.push(relative(repoRoot, abs).replaceAll('\\', '/'));
    }
  };
  walk(startAbs);
  return out.sort();
}

/** 将 target 目录内全部文件抓取为基线快照并返回各文件 SHA-256 */
export function captureTargetSnapshot(
  repoRoot: string,
  targetRel: string,
  snapshotDir: string,
): Record<string, string> {
  const files = walkTargetFiles(repoRoot, targetRel);
  mkdirSync(snapshotDir, { recursive: true });
  const hashes: Record<string, string> = {};
  for (const rel of files) {
    const srcAbs = join(repoRoot, rel);
    const dstAbs = join(snapshotDir, rel);
    mkdirSync(dirname(dstAbs), { recursive: true });
    copyFileSync(srcAbs, dstAbs);
    hashes[rel] = sha256File(srcAbs);
  }
  return hashes;
}

/** 比对当前目标目录与基线快照, 返回变更与新增/删除清单 */
export function diffTargetAgainstBaseline(
  repoRoot: string,
  targetRel: string,
  baselineHashes: Readonly<Record<string, string>>,
): { modified: string[]; added: string[]; deleted: string[]; all: string[] } {
  const currentFiles = walkTargetFiles(repoRoot, targetRel);
  const currentSet = new Set(currentFiles);
  const modified: string[] = [];
  const added: string[] = [];
  const deleted: string[] = [];

  for (const rel of currentFiles) {
    const baseHash = baselineHashes[rel];
    if (baseHash === undefined) {
      added.push(rel);
    } else if (sha256File(join(repoRoot, rel)) !== baseHash) {
      modified.push(rel);
    }
  }
  for (const rel of Object.keys(baselineHashes)) {
    if (!currentSet.has(rel)) deleted.push(rel);
  }
  const all = [...modified, ...added, ...deleted].sort();
  return {
    modified: modified.sort(),
    added: added.sort(),
    deleted: deleted.sort(),
    all,
  };
}

/** 从基线快照完整还原目标目录 (先前置校验所有快照存在, 再原子复原并清理本轮新建文件) */
export function restoreTargetFromSnapshot(
  repoRoot: string,
  targetRel: string,
  snapshotDir: string,
  baselineHashes: Readonly<Record<string, string>>,
): { restored: string[]; removed: string[] } {
  const baselineFiles = Object.keys(baselineHashes).sort();
  for (const rel of baselineFiles) {
    assertInsideRepo(repoRoot, rel, 'restore-entry');
    const snapAbs = join(snapshotDir, rel);
    if (!existsSync(snapAbs) || !statSync(snapAbs).isFile()) {
      throw new Error(`回滚中止: 基线快照缺失或已损坏 (${rel} -> ${snapAbs})`);
    }
  }

  const diff = diffTargetAgainstBaseline(repoRoot, targetRel, baselineHashes);
  const restored: string[] = [];
  const removed: string[] = [];

  for (const rel of diff.added) {
    assertInsideRepo(repoRoot, rel, 'restore-remove');
    const abs = join(repoRoot, rel);
    if (existsSync(abs)) rmSync(abs, { force: true });
    removed.push(rel);
  }
  for (const rel of [...diff.modified, ...diff.deleted]) {
    const snapAbs = join(snapshotDir, rel);
    const dstAbs = join(repoRoot, rel);
    mkdirSync(dirname(dstAbs), { recursive: true });
    copyFileSync(snapAbs, dstAbs);
    restored.push(rel);
  }
  return { restored: restored.sort(), removed: removed.sort() };
}

/** 仅备份并还原指定文件子集 (用于先红后绿物理验真) */
export function copyFilesSubset(
  fromRoot: string,
  toRoot: string,
  relPaths: readonly string[],
): void {
  for (const rel of relPaths) {
    const src = join(fromRoot, rel);
    const dst = join(toRoot, rel);
    if (existsSync(src) && statSync(src).isFile()) {
      mkdirSync(dirname(dst), { recursive: true });
      copyFileSync(src, dst);
    } else if (existsSync(dst)) {
      rmSync(dst, { force: true });
    }
  }
}

/** 读取仓库 git status --porcelain 归一化行列表 (非 git 仓返回空数组) */
export function readGitStatusLines(repoRoot: string): string[] {
  const res = spawnSync('git', ['status', '--porcelain', '-uall'], {
    cwd: repoRoot,
    encoding: 'utf8',
    timeout: 15_000,
    stdio: ['ignore', 'pipe', 'pipe'],
  });
  if (res.status !== 0) return [];
  return res.stdout
    .split('\n')
    .map((line) => line.replace(/\r$/, ''))
    .filter((line) => line.trim().length > 0)
    .sort();
}

/** 解析 git status --porcelain 单行对应的仓库相对路径 */
export function parsePorcelainPath(line: string): string {
  const raw = line.slice(3).trim();
  const arrowIdx = raw.lastIndexOf(' -> ');
  const pathPart = arrowIdx >= 0 ? raw.slice(arrowIdx + 4) : raw;
  return pathPart.replace(/^"|"$/g, '').replaceAll('\\', '/');
}

/** 向上查找仓库根目录 (存在 .git 或含 workspaces 的根 package.json) */
export function resolveRepoRoot(
  explicitRepo?: string,
  fallbackCwd = process.cwd(),
): string {
  if (explicitRepo !== undefined && explicitRepo.trim() !== '') {
    const abs = resolve(explicitRepo.trim());
    if (!existsSync(abs) || !statSync(abs).isDirectory()) {
      throw new Error(`指定的 --repo 目录不存在或非目录: ${abs}`);
    }
    return abs;
  }
  let cur = resolve(fallbackCwd);
  for (let i = 0; i < 10; i += 1) {
    if (existsSync(join(cur, '.git'))) return cur;
    const pkgPath = join(cur, 'package.json');
    if (existsSync(pkgPath)) {
      try {
        const parsed = JSON.parse(readFileSync(pkgPath, 'utf8')) as {
          workspaces?: unknown;
        };
        if (parsed.workspaces !== undefined) return cur;
      } catch {
        // 忽略损坏 JSON 继续向上探查
      }
    }
    const parent = dirname(cur);
    if (parent === cur) break;
    cur = parent;
  }
  return resolve(fallbackCwd);
}
