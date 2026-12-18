/**
 * `codd` 产物 staging 原子切换、失败回滚与一次性凭据载荷构建 (内部模块)。
 */
import { randomBytes } from 'node:crypto';
import { existsSync, mkdirSync, renameSync, rmSync } from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';

import {
  DbStateError,
  buildCleanupDistHint,
  buildEndpointsFromTargets,
  buildEphemeralNotice,
  collectActiveConflictCandidates,
  defaultManifestFileName,
  detectEndpointConflicts,
  formatEndpointConflictWarning,
  preserveRegularDistSecrets,
  readGlobalIndex,
  runDistSecretAwareCommit,
  upsertGlobalIndexEntry,
} from '@iyowei/db-state';

import { resolveK8sTarget } from './emit-k8s.ts';
import { resolvePodmanNodesAndTargets } from './emit-podman.ts';
import type { AppPoolBudget, ComputedSizing } from './formulas.ts';
import { type CoddLocale, loc } from './locale.ts';
import { type CoddCredentialPlan, planCoddCredentials } from './state-plan.ts';
import {
  assertSafeStateDir,
  assertSafeStateFile,
  deriveCompanionLockPath,
  deriveGlobalOnlyLockPath,
  joinRawUncollapsed,
  readInstanceLock,
  removeDirBestEffort,
  writeInstanceLock,
} from './state.ts';
import {
  ConfigError,
  type DeployManifest,
  type DeployMode,
  type EphemeralCredentials,
  type GenerateOptions,
  type GenerateResult,
  type InstanceLock,
  type RotateMode,
  type TargetSummary,
} from './types.ts';

export const resolveLockFileTarget = (opts: {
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
      let idx: ReturnType<typeof readGlobalIndex>;
      try {
        idx = readGlobalIndex(globalIndexFile, 'codd', options.locale);
      } catch (err) {
        if (err instanceof DbStateError) throw new ConfigError(err.message);
        throw err;
      }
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

export const runConflictCheck = (opts: {
  targets: readonly TargetSummary[];
  fingerprint: string;
  globalStateDir: string;
  peerStateDir: string | null;
  warnings: string[];
  locale?: CoddLocale;
}): void => {
  try {
    const endpoints = buildEndpointsFromTargets(opts.targets);
    const candidates = collectActiveConflictCandidates({
      tool: 'codd',
      stateDir: opts.globalStateDir,
      peerStateDir: opts.peerStateDir,
      locale: opts.locale,
    });
    const conflicts = detectEndpointConflicts({
      currentTool: 'codd',
      currentFingerprint: opts.fingerprint,
      currentEndpoints: endpoints,
      candidates,
    });
    for (const c of conflicts) {
      opts.warnings.push(formatEndpointConflictWarning(c, opts.locale));
    }
  } catch (err) {
    if (err instanceof DbStateError) throw new ConfigError(err.message);
    throw err;
  }
};

export const registerGlobalIndexEntry = (opts: {
  globalIndexFile: string;
  fingerprint: string;
  name: string;
  mode: DeployMode;
  globalOnly: boolean;
  manifestAbsPath: string | null;
  lockFile: string;
  targets: readonly TargetSummary[];
  updatedAt: string;
  locale?: CoddLocale;
}): void => {
  try {
    upsertGlobalIndexEntry(
      opts.globalIndexFile,
      'codd',
      {
        fingerprint: opts.fingerprint,
        tool: 'codd',
        name: opts.name,
        mode: opts.mode,
        storage: opts.globalOnly ? 'global-only' : 'local-lock',
        manifestPath: opts.globalOnly ? null : opts.manifestAbsPath,
        lockPath: opts.lockFile,
        endpoints: buildEndpointsFromTargets(opts.targets),
        updatedAt: opts.updatedAt,
      },
      opts.locale,
    );
  } catch (err) {
    if (err instanceof DbStateError) throw new ConfigError(err.message);
    throw err;
  }
};

interface SwappedBundleEntry {
  targetDir: string;
  backupDir: string;
  hadPrevious: boolean;
}

const rollbackSwappedBundles = (
  swapped: readonly SwappedBundleEntry[],
): boolean => {
  let allRestored = true;
  for (let i = swapped.length - 1; i >= 0; i -= 1) {
    const item = swapped[i]!;
    try {
      if (existsSync(item.targetDir)) {
        rmSync(item.targetDir, { recursive: true, force: true });
      }
      if (item.hadPrevious && existsSync(item.backupDir)) {
        renameSync(item.backupDir, item.targetDir);
      }
    } catch {
      allRestored = false;
    }
  }
  return allRestored;
};

export const commitStagedBundles = (opts: {
  stagingOutDir: string;
  outDir: string;
  bundleDirs: readonly string[];
  lockFile: string;
  prevLock: InstanceLock | null;
  nextLock: InstanceLock;
  forbiddenSecrets: readonly string[];
  preserveSecretFiles?: readonly string[];
  locale?: CoddLocale;
}): { preservedSecrets: string[] } => {
  const {
    stagingOutDir,
    outDir,
    bundleDirs,
    lockFile,
    prevLock,
    nextLock,
    forbiddenSecrets,
    preserveSecretFiles,
    locale,
  } = opts;
  const resolvedOutDir = resolve(outDir);
  assertSafeStateDir(outDir, locale, process.platform, true);
  for (const targetDir of bundleDirs) {
    assertSafeStateDir(targetDir, locale);
    if (dirname(resolve(targetDir)) !== resolvedOutDir) {
      throw new ConfigError(
        loc(
          locale,
          `拒绝提交位于输出目录之外的部署目录: ${targetDir}`,
          `Refused to commit bundle directory outside outDir: ${targetDir}`,
        ),
      );
    }
  }
  const backupOutDir = join(
    outDir,
    `.codd-backup-${process.pid}-${randomBytes(6).toString('hex')}`,
  );
  mkdirSync(backupOutDir, { recursive: true });
  const swapped: SwappedBundleEntry[] = [];
  const preservedSecrets: string[] = [];
  let wroteLock = false;
  let keepBackup = false;

  try {
    writeInstanceLock(lockFile, nextLock, { locale, forbiddenSecrets });
    wroteLock = true;

    for (const targetDir of bundleDirs) {
      const dirName = basename(targetDir);
      const hadPrevious = existsSync(targetDir);
      const backupDir = join(backupOutDir, dirName);
      if (hadPrevious) renameSync(targetDir, backupDir);
      swapped.push({ targetDir, backupDir, hadPrevious });
      renameSync(join(stagingOutDir, dirName), targetDir);
      if (
        hadPrevious &&
        preserveSecretFiles &&
        preserveSecretFiles.length > 0
      ) {
        preserveRegularDistSecrets(
          backupDir,
          targetDir,
          preserveSecretFiles,
          preservedSecrets,
        );
      }
    }
    return { preservedSecrets };
  } catch (err) {
    keepBackup = !rollbackSwappedBundles(swapped);
    if (wroteLock) {
      try {
        if (prevLock !== null)
          writeInstanceLock(lockFile, prevLock, { locale });
        else rmSync(lockFile, { force: true });
      } catch {
        // best-effort rollback
      }
    }
    throw err;
  } finally {
    if (!keepBackup) removeDirBestEffort(backupOutDir);
  }
};

export const commitBundlesWithSecretGuard = (opts: {
  stagingOutDir: string;
  outDir: string;
  bundleDirs: readonly string[];
  lockFile: string;
  prevLock: InstanceLock | null;
  nextLock: InstanceLock;
  plan: CoddCredentialPlan;
  manifest: DeployManifest;
  warnings: string[];
  locale?: CoddLocale;
}): void => {
  const { manifest, plan, prevLock } = opts;
  const isPodman =
    manifest.mode === 'single' || manifest.mode === 'replica-set';
  runDistSecretAwareCommit({
    hasPrevLock: prevLock !== null,
    emitSecrets: plan.emitSecrets,
    scenario: plan.scenario,
    isPodman,
    usesExternalSecret:
      !isPodman &&
      Boolean(
        manifest.k8s?.existingSecret?.trim() ||
        manifest.auth?.existingSecret?.trim(),
      ),
    bundleDirs: opts.bundleDirs,
    fingerprint: plan.fingerprint,
    lockFile: opts.lockFile,
    warnings: opts.warnings,
    locale: opts.locale,
    commit: (preserveSecretFiles) =>
      commitStagedBundles({
        stagingOutDir: opts.stagingOutDir,
        outDir: opts.outDir,
        bundleDirs: opts.bundleDirs,
        lockFile: opts.lockFile,
        prevLock,
        nextLock: opts.nextLock,
        forbiddenSecrets: plan.forbiddenSecrets,
        preserveSecretFiles,
        locale: opts.locale,
      }),
  });
};

export const buildEphemeralPayload = (opts: {
  plan: CoddCredentialPlan;
  appUrisByDb: Readonly<Record<string, string[]>>;
  emittedSecretsToDist: boolean;
  locale?: CoddLocale;
}): EphemeralCredentials | undefined => {
  const { plan, appUrisByDb, emittedSecretsToDist, locale } = opts;
  if (!plan.ephemeralReason) return undefined;

  const system: Record<string, { user: string; password: string }> = {};
  if (plan.generatedRootPassword) {
    system.root = {
      user: plan.rootUsername,
      password: plan.generatedRootPassword,
    };
  }
  if (plan.generatedBackupPassword) {
    system.backup = {
      user: plan.backupUsername,
      password: plan.generatedBackupPassword,
    };
  }

  const apps = plan.orderedApps
    .filter((a) => plan.generatedAppPasswords[a.db] !== undefined)
    .map((a) => ({
      id: a.db,
      user: a.user,
      password: plan.generatedAppPasswords[a.db]!,
      uris: appUrisByDb[a.db] ?? [],
    }));

  return {
    notice: buildEphemeralNotice(locale),
    reason: plan.ephemeralReason,
    ...(Object.keys(system).length > 0 ? { system } : {}),
    ...(plan.generatedKeyFile ? { keyFile: plan.generatedKeyFile } : {}),
    ...(apps.length > 0 ? { apps } : {}),
    ...(emittedSecretsToDist
      ? { cleanupHint: buildCleanupDistHint(locale) }
      : {}),
  };
};

export const runDryRunPreview = (opts: {
  manifest: DeployManifest;
  sizing: ComputedSizing;
  appPoolBudget?: AppPoolBudget;
  deployId: string;
  prevLock: InstanceLock | null;
  lockFileCandidate: string;
  globalStateDir: string;
  peerStateDir: string | null;
  globalIndexFile: string;
  rotate: RotateMode;
  bootstrap?: boolean;
  newFingerprint: boolean;
  warnings: string[];
  locale?: CoddLocale;
}): GenerateResult => {
  const plan = planCoddCredentials({
    prevLock: opts.prevLock,
    manifest: opts.manifest,
    rotate: opts.rotate,
    bootstrap: opts.bootstrap,
    newFingerprint: opts.newFingerprint,
    locale: opts.locale,
  });
  opts.warnings.push(...plan.warnings);
  const lockFile =
    opts.lockFileCandidate ||
    deriveGlobalOnlyLockPath(opts.globalStateDir, plan.fingerprint);

  const isPodman =
    opts.manifest.mode === 'single' || opts.manifest.mode === 'replica-set';
  const previewTargets: TargetSummary[] = isPodman
    ? resolvePodmanNodesAndTargets({
        manifest: opts.manifest,
        fingerprint: plan.fingerprint,
        prevLock: opts.prevLock,
        newFingerprint: plan.isFreshFingerprint,
      }).targets
    : [
        resolveK8sTarget({
          manifest: opts.manifest,
          fingerprint: plan.fingerprint,
          prevLock: opts.prevLock,
          newFingerprint: plan.isFreshFingerprint,
        }),
      ];
  const backupDirs = isPodman
    ? previewTargets.filter((t) => t.kind === 'podman').map((t) => t.backupDir)
    : [];

  runConflictCheck({
    targets: previewTargets,
    fingerprint: plan.fingerprint,
    globalStateDir: opts.globalStateDir,
    peerStateDir: opts.peerStateDir,
    warnings: opts.warnings,
    locale: opts.locale,
  });

  return {
    tool: 'codd',
    deployId: opts.deployId,
    mode: opts.manifest.mode,
    name: opts.manifest.name,
    fingerprint: plan.fingerprint,
    sizing: opts.sizing,
    ...(opts.appPoolBudget !== undefined
      ? { appPoolBudget: opts.appPoolBudget }
      : {}),
    lockFile,
    globalIndexFile: opts.globalIndexFile,
    bundleDirs: [],
    backupDirs,
    warnings: opts.warnings,
    nextSteps: [
      loc(
        opts.locale,
        '--dry-run 校验与公式测算通过, 未写出文件',
        '--dry-run validation and sizing preview passed; no files written',
      ),
    ],
  };
};
