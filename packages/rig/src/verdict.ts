/**
 * External Verifier JSON Protocol v1 统一防假绿裁定与豁免引擎。
 */
import { computeProbeStatus } from './rules.ts';
import type {
  ProbeFinding,
  ProbeResult,
  RigCheckStatus,
  RigVerdict,
  VerdictCheck,
  WaiverRule,
} from './types.ts';

function toCheckStatus(status: ProbeFinding['status']): RigCheckStatus {
  if (status === 'PASS') return 'pass';
  if (status === 'WARN') return 'warn';
  if (status === 'FAIL') return 'fail';
  if (status === 'WAIVED') return 'waived';
  return 'skip';
}

export function applyWaiversToProbes(
  probes: readonly ProbeResult[],
  waivers: readonly WaiverRule[],
): ProbeResult[] {
  if (waivers.length === 0) return [...probes];
  return probes.map((probe) => {
    const nextFindings = probe.findings.map((finding) => {
      if (finding.status !== 'FAIL' && finding.status !== 'WARN') {
        return finding;
      }
      const match = waivers.find(
        (w) =>
          w.ruleId === finding.id &&
          (w.probe === undefined || w.probe === finding.probe),
      );
      if (!match) return finding;
      return {
        ...finding,
        status: 'WAIVED' as const,
        waiverReason: match.reason,
      };
    });
    return {
      ...probe,
      findings: nextFindings,
      status:
        nextFindings.length > 0
          ? computeProbeStatus(nextFindings)
          : probe.status,
    };
  });
}

/**
 * 构建反假绿裁定：
 * - strict 模式下任一 fail、未豁免的 skip 或 executedCount === 0 必判 passed=false；
 * - 非 strict 模式下仅 fail 或 executedCount === 0 判 passed=false。
 */
export function buildRigVerdict(
  probes: readonly ProbeResult[],
  strict: boolean,
): RigVerdict {
  const checks: VerdictCheck[] = [];
  const failures: VerdictCheck[] = [];
  const warnings: VerdictCheck[] = [];
  const waived: VerdictCheck[] = [];
  const skipped: VerdictCheck[] = [];
  const disabled: VerdictCheck[] = [];

  for (const probe of probes) {
    if (probe.findings.length === 0 && probe.status === 'SKIP') {
      const skipEntry: VerdictCheck = {
        id: `${probe.id}:probe`,
        probe: probe.id,
        status: 'skip',
        title: probe.reason ?? `${probe.id} skipped`,
        owner: 'test-env',
        repro: `rig --only ${probe.id} --strict`,
      };
      checks.push(skipEntry);
      skipped.push(skipEntry);
      continue;
    }

    for (const f of probe.findings) {
      const check: VerdictCheck = {
        id: f.id,
        probe: f.probe,
        status: toCheckStatus(f.status),
        title: f.title,
        ...(f.detail !== undefined ? { detail: f.detail } : {}),
        ...(f.file !== undefined ? { file: f.file } : {}),
        ...(f.line !== undefined ? { line: f.line } : {}),
        ...(f.waiverReason !== undefined
          ? { waiverReason: f.waiverReason }
          : {}),
        owner: f.owner,
        repro: f.repro,
      };
      checks.push(check);
      if (check.status === 'fail') failures.push(check);
      else if (check.status === 'warn') warnings.push(check);
      else if (check.status === 'waived') waived.push(check);
      else if (check.status === 'skip') skipped.push(check);
      else if (check.status === 'disabled') disabled.push(check);
    }
  }

  const executedCount = checks.filter(
    (c) => c.status !== 'skip' && c.status !== 'disabled',
  ).length;

  const passed =
    executedCount > 0 &&
    failures.length === 0 &&
    (!strict || skipped.length === 0);

  return {
    passed,
    strict,
    checks,
    failures,
    warnings,
    waived,
    skipped,
    disabled,
    executedCount,
  };
}
