/**
 * 纯 JS 运行期依赖 CLI 的 Homebrew 离线捆绑包装配器 (如 `rim`)。
 *
 * 工作流:
 * 1. 安全解包已验真的 npm `.tgz` 至隔离暂存区 (`extractSafeTarGz`);
 * 2. 校验 `package.json` 身份与 `dependencies` 注册表协议白名单;
 * 3. 在隔离环境以 `--production --ignore-scripts --linker=hoisted --backend=copyfile` 补装生产依赖,
 *    清除 `.bin` / `.cache` / 锁文件并原样还原 `package.json`;
 * 4. 调用 `auditPureJsBundleTree` 核验零原生二进制 / 零安装脚本 / 零符号链接与摘要完好;
 * 5. 确定性打包为三端逐字节一致的 `.tar.gz` 并计算 SHA-256。
 */
import { spawnSync } from 'node:child_process';
import {
  cpSync,
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  renameSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { join } from 'node:path';

import {
  type OfflineBundleAuditReport,
  assertSafeRegistryDependencies,
  auditPureJsBundleTree,
  detectNativeBinaryMagic,
} from './homebrew-bundle-audit.ts';
import {
  type DiscoveredHomebrewCli,
  computeSha256Hex,
} from './homebrew-formula-core.ts';
import { assertHttpUrl } from './homebrew-http.ts';
import {
  type NativeTarget,
  assertTargetHasNative,
  stripBindingGyp,
} from './homebrew-native-bundle.ts';
import {
  extractSafeTarGz,
  packDirectoryToDeterministicTarGz,
} from './homebrew-tar.ts';
import { resolveNpmCommand } from './release-verify.ts';
import { makeTmpRoot } from './tmp-root.ts';

export {
  type OfflineBundleAuditReport,
  assertSafeRegistryDependencies,
  auditPureJsBundleTree,
  detectNativeBinaryMagic,
};

const UNSAFE_INSTALL_ENV_RE =
  /^(?:npm_config_|bun_config_|npm_lifecycle_|npm_package_json$|npm_execpath$|init_cwd$|bun_options$|bun_inspect_preload$|node_options$|node_tls_reject_unauthorized$)/i;
const DEFAULT_INSTALL_TIMEOUT_MS = 180_000;
const DEFAULT_INSTALL_MAX_ATTEMPTS = 3;
const DEFAULT_INSTALL_RETRY_DELAY_MS = 2_000;
const TRANSIENT_NM_DIR_RE =
  /(?:^|[\\/])node_modules[\\/](?:\.bin|\.cache)(?:$|[\\/])/;

export interface AssembledOfflineBundle {
  tarGzBytes: Uint8Array;
  sha256: string;
  audit: OfflineBundleAuditReport;
}

export type InstallDepsFn = (
  packageDir: string,
  registry: string,
  /** 带原生预编译依赖的包按目标平台装配 (纯 JS 包为 undefined) */
  target?: NativeTarget,
) => Promise<void> | void;

export interface AssembleOfflineBundleOptions {
  cli: DiscoveredHomebrewCli;
  version: string;
  npmTgzBytes: Uint8Array;
  registry: string;
  installDepsFn?: InstallDepsFn;
  /** 目标平台: 带原生预编译依赖 (`cli.nativeScopes`) 的包必须指定, 装配只含该平台的预编译包 */
  target?: NativeTarget;
}

function buildIsolatedBunEnv(cfgDir: string): NodeJS.ProcessEnv {
  const emptyHome = join(cfgDir, 'home');
  const cacheDir = join(cfgDir, 'bun-cache');
  mkdirSync(emptyHome, { recursive: true });
  mkdirSync(cacheDir, { recursive: true });
  const base: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) {
    if (v !== undefined && !UNSAFE_INSTALL_ENV_RE.test(k)) base[k] = v;
  }
  return {
    ...base,
    HOME: emptyHome,
    USERPROFILE: emptyHome,
    APPDATA: join(emptyHome, 'AppData', 'Roaming'),
    LOCALAPPDATA: join(emptyHome, 'AppData', 'Local'),
    XDG_CONFIG_HOME: join(emptyHome, '.config'),
    XDG_CACHE_HOME: join(emptyHome, '.cache'),
    BUN_INSTALL_CACHE_DIR: cacheDir,
  };
}

function stripTransientNodeModulesDirs(nmDir: string): void {
  if (!existsSync(nmDir)) return;
  for (const ent of readdirSync(nmDir, { withFileTypes: true })) {
    const abs = join(nmDir, ent.name);
    if (ent.name === '.bin' || ent.name === '.cache') {
      rmSync(abs, { recursive: true, force: true });
      continue;
    }
    if (ent.isDirectory()) {
      stripTransientNodeModulesDirs(abs);
    }
  }
}

function moveDirAcrossMounts(src: string, dest: string): void {
  rmSync(dest, { recursive: true, force: true });
  try {
    renameSync(src, dest);
  } catch {
    cpSync(src, dest, { recursive: true, verbatimSymlinks: true });
    rmSync(src, { recursive: true, force: true });
  }
}

const delayMs = (ms: number): Promise<void> =>
  new Promise((resolveTimer) => {
    setTimeout(resolveTimer, ms);
  });

/** 在 `node_modules/pkg` 隔离壳、空家目录与清洗环境变量下补装生产依赖 (防祖先 workspaces/overrides 与环境投毒) */
export async function installProductionDepsWithBun(
  packageDir: string,
  registry: string,
  options: {
    bunBin?: string;
    timeoutMs?: number;
    maxAttempts?: number;
    retryDelayMs?: number;
    /** 交叉补装目标平台 (`--os` / `--cpu` / `--libc`), 缺省按本机 */
    target?: NativeTarget;
  } = {},
): Promise<void> {
  const safeRegistry = assertHttpUrl(registry, 'npm registry');
  const pkgPath = join(packageDir, 'package.json');
  const parsed = JSON.parse(readFileSync(pkgPath, 'utf8')) as Record<
    string,
    unknown
  >;
  assertSafeRegistryDependencies(parsed.dependencies);
  assertSafeRegistryDependencies(parsed.optionalDependencies);

  const prodManifest: Record<string, unknown> = {
    name: parsed.name,
    version: parsed.version,
    ...(parsed.dependencies !== undefined
      ? { dependencies: parsed.dependencies }
      : {}),
    ...(parsed.optionalDependencies !== undefined
      ? { optionalDependencies: parsed.optionalDependencies }
      : {}),
  };

  const cfgDir = makeTmpRoot('homebrew-depcfg-');
  try {
    const cleanBunfig = join(cfgDir, 'bunfig.toml');
    writeFileSync(cleanBunfig, 'env = false\npreload = []\n', 'utf8');
    // 将临时包放入 node_modules/pkg 隔离壳, 切断 Bun 向上寻找祖先 workspaces/overrides 的路径 (对齐 install.sh R20-B02)
    const isolatedPkgDir = join(cfgDir, 'node_modules', 'pkg');
    mkdirSync(isolatedPkgDir, { recursive: true });
    writeFileSync(
      join(isolatedPkgDir, 'package.json'),
      `${JSON.stringify(prodManifest, null, 2)}\n`,
      'utf8',
    );

    const bunBin = options.bunBin ?? process.execPath;
    const args = [
      'install',
      `--config=${cleanBunfig}`,
      '--no-env-file',
      '--production',
      '--ignore-scripts',
      '--no-save',
      '--no-cache',
      '--linker=hoisted',
      '--backend=copyfile',
      `--registry=${safeRegistry}`,
      ...(options.target !== undefined
        ? [
            `--os=${options.target.os}`,
            `--cpu=${options.target.cpu}`,
            ...(options.target.libc !== undefined
              ? [`--libc=${options.target.libc}`]
              : []),
          ]
        : []),
    ];
    const maxAttempts = Math.max(
      1,
      options.maxAttempts ?? DEFAULT_INSTALL_MAX_ATTEMPTS,
    );
    const retryDelayMs = Math.max(
      0,
      options.retryDelayMs ?? DEFAULT_INSTALL_RETRY_DELAY_MS,
    );
    const env = buildIsolatedBunEnv(cfgDir);

    let lastError = '';
    for (let attempt = 1; attempt <= maxAttempts; attempt += 1) {
      rmSync(join(isolatedPkgDir, 'node_modules'), {
        recursive: true,
        force: true,
      });
      const res = spawnSync(bunBin, args, {
        cwd: isolatedPkgDir,
        env,
        encoding: 'utf8',
        stdio: ['ignore', 'pipe', 'pipe'],
        timeout: options.timeoutMs ?? DEFAULT_INSTALL_TIMEOUT_MS,
      });
      if (res.error === undefined && res.status === 0) {
        lastError = '';
        break;
      }
      const detail =
        res.error?.message ?? (res.stderr || res.stdout || '').trim();
      lastError = `离线捆绑包补装运行期依赖失败 (第 ${attempt}/${maxAttempts} 次, exit ${String(res.status)}): ${detail}`;
      if (attempt < maxAttempts && retryDelayMs > 0) {
        await delayMs(retryDelayMs * attempt);
      }
    }
    if (lastError !== '') throw new Error(lastError);

    const installedNm = join(isolatedPkgDir, 'node_modules');
    if (existsSync(installedNm)) {
      stripTransientNodeModulesDirs(installedNm);
      moveDirAcrossMounts(installedNm, join(packageDir, 'node_modules'));
    }
  } finally {
    rmSync(cfgDir, { recursive: true, force: true });
  }
}

/** 离线从本仓 `node_modules` 复制目标包的传递生产依赖闭包 (供本地零外网预演与校验) */
export function copyWorkspaceRuntimeDeps(
  repoRoot: string,
  packageDir: string,
): void {
  const pkg = JSON.parse(
    readFileSync(join(packageDir, 'package.json'), 'utf8'),
  ) as {
    dependencies?: Record<string, string>;
    optionalDependencies?: Record<string, string>;
  };
  assertSafeRegistryDependencies(pkg.dependencies);
  assertSafeRegistryDependencies(pkg.optionalDependencies);

  const srcNm = join(repoRoot, 'node_modules');
  const dstNm = join(packageDir, 'node_modules');
  mkdirSync(dstNm, { recursive: true });
  const visitedTop = new Set<string>();
  const visitedNested = new Set<string>();
  const queue: Array<{ name: string; required: boolean; parentDir?: string }> =
    [
      ...Object.keys(pkg.dependencies ?? {}).map((name) => ({
        name,
        required: true,
      })),
      ...Object.keys(pkg.optionalDependencies ?? {}).map((name) => ({
        name,
        required: false,
      })),
    ];

  while (queue.length > 0) {
    const item = queue.shift()!;
    const nestedDir =
      item.parentDir !== undefined
        ? join(item.parentDir, 'node_modules', item.name)
        : undefined;
    let resolvedDir: string;
    if (
      nestedDir !== undefined &&
      existsSync(join(nestedDir, 'package.json'))
    ) {
      if (visitedNested.has(nestedDir)) continue;
      visitedNested.add(nestedDir);
      resolvedDir = nestedDir;
    } else {
      if (visitedTop.has(item.name)) continue;
      visitedTop.add(item.name);
      const srcPkgDir = join(srcNm, item.name);
      if (!existsSync(join(srcPkgDir, 'package.json'))) {
        if (item.required) {
          throw new Error(`本仓 node_modules 缺少必需运行期依赖: ${item.name}`);
        }
        continue;
      }
      const dstPkgDir = join(dstNm, item.name);
      mkdirSync(join(dstPkgDir, '..'), { recursive: true });
      cpSync(srcPkgDir, dstPkgDir, {
        recursive: true,
        dereference: true,
        filter: (srcPath) => !TRANSIENT_NM_DIR_RE.test(srcPath),
      });
      resolvedDir = dstPkgDir;
    }

    const depPkg = JSON.parse(
      readFileSync(join(resolvedDir, 'package.json'), 'utf8'),
    ) as {
      dependencies?: Record<string, string>;
      optionalDependencies?: Record<string, string>;
    };
    for (const next of Object.keys(depPkg.dependencies ?? {})) {
      queue.push({ name: next, required: true, parentDir: resolvedDir });
    }
    for (const next of Object.keys(depPkg.optionalDependencies ?? {})) {
      queue.push({ name: next, required: false, parentDir: resolvedDir });
    }
  }
  stripTransientNodeModulesDirs(dstNm);
}

/** 打包本仓工作区 CLI 包为等价 npm `.tgz` 字节 (供 `--from-local` 本地离线装配与验证) */
export function packLocalWorkspaceCliTarball(
  repoRoot: string,
  cli: DiscoveredHomebrewCli,
): Uint8Array {
  const pkgDir = join(repoRoot, cli.dir);
  const tmpDir = makeTmpRoot('homebrew-local-pack-');
  const cacheDir = join(tmpDir, 'npm-cache');
  const packDir = join(tmpDir, 'out');
  mkdirSync(cacheDir, { recursive: true });
  mkdirSync(packDir, { recursive: true });
  try {
    const inv = resolveNpmCommand([
      'pack',
      '--ignore-scripts',
      '--silent',
      '--no-update-notifier',
      '--cache',
      cacheDir,
      '--pack-destination',
      packDir,
    ]);
    const res = spawnSync(inv.command, inv.args, {
      cwd: pkgDir,
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: 120_000,
      ...(inv.windowsVerbatimArguments === true
        ? { windowsVerbatimArguments: true }
        : {}),
    });
    if (res.error !== undefined || res.status !== 0) {
      throw new Error(
        `npm pack (${cli.packageName}) 失败: ${res.error?.message ?? (res.stderr || res.stdout).trim()}`,
      );
    }
    const tgzName = readdirSync(packDir).find((f) => f.endsWith('.tgz'));
    if (tgzName === undefined) {
      throw new Error(`npm pack (${cli.packageName}) 未产出 .tgz 文件`);
    }
    return new Uint8Array(readFileSync(join(packDir, tgzName)));
  } finally {
    rmSync(tmpDir, { recursive: true, force: true });
  }
}

/** 将已验真 npm `.tgz` 装配、审计并确定性打包为 Homebrew 离线纯 JS 捆绑包 */
export async function assembleOfflineHomebrewBundle(
  options: AssembleOfflineBundleOptions,
): Promise<AssembledOfflineBundle> {
  const tmpRoot = makeTmpRoot('homebrew-bundle-');
  try {
    const stageDir = join(tmpRoot, 'stage', 'node_modules');
    extractSafeTarGz(options.npmTgzBytes, stageDir);
    const packageDir = join(stageDir, 'package');
    if (!existsSync(join(packageDir, 'package.json'))) {
      throw new Error(
        `${options.cli.packageName}@${options.version} tarball 解包后缺少 package/package.json`,
      );
    }
    const pkg = JSON.parse(
      readFileSync(join(packageDir, 'package.json'), 'utf8'),
    ) as { dependencies?: unknown; optionalDependencies?: unknown };
    assertSafeRegistryDependencies(pkg.dependencies);
    assertSafeRegistryDependencies(pkg.optionalDependencies);

    const nativeScopes = options.cli.nativeScopes ?? [];
    if (nativeScopes.length > 0 && options.target === undefined) {
      throw new Error(
        `${options.cli.packageName} 声明了原生预编译依赖 (${nativeScopes.join(', ')}), 装配须指定目标平台 target`,
      );
    }
    const installer: InstallDepsFn =
      options.installDepsFn ??
      ((dir, registry, target) =>
        installProductionDepsWithBun(
          dir,
          registry,
          target !== undefined ? { target } : {},
        ));
    await installer(packageDir, options.registry, options.target);
    if (nativeScopes.length > 0 && options.target !== undefined) {
      const nm = join(packageDir, 'node_modules');
      stripBindingGyp(nm);
      assertTargetHasNative(nm, nativeScopes, options.target);
    }

    const audit = auditPureJsBundleTree({
      packageDir,
      expectedPackageName: options.cli.packageName,
      expectedVersion: options.version,
      expectedBinRel: options.cli.binRel,
      expectedDistFile: options.cli.distFile ?? 'cli.js',
      expectedRuntimeDeps: options.cli.runtimeDeps,
      ...(nativeScopes.length > 0 ? { allowNativeScopes: nativeScopes } : {}),
    });

    const tarGzBytes = packDirectoryToDeterministicTarGz(packageDir, 'package');
    return { tarGzBytes, sha256: computeSha256Hex(tarGzBytes), audit };
  } finally {
    rmSync(tmpRoot, { recursive: true, force: true });
  }
}
