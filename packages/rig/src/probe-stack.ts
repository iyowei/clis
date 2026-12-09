/**
 * `stack` 探针：按自动探测的技术栈指纹激活对应规则包 (bun-ts / node-ts / go / rust / python)。
 */
import { join } from 'node:path';

import { type ScannedSourceFile, safeReadText } from './fs-scan.ts';
import {
  buildReproCommand,
  computeProbeStatus,
  getRuleTitle,
  pickText,
} from './rules.ts';
import type {
  ProbeFinding,
  ProbeResult,
  RigLocale,
  RigStackId,
} from './types.ts';

function shouldRun(
  ruleId: string,
  allowedRules?: ReadonlySet<string>,
): boolean {
  return allowedRules === undefined || allowedRules.has(ruleId);
}

function findLineNumber(content: string, re: RegExp): number | undefined {
  const lines = content.split(/\r?\n/);
  for (let i = 0; i < lines.length; i += 1) {
    if (re.test(lines[i]!)) return i + 1;
  }
  return undefined;
}

function collectFloatingDeps(pkgText: string): string[] {
  try {
    const pkg = JSON.parse(pkgText) as {
      dependencies?: Record<string, string>;
      devDependencies?: Record<string, string>;
    };
    const out: string[] = [];
    const pairs = [
      ...Object.entries(pkg.dependencies ?? {}),
      ...Object.entries(pkg.devDependencies ?? {}),
    ];
    for (const [dep, ver] of pairs) {
      if (ver === '*' || ver.toLowerCase() === 'latest') {
        out.push(`${dep}@${ver}`);
      }
    }
    return out;
  } catch {
    return [];
  }
}

function runBunChecks(input: {
  readonly sourceFiles: readonly ScannedSourceFile[];
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
}): ProbeFinding[] {
  const { sourceFiles, locale, allowedRules } = input;
  const findings: ProbeFinding[] = [];
  const tsFiles = sourceFiles.filter((f) =>
    ['.ts', '.tsx', '.mts', '.js', '.mjs'].includes(f.ext),
  );

  if (shouldRun('stack:bun:serve-graceful-stop', allowedRules)) {
    const usesBunServe = tsFiles.some((f) => /Bun\.serve\s*\(/.test(f.content));
    if (usesBunServe) {
      const hardStop = tsFiles.find((f) =>
        /\.stop\(\s*true\s*\)/.test(f.content),
      );
      findings.push({
        id: 'stack:bun:serve-graceful-stop',
        probe: 'stack',
        stack: 'bun-ts',
        status: hardStop === undefined ? 'PASS' : 'WARN',
        title: getRuleTitle('stack:bun:serve-graceful-stop', locale),
        file: hardStop?.relPath,
        line:
          hardStop !== undefined
            ? findLineNumber(hardStop.content, /\.stop\(\s*true\s*\)/)
            : undefined,
        detail:
          hardStop === undefined
            ? pickText(
                locale,
                'Bun.serve 关闭路径未使用强断连接模式',
                'Bun.serve shutdown does not force-abort active sockets',
              )
            : pickText(
                locale,
                '发现 server.stop(true)，建议改为 server.stop(false) 以排空在途请求',
                'Found server.stop(true) — prefer server.stop(false) to drain in-flight HTTP requests',
              ),
        owner: 'app-code',
        repro: buildReproCommand('stack', 'stack:bun:serve-graceful-stop'),
      });
    }
  }

  if (shouldRun('stack:bun:redis-finite-reconnect', allowedRules)) {
    const redisFiles = tsFiles.filter((f) => /\bRedisClient\b/.test(f.content));
    if (redisFiles.length > 0) {
      const finite = redisFiles.find((f) =>
        /autoReconnect\s*:\s*true/.test(f.content),
      );
      findings.push({
        id: 'stack:bun:redis-finite-reconnect',
        probe: 'stack',
        stack: 'bun-ts',
        status: finite === undefined ? 'PASS' : 'FAIL',
        title: getRuleTitle('stack:bun:redis-finite-reconnect', locale),
        file: finite?.relPath,
        line:
          finite !== undefined
            ? findLineNumber(finite.content, /autoReconnect\s*:\s*true/)
            : undefined,
        detail:
          finite === undefined
            ? pickText(
                locale,
                'Bun.RedisClient 未依赖内建有限次 autoReconnect: true',
                'Bun.RedisClient avoids finite built-in autoReconnect: true',
              )
            : pickText(
                locale,
                '检出 Bun.RedisClient autoReconnect: true（达上限后将永久停止重连），应改用无限重连或冷却后重建实例',
                'Found autoReconnect: true on Bun.RedisClient (stops permanently after maxRetries)',
              ),
        owner: 'app-code',
        repro: buildReproCommand('stack', 'stack:bun:redis-finite-reconnect'),
      });
    }
  }

  return findings;
}

function runNodeChecks(input: {
  readonly targetDir: string;
  readonly sourceFiles: readonly ScannedSourceFile[];
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
}): ProbeFinding[] {
  const { targetDir, sourceFiles, locale, allowedRules } = input;
  const findings: ProbeFinding[] = [];
  const tsFiles = sourceFiles.filter((f) =>
    ['.ts', '.tsx', '.mts', '.js', '.mjs'].includes(f.ext),
  );

  if (shouldRun('stack:node:pinned-deps', allowedRules)) {
    const pkgText = safeReadText(join(targetDir, 'package.json'));
    if (pkgText !== null) {
      const floating = collectFloatingDeps(pkgText);
      findings.push({
        id: 'stack:node:pinned-deps',
        probe: 'stack',
        stack: 'node-ts',
        status: floating.length === 0 ? 'PASS' : 'FAIL',
        title: getRuleTitle('stack:node:pinned-deps', locale),
        file: 'package.json',
        detail:
          floating.length === 0
            ? pickText(
                locale,
                '依赖声明未包含 * 或 latest 通配版本',
                'No wildcard * or latest dependency ranges',
              )
            : pickText(
                locale,
                `存在漂移版本依赖: ${floating.join(', ')}`,
                `Floating dependency specifier(s): ${floating.join(', ')}`,
              ),
        owner: 'app-code',
        repro: buildReproCommand('stack', 'stack:node:pinned-deps'),
      });
    }
  }

  if (shouldRun('stack:node:mongoose-timeouts', allowedRules)) {
    const mongooseFiles = tsFiles.filter((f) =>
      /\b(?:mongoose\.createConnection|mongoose\.connect)\b/.test(f.content),
    );
    if (mongooseFiles.length > 0) {
      const combined = tsFiles
        .filter((f) => /mongoose/i.test(f.content))
        .map((f) => f.content)
        .join('\n');
      const missing: string[] = [];
      if (!/serverSelectionTimeoutMS/.test(combined)) {
        missing.push('serverSelectionTimeoutMS');
      }
      if (!/socketTimeoutMS/.test(combined)) missing.push('socketTimeoutMS');
      if (!/heartbeatFrequencyMS/.test(combined)) {
        missing.push('heartbeatFrequencyMS');
      }
      findings.push({
        id: 'stack:node:mongoose-timeouts',
        probe: 'stack',
        stack: 'node-ts',
        status: missing.length === 0 ? 'PASS' : 'WARN',
        title: getRuleTitle('stack:node:mongoose-timeouts', locale),
        file: mongooseFiles[0]?.relPath,
        detail:
          missing.length === 0
            ? pickText(
                locale,
                'Mongoose 连接已显式配置选主超时、Socket 超时与心跳频率',
                'Mongoose connection defines serverSelectionTimeoutMS, socketTimeoutMS, and heartbeatFrequencyMS',
              )
            : pickText(
                locale,
                `Mongoose 连接缺少推荐超时/心跳选项: ${missing.join(', ')}`,
                `Mongoose connection missing recommended tuning option(s): ${missing.join(', ')}`,
              ),
        owner: 'app-code',
        repro: buildReproCommand('stack', 'stack:node:mongoose-timeouts'),
      });
    }
  }

  if (shouldRun('stack:node:no-hotpath-console', allowedRules)) {
    const runtimeFiles = tsFiles.filter(
      (f) => f.relPath.startsWith('src/') && !f.relPath.includes('/cli'),
    );
    const consoleHit = runtimeFiles.find((f) =>
      /\bconsole\.log\s*\(/.test(f.content),
    );
    if (runtimeFiles.length > 0) {
      findings.push({
        id: 'stack:node:no-hotpath-console',
        probe: 'stack',
        stack: 'node-ts',
        status: consoleHit === undefined ? 'PASS' : 'WARN',
        title: getRuleTitle('stack:node:no-hotpath-console', locale),
        file: consoleHit?.relPath,
        line:
          consoleHit !== undefined
            ? findLineNumber(consoleHit.content, /\bconsole\.log\s*\(/)
            : undefined,
        detail:
          consoleHit === undefined
            ? pickText(
                locale,
                'src/ 运行时源码未发现裸 console.log',
                'No raw console.log in src/ runtime modules',
              )
            : pickText(
                locale,
                `${consoleHit.relPath} 存在裸 console.log，建议改用分级结构化日志器`,
                `Raw console.log detected in ${consoleHit.relPath}; use structured leveled logger`,
              ),
        owner: 'app-code',
        repro: buildReproCommand('stack', 'stack:node:no-hotpath-console'),
      });
    }
  }

  return findings;
}

function runGoChecks(input: {
  readonly sourceFiles: readonly ScannedSourceFile[];
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
}): ProbeFinding[] {
  const { sourceFiles, locale, allowedRules } = input;
  const goFiles = sourceFiles.filter((f) => f.ext === '.go');
  const findings: ProbeFinding[] = [];

  if (shouldRun('stack:go:http-server-timeouts', allowedRules)) {
    const bareListen = goFiles.find((f) =>
      /\bhttp\.ListenAndServe\s*\(/.test(f.content),
    );
    findings.push({
      id: 'stack:go:http-server-timeouts',
      probe: 'stack',
      stack: 'go',
      status: bareListen === undefined ? 'PASS' : 'FAIL',
      title: getRuleTitle('stack:go:http-server-timeouts', locale),
      file: bareListen?.relPath,
      line:
        bareListen !== undefined
          ? findLineNumber(bareListen.content, /\bhttp\.ListenAndServe\s*\(/)
          : undefined,
      detail:
        bareListen === undefined
          ? pickText(
              locale,
              '未发现无超时保护的裸 http.ListenAndServe',
              'No bare http.ListenAndServe detected',
            )
          : pickText(
              locale,
              '裸 http.ListenAndServe 缺少超时限制，请改用显式 &http.Server{...}',
              'Bare http.ListenAndServe lacks ReadHeaderTimeout/IdleTimeout; construct &http.Server{...}',
            ),
      owner: 'app-code',
      repro: buildReproCommand('stack', 'stack:go:http-server-timeouts'),
    });
  }

  if (shouldRun('stack:go:signal-context', allowedRules)) {
    const sigFile = goFiles.find((f) =>
      /\bsignal\.Notify(?:Context)?\b/.test(f.content),
    );
    findings.push({
      id: 'stack:go:signal-context',
      probe: 'stack',
      stack: 'go',
      status: sigFile !== undefined ? 'PASS' : 'WARN',
      title: getRuleTitle('stack:go:signal-context', locale),
      file: sigFile?.relPath,
      detail:
        sigFile !== undefined
          ? pickText(
              locale,
              `已在 ${sigFile.relPath} 检出信号优雅退出处理`,
              `Signal handling found in ${sigFile.relPath}`,
            )
          : pickText(
              locale,
              '未检出 signal.NotifyContext / signal.Notify',
              'No signal.NotifyContext / signal.Notify detected',
            ),
      owner: 'app-code',
      repro: buildReproCommand('stack', 'stack:go:signal-context'),
    });
  }

  return findings;
}

function runRustAndPythonChecks(input: {
  readonly targetDir: string;
  readonly stacks: ReadonlySet<RigStackId>;
  readonly containerfilePath: string | null;
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
}): ProbeFinding[] {
  const { targetDir, stacks, containerfilePath, locale, allowedRules } = input;
  const findings: ProbeFinding[] = [];

  if (
    stacks.has('rust') &&
    shouldRun('stack:rust:release-profile', allowedRules)
  ) {
    const cargoText = safeReadText(join(targetDir, 'Cargo.toml')) ?? '';
    const hasRelease =
      /\[profile\.release\]/.test(cargoText) &&
      /(?:strip\s*=|lto\s*=)/.test(cargoText);
    findings.push({
      id: 'stack:rust:release-profile',
      probe: 'stack',
      stack: 'rust',
      status: hasRelease ? 'PASS' : 'WARN',
      title: getRuleTitle('stack:rust:release-profile', locale),
      file: 'Cargo.toml',
      detail: hasRelease
        ? pickText(
            locale,
            '[profile.release] 已配置 strip/lto 优化',
            '[profile.release] configures strip/lto optimization',
          )
        : pickText(
            locale,
            '建议在 Cargo.toml 的 [profile.release] 中配置 strip 或 lto',
            'Consider configuring strip/lto under [profile.release] in Cargo.toml',
          ),
      owner: 'app-code',
      repro: buildReproCommand('stack', 'stack:rust:release-profile'),
    });
  }

  if (
    stacks.has('python') &&
    containerfilePath !== null &&
    shouldRun('stack:python:unbuffered-io', allowedRules)
  ) {
    const containerText = safeReadText(containerfilePath) ?? '';
    const hasUnbuffered = /PYTHONUNBUFFERED\s*=\s*1/.test(containerText);
    findings.push({
      id: 'stack:python:unbuffered-io',
      probe: 'stack',
      stack: 'python',
      status: hasUnbuffered ? 'PASS' : 'WARN',
      title: getRuleTitle('stack:python:unbuffered-io', locale),
      detail: hasUnbuffered
        ? 'PYTHONUNBUFFERED=1 configured'
        : pickText(
            locale,
            '建议在 Containerfile 设置 ENV PYTHONUNBUFFERED=1 防止缓冲丢日志',
            'Set ENV PYTHONUNBUFFERED=1 in Containerfile for immediate log flushing',
          ),
      owner: 'container-file',
      repro: buildReproCommand('stack', 'stack:python:unbuffered-io'),
    });
  }

  return findings;
}

export function runStackProbe(input: {
  readonly targetDir: string;
  readonly detectedStacks: readonly RigStackId[];
  readonly sourceFiles: readonly ScannedSourceFile[];
  readonly containerfilePath: string | null;
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
  readonly now: () => number;
}): ProbeResult {
  const startedAt = input.now();
  const {
    targetDir,
    detectedStacks,
    sourceFiles,
    containerfilePath,
    locale,
    allowedRules,
  } = input;
  const stackSet = new Set<RigStackId>(detectedStacks);

  if (stackSet.size === 0) {
    return {
      id: 'stack',
      status: 'SKIP',
      durationMs: Math.max(0, input.now() - startedAt),
      metrics: { stacks: 0, checks: 0 },
      findings: [],
      evidence: { stacks: [] },
      reason: pickText(
        locale,
        '未识别到内置技术栈指纹',
        'No recognized runtime stack fingerprint detected',
      ),
    };
  }

  const findings: ProbeFinding[] = [];
  if (stackSet.has('bun-ts')) {
    findings.push(...runBunChecks({ sourceFiles, locale, allowedRules }));
  }
  if (stackSet.has('node-ts')) {
    findings.push(
      ...runNodeChecks({ targetDir, sourceFiles, locale, allowedRules }),
    );
  }
  if (stackSet.has('go')) {
    findings.push(...runGoChecks({ sourceFiles, locale, allowedRules }));
  }
  if (stackSet.has('rust') || stackSet.has('python')) {
    findings.push(
      ...runRustAndPythonChecks({
        targetDir,
        stacks: stackSet,
        containerfilePath,
        locale,
        allowedRules,
      }),
    );
  }

  return {
    id: 'stack',
    status: computeProbeStatus(findings),
    durationMs: Math.max(0, input.now() - startedAt),
    metrics: {
      stacks: detectedStacks.length,
      checks: findings.length,
    },
    findings,
    evidence: {
      stacks: [...detectedStacks],
    },
  };
}
