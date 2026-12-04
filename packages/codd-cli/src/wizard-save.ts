/**
 * 向导 JSON 清单安全落盘辅助:
 * - 未折叠逐段 `lstatSync` 拦截祖先与叶节点符号链接/非普通文件 (含 Win32 跨盘符根相对路径锚定);
 * - 随机临时文件 `'wx'` + `renameSync` 原子写盘并在异常时清理临时文件。
 */
import { randomBytes } from 'node:crypto';
import {
  closeSync,
  lstatSync,
  openSync,
  renameSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import {
  basename,
  dirname,
  isAbsolute,
  join,
  posix,
  sep,
  win32,
} from 'node:path';

import { ConfigError } from '@iyowei/codd';

import { ct } from './i18n.ts';

const WIN_DRIVE_PREFIX_RE = /^[A-Za-z]:[\\/]/;
const WIN_DRIVE_REL_RE = /^[A-Za-z]:(?![\\/])/;
const WIN_DEVICE_PREFIX_RE = /^[\\/]{2,}[?.][\\/]/;
const WIN_UNC_BACKSLASH_RE = /^\\\\[^\\/]+\\[^\\/]+/;
const MACOS_SYS_ROOT_LINKS = new Set(['/var', '/tmp', '/etc']);

export const assertSafeManifestSavePath = (
  workDir: string,
  saveFile: string,
): void => {
  if (WIN_DRIVE_REL_RE.test(saveFile) || WIN_DEVICE_PREFIX_RE.test(saveFile)) {
    throw new ConfigError(
      ct(
        `拒绝使用不安全的盘符相对或设备路径写入清单: ${saveFile}`,
        `Refused unsafe drive-relative or device path for manifest: ${saveFile}`,
      ),
    );
  }
  const workDrive = /^([A-Za-z]:)/.exec(workDir)?.[1];
  const relWinRoot = win32.parse(saveFile).root;
  let raw: string;
  if (workDrive !== undefined && (relWinRoot === '/' || relWinRoot === '\\')) {
    raw = `${workDrive}${saveFile}`;
  } else if (isAbsolute(saveFile) || /^[A-Za-z]:/.test(saveFile)) {
    raw = saveFile;
  } else {
    raw = `${workDir.replace(/[/\\]+$/, '') || sep}${sep}${saveFile}`;
  }
  // 真实 FS 路径风味以当前内核平台为准, 仅兼容显式 Win32 盘符/反斜杠 UNC (绝不在 POSIX 把 // 或 \ 误切为 Win32)
  const isWin =
    process.platform === 'win32' ||
    WIN_DRIVE_PREFIX_RE.test(raw) ||
    WIN_UNC_BACKSLASH_RE.test(raw);
  const pathMod = isWin ? win32 : posix;
  const parseInput = isWin ? raw.replaceAll('/', '\\') : raw;
  const { root } = pathMod.parse(parseInput);
  const parts = parseInput
    .slice(root.length)
    .split(isWin ? /[\\/]+/ : /\/+/)
    .filter(Boolean);
  const chain: string[] = [];
  const seen = new Set<string>();
  let cur = root;
  for (const p of parts) {
    if (p === '.') continue;
    if (p === '..') {
      cur = pathMod.dirname(cur);
      continue;
    }
    cur = isWin ? win32.join(cur, p) : posix.join(cur, p);
    if (!seen.has(cur)) {
      seen.add(cur);
      chain.push(cur);
    }
  }
  const leaf = cur;
  for (const seg of chain) {
    const isLeaf = seg === leaf;
    if (
      !isLeaf &&
      process.platform === 'darwin' &&
      MACOS_SYS_ROOT_LINKS.has(seg)
    ) {
      continue;
    }
    try {
      const st = lstatSync(seg);
      if (st.isSymbolicLink() || (isLeaf ? !st.isFile() : !st.isDirectory())) {
        throw new ConfigError(
          ct(
            `拒绝经由符号链接或非常规路径写入清单: ${seg}`,
            `Refused to write manifest via symlink or non-regular path: ${seg}`,
          ),
        );
      }
    } catch (err) {
      if (err instanceof ConfigError) throw err;
      const code = (err as NodeJS.ErrnoException).code;
      if (code === 'ENOENT' || code === 'ENOTDIR') continue;
      throw err;
    }
  }
};

export const writeManifestAtomic = (
  fullSavePath: string,
  content: string,
): void => {
  const parentDir = dirname(fullSavePath);
  const tmp = join(
    parentDir,
    `.${basename(fullSavePath)}.${String(process.pid)}.${randomBytes(6).toString('hex')}.tmp`,
  );
  let fd: number | null = null;
  try {
    fd = openSync(tmp, 'wx', 0o644);
    writeFileSync(fd, content, 'utf8');
    closeSync(fd);
    fd = null;
    renameSync(tmp, fullSavePath);
  } catch (err) {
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
      // ignore cleanup failure
    }
    throw err;
  }
};
