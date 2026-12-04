/**
 * 零第三方依赖的跨平台回收站通道 (`trash`), 设计见 packages/sweep/docs/adrs/0023-zero-dep-cross-platform-trash.md。
 * 上游: `delete.ts` (`executeTrash`); 下游: 仅依赖 `node:` 内置模块与系统原生能力, 零第三方包/预编译二进制。
 * 绝对红线: 任何平台回收站通道失败或不可用时, 必须返回 `{ ok: false, code: 'TRASH_FAILED', ... }`
 * 并保持磁盘原文件完好不动, **严禁在任何 catch 或降级分支调用永久删除 (`fs.rm`)**。
 * 三端策略: `darwin` 优先 `/usr/bin/trash -s` 缺失再走 `/usr/bin/osascript`; `linux` 纯 TS 实现 XDG Trash 1.0;
 * `win32` 拦截 >= 260 字符路径、剥只读属性后经 PowerShell 调 `FileSystem` 移入回收站 (依赖桩测试验证)。
 */
import { execFile as execFileCb } from 'node:child_process';
import { existsSync as fsExistsSync } from 'node:fs';
import {
  chmod as fsChmod,
  lstat as fsLstat,
  mkdir as fsMkdir,
  readdir as fsReaddir,
  rename as fsRename,
  unlink as fsUnlink,
  writeFile as fsWriteFile,
} from 'node:fs/promises';
import { join, win32 } from 'node:path';

import { safeOsHomedir } from './guard-device.ts';
import { type SweepLocale, loc } from './locale.ts';
import {
  encodeXdgTrashPath as encodeXdgTrashPathImpl,
  formatTrashDeletionDate as formatTrashDeletionDateImpl,
  resolveXdgTrashDir as resolveXdgTrashDirImpl,
  trashLinuxXdg,
} from './trash-linux.ts';

/** 解析 Linux FreeDesktop XDG 回收站目录 */
export function resolveXdgTrashDir(
  env: Record<string, string | undefined> = process.env,
  home: string = safeOsHomedir(env, 'linux'),
): string {
  return resolveXdgTrashDirImpl(env, home);
}

/** 格式化 FreeDesktop `.trashinfo` `DeletionDate` (`YYYY-MM-DDTHH:MM:SS`) */
export function formatTrashDeletionDate(date: Date = new Date()): string {
  return formatTrashDeletionDateImpl(date);
}

/** 按 RFC 3986 / FreeDesktop Trash 1.0 规范对 `.trashinfo` 的 `Path=` 做百分号编码 */
export function encodeXdgTrashPath(absPath: string): string {
  return encodeXdgTrashPathImpl(absPath);
}

/** Windows Shell / VisualBasic FileSystem 的传统 MAX_PATH 上限 (含末尾 NUL 对应 >= 260 拦截) */
export const WIN32_TRASH_MAX_PATH = 260;

/** macOS 原生 trash 命令绝对路径 (不查 PATH 防劫持) */
export const MACOS_TRASH_BIN = '/usr/bin/trash';

/** macOS 原生 osascript 绝对路径 */
export const MACOS_OSASCRIPT_BIN = '/usr/bin/osascript';

/** 回收站操作结果 (判别联合; 失败时不修改磁盘原文件) */
export type TrashOutcome =
  | { ok: true; target: string; backend: string }
  | {
      ok: false;
      target: string;
      code: 'TRASH_FAILED';
      message: string;
      errno?: string;
    };

/** 子进程执行抽象 (便于全三端桩测试注入) */
export interface TrashExecResult {
  code: number | null;
  stdout: string;
  stderr: string;
  error?: Error & { code?: string };
}

export type TrashExecFn = (
  file: string,
  args: readonly string[],
  env?: NodeJS.ProcessEnv,
) => Promise<TrashExecResult>;

/** 可注入的外部系统与文件系统依赖 (支持三端确定性桩测试) */
export interface TrashDeps {
  platform?: NodeJS.Platform;
  env?: NodeJS.ProcessEnv;
  homedir?: () => string;
  now?: () => Date;
  existsSync?: (path: string) => boolean;
  execFile?: TrashExecFn;
  lstat?: typeof fsLstat;
  readdir?: typeof fsReaddir;
  chmod?: typeof fsChmod;
  mkdir?: typeof fsMkdir;
  writeFile?: typeof fsWriteFile;
  rename?: typeof fsRename;
  unlink?: typeof fsUnlink;
  getuid?: () => number;
  /** 文案语言 (缺省 `'zh'`) */
  locale?: SweepLocale;
}

export const defaultExecFile: TrashExecFn = (file, args, env) =>
  new Promise((resolve) => {
    execFileCb(
      file,
      [...args],
      {
        encoding: 'utf8',
        windowsHide: true,
        env: env ?? process.env,
        maxBuffer: 1024 * 1024,
        timeout: 60_000,
      },
      (error, stdout, stderr) => {
        if (error !== null) {
          const rawCode = (error as { code?: unknown }).code;
          const code = typeof rawCode === 'number' ? rawCode : null;
          const normalizedError: Error & { code?: string } = new Error(
            error.message,
            { cause: error },
          );
          normalizedError.name = error.name;
          if (typeof rawCode === 'string') {
            normalizedError.code = rawCode;
          }
          resolve({
            code,
            stdout: stdout ?? '',
            stderr: stderr ?? '',
            error: normalizedError,
          });
          return;
        }
        resolve({ code: 0, stdout: stdout ?? '', stderr: stderr ?? '' });
      },
    );
  });

function failTrash(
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

/** macOS: 优先 `/usr/bin/trash -s`, 旧系统缺失时降级 `/usr/bin/osascript` 通知 Finder (argv 传参防注入) */
async function trashMacos(
  target: string,
  deps: Required<Pick<TrashDeps, 'existsSync' | 'execFile' | 'lstat'>> & {
    locale?: SweepLocale;
  },
): Promise<TrashOutcome> {
  const { locale } = deps;
  try {
    await deps.lstat(target);
  } catch (error) {
    const rawCode = (error as { code?: unknown }).code;
    const code = typeof rawCode === 'string' ? rawCode : undefined;
    return failTrash(
      target,
      loc(
        locale,
        `目标不可访问 (${code ?? 'UNKNOWN'})`,
        `target inaccessible (${code ?? 'UNKNOWN'})`,
      ),
      code,
      locale,
    );
  }

  if (deps.existsSync(MACOS_TRASH_BIN)) {
    // Apple /usr/bin/trash 将 "--" 当作字面文件名, 对以 "-" 开头的相对路径补 "./" 防误解析为旗标
    const safeTarget = target.startsWith('-') ? `./${target}` : target;
    const res = await deps.execFile(MACOS_TRASH_BIN, ['-s', safeTarget]);
    if (res.code === 0 && res.error === undefined) {
      return { ok: true, target, backend: 'macos-trash' };
    }
    const reason =
      res.stderr.trim() ||
      res.error?.message ||
      loc(
        locale,
        `退出码 ${String(res.code)}`,
        `exit code ${String(res.code)}`,
      );
    return failTrash(
      target,
      `/usr/bin/trash: ${reason}`,
      res.error?.code,
      locale,
    );
  }

  if (!deps.existsSync(MACOS_OSASCRIPT_BIN)) {
    return failTrash(
      target,
      loc(
        locale,
        '系统缺少 /usr/bin/trash 与 /usr/bin/osascript 回收站通道',
        'system lacks both /usr/bin/trash and /usr/bin/osascript trash backends',
      ),
      'ENOENT',
      locale,
    );
  }

  const res = await deps.execFile(MACOS_OSASCRIPT_BIN, [
    '-e',
    'on run argv',
    '-e',
    'tell application "Finder" to delete POSIX file (item 1 of argv)',
    '-e',
    'end run',
    '--',
    target,
  ]);
  if (res.code === 0 && res.error === undefined) {
    return { ok: true, target, backend: 'macos-osascript' };
  }
  const reason =
    res.stderr.trim() ||
    res.error?.message ||
    loc(locale, `退出码 ${String(res.code)}`, `exit code ${String(res.code)}`);
  return failTrash(
    target,
    `osascript Finder: ${reason}`,
    res.error?.code,
    locale,
  );
}

interface Win32EntryPlan {
  path: string;
  isDir: boolean;
  originalMode?: number;
}

/**
 * 单遍预扫 Windows 目录树 (不跟随符号链接):
 * 1) 对根路径及全部深层子路径核验 `< 260` 字符上限, 任一超长即前置阻断且零权限修改;
 * 2) 收集待剥离只读属性的条目及原始 mode, 便于仅在进入 PowerShell 通道后按需修改并在失败时回滚权限。
 */
async function planWindowsTrashTree(
  rootTarget: string,
  deps: Required<Pick<TrashDeps, 'lstat' | 'readdir'>> & {
    locale?: SweepLocale;
  },
): Promise<
  | { ok: true; isDir: boolean; entries: Win32EntryPlan[] }
  | { ok: false; detail: string; errno?: string }
> {
  const { locale } = deps;
  if (rootTarget.length >= WIN32_TRASH_MAX_PATH) {
    return {
      ok: false,
      detail: loc(
        locale,
        `路径长度 ${rootTarget.length} 达到或超过 Windows 回收站 ${WIN32_TRASH_MAX_PATH} 字符限制`,
        `path length ${rootTarget.length} reaches or exceeds Windows Recycle Bin ${WIN32_TRASH_MAX_PATH}-character limit`,
      ),
      errno: 'ENAMETOOLONG',
    };
  }

  let rootStat;
  try {
    rootStat = await deps.lstat(rootTarget);
  } catch (error) {
    const code = (error as { code?: string }).code;
    return {
      ok: false,
      detail: loc(
        locale,
        `目标不可访问 (${code ?? 'UNKNOWN'})`,
        `target inaccessible (${code ?? 'UNKNOWN'})`,
      ),
      errno: code,
    };
  }

  const rootIsDir = rootStat.isDirectory();
  if (rootStat.isSymbolicLink()) {
    return { ok: true, isDir: false, entries: [] };
  }

  const joiner = rootTarget.includes('\\') ? win32.join : join;
  const entries: Win32EntryPlan[] = [
    {
      path: rootTarget,
      isDir: rootIsDir,
      ...(typeof rootStat.mode === 'number'
        ? { originalMode: rootStat.mode }
        : {}),
    },
  ];
  const stack: string[] = rootIsDir ? [rootTarget] : [];

  while (stack.length > 0) {
    const current = stack.pop()!;
    let children;
    try {
      children = await deps.readdir(current, { withFileTypes: true });
    } catch {
      continue;
    }
    for (const child of children) {
      if (child.isSymbolicLink()) continue;
      const childPath = joiner(current, child.name);
      if (childPath.length >= WIN32_TRASH_MAX_PATH) {
        return {
          ok: false,
          detail: loc(
            locale,
            `深层子路径长度 ${childPath.length} 达到或超过 Windows 回收站 ${WIN32_TRASH_MAX_PATH} 字符限制 (${childPath})`,
            `nested path length ${childPath.length} reaches or exceeds Windows Recycle Bin ${WIN32_TRASH_MAX_PATH}-character limit (${childPath})`,
          ),
          errno: 'ENAMETOOLONG',
        };
      }
      let st;
      try {
        st = await deps.lstat(childPath);
      } catch {
        continue;
      }
      if (st.isSymbolicLink()) continue;
      const childIsDir = st.isDirectory();
      entries.push({
        path: childPath,
        isDir: childIsDir,
        ...(typeof st.mode === 'number' ? { originalMode: st.mode } : {}),
      });
      if (childIsDir) stack.push(childPath);
    }
  }

  return { ok: true, isDir: rootIsDir, entries };
}

/** 仅对确含只读位 (或桩测试未提供 mode) 的条目剥离只读属性, 并返回已修改记录以便失败时回滚 */
async function stripReadOnlyPlanned(
  entries: readonly Win32EntryPlan[],
  chmod: Required<Pick<TrashDeps, 'chmod'>>['chmod'],
): Promise<Array<{ path: string; originalMode: number }>> {
  const mutated: Array<{ path: string; originalMode: number }> = [];
  for (const item of entries) {
    const mode = item.originalMode;
    // mode === undefined 兼容轻量桩测试; 真实 FS 仅在缺少写权限位时才 chmod, 避免无谓改权
    const needsChmod = mode === undefined || Math.floor(mode / 0o200) % 2 === 0;
    if (!needsChmod) continue;
    try {
      await chmod(item.path, item.isDir ? 0o777 : 0o666);
      if (mode !== undefined) {
        mutated.push({ path: item.path, originalMode: mode % 0o10000 });
      }
    } catch {
      // 忽略单条 chmod 失败, 交由后续回收站通道判定
    }
  }
  return mutated;
}

/** 解析 Windows 系统 PowerShell 绝对路径 (校验盘符绝对路径与键名大小写, 避免裸名从被扫 cwd 劫持) */
export function resolveWindowsPowerShell(
  env: NodeJS.ProcessEnv,
  existsSync: (path: string) => boolean,
): string | null {
  const entries = Object.entries(env);
  const pick = (key: string): string =>
    (
      env[key] ??
      entries.find(([k]) => k.toLowerCase() === key.toLowerCase())?.[1] ??
      ''
    ).trim();
  const rawRoot = [pick('SystemRoot'), pick('WINDIR')].find((v) =>
    /^[A-Za-z]:[/\\]/.test(v),
  );
  const builtin = win32.join(
    rawRoot ?? 'C:\\Windows',
    'System32',
    'WindowsPowerShell',
    'v1.0',
    'powershell.exe',
  );
  return existsSync(builtin) ? builtin : null;
}

/**
 * Windows: 全树深层 < 260 字符前置拦截 + PowerShell 存在性校验 + 最小化剥离 Read-Only (失败回滚原权限)
 * + PowerShell 调用 Microsoft.VisualBasic.FileIO.FileSystem 移入回收站。
 */
async function trashWindows(
  target: string,
  deps: Required<
    Pick<
      TrashDeps,
      'env' | 'existsSync' | 'execFile' | 'lstat' | 'readdir' | 'chmod'
    >
  > & { locale?: SweepLocale },
): Promise<TrashOutcome> {
  const { locale } = deps;
  const planned = await planWindowsTrashTree(target, deps);
  if (!planned.ok) {
    return failTrash(target, planned.detail, planned.errno, locale);
  }

  const psBin = resolveWindowsPowerShell(deps.env, deps.existsSync);
  if (psBin === null) {
    return failTrash(
      target,
      loc(
        locale,
        '未找到系统 Windows PowerShell 回收站通道',
        'Windows PowerShell trash backend not found',
      ),
      'ENOENT',
      locale,
    );
  }

  const mutated = await stripReadOnlyPlanned(planned.entries, deps.chmod);

  const method = planned.isDir ? 'DeleteDirectory' : 'DeleteFile';
  const command =
    'Add-Type -AssemblyName Microsoft.VisualBasic; ' +
    `[Microsoft.VisualBasic.FileIO.FileSystem]::${method}(` +
    "$env:SWEEP_TRASH_TARGET, 'OnlyErrorDialogs', 'SendToRecycleBin')";

  const res = await deps.execFile(
    psBin,
    ['-NoProfile', '-NonInteractive', '-Command', command],
    { ...deps.env, SWEEP_TRASH_TARGET: target },
  );
  if (res.code === 0 && res.error === undefined) {
    return { ok: true, target, backend: 'win32-powershell-vb' };
  }
  // 回收站失败时尽力恢复此前被放宽写权限的条目, 维持磁盘原态
  for (let i = mutated.length - 1; i >= 0; i -= 1) {
    const rec = mutated[i]!;
    await deps.chmod(rec.path, rec.originalMode).catch(() => {});
  }
  const reason =
    res.stderr.trim() ||
    res.error?.message ||
    loc(locale, `退出码 ${String(res.code)}`, `exit code ${String(res.code)}`);
  return failTrash(
    target,
    loc(
      locale,
      `PowerShell 回收站: ${reason}`,
      `PowerShell Recycle Bin: ${reason}`,
    ),
    res.error?.code,
    locale,
  );
}

/**
 * 将单个已通过安全闸与路径复核的目标移入当前平台回收站 (`injected` 供三端桩测试注入)。
 * 红线: 任何失败均返回 `{ ok: false, code: 'TRASH_FAILED' }` 且保留磁盘原文件, 绝不静默降级为 `fs.rm`。
 *
 * ### 数据流转示例
 * ```text
 * Input: target = '/w/demo/cache', injected = { platform }
 * 分支 1 (darwin):
 *   存在 /usr/bin/trash -> execFile('/usr/bin/trash', ['-s', target]) -> ok: true, backend: 'macos-trash'
 *   缺失 /usr/bin/trash -> 降级 /usr/bin/osascript 经 argv 通知 Finder -> ok: true, backend: 'macos-osascript'
 * 分支 2 (linux):
 *   lstat 核验存在 -> 定位 $XDG_DATA_HOME/Trash -> wx 独占占位 info/<name>.trashinfo
 *   -> rename 移入 files/<name> -> ok: true, backend: 'linux-xdg-trash'
 *   (若 rename 报 EXDEV 跨设备 -> unlink 空 .trashinfo, 返回 TRASH_FAILED 且原文件完好)
 * 分支 3 (win32):
 *   拦截 length >= 260 (ENAMETOOLONG) -> lstat 判文件/目录 -> 定位 System32 PowerShell -> 递归剥离只读属性
 *   -> 经环境变量 SWEEP_TRASH_TARGET 调 FileSystem::DeleteDirectory/DeleteFile(..., 'SendToRecycleBin')
 *   -> ok: true, backend: 'win32-powershell-vb'
 * 分支 4 (其他平台 / 任意通道失败):
 *   Output: { ok: false, target, code: 'TRASH_FAILED', message: '...已保留原文件, 未执行永久删除', errno? }
 * ```
 */
export async function moveToTrash(
  target: string,
  injected: TrashDeps = {},
): Promise<TrashOutcome> {
  const platform = injected.platform ?? process.platform;
  const env = injected.env ?? process.env;
  const deps = {
    env,
    homedir: injected.homedir ?? (() => safeOsHomedir(env, platform)),
    now: injected.now ?? (() => new Date()),
    existsSync: injected.existsSync ?? fsExistsSync,
    execFile: injected.execFile ?? defaultExecFile,
    lstat: injected.lstat ?? fsLstat,
    readdir: injected.readdir ?? fsReaddir,
    chmod: injected.chmod ?? fsChmod,
    mkdir: injected.mkdir ?? fsMkdir,
    writeFile: injected.writeFile ?? fsWriteFile,
    rename: injected.rename ?? fsRename,
    unlink: injected.unlink ?? fsUnlink,
    getuid: injected.getuid ?? (() => process.getuid?.() ?? -1),
    locale: injected.locale,
  };

  if (platform === 'darwin') {
    return trashMacos(target, deps);
  }
  if (platform === 'linux') {
    return trashLinuxXdg(target, deps);
  }
  if (platform === 'win32') {
    return trashWindows(target, deps);
  }
  return failTrash(
    target,
    loc(
      deps.locale,
      `当前平台 (${platform}) 暂不支持系统回收站`,
      `system trash is not supported on platform (${platform})`,
    ),
    undefined,
    deps.locale,
  );
}
