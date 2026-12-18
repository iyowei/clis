/**
 * `create-clis` 跨平台收尾 hook (`git init` / `bun install`) 与 Windows 批处理安全转义。
 */
import { spawnSync } from 'node:child_process';
import { statSync } from 'node:fs';
import { posix, win32 } from 'node:path';
import { fileURLToPath } from 'node:url';

import { type Locale, t } from '@iyowei/cli-i18n';

import { cleanGitEnv } from '../../../scripts/lib/git-env.ts';

const WIN32_ABS_DIR_RE =
  /^(?:[A-Za-z]:[/\\]|\\\\(?![?.][/\\])[^\\/]+[/\\][^\\/]+)/;
const WIN32_DRIVE_ABS_RE = /^[A-Za-z]:[/\\]/;
const WIN32_CMD_EXE_RE = /^[A-Za-z]:[/\\].*[/\\]cmd\.exe$/i;
const WIN32_HOOK_EXTS = ['.exe', '.com', '.cmd'] as const;

const hasWinDotDotSegment = (p: string): boolean =>
  p.split(/[/\\]/).includes('..');

const isFileAt = (filePath: string): boolean => {
  try {
    return statSync(filePath).isFile();
  } catch {
    return false;
  }
};

/** 清洗安装期环境变量: 剥离宿主包管理器/运行时上下文 (npm_* 生命周期、BUN_OPTIONS 预加载与 NODE_PATH 劫持面) */
export function cleanInstallEnv(
  sourceEnv: NodeJS.ProcessEnv = process.env,
): Record<string, string> {
  const env: Record<string, string> = {};
  for (const [key, value] of Object.entries(sourceEnv)) {
    if (value === undefined) continue;
    const lower = key.toLowerCase();
    if (
      lower === 'npm_execpath' ||
      lower.startsWith('npm_lifecycle_') ||
      lower === 'bun_options' ||
      lower === 'bun_inspect_preload' ||
      lower === 'node_path'
    ) {
      continue;
    }
    env[key] = value;
  }
  return env;
}

/** cmd.exe 敏感元字符与分隔符集合 */
const CMD_META_OR_SPACE_RE = /[\s&|<>^()%!=;,]/;

/** 无法在 cmd.exe 批处理命令行中安全转义的危险字符 */
const CMD_FORBIDDEN_RE = /[\r\n\0"]/;
/** `%` 与命令连接/分组元字符叠加时在 `.cmd` 二次展开 (`call %*`) 下可触发 `^"` 逃逸, 必须拒收 */
const CMD_PERCENT_ESCAPE_HAZARD_RE = /[&|<>^()]/;

/** 将字符串包裹进双引号, 并将末尾连续反斜杠加倍防闭合引号被吞 */
function wrapDoubleQuotes(segment: string): string {
  const escaped = segment.replace(/(\\+)$/, '$1$1');
  return `"${escaped}"`;
}

/** 拆分含 `%` / `!` 的片段: 常规段双引号保护, 仅将 `%` / `!` 拆出引号并以指定前缀转义 */
function escapePercentAndBang(value: string, prefix: '^' | '^^^'): string {
  let out = '';
  let buf = '';
  for (const ch of value) {
    if (ch === '%' || ch === '!') {
      if (buf !== '') {
        out += wrapDoubleQuotes(buf);
        buf = '';
      }
      out += `${prefix}${ch}`;
    } else {
      buf += ch;
    }
  }
  if (buf !== '') out += wrapDoubleQuotes(buf);
  return out;
}

/** 转义 Windows .cmd/.bat 自身路径 (第一层 cmd.exe 解析: 常规段双引号保护, `%` / `!` 拆出用 `^`, 拒收 `%`+`[&|<>^()]`) */
function escapeBatchPath(batchPath: string): string {
  if (
    batchPath === '' ||
    CMD_FORBIDDEN_RE.test(batchPath) ||
    (batchPath.includes('%') && CMD_PERCENT_ESCAPE_HAZARD_RE.test(batchPath))
  ) {
    throw new Error(
      'Windows 批处理路径包含非法控制字符、双引号或不可安全转义的 % 组合, 拒绝经 cmd.exe 执行',
    );
  }
  if (!/[%!]/.test(batchPath)) return wrapDoubleQuotes(batchPath);
  return escapePercentAndBang(batchPath, '^');
}

/** 转义传入 .cmd/.bat 的单个参数 (防御外层 cmd.exe 与 .cmd 内部 `%*` 双层解析) */
function escapeBatchArg(arg: string): string {
  if (
    CMD_FORBIDDEN_RE.test(arg) ||
    (arg.includes('%') && CMD_PERCENT_ESCAPE_HAZARD_RE.test(arg))
  ) {
    throw new Error(
      'Windows 批处理参数包含非法控制字符、双引号或不可安全转义的 % 组合, 拒绝经 cmd.exe 执行',
    );
  }
  if (arg === '') return '""';
  if (!CMD_META_OR_SPACE_RE.test(arg)) return arg;
  if (!/[%!]/.test(arg)) return wrapDoubleQuotes(arg);
  return escapePercentAndBang(arg, '^^^');
}

/**
 * 构造安全的 Windows cmd.exe 批处理调用 (对齐 packages/cli-updater/src/windows-exec.ts):
 * 搭配 `cmd.exe /d /s /c` + `windowsVerbatimArguments: true`, 外层额外包一对 `"..."` 供 `/s` 剥离。
 */
export function buildBatchInvocation(
  batchPath: string,
  args: readonly string[],
  env: Record<string, string> = {},
): { command: string; args: string[]; windowsVerbatimArguments: boolean } {
  const allTokens = [batchPath, ...args];
  if (
    allTokens.some((tok) => tok.includes('%')) &&
    allTokens.some((tok) => CMD_PERCENT_ESCAPE_HAZARD_RE.test(tok))
  ) {
    throw new Error(
      'Windows 批处理整行同时包含 % 与命令连接/分组元字符, 存在二次展开逃逸风险, 拒绝经 cmd.exe 执行',
    );
  }
  const escapedPath = escapeBatchPath(batchPath);
  const escapedArgs = args.map((arg) => escapeBatchArg(arg));
  const inner =
    escapedArgs.length === 0
      ? escapedPath
      : `${escapedPath} ${escapedArgs.join(' ')}`;
  const sysRoot =
    env.SystemRoot?.trim() ||
    env.SYSTEMROOT?.trim() ||
    env.WINDIR?.trim() ||
    env.windir?.trim() ||
    '';
  const rawComspec = env.ComSpec?.trim() || env.COMSPEC?.trim() || '';
  let comspec = 'C:\\Windows\\System32\\cmd.exe';
  if (
    WIN32_DRIVE_ABS_RE.test(sysRoot) &&
    !CMD_FORBIDDEN_RE.test(sysRoot) &&
    !hasWinDotDotSegment(sysRoot)
  ) {
    comspec = win32.join(sysRoot, 'System32', 'cmd.exe');
  } else if (
    WIN32_CMD_EXE_RE.test(rawComspec) &&
    !CMD_FORBIDDEN_RE.test(rawComspec) &&
    !hasWinDotDotSegment(rawComspec)
  ) {
    comspec = rawComspec;
  }
  return {
    command: comspec,
    args: ['/d', '/s', '/c', `"${inner}"`],
    windowsVerbatimArguments: true,
  };
}

/**
 * 跨平台解析收尾 hook 可执行文件:
 * - POSIX 直接按裸名走 execvp;
 * - Windows 严格按绝对 PATH 依次查找 .exe / .com / .cmd (规避盘根相对路径与裸名 cwd 劫持)。
 */
export function resolveHookCommand(
  name: string,
  options: {
    platform?: NodeJS.Platform;
    pathEnv?: string;
    fileProbe?: (candidate: string) => boolean;
  } = {},
): { command: string; isBatch: boolean } {
  const platform = options.platform ?? process.platform;
  if (platform !== 'win32') return { command: name, isBatch: false };
  const pathEnv = options.pathEnv ?? process.env.PATH ?? process.env.Path ?? '';
  const fileProbe = options.fileProbe ?? isFileAt;
  for (const rawEntry of pathEnv.split(';')) {
    const raw = rawEntry.trim();
    const dir =
      raw.length > 1 && raw.startsWith('"') && raw.endsWith('"')
        ? raw.slice(1, -1).trim()
        : raw;
    if (dir === '' || !WIN32_ABS_DIR_RE.test(dir)) continue;
    for (const ext of WIN32_HOOK_EXTS) {
      const candidate = win32.join(dir, `${name}${ext}`);
      if (fileProbe(candidate)) {
        return { command: candidate, isBatch: ext === '.cmd' };
      }
    }
  }
  return { command: name, isBatch: false };
}

/** 供测试注入的子进程执行结果最小形状 */
export interface HookSpawnResult {
  status: number | null;
  signal: NodeJS.Signals | null;
  error?: Error;
  stderr?: string | Buffer | null;
}

/** 供测试注入的子进程执行器签名 */
export type HookSpawner = (
  command: string,
  args: readonly string[],
  options: {
    cwd: string;
    encoding?: 'utf8';
    stdio?: 'inherit' | ['ignore', 'pipe', 'pipe'];
    env: Record<string, string>;
    windowsVerbatimArguments?: boolean;
  },
) => HookSpawnResult;

const defaultSpawner: HookSpawner = (command, args, options) =>
  spawnSync(command, args, options);

/**
 * git init 收尾 hook (默认收尾): 清洗 GIT_* 环境变量后静默初始化, 缺失或失败清晰报错。
 * 外部副作用: 在 targetDir 建 .git 目录 (启动一次 git 子进程)。
 */
export function createGitInitHook(
  spawner: HookSpawner = defaultSpawner,
  locale: Locale = 'zh',
  platform: NodeJS.Platform = process.platform,
): (targetDir: string) => void {
  return (targetDir) => {
    const env = cleanGitEnv();
    const resolved = resolveHookCommand('git', {
      platform,
      pathEnv: env.PATH?.trim() || env.Path?.trim() || '',
    });
    if (platform === 'win32' && resolved.command === 'git') {
      throw new Error(
        t(
          locale,
          'git init 失败: 未找到 git 可执行文件 (请先安装 git, 或使用 --no-git 跳过)',
          'git init failed: git executable not found (install git or pass --no-git)',
        ),
      );
    }
    const invocation = resolved.isBatch
      ? buildBatchInvocation(resolved.command, ['init', '--quiet'], env)
      : {
          command: resolved.command,
          args: ['init', '--quiet'],
          windowsVerbatimArguments: false,
        };
    const result = spawner(invocation.command, invocation.args, {
      cwd: targetDir,
      encoding: 'utf8',
      env,
      windowsVerbatimArguments: invocation.windowsVerbatimArguments,
    });
    if (result.error !== undefined) {
      const code = (result.error as NodeJS.ErrnoException).code;
      if (code === 'ENOENT') {
        throw new Error(
          t(
            locale,
            'git init 失败: 未找到 git 可执行文件 (请先安装 git, 或使用 --no-git 跳过)',
            'git init failed: git executable not found (install git or pass --no-git)',
          ),
        );
      }
      throw new Error(
        t(
          locale,
          `git init 启动失败: ${result.error.message}`,
          `Failed to start git init: ${result.error.message}`,
        ),
      );
    }
    if (result.status !== 0) {
      const rawStderr = result.stderr;
      const stderr = (
        typeof rawStderr === 'string'
          ? rawStderr
          : (rawStderr?.toString('utf8') ?? '')
      ).trim();
      const detail = stderr.length > 0 ? `: ${stderr}` : '';
      const exitRef = String(result.status ?? result.signal);
      throw new Error(
        t(
          locale,
          `git init 失败 (退出码 ${exitRef})${detail}`,
          `git init failed (exit ${exitRef})${detail}`,
        ),
      );
    }
  };
}

/**
 * 解析独立脚本安装或当前 Bun 宿主下的兜底 Bun 可执行文件:
 * 当用户在无全局 Bun 的裸机通过一键脚本安装 `create-clis` 时, 优先回退当前 Bun 进程自身 (`process.execPath`)
 * 或相邻隔离目录 `<dataDir>/runtime/bun(.exe)`, 确保默认 `bun install` 收尾开箱可用。
 */
export function resolveFallbackBunExecutable(
  options: {
    isBunProcess?: boolean;
    execPath?: string;
    moduleUrl?: string;
    platform?: NodeJS.Platform;
    fileProbe?: (candidate: string) => boolean;
  } = {},
): string | null {
  const isBunProc =
    options.isBunProcess ?? typeof process.versions.bun === 'string';
  const execPath = options.execPath ?? process.execPath;
  const probe = options.fileProbe ?? isFileAt;
  if (isBunProc && typeof execPath === 'string' && probe(execPath)) {
    return execPath;
  }
  const platform = options.platform ?? process.platform;
  const bunBin = platform === 'win32' ? 'bun.exe' : 'bun';
  const pathOps = platform === 'win32' ? win32 : posix;
  try {
    const selfPath = fileURLToPath(options.moduleUrl ?? import.meta.url, {
      windows: platform === 'win32',
    });
    const pkgRoot = pathOps.dirname(pathOps.dirname(selfPath));
    const siblingRuntimeBun = pathOps.resolve(
      pkgRoot,
      '..',
      '..',
      'runtime',
      bunBin,
    );
    if (probe(siblingRuntimeBun)) {
      return siblingRuntimeBun;
    }
  } catch {
    // 非 file: URL 场景忽略
  }
  return null;
}

/**
 * 依赖安装收尾 hook (默认收尾): 产物是 bun 工程 (packageManager 声明 bun), 用 bun install。
 * 清洗 npm_execpath / npm_lifecycle_* 环境变量, 兼容 Windows .exe/.com/.cmd,
 * 全局 PATH 无 bun 时自动回退当前/隔离私有 Bun, 仍缺失再给出清晰指引。
 * 外部副作用: 在 targetDir 安装依赖 (stdio 透传给用户看进度)。
 */
export function createInstallHook(
  spawner: HookSpawner = defaultSpawner,
  fallbackResolver: () => string | null = () => resolveFallbackBunExecutable(),
  locale: Locale = 'zh',
  silentStdout = false,
  platform: NodeJS.Platform = process.platform,
): (targetDir: string) => void {
  return (targetDir) => {
    if (!silentStdout) {
      process.stdout.write(
        t(
          locale,
          '  安装依赖 (bun install) ...\n',
          '  Installing dependencies (bun install) ...\n',
        ),
      );
    }
    const stdioMode: 'inherit' | ['ignore', 'pipe', 'pipe'] = silentStdout
      ? ['ignore', 'pipe', 'pipe']
      : 'inherit';
    const env = cleanInstallEnv();
    const resolved = resolveHookCommand('bun', {
      platform,
      pathEnv: env.PATH?.trim() || env.Path?.trim() || '',
    });
    let result: HookSpawnResult;
    if (platform === 'win32' && resolved.command === 'bun') {
      const fallbackBun = fallbackResolver();
      if (fallbackBun === null) {
        throw new Error(
          t(
            locale,
            `依赖安装失败: 未找到 bun 可执行文件 (生成物为 bun 工程, 请先安装 bun: https://bun.sh, 或使用 --no-install 跳过后进入 ${targetDir} 手动安装)`,
            `Dependency install failed: bun executable not found (install Bun from https://bun.sh, or pass --no-install and run 'bun install' inside ${targetDir})`,
          ),
        );
      }
      result = spawner(fallbackBun, ['install'], {
        cwd: targetDir,
        stdio: stdioMode,
        env,
        windowsVerbatimArguments: false,
      });
    } else {
      const invocation = resolved.isBatch
        ? buildBatchInvocation(resolved.command, ['install'], env)
        : {
            command: resolved.command,
            args: ['install'],
            windowsVerbatimArguments: false,
          };
      result = spawner(invocation.command, invocation.args, {
        cwd: targetDir,
        stdio: stdioMode,
        env,
        windowsVerbatimArguments: invocation.windowsVerbatimArguments,
      });
      if (
        result.error !== undefined &&
        (result.error as NodeJS.ErrnoException).code === 'ENOENT'
      ) {
        const fallbackBun = fallbackResolver();
        if (fallbackBun !== null && fallbackBun !== invocation.command) {
          result = spawner(fallbackBun, ['install'], {
            cwd: targetDir,
            stdio: stdioMode,
            env,
            windowsVerbatimArguments: false,
          });
        }
      }
    }
    if (result.error !== undefined) {
      const code = (result.error as NodeJS.ErrnoException).code;
      if (code === 'ENOENT') {
        throw new Error(
          t(
            locale,
            `依赖安装失败: 未找到 bun 可执行文件 (生成物为 bun 工程, 请先安装 bun: https://bun.sh, 或使用 --no-install 跳过后进入 ${targetDir} 手动安装)`,
            `Dependency install failed: bun executable not found (install Bun from https://bun.sh, or pass --no-install and run 'bun install' inside ${targetDir})`,
          ),
        );
      }
      throw new Error(
        t(
          locale,
          `依赖安装启动失败: ${result.error.message}; 产物已生成完整, 可进入 ${targetDir} 重跑 bun install`,
          `Failed to start bun install: ${result.error.message}; files were generated, run 'bun install' inside ${targetDir}`,
        ),
      );
    }
    if (result.status !== 0) {
      const exitRef = String(result.status ?? result.signal);
      throw new Error(
        t(
          locale,
          `依赖安装失败 (退出码 ${exitRef}); 产物已生成完整, 可进入 ${targetDir} 重跑 bun install`,
          `Dependency install failed (exit ${exitRef}); files were generated, run 'bun install' inside ${targetDir}`,
        ),
      );
    }
  };
}

export interface ReadGitUserNameOptions {
  platform?: NodeJS.Platform;
  env?: NodeJS.ProcessEnv;
  fileProbe?: (candidate: string) => boolean;
  spawnSyncFn?: typeof spawnSync;
}

/** 读取全局 git user.name (Windows 仅解析绝对 PATH, 找不到时返回 null 严禁裸名 cwd 劫持) */
export function readGitUserName(
  options: ReadGitUserNameOptions = {},
): string | null {
  try {
    const platform = options.platform ?? process.platform;
    const env = options.env ?? process.env;
    const resolved = resolveHookCommand('git', {
      platform,
      pathEnv: env.PATH?.trim() || env.Path?.trim() || '',
      fileProbe: options.fileProbe,
    });
    if (platform === 'win32' && resolved.command === 'git') return null;
    const cleanEnv: Record<string, string> = {};
    for (const [k, v] of Object.entries(env)) {
      if (v !== undefined) cleanEnv[k] = v;
    }
    const invocation = resolved.isBatch
      ? buildBatchInvocation(
          resolved.command,
          ['config', '--global', 'user.name'],
          cleanEnv,
        )
      : {
          command: resolved.command,
          args: ['config', '--global', 'user.name'],
          windowsVerbatimArguments: false,
        };
    const run = options.spawnSyncFn ?? spawnSync;
    const result = run(invocation.command, invocation.args, {
      encoding: 'utf8',
      timeout: 5_000,
      windowsHide: true,
      env: cleanEnv,
      stdio: ['ignore', 'pipe', 'pipe'],
      windowsVerbatimArguments: invocation.windowsVerbatimArguments,
    });
    if (result.status !== 0) return null;
    const trimmed = (result.stdout ?? '').trim();
    return trimmed.length > 0 ? trimmed : null;
  } catch {
    return null;
  }
}
