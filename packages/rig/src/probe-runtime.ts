/**
 * `--runtime` 只读容器黑盒运行态实测模块 (只读启动 / NDJSON 日志 / SIGTERM=0)。
 */
import { execFile } from 'node:child_process';

import { resolveExecutableOnPath } from './fs-scan.ts';
import { makeRuntimeFinding, shouldRun } from './probe-runtime-shared.ts';
import { collectRuntimeBudgetFindings } from './probe-runtime-stats.ts';
import { pickText } from './rules.ts';
import type {
  ProbeFinding,
  RigDeps,
  RigLocale,
  RigRuntimeExecResult,
  RigRuntimeTestConfig,
} from './types.ts';

export {
  parseContainerStatsOutput,
  parseDockerSizeBytes,
} from './probe-runtime-stats.ts';

const ESC = String.fromCharCode(0x1b);
const ANSI_RE = new RegExp(`${ESC}\\[[0-9;]*m`);

function defaultExecFile(
  absBinPath: string,
  args: readonly string[],
  opts: { cwd?: string; timeoutMs?: number },
): Promise<RigRuntimeExecResult> {
  return new Promise((resolvePromise) => {
    execFile(
      absBinPath,
      [...args],
      {
        cwd: opts.cwd,
        timeout: opts.timeoutMs ?? 60_000,
        maxBuffer: 4 * 1024 * 1024,
      },
      (err, stdout, stderr) => {
        if (err) {
          const code = (err as { code?: unknown }).code;
          resolvePromise({
            status: typeof code === 'number' ? code : 1,
            stdout: String(stdout ?? ''),
            stderr: String(stderr ?? ''),
            error: err.message,
          });
          return;
        }
        resolvePromise({
          status: 0,
          stdout: String(stdout ?? ''),
          stderr: String(stderr ?? ''),
        });
      },
    );
  });
}

function resolveContainerEngine(
  preferred: RigRuntimeTestConfig['engine'],
  resolveBin: (name: string) => string | null,
): { name: 'podman' | 'docker'; binPath: string } | null {
  const order: Array<'podman' | 'docker'> =
    preferred === 'docker' ? ['docker', 'podman'] : ['podman', 'docker'];
  for (const name of order) {
    const abs = resolveBin(name);
    if (abs !== null) return { name, binPath: abs };
  }
  return null;
}

function evaluateNdjsonLogs(lines: readonly string[]): {
  validJsonLines: number;
  nonJsonLines: number;
  hasAnsi: boolean;
} {
  let validJsonLines = 0;
  let nonJsonLines = 0;
  let hasAnsi = false;
  for (const line of lines) {
    if (ANSI_RE.test(line)) hasAnsi = true;
    try {
      const parsed = JSON.parse(line) as unknown;
      if (typeof parsed === 'object' && parsed !== null) validJsonLines += 1;
      else nonJsonLines += 1;
    } catch {
      nonJsonLines += 1;
    }
  }
  return { validJsonLines, nonJsonLines, hasAnsi };
}

function collectPostStopFindings(params: {
  readonly exitCode: number;
  readonly combinedLogs: readonly string[];
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
  readonly findings: ProbeFinding[];
}): void {
  const { exitCode, combinedLogs, locale, allowedRules, findings } = params;
  if (shouldRun('12f:runtime-json-stdout', allowedRules)) {
    const stats = evaluateNdjsonLogs(combinedLogs);
    const okJson =
      stats.validJsonLines > 0 && stats.nonJsonLines === 0 && !stats.hasAnsi;
    findings.push(
      makeRuntimeFinding(
        '12f:runtime-json-stdout',
        okJson ? 'PASS' : 'WARN',
        locale,
        okJson
          ? pickText(
              locale,
              `校验通过：${stats.validJsonLines} 行无 ANSI 标准单行 JSON 日志`,
              `${stats.validJsonLines} valid ANSI-free JSON log line(s)`,
            )
          : pickText(
              locale,
              `检测到非 JSON 或含 ANSI 输出（合法=${stats.validJsonLines}，非法=${stats.nonJsonLines}）`,
              `Non-JSON or ANSI log lines (valid=${stats.validJsonLines}, invalid=${stats.nonJsonLines})`,
            ),
        'app-code',
      ),
    );
  }

  if (shouldRun('12f:runtime-sigterm-exit0', allowedRules)) {
    findings.push(
      makeRuntimeFinding(
        '12f:runtime-sigterm-exit0',
        exitCode === 0 ? 'PASS' : 'FAIL',
        locale,
        exitCode === 0
          ? pickText(
              locale,
              '收到 SIGTERM 后以退出码 0 优雅退出',
              'Container exited cleanly with code 0 on SIGTERM',
            )
          : pickText(
              locale,
              `期望 SIGTERM 退出码 0，实际退出码 ${String(exitCode)}`,
              `Expected exit code 0 on SIGTERM, got ${String(exitCode)}`,
            ),
        'app-code',
      ),
    );
  }
}

function pushMissingEngineFindings(input: {
  readonly runtimeCfg: RigRuntimeTestConfig;
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
  readonly findings: ProbeFinding[];
}): void {
  const { runtimeCfg, locale, allowedRules, findings } = input;
  const msg = pickText(
    locale,
    'PATH 中未检测到 podman 或 docker，无法执行 --runtime 容器实测',
    'Neither podman nor docker found on PATH; cannot run --runtime checks',
  );
  const allRuntimeIds: string[] = [
    '12f:runtime-readonly-boot',
    '12f:runtime-json-stdout',
    '12f:runtime-sigterm-exit0',
  ];
  if (runtimeCfg.memoryLimitMb !== undefined) {
    allRuntimeIds.push('12f:runtime-memory-budget');
  }
  if (runtimeCfg.memoryGrowthLimitMb !== undefined) {
    allRuntimeIds.push('12f:runtime-memory-growth');
  }
  if (runtimeCfg.cpuLimitPct !== undefined) {
    allRuntimeIds.push('12f:runtime-cpu-budget');
  }
  for (const id of allRuntimeIds) {
    if (shouldRun(id, allowedRules)) {
      findings.push(makeRuntimeFinding(id, 'SKIP', locale, msg, 'test-env'));
    }
  }
}

export async function runLiveRuntimeChecks(input: {
  readonly targetDir: string;
  readonly containerfilePath: string | null;
  readonly runtimeCfg: RigRuntimeTestConfig;
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
  readonly deps?: RigDeps;
}): Promise<{ findings: ProbeFinding[]; evidence: Record<string, unknown> }> {
  const {
    targetDir,
    containerfilePath,
    runtimeCfg,
    locale,
    allowedRules,
    deps,
  } = input;
  const resolveBin = deps?.resolveBin ?? resolveExecutableOnPath;
  const execFn = deps?.execFile ?? defaultExecFile;
  const findings: ProbeFinding[] = [];
  const evidence: Record<string, unknown> = { runtimeEnabled: true };

  const engine = resolveContainerEngine(runtimeCfg.engine, resolveBin);
  if (engine === null) {
    pushMissingEngineFindings({ runtimeCfg, locale, allowedRules, findings });
    return { findings, evidence };
  }

  evidence.engine = engine.name;
  let imageTag = runtimeCfg.image ?? '';
  let builtTempImage = false;
  if (!imageTag) {
    if (containerfilePath === null) return { findings, evidence };
    imageTag = `rig-runtime-verify:${Date.now()}`;
    const buildRes = await execFn(
      engine.binPath,
      ['build', '-f', containerfilePath, '-t', imageTag, targetDir],
      { cwd: targetDir, timeoutMs: 120_000 },
    );
    if (buildRes.status !== 0) {
      if (shouldRun('12f:runtime-readonly-boot', allowedRules)) {
        const snippet = buildRes.stderr.trim().slice(0, 200);
        findings.push(
          makeRuntimeFinding(
            '12f:runtime-readonly-boot',
            'FAIL',
            locale,
            pickText(
              locale,
              `容器镜像构建失败: ${snippet}`,
              `Container build failed: ${snippet}`,
            ),
            'container-file',
          ),
        );
      }
      return { findings, evidence };
    }
    builtTempImage = true;
  }

  const containerName = `rig-verify-${process.pid}-${Date.now()}`;
  const runArgs = [
    'run',
    '-d',
    '--name',
    containerName,
    '--init',
    '--read-only',
    '--tmpfs',
    '/tmp:rw,noexec,nosuid,size=16m',
    '--cap-drop',
    'ALL',
    '--security-opt',
    'no-new-privileges:true',
    '-e',
    'LOG_FORMAT=json',
    '-e',
    'LOG_TO_FILE=false',
  ];
  if (runtimeCfg.envFile) runArgs.push('--env-file', runtimeCfg.envFile);
  if (runtimeCfg.env) {
    for (const [k, v] of Object.entries(runtimeCfg.env)) {
      runArgs.push('-e', `${k}=${v}`);
    }
  }
  runArgs.push(imageTag);

  try {
    const startRes = await execFn(engine.binPath, runArgs, {
      cwd: targetDir,
      timeoutMs: 30_000,
    });
    if (startRes.status !== 0) {
      if (shouldRun('12f:runtime-readonly-boot', allowedRules)) {
        findings.push(
          makeRuntimeFinding(
            '12f:runtime-readonly-boot',
            'FAIL',
            locale,
            startRes.stderr.trim().slice(0, 200),
            'container-file',
          ),
        );
      }
      return { findings, evidence };
    }

    await new Promise((r) => setTimeout(r, runtimeCfg.startupWaitMs ?? 1200));

    const runningRes = await execFn(
      engine.binPath,
      ['inspect', '--format', '{{.State.Running}}', containerName],
      { timeoutMs: 15_000 },
    );
    const isRunning = runningRes.stdout.trim() === 'true';

    if (shouldRun('12f:runtime-readonly-boot', allowedRules)) {
      findings.push(
        makeRuntimeFinding(
          '12f:runtime-readonly-boot',
          isRunning ? 'PASS' : 'FAIL',
          locale,
          isRunning
            ? pickText(
                locale,
                `在 --read-only --cap-drop ALL 下正常启动运行（${engine.name}）`,
                `Running cleanly under --read-only --cap-drop ALL (${engine.name})`,
              )
            : pickText(
                locale,
                '只读容器启动后提前退出',
                'Container exited prematurely under --read-only',
              ),
          'container-file',
        ),
      );
    }

    if (isRunning) {
      await collectRuntimeBudgetFindings({
        execFn,
        engineBinPath: engine.binPath,
        containerName,
        runtimeCfg,
        locale,
        allowedRules,
        findings,
        evidence,
      });
    }

    const stopTimeout = String(runtimeCfg.stopTimeoutSec ?? 10);
    await execFn(engine.binPath, ['stop', '-t', stopTimeout, containerName], {
      timeoutMs: 30_000,
    });

    const exitRes = await execFn(
      engine.binPath,
      ['inspect', '--format', '{{.State.ExitCode}}', containerName],
      { timeoutMs: 15_000 },
    );
    const exitCode = Number(exitRes.stdout.trim());

    const logsRes = await execFn(engine.binPath, ['logs', containerName], {
      timeoutMs: 15_000,
    });
    const combinedLogs = `${logsRes.stdout}\n${logsRes.stderr}`
      .split(/\r?\n/)
      .map((l) => l.trim())
      .filter(Boolean);

    collectPostStopFindings({
      exitCode,
      combinedLogs,
      locale,
      allowedRules,
      findings,
    });

    evidence.exitCode = exitCode;
    evidence.logLineCount = combinedLogs.length;
  } finally {
    await execFn(engine.binPath, ['rm', '-f', containerName], {
      timeoutMs: 15_000,
    });
    if (builtTempImage) {
      await execFn(engine.binPath, ['rmi', '-f', imageTag], {
        timeoutMs: 15_000,
      });
    }
  }

  return { findings, evidence };
}
