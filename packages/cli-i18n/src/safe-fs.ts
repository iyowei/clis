/**
 * `cli-i18n` 内部跨平台文件系统与环境变量安全原语:
 * - 零抛错 `os.homedir()` / `userInfo()` 解析 (兼容极简 Linux 容器无 `/etc/passwd` UID);
 * - Windows 大小写无关环境变量查找;
 * - 原始未折叠路径链逐段 `lstat` 符号链接守卫与 `wx` 原子落盘。
 */
import { randomBytes } from 'node:crypto';
import {
  closeSync,
  lstatSync,
  mkdirSync,
  openSync,
  realpathSync,
  renameSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { homedir as osHomedir, userInfo } from 'node:os';
import { dirname, join, posix, resolve, win32 } from 'node:path';
import { fileURLToPath } from 'node:url';

export const WIN32_ABS_PATH_RE =
  /^(?:[A-Za-z]:[/\\]|\\\\(?![?.][/\\])[^\\/]+[/\\][^\\/]+)/;
const WIN32_DRIVE_REL_RE = /^[A-Za-z]:(?![/\\])/;
const MACOS_SYS_ROOT_LINKS = new Set(['/var', '/tmp', '/etc']);

export function isAbsoluteForPlatform(
  p: string,
  platform: NodeJS.Platform = process.platform,
): boolean {
  return platform === 'win32' ? WIN32_ABS_PATH_RE.test(p) : p.startsWith('/');
}

export function isAbsoluteAnyPlatform(p: string): boolean {
  return p.startsWith('/') || WIN32_ABS_PATH_RE.test(p);
}

export function safeOsHomedir(): string {
  try {
    return osHomedir().trim();
  } catch {
    return '';
  }
}

export function safeUserInfoHome(): string {
  try {
    return userInfo().homedir.trim();
  } catch {
    return '';
  }
}

/** Windows 克隆纯对象 `env` 失去大小写无关代理特性, 按平台安全读取键值 */
export function readEnvValue(
  env: Record<string, string | undefined>,
  key: string,
  platform: NodeJS.Platform,
): string {
  const direct = env[key];
  if (direct !== undefined) return direct.trim();
  if (platform !== 'win32') return '';
  const lower = key.toLowerCase();
  for (const [k, v] of Object.entries(env)) {
    if (k.toLowerCase() === lower && v !== undefined) {
      return v.trim();
    }
  }
  return '';
}

export function hasEnvKey(
  env: Record<string, string | undefined>,
  key: string,
  platform: NodeJS.Platform,
): boolean {
  if (env[key] !== undefined) return true;
  if (platform !== 'win32') return false;
  const lower = key.toLowerCase();
  return Object.entries(env).some(
    ([k, v]) => k.toLowerCase() === lower && v !== undefined,
  );
}

const WIN32_DEVICE_PREFIX_RE = /^[\\/]{2,}[?.][\\/]/;

function collectRawChain(
  rawPath: string,
  platform: NodeJS.Platform = process.platform,
): {
  chain: string[];
  ancestors: Set<string>;
  leaf: string;
  endsWithDotSeg: boolean;
} {
  // 真实 FS 路径风味严格绑定目标内核平台, 绝不在 POSIX 上把 C:/... 启发式切为 Win32 绕过 ./C: 软链
  const isWin = platform === 'win32';
  const pathMod = isWin ? win32 : posix;
  const parseInput = isWin ? rawPath.replaceAll('/', '\\') : rawPath;
  const parsed = pathMod.parse(parseInput);
  const root = parsed.root;
  const rest = parseInput.slice(root.length);
  const parts = rest.split(isWin ? /[\\/]+/ : /\/+/).filter(Boolean);
  const lastPart = parts.at(-1);
  const endsWithDotSeg = lastPart === '.' || lastPart === '..';
  const effectiveParts = parts.filter((p) => p !== '.');
  const chain: string[] = [];
  const seen = new Set<string>();
  const ancestors = new Set<string>();
  let cursor = root;

  for (let i = 0; i < effectiveParts.length; i += 1) {
    const part = effectiveParts[i]!;
    if (part === '..') {
      cursor = pathMod.dirname(cursor);
      continue;
    }
    cursor = isWin ? win32.join(cursor, part) : posix.join(cursor, part);
    if (i < effectiveParts.length - 1) {
      ancestors.add(isWin ? cursor.toLowerCase() : cursor);
    }
    if (!seen.has(cursor)) {
      seen.add(cursor);
      chain.push(cursor);
    }
  }
  return { chain, ancestors, leaf: cursor, endsWithDotSeg };
}

/** 校验目标语言配置文件及其原始祖先链无符号链接且末段不得为非普通文件 */
export function assertSafeLangPath(
  filePath: string,
  platform: NodeJS.Platform = process.platform,
): void {
  const trimmed = filePath.trim();
  const isWin = platform === 'win32';
  if (
    trimmed === '' ||
    WIN32_DEVICE_PREFIX_RE.test(trimmed) ||
    (isWin && WIN32_DRIVE_REL_RE.test(trimmed)) ||
    !isAbsoluteForPlatform(trimmed, platform)
  ) {
    throw new Error(
      `Refused non-absolute or unsafe language configuration path: "${filePath}"`,
    );
  }
  const { chain, ancestors, leaf, endsWithDotSeg } = collectRawChain(
    trimmed,
    platform,
  );
  if (endsWithDotSeg || chain.length === 0 || chain.at(-1) !== leaf) {
    throw new Error(
      `Refused root or non-file language configuration path: "${filePath}"`,
    );
  }
  for (const segment of chain) {
    const isLeaf = segment === leaf;
    const traversedAsDir = ancestors.has(
      isWin ? segment.toLowerCase() : segment,
    );
    if (!isLeaf && platform === 'darwin' && MACOS_SYS_ROOT_LINKS.has(segment)) {
      continue;
    }
    let st;
    try {
      st = lstatSync(segment);
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (code === 'ENOENT' || code === 'ENOTDIR') continue;
      throw error;
    }
    if (st.isSymbolicLink()) {
      throw new Error(
        `Refused symlink in language configuration path: "${segment}"`,
      );
    }
    if ((!isLeaf || traversedAsDir) && !st.isDirectory()) {
      throw new Error(
        `Refused non-directory ancestor in language configuration path: "${segment}"`,
      );
    }
    if (isLeaf && !st.isFile()) {
      throw new Error(
        `Refused non-regular language configuration file: "${segment}"`,
      );
    }
  }
}

function renameWithWinRetry(src: string, dest: string): void {
  for (let attempt = 0; attempt < 4; attempt += 1) {
    try {
      renameSync(src, dest);
      return;
    } catch (error) {
      const code = (error as NodeJS.ErrnoException).code;
      if (
        process.platform === 'win32' &&
        (code === 'EPERM' || code === 'EACCES' || code === 'EBUSY') &&
        attempt < 3
      ) {
        const sab = new SharedArrayBuffer(4);
        Atomics.wait(new Int32Array(sab), 0, 0, 40 * (attempt + 1));
        continue;
      }
      throw error;
    }
  }
}

/** 校验并归一化安全语言配置路径: 先验未折叠原始祖先链 (防软链与非目录祖先), 再折叠 `..` 并复核目标链 */
export function resolveSafeLangFilePath(
  filePath: string,
  platform: NodeJS.Platform = process.platform,
): string {
  const trimmed = filePath.trim();
  const trailingSep = platform === 'win32' ? /[\\/]$/ : /\/$/;
  if (trimmed === '' || trailingSep.test(trimmed)) {
    throw new Error(
      `Refused root or non-file language configuration path: "${filePath}"`,
    );
  }
  assertSafeLangPath(trimmed, platform);
  const ops = platform === 'win32' ? win32 : posix;
  const targetPath = ops.isAbsolute(trimmed)
    ? ops.normalize(trimmed)
    : resolve(trimmed);
  if (targetPath !== trimmed) {
    assertSafeLangPath(targetPath, platform);
  }
  return targetPath;
}

/** 原子安全写入语言配置文件 (先验未折叠软链链再归一化落盘路径, 防 `nonexistent/..` 建出空目录, 经 `wx` 0600 临时文件原子替换) */
export function writeLangFileAtomic(filePath: string, content: string): void {
  const targetPath = resolveSafeLangFilePath(filePath);
  const dir = dirname(targetPath);
  mkdirSync(dir, { recursive: true });
  assertSafeLangPath(targetPath);
  const tmp = join(
    dir,
    `.lang.${String(process.pid)}.${randomBytes(6).toString('hex')}.tmp`,
  );
  let fd: number | null = null;
  try {
    fd = openSync(tmp, 'wx', 0o600);
    writeFileSync(fd, content, 'utf8');
    closeSync(fd);
    fd = null;
    renameWithWinRetry(tmp, targetPath);
  } catch (error) {
    if (fd !== null) {
      try {
        closeSync(fd);
      } catch {
        // ignore close failure
      }
    }
    try {
      rmSync(tmp, { force: true });
    } catch {
      // ignore cleanup failure so original error propagates
    }
    throw error;
  }
}

function stripWin32ExtendedPrefix(p: string): string {
  if (p.startsWith('\\\\?\\UNC\\') || p.startsWith('\\\\?\\unc\\')) {
    return `\\\\${p.slice(8)}`;
  }
  if (p.startsWith('\\\\?\\')) return p.slice(4);
  return p;
}

function normalizeCliEntryPath(p: string): string {
  const stripped =
    process.platform === 'win32' ? stripWin32ExtendedPrefix(p) : p;
  let abs = resolve(stripped);
  try {
    abs = (realpathSync.native ?? realpathSync)(abs);
  } catch {
    // ignore realpath failures
  }
  const clean =
    process.platform === 'win32' ? stripWin32ExtendedPrefix(abs) : abs;
  return process.platform === 'win32' ? clean.toLowerCase() : clean;
}

/** 跨 Bun / Node 双运行时判断当前模块是否作为 CLI 入口直接或经 `bin/<launcherFile>` 启动 (兼容软链与 Windows `\\?\`) */
export function isCliEntry(metaUrl: string, launcherFile: string): boolean {
  const entryArg = process.argv[1];
  if (typeof entryArg !== 'string' || entryArg === '') return false;
  const selfPath = fileURLToPath(metaUrl, {
    windows: process.platform === 'win32',
  });
  const launcherPath = join(dirname(dirname(selfPath)), 'bin', launcherFile);
  const invoked = normalizeCliEntryPath(entryArg);
  return (
    invoked === normalizeCliEntryPath(selfPath) ||
    invoked === normalizeCliEntryPath(launcherPath)
  );
}
