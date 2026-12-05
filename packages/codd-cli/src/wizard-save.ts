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

const WIN_DRIVE_REL_RE = /^[A-Za-z]:(?![\\/])/;
const WIN_DEVICE_PREFIX_RE = /^[\\/]{2,}[?.][\\/]/;
const MACOS_SYS_ROOT_LINKS = new Set(['/var', '/tmp', '/etc']);

export const assertSafeManifestSavePath = (
  workDir: string,
  saveFile: string,
): void => {
  const isWin = process.platform === 'win32';
  if (saveFile.trim() === '') {
    throw new ConfigError(
      ct('清单保存路径不能为空', 'Manifest save path must not be empty'),
    );
  }
  for (const candidate of [workDir, saveFile]) {
    if (
      WIN_DEVICE_PREFIX_RE.test(candidate) ||
      (isWin && WIN_DRIVE_REL_RE.test(candidate))
    ) {
      throw new ConfigError(
        ct(
          `拒绝使用不安全的盘符相对或设备路径写入清单: ${candidate}`,
          `Refused unsafe drive-relative or device path for manifest: ${candidate}`,
        ),
      );
    }
  }
  if (/[\\/]$/.test(saveFile) || /(?:^|[\\/])\.\.?$/.test(saveFile)) {
    throw new ConfigError(
      ct(
        `拒绝使用目录尾部或 . / .. 路径段写入清单: ${saveFile}`,
        `Refused manifest path ending in separator or . / .. segment: ${saveFile}`,
      ),
    );
  }
  const cwd = process.cwd();
  let anchoredWorkDir: string;
  if (workDir === '') {
    anchoredWorkDir = cwd;
  } else if (isWin) {
    if (
      /^[A-Za-z]:[/\\]/.test(workDir) ||
      /^[\\/]{2}(?![?.][\\/])[^\\/]+[\\/][^\\/]+/.test(workDir)
    ) {
      anchoredWorkDir = workDir;
    } else if (/^[/\\](?![/\\])/.test(workDir)) {
      const cwdRoot = win32.parse(cwd).root.replace(/[\\/]+$/, '');
      anchoredWorkDir = `${cwdRoot}${workDir}`;
    } else {
      anchoredWorkDir = `${cwd.replace(/[/\\]+$/, '')}\\${workDir}`;
    }
  } else {
    anchoredWorkDir = workDir.startsWith('/')
      ? workDir
      : `${cwd.replace(/\/+$/, '')}/${workDir}`;
  }
  const workDrive = isWin
    ? /^([A-Za-z]:)/.exec(anchoredWorkDir)?.[1]
    : undefined;
  const workWinRoot = isWin ? win32.parse(anchoredWorkDir).root : '';
  const relWinRoot = isWin ? win32.parse(saveFile).root : '';
  let raw: string;
  if (workDrive !== undefined && (relWinRoot === '/' || relWinRoot === '\\')) {
    raw = `${workDrive}${saveFile}`;
  } else if (
    isWin &&
    /^[\\/]{2}/.test(workWinRoot) &&
    (relWinRoot === '/' || relWinRoot === '\\')
  ) {
    raw = `${workWinRoot.replace(/[\\/]+$/, '')}${saveFile}`;
  } else if (isAbsolute(saveFile) || (isWin && /^[A-Za-z]:/.test(saveFile))) {
    raw = saveFile;
  } else {
    raw = `${anchoredWorkDir.replace(/[/\\]+$/, '') || sep}${sep}${saveFile}`;
  }
  // 真实 FS 路径风味严格绑定内核平台, 绝不在 POSIX 上按 C:/ 盘符启发式切入 Win32 绕过 ./C: 软链
  const pathMod = isWin ? win32 : posix;
  const parseInput = isWin ? raw.replaceAll('/', '\\') : raw;
  const { root } = pathMod.parse(parseInput);
  const parts = parseInput
    .slice(root.length)
    .split(isWin ? /[\\/]+/ : /\/+/)
    .filter(Boolean);
  const effectiveParts = parts.filter((p) => p !== '.');
  const chain: string[] = [];
  const seen = new Set<string>();
  const ancestors = new Set<string>();
  let cur = root;
  for (let i = 0; i < effectiveParts.length; i += 1) {
    const p = effectiveParts[i]!;
    if (p === '..') {
      cur = pathMod.dirname(cur);
      continue;
    }
    cur = isWin ? win32.join(cur, p) : posix.join(cur, p);
    if (i < effectiveParts.length - 1) {
      ancestors.add(isWin ? cur.toLowerCase() : cur);
    }
    if (!seen.has(cur)) {
      seen.add(cur);
      chain.push(cur);
    }
  }
  const leaf = cur;
  for (const seg of chain) {
    const isLeaf = seg === leaf;
    const traversedAsDir = ancestors.has(isWin ? seg.toLowerCase() : seg);
    if (
      !isLeaf &&
      process.platform === 'darwin' &&
      MACOS_SYS_ROOT_LINKS.has(seg)
    ) {
      continue;
    }
    try {
      const st = lstatSync(seg);
      if (
        st.isSymbolicLink() ||
        ((!isLeaf || traversedAsDir) && !st.isDirectory()) ||
        (isLeaf && !st.isFile())
      ) {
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
