/**
 * 第三方工具目录、跨平台探测与 `taut doctor` 实现。
 */
import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';

import { detectStacks } from './detect.ts';
import type {
  TautDimension,
  TautDoctorReport,
  TautExecFn,
  TautExecResult,
  TautOptions,
  TautStackId,
  TautToolInfo,
} from './types.ts';

export interface ToolSpec {
  readonly id: string;
  readonly dimension: TautDimension;
  readonly stacks: readonly TautStackId[];
  readonly binary: string;
  readonly probeArgs: readonly string[];
  readonly installHint: string;
  readonly darwinOnly?: boolean;
  readonly nodeBinCandidate?: boolean;
}

export const TOOL_SPECS: readonly ToolSpec[] = [
  {
    id: 'knip',
    dimension: 'dead',
    stacks: ['ts-bun', 'ts-node'],
    binary: 'knip',
    probeArgs: ['--version'],
    installHint: 'bun add -d knip',
    nodeBinCandidate: true,
  },
  {
    id: 'oxlint',
    dimension: 'dead',
    stacks: ['ts-bun', 'ts-node'],
    binary: 'oxlint',
    probeArgs: ['--version'],
    installHint: 'bun add -d oxlint',
    nodeBinCandidate: true,
  },
  {
    id: 'cargo-machete',
    dimension: 'dead',
    stacks: ['rust'],
    binary: 'cargo-machete',
    probeArgs: ['--version'],
    installHint: 'cargo install cargo-machete',
  },
  {
    id: 'cargo-clippy',
    dimension: 'dead',
    stacks: ['rust'],
    binary: 'cargo',
    probeArgs: ['clippy', '--version'],
    installHint: 'rustup component add clippy',
  },
  {
    id: 'cargo-bloat',
    dimension: 'artifact',
    stacks: ['rust'],
    binary: 'cargo-bloat',
    probeArgs: ['--version'],
    installHint: 'cargo install cargo-bloat',
  },
  {
    id: 'periphery',
    dimension: 'dead',
    stacks: ['swift'],
    binary: 'periphery',
    probeArgs: ['version'],
    installHint: 'brew install peripheryapp/periphery/periphery',
  },
  {
    id: 'lipo',
    dimension: 'artifact',
    stacks: ['macos-native'],
    binary: 'lipo',
    probeArgs: ['-help'],
    installHint: 'xcode-select --install',
    darwinOnly: true,
  },
  {
    id: 'otool',
    dimension: 'artifact',
    stacks: ['macos-native'],
    binary: 'otool',
    probeArgs: ['--version'],
    installHint: 'xcode-select --install',
    darwinOnly: true,
  },
  {
    id: 'footprint',
    dimension: 'artifact',
    stacks: ['macos-native'],
    binary: 'footprint',
    probeArgs: ['--help'],
    installHint: 'macOS built-in (/usr/bin/footprint)',
    darwinOnly: true,
  },
] as const;

export const defaultExec: TautExecFn = (
  command,
  args,
  options = {},
): TautExecResult => {
  const res = spawnSync(command, args, {
    cwd: options.cwd,
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    timeout: options.timeoutMs ?? 60_000,
    maxBuffer: 32 * 1024 * 1024,
  });
  const err = res.error as NodeJS.ErrnoException | undefined;
  return {
    status: res.status,
    stdout: typeof res.stdout === 'string' ? res.stdout : '',
    stderr: typeof res.stderr === 'string' ? res.stderr : '',
    errorCode: err?.code,
  };
};

/** 优先在目标目录及祖先目录的 `node_modules/.bin` 查找本地 JS 工具 */
export function resolveCommandForSpec(
  spec: ToolSpec,
  targetDir: string,
  platform: NodeJS.Platform,
): string {
  if (!spec.nodeBinCandidate) return spec.binary;
  const ext = platform === 'win32' ? '.cmd' : '';
  let current = resolve(targetDir);
  for (let i = 0; i < 6; i += 1) {
    const candidate = join(
      current,
      'node_modules',
      '.bin',
      `${spec.binary}${ext}`,
    );
    if (existsSync(candidate)) {
      return candidate;
    }
    const parent = dirname(current);
    if (parent === current) break;
    current = parent;
  }
  return spec.binary;
}

function extractVersionLine(
  stdout: string,
  stderr: string,
): string | undefined {
  const combined = `${stdout}\n${stderr}`.trim();
  if (combined.length === 0) return undefined;
  const firstLine = combined.split(/\r?\n/)[0]?.trim();
  return firstLine && firstLine.length > 0 ? firstLine.slice(0, 80) : undefined;
}

export function probeTools(
  targetDir: string,
  detectedStacks: readonly TautStackId[],
  platform: NodeJS.Platform,
  exec: TautExecFn,
  selectedDims?: readonly TautDimension[],
): TautToolInfo[] {
  const stackSet = new Set(detectedStacks);
  const dimSet = selectedDims ? new Set(selectedDims) : null;
  const results: TautToolInfo[] = [];

  for (const spec of TOOL_SPECS) {
    if (dimSet && !dimSet.has(spec.dimension)) continue;
    const applicable =
      (!spec.darwinOnly || platform === 'darwin') &&
      spec.stacks.some((s) => stackSet.has(s));

    if (!applicable) {
      results.push({
        id: spec.id,
        dimension: spec.dimension,
        stacks: spec.stacks,
        status: 'not-applicable',
        installHint: spec.installHint,
      });
      continue;
    }

    const command = resolveCommandForSpec(spec, targetDir, platform);
    const res = exec(command, spec.probeArgs, {
      cwd: targetDir,
      timeoutMs: 15_000,
    });
    // `lipo -help` / `footprint --help` 在部分系统可能返回非 0 但有输出且非 ENOENT
    const missing =
      res.errorCode === 'ENOENT' ||
      res.errorCode === 'EACCES' ||
      (res.status !== 0 &&
        res.stdout.trim().length === 0 &&
        !/(usage|lipo|footprint|otool)/i.test(res.stderr));

    if (missing) {
      results.push({
        id: spec.id,
        dimension: spec.dimension,
        stacks: spec.stacks,
        status: 'missing',
        command,
        installHint: spec.installHint,
      });
      continue;
    }

    results.push({
      id: spec.id,
      dimension: spec.dimension,
      stacks: spec.stacks,
      status: 'available',
      command,
      version: extractVersionLine(res.stdout, res.stderr),
      installHint: spec.installHint,
    });
  }

  return results;
}

export function diagnoseTaut(options: TautOptions = {}): TautDoctorReport {
  const targetDir = resolve(options.targetDir ?? process.cwd());
  const platform = options.platform ?? process.platform;
  const exec = options.exec ?? defaultExec;
  const detectedStacks = detectStacks(targetDir, platform);
  const tools = probeTools(targetDir, detectedStacks, platform, exec);
  const missingCount = tools.filter((tool) => tool.status === 'missing').length;
  return {
    ok: true,
    targetDir,
    platform,
    detectedStacks,
    tools,
    missingCount,
  };
}
