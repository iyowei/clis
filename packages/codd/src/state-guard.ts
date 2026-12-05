/**
 * 状态目录与敏感文件祖先链符号链接守卫 (防止经符号链接重定向覆盖任意系统文件或泄露凭据)。
 */
import {
  chmodSync,
  lstatSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
} from 'node:fs';
import { join, posix, resolve, win32 } from 'node:path';

import { type CoddLocale, loc } from './locale.ts';
import { ConfigError } from './types.ts';

const MACOS_SYS_ROOT_LINKS = new Set(['/var', '/tmp', '/etc']);
const WIN32_DRIVE_REL_RE = /^[A-Za-z]:(?![/\\])/;
const WIN32_DEVICE_PREFIX_RE = /^[\\/]{2,}[?.][\\/]/;

function assertDirComponentSafe(current: string, locale?: CoddLocale): void {
  try {
    const st = lstatSync(current);
    if (st.isSymbolicLink() || !st.isDirectory()) {
      throw new ConfigError(
        loc(
          locale,
          `拒绝经由符号链接或非目录路径访问状态目录: ${current}`,
          `Refused to access state directory via symlink or non-directory path: ${current}`,
        ),
      );
    }
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code === 'ENOENT') return;
    if (err instanceof ConfigError) throw err;
    const detail = err instanceof Error ? err.message : String(err);
    throw new ConfigError(
      loc(
        locale,
        `检查状态目录安全状态失败 (${current}): ${detail}`,
        `Failed to inspect state directory safety (${current}): ${detail}`,
      ),
    );
  }
}

function collectRawDirChain(
  rawPath: string,
  platform: NodeJS.Platform,
): { chain: string[]; leaf: string } {
  const isWin = platform === 'win32';
  const ops = isWin ? win32 : posix;
  const splitParts = (tail: string): string[] =>
    isWin ? tail.split(/[\\/]+/) : tail.split('/');

  let prefix: string;
  let segments: string[];
  if (ops.isAbsolute(rawPath)) {
    const rawRoot = ops.parse(rawPath).root;
    prefix = ops.normalize(rawRoot);
    segments = splitParts(rawPath.slice(rawRoot.length));
  } else {
    const cwd = resolve('.');
    const rawRoot = ops.parse(cwd).root;
    prefix = ops.normalize(rawRoot);
    segments = [
      ...splitParts(cwd.slice(rawRoot.length)),
      ...splitParts(rawPath),
    ];
  }

  const chain: string[] = [];
  const seen = new Set<string>();
  let cursor = prefix;
  for (const part of segments) {
    if (part === '' || part === '.') continue;
    if (part === '..') {
      cursor = ops.dirname(cursor);
      continue;
    }
    cursor = ops.join(cursor, part);
    const key = isWin ? cursor.toLowerCase() : cursor;
    if (!seen.has(key)) {
      seen.add(key);
      chain.push(cursor);
    }
  }
  return { chain, leaf: cursor };
}

/** 校验目标目录及其所有祖先不含符号链接 (按原始路径逐段检查, 防 `symlink/..` 词法逃逸) */
export function assertSafeStateDir(
  dirPath: string,
  locale?: CoddLocale,
  platform: NodeJS.Platform = process.platform,
  treatLeafAsAncestor = false,
): void {
  if (
    WIN32_DEVICE_PREFIX_RE.test(dirPath) ||
    (platform === 'win32' && WIN32_DRIVE_REL_RE.test(dirPath))
  ) {
    throw new ConfigError(
      loc(
        locale,
        `拒绝经由不安全盘符相对或设备路径访问状态目录: ${dirPath}`,
        `Refused to access state directory via drive-relative or device path: ${dirPath}`,
      ),
    );
  }
  const { chain, leaf } = collectRawDirChain(dirPath, platform);
  for (const current of chain) {
    if (
      (treatLeafAsAncestor || current !== leaf) &&
      platform === 'darwin' &&
      MACOS_SYS_ROOT_LINKS.has(current)
    ) {
      continue;
    }
    assertDirComponentSafe(current, locale);
  }
}

function assertLeafRegularOrAbsent(
  targetPath: string,
  locale?: CoddLocale,
): void {
  try {
    const st = lstatSync(targetPath);
    if (st.isSymbolicLink() || !st.isFile()) {
      throw new ConfigError(
        loc(
          locale,
          `拒绝读写符号链接或非常规状态文件: ${targetPath}`,
          `Refused to read or write symlink or non-regular state file: ${targetPath}`,
        ),
      );
    }
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code === 'ENOENT') return;
    if (err instanceof ConfigError) throw err;
    const detail = err instanceof Error ? err.message : String(err);
    throw new ConfigError(
      loc(
        locale,
        `检查状态文件安全状态失败 (${targetPath}): ${detail}`,
        `Failed to inspect state file safety (${targetPath}): ${detail}`,
      ),
    );
  }
}

/** 校验状态/凭据文件路径本身非符号链接且祖先链安全 (同时覆盖未折叠链与折叠后真实叶节点) */
export function assertSafeStateFile(
  filePath: string,
  locale?: CoddLocale,
  platform: NodeJS.Platform = process.platform,
): void {
  if (filePath.trim() === '') {
    throw new ConfigError(
      loc(locale, '状态文件路径不能为空', 'State file path must not be empty'),
    );
  }
  if (
    WIN32_DEVICE_PREFIX_RE.test(filePath) ||
    (platform === 'win32' && WIN32_DRIVE_REL_RE.test(filePath))
  ) {
    throw new ConfigError(
      loc(
        locale,
        `拒绝经由不安全盘符相对或设备路径访问状态文件: ${filePath}`,
        `Refused to access state file via drive-relative or device path: ${filePath}`,
      ),
    );
  }
  if (/[\\/]$/.test(filePath) || /(?:^|[\\/])\.\.?$/.test(filePath)) {
    throw new ConfigError(
      loc(
        locale,
        `拒绝读写目录尾部或 . / .. 状态文件路径: ${filePath}`,
        `Refused state file path ending in separator or . / .. segment: ${filePath}`,
      ),
    );
  }
  const ops = platform === 'win32' ? win32 : posix;
  // 作为文件父目录校验时允许 macOS 非叶系统根软链 (/tmp、/var、/etc)
  assertSafeStateDir(ops.dirname(filePath), locale, platform, true);
  assertLeafRegularOrAbsent(filePath, locale);
  // 若路径含未折叠 `..` (如 `nonexistent/../victim-link`), 额外复核折叠后的真实目标叶节点防 ENOENT 逃逸
  if (/(?:^|[\\/])\.\.(?:[\\/]|$)/.test(filePath)) {
    const { leaf } = collectRawDirChain(filePath, platform);
    if (leaf !== filePath) {
      assertLeafRegularOrAbsent(leaf, locale);
    }
  }
}

const MAX_MANIFEST_BYTES = 2 * 1024 * 1024;

/** 未折叠拼接原始相对路径 (避免 resolve 提前消去 `symlink/..`, 且仅在 Win32 按盘符/UNC 语义锚定根相对路径, 保留盘符相对形态防绕过守卫) */
export const joinRawUncollapsed = (
  base: string,
  rel: string,
  platform: NodeJS.Platform = process.platform,
): string => {
  const isWin = platform === 'win32';
  if (isWin) {
    const baseDrive = /^([A-Za-z]:)/.exec(base)?.[1];
    const baseRoot = win32.parse(base).root;
    const relWinRoot = win32.parse(rel).root;
    if (
      baseDrive !== undefined &&
      (relWinRoot === '/' || relWinRoot === '\\')
    ) {
      return `${baseDrive}${rel}`;
    }
    if (
      baseRoot.startsWith('\\\\') &&
      (relWinRoot === '/' || relWinRoot === '\\')
    ) {
      return `${baseRoot.replace(/[\\/]+$/, '')}${rel}`;
    }
    if (win32.isAbsolute(rel) || /^[A-Za-z]:/.test(rel)) return rel;
    if (base === '') return rel;
    // 裸盘符相对路径 (`C:` 或 `C:sub`) 严禁补入根斜杠改写为 `C:\...` 绕过 WIN32_DRIVE_REL_RE
    if (WIN32_DRIVE_REL_RE.test(base)) {
      return base.endsWith(':') ? `${base}${rel}` : `${base}\\${rel}`;
    }
    const trimmedBase = base.replace(/[/\\]+$/, '');
    return trimmedBase === '' ? `\\${rel}` : `${trimmedBase}\\${rel}`;
  }
  if (posix.isAbsolute(rel)) return rel;
  if (base === '') return rel;
  const trimmedBase = base.replace(/\/+$/, '');
  return trimmedBase === '' ? `/${rel}` : `${trimmedBase}/${rel}`;
};

/** best-effort 递归清理临时/备份目录: 遇只读子目录先对非软链目录补 0700 写权限再重试, 绝不在 finally 中抛错撕裂已提交状态 */
export function removeDirBestEffort(dir: string): void {
  try {
    rmSync(dir, { recursive: true, force: true });
    return;
  } catch {
    // 退回先恢复只读子目录写权限后再清理
  }
  const relaxDirs = (cur: string): void => {
    try {
      const st = lstatSync(cur);
      if (st.isSymbolicLink() || !st.isDirectory()) return;
      try {
        chmodSync(cur, 0o700);
      } catch {
        // 忽略权限补齐失败
      }
      for (const name of readdirSync(cur)) {
        relaxDirs(join(cur, name));
      }
    } catch {
      // 忽略只读枚举失败
    }
  };
  relaxDirs(dir);
  try {
    rmSync(dir, { recursive: true, force: true });
  } catch {
    // 绝不抛出掩盖已提交的原子状态或主异常
  }
}

/** 安全读取 JSON 清单普通文件 (拦截 FIFO/目录/超大文件防挂死与内存耗尽) */
export function readManifestFileText(
  manifestPath: string,
  locale?: CoddLocale,
): string {
  let st;
  try {
    const lst = lstatSync(manifestPath);
    st = lst.isSymbolicLink() ? statSync(manifestPath) : lst;
  } catch (err) {
    if ((err as NodeJS.ErrnoException).code === 'ENOENT') {
      throw new ConfigError(
        loc(
          locale,
          `找不到清单文件 ${manifestPath}, 请运行 codd wizard 打开交互式向导、执行 codd init 导出模板, 或通过 manifest 选项直接传入清单对象`,
          `Manifest file not found: ${manifestPath}. Run 'codd wizard' for the interactive wizard, 'codd init' to export templates, or pass a manifest object.`,
        ),
      );
    }
    throw new ConfigError(
      loc(
        locale,
        `无法读取清单文件 (${manifestPath}): ${err instanceof Error ? err.message : String(err)}`,
        `Failed to inspect manifest file (${manifestPath}): ${err instanceof Error ? err.message : String(err)}`,
      ),
    );
  }
  if (!st.isFile() || st.size > MAX_MANIFEST_BYTES) {
    throw new ConfigError(
      loc(
        locale,
        `清单路径必须为不超过 2 MiB 的普通文件: ${manifestPath}`,
        `Manifest path must be a regular file no larger than 2 MiB: ${manifestPath}`,
      ),
    );
  }
  return readFileSync(manifestPath, 'utf8');
}
