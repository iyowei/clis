/**
 * CLI 自更新主流程编排: 读包元数据 → 探测安装来源 → 查远端最新版 → 构造并隔离执行对应包管理器更新。
 *
 * 所有外部副作用 (fetch / spawn / fs / stdout / stderr / env / platform / spinner) 均可注入,
 * 默认采用异步静默捕获 (64 KiB 尾部上限防 OOM) + TTY 实时旋转进度接管等待期,
 * 成功收敛单行汇总、失败自动展开净化后的底层尾部日志, 传 `--verbose` 可切回实时透传。
 */
import { type Locale, stripLangArgs, t } from '@iyowei/cli-i18n';

import {
  UPDATE_VALUE_FLAGS,
  formatUpdateHelp,
  parseUpdateArgs,
} from './args.ts';
import { type GlobalRootMap } from './detect.ts';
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
  handleShadowSourceLinks,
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
import { type UpdateSpinner, createUpdateSpinner } from './spinner.ts';
import {
  type ColorChannels,
  createUpdateUi,
  detectColorChannels,
  extractRegistryHost,
  stderrSupportsSpinner,
  stripAnsi,
} from './ui.ts';
import { sanitize } from './update-helpers.ts';
import {
  formatSelfUpdateJsonResult,
  loadPackageMetaOrThrow,
  readPackageMeta,
  resolveUpdateLocale,
  resolveUpdateTargetState,
} from './update-json.ts';

export { readPackageMeta };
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
  /** 可选文档与源码链接 (在 update --help 底部展示) */
  docsUrl?: string;
  /** 显式指定本次自更新界面语言 (覆盖自动解析) */
  locale?: Locale;
  /** CLI 入口模块的 import.meta.url (用于定位相邻 package.json 与包目录) */
  entryMetaUrl?: string;
  /** 以结构化 JSON 格式输出自更新检查/执行结果 */
  json?: boolean;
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

async function executeUpdateFlow(ctx: {
  options: SelfUpdateRunOptions;
  opts: ReturnType<typeof parseUpdateArgs> & { ok: true };
  meta: PackageMeta;
  locale: Locale;
  ui: ReturnType<typeof createUpdateUi>;
  io: UpdateIO;
  rawIo: UpdateIO;
  color: ColorChannels;
  spinner: UpdateSpinner;
  jsonMode: boolean;
  capturedOut: readonly string[];
  capturedErr: readonly string[];
  deps: NonNullable<SelfUpdateRunOptions['deps']>;
}): Promise<number> {
  const {
    options,
    opts: parsed,
    meta,
    locale,
    ui,
    io,
    rawIo,
    color,
    spinner,
    jsonMode,
    capturedOut,
    capturedErr,
    deps,
  } = ctx;
  const opts = jsonMode
    ? { ...parsed.options, verbose: false }
    : parsed.options;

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

  let latestRemote: FetchVersionResult | undefined;
  const fetchVersion = async (reg: string): Promise<FetchVersionResult> => {
    const res =
      deps.fetchLatest !== undefined
        ? await deps.fetchLatest(meta.name, reg)
        : await fetchLatestVersion({
            packageName: meta.name,
            registry: reg,
            authToken: resolveRegistryAuthToken({
              packageName: meta.name,
              registry: reg,
              pm: targetPm,
              env: deps.env,
              homeDir: deps.homeDir,
              readText: deps.readText,
            }),
            locale,
          });
    latestRemote = res;
    return res;
  };

  const finalize = (exitCode: number): number => {
    if (!jsonMode) return exitCode;
    const formatted = formatSelfUpdateJsonResult(exitCode, {
      checkOnly: opts.check,
      packageName: meta.name,
      currentVersion: meta.version,
      origin,
      targetPm,
      isSourceSymlink,
      registry,
      latestRemote,
      capturedOut,
      capturedErr,
    });
    if (formatted.channel === 'err') rawIo.err(formatted.payload);
    else rawIo.out(formatted.payload);
    return exitCode;
  };

  const skipSourceUpgradeForPrivate =
    meta.isPrivate === true && opts.registry === undefined;
  if (
    opts.pm === undefined &&
    ((origin.kind === 'source' &&
      (!isSourceSymlink || skipSourceUpgradeForPrivate)) ||
      origin.kind === 'ephemeral' ||
      origin.kind === 'local-project')
  ) {
    return finalize(
      await handleNonGlobalOrigin({
        meta,
        origin,
        hasExplicitRegistry: opts.registry !== undefined,
        io,
        ui,
        spinner,
        fetchVersion,
        registry,
        locale,
      }),
    );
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
  handleShadowSourceLinks({
    binName: options.binName,
    shadowLinks,
    checkOnly: opts.check,
    deps,
    io,
    ui,
    locale,
  });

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
    return finalize(
      await handleFetchFailure({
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
      }),
    );
  }

  return finalize(
    await dispatchRemoteVersion({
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
    }),
  );
}

export async function runSelfUpdate(
  options: SelfUpdateRunOptions,
): Promise<number> {
  const usingDefaultIo = options.io === undefined;
  const rawIo: UpdateIO = options.io ?? {
    out: (line) => process.stdout.write(`${line}\n`),
    err: (line) => process.stderr.write(`${line}\n`),
  };
  const baseLocale = resolveUpdateLocale(options);
  const peeked = stripLangArgs(options.argv, {
    fallbackLocale: baseLocale,
    valueFlags: new Set(UPDATE_VALUE_FLAGS),
  });
  const preLocale =
    peeked.lang !== undefined
      ? resolveUpdateLocale(options, peeked.lang)
      : baseLocale;

  const parsed = parseUpdateArgs(options.argv, preLocale, options.binName);
  const jsonMode =
    options.json === true ||
    (parsed.ok ? parsed.options.json === true : parsed.json === true);
  const capturedOut: string[] = [];
  const capturedErr: string[] = [];
  const io: UpdateIO = jsonMode
    ? {
        out: (line) => capturedOut.push(stripAnsi(line)),
        err: (line) => capturedErr.push(stripAnsi(line)),
      }
    : rawIo;
  const deps = options.deps ?? {};
  const color: ColorChannels = jsonMode
    ? { stdout: false, stderr: false }
    : (options.color ??
      (usingDefaultIo
        ? detectColorChannels(deps.env)
        : { stdout: false, stderr: false }));

  if (!parsed.ok) {
    const msg = t(
      preLocale,
      `参数错误: ${parsed.message}`,
      `Invalid argument: ${parsed.message}`,
    );
    if (jsonMode) {
      rawIo.err(
        JSON.stringify({
          ok: false,
          error: { code: 'INVALID_ARGUMENT', message: sanitize(msg) },
        }),
      );
      return 1;
    }
    const errUi = createUpdateUi(color, preLocale);
    io.err(errUi.error(msg));
    return 1;
  }
  const opts = jsonMode
    ? { ...parsed.options, verbose: false }
    : parsed.options;
  const locale = resolveUpdateLocale(options, opts.lang);
  const ui = createUpdateUi(color, locale);

  let meta: PackageMeta;
  try {
    meta = loadPackageMetaOrThrow(options, locale);
  } catch (error) {
    const msg = error instanceof Error ? error.message : String(error);
    const errMsg = t(
      locale,
      `读取当前包信息失败: ${sanitize(msg)}`,
      `Failed to read package metadata: ${sanitize(msg)}`,
    );
    if (jsonMode) {
      rawIo.err(
        JSON.stringify({
          ok: false,
          error: { code: 'PACKAGE_META_FAILED', message: errMsg },
        }),
      );
      return 1;
    }
    io.err(ui.error(errMsg));
    return 1;
  }

  if (opts.help) {
    const helpStr = formatUpdateHelp(
      options.binName,
      meta.name,
      color.stdout,
      locale,
      options.docsUrl,
    );
    if (jsonMode) {
      rawIo.out(JSON.stringify({ ok: true, help: helpStr }, null, 2));
      return 0;
    }
    for (const line of helpStr.split('\n')) {
      io.out(line);
    }
    return 0;
  }

  const spinner = jsonMode
    ? createUpdateSpinner({ enabled: false, color: false })
    : (deps.spinner ??
      createUpdateSpinner({
        enabled: usingDefaultIo && stderrSupportsSpinner(deps.env),
        color: color.stderr,
      }));

  return executeUpdateFlow({
    options,
    opts: parsed,
    meta,
    locale,
    ui,
    io,
    rawIo,
    color,
    spinner,
    jsonMode,
    capturedOut,
    capturedErr,
    deps,
  });
}
