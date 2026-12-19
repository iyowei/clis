/**
 * `container` 探针：审查 Containerfile/Dockerfile 与 .containerignore/.dockerignore 的构建与安全基线。
 */
import { safeReadText, toPosixRelPath } from './fs-scan.ts';
import { type ParsedContainerfile, parseContainerfile } from './parsers.ts';
import { checkOciHealthcheck } from './probe-container-healthcheck.ts';
import {
  buildReproCommand,
  computeProbeStatus,
  getRuleTitle,
  pickText,
} from './rules.ts';
import type { ProbeFinding, ProbeResult, RigLocale } from './types.ts';

const SECRET_KEY_RE =
  /(?:^|_)(?:PASSWORD|PASS|SECRET|TOKEN|API_KEY|PRIVATE_KEY|ACCESS_KEY|CREDENTIAL)(?:$|_)/i;

const PLACEHOLDER_VALUE_RE =
  /^(?:|\$\{[^}]+\}|\$[A-Za-z_][A-Za-z0-9_]*|change[_-]?me.*|replace[_-]?me.*|example.*|dummy.*|placeholder.*)$/i;

interface ContainerCheckCtx {
  readonly targetDir: string;
  readonly relFile: string;
  readonly parsed: ParsedContainerfile;
  readonly ignoreFilePath: string | null;
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
}

function shouldRun(
  ruleId: string,
  allowedRules?: ReadonlySet<string>,
): boolean {
  return allowedRules === undefined || allowedRules.has(ruleId);
}

function makeFinding(input: {
  readonly id: string;
  readonly status: 'PASS' | 'WARN' | 'FAIL';
  readonly locale: RigLocale;
  readonly detail?: string;
  readonly file?: string;
  readonly line?: number;
}): ProbeFinding {
  return {
    id: input.id,
    probe: 'container',
    status: input.status,
    title: getRuleTitle(input.id, input.locale),
    ...(input.detail !== undefined ? { detail: input.detail } : {}),
    ...(input.file !== undefined ? { file: input.file } : {}),
    ...(input.line !== undefined ? { line: input.line } : {}),
    owner: 'container-file',
    repro: buildReproCommand('container', input.id),
  };
}

function extractEnvPairs(
  args: string,
): Array<{ readonly key: string; readonly value: string }> {
  const pairs: Array<{ key: string; value: string }> = [];
  if (args.includes('=')) {
    const re = /([A-Za-z_][A-Za-z0-9_]*)=("[^"]*"|'[^']*'|\S*)/g;
    for (const m of args.matchAll(re)) {
      if (!m[1]) continue;
      const rawVal = (m[2] ?? '').replace(/^["']|["']$/g, '');
      pairs.push({ key: m[1], value: rawVal });
    }
    return pairs;
  }
  const spaceMatch = /^([A-Za-z_][A-Za-z0-9_]*)\s+([\s\S]+)$/.exec(args);
  if (spaceMatch?.[1]) {
    pairs.push({
      key: spaceMatch[1],
      value: (spaceMatch[2] ?? '').trim().replace(/^["']|["']$/g, ''),
    });
  }
  return pairs;
}

function checkSecurityInstructions(ctx: ContainerCheckCtx): ProbeFinding[] {
  const { parsed, relFile, locale, allowedRules } = ctx;
  const out: ProbeFinding[] = [];

  if (shouldRun('container:non-root-user', allowedRules)) {
    const userInsts = parsed.finalStageInstructions.filter(
      (i) => i.keyword === 'USER',
    );
    const lastUser = userInsts[userInsts.length - 1];
    const userName = lastUser?.args.split(':')[0]?.trim().toLowerCase() ?? '';
    const ok =
      lastUser !== undefined &&
      userName !== '' &&
      userName !== 'root' &&
      userName !== '0';
    out.push(
      makeFinding({
        id: 'container:non-root-user',
        status: ok ? 'PASS' : 'FAIL',
        locale,
        file: relFile,
        line: lastUser?.line,
        detail: ok
          ? `USER ${lastUser.args}`
          : pickText(
              locale,
              '最终镜像阶段缺少非 root 的 USER 指令',
              'Final stage lacks a non-root USER instruction',
            ),
      }),
    );
  }

  if (shouldRun('container:pinned-base-image', allowedRules)) {
    const fromInsts = parsed.instructions.filter((i) => i.keyword === 'FROM');
    const declaredStages = new Set<string>();
    const unpinned = fromInsts.filter((inst) => {
      const tokens = inst.args.split(/\s+/).filter((t) => !t.startsWith('--'));
      const imageRef = tokens[0] ?? '';
      const asIdx = tokens.findIndex((t) => t.toLowerCase() === 'as');
      const alias = asIdx !== -1 ? tokens[asIdx + 1]?.toLowerCase() : undefined;
      const isStageAlias = declaredStages.has(imageRef.toLowerCase());
      if (alias) declaredStages.add(alias);
      if (isStageAlias) return false;
      if (imageRef.toLowerCase() === 'scratch') return false;
      if (imageRef.includes('@sha256:')) return false;
      const lastColon = imageRef.lastIndexOf(':');
      const lastSlash = imageRef.lastIndexOf('/');
      if (lastColon <= lastSlash) return true;
      const tag = imageRef.slice(lastColon + 1).toLowerCase();
      return tag === '' || tag === 'latest';
    });
    const list = unpinned.map((u) => u.args).join(', ');
    out.push(
      makeFinding({
        id: 'container:pinned-base-image',
        status: unpinned.length === 0 ? 'PASS' : 'FAIL',
        locale,
        file: relFile,
        line: unpinned[0]?.line ?? fromInsts[0]?.line,
        detail:
          unpinned.length === 0
            ? `${fromInsts.length} FROM stage(s) pinned`
            : pickText(
                locale,
                `存在未锁定版本或 :latest 基础镜像: ${list}`,
                `Unpinned base image: ${list}`,
              ),
      }),
    );
  }

  if (shouldRun('container:no-secrets-in-env', allowedRules)) {
    const leaked: Array<{ key: string; line: number }> = [];
    for (const inst of parsed.instructions) {
      if (inst.keyword !== 'ENV' && inst.keyword !== 'ARG') continue;
      for (const pair of extractEnvPairs(inst.args)) {
        if (
          SECRET_KEY_RE.test(pair.key) &&
          !PLACEHOLDER_VALUE_RE.test(pair.value)
        ) {
          leaked.push({ key: pair.key, line: inst.line });
        }
      }
    }
    const keys = leaked.map((l) => l.key).join(', ');
    out.push(
      makeFinding({
        id: 'container:no-secrets-in-env',
        status: leaked.length === 0 ? 'PASS' : 'FAIL',
        locale,
        file: relFile,
        line: leaked[0]?.line,
        detail:
          leaked.length === 0
            ? pickText(
                locale,
                'ENV/ARG 未检出明文密钥',
                'No hardcoded secret literals detected in ENV/ARG',
              )
            : pickText(
                locale,
                `疑似硬编码敏感变量: ${keys}`,
                `Hardcoded secret candidate(s): ${keys}`,
              ),
      }),
    );
  }

  return out;
}

function checkBuildHygiene(ctx: ContainerCheckCtx): ProbeFinding[] {
  const { targetDir, parsed, relFile, ignoreFilePath, locale, allowedRules } =
    ctx;
  const out: ProbeFinding[] = [];

  if (shouldRun('container:exec-form-cmd', allowedRules)) {
    const execInsts = parsed.finalStageInstructions.filter(
      (i) => i.keyword === 'CMD' || i.keyword === 'ENTRYPOINT',
    );
    const lastExec = execInsts[execInsts.length - 1];
    const isJsonForm =
      lastExec !== undefined &&
      lastExec.args.startsWith('[') &&
      lastExec.args.endsWith(']');
    const wrapsRunScript =
      isJsonForm &&
      /\[\s*"(?:bun|npm|pnpm|yarn)"\s*,\s*"run"\s*,/i.test(lastExec.args);
    let status: 'PASS' | 'WARN' | 'FAIL' = 'PASS';
    let detail = lastExec ? `${lastExec.keyword} ${lastExec.args}` : '';
    if (!lastExec || !isJsonForm) {
      status = 'FAIL';
      detail = pickText(
        locale,
        '缺少 JSON exec 数组形式的 CMD/ENTRYPOINT（shell 形式可能吞掉 SIGTERM）',
        'Missing JSON exec-form CMD/ENTRYPOINT (shell form drops SIGTERM)',
      );
    } else if (wrapsRunScript) {
      status = 'WARN';
      detail = pickText(
        locale,
        `${lastExec.keyword} 包含多余的 "run" 包装层，建议直接执行运行时入口`,
        `Avoid extra package-manager "run" wrapper in ${lastExec.keyword}: execute binary directly`,
      );
    }
    out.push(
      makeFinding({
        id: 'container:exec-form-cmd',
        status,
        locale,
        file: relFile,
        line: lastExec?.line,
        detail,
      }),
    );
  }

  if (shouldRun('container:ignore-env-files', allowedRules)) {
    const ignoreText =
      ignoreFilePath !== null ? safeReadText(ignoreFilePath) : null;
    const relIgnore =
      ignoreFilePath !== null
        ? toPosixRelPath(targetDir, ignoreFilePath)
        : undefined;
    if (ignoreText === null) {
      out.push(
        makeFinding({
          id: 'container:ignore-env-files',
          status: 'FAIL',
          locale,
          file: relFile,
          detail: pickText(
            locale,
            '缺少 .containerignore 或 .dockerignore 文件',
            'Missing .containerignore or .dockerignore',
          ),
        }),
      );
    } else {
      const ignoreLines = ignoreText
        .split(/\r?\n/)
        .map((l) => l.trim())
        .filter((l) => l !== '' && !l.startsWith('#'));
      const blocksAllEnv = ignoreLines.some(
        (l) => l === '.env*' || l === '**/.env*' || l === '*.env',
      );
      const blocksGit = ignoreLines.some(
        (l) => l === '.git' || l === '.git/' || l === '**/.git',
      );
      const missing: string[] = [];
      if (!blocksAllEnv) missing.push('.env*');
      if (!blocksGit) missing.push('.git');
      out.push(
        makeFinding({
          id: 'container:ignore-env-files',
          status: missing.length === 0 ? 'PASS' : 'FAIL',
          locale,
          file: relIgnore,
          detail:
            missing.length === 0
              ? pickText(
                  locale,
                  `${relIgnore} 已排除 .env* 与 .git`,
                  `${relIgnore} blocks .env* and .git`,
                )
              : pickText(
                  locale,
                  `${relIgnore} 缺少必要排除规则: ${missing.join(', ')}`,
                  `${relIgnore} should explicitly ignore: ${missing.join(', ')}`,
                ),
        }),
      );
    }
  }

  if (shouldRun('container:minimal-copy', allowedRules)) {
    const wildcardCopy = parsed.finalStageInstructions.find(
      (i) =>
        (i.keyword === 'COPY' || i.keyword === 'ADD') &&
        /(?:^|\s)\.\s+\.\s*$/.test(i.args),
    );
    out.push(
      makeFinding({
        id: 'container:minimal-copy',
        status: wildcardCopy === undefined ? 'PASS' : 'WARN',
        locale,
        file: relFile,
        line: wildcardCopy?.line,
        detail:
          wildcardCopy === undefined
            ? pickText(
                locale,
                '最终阶段采用精确运行时路径拷贝',
                'Final stage copies explicit runtime paths',
              )
            : pickText(
                locale,
                '最终阶段使用了 "COPY . ."，建议收窄为精确拷贝运行时必需目录',
                'Final stage uses "COPY . ." — prefer explicit runtime paths',
              ),
      }),
    );
  }

  if (shouldRun('container:clean-pkg-cache', allowedRules)) {
    const runInsts = parsed.instructions.filter((i) => i.keyword === 'RUN');
    const uncleaned = runInsts.find(
      (inst) =>
        (/\bapk\s+add\b/.test(inst.args) && !/--no-cache/.test(inst.args)) ||
        (/\bapt-get\s+install\b/.test(inst.args) &&
          !/\/var\/lib\/apt\/lists/.test(inst.args)),
    );
    out.push(
      makeFinding({
        id: 'container:clean-pkg-cache',
        status: uncleaned === undefined ? 'PASS' : 'WARN',
        locale,
        file: relFile,
        line: uncleaned?.line,
        detail:
          uncleaned === undefined
            ? pickText(
                locale,
                '包安装层未发现缓存残留',
                'Package manager layers avoid leaving cache bloat',
              )
            : pickText(
                locale,
                '包安装 RUN 层未指定 --no-cache 或清理缓存目录',
                'Package install RUN layer does not use --no-cache or clear package lists',
              ),
      }),
    );
  }

  if (shouldRun('container:release-metadata', allowedRules)) {
    const hasRelease = parsed.instructions.some(
      (i) =>
        (i.keyword === 'ARG' || i.keyword === 'ENV' || i.keyword === 'LABEL') &&
        /(?:APP_RELEASE|GIT_COMMIT|GIT_SHA|org\.opencontainers\.image\.revision)/i.test(
          i.args,
        ),
    );
    out.push(
      makeFinding({
        id: 'container:release-metadata',
        status: hasRelease ? 'PASS' : 'WARN',
        locale,
        file: relFile,
        detail: hasRelease
          ? pickText(
              locale,
              '已配置构建期版本追踪元信息',
              'Release metadata ARG/LABEL configured',
            )
          : pickText(
              locale,
              '未配置 ARG APP_RELEASE 或 OCI revision LABEL',
              'No APP_RELEASE ARG or OCI revision LABEL found',
            ),
      }),
    );
  }

  const ociHealthcheck = checkOciHealthcheck(ctx);
  if (ociHealthcheck !== null) out.push(ociHealthcheck);

  return out;
}

export function runContainerProbe(input: {
  readonly targetDir: string;
  readonly containerfilePath: string | null;
  readonly ignoreFilePath: string | null;
  readonly locale: RigLocale;
  readonly allowedRules?: ReadonlySet<string>;
  readonly now: () => number;
}): ProbeResult {
  const startedAt = input.now();
  const { targetDir, containerfilePath, ignoreFilePath, locale, allowedRules } =
    input;

  if (containerfilePath === null) {
    return {
      id: 'container',
      status: 'SKIP',
      durationMs: Math.max(0, input.now() - startedAt),
      metrics: { found: false },
      findings: [],
      evidence: {},
      reason: pickText(
        locale,
        '目标目录未检测到 Containerfile 或 Dockerfile',
        'No Containerfile or Dockerfile found in target directory',
      ),
    };
  }

  const content = safeReadText(containerfilePath);
  if (content === null) {
    return {
      id: 'container',
      status: 'FAIL',
      durationMs: Math.max(0, input.now() - startedAt),
      metrics: { found: true, readable: false },
      findings: [],
      evidence: { file: toPosixRelPath(targetDir, containerfilePath) },
      reason: pickText(
        locale,
        '读取 Containerfile 失败',
        'Failed to read Containerfile',
      ),
    };
  }

  const relFile = toPosixRelPath(targetDir, containerfilePath);
  const parsed = parseContainerfile(content);
  const ctx: ContainerCheckCtx = {
    targetDir,
    relFile,
    parsed,
    ignoreFilePath,
    locale,
    allowedRules,
  };
  const findings = [
    ...checkSecurityInstructions(ctx),
    ...checkBuildHygiene(ctx),
  ];

  return {
    id: 'container',
    status: computeProbeStatus(findings),
    durationMs: Math.max(0, input.now() - startedAt),
    metrics: {
      stages: parsed.stageCount,
      instructions: parsed.instructions.length,
      checks: findings.length,
    },
    findings,
    evidence: {
      containerfile: relFile,
      ignoreFile:
        ignoreFilePath !== null
          ? toPosixRelPath(targetDir, ignoreFilePath)
          : null,
    },
  };
}
