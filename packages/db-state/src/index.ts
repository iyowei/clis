/**
 * `@iyowei/db-state` 统一导出面 (仓内私有共享库, 构建期单文件内联进消费包)。
 */
export {
  type DbStateLocale,
  DbStateError,
  type DbToolId,
  dbLoc,
} from './types.ts';

export {
  type FileLockOptions,
  type ReadRegularFileOptions,
  assertSafeStateDir,
  assertSafeStateFile,
  ensureSafeDir,
  joinRawUncollapsed,
  readRegularTextFile,
  removeDirBestEffort,
  withFileLock,
  writeFileAtomic,
} from './fs-guard.ts';

export {
  type SensitiveCheckOptions,
  assertNoSensitiveKeys,
  detectManifestPlaintextSecrets,
  formatManifestPlaintextWarning,
} from './sensitive-guard.ts';

export {
  type BaseInstanceLockV2,
  type CoddAppDiff,
  type CoddInstanceLockV2,
  type CoddProvisionedApp,
  type InstanceLockV2,
  type K8sTargetSummary,
  type PodmanTargetSummary,
  type ReddAppDiff,
  type ReddInstanceLockV2,
  type ReddProvisionedApp,
  type TargetSummary,
  canonicalizeLockJson,
  deriveCompanionLockPath,
  deriveGlobalOnlyLockPath,
  diffCoddApps,
  diffReddApps,
  readInstanceLock,
  validateInstanceLockV2,
  writeInstanceLock,
} from './lock-file.ts';

export {
  type BareManifestLookupResult,
  type ConflictCandidateEntry,
  type EndpointConflict,
  type EndpointKind,
  type EndpointSummary,
  type GlobalConflictReport,
  type GlobalIndexEntry,
  type GlobalIndexV1,
  type GlobalInstancesQueryResult,
  type GlobalStorageKind,
  type InstanceHealthStatus,
  type QueriedInstance,
  type ResolveStateDirOptions,
  buildEndpointsFromTargets,
  collectActiveConflictCandidates,
  detectEndpointConflicts,
  extractSshHost,
  findManifestInGlobalIndex,
  formatEndpointConflictWarning,
  normalizeHostKey,
  queryGlobalInstances,
  readGlobalIndex,
  resolveGlobalDataDir,
  resolveGlobalIndexPath,
  resolveGlobalStateDir,
  resolvePeerToolStateDir,
  upsertGlobalIndexEntry,
} from './global-index.ts';

export {
  type ConflictSuggestion,
  type DetectedManifestCandidate,
  type ManifestConflictSummary,
  type ManifestDetectionResult,
  SERVICE_PREFIX,
  dedupeStackNameSegment,
  defaultManifestFileName,
  detectManifestsInDir,
  extractConflictSummary,
  formatDefaultReleaseName,
  formatScopedStackBase,
  suggestConflictFileName,
} from './naming.ts';

export {
  type EphemeralAppCredential,
  type EphemeralCredentialReason,
  type EphemeralCredentialsPayload,
  type EphemeralSystemAccount,
  type FormatCardOptions,
  buildCleanupDistHint,
  buildEphemeralNotice,
  formatEphemeralCredentialsCard,
  formatEphemeralReasonLabel,
} from './ephemeral-creds.ts';

export {
  type DefaultBackupDirOptions,
  type ResolveRemoteUserOptions,
  type ResolvedRemoteUser,
  type TargetNodeOs,
  formatDefaultBackupDir,
  matchSshHostPatterns,
  parseSshTargetHints,
  resolveSshConfigUser,
  resolveTargetRemoteUser,
} from './ssh-config.ts';

export {
  detectLeftoverDistSecrets,
  formatPreservedDistSecretsWarning,
  formatRemovedDistSecretsWarning,
  preserveRegularDistSecrets,
  resolvePreserveDistSecretFiles,
  runDistSecretAwareCommit,
} from './dist-secrets.ts';
