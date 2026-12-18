/**
 * 符号链接安全文本写入原语 (CWE-59 防护): 逐段拒绝祖先符号链接 + O_NOFOLLOW 独占/覆盖写。
 */
import { constants as fsConstants, lstatSync } from 'node:fs';
import { mkdir, open } from 'node:fs/promises';
import { dirname, isAbsolute, parse, resolve } from 'node:path';

import { RimError } from './errors.ts';
import { type RimLocale, rimT } from './locale.ts';

const MACOS_SYS_ROOT_LINKS = new Set(['/var', '/tmp', '/etc']);

const isWindowsHost = (): boolean => process.platform === 'win32';

function splitAbsoluteComponents(absPath: string): string[] {
  const parsed = parse(absPath);
  const root = parsed.root;
  const rest = absPath
    .slice(root.length)
    .split(isWindowsHost() ? /[\\/]+/ : /\/+/);
  return [root, ...rest.filter((s) => s !== '')];
}

/** 校验绝对路径全部已存在组件均非符号链接 (macOS 豁免 /var /tmp /etc 系统根链接) */
export function assertNoSymlinkAncestors(
  targetPath: string,
  locale: RimLocale = 'zh',
  allowLeafSymlink = false,
): void {
  const abs = resolve(targetPath);
  const parts = splitAbsoluteComponents(abs);
  let cursor = parts[0]!;
  for (let i = 1; i < parts.length; i += 1) {
    cursor =
      cursor === '/' || /^[A-Za-z]:[\\/]?$/.test(cursor)
        ? `${cursor.replace(/[\\/]+$/, '')}/${parts[i]!}`
        : `${cursor}/${parts[i]!}`;
    const isLeaf = i === parts.length - 1;
    if (
      !isLeaf &&
      process.platform === 'darwin' &&
      MACOS_SYS_ROOT_LINKS.has(cursor)
    ) {
      continue;
    }
    let st;
    try {
      st = lstatSync(cursor);
    } catch (err) {
      const code = (err as NodeJS.ErrnoException).code;
      if (code === 'ENOENT' || code === 'ENOTDIR') return;
      throw err;
    }
    if (st.isSymbolicLink() && !(isLeaf && allowLeafSymlink)) {
      throw new RimError(
        'INVALID_ARGUMENT',
        rimT(
          locale,
          `安全拦截: 拒绝经符号链接写入 (${cursor})`,
          `Security error: refused to write through symlink (${cursor})`,
        ),
      );
    }
  }
}

/** 写入 UTF-8 文本文件: 逐段拒绝符号链接祖先/叶节点, 新文件用 O_EXCL + O_NOFOLLOW 创建 */
export async function writeTextFile(
  filePath: string,
  content: string,
  locale: RimLocale = 'zh',
): Promise<void> {
  const abs = resolve(filePath);
  if (!isAbsolute(abs)) {
    throw new RimError(
      'INVALID_ARGUMENT',
      rimT(
        locale,
        `无效的输出路径: ${filePath}`,
        `Invalid output path: ${filePath}`,
      ),
    );
  }
  assertNoSymlinkAncestors(abs, locale);
  await mkdir(dirname(abs), { recursive: true });
  let existed = false;
  try {
    const st = lstatSync(abs);
    existed = true;
    if (st.isSymbolicLink() || !st.isFile()) {
      throw new RimError(
        'INVALID_ARGUMENT',
        rimT(
          locale,
          `安全拦截: 目标不是普通文件 (${abs})`,
          `Security error: target is not a regular file (${abs})`,
        ),
      );
    }
  } catch (err) {
    if (err instanceof RimError) throw err;
    if ((err as NodeJS.ErrnoException).code !== 'ENOENT') throw err;
  }
  const noFollow =
    typeof fsConstants.O_NOFOLLOW === 'number' ? fsConstants.O_NOFOLLOW : 0;
  const flags = existed
    ? fsConstants.O_WRONLY +
      fsConstants.O_CREAT +
      fsConstants.O_TRUNC +
      noFollow
    : fsConstants.O_WRONLY +
      fsConstants.O_CREAT +
      fsConstants.O_EXCL +
      noFollow;
  const handle = await open(abs, flags, 0o644);
  try {
    await handle.writeFile(content, 'utf8');
  } finally {
    await handle.close();
  }
}
