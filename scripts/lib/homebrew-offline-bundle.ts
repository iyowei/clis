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

const UNSAFE_BUN_ENV_RE = /^(?:bun_options|bun_inspect_preload)$/i;
const DEFAULT_INSTALL_TIMEOUT_MS = 180_000;

export interface AssembledOfflineBundle {
  tarGzBytes: Uint8Array;
  sha256: string;
  audit: OfflineBundleAuditReport;
}

export type InstallDepsFn = (
  packageDir: string,
  registry: string,
) => Promise<void> | void;

export interface AssembleOfflineBundleOptions {
  cli: DiscoveredHomebrewCli;
  version: string;
  npmTgzBytes: Uint8Array;
  registry: string;
  installDepsFn?: InstallDepsFn;
}

function buildIsolatedBunEnv(cfgDir: string): NodeJS.ProcessEnv {
  const emptyHome = join(cfgDir, 'home');
  const cacheDir = join(cfgDir, 'bun-cache');
  mkdirSync(emptyHome, { recursive: true });
  mkdirSync(cacheDir, { recursive: true });
  const base: Record<string, string> = {};
  for (const [k, v] of Object.entries(process.env)) {
    if (v !== undefined && !UNSAFE_BUN_ENV_RE.test(k)) base[k] = v;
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

/** 在隔离配置与空家目录下以 `bun install --production --ignore-scripts --linker=hoisted` 补装生产依赖 */
export function installProductionDepsWithBun(
  packageDir: string,
  registry: string,
  options: { bunBin?: string; timeoutMs?: number } = {},
): void {
  const pkgPath = join(packageDir, 'package.json');
  const originalRaw = readFileSync(pkgPath, 'utf8');
  const parsed = JSON.parse(originalRaw) as Record<string, unknown>;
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
    writeFileSync(
      pkgPath,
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
      `--registry=${registry.replace(/\/+$/, '')}`,
    ];
    const res = spawnSync(bunBin, args, {
      cwd: packageDir,
      env: buildIsolatedBunEnv(cfgDir),
      encoding: 'utf8',
      stdio: ['ignore', 'pipe', 'pipe'],
      timeout: options.timeoutMs ?? DEFAULT_INSTALL_TIMEOUT_MS,
    });
    if (res.error !== undefined || res.status !== 0) {
      const detail =
        res.error?.message ?? (res.stderr || res.stdout || '').trim();
      throw new Error(
        `离线捆绑包补装运行期依赖失败 (exit ${String(res.status)}): ${detail}`,
      );
    }
  } finally {
    writeFileSync(pkgPath, originalRaw, 'utf8');
    rmSync(cfgDir, { recursive: true, force: true });
  }

  for (const stray of [
    join(packageDir, 'node_modules', '.bin'),
    join(packageDir, 'node_modules', '.cache'),
    join(packageDir, 'bun.lock'),
    join(packageDir, 'bun.lockb'),
    join(packageDir, 'package-lock.json'),
  ]) {
    rmSync(stray, { recursive: true, force: true });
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
  const visited = new Set<string>();
  const queue = [
    ...Object.keys(pkg.dependencies ?? {}),
    ...Object.keys(pkg.optionalDependencies ?? {}),
  ];

  while (queue.length > 0) {
    const dep = queue.shift()!;
    if (visited.has(dep)) continue;
    visited.add(dep);
    const srcPkgDir = join(srcNm, dep);
    const srcPkgJson = join(srcPkgDir, 'package.json');
    if (!existsSync(srcPkgJson)) {
      if (pkg.dependencies !== undefined && dep in pkg.dependencies) {
        throw new Error(`本仓 node_modules 缺少运行期依赖: ${dep}`);
      }
      continue;
    }
    const dstPkgDir = join(dstNm, dep);
    mkdirSync(join(dstPkgDir, '..'), { recursive: true });
    cpSync(srcPkgDir, dstPkgDir, { recursive: true, dereference: true });
    const depPkg = JSON.parse(readFileSync(srcPkgJson, 'utf8')) as {
      dependencies?: Record<string, string>;
      optionalDependencies?: Record<string, string>;
    };
    for (const next of [
      ...Object.keys(depPkg.dependencies ?? {}),
      ...Object.keys(depPkg.optionalDependencies ?? {}),
    ]) {
      if (!visited.has(next)) queue.push(next);
    }
  }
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
    const stageDir = join(tmpRoot, 'stage');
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

    const installer = options.installDepsFn ?? installProductionDepsWithBun;
    await installer(packageDir, options.registry);

    const audit = auditPureJsBundleTree({
      packageDir,
      expectedPackageName: options.cli.packageName,
      expectedVersion: options.version,
      expectedBinRel: options.cli.binRel,
      expectedRuntimeDeps: options.cli.runtimeDeps,
    });

    const tarGzBytes = packDirectoryToDeterministicTarGz(packageDir, 'package');
    return { tarGzBytes, sha256: computeSha256Hex(tarGzBytes), audit };
  } finally {
    rmSync(tmpRoot, { recursive: true, force: true });
  }
}
