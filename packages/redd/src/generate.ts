/**
 * `@iyowei/redd` 部署包生成主编排器:
 * 编排 `validate.ts` -> `formulas.ts` -> 无敏伴生锁 (`<stem>.lock.json`) -> 跨工具冲突检测
 * -> `emit-podman.ts` / `emit-k8s.ts` -> 原子写锁 + staging 切换 + 全局 XDG `index.json` 登记。
 */
import { randomBytes } from 'node:crypto';
import { mkdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';

import {
  DbStateError,
  ensureSafeDir,
  resolveGlobalIndexPath,
  resolveGlobalStateDir,
  resolvePeerToolStateDir,
} from '@iyowei/db-state';

import { resolveTemplateRoot } from './assets.ts';
import { emitK8sBundle } from './emit-k8s.ts';
import { emitPodmanBundles } from './emit-podman.ts';
import { type HardwareSpec, computeSizing } from './formulas.ts';
import { type ReddLocale, loc } from './locale.ts';
import {
  buildEphemeralPayload,
  commitBundlesWithSecretGuard,
  formatWin32CredentialNotice,
  registerGlobalIndexEntry,
  resolveLockFileTarget,
  runConflictCheck,
  runDryRunPreview,
} from './state-commit.ts';
import { planReddCredentials } from './state-plan.ts';
import {
  assertSafeStateDir,
  assertSafeStateFile,
  deriveGlobalOnlyLockPath,
  joinRawUncollapsed,
  readInstanceLock,
  readManifestFileText,
  removeDirBestEffort,
  withStateLock,
} from './state.ts';
import {
  ConfigError,
  type DeployManifest,
  type GenerateOptions,
  type GenerateResult,
  type InstanceLock,
  type PersistenceMode,
  type RotateMode,
  type TargetSummary,
} from './types.ts';
import { validateManifest } from './validate.ts';

const DEFAULT_HARDWARE: HardwareSpec = {
  cpuCores: 1,
  memoryGb: 2,
  diskGb: 20,
  workload: 'cache',
};

const VALID_ROTATE_MODES = new Set<string>(['none', 'apps', 'all']);

const wrapDbErr = <T>(fn: () => T): T => {
  try {
    return fn();
  } catch (err) {
    if (err instanceof DbStateError) throw new ConfigError(err.message);
    throw err;
  }
};

const parseRotateMode = (
  rawRotate: unknown,
  locale?: ReddLocale,
): RotateMode => {
  const candidate = rawRotate ?? 'none';
  if (typeof candidate !== 'string' || !VALID_ROTATE_MODES.has(candidate)) {
    throw new ConfigError(
      loc(
        locale,
        `不支持的 rotate 模式 '${String(candidate)}', 仅允许 none、apps 或 all`,
        `Unsupported rotate mode '${String(candidate)}'; expected 'none', 'apps', or 'all'`,
      ),
    );
  }
  return candidate as RotateMode;
};

const loadManifestInput = (
  rawWorkDir: string,
  workDir: string,
  options: GenerateOptions,
): { manifest: DeployManifest; manifestAbsPath: string | null } => {
  if (options.manifest) {
    const manifestAbsPath = options.manifestPath
      ? resolve(workDir, options.manifestPath)
      : null;
    return { manifest: options.manifest, manifestAbsPath };
  }
  const relPath = options.manifestPath ?? 'redis.json';
  const rawManifestPath = joinRawUncollapsed(rawWorkDir, relPath);
  assertSafeStateFile(rawManifestPath, options.locale);
  const manifestAbsPath = resolve(workDir, relPath);
  try {
    const manifest = JSON.parse(
      readManifestFileText(manifestAbsPath, options.locale).replace(
        /^\uFEFF/,
        '',
      ),
    ) as DeployManifest;
    return { manifest, manifestAbsPath };
  } catch (err) {
    if (err instanceof ConfigError) throw err;
    const d = err instanceof Error ? err.message : String(err);
    throw new ConfigError(
      loc(
        options.locale,
        `解析 JSON 清单文件失败 (${manifestAbsPath}): ${d}`,
        `Failed to parse JSON manifest (${manifestAbsPath}): ${d}`,
      ),
    );
  }
};

const runLockedGenerate = (ctx: {
  lockFile: string;
  templateRoot: string;
  outDir: string;
  deployId: string;
  stackPrefix: string;
  persistence: PersistenceMode;
  manifest: DeployManifest;
  manifestAbsPath: string | null;
  hw: HardwareSpec;
  sizing: ReturnType<typeof computeSizing>;
  rotate: RotateMode;
  bootstrap: boolean;
  newFingerprint: boolean;
  reservedFingerprint?: string;
  globalOnly: boolean;
  globalStateDir: string;
  peerStateDir: string | null;
  globalIndexFile: string;
  warnings: string[];
  locale?: ReddLocale;
}): GenerateResult => {
  const { lockFile, manifest, sizing, warnings, locale } = ctx;
  const prevLock = readInstanceLock(lockFile, locale);
  const plan = planReddCredentials({
    prevLock,
    manifest,
    rotate: ctx.rotate,
    bootstrap: ctx.bootstrap,
    newFingerprint: ctx.newFingerprint,
    reservedFingerprint: ctx.reservedFingerprint,
    locale,
  });
  warnings.push(...plan.warnings);

  const bundleDirs: string[] = [];
  const nextSteps: string[] = [];
  const stagingOutDir = join(
    ctx.outDir,
    `.redd-staging-${process.pid}-${randomBytes(6).toString('hex')}`,
  );
  mkdirSync(stagingOutDir, { recursive: true });

  let targets: TargetSummary[] = [];
  let backupDirs: string[] = [];
  let appUrisByName: Record<string, string[]> = {};
  let emittedSecretsToDist = false;

  try {
    if (manifest.mode === 'single' || manifest.mode === 'sentinel') {
      const out = emitPodmanBundles({
        podmanTplDir: join(ctx.templateRoot, 'podman'),
        outDir: ctx.outDir,
        stagingOutDir,
        deployId: ctx.deployId,
        manifest,
        hw: ctx.hw,
        sizing,
        plan,
        prevLock,
        bundleDirs,
        nextSteps,
        warnings,
        locale,
      });
      targets = out.targets;
      backupDirs = out.backupDirs;
      appUrisByName = out.appUrisByName;
      emittedSecretsToDist = plan.emitSecrets;
    } else {
      const out = emitK8sBundle({
        helmTplDir: join(ctx.templateRoot, 'helm'),
        outDir: ctx.outDir,
        stagingOutDir,
        deployId: ctx.deployId,
        manifest,
        sizing,
        plan,
        prevLock,
        bundleDirs,
        nextSteps,
        locale,
      });
      targets = [out.target];
      appUrisByName = out.appUrisByName;
      emittedSecretsToDist = out.emittedCreateSecret;
    }

    runConflictCheck({
      targets,
      fingerprint: plan.fingerprint,
      globalStateDir: ctx.globalStateDir,
      peerStateDir: ctx.peerStateDir,
      warnings,
      locale,
    });

    const updatedAt = new Date().toISOString();
    const nextLock: InstanceLock = {
      schemaVersion: 2,
      tool: 'redd',
      mode: manifest.mode,
      name: manifest.name,
      stackPrefix: ctx.stackPrefix,
      fingerprint: plan.fingerprint,
      persistence: ctx.persistence,
      targets,
      adminUsername: plan.adminUsername,
      backupUsername: plan.backupUsername,
      probeUsername: plan.probeUsername,
      replUsername: plan.replUsername,
      sentinelUsername: plan.sentinelUsername,
      provisionedApps: manifest.apps.map((a) => ({
        name: a.name,
        user: a.user,
        ...(a.keyPrefix ? { keyPrefix: a.keyPrefix } : {}),
        ...(a.readOnly !== undefined ? { readOnly: a.readOnly } : {}),
        ...(a.subscribeChannels && a.subscribeChannels.length > 0
          ? { subscribeChannels: [...a.subscribeChannels] }
          : {}),
      })),
      updatedAt,
    };

    commitBundlesWithSecretGuard({
      stagingOutDir,
      outDir: ctx.outDir,
      bundleDirs,
      lockFile,
      prevLock,
      nextLock,
      plan,
      manifest,
      warnings,
      locale,
    });
    registerGlobalIndexEntry({
      globalIndexFile: ctx.globalIndexFile,
      fingerprint: plan.fingerprint,
      name: manifest.name,
      mode: manifest.mode,
      globalOnly: ctx.globalOnly,
      manifestAbsPath: ctx.manifestAbsPath,
      lockFile,
      targets,
      updatedAt,
      locale,
    });
  } finally {
    removeDirBestEffort(stagingOutDir);
  }

  if (process.platform === 'win32' && emittedSecretsToDist) {
    warnings.push(formatWin32CredentialNotice(locale));
  }

  const ephemeralCredentials = buildEphemeralPayload({
    manifest,
    plan,
    appUrisByName,
    emittedSecretsToDist,
    locale,
  });

  return {
    tool: 'redd',
    deployId: ctx.deployId,
    mode: manifest.mode,
    name: manifest.name,
    persistence: ctx.persistence,
    fingerprint: plan.fingerprint,
    sizing,
    lockFile,
    globalIndexFile: ctx.globalIndexFile,
    bundleDirs,
    backupDirs,
    ...(ephemeralCredentials !== undefined ? { ephemeralCredentials } : {}),
    warnings,
    nextSteps,
  };
};

const resolveOutPaths = (
  options: GenerateOptions,
  rawWorkDir: string,
  workDir: string,
  manifestAbsPath: string | null,
): { rawOut: string; outDir: string } => {
  if (options.outDir) {
    return {
      rawOut: joinRawUncollapsed(rawWorkDir, options.outDir),
      outDir: resolve(workDir, options.outDir),
    };
  }
  if (manifestAbsPath !== null && !options.globalOnly) {
    const manifestDist = join(dirname(manifestAbsPath), 'dist');
    return { rawOut: manifestDist, outDir: resolve(manifestDist) };
  }
  return {
    rawOut: joinRawUncollapsed(rawWorkDir, 'dist'),
    outDir: resolve(workDir, 'dist'),
  };
};

const resolvePeerDir = (
  options: GenerateOptions,
  locale?: ReddLocale,
): string | null => {
  if (options.peerStateDir !== undefined) return options.peerStateDir;
  if (options.globalStateDir) return null;
  return wrapDbErr(() => resolvePeerToolStateDir('redd', { locale }));
};

/** 执行完整 Redis 部署包生成 (或 `--dry-run` 校验与公式测算), 零本地明文落盘 */
export const generateBundle = (
  options: GenerateOptions = {},
): GenerateResult => {
  const locale = options.locale;
  const rawWorkDir = options.workDir || options.rootDir || process.cwd();
  const workDir = resolve(rawWorkDir);
  const trimmedTemplateDir = options.templateDir?.trim();
  const resolvedTemplateOverride = trimmedTemplateDir
    ? resolve(workDir, trimmedTemplateDir)
    : undefined;
  const templateRoot = resolveTemplateRoot(
    resolvedTemplateOverride,
    import.meta.url,
    locale,
  );

  const { manifest, manifestAbsPath } = loadManifestInput(
    rawWorkDir,
    workDir,
    options,
  );
  const { rawOut, outDir } = resolveOutPaths(
    options,
    rawWorkDir,
    workDir,
    manifestAbsPath,
  );
  if (!options.dryRun) {
    assertSafeStateDir(rawOut, locale, process.platform, true);
  }
  const rotate = parseRotateMode(options.rotate, locale);

  const globalStateDir = options.globalStateDir
    ? resolve(workDir, options.globalStateDir)
    : wrapDbErr(() => resolveGlobalStateDir('redd', { locale }));
  const peerStateDir = resolvePeerDir(options, locale);
  const globalIndexFile = resolveGlobalIndexPath(globalStateDir);

  const warnings = validateManifest(manifest, locale);
  const persistence: PersistenceMode = manifest.persistence ?? 'memory-only';
  const hw = manifest.hardware ?? DEFAULT_HARDWARE;
  if (!manifest.hardware) {
    warnings.push(
      loc(
        locale,
        '未显式指定 hardware, 已采用 1C / 2G / 20G (cache) 起步基线推导参数',
        'hardware not specified; defaulted to the 1C / 2G / 20G (cache) starter baseline for sizing',
      ),
    );
  }
  const sizing = computeSizing(hw, {
    persistence,
    maxmemoryPolicy: manifest.maxmemoryPolicy,
    locale,
  });
  warnings.push(...sizing.warnings);

  const deployId = `${manifest.mode}-${manifest.name}`;
  const stackPrefix = manifest.stackPrefix ?? 'redis';
  const lockLookup = resolveLockFileTarget({
    options,
    workDir,
    rawWorkDir,
    manifest,
    manifestAbsPath,
    globalIndexFile,
  });

  if (options.dryRun) {
    return runDryRunPreview({
      manifest,
      persistence,
      sizing,
      deployId,
      prevLock: lockLookup.prevLock,
      lockFileCandidate: lockLookup.lockFile,
      globalStateDir,
      peerStateDir,
      globalIndexFile,
      rotate,
      bootstrap: Boolean(options.bootstrap),
      newFingerprint: Boolean(options.newFingerprint),
      warnings,
      locale,
    });
  }

  mkdirSync(outDir, { recursive: true });
  const prePlan = planReddCredentials({
    prevLock: lockLookup.prevLock,
    manifest,
    rotate,
    bootstrap: Boolean(options.bootstrap),
    newFingerprint: Boolean(options.newFingerprint),
    locale,
  });
  const lockFile =
    lockLookup.lockFile ||
    deriveGlobalOnlyLockPath(globalStateDir, prePlan.fingerprint);
  wrapDbErr(() => ensureSafeDir(dirname(lockFile), 0o755, locale, true));

  return withStateLock(
    lockFile,
    () =>
      runLockedGenerate({
        lockFile,
        templateRoot,
        outDir,
        deployId,
        stackPrefix,
        persistence,
        manifest,
        manifestAbsPath,
        hw,
        sizing,
        rotate,
        bootstrap: Boolean(options.bootstrap),
        newFingerprint: Boolean(options.newFingerprint),
        reservedFingerprint: prePlan.fingerprint,
        globalOnly: Boolean(options.globalOnly),
        globalStateDir,
        peerStateDir,
        globalIndexFile,
        warnings,
        locale,
      }),
    locale,
  );
};
