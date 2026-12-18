/**
 * `dead` 维度探针: 第三方优先编排 (knip / oxlint / cargo-machete / cargo clippy / periphery)
 * + 废弃 API 捕获 (deprecated) + 极薄 Cargo 冗余 feature / default-features 静态体检。
 */
import { existsSync } from 'node:fs';
import { join, resolve } from 'node:path';

import { scanRustUnusedFeaturesAndDefaults } from './probe-dead-rust.ts';
import { msg } from './types.ts';
import type {
  TautDimensionResult,
  TautExecFn,
  TautFinding,
  TautLocale,
  TautStackId,
  TautToolInfo,
} from './types.ts';

export { scanRustUnusedFeaturesAndDefaults } from './probe-dead-rust.ts';

export function parseCargoClippyJson(
  stdout: string,
  locale: TautLocale,
): TautFinding[] {
  const findings: TautFinding[] = [];
  for (const rawLine of stdout.split(/\r?\n/)) {
    const trimmed = rawLine.trim();
    if (!trimmed.startsWith('{')) continue;
    let parsed: {
      reason?: string;
      message?: {
        level?: string;
        message?: string;
        code?: { code?: string };
        spans?: Array<{
          file_name?: string;
          line_start?: number;
          is_primary?: boolean;
        }>;
      };
    };
    try {
      parsed = JSON.parse(trimmed) as typeof parsed;
    } catch {
      continue;
    }
    if (parsed.reason !== 'compiler-message' || !parsed.message) continue;
    const lintCode = parsed.message.code?.code ?? '';
    if (
      lintCode !== 'dead_code' &&
      lintCode !== 'unused_imports' &&
      lintCode !== 'unused_variables' &&
      lintCode !== 'unused_crate_dependencies' &&
      lintCode !== 'deprecated'
    ) {
      continue;
    }
    const primary =
      parsed.message.spans?.find((s) => s.is_primary) ??
      parsed.message.spans?.[0];
    const file = primary?.file_name?.split('\\').join('/');
    const line = primary?.line_start;
    const rawMsg = parsed.message.message ?? lintCode;
    const isDeprecated = lintCode === 'deprecated';
    findings.push({
      id: `dead:clippy:${lintCode}:${file ?? 'crate'}:${String(line ?? 0)}`,
      dimension: 'dead',
      severity: parsed.message.level === 'error' ? 'error' : 'warn',
      rule: `dead/rust-${lintCode}`,
      file,
      line,
      tool: 'cargo-clippy',
      message: isDeprecated
        ? msg(
            locale,
            `调用了已废弃的 Rust API (deprecated): ${rawMsg}`,
            `Deprecated Rust API usage (deprecated): ${rawMsg}`,
          )
        : msg(
            locale,
            `Rust 死代码/未使用项 (${lintCode}): ${rawMsg}`,
            `Rust dead code / unused item (${lintCode}): ${rawMsg}`,
          ),
    });
  }
  return findings;
}

function parseCargoMacheteOutput(
  stdout: string,
  stderr: string,
  locale: TautLocale,
): TautFinding[] {
  const findings: TautFinding[] = [];
  const text = `${stdout}\n${stderr}`;
  for (const rawLine of text.split(/\r?\n/)) {
    const m = /^\s*--\s+([A-Za-z0-9_-]+)\s*$/.exec(rawLine);
    if (!m?.[1]) continue;
    const dep = m[1];
    findings.push({
      id: `dead:machete:${dep}`,
      dimension: 'dead',
      severity: 'error',
      rule: 'dead/rust-unused-crate',
      file: 'Cargo.toml',
      tool: 'cargo-machete',
      message: msg(
        locale,
        `检测到未使用的 Cargo 依赖包: ${dep}`,
        `Unused Cargo dependency detected: ${dep}`,
      ),
      hint: msg(
        locale,
        `从 Cargo.toml 移除 "${dep}" 或核实是否仅用于特定 target cfg`,
        `Remove "${dep}" from Cargo.toml or scope it under a target cfg`,
      ),
    });
  }
  return findings;
}

function parseKnipJson(stdout: string, locale: TautLocale): TautFinding[] {
  const findings: TautFinding[] = [];
  let data: {
    files?: string[];
    issues?: Array<{
      file?: string;
      dependencies?: Array<{ name?: string }>;
      devDependencies?: Array<{ name?: string }>;
      exports?: Array<{ name?: string; line?: number }>;
      types?: Array<{ name?: string; line?: number }>;
    }>;
  };
  try {
    data = JSON.parse(stdout) as typeof data;
  } catch {
    return findings;
  }
  for (const f of data.files ?? []) {
    const file = f.split('\\').join('/');
    findings.push({
      id: `dead:knip:file:${file}`,
      dimension: 'dead',
      severity: 'error',
      rule: 'dead/ts-unused-file',
      file,
      tool: 'knip',
      message: msg(
        locale,
        `未被引用的死文件: ${file}`,
        `Unused dead file: ${file}`,
      ),
    });
  }
  for (const issue of data.issues ?? []) {
    const file = issue.file?.split('\\').join('/');
    for (const dep of [
      ...(issue.dependencies ?? []),
      ...(issue.devDependencies ?? []),
    ]) {
      if (!dep.name) continue;
      findings.push({
        id: `dead:knip:dep:${file ?? 'package.json'}:${dep.name}`,
        dimension: 'dead',
        severity: 'error',
        rule: 'dead/ts-unused-dep',
        file: file ?? 'package.json',
        tool: 'knip',
        message: msg(
          locale,
          `未使用的依赖包: ${dep.name}`,
          `Unused dependency: ${dep.name}`,
        ),
      });
    }
    for (const exp of [...(issue.exports ?? []), ...(issue.types ?? [])]) {
      if (!exp.name) continue;
      findings.push({
        id: `dead:knip:export:${file ?? ''}:${exp.name}:${String(exp.line ?? 0)}`,
        dimension: 'dead',
        severity: 'warn',
        rule: 'dead/ts-unused-export',
        file,
        line: exp.line,
        tool: 'knip',
        message: msg(
          locale,
          `未被引用的导出符号: ${exp.name}`,
          `Unused exported symbol: ${exp.name}`,
        ),
      });
    }
  }
  return findings;
}

export function parseOxlintJson(
  stdout: string,
  locale: TautLocale,
): TautFinding[] {
  const findings: TautFinding[] = [];
  let data: {
    diagnostics?: Array<{
      code?: string;
      message?: string;
      severity?: string;
      filename?: string;
      labels?: Array<{ span?: { line?: number } }>;
    }>;
  };
  try {
    data = JSON.parse(stdout) as typeof data;
  } catch {
    return findings;
  }
  for (const diag of data.diagnostics ?? []) {
    const code = diag.code ?? '';
    if (!/(unused|dead|unreachable|deprecated)/i.test(code)) continue;
    const file = diag.filename?.split('\\').join('/');
    const line = diag.labels?.[0]?.span?.line;
    const isDeprecated = /deprecated/i.test(code);
    findings.push({
      id: `dead:oxlint:${code}:${file ?? ''}:${String(line ?? 0)}`,
      dimension: 'dead',
      severity: diag.severity === 'error' ? 'error' : 'warn',
      rule: isDeprecated ? 'dead/ts-deprecated' : `dead/ts-${code}`,
      file,
      line,
      tool: 'oxlint',
      message: isDeprecated
        ? msg(
            locale,
            `调用了已废弃的 TS/JS API (${code}): ${diag.message ?? ''}`,
            `Deprecated TS/JS API usage (${code}): ${diag.message ?? ''}`,
          )
        : msg(
            locale,
            `TS/JS 死代码或未使用项 (${code}): ${diag.message ?? ''}`,
            `TS/JS dead code or unused item (${code}): ${diag.message ?? ''}`,
          ),
    });
  }
  return findings;
}

function parsePeripheryJson(stdout: string, locale: TautLocale): TautFinding[] {
  if (!stdout.trim().startsWith('[')) return [];
  let items: Array<{ name?: string; location?: string }>;
  try {
    items = JSON.parse(stdout) as Array<{ name?: string; location?: string }>;
  } catch {
    return [];
  }
  return items.map((item) => ({
    id: `dead:periphery:${item.name ?? 'symbol'}:${item.location ?? ''}`,
    dimension: 'dead',
    severity: 'warn',
    rule: 'dead/swift-unused',
    file: item.location?.split(':')[0],
    tool: 'periphery',
    message: msg(
      locale,
      `未使用的 Swift 符号: ${item.name ?? 'unknown'}`,
      `Unused Swift symbol: ${item.name ?? 'unknown'}`,
    ),
  }));
}

export function runDeadProbe(params: {
  readonly targetDir: string;
  readonly detectedStacks: readonly TautStackId[];
  readonly tools: readonly TautToolInfo[];
  readonly locale: TautLocale;
  readonly exec: TautExecFn;
}): TautDimensionResult {
  const start = Date.now();
  const { detectedStacks, tools, locale, exec } = params;
  const targetDir = resolve(params.targetDir);
  const deadTools = tools.filter((tool) => tool.dimension === 'dead');
  const byId = new Map(deadTools.map((tool) => [tool.id, tool]));
  const toolsUsed: string[] = [];
  const missingTools: TautToolInfo[] = [];
  const findings: TautFinding[] = [];
  const stackSet = new Set(detectedStacks);

  if (stackSet.has('rust')) {
    const featureFindings = scanRustUnusedFeaturesAndDefaults(
      targetDir,
      locale,
    );
    toolsUsed.push('taut-static-features');
    findings.push(...featureFindings);

    const machete = byId.get('cargo-machete');
    if (machete?.status === 'available' && machete.command) {
      toolsUsed.push('cargo-machete');
      const res = exec(machete.command, ['--with-metadata', '--', targetDir], {
        cwd: targetDir,
        timeoutMs: 60_000,
      });
      if (res.status !== 0) {
        findings.push(
          ...parseCargoMacheteOutput(res.stdout, res.stderr, locale),
        );
      }
    } else if (machete?.status === 'missing') {
      missingTools.push(machete);
    }

    const clippy = byId.get('cargo-clippy');
    if (clippy?.status === 'available' && clippy.command) {
      toolsUsed.push('cargo-clippy');
      const manifestPath = join(targetDir, 'Cargo.toml');
      const res = exec(
        clippy.command,
        [
          'clippy',
          '--manifest-path',
          manifestPath,
          '--all-targets',
          '--message-format=json',
          '--',
          '-W',
          'dead_code',
          '-W',
          'unused_imports',
          '-W',
          'deprecated',
        ],
        { cwd: targetDir, timeoutMs: 120_000 },
      );
      findings.push(...parseCargoClippyJson(res.stdout, locale));
    } else if (clippy?.status === 'missing') {
      missingTools.push(clippy);
    }
  }

  if (stackSet.has('ts-bun') || stackSet.has('ts-node')) {
    const knip = byId.get('knip');
    if (knip?.status === 'available' && knip.command) {
      toolsUsed.push('knip');
      const res = exec(knip.command, ['--reporter', 'json'], {
        cwd: targetDir,
        timeoutMs: 60_000,
      });
      if (res.stdout.trim().length > 0) {
        findings.push(...parseKnipJson(res.stdout, locale));
      }
    } else if (knip?.status === 'missing') {
      missingTools.push(knip);
    }

    const oxlint = byId.get('oxlint');
    if (oxlint?.status === 'available' && oxlint.command) {
      toolsUsed.push('oxlint');
      const res = exec(oxlint.command, ['--format', 'json', '--', targetDir], {
        cwd: targetDir,
        timeoutMs: 60_000,
      });
      if (res.stdout.trim().length > 0) {
        findings.push(...parseOxlintJson(res.stdout, locale));
      }
    } else if (oxlint?.status === 'missing') {
      missingTools.push(oxlint);
    }
  }

  if (stackSet.has('swift')) {
    const periphery = byId.get('periphery');
    if (
      periphery?.status === 'available' &&
      periphery.command &&
      existsSync(join(targetDir, 'Package.swift'))
    ) {
      toolsUsed.push('periphery');
      const res = exec(periphery.command, ['scan', '--format', 'json'], {
        cwd: targetDir,
        timeoutMs: 90_000,
      });
      if (res.status !== 0) {
        findings.push(...parsePeripheryJson(res.stdout, locale));
      }
    } else if (periphery?.status === 'missing') {
      missingTools.push(periphery);
    }
  }

  const hasError = findings.some((f) => f.severity === 'error');
  const onlyStaticRustWithMissing =
    toolsUsed.length === 1 &&
    toolsUsed[0] === 'taut-static-features' &&
    missingTools.length > 0;

  let status: 'pass' | 'fail' | 'skipped' = 'pass';
  if (toolsUsed.length === 0 || onlyStaticRustWithMissing) {
    status = 'skipped';
  } else if (hasError) {
    status = 'fail';
  }

  return {
    dimension: 'dead',
    status,
    durationMs: Date.now() - start,
    toolsUsed,
    missingTools,
    findings,
  };
}
