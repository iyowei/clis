/**
 * 确定性内置黑盒 CLI 模糊探针器:
 * 在全套隔离家目录环境变量下用越界/非法参数攻打目标 CLI 入口, 自动检出裸栈倾倒、缺少 --help 或非法参数误返回 0。
 */
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';

import { sha256File, sha256Hex, withTempIsolatedHome } from './fs-guard.ts';
import type { AttackSurface } from './types.ts';

const RAW_STACK_RE =
  /(?:^\s*at\s+\S+\s+\((?:file:\/\/|\/|[A-Za-z]:\\)|\b(?:TypeError|ReferenceError|RangeError|SyntaxError):)/m;

interface FuzzCase {
  key: string;
  args: string[];
  expectNonZero: boolean;
  expectZeroHint?: boolean;
  label: string;
}

function buildFuzzCases(entrySource: string): FuzzCase[] {
  const cases: FuzzCase[] = [
    {
      key: 'help-long',
      args: ['--help'],
      expectNonZero: false,
      expectZeroHint: true,
      label: '顶层 --help 帮助输出',
    },
    {
      key: 'help-short',
      args: ['-h'],
      expectNonZero: false,
      expectZeroHint: true,
      label: '顶层 -h 帮助输出',
    },
    {
      key: 'unknown-cmd',
      args: ['__harden_unknown_cmd__'],
      expectNonZero: true,
      label: '未知子命令拦截',
    },
    {
      key: 'unknown-flag',
      args: ['--__harden_unknown_flag__'],
      expectNonZero: true,
      label: '未知旗标拦截',
    },
  ];
  if (entrySource.includes('--repo')) {
    cases.push({
      key: 'invalid-repo',
      args: ['status', '--repo', '/nonexistent-harden-probe-repo-xyz'],
      expectNonZero: true,
      label: '不存在 --repo 路径诊断',
    });
  }
  return cases;
}

/** 对目标 CLI 入口运行一组确定性黑盒模糊探针, 仅在发现异常时返回 AttackSurface */
export function runCliFuzzProbes(
  repoRoot: string,
  cliEntryRel: string,
  sliceIndex: number,
): AttackSurface[] {
  const absEntry = join(repoRoot, cliEntryRel);
  const entrySource = readFileSync(absEntry, 'utf8');
  const fileSha = sha256File(absEntry);
  const cases = buildFuzzCases(entrySource);
  const runner =
    cliEntryRel.endsWith('.mjs') || cliEntryRel.endsWith('.cjs')
      ? 'node'
      : 'bun';

  const findings: AttackSurface[] = [];
  withTempIsolatedHome('harden-cli-fuzz-', (_home, env) => {
    for (const fc of cases) {
      const res = spawnSync(runner, [absEntry, ...fc.args], {
        cwd: repoRoot,
        encoding: 'utf8',
        env,
        timeout: 20_000,
        stdio: ['ignore', 'pipe', 'pipe'],
      });
      const combined = `${res.stdout ?? ''}\n${res.stderr ?? ''}`;
      const hasRawStack = RAW_STACK_RE.test(combined);
      const timedOut = res.signal === 'SIGTERM' || res.status === null;
      const badZero = fc.expectNonZero && res.status === 0;
      const missingHelp = fc.expectZeroHint === true && res.status !== 0;

      if (!hasRawStack && !timedOut && !badZero && !missingHelp) continue;

      const reasons: string[] = [];
      if (timedOut)
        reasons.push(
          `执行超时或被终止 (${res.error?.message ?? res.signal ?? 'null'})`,
        );
      if (hasRawStack) reasons.push('stderr/stdout 倾倒了未捕获裸异常堆栈');
      if (badZero) reasons.push('非法参数/未知命令却返回退出码 0');
      if (missingHelp) reasons.push(`未提供标准帮助入口 (exit=${res.status})`);

      const severity = hasRawStack || timedOut || badZero ? 'high' : 'medium';
      const cmdPreview = `${runner} ${cliEntryRel} ${fc.args.join(' ')}`;
      findings.push({
        id: `surf-${sha256Hex(`CLI_FUZZ_ANOMALY::${cliEntryRel}::${fc.key}`, 10)}`,
        sliceIndex,
        category: 'CLI_FUZZ_ANOMALY',
        severity,
        file: cliEntryRel,
        line: 1,
        endLine: 1,
        summary: `黑盒 CLI 模糊探测 [${fc.label}] 异常: ${reasons.join('; ')}`,
        suggestedProbe: cmdPreview,
        fileSha256: fileSha,
      });
    }
  });
  return findings;
}
