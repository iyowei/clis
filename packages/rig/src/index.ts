/**
 * `@iyowei/rig` — 服务端工程与容器就绪度门禁 API (External Verifier JSON Protocol v1)。
 */
export {
  appendBaselineEntry,
  computeRigBaselineDiff,
  readBaselineHistory,
  resolveBaselineFile,
  toBaselineEntry,
} from './baseline.ts';
export { loadRigConfig, validateRigConfig } from './config.ts';
export {
  detectStacks,
  discoverRepoArtifacts,
  type RepoArtifacts,
} from './detect-stacks.ts';
export { diagnoseRig } from './doctor.ts';
export { isRigError, RigError, type RigErrorCode } from './errors.ts';
export {
  readGitCommitFast,
  resolveExecutableOnPath,
  scanSourceFiles,
  type ScannedSourceFile,
} from './fs-scan.ts';
export { runRig } from './gate.ts';
export {
  parseComposeServices,
  parseContainerfile,
  type ComposeServiceBlock,
  type ContainerInstruction,
  type ParsedContainerfile,
} from './parsers.ts';
export {
  parseContainerStatsOutput,
  parseDockerSizeBytes,
} from './probe-runtime.ts';
export {
  ALL_PROBE_IDS,
  buildReproCommand,
  computeProbeStatus,
  getRuleMeta,
  getRuleTitle,
  listRules,
  RIG_RULES,
} from './rules.ts';
export type * from './types.ts';
export { applyWaiversToProbes, buildRigVerdict } from './verdict.ts';
