/**
 * `@iyowei/taut` 可编程 API 入口 (零运行期外部依赖, 原生双语 locale 传递)。
 * 代码与运行态极客体检门禁: 0 死代码 / 0 冗余依赖 / 0 拷贝热边界 / 发行产物新鲜度与纯净度。
 */
export {
  detectStacks,
  findRustWorkspaceRoot,
  walkProjectFiles,
} from './detect.ts';
export { runTaut } from './gate.ts';
export {
  parseLipoArch,
  parseOtoolNonSystemDylibs,
  parseRustBinNames,
  runArtifactProbe,
} from './probe-artifact.ts';
export { runCopyProbe } from './probe-copy.ts';
export {
  DEFAULT_MAX_GROWTH_MB,
  DEFAULT_RUNTIME_INTERVAL_MS,
  DEFAULT_RUNTIME_WINDOW_MS,
  computeRuntimeMetrics,
  parseProcStatCpuSeconds,
  parseProcStatusMetrics,
  parsePsProcessMetrics,
  parsePsTimeSeconds,
  runRuntimeProbe,
  sampleProcessOnce,
} from './probe-runtime.ts';
export type {
  TautProcessSnapshot,
  TautRuntimeProbeDeps,
  TautRuntimeSample,
  TautSpawnedChild,
} from './probe-runtime.ts';
export {
  parseCargoClippyJson,
  parseOxlintJson,
  runDeadProbe,
  scanRustUnusedFeaturesAndDefaults,
} from './probe-dead.ts';
export { defaultExec, diagnoseTaut, probeTools, TOOL_SPECS } from './tools.ts';
export {
  ALL_DIMENSIONS,
  DEFAULT_DIMENSIONS,
  normalizeLocale,
} from './types.ts';
export type {
  TautArtifactMetric,
  TautArtifactSizeDelta,
  TautBaselineDiff,
  TautDimension,
  TautDimensionResult,
  TautDoctorReport,
  TautExecFn,
  TautExecResult,
  TautFinding,
  TautLocale,
  TautOptions,
  TautReport,
  TautRuntimeMetrics,
  TautRuntimeOptions,
  TautSeverity,
  TautStackId,
  TautSummary,
  TautToolInfo,
  TautToolStatus,
} from './types.ts';
