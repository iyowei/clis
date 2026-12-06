/**
 * 零子进程纯文件系统 Git HEAD 提交哈希解析器 (`git-commit.ts`):
 * - 兼容标准 `.git/` 目录、worktree `.git` 指针文件 (`gitdir:` + `commondir`)、detached HEAD 与 `packed-refs`;
 * - 零外部子进程派生 (满足跨平台红线 `win32-bare-exec-cwd` 且在无 `git` 二进制环境下亦可工作)。
 */
import { existsSync, lstatSync, readFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';

const GIT_SHA_RE = /^[0-9a-f]{40}$/i;

function readGitDirPointer(dotGitPath: string, baseDir: string): string | null {
  try {
    const st = lstatSync(dotGitPath);
    if (st.isDirectory()) return dotGitPath;
    if (!st.isFile()) return null;
    const text = readFileSync(dotGitPath, 'utf8');
    const m = /^gitdir:\s*(.+)$/im.exec(text);
    return m !== null && m[1] !== undefined
      ? resolve(baseDir, m[1].trim())
      : null;
  } catch {
    return null;
  }
}

function resolveGitDirFrom(startDir: string): string | null {
  let cursor = resolve(startDir);
  for (let depth = 0; depth < 32; depth += 1) {
    const dotGit = join(cursor, '.git');
    if (existsSync(dotGit)) {
      return readGitDirPointer(dotGit, cursor);
    }
    const parent = dirname(cursor);
    if (parent === cursor) break;
    cursor = parent;
  }
  return null;
}

function readPackedRef(commonDir: string, refName: string): string | null {
  const packedPath = join(commonDir, 'packed-refs');
  if (!existsSync(packedPath)) return null;
  try {
    const content = readFileSync(packedPath, 'utf8');
    for (const rawLine of content.split('\n')) {
      const line = rawLine.trim();
      if (line === '' || line.startsWith('#') || line.startsWith('^')) continue;
      const sp = line.indexOf(' ');
      if (sp <= 0) continue;
      const sha = line.slice(0, sp).trim();
      const name = line.slice(sp + 1).trim();
      if (name === refName && GIT_SHA_RE.test(sha)) {
        return sha.toLowerCase();
      }
    }
  } catch {
    return null;
  }
  return null;
}

/** 零子进程纯文件系统读取当前目录所属 Git 仓库 HEAD 提交哈希 (兼容 worktree / packed-refs) */
export function resolveGitHeadCommit(startDir: string): string | null {
  const gitDir = resolveGitDirFrom(startDir);
  if (gitDir === null) return null;
  try {
    const headRaw = readFileSync(join(gitDir, 'HEAD'), 'utf8').trim();
    if (GIT_SHA_RE.test(headRaw)) return headRaw.toLowerCase();
    if (!headRaw.startsWith('ref:')) return null;
    const refName = headRaw.slice(4).trim();
    if (refName === '' || refName.includes('..')) return null;

    let commonDir = gitDir;
    const commonFile = join(gitDir, 'commondir');
    if (existsSync(commonFile)) {
      const relCommon = readFileSync(commonFile, 'utf8').trim();
      if (relCommon !== '') commonDir = resolve(gitDir, relCommon);
    }

    for (const base of [gitDir, commonDir]) {
      const refFile = join(base, ...refName.split('/'));
      if (existsSync(refFile)) {
        const sha = readFileSync(refFile, 'utf8').trim();
        if (GIT_SHA_RE.test(sha)) return sha.toLowerCase();
      }
    }
    return readPackedRef(commonDir, refName);
  } catch {
    return null;
  }
}
