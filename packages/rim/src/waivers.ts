/**
 * 统一规则豁免 (`waivers[]`) 匹配与五态聚合原语 (`waivers.ts`)。
 */
import type {
  ProbeFinding,
  ProbeId,
  ProbeStatus,
  WaiverRule,
} from './types.ts';

/** 查找匹配指定规则与探针的豁免声明 */
export function matchWaiver(
  waivers: readonly WaiverRule[] | undefined,
  ruleId: string,
  probe?: ProbeId,
): WaiverRule | undefined {
  if (waivers === undefined || waivers.length === 0) return undefined;
  const target = ruleId.trim().toLowerCase();
  return waivers.find(
    (w) =>
      w.ruleId.trim().toLowerCase() === target &&
      (w.probe === undefined || w.probe === probe),
  );
}

/** 将配置豁免应用于探针发现列表: 命中的 FAIL/WARN 转为 WAIVED 并附带豁免理由 */
export function applyWaiversToFindings(
  findings: readonly ProbeFinding[],
  waivers: readonly WaiverRule[] | undefined,
): ProbeFinding[] {
  if (waivers === undefined || waivers.length === 0) return [...findings];
  return findings.map((f) => {
    if (f.status !== 'FAIL' && f.status !== 'WARN') return f;
    const matched = matchWaiver(waivers, f.id, f.probe);
    if (matched === undefined) return f;
    return {
      ...f,
      status: 'WAIVED',
      waiverReason: matched.reason,
    };
  });
}

/** 根据发现列表确定性聚合单个探针的整体状态 (FAIL > WARN > WAIVED > PASS; 全 SKIP 时返回 SKIP) */
export function aggregateProbeStatus(
  findings: readonly ProbeFinding[],
  defaultStatus: ProbeStatus = 'PASS',
): ProbeStatus {
  if (findings.length === 0) return defaultStatus;
  let hasFail = false;
  let hasWarn = false;
  let hasWaived = false;
  let hasPass = false;
  let hasSkip = false;
  for (const f of findings) {
    if (f.status === 'FAIL') hasFail = true;
    else if (f.status === 'WARN') hasWarn = true;
    else if (f.status === 'WAIVED') hasWaived = true;
    else if (f.status === 'PASS') hasPass = true;
    else if (f.status === 'SKIP') hasSkip = true;
  }
  if (hasFail) return 'FAIL';
  if (hasWarn) return 'WARN';
  if (hasWaived && !hasPass) return 'WAIVED';
  if (hasPass || hasWaived) return 'PASS';
  return hasSkip ? 'SKIP' : defaultStatus;
}
