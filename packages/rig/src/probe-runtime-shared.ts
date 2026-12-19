/**
 * `rig --runtime` 共享小原语: 规则过滤与运行态 finding 构造。
 */
import { buildReproCommand, getRuleTitle } from './rules.ts';
import type { ProbeFinding, RigLocale } from './types.ts';

export function shouldRun(
  ruleId: string,
  allowedRules?: ReadonlySet<string>,
): boolean {
  return allowedRules === undefined || allowedRules.has(ruleId);
}

export function makeRuntimeFinding(
  id: string,
  status: 'PASS' | 'WARN' | 'FAIL' | 'SKIP',
  locale: RigLocale,
  detail: string,
  owner: 'container-file' | 'app-code' | 'test-env',
): ProbeFinding {
  return {
    id,
    probe: 'twelve-factor',
    status,
    title: getRuleTitle(id, locale),
    detail,
    owner,
    repro: buildReproCommand('twelve-factor', id),
  };
}
