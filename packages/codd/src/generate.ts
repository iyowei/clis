/**
 * `@iyowei/codd` 部署包生成主编排器:
 * 编排 `validate.ts` -> `formulas.ts` -> 无敏伴生锁 (`<stem>.lock.json`) -> 跨工具冲突检测
 * -> `emit-podman.ts` / `emit-k8s.ts` -> 原子写锁 + staging 切换 + 全局 XDG `index.json` 登记。
 */
import { randomBytes } from 'node:crypto';
import { existsSync, mkdirSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';

import {
  DbStateError,
  defaultManifestFileName,
  ensureSafeDir,
  readGlobalIndex,
  resolveGlobalIndexPath,
  resolveGlobalStateDir,
  resolvePeerToolStateDir,
} from '@iyowei/db-state';

import { resolveTemplateRoot } from './assets.ts';
import { emitK8sBundle } from './emit-k8s.ts';
import { emitPodmanBundles } from './emit-podman.ts';
import { type HardwareSpec, computeSizing } from './formulas.ts';
import { type CoddLocale, loc } from './locale.ts';
import {
  buildEphemeralPayload,
  commitStagedBundles,
  registerGlobalIndexEntry,
  runConflictCheck,
  runDryRunPreview,
} from './state-commit.ts';
import { planCoddCredentials } from './state-plan.ts';
import {
  assertSafeStateDir,
  assertSafeStateFile,
  deriveCompanionLockPath,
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
  type RotateMode,
  type TargetSummary,
} from './types.ts';
import { validateManifest } from './validate.ts';

const DEFAULT_HARDWARE: HardwareSpec = {
  cpuCores: 2,
  memoryGb: 2,
  diskGb: 32,
  workload: 'balanced',
};

const wrapDbErr = <T>(fn: () => T): T => {
  try {
    return fn();
  } catch (err) {
    if (err instanceof DbStateError) throw new ConfigError(err.message);
    throw err;
  }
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
  const relPath = options.manifestPath ?? 'mongodb.json';
  const rawManifestPath = joinRawUncollapsed(rawWorkDir, relPath);
  assertSafeStateFile(rawManifestPath, options.locale);
  const manifestAbsPath = resolve(workDir, relPath);
  try {
    const manifest = JSON.parse(
      readManifestFileText(manifestAbsPath, options.locale),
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

const resolveLockFileTarget = (opts: {
  options: GenerateOptions;
  workDir: string;
  rawWorkDir: string;
  manifest: DeployManifest;
  manifestAbsPath: string | null;
  globalIndexFile: string;
}): { lockFile: string; prevLock: InstanceLock | null } => {
  const {
    options,
    workDir,
    rawWorkDir,
    manifest,
    manifestAbsPath,
    globalIndexFile,
  } = opts;
  if (options.lockFile) {
    const rawLock = joinRawUncollapsed(rawWorkDir, options.lockFile);
    assertSafeStateFile(rawLock, options.locale);
    const lockFile = resolve(workDir, options.lockFile);
    return { lockFile, prevLock: readInstanceLock(lockFile, options.locale) };
  }
  if (options.globalOnly) {
    if (!options.newFingerprint && existsSync(globalIndexFile)) {
      const idx = wrapDbErr(() =>
        readGlobalIndex(globalIndexFile, 'codd', options.locale),
      );
      const matched = Object.values(idx.entries).find(
        (e) =>
          e.storage === 'global-only' &&
          e.mode === manifest.mode &&
          e.name === manifest.name &&
          existsSync(e.lockPath),
      );
      if (matched) {
        return {
          lockFile: matched.lockPath,
          prevLock: readInstanceLock(matched.lockPath, options.locale),
        };
      }
    }
    return { lockFile: '', prevLock: null };
  }
  const anchorManifest =
    manifestAbsPath ??
    resolve(workDir, defaultManifestFileName('codd', manifest.name));
  const lockFile = deriveCompanionLockPath(anchorManifest);
  return { lockFile, prevLock: readInstanceLock(lockFile, options.locale) };
};

const runLockedGenerate = (ctx: {
  lockFile: string;
  templateRoot: string;
  outDir: string;
  deployId: string;
  stackPrefix: string;
  manifest: DeployManifest;
  manifestAbsPath: string | null;
  hw: HardwareSpec;
  sizing: ReturnType<typeof computeSizing>;
  rotate: RotateMode;
  newFingerprint: boolean;
  reservedFingerprint?: string;
  globalOnly: boolean;
  globalStateDir: string;
  peerStateDir: string | null;
  globalIndexFile: string;
  warnings: string[];
  locale?: CoddLocale;
}): GenerateResult => {
  const { lockFile, manifest, sizing, warnings, locale } = ctx;
  const prevLock = readInstanceLock(lockFile, locale);
  const plan = planCoddCredentials({
    prevLock,
    manifest,
    rotate: ctx.rotate,
    newFingerprint: ctx.newFingerprint,
    reservedFingerprint: ctx.reservedFingerprint,
    locale,
  });
  warnings.push(...plan.warnings);

  const bundleDirs: string[] = [];
  const nextSteps: string[] = [];
  const stagingOutDir = join(
    ctx.outDir,
    `.codd-staging-${process.pid}-${randomBytes(6).toString('hex')}`,
  );
  mkdirSync(stagingOutDir, { recursive: true });

  let targets: TargetSummary[] = [];
  let backupDirs: string[] = [];
  let appUrisByDb: Record<string, string[]> = {};
  let emittedSecretsToDist = false;

  try {
    if (manifest.mode === 'single' || manifest.mode === 'replica-set') {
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
      appUrisByDb = out.appUrisByDb;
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
      appUrisByDb = out.appUrisByDb;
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
      tool: 'codd',
      mode: manifest.mode,
      name: manifest.name,
      stackPrefix: ctx.stackPrefix,
      fingerprint: plan.fingerprint,
      targets,
      rootUsername: plan.rootUsername,
      backupUsername: plan.backupUsername,
      primaryAppDb: plan.primaryAppDb,
      provisionedApps: plan.orderedApps.map((a) => ({
        db: a.db,
        user: a.user,
      })),
      updatedAt,
    };

    commitStagedBundles({
      stagingOutDir,
      outDir: ctx.outDir,
      bundleDirs,
      lockFile,
      prevLock,
      nextLock,
      forbiddenSecrets: plan.forbiddenSecrets,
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
    warnings.push(
      loc(
        locale,
        '当前在 Windows 环境写出首次敏感凭据文件 (.env.secrets / create-secret.sh), POSIX 0600/0700 权限不会在 NTFS 上强制生效, 请通过 icacls 核查目录 ACL 并在部署确认后及时清理 dist/',
        'Initial sensitive credential files (.env.secrets / create-secret.sh) were written on Windows where POSIX 0600/0700 permissions are not enforced on NTFS; verify ACLs with icacls and clean dist/ after deployment',
      ),
    );
  }

  const ephemeralCredentials = buildEphemeralPayload({
    plan,
    appUrisByDb,
    emittedSecretsToDist,
    locale,
  });

  return {
    tool: 'codd',
    deployId: ctx.deployId,
    mode: manifest.mode,
    name: manifest.name,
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
  locale?: CoddLocale,
): string | null => {
  if (options.peerStateDir !== undefined) return options.peerStateDir;
  if (options.globalStateDir) return null;
  return wrapDbErr(() => resolvePeerToolStateDir('codd', { locale }));
};

/** 执行完整 MongoDB 部署包生成 (或 `--dry-run` 校验与公式测算), 零本地明文落盘 */
export const generateBundle = (
  options: GenerateOptions = {},
): GenerateResult => {
  const locale = options.locale;
  const rawWorkDir = options.workDir || options.rootDir || process.cwd();
  const workDir = resolve(rawWorkDir);
  const resolvedTemplateOverride = options.templateDir
    ? resolve(workDir, options.templateDir)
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
  const rotate: RotateMode = options.rotate ?? 'none';

  const globalStateDir = options.globalStateDir
    ? resolve(workDir, options.globalStateDir)
    : wrapDbErr(() => resolveGlobalStateDir('codd', { locale }));
  const peerStateDir = resolvePeerDir(options, locale);
  const globalIndexFile = resolveGlobalIndexPath(globalStateDir);

  const warnings = validateManifest(manifest, locale);
  const hw = manifest.hardware ?? DEFAULT_HARDWARE;
  if (!manifest.hardware) {
    warnings.push(
      loc(
        locale,
        '未显式指定 hardware, 已采用通用 2C / 2G / 32G 起步基线推导参数',
        'hardware not specified; defaulted to the 2C / 2G / 32G starter baseline for sizing',
      ),
    );
  }
  const sizing = computeSizing(hw, locale);
  warnings.push(...sizing.warnings);

  const deployId = `${manifest.mode}-${manifest.name}`;
  const stackPrefix = manifest.stackPrefix ?? 'mongo';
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
      sizing,
      deployId,
      prevLock: lockLookup.prevLock,
      lockFileCandidate: lockLookup.lockFile,
      globalStateDir,
      peerStateDir,
      globalIndexFile,
      rotate,
      newFingerprint: Boolean(options.newFingerprint),
      warnings,
      locale,
    });
  }

  mkdirSync(outDir, { recursive: true });
  const prePlan = planCoddCredentials({
    prevLock: lockLookup.prevLock,
    manifest,
    rotate,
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
        manifest,
        manifestAbsPath,
        hw,
        sizing,
        rotate,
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
