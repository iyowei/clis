/**
 * CLI 自更新主流程编排: 读包元数据 → 探测安装来源 → 查远端最新版 → 构造并隔离执行对应包管理器更新。
 *
 * 所有外部副作用 (fetch / spawn / fs / stdout / stderr / env / platform / spinner) 均可注入,
 * 默认采用异步静默捕获 (64 KiB 尾部上限防 OOM) + TTY 实时旋转进度接管等待期,
 * 成功收敛单行汇总、失败自动展开净化后的底层尾部日志, 传 `--verbose` 可切回实时透传。
 */
import { existsSync, readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

import {
  type Locale,
  resolveCliLocale,
  stripLangArgs,
  t,
} from '@iyowei/cli-i18n';

import { formatUpdateHelp, parseUpdateArgs } from './args.ts';
import {
  type GlobalRootMap,
  type PackageManager,
  safeRealpath,
} from './detect.ts';
import {
  type ExecuteUpgradeAsyncOptions,
  type ExecuteUpgradeResult,
  type SpawnAsyncLike,
  type UpgradePlanExecutor,
} from './exec-async.ts';
import { type CommandSpec, type SpawnLike } from './executor.ts';
import {
  emitUpdateOriginHeader,
  handleNonGlobalOrigin,
} from './non-global-flow.ts';
import {
  type FetchLike,
  type FetchVersionResult,
  fetchLatestVersion,
  resolveRegistry,
  resolveRegistryAuthToken,
} from './registry.ts';
import {
  dispatchRemoteVersion,
  handleFetchFailure,
} from './remote-dispatch.ts';
import {
  type SourceDevLink,
  createSourceLinkOps,
  findShadowSourceLinksInPath,
  findSourceDevSymlinks,
  resolveDefaultPmForSource,
} from './source-cleanup.ts';
import { type UpdateSpinner, createUpdateSpinner } from './spinner.ts';
import {
  type ColorChannels,
  createUpdateUi,
  detectColorChannels,
  extractRegistryHost,
  stderrSupportsSpinner,
} from './ui.ts';
import { resolveOrigin, sanitize } from './update-helpers.ts';

export { type UpgradePlanExecutor } from './exec-async.ts';

/** 当前 CLI 包的基本元数据 */
export interface PackageMeta {
  name: string;
  version: string;
  isPrivate: boolean;
  /** 未解软链的包根目录 */
  rawPackageRoot: string;
  /** 解析软链后的真实包根目录 */
  packageRoot: string;
}

/** 自更新输出通道 */
export interface UpdateIO {
  out: (line: string) => void;
  err: (line: string) => void;
}

/** runSelfUpdate 入口选项 */
export interface SelfUpdateRunOptions {
  /** 命令展示名 (如 sweep / codd / create-clis) */
  binName: string;
  /** 工具配置名 (用于读取对应工具独立的 lang.json 偏好, 缺省取 binName) */
  toolName?: string;
  /** 显式指定本次自更新界面语言 (覆盖自动解析) */
  locale?: Locale;
  /** CLI 入口模块的 import.meta.url (用于定位相邻 package.json 与包目录) */
  entryMetaUrl?: string;
  /** 若调用方已读好包元数据可直接传入 (测试或自定义布局) */
  meta?: PackageMeta;
  /** `update` 子命令之后的参数数组 */
  argv: readonly string[];
  /** 可选覆盖输出流 (默认 stdout / stderr) */
  io?: UpdateIO;
  /** 可选覆盖双通道着色开关 (未传且使用默认 io 时自动按 TTY / NO_COLOR / TERM=dumb 判定) */
  color?: ColorChannels;
  /** 可选注入项 (供单元测试隔离系统环境) */
  deps?: {
    platform?: NodeJS.Platform;
    env?: NodeJS.ProcessEnv;
    homeDir?: string;
    argvEntry?: string;
    pathExists?: (path: string) => boolean;
    isFile?: (path: string) => boolean;
    readText?: (path: string) => string | null;
    isSymlink?: (path: string) => boolean;
    readlink?: (path: string) => string | null;
    realpath?: (path: string) => string;
    unlink?: (path: string) => void;
    symlink?: (
      target: string,
      path: string,
      kind?: 'bin' | 'package-dir',
    ) => void;
    fetchFn?: FetchLike;
    fetchLatest?: (
      packageName: string,
      registry: string,
    ) => Promise<FetchVersionResult>;
    probeRoots?: () => GlobalRootMap;
    probeYarn?: () => string | null;
    execPlan?: UpgradePlanExecutor;
    execPlanAsync?: (
      plan: CommandSpec,
      options?: ExecuteUpgradeAsyncOptions,
    ) => Promise<ExecuteUpgradeResult>;
    spawnFn?: SpawnLike;
    spawnAsync?: SpawnAsyncLike;
    spinner?: UpdateSpinner;
  };
}

/** 从 CLI 入口模块 URL 向上定位包根目录并读取 package.json 元数据 */
export function readPackageMeta(
  entryMetaUrl: string,
  locale: Locale = 'zh',
): PackageMeta {
  const entryPath = fileURLToPath(entryMetaUrl);
  // 源码态 src/cli.ts 与打包态 dist/cli.js 均位于包根下一级目录
  const rawPackageRoot = dirname(dirname(entryPath));
  const packageRoot = safeRealpath(rawPackageRoot);
  const pkgPath = join(packageRoot, 'package.json');
  const parsed = JSON.parse(readFileSync(pkgPath, 'utf8')) as {
    name?: unknown;
    version?: unknown;
    private?: unknown;
  };
  if (typeof parsed.name !== 'string' || parsed.name === '') {
    throw new Error(
      t(
        locale,
        `无法从 ${pkgPath} 读取合法包名`,
        `Invalid package name in ${pkgPath}`,
      ),
    );
  }
  const version =
    typeof parsed.version === 'string' && parsed.version !== ''
      ? parsed.version
      : '0.0.0';
  return {
    name: parsed.name,
    version,
    isPrivate: parsed.private === true,
    rawPackageRoot,
    packageRoot,
  };
}

/**
 * 统一 CLI 自更新入口 (返回进程退出码: 0 成功 / 已最新 / 仅检查; 1 失败 / 未发布 / 无法确定安装器)。
 *
 * ### 数据流转示例
 * ```text
 * Input:  { binName: 'sweep', entryMetaUrl, argv: ['--check'] }
 * 步骤 1: parseUpdateArgs + readPackageMeta (--help 直接渲染并退 0)
 * 步骤 2: resolveOrigin (路径快路径 + 可选全局根实查) -> 确定 targetPm (opts.pm 优先)
 * 步骤 3: resolveRegistry (显式 > env > 按 pm 查家目录配置 > 官方源)
 * 步骤 4: 非全局受管且未指定 --pm -> handleNonGlobalOrigin 安全指引后退 0
 * 步骤 5: fetchLatestVersion (+可选同源 Bearer) -> 失败走 handleFetchFailure, 成功走 dispatchRemoteVersion
 * Output: 进程退出码 (0 / 1)
 * ```
 */
function resolveUpdateLocale(
  options: SelfUpdateRunOptions,
  flag?: 'system' | 'en' | 'zh',
): Locale {
  if (options.locale !== undefined) return options.locale;
  const deps = options.deps ?? {};
  return resolveCliLocale({
    toolName: options.toolName ?? options.binName,
    flag,
    platform: deps.platform,
    homedir: deps.homeDir,
    env: deps.env,
  }).locale;
}

function loadPackageMetaOrThrow(
  options: SelfUpdateRunOptions,
  locale: Locale,
): PackageMeta {
  if (options.meta !== undefined) return options.meta;
  if (options.entryMetaUrl !== undefined) {
    return readPackageMeta(options.entryMetaUrl, locale);
  }
  throw new Error(
    t(
      locale,
      '缺少 entryMetaUrl 或 meta, 无法定位当前包信息',
      'Missing entryMetaUrl or meta for package resolution',
    ),
  );
}

function resolveUpdateTargetState(input: {
  meta: PackageMeta;
  binName: string;
  explicitPm: PackageManager | undefined;
  deps: NonNullable<SelfUpdateRunOptions['deps']>;
}): {
  origin: ReturnType<typeof resolveOrigin>;
  devLinks: SourceDevLink[];
  shadowLinks: string[];
  isSourceSymlink: boolean;
  globalPm: PackageManager | undefined;
  targetPm: PackageManager | undefined;
} {
  const { meta, binName, explicitPm, deps } = input;
  const origin = resolveOrigin(meta, deps);
  const platform = deps.platform ?? process.platform;
  const env = deps.env ?? process.env;
  const entryArg =
    deps.argvEntry ??
    (typeof env.CLIS_ENTRY_ARGV1 === 'string' && env.CLIS_ENTRY_ARGV1 !== ''
      ? env.CLIS_ENTRY_ARGV1
      : process.argv[1]);
  const linkOps = createSourceLinkOps(platform, deps);
  const globalRoots =
    deps.probeRoots !== undefined ? deps.probeRoots() : undefined;
  const devLinks =
    origin.kind === 'source'
      ? findSourceDevSymlinks({
          binName,
          meta,
          argvEntry: entryArg,
          platform,
          env,
          homeDir: deps.homeDir,
          globalRoots,
          ops: linkOps,
        })
      : [];
  const shadowLinks =
    origin.kind === 'global'
      ? findShadowSourceLinksInPath({
          binName,
          platform,
          env,
          ops: linkOps,
          pathExists: deps.pathExists ?? existsSync,
        })
      : [];
  const isSourceSymlink = origin.kind === 'source' && devLinks.length > 0;
  const globalPm: PackageManager | undefined =
    origin.kind === 'global' ? origin.pm : undefined;
  const detectedPm: PackageManager | undefined =
    globalPm ??
    (isSourceSymlink
      ? resolveDefaultPmForSource({
          devLinks,
          platform,
          env,
          homeDir: deps.homeDir,
          isFile: deps.isFile,
          probeYarn: deps.probeYarn,
          spawnFn: deps.spawnFn,
        })
      : undefined);
  return {
    origin,
    devLinks,
    shadowLinks,
    isSourceSymlink,
    globalPm,
    targetPm: explicitPm ?? detectedPm,
  };
}

export async function runSelfUpdate(
  options: SelfUpdateRunOptions,
): Promise<number> {
  const usingDefaultIo = options.io === undefined;
  const io: UpdateIO = options.io ?? {
    out: (line) => process.stdout.write(`${line}\n`),
    err: (line) => process.stderr.write(`${line}\n`),
  };
  const deps = options.deps ?? {};
  const color: ColorChannels =
    options.color ??
    (usingDefaultIo
      ? detectColorChannels(deps.env)
      : { stdout: false, stderr: false });

  const baseLocale = resolveUpdateLocale(options);
  const peeked = stripLangArgs(options.argv, {
    fallbackLocale: baseLocale,
    valueFlags: new Set(['--pm', '--registry']),
  });
  const preLocale =
    peeked.lang !== undefined
      ? resolveUpdateLocale(options, peeked.lang)
      : baseLocale;

  const parsed = parseUpdateArgs(options.argv, preLocale);
  if (!parsed.ok) {
    const errUi = createUpdateUi(color, preLocale);
    io.err(
      errUi.error(
        t(
          preLocale,
          `参数错误: ${parsed.message}`,
          `Invalid argument: ${parsed.message}`,
        ),
      ),
    );
    return 1;
  }
  const opts = parsed.options;
  const locale = resolveUpdateLocale(options, opts.lang);
  const ui = createUpdateUi(color, locale);

  let meta: PackageMeta;
  try {
    meta = loadPackageMetaOrThrow(options, locale);
  } catch (error) {
    const msg = error instanceof Error ? error.message : String(error);
    io.err(
      ui.error(
        t(
          locale,
          `读取当前包信息失败: ${sanitize(msg)}`,
          `Failed to read package metadata: ${sanitize(msg)}`,
        ),
      ),
    );
    return 1;
  }

  if (opts.help) {
    for (const line of formatUpdateHelp(
      options.binName,
      meta.name,
      color.stdout,
      locale,
    ).split('\n')) {
      io.out(line);
    }
    return 0;
  }

  const spinner =
    deps.spinner ??
    createUpdateSpinner({
      enabled: usingDefaultIo && stderrSupportsSpinner(deps.env),
      color: color.stderr,
    });

  io.out(ui.header(options.binName));

  const { origin, devLinks, shadowLinks, isSourceSymlink, globalPm, targetPm } =
    resolveUpdateTargetState({
      meta,
      binName: options.binName,
      explicitPm: opts.pm,
      deps,
    });

  const registry = resolveRegistry({
    packageName: meta.name,
    toolName: options.toolName ?? options.binName,
    flagRegistry: opts.registry,
    pm: targetPm,
    env: deps.env,
    homeDir: deps.homeDir,
    readText: deps.readText,
  });

  const fetchVersion = (reg: string): Promise<FetchVersionResult> => {
    if (deps.fetchLatest !== undefined) {
      return deps.fetchLatest(meta.name, reg);
    }
    const authToken = resolveRegistryAuthToken({
      packageName: meta.name,
      registry: reg,
      pm: targetPm,
      env: deps.env,
      homeDir: deps.homeDir,
      readText: deps.readText,
    });
    return fetchLatestVersion({
      packageName: meta.name,
      registry: reg,
      authToken,
      locale,
    });
  };

  // 非全局受管场景 (纯源码无软链、未发布私有源码软链未指明源/PM、临时运行、项目本地依赖): 安全告知更新路径
  const skipSourceUpgradeForPrivate =
    meta.isPrivate === true && opts.registry === undefined;
  if (
    opts.pm === undefined &&
    ((origin.kind === 'source' &&
      (!isSourceSymlink || skipSourceUpgradeForPrivate)) ||
      origin.kind === 'ephemeral' ||
      origin.kind === 'local-project')
  ) {
    return await handleNonGlobalOrigin({
      meta,
      origin,
      hasExplicitRegistry: opts.registry !== undefined,
      io,
      ui,
      spinner,
      fetchVersion,
      registry,
      locale,
    });
  }

  emitUpdateOriginHeader({
    meta,
    origin,
    devLinks,
    isSourceSymlink,
    isCheck: opts.check,
    globalPm,
    explicitPm: opts.pm,
    targetPm,
    io,
    ui,
    locale,
  });
  if (shadowLinks.length > 0) {
    io.out(
      ui.warn(
        t(
          locale,
          `提示: PATH 中仍检测到源码软链 (${sanitize(shadowLinks.join(', '))}), 若已切回全局版可手动移除以避免路径干扰。`,
          `Note: Source symlink(s) still present in PATH (${sanitize(shadowLinks.join(', '))}); remove manually if no longer needed.`,
        ),
      ),
    );
  }

  spinner.start(
    t(locale, '正在检查最新版本', 'Checking latest version'),
    extractRegistryHost(registry),
  );
  let remote: FetchVersionResult;
  try {
    remote = await fetchVersion(registry);
  } finally {
    spinner.stop();
  }

  if (!remote.ok) {
    return await handleFetchFailure({
      binName: options.binName,
      meta,
      origin,
      targetPm,
      devLinks,
      registry,
      remote,
      opts,
      io,
      color,
      ui,
      spinner,
      deps,
      locale,
    });
  }

  return await dispatchRemoteVersion({
    binName: options.binName,
    meta,
    origin,
    targetPm,
    devLinks,
    remote,
    opts,
    io,
    color,
    ui,
    spinner,
    deps,
    locale,
  });
}
