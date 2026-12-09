/**
 * `twelve-factor` 探针：跨技术栈 12-Factor 静态校验 + 可选 `--runtime` 只读容器实测。
 */
import { existsSync } from 'node:fs';
import { join } from 'node:path';

import {
  type ScannedSourceFile,
  safeReadText,
  toPosixRelPath,
} from './fs-scan.ts';
import { runLiveRuntimeChecks } from './probe-runtime.ts';
import {
  buildReproCommand,
  computeProbeStatus,
  getRuleTitle,
  pickText,
} from './rules.ts';
import type {
  ProbeFinding,
  ProbeResult,
  RigDeps,
  RigLocale,
  RigRuntimeTestConfig,
} from './types.ts';

const LOCKFILE_CANDIDATES = [
  'bun.lock',
  'bun.lockb',
  'package-lock.json',
  'pnpm-lock.yaml',
  'yarn.lock',
  'go.sum',
  'Cargo.lock',
  'uv.lock',
  'poetry.lock',
  'Pipfile.lock',
  'Gemfile.lock',
  'composer.lock',
] as const;

const SIGTERM_PATTERNS = [
  /['"`]SIGTERM['"`]/,
  /syscall\.SIGTERM/,
  /signal\.Notify(?:Context)?/,
  /tokio::signal/,
  /signal\.signal\(\s*signal\.SIGTERM/,
  /addShutdownHook/,
] as const;

function detectManagedSigtermRuntime(targetDir: string): string | null {
  const managedConfigs: ReadonlyArray<{
    readonly file: string;
    readonly label: string;
  }> = [
    { file: 'next.config.ts', label: 'Next.js' },
    { file: 'next.config.mjs', label: 'Next.js' },
    { file: 'next.config.js', label: 'Next.js' },
    { file: 'next.config.cjs', label: 'Next.js' },
    { file: 'nuxt.config.ts', label: 'Nuxt/Nitro' },
    { file: 'nuxt.config.mjs', label: 'Nuxt/Nitro' },
    { file: 'nuxt.config.js', label: 'Nuxt/Nitro' },
  ];
  for (const cfg of managedConfigs) {
    if (existsSync(join(targetDir, cfg.file))) return cfg.label;
  }
  return null;
}

function shouldRun(
  ruleId: string,
  allowedRules?: ReadonlySet<string>,
): boolean {
  return allowedRules === undefined || allowedRules.has(ruleId);
}

export async function runTwelveFactorProbe(input: {
  readonly targetDir: string;
  readonly sourceFiles: readonly ScannedSourceFile[];
  readonly containerfilePath: string | null;
  readonly runtimeCfg?: RigRuntimeTestConfig;
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
  readonly deps?: RigDeps;
  readonly now: () => number;
}): Promise<ProbeResult> {
  const startedAt = input.now();
  const {
    targetDir,
    sourceFiles,
    containerfilePath,
    runtimeCfg,
    locale,
    allowedRules,
    deps,
  } = input;
  const findings: ProbeFinding[] = [];
  const evidence: Record<string, unknown> = {};

  if (shouldRun('12f:lockfile-present', allowedRules)) {
    const foundLockfiles = LOCKFILE_CANDIDATES.filter((name) =>
      existsSync(join(targetDir, name)),
    );
    evidence.lockfiles = foundLockfiles;
    findings.push({
      id: '12f:lockfile-present',
      probe: 'twelve-factor',
      status: foundLockfiles.length > 0 ? 'PASS' : 'FAIL',
      title: getRuleTitle('12f:lockfile-present', locale),
      detail:
        foundLockfiles.length > 0
          ? foundLockfiles.join(', ')
          : pickText(
              locale,
              '仓库根目录未检测到确定性依赖锁文件',
              'No dependency lockfile found in repository root',
            ),
      owner: 'app-code',
      repro: buildReproCommand('twelve-factor', '12f:lockfile-present'),
    });
  }

  if (shouldRun('12f:gitignore-env-secrets', allowedRules)) {
    const gitignorePath = join(targetDir, '.gitignore');
    const gitignoreText = safeReadText(gitignorePath);
    const ignoresEnv =
      gitignoreText !== null &&
      gitignoreText
        .split(/\r?\n/)
        .map((l) => l.trim())
        .some(
          (l) =>
            !l.startsWith('#') &&
            (l === '.env' ||
              l === '.env*' ||
              l === '.env.local' ||
              l === '.env*.local' ||
              l === '.env.*.local'),
        );
    findings.push({
      id: '12f:gitignore-env-secrets',
      probe: 'twelve-factor',
      status: ignoresEnv ? 'PASS' : 'FAIL',
      title: getRuleTitle('12f:gitignore-env-secrets', locale),
      file: existsSync(gitignorePath) ? '.gitignore' : undefined,
      detail: ignoresEnv
        ? pickText(
            locale,
            '.gitignore 已屏蔽本地敏感 .env 文件',
            '.gitignore protects local .env credential files',
          )
        : pickText(
            locale,
            '.gitignore 缺少 .env / .env.*.local 忽略规则',
            '.gitignore missing .env / .env.*.local ignore rule',
          ),
      owner: 'app-code',
      repro: buildReproCommand('twelve-factor', '12f:gitignore-env-secrets'),
    });
  }

  if (shouldRun('12f:graceful-sigterm', allowedRules)) {
    let matchedFile: string | undefined;
    for (const file of sourceFiles) {
      if (SIGTERM_PATTERNS.some((re) => re.test(file.content))) {
        matchedFile = file.relPath;
        break;
      }
    }
    const managedRuntime =
      matchedFile === undefined ? detectManagedSigtermRuntime(targetDir) : null;
    const hasHandler = matchedFile !== undefined || managedRuntime !== null;
    let detail: string;
    if (matchedFile !== undefined) {
      detail = pickText(
        locale,
        `已在 ${matchedFile} 检出 SIGTERM 优雅关停处理`,
        `SIGTERM handler detected in ${matchedFile}`,
      );
    } else if (managedRuntime !== null) {
      detail = pickText(
        locale,
        `检测到 ${managedRuntime} 托管运行时（内置 SIGTERM 处理，建议配合 --runtime 实测退出码 0）`,
        `Managed ${managedRuntime} runtime handles SIGTERM (verify exit 0 via --runtime)`,
      );
    } else {
      detail = pickText(
        locale,
        '服务端源码中未检出 SIGTERM 优雅关停监听',
        'No SIGTERM signal handler detected in server source files',
      );
    }
    findings.push({
      id: '12f:graceful-sigterm',
      probe: 'twelve-factor',
      status: hasHandler ? 'PASS' : 'FAIL',
      title: getRuleTitle('12f:graceful-sigterm', locale),
      file: matchedFile,
      detail,
      owner: 'app-code',
      repro: buildReproCommand('twelve-factor', '12f:graceful-sigterm'),
    });
  }

  if (shouldRun('12f:stdout-structured-logs', allowedRules)) {
    const containerText =
      containerfilePath !== null ? safeReadText(containerfilePath) : null;
    const hasContainerJson =
      containerText !== null &&
      /LOG_FORMAT\s*=\s*json/i.test(containerText) &&
      !/LOG_TO_FILE\s*=\s*true/i.test(containerText);
    const hasStructuredLoggerInSource = sourceFiles.some((f) =>
      /(?:LOG_FORMAT|JSON\.stringify|pino|winston|slog\.NewJSONHandler|zap\.NewProduction|tracing_subscriber)/i.test(
        f.content,
      ),
    );
    const ok = hasContainerJson || hasStructuredLoggerInSource;
    findings.push({
      id: '12f:stdout-structured-logs',
      probe: 'twelve-factor',
      status: ok ? 'PASS' : 'WARN',
      title: getRuleTitle('12f:stdout-structured-logs', locale),
      file:
        hasContainerJson && containerfilePath !== null
          ? toPosixRelPath(targetDir, containerfilePath)
          : undefined,
      detail: ok
        ? pickText(
            locale,
            '已检测到结构化标准输出日志配置',
            'Structured stdout/stderr logging configuration detected',
          )
        : pickText(
            locale,
            '未检出结构化 JSON stdout 日志配置或 LOG_FORMAT=json 默认值',
            'No structured JSON stdout logger or LOG_FORMAT=json default detected',
          ),
      owner: 'app-code',
      repro: buildReproCommand('twelve-factor', '12f:stdout-structured-logs'),
    });
  }

  if (runtimeCfg?.enabled === true) {
    const live = await runLiveRuntimeChecks({
      targetDir,
      containerfilePath,
      runtimeCfg,
      locale,
      allowedRules,
      deps,
    });
    findings.push(...live.findings);
    Object.assign(evidence, live.evidence);
  }

  return {
    id: 'twelve-factor',
    status: computeProbeStatus(findings),
    durationMs: Math.max(0, input.now() - startedAt),
    metrics: {
      scannedFiles: sourceFiles.length,
      checks: findings.length,
      runtimeEnabled: runtimeCfg?.enabled === true,
    },
    findings,
    evidence,
  };
}
