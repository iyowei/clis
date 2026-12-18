/**
 * Linux Freedesktop.org Trash Specification 1.0 实现 (内部模块, 由 `trash.ts` 委托):
 * - 优先尝试用户主回收站 (`$XDG_DATA_HOME/Trash` 或 `~/.local/share/Trash`), `Path=` 写绝对路径;
 * - 若因跨挂载点/独立数据盘返回 `EXDEV`, 沿父目录向上定位 `$topdir` 挂载根,
 *   按规范依次尝试 `$topdir/.Trash/$uid` (要求已存在、非软链、置 sticky bit `01000`) 与 `$topdir/.Trash-$uid` (`0700`),
 *   其中 `.trashinfo` 的 `Path=` 按规范记为相对 `$topdir` 的编码路径;
 * - 任何路径失败均清理空 `.trashinfo` 并返回 `TRASH_FAILED`, 绝不触动原文件或降级 `fs.rm`。
 */
import type { Stats } from 'node:fs';
import { basename, dirname, isAbsolute, join, posix } from 'node:path';

import { type SweepLocale, loc } from './locale.ts';
import type { TrashDeps, TrashOutcome } from './trash.ts';

const pathOpsFor = (p: string) =>
  p.startsWith('/') ? posix : { basename, dirname, isAbsolute, join };

/** Linux 通道所需的最小依赖子集 */
export type LinuxTrashDeps = Required<
  Pick<
    TrashDeps,
    | 'env'
    | 'homedir'
    | 'now'
    | 'mkdir'
    | 'writeFile'
    | 'rename'
    | 'unlink'
    | 'lstat'
  >
> & {
  getuid: () => number;
  locale?: SweepLocale;
};

/** 按 Freedesktop Trash Specification 1.0 对路径做 RFC 2396 URI 编码 (保留 `/`) */
export function encodeXdgTrashPath(targetPath: string): string {
  return targetPath
    .split('/')
    .map((segment) => encodeURIComponent(segment))
    .join('/');
}

/** 格式化 XDG `.trashinfo` 规定的本地 DeletionDate (`YYYY-MM-DDTHH:MM:SS`) */
export function formatTrashDeletionDate(date: Date): string {
  const pad = (n: number): string => String(n).padStart(2, '0');
  return (
    `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}` +
    `T${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`
  );
}

/** 解析 Linux XDG Trash 根目录 (`$XDG_DATA_HOME/Trash`, 缺省 `~/.local/share/Trash`; 无法解析绝对路径时返回空串) */
export function resolveXdgTrashDir(
  env: NodeJS.ProcessEnv,
  home: string,
): string {
  const xdg = env.XDG_DATA_HOME?.trim();
  if (xdg !== undefined && xdg !== '' && pathOpsFor(xdg).isAbsolute(xdg)) {
    return pathOpsFor(xdg).join(xdg, 'Trash');
  }
  const cleanHome = home.trim();
  if (cleanHome !== '' && pathOpsFor(cleanHome).isAbsolute(cleanHome)) {
    return pathOpsFor(cleanHome).join(cleanHome, '.local', 'share', 'Trash');
  }
  return '';
}

function failLinuxTrash(
  target: string,
  detail: string,
  errno?: string,
  locale?: SweepLocale,
): TrashOutcome {
  return {
    ok: false,
    target,
    code: 'TRASH_FAILED',
    message: loc(
      locale,
      `移入回收站失败 (${detail}) (目标: ${target}; 已保留原文件, 未执行永久删除)`,
      `Failed to move to trash (${detail}) (target: ${target}; original kept, permanent delete refused)`,
    ),
    ...(typeof errno === 'string' && errno !== '' ? { errno } : {}),
  };
}

/**
 * 校验 XDG 回收站目录安全形态: 拒绝符号链接、非目录与他属主目录 (与跨挂载回退分支对齐)。
 * lstat ENOENT 视为可接受 (调用方刚 mkdir 或测试桩未提供目录实体); 其余错误 fail-closed。
 */
async function validateTrashDirectory(
  dir: string,
  uid: number,
  deps: Pick<LinuxTrashDeps, 'lstat'>,
  locale?: SweepLocale,
): Promise<{ ok: true } | { ok: false; detail: string; errno?: string }> {
  let st: Stats;
  try {
    st = await deps.lstat(dir);
  } catch (error) {
    const code = (error as { code?: string }).code;
    if (code === 'ENOENT') return { ok: true };
    return {
      ok: false,
      detail: loc(
        locale,
        `无法校验回收站目录 ${dir} (${code ?? (error as Error).message})`,
        `failed to inspect trash directory ${dir} (${code ?? (error as Error).message})`,
      ),
      errno: code,
    };
  }
  if (st.isSymbolicLink()) {
    return {
      ok: false,
      detail: loc(
        locale,
        `回收站目录不得为符号链接 (${dir})`,
        `trash directory must not be a symlink (${dir})`,
      ),
      errno: 'ELOOP',
    };
  }
  if (!st.isDirectory()) {
    return {
      ok: false,
      detail: loc(
        locale,
        `回收站路径不是目录 (${dir})`,
        `trash path is not a directory (${dir})`,
      ),
      errno: 'ENOTDIR',
    };
  }
  if (uid >= 0 && typeof st.uid === 'number' && st.uid !== uid) {
    return {
      ok: false,
      detail: loc(
        locale,
        `回收站目录属主不符 (${dir}: uid ${st.uid} != ${uid})`,
        `trash directory owner mismatch (${dir}: uid ${st.uid} != ${uid})`,
      ),
      errno: 'EPERM',
    };
  }
  return { ok: true };
}

/** 在指定回收站根目录下完成原子 `.trashinfo` 占位与 `rename` 移入 */
async function moveIntoTrashDir(
  target: string,
  trashRoot: string,
  recordedPath: string,
  backend: string,
  deps: LinuxTrashDeps,
): Promise<TrashOutcome> {
  const { locale } = deps;
  const trashOps = pathOpsFor(trashRoot);
  const filesDir = trashOps.join(trashRoot, 'files');
  const infoDir = trashOps.join(trashRoot, 'info');

  try {
    await deps.mkdir(filesDir, { recursive: true });
    await deps.mkdir(infoDir, { recursive: true });
  } catch (error) {
    const code = (error as { code?: string }).code;
    return failLinuxTrash(
      target,
      loc(
        locale,
        `无法创建 XDG 回收站目录 ${trashRoot} (${code ?? (error as Error).message})`,
        `failed to create XDG trash directory ${trashRoot} (${code ?? (error as Error).message})`,
      ),
      code,
      locale,
    );
  }

  let uid = -1;
  try {
    uid = deps.getuid();
  } catch {
    uid = -1;
  }
  for (const dir of [trashRoot, filesDir, infoDir]) {
    const checked = await validateTrashDirectory(dir, uid, deps, locale);
    if (!checked.ok) {
      return failLinuxTrash(target, checked.detail, checked.errno, locale);
    }
  }

  const base = pathOpsFor(target).basename(target);
  const infoContent =
    '[Trash Info]\n' +
    `Path=${encodeXdgTrashPath(recordedPath)}\n` +
    `DeletionDate=${formatTrashDeletionDate(deps.now())}\n`;

  let uniqueName: string | null = null;
  let infoPath: string | null = null;

  for (let attempt = 1; attempt <= 10_000; attempt += 1) {
    const candidate = attempt === 1 ? base : `${base}.${attempt}`;
    const candidateInfo = trashOps.join(infoDir, `${candidate}.trashinfo`);
    const candidateFile = trashOps.join(filesDir, candidate);

    // 若 files/ 下已有孤立同名残留, 直接跳过递增序号避免覆盖
    let fileOccupied = false;
    try {
      await deps.lstat(candidateFile);
      fileOccupied = true;
    } catch {
      fileOccupied = false;
    }
    if (fileOccupied) continue;

    try {
      await deps.writeFile(candidateInfo, infoContent, {
        encoding: 'utf8',
        flag: 'wx',
      });
      uniqueName = candidate;
      infoPath = candidateInfo;
      break;
    } catch (error) {
      const code = (error as { code?: string }).code;
      if (code === 'EEXIST') continue;
      return failLinuxTrash(
        target,
        loc(
          locale,
          `写入 trashinfo 失败 (${code ?? (error as Error).message})`,
          `failed to write trashinfo (${code ?? (error as Error).message})`,
        ),
        code,
        locale,
      );
    }
  }

  if (uniqueName === null || infoPath === null) {
    return failLinuxTrash(
      target,
      loc(
        locale,
        'XDG 回收站同名冲突超出重试上限',
        'XDG trash name collision retry limit exceeded',
      ),
      undefined,
      locale,
    );
  }

  const destPath = trashOps.join(filesDir, uniqueName);
  try {
    await deps.rename(target, destPath);
    return { ok: true, target, backend };
  } catch (error) {
    // rename 失败 (如 EXDEV / EACCES): 清理刚占位的空 .trashinfo, 原文件严禁删动!
    await deps.unlink(infoPath).catch(() => {});
    const code = (error as { code?: string }).code;
    const hint =
      code === 'EXDEV'
        ? loc(
            locale,
            'EXDEV: 跨文件系统无法原子移入 XDG 回收站',
            'EXDEV: cannot atomically move across filesystems into XDG trash',
          )
        : `${code ?? 'UNKNOWN'}: ${(error as Error).message}`;
    return failLinuxTrash(target, hint, code, locale);
  }
}

/** 沿目标祖先链定位所在文件系统的挂载点 `$topdir` (若无挂载边界或落回 `/` 返回 null) */
async function findMountTopDir(
  target: string,
  targetDev: number,
  deps: Pick<LinuxTrashDeps, 'lstat'>,
): Promise<string | null> {
  const ops = pathOpsFor(target);
  let current = ops.dirname(target);
  try {
    const currentStat = await deps.lstat(current);
    if (currentStat.dev !== targetDev) return null;
  } catch {
    return null;
  }
  while (true) {
    const parent = ops.dirname(current);
    if (parent === current) return null;
    let parentStat: Stats;
    try {
      parentStat = await deps.lstat(parent);
    } catch {
      return null;
    }
    if (parentStat.dev !== targetDev) {
      return current;
    }
    current = parent;
  }
}

/** 按 Freedesktop Trash 1.0 选取 `$topdir` 下的可用回收站目录 (`.Trash/$uid` 优先, 否则 `.Trash-$uid`) */
async function resolveTopDirTrash(
  topDir: string,
  uid: number,
  deps: Pick<LinuxTrashDeps, 'lstat' | 'mkdir'>,
): Promise<string | null> {
  const ops = pathOpsFor(topDir);
  // Method (1): 管理员预建且带 sticky bit 的 $topdir/.Trash/$uid
  const sharedRoot = ops.join(topDir, '.Trash');
  try {
    const st = await deps.lstat(sharedRoot);
    if (
      !st.isSymbolicLink() &&
      st.isDirectory() &&
      Math.floor(st.mode / 0o1000) % 2 === 1
    ) {
      const userSub = ops.join(sharedRoot, String(uid));
      await deps.mkdir(userSub, { recursive: true, mode: 0o700 });
      const subStat = await deps.lstat(userSub);
      const subOwnedByUser =
        typeof subStat.uid !== 'number' || subStat.uid === uid;
      if (
        !subStat.isSymbolicLink() &&
        subStat.isDirectory() &&
        subOwnedByUser
      ) {
        return userSub;
      }
    }
  } catch {
    // 管理员共享目录不存在或无权访问, 按规范回退 Method (2)
  }

  // Method (2): 用户自建 $topdir/.Trash-$uid (0700, 严禁跟随软链或使用他人属主目录)
  const personalRoot = ops.join(topDir, `.Trash-${uid}`);
  try {
    const existing = await deps.lstat(personalRoot);
    const ownedByUser =
      typeof existing.uid !== 'number' || existing.uid === uid;
    if (existing.isSymbolicLink() || !existing.isDirectory() || !ownedByUser) {
      return null;
    }
    return personalRoot;
  } catch (error) {
    if ((error as { code?: string }).code !== 'ENOENT') return null;
  }
  try {
    await deps.mkdir(personalRoot, { mode: 0o700 });
    return personalRoot;
  } catch {
    return null;
  }
}

/** Linux: 纯 TS Freedesktop XDG Trash 1.0 实现 (含跨挂载点 `$topdir/.Trash-$uid` 回退) */
export async function trashLinuxXdg(
  target: string,
  deps: LinuxTrashDeps,
): Promise<TrashOutcome> {
  let targetStat: Stats;
  try {
    targetStat = await deps.lstat(target);
  } catch (error) {
    const code = (error as { code?: string }).code;
    return failLinuxTrash(
      target,
      loc(
        deps.locale,
        `目标不可访问 (${code ?? 'UNKNOWN'})`,
        `target inaccessible (${code ?? 'UNKNOWN'})`,
      ),
      code,
      deps.locale,
    );
  }

  let resolvedHome = '';
  try {
    resolvedHome = deps.homedir();
  } catch {
    resolvedHome = '';
  }
  const homeTrashRoot = resolveXdgTrashDir(deps.env, resolvedHome);
  if (homeTrashRoot === '') {
    return failLinuxTrash(
      target,
      loc(
        deps.locale,
        '无法解析绝对家目录路径 (拒绝写入当前工作目录)',
        'unable to resolve absolute home directory (refused relative cwd Trash)',
      ),
      'ENOENT',
      deps.locale,
    );
  }
  const primary = await moveIntoTrashDir(
    target,
    homeTrashRoot,
    target,
    'linux-xdg-trash',
    deps,
  );
  if (primary.ok || primary.errno !== 'EXDEV') {
    return primary;
  }

  // 跨设备 EXDEV: 遵循 Freedesktop Trash 1.0 尝试目标挂载点的 $topdir 回收站
  const uid = deps.getuid();
  if (uid < 0 || typeof targetStat.dev !== 'number') {
    return primary;
  }
  const topDir = await findMountTopDir(target, targetStat.dev, deps);
  if (topDir === null) {
    return primary;
  }
  const topTrashRoot = await resolveTopDirTrash(topDir, uid, deps);
  if (topTrashRoot === null) {
    return primary;
  }
  const isPosixInput = topDir.startsWith('/') && target.startsWith('/');
  const relPath = isPosixInput
    ? posix.relative(topDir, target)
    : posix.relative(
        topDir.replaceAll('\\', '/'),
        target.replaceAll('\\', '/'),
      );
  if (relPath === '' || relPath.startsWith('..') || relPath.startsWith('/')) {
    return primary;
  }

  return moveIntoTrashDir(
    target,
    topTrashRoot,
    relPath,
    'linux-xdg-trash-topdir',
    deps,
  );
}
