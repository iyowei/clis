/**
 * harden-loop 全局数据契约类型 (单向根底盘, 零外部导入)。
 */

export type TargetKind = 'skill' | 'package' | 'dir';

export type SurfaceCategory =
  | 'UNCOVERED_RANGE'
  | 'UNGUARDED_JSON_PARSE'
  | 'SILENT_CATCH'
  | 'PATH_SYMLINK_BOUNDARY'
  | 'UNCHECKED_FS_TYPE'
  | 'CROSS_PLATFORM_REDLINE'
  | 'CLI_FUZZ_ANOMALY'
  | 'DOC_CONTRACT_DRIFT';

export type SurfaceSeverity = 'high' | 'medium' | 'low';

export type SurfaceVerdict =
  'OPEN' | 'FIXED' | 'VERIFIED_SAFE' | 'DEFERRED' | 'WONTFIX';

export type StoppingDecision =
  'CONTINUE' | 'ACTIVE_ROUND' | 'CONVERGED' | 'MAX_ROUNDS_REACHED';

export interface TargetMetadata {
  repoRoot: string;
  targetRel: string;
  kind: TargetKind;
  cliEntryRel: string | null;
  hasPackageJson: boolean;
  hasSkillDoc: boolean;
  hasSchema: boolean;
  totalSourceFiles: number;
  totalTestFiles: number;
  totalDocFiles: number;
}

export interface SlicePlan {
  sliceIndex: number;
  label: string;
  sourceFiles: string[];
  testFiles: string[];
  contractFiles: string[];
  allFiles: string[];
}

export interface AttackSurface {
  id: string;
  sliceIndex: number;
  category: SurfaceCategory;
  severity: SurfaceSeverity;
  file: string;
  line: number;
  endLine: number;
  summary: string;
  suggestedProbe: string;
  fileSha256: string;
}

export interface ProbeReceipt {
  probeId: string;
  surfaceIds: string[];
  mode: 'cmd' | 'script';
  commandOrPath: string;
  expectExit: '0' | 'nonzero' | 'any';
  exitCode: number | null;
  passedExpectation: boolean;
  durationMs: number;
  stdoutExcerpt: string;
  stderrExcerpt: string;
  contentSha256: string;
  note: string;
  executedAt: string;
}

export interface SurfaceDisposition {
  surfaceId: string;
  file: string;
  category: SurfaceCategory;
  verdict: Exclude<SurfaceVerdict, 'OPEN'>;
  reason: string;
  probeId?: string;
  upgradeTrigger?: string;
  counterEvidence?: string;
  fileSha256AtDecision: string;
  recordedAt: string;
}

export interface GateStepResult {
  name: string;
  command: string;
  passed: boolean;
  exitCode: number | null;
  durationMs: number;
  outputExcerpt: string;
}

export interface RedBeforeGreenProof {
  mode: 'verified' | 'skipped-no-prod-change' | 'skipped-by-flag';
  testedFiles: string[];
  redConfirmed: boolean;
  redExitCode: number | null;
  redOutputExcerpt: string;
}

export interface RoundState {
  roundId: string;
  roundNumber: number;
  sliceIndex: number;
  sliceLabel: string;
  startedAt: string;
  closedAt?: string;
  status: 'ACTIVE' | 'KEEP' | 'CLEAN_CLOSED' | 'ROLLED_BACK';
  snapshotDir: string;
  baselineGitStatus: string[];
  filesInSlice: string[];
  rippleFiles: string[];
  fileBaselineHashes: Record<string, string>;
  surfaces: AttackSurface[];
  probes: ProbeReceipt[];
  dispositions: Record<string, SurfaceDisposition>;
  failedEvaluateAttempts: number;
  summary?: string;
  touchedFiles?: string[];
  commitHash?: string;
  redBeforeGreen?: RedBeforeGreenProof;
}

export interface HistoricalSurfaceEntry {
  surfaceId: string;
  file: string;
  category: SurfaceCategory;
  verdict: 'DEFERRED' | 'WONTFIX';
  reason: string;
  upgradeTrigger?: string;
  counterEvidence?: string;
  fileSha256AtDecision: string;
  recordedAt: string;
  roundId: string;
}

export interface FixedRecord {
  roundId: string;
  roundNumber: number;
  sliceIndex: number;
  summary: string;
  surfaceIds: string[];
  touchedFiles: string[];
  commitHash: string | null;
  redBeforeGreenVerified: boolean;
  recordedAt: string;
}

export interface HardenLedger {
  schemaVersion: 1;
  repoRoot: string;
  targetRel: string;
  maxRounds: number;
  roundsExecuted: number;
  cleanStreak: number;
  lastSliceIndex: number;
  activeRoundId: string | null;
  pendingRippleFiles: string[];
  fixedRecords: FixedRecord[];
  historyBySurfaceId: Record<string, HistoricalSurfaceEntry>;
}

export interface ReeligibleItem {
  surfaceId: string;
  file: string;
  category: SurfaceCategory;
  previousVerdict: 'DEFERRED' | 'WONTFIX';
  reason: string;
  reopenReason: string;
}

export interface StoppingEvaluation {
  decision: StoppingDecision;
  roundsExecuted: number;
  maxRounds: number;
  cleanStreak: number;
  requiredCleanStreak: number;
  reason: string;
}
